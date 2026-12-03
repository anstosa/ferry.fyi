//! Verify source events, FIFO custody and worker turns share the application owner boundary.

use super::*;
use crate::{
    http::{
        application_lifecycle_control::{
            ApplicationBackgroundDrainEffects, ApplicationBackgroundScope,
        },
        background::BackgroundWait,
    },
    jobs::{
        current_scheduler_clock::{SchedulerOffsetSpanRequest, SchedulerUtcOffsetSpan},
        current_scheduler_execution_queue::CurrentSchedulerExecutionStart,
        current_scheduler_job_sink::tests::{AcquisitionInputs, DirectPorts, LeaseDatabase},
        current_scheduler_owner_dispatch::CurrentSchedulerOwnerRegistrationStep,
        current_scheduler_registrations::{
            CurrentSchedulerRegistration, GoogleMonitoringRegistrationConfig,
        },
        ownership::OwnerEpoch,
        scheduler_owner_control::{
            SchedulerEffectQuarantineObservation, SchedulerEffectQuarantinePort,
            SchedulerOwnerAcquisitionOutcome, SchedulerOwnerActivationOutcome,
            SchedulerOwnerLockAcquisition, SchedulerOwnerLockObservation, SchedulerOwnerSession,
        },
    },
};
use core::{
    convert::Infallible,
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};
use std::{string::String, time::Duration, vec::Vec};

const EPOCH: OwnerEpoch = OwnerEpoch::new(7_101);
const UTC: i64 = 1_767_240_300_000;
const HORIZON: i64 = UTC + 86_400_001;
const GOOGLE_OFF: GoogleMonitoringRegistrationConfig<'static> =
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: None,
        workload_identity_provider: None,
        aws_region: None,
    };

#[derive(Clone, Copy)]
enum LockState {
    Held,
    Lost,
}

struct LockPort {
    acquired: bool,
    state: LockState,
}

impl SchedulerOwnerLockPort<u64> for LockPort {
    type Error = Infallible;

    /// Acquire the inert dedicated session once.
    fn try_acquire_owner(&mut self) -> Result<SchedulerOwnerLockAcquisition<u64>, Self::Error> {
        // a second acquisition cannot replace the retained test session
        if self.acquired {
            return Ok(SchedulerOwnerLockAcquisition::NotAcquired);
        }
        self.acquired = true;
        Ok(SchedulerOwnerLockAcquisition::Acquired {
            session: EPOCH.get(),
            epoch: EPOCH,
        })
    }

    /// Return the explicitly configured observation without inferring from time.
    fn observe_owner(
        &mut self,
        owner: SchedulerOwnerSession<'_, u64>,
    ) -> Result<SchedulerOwnerLockObservation, Self::Error> {
        assert_eq!(*owner.session(), EPOCH.get());
        Ok(match self.state {
            LockState::Held => SchedulerOwnerLockObservation::Held,
            LockState::Lost => SchedulerOwnerLockObservation::Lost,
        })
    }

    /// Release only the exact inert session.
    fn release_owner(&mut self, owner: SchedulerOwnerSession<'_, u64>) -> Result<(), Self::Error> {
        assert_eq!(owner.epoch(), EPOCH);
        Ok(())
    }
}

struct Quarantine;

impl SchedulerEffectQuarantinePort<u64> for Quarantine {
    type Error = Infallible;

    /// Supply explicit effect-quarantine evidence without a provider.
    fn observe_effect_quarantine(
        &mut self,
        owner: SchedulerOwnerSession<'_, u64>,
        _previous_owner_epoch: Option<OwnerEpoch>,
    ) -> Result<SchedulerEffectQuarantineObservation, Self::Error> {
        assert_eq!(owner.epoch(), EPOCH);
        Ok(SchedulerEffectQuarantineObservation::Complete)
    }
}

