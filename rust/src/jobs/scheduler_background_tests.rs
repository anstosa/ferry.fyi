use super::*;
use crate::jobs::{
    current_scheduler_job_sink::tests::{
        AcquisitionInputs, DirectPorts, LeaseDatabase, active_scheduler, deferred_leaderboard,
        recurring_direct, synchronous_seed,
    },
    current_scheduler_registrations::GoogleMonitoringRegistrationConfig,
    current_scheduler_worker::CurrentSchedulerTrackedDirectDispatch,
    ownership::{OwnerEpoch, SchedulerState},
    scheduler_owner_control::{
        SchedulerEffectQuarantineObservation, SchedulerEffectQuarantinePort,
        SchedulerOwnerAcquisitionOutcome, SchedulerOwnerActivationOutcome,
        SchedulerOwnerLockAcquisition, SchedulerOwnerLockObservation, SchedulerOwnerSession,
    },
};
use std::{
    convert::Infallible,
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

const GOOGLE_OFF: GoogleMonitoringRegistrationConfig<'static> =
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: None,
        workload_identity_provider: None,
        aws_region: None,
    };
const HORIZON_UTC_MS: i64 = 1_800_000_000_000;

/// Select the next deterministic observation of the dedicated test session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LockObservation {
    Held,
    Lost,
}

/// Model one exact dedicated session without starting a database connection.
pub(crate) struct LockPort {
    epoch: OwnerEpoch,
    acquired: bool,
    observation: LockObservation,
}

impl SchedulerOwnerLockPort<u64> for LockPort {
    type Error = Infallible;

    /// Return the configured session exactly once.
    fn try_acquire_owner(&mut self) -> Result<SchedulerOwnerLockAcquisition<u64>, Self::Error> {
        // the inert fixture cannot reacquire its one dedicated session
        if self.acquired {
            return Ok(SchedulerOwnerLockAcquisition::NotAcquired);
        }
        self.acquired = true;
        Ok(SchedulerOwnerLockAcquisition::Acquired {
            session: self.epoch.get(),
            epoch: self.epoch,
        })
    }

    /// Reobserve only the exact acquired session selected by the fixture.
    fn observe_owner(
        &mut self,
        owner: SchedulerOwnerSession<'_, u64>,
    ) -> Result<SchedulerOwnerLockObservation, Self::Error> {
        assert_eq!(*owner.session(), self.epoch.get());
        assert_eq!(owner.epoch(), self.epoch);
        // map the fixture state without inferring ownership from the epoch
        Ok(match self.observation {
            LockObservation::Held => SchedulerOwnerLockObservation::Held,
            LockObservation::Lost => SchedulerOwnerLockObservation::Lost,
        })
    }

    /// Release the exact inert session without external effects.
    fn release_owner(&mut self, owner: SchedulerOwnerSession<'_, u64>) -> Result<(), Self::Error> {
        assert_eq!(*owner.session(), self.epoch.get());
        Ok(())
    }
}

/// Report complete effect quarantine without external providers or persistence.
struct Quarantine;

impl SchedulerEffectQuarantinePort<u64> for Quarantine {
    type Error = Infallible;

    /// Admit the test generation after checking its exact session identity.
    fn observe_effect_quarantine(
        &mut self,
        owner: SchedulerOwnerSession<'_, u64>,
        _previous_owner_epoch: Option<OwnerEpoch>,
    ) -> Result<SchedulerEffectQuarantineObservation, Self::Error> {
        assert_eq!(*owner.session(), owner.epoch().get());
        Ok(SchedulerEffectQuarantineObservation::Complete)
    }
}

/// Construct an actual active controller around inert lock and quarantine ports.
pub(crate) fn active_control(epoch: u64) -> (SchedulerOwnerControl<u64>, LockPort) {
    let epoch = OwnerEpoch::new(epoch);
    let mut control = SchedulerOwnerControl::booting();
    control.mark_web_ready().unwrap();
    let mut lock = LockPort {
        epoch,
        acquired: false,
        observation: LockObservation::Held,
    };
    assert_eq!(
        control.observe_acquisition(&mut lock).unwrap(),
        SchedulerOwnerAcquisitionOutcome::AwaitingQuarantine { epoch }
    );
    assert_eq!(
        control
            .activate_after_quarantine(&mut lock, &mut Quarantine, GOOGLE_OFF, HORIZON_UTC_MS,)
            .unwrap(),
        SchedulerOwnerActivationOutcome::Activated { epoch }
    );
    (control, lock)
}

