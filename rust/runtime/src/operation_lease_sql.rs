//! Prove the typed admin-operation lease lifecycle against physical PostgreSQL.

use super::postgres::{LocalConnect, ReadinessDatabase, Session};
use ferry_application::{
    api::admin_operations_route::AdminOperationName,
    jobs::{
        admin_operation::{ADMIN_OPERATION_LEASE_MS, LeaseOutcome, LeaseToken, OperationStatus},
        admin_operation_acquisition::{
            AdminOperationAcquisition, AdminOperationAcquisitionDatabase,
            AdminOperationAcquisitionInputs, AdminOperationLeaseRow, MarkAdminOperationRunning,
            acquire_admin_operation_lease,
        },
        admin_operation_run::{
            AdminOperationFinish, AdminOperationRenewalOutcome, AdminOperationRun,
            AdminOperationRunDatabase, AdminOperationRunInputs, FinishAdminOperationLease,
            RenewAdminOperationLease,
        },
        admitted_tide_forecast_refresh::CompletedAdmittedTideForecastRefresh,
        ownership::SchedulerOwnership,
    },
    persistence::admin_operation_sql::{
        AdminOperationStatement, BEGIN, COMMIT, ENSURE_ROW, FINISH, LOCK_ROW, MARK_RUNNING,
        READ_STATE, RENEW, ROLLBACK,
    },
};
use std::{
    sync::{
        Arc,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::runtime::{Builder, Runtime};
use tokio::time::timeout;
use tokio_postgres::Row;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(4);
const BASE_TIME_MS: i64 = 1_800_000_000_000;
const FIRST_TOKEN: LeaseToken = LeaseToken([0x11; 16]);
const SECOND_TOKEN: LeaseToken = LeaseToken([0x22; 16]);
const OPERATION: AdminOperationName = AdminOperationName::TideForecastRefresh;

/// Preserve duplicate suppression without exposing the incumbent lease token.
pub(super) enum OperationLeaseAcquisition {
    Acquired(AdminOperationRun),
    Busy,
}

/// Own one exact physical lease session across scheduler dispatches.
pub(super) struct OperationLeaseStore {
    database: Database,
}

impl OperationLeaseStore {
    /// Open one token-fenced operation store only against the marked fixture database.
    pub(super) fn start_disposable(readiness: &ReadinessDatabase) -> Result<Self, DatabaseError> {
        readiness
            .require_fixture()
            .map_err(|_| DatabaseError::Configuration)?;
        Ok(Self {
            database: Database::start(readiness)?,
        })
    }

    /// Open the production lease adapter after deployment admission vetted the database profile.
    pub(super) fn start_live(readiness: &ReadinessDatabase) -> Result<Self, DatabaseError> {
        Ok(Self {
            database: Database::start(readiness)?,
        })
    }

    /// Acquire one exact operation row and revalidate its owner before returning custody.
    pub(super) fn acquire(
        &mut self,
        scheduler: &SchedulerOwnership,
        operation: AdminOperationName,
        now_ms: i64,
        token: LeaseToken,
    ) -> Result<OperationLeaseAcquisition, DatabaseError> {
        let mut inputs = Inputs::new(now_ms, now_ms, token);
        let acquired =
            acquire_admin_operation_lease(scheduler, operation, &mut inputs, &mut self.database)
                .map_err(|_| DatabaseError::Verification)?;
        match acquired {
            AdminOperationAcquisition::Busy(_) => {
                // a busy read must never spend entropy on a replacement token
                if inputs.token_calls != 0 {
                    return Err(DatabaseError::Verification);
                }
                Ok(OperationLeaseAcquisition::Busy)
            }
            AdminOperationAcquisition::Acquired(committed) => {
                // every successful acquisition mints one and only one opaque token
                if inputs.token_calls != 1 {
                    return Err(DatabaseError::Verification);
                }
                committed
                    .start(scheduler, AdminOperationRun::from_permit)
                    .map(OperationLeaseAcquisition::Acquired)
                    .map_err(|_| DatabaseError::Verification)
            }
        }
    }

    /// Execute and observe one heartbeat so a replaced token closes later effects.
    pub(super) fn renew(
        &mut self,
        scheduler: &SchedulerOwnership,
        run: &mut AdminOperationRun,
        now_ms: i64,
    ) -> Result<bool, DatabaseError> {
        let mut inputs = Inputs::new(now_ms, now_ms, LeaseToken([0; 16]));
        let renewal = run
            .begin_renewal()
            .map_err(|_| DatabaseError::Verification)?;
        let receipt = renewal.execute(scheduler, &mut inputs, &mut self.database);
        let outcome = run
            .observe_renewal(receipt)
            .map_err(|_| DatabaseError::Verification)?;
        Ok(matches!(
            outcome,
            AdminOperationRenewalOutcome::Renewed { .. }
        ))
    }

    /// Finish one stopped run through the exact token-fenced SQL and return update ownership.
    pub(super) fn finish(
        &mut self,
        run: &mut AdminOperationRun,
        now_ms: i64,
        outcome: LeaseOutcome,
    ) -> Result<AdminOperationFinish, DatabaseError> {
        let mut inputs = Inputs::new(now_ms, now_ms, LeaseToken([0; 16]));
        run.finish(&mut inputs, &mut self.database, outcome)
            .map_err(|_| DatabaseError::Verification)
    }

    /// Report a still-live incumbent from one operation row without acquiring or mutating it.
    pub(super) fn incumbent(
        &mut self,
        operation: AdminOperationName,
        now_ms: i64,
    ) -> Result<bool, DatabaseError> {
        let rows = self.database.read_state(READ_STATE, operation.as_str())?;
        // first use has no row and therefore no incumbent effect lease
        if rows.is_empty() {
            return Ok(false);
        }
        let [row] = rows.as_slice() else {
            return Err(DatabaseError::Projection);
        };
        // malformed running state stays quarantined rather than guessing it expired
        Ok(row.status == OperationStatus::Running
            && row
                .lease_expires_at_ms
                .is_none_or(|expires_at| expires_at > now_ms))
    }

    /// Finish the stopped admitted body without extracting or recreating its guarded run.
    pub(super) fn finish_admitted_tide(
        &mut self,
        completed: &mut CompletedAdmittedTideForecastRefresh,
        now_ms: i64,
    ) -> Result<AdminOperationFinish, DatabaseError> {
        let mut inputs = Inputs::new(now_ms, now_ms, LeaseToken([0; 16]));
        completed
            .finish(&mut inputs, &mut self.database)
            .map_err(|_| DatabaseError::Verification)
    }

    /// Close the dedicated lease session after every acquired token is terminal.
    pub(super) fn close(mut self) -> Result<(), DatabaseError> {
        self.database.close()
    }
}

pub(super) type DisposableOperationLeaseStore = OperationLeaseStore;
pub(super) type DisposableTideLeaseAcquisition = OperationLeaseAcquisition;

/// Classify fixture failures without exposing SQL, credentials, or lease tokens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DatabaseError {
    Configuration,
    Database,
    Projection,
    Statement,
    Timeout,
    Worker,
    Verification,
}

enum Command {
    Begin(Sender<Result<(), DatabaseError>>),
    Commit(Sender<Result<(), DatabaseError>>),
    Ensure {
        created_at: SystemTime,
        operation: String,
        reply: Sender<Result<u64, DatabaseError>>,
    },
    Finish {
        ended_at: SystemTime,
        error: Option<&'static str>,
        lease_token: String,
        operation: String,
        result: Option<&'static str>,
        status: &'static str,
        updated_at: SystemTime,
        reply: Sender<Result<u64, DatabaseError>>,
    },
    Lock {
        operation: String,
        reply: Sender<Result<Vec<AdminOperationLeaseRow>, DatabaseError>>,
    },
    MarkRunning {
        lease_expires_at: SystemTime,
        lease_token: String,
        operation: String,
        started_at: SystemTime,
        updated_at: SystemTime,
        reply: Sender<Result<Vec<AdminOperationLeaseRow>, DatabaseError>>,
    },
    Read {
        operation: String,
        reply: Sender<Result<Vec<AdminOperationLeaseRow>, DatabaseError>>,
    },
    Renew {
        lease_expires_at: SystemTime,
        lease_token: String,
        operation: String,
        updated_at: SystemTime,
        reply: Sender<Result<u64, DatabaseError>>,
    },
    Retire(Sender<Result<(), DatabaseError>>),
    Rollback(Sender<Result<(), DatabaseError>>),
    Shutdown(Sender<()>),
}

/// Own one dedicated worker whose physical session spans each acquisition transaction.
struct Database {
    commands: Option<Sender<Command>>,
    worker: Option<JoinHandle<()>>,
}

impl Database {
    /// Start the isolated current-thread transport before exposing the synchronous traits.
    fn start(database: &ReadinessDatabase) -> Result<Self, DatabaseError> {
        let (commands, receiver) = mpsc::channel();
        let (started, startup) = mpsc::sync_channel(1);
        let config = Arc::clone(&database.config);
        let worker = thread::Builder::new()
            .name("ferry-operation-lease-sql".into())
            .spawn(move || worker(config, receiver, started))
            .map_err(|_| DatabaseError::Worker)?;
        match startup.recv_timeout(COMMAND_TIMEOUT) {
            Ok(Ok(())) => Ok(Self {
                commands: Some(commands),
                worker: Some(worker),
            }),
            Ok(Err(error)) => {
                // reap the worker after a bounded startup failure
                let _ = worker.join();
                Err(error)
            }
            Err(_) => {
                // disconnect startup so the bounded worker exits
                drop(commands);
                let _ = worker.join();
                Err(DatabaseError::Timeout)
            }
        }
    }

    /// Send one command and enforce a caller-side deadline in addition to query deadlines.
    fn request<T>(
        &mut self,
        command: impl FnOnce(Sender<Result<T, DatabaseError>>) -> Command,
    ) -> Result<T, DatabaseError> {
        let (reply, response) = mpsc::channel();
        let sent = self
            .commands
            .as_ref()
            .ok_or(DatabaseError::Worker)?
            .send(command(reply));
        // retire disconnected command channels immediately
        if sent.is_err() {
            self.stop_failed_worker();
            return Err(DatabaseError::Worker);
        }
        match response.recv_timeout(COMMAND_TIMEOUT) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => {
                // disconnect so no later operation can reuse uncertain state
                self.stop_failed_worker();
                Err(DatabaseError::Timeout)
            }
            Err(RecvTimeoutError::Disconnected) => {
                // a vanished worker cannot prove the result
                self.stop_failed_worker();
                Err(DatabaseError::Worker)
            }
        }
    }

    /// Close uncertain custody and wait for its bounded worker to release the session.
    fn stop_failed_worker(&mut self) {
        self.commands.take();
        // the worker bounds every database future before observing disconnection
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }

    /// Shut down the dedicated session after the fixture has completed.
    fn close(&mut self) -> Result<(), DatabaseError> {
        let (reply, response) = mpsc::channel();
        let sent = self
            .commands
            .take()
            .ok_or(DatabaseError::Worker)?
            .send(Command::Shutdown(reply));
        // require the worker to acknowledge physical session closure
        if sent.is_err() || response.recv_timeout(COMMAND_TIMEOUT).is_err() {
            self.stop_failed_worker();
            return Err(DatabaseError::Worker);
        }
        // the acknowledgement precedes thread termination
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            return Err(DatabaseError::Worker);
        }
        Ok(())
    }
}

