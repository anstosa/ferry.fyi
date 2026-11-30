//! Bind scheduler ownership to one dedicated PostgreSQL advisory-lock session.

use crate::postgres::{LocalConnect, ReadinessDatabase, Session};
use ferry_application::jobs::{
    current_scheduler_registrations::GoogleMonitoringRegistrationConfig,
    ownership::{OwnerEpoch, SchedulerState},
    scheduler_owner_control::{
        SchedulerEffectQuarantineObservation, SchedulerEffectQuarantinePort,
        SchedulerOwnerAcquisitionOutcome, SchedulerOwnerActivationOutcome,
        SchedulerOwnerBoundaryError, SchedulerOwnerControl, SchedulerOwnerLockAcquisition,
        SchedulerOwnerLockObservation, SchedulerOwnerLockPort, SchedulerOwnerSession,
    },
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use tokio::time::timeout;

const MAX_COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
static NEXT_IDENTITY: AtomicU64 = AtomicU64::new(1);

const ACQUIRE_SQL: &str = "SELECT pg_try_advisory_lock($1::integer, $2::integer), pg_backend_pid()";
const OBSERVE_SQL: &str = r#"
SELECT EXISTS (
    SELECT 1
    FROM pg_catalog.pg_locks
    WHERE locktype = 'advisory'
      AND pid = pg_backend_pid()
      AND granted
      AND classid = $1::integer::oid
      AND objid = $2::integer::oid
      AND objsubid = 2
      AND pg_backend_pid() = $3::integer
)"#;
const RELEASE_SQL: &str = r#"
SELECT CASE
    WHEN pg_backend_pid() = $3::integer
    THEN pg_advisory_unlock($1::integer, $2::integer)
    ELSE false
END"#;

/// Name one nonnegative two-integer advisory-lock namespace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct OwnerLockKey {
    namespace: i32,
    name: i32,
}

impl OwnerLockKey {
    /// Refuse negative keys so their `pg_locks` OID representation stays unambiguous.
    pub(super) fn new(namespace: i32, name: i32) -> Result<Self, PhysicalOwnerLockError> {
        // keep pg_locks comparisons exact
        if namespace < 0 || name < 0 {
            return Err(PhysicalOwnerLockError::InvalidConfiguration);
        }
        Ok(Self { namespace, name })
    }
}

/// Preserve only an opaque local identity and the observed PostgreSQL backend.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PhysicalOwnerSession {
    identity: u64,
    backend_pid: i32,
    epoch: OwnerEpoch,
}

impl PhysicalOwnerSession {
    /// Expose the backend only to local lock-loss verification and diagnostics.
    pub(super) const fn backend_pid(self) -> i32 {
        self.backend_pid
    }

    /// Expose the process-local generation bound to this physical session.
    pub(super) const fn epoch(self) -> OwnerEpoch {
        self.epoch
    }
}

/// Fail closed without exposing connection configuration or database diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PhysicalOwnerLockError {
    InvalidConfiguration,
    WorkerUnavailable,
    CommandTimeout,
    Database,
    SessionMismatch,
    EpochExhausted,
    VerificationFailed,
}

enum Command {
    Acquire(Sender<Result<AcquireReply, PhysicalOwnerLockError>>),
    Observe {
        backend_pid: i32,
        reply: Sender<Result<SchedulerOwnerLockObservation, PhysicalOwnerLockError>>,
    },
    Release {
        backend_pid: i32,
        reply: Sender<Result<(), PhysicalOwnerLockError>>,
    },
    Shutdown(Sender<()>),
}

enum AcquireReply {
    NotAcquired,
    Acquired { backend_pid: i32 },
}

/// Own one command worker and at most one dedicated advisory-lock session.
pub(super) struct PhysicalOwnerLock {
    commands: Option<Sender<Command>>,
    worker: Option<JoinHandle<()>>,
    command_timeout: Duration,
    active: Option<PhysicalOwnerSession>,
}

