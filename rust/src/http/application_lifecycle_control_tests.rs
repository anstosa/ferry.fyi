//! Verify passive startup, generation retirement and ordered inert shutdown composition.

use super::*;
use crate::http::coordinated_readiness::ReadinessRequest;
use crate::jobs::{
    current_scheduler_registrations::GoogleMonitoringRegistrationConfig,
    scheduler_owner_control::{
        SchedulerEffectQuarantineObservation, SchedulerOwnerLockAcquisition,
        SchedulerOwnerLockObservation, SchedulerOwnerSession,
    },
};
use std::{
    future::Future,
    task::{Context, Poll, Waker},
    time::Instant,
};

const GOOGLE_OFF: GoogleMonitoringRegistrationConfig<'static> =
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: None,
        workload_identity_provider: None,
        aws_region: None,
    };

/// Poll one fixture future that must settle without a runtime or timer.
fn settled<F: Future>(future: F) -> F::Output {
    let mut future = Box::pin(future);
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    // inert test effects never leave a pending external operation
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture future did not settle"),
    }
}

#[derive(Default)]
struct LockPort {
    next: Option<SchedulerOwnerLockAcquisition<u64>>,
    released: Vec<(u64, OwnerEpoch)>,
}

impl LockPort {
    /// Construct an inert explicit acquisition without touching a database.
    fn acquired(session: u64, epoch: OwnerEpoch) -> Self {
        Self {
            next: Some(SchedulerOwnerLockAcquisition::Acquired { session, epoch }),
            released: Vec::new(),
        }
    }
}

impl SchedulerOwnerLockPort<u64> for LockPort {
    type Error = &'static str;

    /// Return one caller-configured acquisition attempt.
    fn try_acquire_owner(&mut self) -> Result<SchedulerOwnerLockAcquisition<u64>, Self::Error> {
        Ok(self
            .next
            .take()
            .unwrap_or(SchedulerOwnerLockAcquisition::NotAcquired))
    }

    /// Keep the exact inert session held for every boundary observation.
    fn observe_owner(
        &mut self,
        _owner: SchedulerOwnerSession<'_, u64>,
    ) -> Result<SchedulerOwnerLockObservation, Self::Error> {
        Ok(SchedulerOwnerLockObservation::Held)
    }

    /// Record explicit release without a physical session or database.
    fn release_owner(&mut self, owner: SchedulerOwnerSession<'_, u64>) -> Result<(), Self::Error> {
        self.released.push((*owner.session(), owner.epoch()));
        Ok(())
    }
}

struct Quarantine;

impl SchedulerEffectQuarantinePort<u64> for Quarantine {
    type Error = &'static str;

    /// Supply explicit complete evidence without elapsed-time inference.
    fn observe_effect_quarantine(
        &mut self,
        _owner: SchedulerOwnerSession<'_, u64>,
        _previous_owner_epoch: Option<OwnerEpoch>,
    ) -> Result<SchedulerEffectQuarantineObservation, Self::Error> {
        Ok(SchedulerEffectQuarantineObservation::Complete)
    }
}

#[derive(Default)]
struct Effects {
    events: Vec<String>,
    now: Duration,
    deadlines: Vec<Duration>,
}

impl ApplicationBackgroundDrainEffects for Effects {
    /// Settle empty inert registries immediately and record their shared deadline.
    fn wait_background<'a>(
        &'a mut self,
        scope: ApplicationBackgroundScope,
        wait: BackgroundWait<'a>,
        deadline: Duration,
    ) -> impl Future<Output = bool> + Send + 'a {
        self.events.push(format!("wait-{scope:?}"));
        self.deadlines.push(deadline);
        async move {
            wait.await;
            true
        }
    }
}

impl SchedulerGenerationEffects for Effects {
    /// Record cooperative scheduler cancellation without starting an actor.
    fn abort_cooperative_scheduler(&mut self, epoch: OwnerEpoch) {
        self.events.push(format!("scheduler-abort-{}", epoch.get()));
    }

    /// Record timer-source cancellation without owning a timer runtime.
    fn cancel_scheduler_sources(&mut self, epoch: OwnerEpoch) {
        self.events
            .push(format!("scheduler-cancel-{}", epoch.get()));
    }
}

impl ApplicationLifecycleEffects for Effects {
    /// Record the bounded drain telemetry stage.
    fn record(&mut self, stage: DrainTelemetry) {
        self.events.push(format!("telemetry-{stage:?}"));
    }

    /// Return deterministic monotonic time without consulting a clock.
    fn now(&mut self) -> Duration {
        self.now
    }

    /// Record HTTP admission close without opening a socket.
    fn start_http_close(&mut self) {
        self.events.push("http-close".into());
    }

    /// Record idle transport close without opening a socket.
    fn close_idle_http(&mut self) {
        self.events.push("http-idle-close".into());
    }