impl Drop for Database {
    /// Never leave the isolated connection thread detached from fixture custody.
    fn drop(&mut self) {
        // best effort is sufficient after an earlier reported failure
        if self.commands.is_some() {
            let _ = self.close();
        }
    }
}

impl AdminOperationAcquisitionDatabase for Database {
    type Error = DatabaseError;

    /// Begin on the dedicated physical session with the exact typed statement.
    fn begin(&mut self, statement: AdminOperationStatement) -> Result<(), Self::Error> {
        require_statement(statement, BEGIN)?;
        self.request(Command::Begin)
    }

    /// Drop any session whose begin outcome cannot be trusted.
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        self.request(Command::Retire)
    }

    /// Lock the exact operation row inside the current physical transaction.
    fn lock_row(
        &mut self,
        statement: AdminOperationStatement,
        operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        require_statement(statement, LOCK_ROW)?;
        self.request(|reply| Command::Lock {
            operation: operation.into(),
            reply,
        })
    }

    /// Insert only the source model's idle first-use row.
    fn ensure_row(
        &mut self,
        statement: AdminOperationStatement,
        operation: &'static str,
        created_and_updated_at_ms: i64,
    ) -> Result<u64, Self::Error> {
        require_statement(statement, ENSURE_ROW)?;
        let created_at = timestamp(created_and_updated_at_ms)?;
        self.request(|reply| Command::Ensure {
            created_at,
            operation: operation.into(),
            reply,
        })
    }

    /// Persist the exact running projection while retaining transaction custody.
    fn mark_running(
        &mut self,
        statement: AdminOperationStatement,
        mutation: MarkAdminOperationRunning<'_>,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        require_statement(statement, MARK_RUNNING)?;
        let lease_expires_at = timestamp(mutation.lease_expires_at_ms)?;
        let started_at = timestamp(mutation.started_at_ms)?;
        let updated_at = timestamp(mutation.updated_at_ms)?;
        self.request(|reply| Command::MarkRunning {
            lease_expires_at,
            lease_token: mutation.lease_token.into(),
            operation: mutation.operation.into(),
            started_at,
            updated_at,
            reply,
        })
    }

    /// Commit exactly once without retrying an ambiguous acknowledgement.
    fn commit(&mut self, statement: AdminOperationStatement) -> Result<(), Self::Error> {
        require_statement(statement, COMMIT)?;
        self.request(Command::Commit)
    }

    /// Retire an ambiguously committed connection rather than issuing rollback.
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.request(Command::Retire)
    }

    /// Roll back a confirmed precommit failure exactly once.
    fn rollback(&mut self, statement: AdminOperationStatement) -> Result<(), Self::Error> {
        require_statement(statement, ROLLBACK)?;
        self.request(Command::Rollback)
    }

    /// Retire a connection after rollback itself becomes uncertain.
    fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        self.request(Command::Retire)
    }
}