impl PhysicalOwnerLock {
    /// Start an isolated current-thread runtime over the already-vetted database endpoint.
    pub(super) fn start(
        database: &ReadinessDatabase,
        key: OwnerLockKey,
        command_timeout: Duration,
    ) -> Result<Self, PhysicalOwnerLockError> {
        // bound every synchronous wait
        if command_timeout.is_zero() || command_timeout > MAX_COMMAND_TIMEOUT {
            return Err(PhysicalOwnerLockError::InvalidConfiguration);
        }
        let (commands, receiver) = mpsc::channel();
        let (started, startup) = mpsc::sync_channel(1);
        let config = Arc::clone(&database.config);
        let worker = thread::Builder::new()
            .name("ferry-scheduler-owner-lock".into())
            .spawn(move || worker(config, key, command_timeout, receiver, started))
            .map_err(|_| PhysicalOwnerLockError::WorkerUnavailable)?;
        match startup.recv_timeout(command_timeout) {
            Ok(Ok(())) => Ok(Self {
                commands: Some(commands),
                worker: Some(worker),
                command_timeout,
                active: None,
            }),
            Ok(Err(error)) => {
                let _ = worker.join();
                Err(error)
            }
            Err(_) => {
                drop(commands);
                let _ = worker.join();
                Err(PhysicalOwnerLockError::CommandTimeout)
            }
        }
    }

    /// Attempt one production ownership acquisition without publishing scheduler admission.
    pub(super) fn acquire_live(
        &mut self,
    ) -> Result<Option<PhysicalOwnerSession>, PhysicalOwnerLockError> {
        let acquisition = self.try_acquire_owner()?;
        // retain exact physical custody only for the acquired outcome
        match acquisition {
            SchedulerOwnerLockAcquisition::NotAcquired => Ok(None),
            SchedulerOwnerLockAcquisition::Acquired { session, .. } => Ok(Some(session)),
        }
    }

    /// Reobserve one exact live session before an external-effect boundary.
    pub(super) fn observe_live(
        &mut self,
        session: PhysicalOwnerSession,
    ) -> Result<SchedulerOwnerLockObservation, PhysicalOwnerLockError> {
        self.observe_session(session)
    }

    /// Release one exact live session after scheduler admission and work have closed.
    pub(super) fn release_live(
        &mut self,
        session: PhysicalOwnerSession,
    ) -> Result<(), PhysicalOwnerLockError> {
        self.release_session(session)
    }

    /// Send one command and enforce a separate caller-side response deadline.
    fn request<T>(
        &mut self,
        command: impl FnOnce(Sender<Result<T, PhysicalOwnerLockError>>) -> Command,
    ) -> Result<T, PhysicalOwnerLockError> {
        let (reply, response) = mpsc::channel();
        let sent = self
            .commands
            .as_ref()
            .ok_or(PhysicalOwnerLockError::WorkerUnavailable)?
            .send(command(reply));
        // retire a disconnected worker
        if sent.is_err() {
            self.stop_failed_worker();
            return Err(PhysicalOwnerLockError::WorkerUnavailable);
        }
        match response.recv_timeout(self.command_timeout) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => {
                self.stop_failed_worker();
                Err(PhysicalOwnerLockError::CommandTimeout)
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.stop_failed_worker();
                Err(PhysicalOwnerLockError::WorkerUnavailable)
            }
        }
    }

    /// Disconnect a failed worker so it closes any late-acquired session before joining.
    fn stop_failed_worker(&mut self) {
        self.commands.take();
        // reap the sole worker
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.active = None;
    }

    /// Require the lifecycle's exact opaque handle and epoch before touching PostgreSQL.
    fn require_owner(
        &self,
        owner: SchedulerOwnerSession<'_, PhysicalOwnerSession>,
    ) -> Result<PhysicalOwnerSession, PhysicalOwnerLockError> {
        let supplied = *owner.session();
        // reject stale lifecycle custody
        if self.active != Some(supplied) || supplied.epoch != owner.epoch() {
            return Err(PhysicalOwnerLockError::SessionMismatch);
        }
        Ok(supplied)
    }

    /// Reuse the physical observation path for isolated disposable-database verification.
    fn observe_session(
        &mut self,
        session: PhysicalOwnerSession,
    ) -> Result<SchedulerOwnerLockObservation, PhysicalOwnerLockError> {
        // reject another adapter's token
        if self.active != Some(session) {
            return Err(PhysicalOwnerLockError::SessionMismatch);
        }
        let observation = self.request(|reply| Command::Observe {
            backend_pid: session.backend_pid,
            reply,
        })?;
        // loss closes local custody
        if observation == SchedulerOwnerLockObservation::Lost {
            self.active = None;
        }
        Ok(observation)
    }

    /// Reuse exact-session release without constructing lifecycle-private custody.
    fn release_session(
        &mut self,
        session: PhysicalOwnerSession,
    ) -> Result<(), PhysicalOwnerLockError> {
        // release only this adapter's token
        if self.active != Some(session) {
            return Err(PhysicalOwnerLockError::SessionMismatch);
        }
        let result = self.request(|reply| Command::Release {
            backend_pid: session.backend_pid,
            reply,
        });
        // successful unlock ends custody
        if result.is_ok() {
            self.active = None;
        }
        result
    }
}