#[derive(Default)]
struct Effects {
    stopped: Vec<(&'static str, OwnerEpoch)>,
}

impl SchedulerGenerationEffects for Effects {
    /// Record cooperative cancellation without running a task.
    fn abort_cooperative_scheduler(&mut self, epoch: OwnerEpoch) {
        self.stopped.push(("abort", epoch));
    }

    /// Record source cancellation without owning a timer.
    fn cancel_scheduler_sources(&mut self, epoch: OwnerEpoch) {
        self.stopped.push(("sources", epoch));
    }
}

impl ApplicationBackgroundDrainEffects for Effects {
    /// Poll one generation wait once against the caller's existing deadline.
    fn wait_background<'a>(
        &'a mut self,
        _scope: ApplicationBackgroundScope,
        mut wait: BackgroundWait<'a>,
        _deadline: Duration,
    ) -> impl Future<Output = bool> + Send + 'a {
        let mut context = Context::from_waker(Waker::noop());
        let ready = Pin::new(&mut wait).poll(&mut context).is_ready();
        core::future::ready(ready)
    }
}

#[derive(Default)]
struct Clock;

impl CurrentSchedulerStartupClock for Clock {
    type Error = Infallible;

    /// Return one deterministic monotonic registration time.
    fn monotonic_millis(&mut self) -> Result<u64, Self::Error> {
        Ok(10)
    }
}

impl CurrentSchedulerRegistrationUtcClock for Clock {
    type Error = Infallible;

    /// Give every recurring registration the same deterministic source horizon.
    fn utc_cutoff_millis(
        &mut self,
        _registration: CurrentSchedulerRegistration,
    ) -> Result<i64, Self::Error> {
        Ok(UTC)
    }
}

impl SchedulerOffsetSpanPort for Clock {
    type Error = Infallible;

    /// Return one exact UTC offset span without reading host timezone state.
    fn offset_spans(
        &mut self,
        request: SchedulerOffsetSpanRequest,
    ) -> Result<Vec<SchedulerUtcOffsetSpan>, Self::Error> {
        Ok(vec![SchedulerUtcOffsetSpan {
            start_utc_ms: request.start_utc_ms,
            end_utc_ms: request.end_utc_ms,
            offset_minutes: 0,
        }])
    }
}

/// Poll an inert fixture future that must settle immediately.
fn settled<F: Future>(future: F) -> F::Output {
    let mut future = Box::pin(future);
    let mut context = Context::from_waker(Waker::noop());
    // these tests inject no external wait source
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("inert runtime future did not settle"),
    }
}

/// Require one successful source step without imposing a debug bound on retained custody.
fn source_ok<T, E>(result: Result<T, E>) -> T {
    // source failures retain non-debuggable sealed work and must not occur in this fixture
    match result {
        Ok(value) => value,
        Err(_) => panic!("prepared scheduler source step failed"),
    }
}

/// Activate one real application controller through explicit inert evidence.
fn active_application() -> (ApplicationLifecycleControl<u64>, LockPort, Effects) {
    let mut application = ApplicationLifecycleControl::booting();
    application.complete_web_initialization().unwrap();
    let mut lock = LockPort {
        acquired: false,
        state: LockState::Held,
    };
    assert_eq!(
        application
            .observe_scheduler_acquisition(&mut lock)
            .unwrap(),
        SchedulerOwnerAcquisitionOutcome::AwaitingQuarantine { epoch: EPOCH }
    );
    assert_eq!(
        application
            .activate_scheduler_after_quarantine(&mut lock, &mut Quarantine, GOOGLE_OFF, HORIZON,)
            .unwrap(),
        SchedulerOwnerActivationOutcome::Activated { epoch: EPOCH }
    );
    (application, lock, Effects::default())
}