impl AdminOperationRunDatabase for Database {
    type Error = DatabaseError;

    /// Extend only the still-running row owned by the exact encoded token.
    fn renew_lease(
        &mut self,
        statement: AdminOperationStatement,
        mutation: RenewAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        require_statement(statement, RENEW)?;
        let lease_expires_at = timestamp(mutation.lease_expires_at_ms)?;
        let updated_at = timestamp(mutation.updated_at_ms)?;
        self.request(|reply| Command::Renew {
            lease_expires_at,
            lease_token: mutation.lease_token.into(),
            operation: mutation.operation.into(),
            updated_at,
            reply,
        })
    }

    /// Finish only the still-running row owned by the exact encoded token.
    fn finish_operation(
        &mut self,
        statement: AdminOperationStatement,
        mutation: FinishAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        require_statement(statement, FINISH)?;
        let ended_at = timestamp(mutation.ended_at_ms)?;
        let updated_at = timestamp(mutation.updated_at_ms)?;
        self.request(|reply| Command::Finish {
            ended_at,
            error: mutation.error,
            lease_token: mutation.lease_token.into(),
            operation: mutation.operation.into(),
            result: mutation.result,
            status: status_text(mutation.status),
            updated_at,
            reply,
        })
    }

    /// Read the authoritative token-free state after a finish acknowledgement.
    fn read_state(
        &mut self,
        statement: AdminOperationStatement,
        operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        require_statement(statement, READ_STATE)?;
        self.request(|reply| Command::Read {
            operation: operation.into(),
            reply,
        })
    }
}