impl SchedulerOwnerLockPort<PhysicalOwnerSession> for PhysicalOwnerLock {
    type Error = PhysicalOwnerLockError;

    /// Attempt exactly once and retain no connection when another owner holds the key.
    fn try_acquire_owner(
        &mut self,
    ) -> Result<SchedulerOwnerLockAcquisition<PhysicalOwnerSession>, Self::Error> {
        // require explicit prior release
        if self.active.is_some() {
            return Err(PhysicalOwnerLockError::SessionMismatch);
        }
        let acquired = self.request(Command::Acquire)?;
        let AcquireReply::Acquired { backend_pid } = acquired else {
            return Ok(SchedulerOwnerLockAcquisition::NotAcquired);
        };
        let identity = NEXT_IDENTITY
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map_err(|_| PhysicalOwnerLockError::EpochExhausted)?;
        let session = PhysicalOwnerSession {
            identity,
            backend_pid,
            epoch: OwnerEpoch::new(identity),
        };
        self.active = Some(session);
        Ok(SchedulerOwnerLockAcquisition::Acquired {
            session,
            epoch: session.epoch,
        })
    }

    /// Recheck the lock row owned by the same PostgreSQL backend session.
    fn observe_owner(
        &mut self,
        owner: SchedulerOwnerSession<'_, PhysicalOwnerSession>,
    ) -> Result<SchedulerOwnerLockObservation, Self::Error> {
        let session = self.require_owner(owner)?;
        self.observe_session(session)
    }

    /// Unlock on the exact backend, then close that dedicated session.
    fn release_owner(
        &mut self,
        owner: SchedulerOwnerSession<'_, PhysicalOwnerSession>,
    ) -> Result<(), Self::Error> {
        let session = self.require_owner(owner)?;
        self.release_session(session)
    }
}

const FIXTURE_EFFECT_FAMILY: &str = "fixture quarantine acknowledgement";
const FIXTURE_HORIZON: i64 = 1_767_240_420_001;
const FIXTURE_GOOGLE: GoogleMonitoringRegistrationConfig<'static> =
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: None,
        workload_identity_provider: None,
        aws_region: None,
    };

// no scheduler registration, effect sink or provider transport exists in this fixture
struct FixtureQuarantine {
    exact_owner: PhysicalOwnerSession,
    previous_epoch: Option<OwnerEpoch>,
    acknowledge: bool,
}

impl SchedulerEffectQuarantinePort<PhysicalOwnerSession> for FixtureQuarantine {
    type Error = PhysicalOwnerLockError;

    /// Require isolated fixture evidence for the exact new and previous generations.
    fn observe_effect_quarantine(
        &mut self,
        owner: SchedulerOwnerSession<'_, PhysicalOwnerSession>,
        previous_owner_epoch: Option<OwnerEpoch>,
    ) -> Result<SchedulerEffectQuarantineObservation, Self::Error> {
        verified(
            owner.session() == &self.exact_owner
                && owner.epoch() == self.exact_owner.epoch
                && previous_owner_epoch == self.previous_epoch,
        )?;
        // lock possession alone does not acknowledge the fixture barrier
        if self.acknowledge {
            Ok(SchedulerEffectQuarantineObservation::Complete)
        } else {
            Ok(SchedulerEffectQuarantineObservation::Pending {
                effect_family: FIXTURE_EFFECT_FAMILY,
            })
        }
    }
}