    /// Record application task cancellation without spawning work.
    fn abort_cooperative_application(&mut self) {
        self.events.push("application-abort".into());
    }

    /// Record application timer cancellation without owning timers.
    fn cancel_application_timers(&mut self) {
        self.events.push("application-cancel".into());
    }

    /// Settle inert HTTP closure against the supplied deadline.
    fn wait_http_closed(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send {
        self.events.push("http-wait".into());
        self.deadlines.push(deadline);
        std::future::ready(true)
    }

    /// Settle absent development resources against the supplied deadline.
    fn close_development(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send {
        self.events.push("development-close".into());
        self.deadlines.push(deadline);
        std::future::ready(true)
    }

    /// Settle inert database closure last against the supplied deadline.
    fn close_database(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send {
        self.events.push("database-close".into());
        self.deadlines.push(deadline);
        std::future::ready(true)
    }

    /// Record forced transport close only for a failed drain.
    fn force_close_http(&mut self) {
        self.events.push("http-force".into());
    }
}

/// Activate one inert owner through explicit acquisition and quarantine evidence.
fn activate(
    application: &mut ApplicationLifecycleControl<u64>,
    lock: &mut LockPort,
    epoch: OwnerEpoch,
) {
    assert_eq!(
        application.observe_scheduler_acquisition(lock),
        Ok(SchedulerOwnerAcquisitionOutcome::AwaitingQuarantine { epoch })
    );
    assert_eq!(
        application.activate_scheduler_after_quarantine(
            lock,
            &mut Quarantine,
            GOOGLE_OFF,
            1_767_240_300_000,
        ),
        Ok(SchedulerOwnerActivationOutcome::Activated { epoch })
    );
}

/// Prove web initialization reaches passive service without scheduler callbacks.
#[test]
fn passive_web_initialization_keeps_scheduler_closed() {
    let mut application = ApplicationLifecycleControl::<u64>::booting();
    assert_eq!(application.web_state(), ApplicationWebState::Booting);
    assert_eq!(application.scheduler_state(), SchedulerState::Booting);
    assert!(application.application_background_gate().is_none());
    assert!(matches!(
        application.readiness().request(Instant::now()),
        ReadinessRequest::Resolved(false)
    ));

    application.complete_web_initialization().unwrap();

    assert_eq!(application.web_state(), ApplicationWebState::WebReady);
    assert_eq!(
        application.scheduler_state(),
        SchedulerState::WebReadySchedulerPassive
    );
    assert!(
        application
            .application_background_gate()
            .unwrap()
            .admit()
            .is_some()
    );
    let mut lock = LockPort::default();
    let mut effects = Effects::default();
    assert!(matches!(
        application.with_observed_scheduler_submission(
            &mut lock,
            &mut effects,
            (),
            (),
            |_, _, _| (),
        ),
        Err(ApplicationSchedulerSubmissionError::Control(
            ApplicationSchedulerControlError::Generation(
                SchedulerGenerationInvariantError::Missing { active: None }
            )
        ))
    ));
}

/// Prove owner loss closes only scheduler generation work and blocks reuse until drain.
#[test]
fn owner_loss_retains_generation_until_explicit_drain() {
    let epoch = OwnerEpoch::new(7);
    let mut application = ApplicationLifecycleControl::<u64>::booting();
    application.complete_web_initialization().unwrap();
    let mut lock = LockPort::acquired(70, epoch);
    activate(&mut application, &mut lock, epoch);
    let request_gate = application.application_background_gate().unwrap();
    let mut effects = Effects::default();

    application
        .record_scheduler_owner_loss(epoch, &mut effects)
        .unwrap();

    assert_eq!(application.web_state(), ApplicationWebState::WebReady);
    assert_eq!(application.scheduler_state(), SchedulerState::SchedulerLost);
    assert!(request_gate.admit().is_some());
    assert_eq!(
        application.observe_scheduler_acquisition(&mut lock),
        Err(ApplicationSchedulerAcquisitionError::PreviousGenerationNotDrained(epoch))
    );
    assert_eq!(effects.events, ["scheduler-abort-7", "scheduler-cancel-7"]);
    assert_eq!(
        settled(application.drain_scheduler_generation(Duration::from_secs(4), &mut effects)),
        Ok(true)
    );
    assert_eq!(
        application.observe_scheduler_acquisition(&mut lock),
        Ok(SchedulerOwnerAcquisitionOutcome::NotAcquired)
    );
}

/// Prove graceful stop retains the owner session until bounded generation drain completes.
#[test]
fn graceful_stop_drains_before_explicit_owner_release() {
    let epoch = OwnerEpoch::new(9);
    let mut application = ApplicationLifecycleControl::<u64>::booting();
    application.complete_web_initialization().unwrap();
    let mut lock = LockPort::acquired(90, epoch);
    activate(&mut application, &mut lock, epoch);
    let mut effects = Effects::default();

    application
        .begin_scheduler_owner_stop(epoch, &mut effects)
        .unwrap();

    assert_eq!(
        application.scheduler_state(),
        SchedulerState::WebReadySchedulerPassive
    );
    assert!(lock.released.is_empty());
    assert_eq!(
        application.release_stopped_scheduler_owner(&mut lock),
        Err(ApplicationSchedulerReleaseError::PreviousGenerationNotDrained(epoch))
    );
    assert_eq!(
        settled(application.drain_scheduler_generation(Duration::from_secs(6), &mut effects,)),
        Ok(true)
    );
    assert_eq!(
        application.release_stopped_scheduler_owner(&mut lock),
        Ok(true)
    );
    assert_eq!(lock.released, [(90, epoch)]);
}

/// Prove initialization failure uses the normal close order and one deadline.
#[test]
fn initialization_failure_fails_closed_through_normal_drain() {
    let mut application = ApplicationLifecycleControl::<u64>::booting();
    let mut lock = LockPort::default();
    let mut effects = Effects {
        now: Duration::from_secs(10),
        ..Effects::default()
    };

    let outcome = settled(application.initialization_failed(&mut lock, &mut effects));

    assert_eq!(application.web_state(), ApplicationWebState::Draining);
    assert_eq!(application.scheduler_state(), SchedulerState::Draining);
    assert!(matches!(
        application.readiness().request(Instant::now()),
        ReadinessRequest::Resolved(false)
    ));
    assert_eq!(outcome.scheduler_transition, None);
    assert_eq!(outcome.generation_close, None);
    assert_eq!(outcome.owner_release, ApplicationOwnerRelease::NoBoundOwner);
    assert!(outcome.drain.unwrap().fully_drained);
    assert_eq!(
        effects.events,
        [
            "telemetry-Started",
            "http-close",
            "http-idle-close",
            "application-abort",
            "application-cancel",
            "wait-Application",
            "http-wait",
            "development-close",
            "database-close",
            "telemetry-Completed",
        ]
    );
    assert!(
        effects
            .deadlines
            .iter()
            .all(|deadline| *deadline == Duration::from_secs(35))
    );
}

/// Prove active shutdown closes both gates before cancellation and releases last owner custody.
#[test]
fn active_shutdown_preserves_generation_and_global_drain_order() {
    let epoch = OwnerEpoch::new(11);
    let mut application = ApplicationLifecycleControl::<u64>::booting();
    application.complete_web_initialization().unwrap();
    let request_gate = application.application_background_gate().unwrap();
    let mut lock = LockPort::acquired(110, epoch);
    activate(&mut application, &mut lock, epoch);
    let mut effects = Effects::default();
    assert_eq!(
        application.with_observed_scheduler_submission(
            &mut lock,
            &mut effects,
            "direct-ports",
            "physical-submit",
            |_, _, _| "observed",
        ),
        Ok(("observed", "direct-ports", "physical-submit"))
    );
    let observation = application
        .scheduler_background_owner_observation(&mut lock, &mut effects)
        .ok()
        .unwrap();
    drop(observation);

    let outcome = settled(application.shutdown(ShutdownSignal::Restart, &mut lock, &mut effects));

    assert_eq!(application.scheduler_state(), SchedulerState::Draining);
    assert!(request_gate.admit().is_none());
    assert_eq!(outcome.owner_release, ApplicationOwnerRelease::Released);
    assert_eq!(lock.released, [(110, epoch)]);
    assert!(outcome.drain.unwrap().fully_drained);
    assert_eq!(
        effects.events,
        [
            "telemetry-Started",
            "http-close",
            "http-idle-close",
            "scheduler-abort-11",
            "scheduler-cancel-11",
            "application-abort",
            "application-cancel",
            "wait-Scheduler(OwnerEpoch(11))",
            "wait-Application",
            "http-wait",
            "development-close",
            "database-close",
            "telemetry-Completed",
        ]
    );
}

/// Prove duplicate signals cannot repeat cancellation, release or resource close.
#[test]
fn duplicate_shutdown_signal_is_inert() {
    let mut application = ApplicationLifecycleControl::<u64>::booting();
    application.complete_web_initialization().unwrap();
    let mut lock = LockPort::default();
    let mut effects = Effects::default();
    let first = settled(application.shutdown(ShutdownSignal::Terminate, &mut lock, &mut effects));
    let event_count = effects.events.len();

    let duplicate =
        settled(application.shutdown(ShutdownSignal::Interrupt, &mut lock, &mut effects));

    assert!(first.drain.is_some());
    assert_eq!(duplicate.drain, None);
    assert_eq!(
        duplicate.owner_release,
        ApplicationOwnerRelease::NotAttempted
    );
    assert_eq!(effects.events.len(), event_count);
}