/// Supply deterministic clocks and exactly one opaque acquisition token.
struct Inputs {
    acquisition_now_ms: i64,
    lease_now_ms: i64,
    model_now_ms: i64,
    token: LeaseToken,
    token_calls: usize,
}

impl Inputs {
    /// Create one isolated input owner for an acquisition or lifecycle phase.
    const fn new(now_ms: i64, model_now_ms: i64, token: LeaseToken) -> Self {
        Self {
            acquisition_now_ms: now_ms,
            lease_now_ms: now_ms,
            model_now_ms,
            token,
            token_calls: 0,
        }
    }
}

impl AdminOperationAcquisitionInputs for Inputs {
    type Error = DatabaseError;

    /// Return the fixed acquisition instant for this fixture phase.
    fn acquisition_now_ms(&mut self) -> Result<i64, Self::Error> {
        Ok(self.acquisition_now_ms)
    }

    /// Return a monotonic model timestamp for each possible mutation.
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        let sampled = self.model_now_ms;
        self.model_now_ms = self
            .model_now_ms
            .checked_add(1)
            .ok_or(DatabaseError::Verification)?;
        Ok(sampled)
    }

    /// Return this phase's token while recording accidental retries.
    fn new_lease_token(&mut self) -> Result<LeaseToken, Self::Error> {
        self.token_calls = self
            .token_calls
            .checked_add(1)
            .ok_or(DatabaseError::Verification)?;
        Ok(self.token)
    }
}

impl AdminOperationRunInputs for Inputs {
    type Error = DatabaseError;

    /// Return the fixed business instant for this lifecycle phase.
    fn lease_now_ms(&mut self) -> Result<i64, Self::Error> {
        Ok(self.lease_now_ms)
    }

    /// Return a monotonic model timestamp for each lifecycle mutation.
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        AdminOperationAcquisitionInputs::model_now_ms(self)
    }
}

/// Distort one real post-update projection so the owner must roll it back once.
struct RollbackProbe<'a> {
    database: &'a mut Database,
    mark_calls: usize,
    rollback_calls: usize,
}

impl AdminOperationAcquisitionDatabase for RollbackProbe<'_> {
    type Error = DatabaseError;

    /// Delegate transaction start without adding retry behavior.
    fn begin(&mut self, statement: AdminOperationStatement) -> Result<(), Self::Error> {
        self.database.begin(statement)
    }

    /// Delegate suspect-session disposal.
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        self.database.discard_failed_begin()
    }

    /// Delegate the physical row lock.
    fn lock_row(
        &mut self,
        statement: AdminOperationStatement,
        operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        self.database.lock_row(statement, operation)
    }

    /// Delegate first-use insertion, which is not expected for the seeded row.
    fn ensure_row(
        &mut self,
        statement: AdminOperationStatement,
        operation: &'static str,
        created_and_updated_at_ms: i64,
    ) -> Result<u64, Self::Error> {
        self.database
            .ensure_row(statement, operation, created_and_updated_at_ms)
    }

    /// Execute one real update then corrupt only its returned evidence.
    fn mark_running(
        &mut self,
        statement: AdminOperationStatement,
        mutation: MarkAdminOperationRunning<'_>,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        self.mark_calls += 1;
        let mut rows = self.database.mark_running(statement, mutation)?;
        // force typed projection validation to take the rollback path
        if let Some(row) = rows.first_mut() {
            row.updated_at_ms = row
                .updated_at_ms
                .checked_add(1)
                .ok_or(DatabaseError::Verification)?;
        }
        Ok(rows)
    }

    /// Delegate commit, which must never be reached by the distorted projection.
    fn commit(&mut self, statement: AdminOperationStatement) -> Result<(), Self::Error> {
        self.database.commit(statement)
    }

    /// Delegate ambiguous-commit retirement.
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.database.discard_failed_commit()
    }

    /// Count and execute the sole required rollback.
    fn rollback(&mut self, statement: AdminOperationStatement) -> Result<(), Self::Error> {
        self.rollback_calls += 1;
        self.database.rollback(statement)
    }

    /// Delegate failed-rollback retirement.
    fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        self.database.discard_failed_rollback()
    }
}