/// Exercise the real control lifecycle and physical lock without registering any sources.
pub(super) async fn verify_disposable(
    database: &ReadinessDatabase,
    key: OwnerLockKey,
) -> Result<(), PhysicalOwnerLockError> {
    let deadline = Duration::from_secs(2);
    let mut first = PhysicalOwnerLock::start(database, key, deadline)?;
    let mut spare = PhysicalOwnerLock::start(database, key, deadline)?;
    let mut control = SchedulerOwnerControl::booting();
    let mut passive = SchedulerOwnerControl::booting();
    for candidate in [&mut control, &mut passive] {
        verified(candidate.state() == SchedulerState::Booting)?;
        candidate.mark_web_ready().map_err(verification_failure)?;
        verified(candidate.state() == SchedulerState::WebReadySchedulerPassive)?;
    }

    let first_session = observe_fixture_acquisition(&mut control, &mut first)?;
    verified(!can_acquire(&mut passive, &mut spare)?)?;
    activate_fixture_owner(&mut control, &mut first, first_session, None)?;
    // generating an ownership permit is inert and cannot register a callback
    let active = control
        .with_observed_ownership(&mut first, |_| (), |owner| owner.epoch())
        .map_err(verification_failure)?;
    verified(active == Some(first_session.epoch))?;

    let pool = database.pool(1);
    let lease = pool
        .checkout()
        .await
        .ok_or(PhysicalOwnerLockError::Database)?;
    let terminated = timeout(
        deadline,
        lease.client().query_one(
            "SELECT pg_terminate_backend($1::integer, $2::bigint)",
            &[&first_session.backend_pid(), &1_500_i64],
        ),
    )
    .await
    .map_err(|_| PhysicalOwnerLockError::CommandTimeout)?
    .map_err(|_| PhysicalOwnerLockError::Database)?
    .try_get::<_, bool>(0)
    .map_err(|_| PhysicalOwnerLockError::Database)?;
    pool.release(lease);
    pool.close().await;
    verified(terminated)?;

    let mut closed = None;
    let mut escaped = false;
    let blocked = control.with_observed_ownership(
        &mut first,
        |owner| closed = Some(owner.state()),
        |_| escaped = true,
    );
    verified(
        blocked
            == Err(SchedulerOwnerBoundaryError::OwnerLost {
                epoch: first_session.epoch,
            })
            && closed == Some(SchedulerState::SchedulerLost)
            && !escaped
            && control.active_epoch().is_none()
            && control.bound_owner_epoch().is_none()
            && first.active.is_none(),
    )?;

    // takeover is a new explicit acquisition and a new quarantine decision
    let replacement = observe_fixture_acquisition(&mut control, &mut spare)?;
    verified(replacement.epoch != first_session.epoch)?;
    activate_fixture_owner(
        &mut control,
        &mut spare,
        replacement,
        Some(first_session.epoch),
    )?;
    let mut draining = None;
    control
        .begin_draining(|owner| draining = Some(owner.state()))
        .map_err(verification_failure)?;
    verified(draining == Some(SchedulerState::Draining))?;
    verified(
        control
            .release_bound_owner(&mut spare)
            .map_err(verification_failure)?,
    )?;
    // the passive service can only acquire after the old owner released its real lock
    observe_fixture_acquisition(&mut passive, &mut first)?;
    passive
        .begin_draining(|_| ())
        .map_err(verification_failure)?;
    verified(
        passive
            .release_bound_owner(&mut first)
            .map_err(verification_failure)?,
    )
}

/// Admit one local diagnostic only after a physically observed owner and explicit fixture quarantine.
pub(super) fn with_disposable_ownership<T>(
    database: &ReadinessDatabase,
    key: OwnerLockKey,
    operation: impl FnOnce(&ferry_application::jobs::ownership::SchedulerOwnership) -> T,
) -> Result<T, PhysicalOwnerLockError> {
    database.require_fixture().map_err(verification_failure)?;
    let mut lock = PhysicalOwnerLock::start(database, key, Duration::from_secs(2))?;
    let mut control = SchedulerOwnerControl::booting();
    control.mark_web_ready().map_err(verification_failure)?;
    // a passive controller cannot grant even an inert scheduler permit
    let passive = control.with_observed_ownership(&mut lock, |_| (), |_| ());
    verified(
        passive
            == Err(SchedulerOwnerBoundaryError::Inactive(
                SchedulerState::WebReadySchedulerPassive,
            )),
    )?;
    let session = observe_fixture_acquisition(&mut control, &mut lock)?;
    activate_fixture_owner(&mut control, &mut lock, session, None)?;
    let result = control.with_observed_ownership(&mut lock, |_| (), operation);
    // close admission and settle the exact lock even when the observed operation fails
    control
        .begin_draining(|_| ())
        .map_err(verification_failure)?;
    verified(
        control
            .release_bound_owner(&mut lock)
            .map_err(verification_failure)?,
    )?;
    result.map_err(verification_failure)
}

