//! Bounded, explicitly driven restart policy for the isolated renderer fixture.
//!
//! Requests never wait for a launch or retry a failed frame. Production needs
//! its own proven launch and process-tree custody before it may drive this seam.

use std::{
    sync::{
        Mutex, MutexGuard, TryLockError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use super::{
    FixtureStartFailure, ProvisionalFixtureRendererSupervisor, ProvisionalRendererLaunch,
    RenderReply, SupervisorError,
};

const RETRY_DELAYS: [Duration; 5] = [
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];

/// A data-free observation of renderer admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RendererAvailability {
    Cold,
    Ready,
    Backoff { retry_at: Instant },
    Held,
    Closed,
}

struct RestartGate {
    availability: RendererAvailability,
    failures: usize,
}

impl RestartGate {
    /// Starts without a process, clock read, or timer.
    const fn new() -> Self {
        Self {
            availability: RendererAvailability::Cold,
            failures: 0,
        }
    }

    /// Grants one lifecycle poll at or after the monotonic retry boundary.
    fn may_start(&self, now: Instant) -> bool {
        match self.availability {
            RendererAvailability::Cold => true,
            RendererAvailability::Backoff { retry_at } => now >= retry_at,
            _ => false,
        }
    }

    /// Advances only after a failed launch or an exactly retired child.
    fn delay_replacement(&mut self, now: Instant) {
        // exhaust a finite sequence instead of retrying a persistent crash forever
        let Some(delay) = RETRY_DELAYS.get(self.failures) else {
            self.availability = RendererAvailability::Held;
            return;
        };
        self.failures += 1;
        self.availability = match now.checked_add(*delay) {
            Some(retry_at) => RendererAvailability::Backoff { retry_at },
            None => RendererAvailability::Held,
        };
    }

    /// Opens request admission after the owned child completes its handshake.
    fn publish_ready(&mut self) {
        self.availability = RendererAvailability::Ready;
    }

    /// Clears preceding failures only after a successful framed document result.
    fn observe_document(&mut self) {
        self.failures = 0;
    }

    /// Distinguishes startup failures that cannot safely release restart custody.
    fn failed_start(&mut self, error: &SupervisorError, now: Instant) {
        // invalid configuration or unknown retirement cannot be retried
        if matches!(
            error,
            SupervisorError::CleanupFailed(_)
                | SupervisorError::InvalidLaunch(_)
                | SupervisorError::ProductionBoundaryUnavailable
        ) {
            self.availability = RendererAvailability::Held;
        } else {
            self.delay_replacement(now);
        }
    }
}

/// Owns at most one renderer fixture and retains unresolved cleanup custody.
pub struct ProvisionalRestartingRenderer {
    launch: ProvisionalRendererLaunch,
    child: Option<ProvisionalFixtureRendererSupervisor>,
    gate: RestartGate,
}

impl ProvisionalRestartingRenderer {
    /// Binds one fixture launch configuration for every generation.
    pub const fn new(launch: ProvisionalRendererLaunch) -> Self {
        Self {
            launch,
            child: None,
            gate: RestartGate::new(),
        }
    }

    /// Reads the current state without driving a startup attempt.
    pub const fn availability(&self) -> RendererAvailability {
        self.gate.availability
    }

    /// Tries at most one ready-handshaken startup outside the request path.
    pub fn poll_startup(&mut self) -> Result<RendererAvailability, SupervisorError> {
        // early, ready, held, or stopped polls never spawn
        if !self.gate.may_start(Instant::now()) {
            return Ok(self.availability());
        }
        // a state inconsistency never permits overlapping child custody
        if self.child.is_some() {
            self.gate.availability = RendererAvailability::Held;
            return Err(SupervisorError::RendererUnavailable);
        }
        match ProvisionalFixtureRendererSupervisor::start_direct(self.launch.clone()) {
            Ok(child) => {
                self.child = Some(child);
                self.gate.publish_ready();
                Ok(self.availability())
            }
            Err(failure) => Err(self.retain_failed_start(failure)),
        }
    }

    /// Retains unready custody while preventing any automatic replacement.
    fn retain_failed_start(&mut self, failure: FixtureStartFailure) -> SupervisorError {
        // a retained child is never compatible with a scheduled retry
        if let Some(unresolved) = failure.unresolved {
            self.child = Some(*unresolved);
            self.gate.availability = RendererAvailability::Held;
        } else {
            self.gate.failed_start(&failure.error, Instant::now());
        }
        failure.error
    }

    /// Returns availability failures immediately and never replays an exchange.
    pub fn render(
        &mut self,
        correlation_id: &str,
        render_input_json: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        match self.availability() {
            RendererAvailability::Ready => {}
            RendererAvailability::Closed => return Err(SupervisorError::Closed),
            _ => return Err(SupervisorError::RendererUnavailable),
        }
        // fail closed if readiness no longer has a corresponding owned child
        let Some(child) = self.child.as_mut() else {
            self.gate.availability = RendererAvailability::Held;
            return Err(SupervisorError::RendererUnavailable);
        };
        let result = child.render(correlation_id, render_input_json);
        // a typed cleanup failure takes precedence over individual worker flags
        if matches!(result, Err(SupervisorError::CleanupFailed(_))) {
            self.gate.availability = RendererAvailability::Held;
        } else if child.accepts_requests() {
            // a handshake or a failed document cannot replenish the retry allowance
            if matches!(result, Ok(RenderReply::ResultJson(_))) {
                self.gate.observe_document();
            }
        } else if child.retirement_complete() {
            // release only a child whose direct ownership and workers are retired
            self.child.take();
            self.gate.delay_replacement(Instant::now());
        } else {
            // unknown cleanup retains custody and permanently suppresses automatic restart
            self.gate.availability = RendererAvailability::Held;
        }
        result
    }

    /// Closes future startup and then retires any remaining owned process.
    pub fn shutdown(&mut self) -> Result<(), SupervisorError> {
        self.gate.availability = RendererAvailability::Closed;
        // keep the exact child on failure so explicit shutdown may retry cleanup
        if let Some(child) = self.child.as_mut() {
            child.shutdown()?;
            self.child.take();
        }
        Ok(())
    }
}

/// Share one fixture renderer without admitting a waiting request or lifecycle poll.
pub struct SharedProvisionalRenderer {
    inner: Mutex<ProvisionalRestartingRenderer>,
    closed: AtomicBool,
}

impl SharedProvisionalRenderer {
    /// Keep all child and pipe custody in the same serial lane.
    pub const fn new(launch: ProvisionalRendererLaunch) -> Self {
        Self {
            inner: Mutex::new(ProvisionalRestartingRenderer::new(launch)),
            closed: AtomicBool::new(false),
        }
    }

    /// Observe availability without waiting for an exchange or a handshake.
    pub fn try_availability(&self) -> Result<RendererAvailability, SupervisorError> {
        match self.try_open() {
            Ok(inner) => Ok(inner.availability()),
            Err(SupervisorError::Closed) => Ok(RendererAvailability::Closed),
            Err(error) => Err(error),
        }
    }

    /// Drive at most one explicit startup attempt without waiting for the lane.
    pub fn poll_startup(&self) -> Result<RendererAvailability, SupervisorError> {
        let mut inner = match self.try_open() {
            Ok(inner) => inner,
            Err(SupervisorError::Closed) => return Ok(RendererAvailability::Closed),
            Err(error) => return Err(error),
        };
        let availability = inner.poll_startup()?;
        // a concurrent close can suppress ready publication but cannot drop custody
        if self.closed.load(Ordering::Acquire) {
            return Ok(RendererAvailability::Closed);
        }
        Ok(availability)
    }

    /// Exchange only an immediately admitted frame and never queue or replay it.
    pub fn render(
        &self,
        correlation_id: &str,
        render_input_json: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        self.try_open()?.render(correlation_id, render_input_json)
    }

    /// Close admission immediately and require retry if accepted work owns the lane.
    pub fn shutdown(&self) -> Result<(), SupervisorError> {
        self.closed.store(true, Ordering::Release);
        match self.inner.try_lock() {
            Ok(mut inner) => inner.shutdown(),
            Err(TryLockError::WouldBlock) => Err(SupervisorError::RendererUnavailable),
            // a poisoned lane only permits retirement of whatever custody it still holds
            Err(TryLockError::Poisoned(error)) => error.into_inner().shutdown(),
        }
    }

    /// Admit only under the serial lane and the independent sticky close gate.
    fn try_open(&self) -> Result<MutexGuard<'_, ProvisionalRestartingRenderer>, SupervisorError> {
        // closed callers need not touch even the mutex metadata
        if self.closed.load(Ordering::Acquire) {
            return Err(SupervisorError::Closed);
        }
        let lane = self.inner.try_lock();
        // recheck after acquisition so a delayed reader cannot bypass shutdown
        if self.closed.load(Ordering::Acquire) {
            return Err(SupervisorError::Closed);
        }
        lane.map_err(|_| SupervisorError::RendererUnavailable)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::sync::mpsc;
    use std::thread;

    use super::super::FixtureRetirement;
    use super::*;

    /// Creates a cold fixture whose invalid paths can never be opened.
    fn cold_fixture() -> ProvisionalRestartingRenderer {
        ProvisionalRestartingRenderer::new(ProvisionalRendererLaunch::new(
            PathBuf::new(),
            Vec::new(),
            "fixture".into(),
            PathBuf::new(),
            32,
            Duration::from_secs(1),
            Duration::from_secs(1),
        ))
    }

    // prove an exact monotonic boundary and finite budget for a crash storm
    #[test]
    fn retry_delays_end_in_a_terminal_hold() {
        let mut gate = RestartGate::new();
        let mut now = Instant::now();
        assert!(gate.may_start(now));
        // prove each increasing delay rather than relying on scheduler timing
        for milliseconds in [250, 500, 1000, 2000, 4000] {
            gate.delay_replacement(now);
            let deadline = now + Duration::from_millis(milliseconds);
            assert_eq!(
                gate.availability,
                RendererAvailability::Backoff { retry_at: deadline },
            );
            assert!(!gate.may_start(deadline - Duration::from_nanos(1)));
            assert!(gate.may_start(deadline));
            now = deadline;
        }
        gate.delay_replacement(now);
        assert_eq!(gate.availability, RendererAvailability::Held);
        assert!(!gate.may_start(now + Duration::from_secs(3600)));
    }

    // prove a handshake alone cannot sustain a restart storm
    #[test]
    fn only_a_document_replenishes_the_retry_budget() {
        let mut gate = RestartGate::new();
        let now = Instant::now();
        gate.delay_replacement(now);
        let next = now + Duration::from_millis(250);
        gate.publish_ready();
        gate.delay_replacement(next);
        let next = next + Duration::from_millis(500);
        assert_eq!(
            gate.availability,
            RendererAvailability::Backoff { retry_at: next }
        );
        gate.publish_ready();
        gate.observe_document();
        gate.delay_replacement(next);
        assert_eq!(
            gate.availability,
            RendererAvailability::Backoff {
                retry_at: next + Duration::from_millis(250),
            }
        );
    }

    // prove exact class handling before a later polling attempt can launch
    #[test]
    fn invalid_or_unproven_startup_is_not_retried() {
        let now = Instant::now();
        // none of these failures establishes safe replacement authority
        for error in [
            SupervisorError::InvalidLaunch("fixture"),
            SupervisorError::CleanupFailed("fixture".into()),
            SupervisorError::ProductionBoundaryUnavailable,
        ] {
            let mut gate = RestartGate::new();
            gate.failed_start(&error, now);
            assert_eq!(gate.availability, RendererAvailability::Held);
            assert!(!gate.may_start(now + Duration::from_secs(3600)));
        }
    }

    // prove shutdown closes startup before touching any fixture image
    #[test]
    fn shutdown_cancels_cold_startup_and_future_requests() {
        let mut renderer = cold_fixture();
        assert_eq!(renderer.availability(), RendererAvailability::Cold);
        assert_eq!(
            renderer.render("fixture:cold", b"{}"),
            Err(SupervisorError::RendererUnavailable),
        );
        assert_eq!(renderer.availability(), RendererAvailability::Cold);
        renderer.shutdown().expect("no child to retire");
        assert_eq!(renderer.poll_startup(), Ok(RendererAvailability::Closed));
        assert_eq!(
            renderer.render("fixture:closed", b"{}"),
            Err(SupervisorError::Closed),
        );
    }

    // a poisoned lane must never restart even when its exact custody can be closed
    #[test]
    fn shared_poison_allows_only_explicit_shutdown() {
        let shared = Arc::new(SharedProvisionalRenderer {
            inner: Mutex::new(cold_fixture()),
            closed: AtomicBool::new(false),
        });
        let other = Arc::clone(&shared);
        let failed = thread::spawn(move || {
            let _lane = other.inner.lock().unwrap();
            panic!("fixture poisoned renderer lane");
        });
        assert!(failed.join().is_err());
        assert_eq!(
            shared.poll_startup(),
            Err(SupervisorError::RendererUnavailable)
        );
        assert_eq!(
            shared.render("fixture:poison", b"{}"),
            Err(SupervisorError::RendererUnavailable)
        );
        shared.shutdown().expect("retire the exact poisoned lane");
        assert_eq!(shared.try_availability(), Ok(RendererAvailability::Closed));
        assert_eq!(
            shared.render("fixture:closed", b"{}"),
            Err(SupervisorError::Closed)
        );
    }

    // prove a timed-out startup retirement retains the same worker for explicit retry
    #[test]
    fn unproven_startup_transfers_worker_custody_until_shutdown() {
        let (release, blocked) = mpsc::channel::<()>();
        let (_events, reader_events) = mpsc::sync_channel(1);
        // model an owned pipe worker that cannot join during the startup cleanup budget
        let worker = thread::spawn(move || {
            let _ = blocked.recv();
        });
        let worker_id = worker.thread().id();
        let unready = ProvisionalFixtureRendererSupervisor {
            child: None,
            frame_credits: Arc::new(AtomicUsize::new(1)),
            reader: Some(worker),
            reader_events,
            reaped: true,
            request_timeout: Duration::from_secs(1),
            retirement: FixtureRetirement::DirectChild,
            stderr_reader: None,
            stdout_overflow: Arc::new(AtomicBool::new(false)),
            writer: None,
            writer_commands: None,
        };
        let failure = unready.fail_startup(SupervisorError::RendererProtocol);
        let mut renderer = cold_fixture();
        assert!(matches!(
            renderer.retain_failed_start(failure),
            SupervisorError::CleanupFailed(_)
        ));
        assert_eq!(renderer.poll_startup(), Ok(RendererAvailability::Held));
        let held = renderer.child.as_ref().expect("startup custody retained");
        assert_eq!(held.reader.as_ref().unwrap().thread().id(), worker_id);
        release.send(()).expect("release exact fixture worker");
        renderer.shutdown().expect("retry held retirement");
        assert!(renderer.child.is_none());
        assert_eq!(renderer.poll_startup(), Ok(RendererAvailability::Closed));
    }
}