/// Exercise acquisition, busy observation, renewal, takeover, fencing, finish and rollback.
pub(super) fn verify_disposable(
    readiness: &ReadinessDatabase,
    scheduler: &SchedulerOwnership,
) -> Result<(), DatabaseError> {
    readiness
        .require_fixture()
        .map_err(|_| DatabaseError::Configuration)?;
    let mut database = Database::start(readiness)?;
    let mut first_inputs = Inputs::new(BASE_TIME_MS, BASE_TIME_MS + 10, FIRST_TOKEN);
    let first =
        acquire_admin_operation_lease(scheduler, OPERATION, &mut first_inputs, &mut database)
            .map_err(|_| DatabaseError::Verification)?;
    let AdminOperationAcquisition::Acquired(first) = first else {
        return Err(DatabaseError::Verification);
    };
    // exactly one token is minted after the locked row is available
    if first_inputs.token_calls != 1 {
        return Err(DatabaseError::Verification);
    }
    let mut first_run = first
        .start(scheduler, AdminOperationRun::from_permit)
        .map_err(|_| DatabaseError::Verification)?;

    let mut busy_inputs = Inputs::new(BASE_TIME_MS + 1, BASE_TIME_MS + 20, SECOND_TOKEN);
    let busy = acquire_admin_operation_lease(scheduler, OPERATION, &mut busy_inputs, &mut database)
        .map_err(|_| DatabaseError::Verification)?;
    // an unexpired incumbent commits without generating a replacement token
    if !matches!(busy, AdminOperationAcquisition::Busy(_)) || busy_inputs.token_calls != 0 {
        return Err(DatabaseError::Verification);
    }

    let renewal_time = BASE_TIME_MS + 1_000;
    let mut renewal_inputs = Inputs::new(renewal_time, renewal_time + 10, FIRST_TOKEN);
    let renewal = first_run
        .begin_renewal()
        .map_err(|_| DatabaseError::Verification)?;
    let receipt = renewal.execute(scheduler, &mut renewal_inputs, &mut database);
    let renewed = first_run
        .observe_renewal(receipt)
        .map_err(|_| DatabaseError::Verification)?;
    let AdminOperationRenewalOutcome::Renewed {
        lease_expires_at_ms,
    } = renewed
    else {
        return Err(DatabaseError::Verification);
    };
    // renewal must extend from its own business clock
    if lease_expires_at_ms != renewal_time + ADMIN_OPERATION_LEASE_MS {
        return Err(DatabaseError::Verification);
    }

    let takeover_time = lease_expires_at_ms;
    let mut second_inputs = Inputs::new(takeover_time, takeover_time + 10, SECOND_TOKEN);
    let second =
        acquire_admin_operation_lease(scheduler, OPERATION, &mut second_inputs, &mut database)
            .map_err(|_| DatabaseError::Verification)?;
    let AdminOperationAcquisition::Acquired(second) = second else {
        return Err(DatabaseError::Verification);
    };
    // strict expiry equality permits takeover and mints only the second token
    if second_inputs.token_calls != 1 {
        return Err(DatabaseError::Verification);
    }
    let mut second_run = second
        .start(scheduler, AdminOperationRun::from_permit)
        .map_err(|_| DatabaseError::Verification)?;

    let stale_time = takeover_time + 1;
    let mut stale_inputs = Inputs::new(stale_time, stale_time + 10, FIRST_TOKEN);
    let stale_renewal = first_run
        .begin_renewal()
        .map_err(|_| DatabaseError::Verification)?;
    let stale_receipt = stale_renewal.execute(scheduler, &mut stale_inputs, &mut database);
    let stale_outcome = first_run
        .observe_renewal(stale_receipt)
        .map_err(|_| DatabaseError::Verification)?;
    // the replaced token cannot renew the newer running row
    if !matches!(stale_outcome, AdminOperationRenewalOutcome::Lost(_)) {
        return Err(DatabaseError::Verification);
    }
    first_run.stop_heartbeat();
    let stale_finish = first_run
        .finish(&mut stale_inputs, &mut database, LeaseOutcome::Failed)
        .map_err(|_| DatabaseError::Verification)?;
    // stale terminalization returns the authoritative replacement without updating it
    if stale_finish.updated
        || stale_finish.state.status != OperationStatus::Running
        || stale_finish.state.started_at_ms != Some(takeover_time)
    {
        return Err(DatabaseError::Verification);
    }

    second_run.stop_heartbeat();
    let finish_time = takeover_time + 2;
    let mut finish_inputs = Inputs::new(finish_time, finish_time + 10, SECOND_TOKEN);
    let finished = second_run
        .finish(&mut finish_inputs, &mut database, LeaseOutcome::Succeeded)
        .map_err(|_| DatabaseError::Verification)?;
    // the current token must produce the exact successful source-visible state
    if !finished.updated
        || finished.state.status != OperationStatus::Succeeded
        || finished.state.ended_at_ms != Some(finish_time)
        || finished.state.lease_expires_at_ms.is_some()
        || finished.state.result.as_deref() != Some("Completed")
        || finished.state.error.is_some()
    {
        return Err(DatabaseError::Verification);
    }

    let rollback_time = finish_time + 1;
    let mut rollback_inputs = Inputs::new(rollback_time, rollback_time + 10, FIRST_TOKEN);
    let mut probe = RollbackProbe {
        database: &mut database,
        mark_calls: 0,
        rollback_calls: 0,
    };
    let rollback_result =
        acquire_admin_operation_lease(scheduler, OPERATION, &mut rollback_inputs, &mut probe);
    // projection failure must roll back once without retrying the mutation
    if rollback_result.is_ok() || probe.mark_calls != 1 || probe.rollback_calls != 1 {
        return Err(DatabaseError::Verification);
    }
    let rows = database.read_state(READ_STATE, OPERATION.as_str())?;
    let [row] = rows.as_slice() else {
        return Err(DatabaseError::Verification);
    };
    // rollback must preserve the previously committed successful result
    if row.status != OperationStatus::Succeeded
        || row.result.as_deref() != Some("Completed")
        || row.lease_token.is_some()
        || row.lease_expires_at_ms.is_some()
        || row.ended_at_ms != Some(finish_time)
    {
        return Err(DatabaseError::Verification);
    }
    database.close()
}