/// Drive the actual registration roster plus one deferred and recurring occurrence.
fn prepared_runtime(
    application: &mut ApplicationLifecycleControl<u64>,
    lock: &mut LockPort,
    effects: &mut Effects,
    ports: &mut DirectPorts,
) -> CurrentSchedulerApplicationRuntime {
    let mut runtime = CurrentSchedulerApplicationRuntime::default();
    let mut startup = Clock;
    let mut utc = Clock;
    let mut offsets = Clock;
    // register every source through the application generation boundary
    loop {
        let step = source_ok(
            runtime
                .drive_source_event(
                    application,
                    lock,
                    effects,
                    ports,
                    CurrentSchedulerDriveClocks {
                        startup: &mut startup,
                        utc: &mut utc,
                        offsets: &mut offsets,
                    },
                    CurrentSchedulerDriveEvent::RegisterNext,
                )
                .unwrap(),
        );
        // the explicit complete step closes this finite source loop
        if step
            == CurrentSchedulerDriveStep::Registration(
                CurrentSchedulerOwnerRegistrationStep::Complete,
            )
        {
            break;
        }
    }
    // deliver every already-fired deferred callback without creating timers
    loop {
        let step = source_ok(
            runtime
                .drive_source_event(
                    application,
                    lock,
                    effects,
                    ports,
                    CurrentSchedulerDriveClocks {
                        startup: &mut startup,
                        utc: &mut utc,
                        offsets: &mut offsets,
                    },
                    CurrentSchedulerDriveEvent::DueDeferred {
                        now_monotonic_ms: u64::MAX,
                    },
                )
                .unwrap(),
        );
        // absence proves all fired callbacks transferred exactly once
        if step == CurrentSchedulerDriveStep::Deferred(None) {
            break;
        }
    }
    let deadline = match source_ok(
        runtime
            .drive_source_event(
                application,
                lock,
                effects,
                ports,
                CurrentSchedulerDriveClocks {
                    startup: &mut startup,
                    utc: &mut utc,
                    offsets: &mut offsets,
                },
                CurrentSchedulerDriveEvent::NextRecurringDeadline,
            )
            .unwrap(),
    ) {
        CurrentSchedulerDriveStep::RecurringDeadline(Some(deadline)) => deadline,
        _ => panic!("registered source roster must expose a recurring deadline"),
    };
    let _ = source_ok(
        runtime
            .drive_source_event(
                application,
                lock,
                effects,
                ports,
                CurrentSchedulerDriveClocks {
                    startup: &mut startup,
                    utc: &mut utc,
                    offsets: &mut offsets,
                },
                CurrentSchedulerDriveEvent::DueRecurring {
                    now_utc_ms: deadline,
                },
            )
            .unwrap(),
    );
    runtime
}

/// Preserve the source FIFO and tracked/deferred lifetime classes through application admission.
#[test]
fn source_events_enter_one_runtime_fifo_without_lifetime_reclassification() {
    let (mut application, mut lock, mut effects) = active_application();
    let mut ports = DirectPorts::default();
    let runtime = prepared_runtime(&mut application, &mut lock, &mut effects, &mut ports);
    assert!(runtime.pending_len() > 2);
    let pending = runtime.into_pending();
    let names: Vec<_> = pending
        .iter()
        .map(|execution| execution.metadata().registration().name)
        .collect();
    assert_eq!(names.first().copied(), Some("warm scheduler caches"));
    assert!(
        pending
            .iter()
            .any(|execution| matches!(execution, CurrentSchedulerExecution::DeferredCallback(_)))
    );
    assert!(
        pending
            .iter()
            .any(|execution| matches!(execution, CurrentSchedulerExecution::Tracked(_)))
    );
    assert_eq!(ports.borrows(), &["seed"]);
}

