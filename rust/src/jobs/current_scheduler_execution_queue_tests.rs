//! Verify actual scheduler output transfers to one typed FIFO custody owner.

use super::*;
use crate::{
    current_scheduler_job_sink::{
        CurrentSchedulerJobSubmission, CurrentSchedulerTrackedWork,
        tests::{DirectPorts, active_scheduler, deferred_leaderboard, recurring_direct},
    },
    jobs::scheduler_background::{SchedulerBackgroundGeneration, SchedulerBackgroundSubmission},
    ownership::OwnerEpoch,
};
use core::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

/// Poll one already-closed scheduler generation without starting an async runtime.
fn poll_drain(generation: &mut SchedulerBackgroundGeneration) -> Poll<()> {
    let mut wait = generation
        .drained()
        .expect("test generation must already be closed");
    let mut context = Context::from_waker(Waker::noop());
    Pin::new(&mut wait).poll(&mut context)
}

/// Keep actual dispatcher outputs in their original cross-lifetime submission order.
#[test]
fn actual_scheduler_outputs_enter_one_fifo() {
    let ownership = active_scheduler(5_001);
    let generation = SchedulerBackgroundGeneration::new(OwnerEpoch::new(5_001));
    let exposure = recurring_direct(&ownership, "expired ad exposure cleanup");
    let deferred = deferred_leaderboard(&ownership);
    let supporter = recurring_direct(&ownership, "supporter reconciliation recovery");
    let mut submission = SchedulerBackgroundSubmission::new(
        &ownership,
        DirectPorts::default(),
        generation.gate(),
        CurrentSchedulerExecutionQueue::default(),
    )
    .unwrap();

    assert!(
        submission
            .submit_tracked(CurrentSchedulerTrackedWork::Direct(exposure))
            .is_ok()
    );
    assert!(submission.submit_untracked_deferred(deferred).is_ok());
    assert!(
        submission
            .submit_tracked(CurrentSchedulerTrackedWork::Direct(supporter))
            .is_ok()
    );

    let (_, mut queue) = submission.into_parts();
    assert_eq!(queue.len(), 3);
    let first = queue.pop_front().unwrap();
    let second = queue.pop_front().unwrap();
    let third = queue.pop_front().unwrap();
    assert_eq!(
        first.metadata().registration().name,
        "expired ad exposure cleanup"
    );
    assert!(matches!(first, CurrentSchedulerExecution::Tracked(_)));
    assert_eq!(
        second.metadata().registration().name,
        "automatic leaderboard cleanup"
    );
    assert!(matches!(
        second,
        CurrentSchedulerExecution::DeferredCallback(_)
    ));
    assert_eq!(
        third.metadata().registration().name,
        "supporter reconciliation recovery"
    );
    assert!(matches!(third, CurrentSchedulerExecution::Tracked(_)));
    assert!(queue.is_empty());
}

/// Hold the generation drain permit until queued tracked custody leaves its final owner.
#[test]
fn queued_tracked_execution_remains_in_generation_drain() {
    let mut ownership = active_scheduler(5_002);
    let work = recurring_direct(&ownership, "expired ad exposure cleanup");
    let mut generation = SchedulerBackgroundGeneration::new(OwnerEpoch::new(5_002));
    let mut submission = SchedulerBackgroundSubmission::new(
        &ownership,
        DirectPorts::default(),
        generation.gate(),
        CurrentSchedulerExecutionQueue::default(),
    )
    .unwrap();
    assert!(
        submission
            .submit_tracked(CurrentSchedulerTrackedWork::Direct(work))
            .is_ok()
    );
    let (_, mut queue) = submission.into_parts();

    ownership.lose_owner(OwnerEpoch::new(5_002)).unwrap();
    generation.close_observed(&ownership).unwrap();
    assert!(poll_drain(&mut generation).is_pending());
    let retained = queue.pop_front().unwrap();
    assert!(matches!(retained, CurrentSchedulerExecution::Tracked(_)));
    assert!(poll_drain(&mut generation).is_pending());
    drop(retained);
    assert!(poll_drain(&mut generation).is_ready());
}