/// Classify a physical adapter failure before task ownership transfers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PhysicalError {
    DispatchFailed,
    OutcomeUnknown,
}

/// Retain accepted typed custody or return it intact on configured non-acceptance.
#[derive(Default)]
struct PhysicalSubmit {
    reject_tracked: bool,
    tracked: Vec<SchedulerBackgroundTrackedTask>,
    deferred: Vec<SchedulerUntrackedDeferredCallback>,
}

impl SchedulerBackgroundPhysicalSubmit for PhysicalSubmit {
    type Error = PhysicalError;

    /// Accept or return one exact drain-owned task without starting a worker.
    fn submit_tracked(
        &mut self,
        task: SchedulerBackgroundTrackedTask,
    ) -> Result<(), SchedulerPhysicalSubmitFailure<Self::Error, SchedulerBackgroundTrackedTask>>
    {
        // configured non-acceptance retains local custody and exposes no retry method
        if self.reject_tracked {
            return Err(SchedulerPhysicalSubmitFailure::not_accepted(
                PhysicalError::DispatchFailed,
                task,
            ));
        }
        self.tracked.push(task);
        Ok(())
    }

    /// Accept one exact timer-owned callback without starting a timer.
    fn submit_untracked_deferred(
        &mut self,
        callback: SchedulerUntrackedDeferredCallback,
    ) -> Result<(), SchedulerPhysicalSubmitFailure<Self::Error, SchedulerUntrackedDeferredCallback>>
    {
        self.deferred.push(callback);
        Ok(())
    }
}

/// Poll one closed generation and report its current drain state.
fn poll_drain(owner: &mut SchedulerBackgroundGeneration) -> Poll<()> {
    let mut wait = owner
        .drained()
        .expect("test generation must already be closed");
    let mut context = Context::from_waker(Waker::noop());
    Pin::new(&mut wait).poll(&mut context)
}

/// Run the synchronous seed inside the already-observed dispatcher callback without nesting.
#[test]
fn synchronous_seed_uses_dispatcher_scoped_ownership() {
    let source = active_scheduler(3_001);
    let work = synchronous_seed(&source);
    let admission = SchedulerBackgroundGeneration::new(OwnerEpoch::new(3_001));
    let (mut control, mut lock) = active_control(3_001);
    let (ports, physical) = control
        .with_observed_dispatch(
            &mut lock,
            |_| {},
            |ownership, _dispatch| {
                let mut submission = SchedulerBackgroundSubmission::new(
                    ownership,
                    DirectPorts::default(),
                    admission.gate(),
                    PhysicalSubmit::default(),
                )
                .unwrap();
                assert!(submission.run_synchronous(work).is_ok());
                submission.into_parts()
            },
        )
        .unwrap();
    assert_eq!(ports.borrows(), ["seed"]);
    assert!(physical.tracked.is_empty());
    assert!(physical.deferred.is_empty());
}

/// Keep a tracked permit alive through actual observed actor dispatch and final retirement.
#[test]
fn tracked_actor_custody_holds_generation_permit_until_completion() {
    let source = active_scheduler(3_002);
    let work = CurrentSchedulerTrackedWork::Direct(recurring_direct(
        &source,
        "expired ad exposure cleanup",
    ));
    let mut admission = SchedulerBackgroundGeneration::new(OwnerEpoch::new(3_002));
    let (mut control, mut lock) = active_control(3_002);
    let (mut ports, mut physical) = control
        .with_observed_ownership(
            &mut lock,
            |_| {},
            |ownership| {
                let mut submission = SchedulerBackgroundSubmission::new(
                    ownership,
                    DirectPorts::default(),
                    admission.gate(),
                    PhysicalSubmit::default(),
                )
                .unwrap();
                assert!(submission.submit_tracked(work).is_ok());
                submission.into_parts()
            },
        )
        .unwrap();
    let task = physical.tracked.pop().unwrap();
    let mut inputs = AcquisitionInputs::default();
    let mut database = LeaseDatabase::default();
    let mut observation = SchedulerBackgroundOwnerObservation::new(
        &mut control,
        &mut lock,
        |ownership: &SchedulerOwnership| admission.close_observed(ownership).unwrap(),
    );
    let Ok(SchedulerBackgroundTrackedStart::Dispatched(custody)) =
        task.start(&mut observation, &mut inputs, &mut database, &mut ports)
    else {
        panic!("accepted tracked work must select its actual actor");
    };
    assert!(matches!(
        custody.dispatch(),
        CurrentSchedulerTrackedWorkerDispatch::Direct(
            CurrentSchedulerTrackedDirectDispatch::AdExposureCleanup(_)
        )
    ));
    control
        .record_owner_loss(OwnerEpoch::new(3_002), |ownership| {
            admission.close_observed(ownership).unwrap();
        })
        .unwrap();
    assert!(custody.cancellation_requested());
    assert!(poll_drain(&mut admission).is_pending());
    drop(custody);
    assert!(poll_drain(&mut admission).is_ready());
}