/// Observe only an explicit physical acquisition outcome.
fn can_acquire(
    control: &mut SchedulerOwnerControl<PhysicalOwnerSession>,
    lock: &mut PhysicalOwnerLock,
) -> Result<bool, PhysicalOwnerLockError> {
    let outcome = control
        .observe_acquisition(lock)
        .map_err(verification_failure)?;
    Ok(matches!(
        outcome,
        SchedulerOwnerAcquisitionOutcome::AwaitingQuarantine { .. }
    ))
}

/// Require controller and database custody to refer to the same acquired session.
fn observe_fixture_acquisition(
    control: &mut SchedulerOwnerControl<PhysicalOwnerSession>,
    lock: &mut PhysicalOwnerLock,
) -> Result<PhysicalOwnerSession, PhysicalOwnerLockError> {
    verified(can_acquire(control, lock)?)?;
    let session = lock
        .active
        .ok_or(PhysicalOwnerLockError::VerificationFailed)?;
    verified(control.bound_owner_epoch() == Some(session.epoch))?;
    Ok(session)
}

/// Prove pending evidence blocks admission even while the physical lock is held.
fn activate_fixture_owner(
    control: &mut SchedulerOwnerControl<PhysicalOwnerSession>,
    lock: &mut PhysicalOwnerLock,
    owner: PhysicalOwnerSession,
    previous_epoch: Option<OwnerEpoch>,
) -> Result<(), PhysicalOwnerLockError> {
    let mut evidence = FixtureQuarantine {
        exact_owner: owner,
        previous_epoch,
        acknowledge: false,
    };
    let passive = control.state();
    let pending = control
        .activate_after_quarantine(lock, &mut evidence, FIXTURE_GOOGLE, FIXTURE_HORIZON)
        .map_err(verification_failure)?;
    verified(
        pending
            == SchedulerOwnerActivationOutcome::QuarantinePending {
                effect_family: FIXTURE_EFFECT_FAMILY,
            }
            && control.state() == passive
            && control.active_epoch().is_none(),
    )?;
    evidence.acknowledge = true;
    let activation = control
        .activate_after_quarantine(lock, &mut evidence, FIXTURE_GOOGLE, FIXTURE_HORIZON)
        .map_err(verification_failure)?;
    verified(
        activation == SchedulerOwnerActivationOutcome::Activated { epoch: owner.epoch }
            && control.active_epoch() == Some(owner.epoch),
    )
}

/// Keep fixture failure output free of provider and database details.
fn verification_failure<T>(_: T) -> PhysicalOwnerLockError {
    PhysicalOwnerLockError::VerificationFailed
}

/// Fail the invocation if an expected custody invariant is violated.
fn verified(condition: bool) -> Result<(), PhysicalOwnerLockError> {
    // report only a stable verification category
    if condition {
        Ok(())
    } else {
        Err(PhysicalOwnerLockError::VerificationFailed)
    }
}

impl Drop for PhysicalOwnerLock {
    /// Close any retained session and reap the private worker without a detached thread.
    fn drop(&mut self) {
        // request graceful session closure
        if let Some(commands) = self.commands.take() {
            let (reply, response) = mpsc::channel();
            let _ = commands.send(Command::Shutdown(reply));
            let _ = response.recv_timeout(self.command_timeout);
        }
        // never detach the worker
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Build the private async runtime before reporting startup success.
fn worker(
    config: Arc<LocalConnect>,
    key: OwnerLockKey,
    command_timeout: Duration,
    commands: Receiver<Command>,
    started: mpsc::SyncSender<Result<(), PhysicalOwnerLockError>>,
) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| PhysicalOwnerLockError::WorkerUnavailable);
    let Ok(runtime) = runtime else {
        let _ = started.send(Err(PhysicalOwnerLockError::WorkerUnavailable));
        return;
    };
    // stop when startup ownership vanished
    if started.send(Ok(())).is_err() {
        return;
    }
    let mut session = None;
    // this blocking receiver is safe because all PostgreSQL work is driven inside each command
    while let Ok(command) = commands.recv() {
        let stop = matches!(command, Command::Shutdown(_));
        runtime.block_on(handle_command(
            command,
            &config,
            key,
            command_timeout,
            &mut session,
        ));
        // shutdown is terminal
        if stop {
            break;
        }
    }
    // a disconnected caller cannot leave a late-acquired advisory lock behind
    if let Some(session) = session {
        runtime.block_on(session.close());
    }
}