/// Transfer all pending custody without cloning or reclassifying scheduler executions.
#[test]
fn pending_transfer_preserves_exact_variants_and_order() {
    let ownership = active_scheduler(5_003);
    let generation = SchedulerBackgroundGeneration::new(OwnerEpoch::new(5_003));
    let tracked = recurring_direct(&ownership, "supporter action window cleanup");
    let deferred = deferred_leaderboard(&ownership);
    let mut submission = SchedulerBackgroundSubmission::new(
        &ownership,
        DirectPorts::default(),
        generation.gate(),
        CurrentSchedulerExecutionQueue::default(),
    )
    .unwrap();
    assert!(
        submission
            .submit_tracked(CurrentSchedulerTrackedWork::Direct(tracked))
            .is_ok()
    );
    assert!(submission.submit_untracked_deferred(deferred).is_ok());

    let (_, queue) = submission.into_parts();
    let mut pending = queue.into_pending();
    assert!(matches!(
        pending.pop_front().unwrap(),
        CurrentSchedulerExecution::Tracked(_)
    ));
    assert!(matches!(
        pending.pop_front().unwrap(),
        CurrentSchedulerExecution::DeferredCallback(_)
    ));
    assert!(pending.is_empty());
}

/// The oldest queued work reaches the actual observed worker with its original custody.
#[test]
fn queue_starts_tracked_and_deferred_owners_in_order() {
    use crate::jobs::{
        current_scheduler_job_sink::tests::{AcquisitionInputs, LeaseDatabase},
        current_scheduler_worker::{
            CurrentSchedulerImmediateDirectDispatch, CurrentSchedulerTrackedDirectDispatch,
            CurrentSchedulerTrackedWorkerDispatch,
        },
        scheduler_background::{SchedulerBackgroundTrackedStart, tests::active_control},
    };
    let source = active_scheduler(5_004);
    let generation = SchedulerBackgroundGeneration::new(OwnerEpoch::new(5_004));
    let (mut control, mut lock) = active_control(5_004);
    let tracked = recurring_direct(&source, "expired ad exposure cleanup");
    let deferred = deferred_leaderboard(&source);
    let (mut ports, mut queue) = control
        .with_observed_ownership(
            &mut lock,
            |_| {},
            |ownership| {
                let mut submission = SchedulerBackgroundSubmission::new(
                    ownership,
                    DirectPorts::default(),
                    generation.gate(),
                    CurrentSchedulerExecutionQueue::default(),
                )
                .unwrap();
                assert!(
                    submission
                        .submit_tracked(CurrentSchedulerTrackedWork::Direct(tracked))
                        .is_ok()
                );
                assert!(submission.submit_untracked_deferred(deferred).is_ok());
                submission.into_parts()
            },
        )
        .unwrap();
    let mut inputs = AcquisitionInputs::default();
    let mut database = LeaseDatabase::default();
    let mut observation = SchedulerBackgroundOwnerObservation::new(
        &mut control,
        &mut lock,
        |ownership: &SchedulerOwnership| generation.close_observed(ownership).unwrap(),
    );
    let Some(CurrentSchedulerExecutionStart::Tracked {
        metadata,
        outcome: Ok(SchedulerBackgroundTrackedStart::Dispatched(custody)),
    }) = queue.start_next(&mut observation, &mut inputs, &mut database, &mut ports)
    else {
        panic!("tracked queue entry did not dispatch")
    };
    assert_eq!(metadata.registration().name, "expired ad exposure cleanup");
    assert!(matches!(
        custody.dispatch(),
        CurrentSchedulerTrackedWorkerDispatch::Direct(
            CurrentSchedulerTrackedDirectDispatch::AdExposureCleanup(_)
        )
    ));
    assert_eq!(queue.len(), 1);
    let Some(CurrentSchedulerExecutionStart::DeferredCallback {
        metadata,
        outcome: Ok(CurrentSchedulerImmediateDirectDispatch::Completed { .. }),
    }) = queue.start_next(&mut observation, &mut inputs, &mut database, &mut ports)
    else {
        panic!("deferred callback did not execute")
    };
    assert_eq!(
        metadata.registration().name,
        "automatic leaderboard cleanup"
    );
    assert!(
        queue
            .start_next(&mut observation, &mut inputs, &mut database, &mut ports)
            .is_none()
    );
    drop(custody);
}