/// Preserve untouched tracked work when generation closure wins before worker start.
#[test]
fn closed_generation_cancels_queued_task_without_owner_observation() {
    let source = active_scheduler(3_003);
    let work = CurrentSchedulerTrackedWork::Direct(recurring_direct(
        &source,
        "automatic leaderboard cleanup",
    ));
    let metadata = work.metadata();
    let mut admission = SchedulerBackgroundGeneration::new(OwnerEpoch::new(3_003));
    let (mut control, mut lock) = active_control(3_003);
    let (mut ports, mut physical) = control
        .with_observed_ownership(
            &mut lock,
            |_| {},
            |ownership| {
                let mut submission = SchedulerBackgroundSubmission::new(
                    ownership,
                    DirectPorts::default(),
                    admission.gate(),
                    PhysicalSubmit::default(),
                )
                .unwrap();
                assert!(submission.submit_tracked(work).is_ok());
                submission.into_parts()
            },
        )
        .unwrap();
    let task = physical.tracked.pop().unwrap();
    control
        .record_owner_loss(OwnerEpoch::new(3_003), |ownership| {
            admission.close_observed(ownership).unwrap();
        })
        .unwrap();
    let mut observation = SchedulerBackgroundOwnerObservation::new(
        &mut control,
        &mut lock,
        |ownership: &SchedulerOwnership| admission.close_observed(ownership).unwrap(),
    );
    let mut inputs = AcquisitionInputs::default();
    let mut database = LeaseDatabase::default();
    let Ok(SchedulerBackgroundTrackedStart::Cancelled(task)) =
        task.start(&mut observation, &mut inputs, &mut database, &mut ports)
    else {
        panic!("closed generation must retain exact queued work");
    };
    assert_eq!(task.metadata(), metadata);
    assert!(ports.borrows().is_empty());
    assert!(poll_drain(&mut admission).is_pending());
    drop(task);
    assert!(poll_drain(&mut admission).is_ready());
}

/// Retain exact task custody and its permit when physical submission rejects it.
#[test]
fn failed_physical_tracked_submission_retains_work_and_drain_custody() {
    let source = active_scheduler(3_004);
    let work = CurrentSchedulerTrackedWork::Direct(recurring_direct(
        &source,
        "supporter reconciliation recovery",
    ));
    let metadata = work.metadata();
    let mut admission = SchedulerBackgroundGeneration::new(OwnerEpoch::new(3_004));
    let (mut control, mut lock) = active_control(3_004);
    let failure = control
        .with_observed_ownership(
            &mut lock,
            |_| {},
            |ownership| {
                let mut submission = SchedulerBackgroundSubmission::new(
                    ownership,
                    DirectPorts::default(),
                    admission.gate(),
                    PhysicalSubmit {
                        reject_tracked: true,
                        ..PhysicalSubmit::default()
                    },
                )
                .unwrap();
                let Err(SchedulerBackgroundSubmissionError::TrackedPhysical(failure)) =
                    submission.submit_tracked(work)
                else {
                    panic!("configured physical rejection must preserve task custody");
                };
                failure
            },
        )
        .unwrap();
    assert_eq!(failure.source(), &PhysicalError::DispatchFailed);
    assert_eq!(failure.custody().unwrap().metadata(), metadata);
    let unknown: SchedulerPhysicalSubmitFailure<PhysicalError, SchedulerBackgroundTrackedTask> =
        SchedulerPhysicalSubmitFailure::outcome_unknown(PhysicalError::OutcomeUnknown);
    assert!(unknown.custody().is_none());
    control
        .record_owner_loss(OwnerEpoch::new(3_004), |ownership| {
            admission.close_observed(ownership).unwrap();
        })
        .unwrap();
    assert!(failure.custody().unwrap().cancellation_requested());
    assert!(poll_drain(&mut admission).is_pending());
    drop(failure);
    assert!(poll_drain(&mut admission).is_ready());
}