/// Run all SQL commands on one Tokio runtime and one physical PostgreSQL session.
fn worker(
    config: Arc<LocalConnect>,
    commands: Receiver<Command>,
    started: mpsc::SyncSender<Result<(), DatabaseError>>,
) {
    let runtime = match Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(_) => {
            // report runtime construction failure before accepting commands
            let _ = started.send(Err(DatabaseError::Worker));
            return;
        }
    };
    let mut session = match runtime.block_on(connect(&config)) {
        Ok(session) => Some(session),
        Err(error) => {
            // report initial connection failure before accepting commands
            let _ = started.send(Err(error));
            return;
        }
    };
    let mut in_transaction = false;
    // publish readiness only after the dedicated session exists
    if started.send(Ok(())).is_err() {
        return;
    }
    // serialize every trait call through the same physical connection
    while let Ok(command) = commands.recv() {
        let stop = handle(
            &runtime,
            &config,
            &mut session,
            &mut in_transaction,
            command,
        );
        // shutdown is acknowledged only after session closure
        if stop {
            break;
        }
    }
    // channel loss also closes uncertain transaction custody
    if let Some(session) = session.take() {
        runtime.block_on(session.close());
    }
}

/// Connect under the same bound used for each command.
async fn connect(config: &LocalConnect) -> Result<Session, DatabaseError> {
    timeout(COMMAND_TIMEOUT, Session::connect(config))
        .await
        .map_err(|_| DatabaseError::Timeout)?
        .ok_or(DatabaseError::Database)
}