/// Start one worker at a time in exactly the order accepted by the runtime FIFO.
#[test]
fn separately_signalled_worker_turns_preserve_fifo_order() {
    let (mut application, mut lock, mut effects) = active_application();
    let mut ports = DirectPorts::default();
    let mut runtime = prepared_runtime(&mut application, &mut lock, &mut effects, &mut ports);
    let expected: Vec<String> = {
        let (mut second_application, mut second_lock, mut second_effects) = active_application();
        let mut second_ports = DirectPorts::default();
        prepared_runtime(
            &mut second_application,
            &mut second_lock,
            &mut second_effects,
            &mut second_ports,
        )
        .into_pending()
        .iter()
        .map(|execution| execution.metadata().registration().name.into())
        .collect()
    };
    let mut inputs = AcquisitionInputs::default();
    let mut database = LeaseDatabase::default();
    let mut observed = Vec::new();
    // each explicit worker signal starts at most one oldest entry
    while !runtime.is_empty() {
        let start = runtime
            .start_worker_turn(
                &mut application,
                &mut lock,
                &mut effects,
                &mut inputs,
                &mut database,
                &mut ports,
            )
            .unwrap()
            .expect("pending runtime entry must yield one worker turn");
        observed.push(match &start {
            CurrentSchedulerExecutionStart::Tracked { metadata, .. }
            | CurrentSchedulerExecutionStart::DeferredCallback { metadata, .. } => {
                String::from(metadata.registration().name)
            }
        });
        drop(start);
    }
    assert_eq!(observed, expected);
}

/// Retain exact unstarted custody and perform no direct effect after owner loss.
#[test]
fn owner_loss_between_enqueue_and_start_returns_unstarted_custody() {
    let (mut application, mut lock, mut effects) = active_application();
    let mut ports = DirectPorts::default();
    let mut runtime = prepared_runtime(&mut application, &mut lock, &mut effects, &mut ports);
    let before_borrows = ports.borrows().len();
    lock.state = LockState::Lost;
    let mut inputs = AcquisitionInputs::default();
    let mut database = LeaseDatabase::default();
    let start = runtime
        .start_worker_turn(
            &mut application,
            &mut lock,
            &mut effects,
            &mut inputs,
            &mut database,
            &mut ports,
        )
        .unwrap()
        .expect("queued entry must retain an observed refusal");
    let CurrentSchedulerExecutionStart::Tracked {
        metadata,
        outcome: Err(failure),
    } = start
    else {
        panic!("first source entry must retain tracked custody on owner loss")
    };
    assert_eq!(metadata.registration().name, "warm scheduler caches");
    assert_eq!(
        failure.custody().metadata().registration().name,
        "warm scheduler caches"
    );
    assert_eq!(ports.borrows().len(), before_borrows);
}

/// Refuse a worker signal before dequeue when no active generation can be observed.
#[test]
fn closed_generation_refusal_leaves_runtime_queue_untouched() {
    let (mut application, mut lock, mut effects) = active_application();
    let mut ports = DirectPorts::default();
    let mut runtime = prepared_runtime(&mut application, &mut lock, &mut effects, &mut ports);
    let pending = runtime.pending_len();
    application
        .record_scheduler_owner_loss(EPOCH, &mut effects)
        .unwrap();
    let mut inputs = AcquisitionInputs::default();
    let mut database = LeaseDatabase::default();
    assert!(matches!(
        runtime.start_worker_turn(
            &mut application,
            &mut lock,
            &mut effects,
            &mut inputs,
            &mut database,
            &mut ports,
        ),
        Err(SchedulerGenerationInvariantError::Missing { .. })
    ));
    assert_eq!(runtime.pending_len(), pending);
}

/// Keep closed-generation drain pending until all queued tracked custody retires.
#[test]
fn bounded_generation_drain_waits_for_runtime_custody() {
    let (mut application, mut lock, mut effects) = active_application();
    let mut ports = DirectPorts::default();
    let runtime = prepared_runtime(&mut application, &mut lock, &mut effects, &mut ports);
    application
        .begin_scheduler_owner_stop(EPOCH, &mut effects)
        .unwrap();
    assert!(
        !settled(application.drain_scheduler_generation(Duration::from_secs(1), &mut effects,))
            .unwrap()
    );
    drop(runtime);
    assert!(
        settled(application.drain_scheduler_generation(Duration::from_secs(1), &mut effects,))
            .unwrap()
    );
    assert_eq!(effects.stopped, vec![("abort", EPOCH), ("sources", EPOCH)]);
}