/// Execute one bounded operation over the sole worker-owned session.
async fn handle_command(
    command: Command,
    config: &LocalConnect,
    key: OwnerLockKey,
    command_timeout: Duration,
    session: &mut Option<Session>,
) {
    match command {
        Command::Acquire(reply) => {
            let result = acquire(config, key, command_timeout, session).await;
            let _ = reply.send(result);
        }
        Command::Observe { backend_pid, reply } => {
            let result = observe(key, backend_pid, command_timeout, session).await;
            let _ = reply.send(result);
        }
        Command::Release { backend_pid, reply } => {
            let result = release(key, backend_pid, command_timeout, session).await;
            let _ = reply.send(result);
        }
        Command::Shutdown(reply) => {
            // close any held session first
            if let Some(open) = session.take() {
                open.close().await;
            }
            let _ = reply.send(());
        }
    }
}

/// Connect, attempt once, and retain the connection only after successful acquisition.
async fn acquire(
    config: &LocalConnect,
    key: OwnerLockKey,
    command_timeout: Duration,
    retained: &mut Option<Session>,
) -> Result<AcquireReply, PhysicalOwnerLockError> {
    // one worker owns one lock session
    if retained.is_some() {
        return Err(PhysicalOwnerLockError::SessionMismatch);
    }
    let session = timeout(command_timeout, Session::connect(config))
        .await
        .map_err(|_| PhysicalOwnerLockError::CommandTimeout)?
        .ok_or(PhysicalOwnerLockError::Database)?;
    let queried = timeout(
        command_timeout,
        session
            .client()
            .query_one(ACQUIRE_SQL, &[&key.namespace, &key.name]),
    )
    .await;
    let row = match queried {
        Ok(Ok(row)) => row,
        Ok(Err(_)) => {
            session.close().await;
            return Err(PhysicalOwnerLockError::Database);
        }
        Err(_) => {
            session.close().await;
            return Err(PhysicalOwnerLockError::CommandTimeout);
        }
    };
    let acquired: bool = row
        .try_get(0)
        .map_err(|_| PhysicalOwnerLockError::Database)?;
    let backend_pid: i32 = row
        .try_get(1)
        .map_err(|_| PhysicalOwnerLockError::Database)?;
    // release a losing contender
    if !acquired {
        session.close().await;
        return Ok(AcquireReply::NotAcquired);
    }
    *retained = Some(session);
    Ok(AcquireReply::Acquired { backend_pid })
}

/// Check the held lock row rather than reentrantly acquiring the same advisory key.
async fn observe(
    key: OwnerLockKey,
    backend_pid: i32,
    command_timeout: Duration,
    retained: &mut Option<Session>,
) -> Result<SchedulerOwnerLockObservation, PhysicalOwnerLockError> {
    let Some(session) = retained.as_ref() else {
        return Ok(SchedulerOwnerLockObservation::Lost);
    };
    let query = timeout(
        command_timeout,
        session
            .client()
            .query_one(OBSERVE_SQL, &[&key.namespace, &key.name, &backend_pid]),
    )
    .await;
    let held = match query {
        Ok(Ok(row)) => !session.client().is_closed() && row.try_get::<_, bool>(0).unwrap_or(false),
        _ => false,
    };
    // retain only proven ownership
    if held {
        return Ok(SchedulerOwnerLockObservation::Held);
    }
    // close a lost session
    if let Some(session) = retained.take() {
        session.close().await;
    }
    Ok(SchedulerOwnerLockObservation::Lost)
}

/// Unlock only on the exact expected backend and close the session on every outcome.
async fn release(
    key: OwnerLockKey,
    backend_pid: i32,
    command_timeout: Duration,
    retained: &mut Option<Session>,
) -> Result<(), PhysicalOwnerLockError> {
    let Some(session) = retained.take() else {
        return Err(PhysicalOwnerLockError::SessionMismatch);
    };
    let query = timeout(
        command_timeout,
        session
            .client()
            .query_one(RELEASE_SQL, &[&key.namespace, &key.name, &backend_pid]),
    )
    .await;
    let released = query
        .ok()
        .and_then(Result::ok)
        .and_then(|row| row.try_get::<_, bool>(0).ok())
        .unwrap_or(false);
    session.close().await;
    // report only a confirmed unlock
    if released {
        Ok(())
    } else {
        Err(PhysicalOwnerLockError::Database)
    }
}