/// Execute one serialized command and report whether the worker should stop.
fn handle(
    runtime: &Runtime,
    config: &LocalConnect,
    session: &mut Option<Session>,
    in_transaction: &mut bool,
    command: Command,
) -> bool {
    match command {
        Command::Begin(reply) => {
            let result = require_transaction_state(*in_transaction, false)
                .and_then(|()| session_ref(session))
                .and_then(|session| bounded_batch(runtime, session, BEGIN.sql));
            // a confirmed begin establishes transaction custody
            if result.is_ok() {
                *in_transaction = true;
            }
            let _ = reply.send(result);
        }
        Command::Commit(reply) => {
            let result = require_transaction_state(*in_transaction, true)
                .and_then(|()| session_ref(session))
                .and_then(|session| bounded_batch(runtime, session, COMMIT.sql));
            // successful commit ends transaction custody
            if result.is_ok() {
                *in_transaction = false;
            }
            let _ = reply.send(result);
        }
        Command::Rollback(reply) => {
            let result = require_transaction_state(*in_transaction, true)
                .and_then(|()| session_ref(session))
                .and_then(|session| bounded_batch(runtime, session, ROLLBACK.sql));
            // successful rollback ends transaction custody
            if result.is_ok() {
                *in_transaction = false;
            }
            let _ = reply.send(result);
        }
        Command::Retire(reply) => {
            // closing the physical connection rolls back any open transaction
            if let Some(retired) = session.take() {
                runtime.block_on(retired.close());
            }
            *in_transaction = false;
            let result = runtime.block_on(connect(config)).map(|replacement| {
                *session = Some(replacement);
            });
            let _ = reply.send(result);
        }
        Command::Ensure {
            created_at,
            operation,
            reply,
        } => {
            let result = require_transaction_state(*in_transaction, true)
                .and_then(|()| session_ref(session))
                .and_then(|session| {
                    bounded_execute(runtime, session, ENSURE_ROW.sql, &[&operation, &created_at])
                });
            let _ = reply.send(result);
        }
        Command::Lock { operation, reply } => {
            let result = require_transaction_state(*in_transaction, true)
                .and_then(|()| session_ref(session))
                .and_then(|session| bounded_query(runtime, session, LOCK_ROW.sql, &[&operation]))
                .and_then(project_rows);
            let _ = reply.send(result);
        }
        Command::MarkRunning {
            lease_expires_at,
            lease_token,
            operation,
            started_at,
            updated_at,
            reply,
        } => {
            let result = require_transaction_state(*in_transaction, true)
                .and_then(|()| session_ref(session))
                .and_then(|session| {
                    bounded_query(
                        runtime,
                        session,
                        MARK_RUNNING.sql,
                        &[
                            &operation,
                            &lease_expires_at,
                            &lease_token,
                            &started_at,
                            &updated_at,
                        ],
                    )
                })
                .and_then(project_rows);
            let _ = reply.send(result);
        }
        Command::Renew {
            lease_expires_at,
            lease_token,
            operation,
            updated_at,
            reply,
        } => {
            let result = require_transaction_state(*in_transaction, false)
                .and_then(|()| session_ref(session))
                .and_then(|session| {
                    bounded_execute(
                        runtime,
                        session,
                        RENEW.sql,
                        &[&operation, &lease_token, &lease_expires_at, &updated_at],
                    )
                });
            let _ = reply.send(result);
        }
        Command::Finish {
            ended_at,
            error,
            lease_token,
            operation,
            result,
            status,
            updated_at,
            reply,
        } => {
            let result = require_transaction_state(*in_transaction, false)
                .and_then(|()| session_ref(session))
                .and_then(|session| {
                    bounded_execute(
                        runtime,
                        session,
                        FINISH.sql,
                        &[
                            &operation,
                            &lease_token,
                            &ended_at,
                            &error,
                            &result,
                            &status,
                            &updated_at,
                        ],
                    )
                });
            let _ = reply.send(result);
        }
        Command::Read { operation, reply } => {
            let result = require_transaction_state(*in_transaction, false)
                .and_then(|()| session_ref(session))
                .and_then(|session| bounded_query(runtime, session, READ_STATE.sql, &[&operation]))
                .and_then(project_rows);
            let _ = reply.send(result);
        }
        Command::Shutdown(reply) => {
            // closing rather than committing preserves fail-closed transaction semantics
            if let Some(retired) = session.take() {
                runtime.block_on(retired.close());
            }
            *in_transaction = false;
            let _ = reply.send(());
            return true;
        }
    }
    false
}

/// Convert the asynchronous batch future into a bounded synchronous worker result.
fn bounded_batch(
    runtime: &Runtime,
    session: &Session,
    sql: &'static str,
) -> Result<(), DatabaseError> {
    runtime.block_on(async {
        timeout(COMMAND_TIMEOUT, session.client().batch_execute(sql))
            .await
            .map_err(|_| DatabaseError::Timeout)?
            .map_err(|_| DatabaseError::Database)
    })
}

/// Convert the asynchronous execute future into a bounded synchronous worker result.
fn bounded_execute(
    runtime: &Runtime,
    session: &Session,
    sql: &'static str,
    parameters: &[&(dyn tokio_postgres::types::ToSql + Sync)],
) -> Result<u64, DatabaseError> {
    runtime.block_on(async {
        timeout(COMMAND_TIMEOUT, session.client().execute(sql, parameters))
            .await
            .map_err(|_| DatabaseError::Timeout)?
            .map_err(|_| DatabaseError::Database)
    })
}

/// Convert the asynchronous query future into a bounded synchronous worker result.
fn bounded_query(
    runtime: &Runtime,
    session: &Session,
    sql: &'static str,
    parameters: &[&(dyn tokio_postgres::types::ToSql + Sync)],
) -> Result<Vec<Row>, DatabaseError> {
    runtime.block_on(async {
        timeout(COMMAND_TIMEOUT, session.client().query(sql, parameters))
            .await
            .map_err(|_| DatabaseError::Timeout)?
            .map_err(|_| DatabaseError::Database)
    })
}