/// Keep the deferred callback timer-owned and retain it when live lock observation fails.
#[test]
fn deferred_callback_is_untracked_and_requires_live_owner_observation() {
    let source = active_scheduler(3_005);
    let work = deferred_leaderboard(&source);
    let metadata = work.metadata();
    let mut admission = SchedulerBackgroundGeneration::new(OwnerEpoch::new(3_005));
    let (mut control, mut lock) = active_control(3_005);
    let (mut ports, mut physical) = control
        .with_observed_ownership(
            &mut lock,
            |_| {},
            |ownership| {
                let mut submission = SchedulerBackgroundSubmission::new(
                    ownership,
                    DirectPorts::default(),
                    admission.gate(),
                    PhysicalSubmit::default(),
                )
                .unwrap();
                assert!(submission.submit_untracked_deferred(work).is_ok());
                submission.into_parts()
            },
        )
        .unwrap();
    let callback = physical.deferred.pop().unwrap();
    assert_eq!(callback.metadata(), metadata);
    lock.observation = LockObservation::Lost;
    let mut observation = SchedulerBackgroundOwnerObservation::new(
        &mut control,
        &mut lock,
        |ownership: &SchedulerOwnership| admission.close_observed(ownership).unwrap(),
    );
    let Err(failure) = callback.fire(&mut observation, &mut ports) else {
        panic!("lost physical owner must retain the deferred callback before effects");
    };
    assert_eq!(failure.custody().metadata(), metadata);
    assert!(matches!(
        failure.source(),
        SchedulerOwnerBoundaryError::OwnerLost { .. }
    ));
    assert_eq!(control.state(), SchedulerState::SchedulerLost);
    assert!(ports.borrows().is_empty());
    assert!(poll_drain(&mut admission).is_ready());
}

/// Refuse new workers and timers after exact generation closure before physical submission.
#[test]
fn closed_gate_retains_both_lifetime_categories_before_physical_submit() {
    let ownership = active_scheduler(3_006);
    let tracked = CurrentSchedulerTrackedWork::Direct(recurring_direct(
        &ownership,
        "supporter action window cleanup",
    ));
    let tracked_metadata = tracked.metadata();
    let deferred = deferred_leaderboard(&ownership);
    let deferred_metadata = deferred.metadata();
    let admission = SchedulerBackgroundGeneration::new(OwnerEpoch::new(3_006));
    assert_eq!(
        admission.close_observed(&ownership),
        Err(SchedulerBackgroundGenerationCloseError::OwnerStillActive {
            epoch: OwnerEpoch::new(3_006),
        })
    );
    let mut closed = ownership;
    closed.lose_owner(OwnerEpoch::new(3_006)).unwrap();
    admission.close_observed(&closed).unwrap();
    assert!(matches!(
        SchedulerBackgroundSubmission::new(
            &closed,
            DirectPorts::default(),
            admission.gate(),
            PhysicalSubmit::default(),
        ),
        Err(SchedulerBackgroundSubmissionBindError::Inactive(
            SchedulerState::SchedulerLost
        ))
    ));
    let wrong_generation = SchedulerBackgroundGeneration::new(OwnerEpoch::new(3_007));
    assert!(matches!(
        SchedulerBackgroundSubmission::new(
            &ownership,
            DirectPorts::default(),
            wrong_generation.gate(),
            PhysicalSubmit::default(),
        ),
        Err(
            SchedulerBackgroundSubmissionBindError::GenerationMismatch {
                gate,
                observed: Some(observed),
            }
        ) if gate == OwnerEpoch::new(3_007) && observed == OwnerEpoch::new(3_006)
    ));
    let mut submission = SchedulerBackgroundSubmission::new(
        &ownership,
        DirectPorts::default(),
        admission.gate(),
        PhysicalSubmit::default(),
    )
    .unwrap();
    let Err(SchedulerBackgroundSubmissionError::TrackedAdmissionClosed(work)) =
        submission.submit_tracked(tracked)
    else {
        panic!("closed gate must retain tracked work before physical submit");
    };
    assert_eq!(work.metadata(), tracked_metadata);
    let Err(SchedulerBackgroundSubmissionError::DeferredAdmissionClosed(work)) =
        submission.submit_untracked_deferred(deferred)
    else {
        panic!("closed gate must retain deferred work before timer submit");
    };
    assert_eq!(work.metadata(), deferred_metadata);
    let (_, physical) = submission.into_parts();
    assert!(physical.tracked.is_empty());
    assert!(physical.deferred.is_empty());
}