/// Borrow the live worker session or fail closed after retirement.
fn session_ref(session: &Option<Session>) -> Result<&Session, DatabaseError> {
    session.as_ref().ok_or(DatabaseError::Worker)
}

/// Require commands to remain on their declared side of transaction custody.
fn require_transaction_state(observed: bool, expected: bool) -> Result<(), DatabaseError> {
    // prevent standalone effects from leaking into acquisition transactions
    if observed != expected {
        return Err(DatabaseError::Statement);
    }
    Ok(())
}

/// Require exact statement identity rather than trusting only role labels.
fn require_statement(
    observed: AdminOperationStatement,
    expected: AdminOperationStatement,
) -> Result<(), DatabaseError> {
    // reject any caller-selected SQL substitution
    if observed != expected {
        return Err(DatabaseError::Statement);
    }
    Ok(())
}

/// Decode the exact ten-column physical projection used by every lease read.
fn project_rows(rows: Vec<Row>) -> Result<Vec<AdminOperationLeaseRow>, DatabaseError> {
    rows.into_iter().map(project_row).collect()
}

/// Decode one PostgreSQL row without retaining driver-owned values.
fn project_row(row: Row) -> Result<AdminOperationLeaseRow, DatabaseError> {
    let ended_at: Option<SystemTime> = row.try_get(0).map_err(|_| DatabaseError::Projection)?;
    let error = row.try_get(1).map_err(|_| DatabaseError::Projection)?;
    let lease_expires_at: Option<SystemTime> =
        row.try_get(2).map_err(|_| DatabaseError::Projection)?;
    let lease_token = row.try_get(3).map_err(|_| DatabaseError::Projection)?;
    let operation = row.try_get(4).map_err(|_| DatabaseError::Projection)?;
    let result = row.try_get(5).map_err(|_| DatabaseError::Projection)?;
    let started_at: Option<SystemTime> = row.try_get(6).map_err(|_| DatabaseError::Projection)?;
    let status: String = row.try_get(7).map_err(|_| DatabaseError::Projection)?;
    let created_at: SystemTime = row.try_get(8).map_err(|_| DatabaseError::Projection)?;
    let updated_at: SystemTime = row.try_get(9).map_err(|_| DatabaseError::Projection)?;
    Ok(AdminOperationLeaseRow {
        created_at_ms: epoch_millis(created_at)?,
        ended_at_ms: optional_epoch_millis(ended_at)?,
        error,
        lease_expires_at_ms: optional_epoch_millis(lease_expires_at)?,
        lease_token,
        operation,
        result,
        started_at_ms: optional_epoch_millis(started_at)?,
        status: parse_status(&status)?,
        updated_at_ms: epoch_millis(updated_at)?,
    })
}

/// Convert a TimeClip-valid millisecond value to the driver timestamp type.
fn timestamp(millis: i64) -> Result<SystemTime, DatabaseError> {
    let magnitude = millis.unsigned_abs();
    let duration = Duration::from_millis(magnitude);
    // retain dates on both sides of the Unix epoch
    if millis >= 0 {
        UNIX_EPOCH
            .checked_add(duration)
            .ok_or(DatabaseError::Projection)
    } else {
        UNIX_EPOCH
            .checked_sub(duration)
            .ok_or(DatabaseError::Projection)
    }
}

/// Convert a driver timestamp back to exact whole epoch milliseconds.
fn epoch_millis(value: SystemTime) -> Result<i64, DatabaseError> {
    let millis = match value.duration_since(UNIX_EPOCH) {
        Ok(duration) => {
            i128::try_from(duration.as_millis()).map_err(|_| DatabaseError::Projection)?
        }
        Err(error) => {
            -i128::try_from(error.duration().as_millis()).map_err(|_| DatabaseError::Projection)?
        }
    };
    i64::try_from(millis).map_err(|_| DatabaseError::Projection)
}

/// Convert an optional driver timestamp without changing nullability.
fn optional_epoch_millis(value: Option<SystemTime>) -> Result<Option<i64>, DatabaseError> {
    value.map(epoch_millis).transpose()
}

/// Encode only statuses accepted by the owning Sequelize model.
const fn status_text(status: OperationStatus) -> &'static str {
    match status {
        OperationStatus::Idle => "idle",
        OperationStatus::Running => "running",
        OperationStatus::Succeeded => "succeeded",
        OperationStatus::Failed => "failed",
    }
}

/// Decode only statuses accepted by the typed lease state.
fn parse_status(status: &str) -> Result<OperationStatus, DatabaseError> {
    match status {
        "idle" => Ok(OperationStatus::Idle),
        "running" => Ok(OperationStatus::Running),
        "succeeded" => Ok(OperationStatus::Succeeded),
        "failed" => Ok(OperationStatus::Failed),
        _ => Err(DatabaseError::Projection),
    }
}
