// verify sealed direct cleanup advances only through exact held statement receipts

use crate::{
    ad_exposure_cleanup::AD_EXPOSURE_CLEANUP_MAX_BATCHES,
    ad_exposure_cleanup_async::{
        AdExposureCleanupAsyncFailure, AdExposureCleanupAsyncObservation,
        AdExposureCleanupAsyncPhase, AdExposureCleanupAsyncSelection, AdExposureCleanupAsyncSubmit,
        AdExposureCleanupAsyncTerminal, AdExposureCleanupCountError, checked_deleted_total,
        select_ad_exposure_cleanup_async,
    },
    current_scheduler_direct_jobs::CurrentSchedulerDirectJob,
    current_scheduler_job_sink::CurrentSchedulerJobSource,
    current_scheduler_registrations::{RegistrationTiming, SchedulerMinute},
    persistence::ad_exposure_cleanup_sql::DELETE_EXPIRED_AD_EXPOSURES,
    schedule::TimeZone,
};

/// select one real sealed hourly cleanup source
fn selected_cleanup(
    epoch: u64,
) -> (
    SchedulerOwnership,
    crate::ad_exposure_cleanup_async::AdExposureCleanupAsync,
) {
    let ownership = active_scheduler(epoch);
    let work = recurring_direct(&ownership, "expired ad exposure cleanup");
    let AdExposureCleanupAsyncSelection::Accepted(actor) = select_ad_exposure_cleanup_async(work)
    else {
        panic!("real hourly cleanup source must select");
    };
    (ownership, actor)
}

/// perform one fake executor submit while checking its scoped statement view
fn submit_statement(
    actor: &mut crate::ad_exposure_cleanup_async::AdExposureCleanupAsync,
    ownership: &SchedulerOwnership,
) -> crate::ad_exposure_cleanup_async::AdExposureCleanupSubmittedStatement {
    let AdExposureCleanupAsyncSubmit::Submitted(submitted) = actor.submit_next(ownership, |view| {
        assert_eq!(view.limit(), AD_EXPOSURE_CLEANUP_BATCH_SIZE);
        assert_eq!(view.statement(), &DELETE_EXPIRED_AD_EXPOSURES);
        Ok::<(), &'static str>(())
    }) else {
        panic!("current owner must submit one statement");
    };
    submitted
}

/// exact source submits the accepted SQL once and a partial count terminates
#[test]
fn async_ad_exposure_cleanup_selects_real_source_and_stops_on_partial() {
    let (ownership, mut actor) = selected_cleanup(900);
    let metadata = actor.metadata();
    assert!(matches!(
        metadata.source(),
        CurrentSchedulerJobSource::Recurring { .. }
    ));
    assert!(matches!(
        metadata.registration().timing,
        RegistrationTiming::Scheduled(calendar)
            if calendar.hour.is_none()
                && calendar.minute == SchedulerMinute::Exact(45)
                && calendar.second == 0
                && calendar.time_zone == TimeZone::ServerLocal
    ));
    let mut submit_calls = 0;
    let AdExposureCleanupAsyncSubmit::Submitted(command) = actor.submit_next(&ownership, |view| {
        submit_calls += 1;
        assert_eq!(view.batch_index(), 0);
        assert_eq!(view.limit(), 5_000);
        assert_eq!(view.statement(), &DELETE_EXPIRED_AD_EXPOSURES);
        Ok::<(), &'static str>(())
    }) else {
        panic!("current owner must submit its first statement");
    };
    assert_eq!(submit_calls, 1);
    let mut overlapping_submits = 0;
    assert!(matches!(
        actor.submit_next(&ownership, |_| {
            overlapping_submits += 1;
            Ok::<(), &'static str>(())
        }),
        AdExposureCleanupAsyncSubmit::NotReady(AdExposureCleanupAsyncPhase::AwaitingStatement)
    ));
    assert_eq!(overlapping_submits, 0);
    let receipt = command.complete::<&'static str>(Ok(4_999));
    assert!(matches!(
        actor.observe_statement(&ownership, receipt),
        AdExposureCleanupAsyncObservation::Completed(result)
            if result.batches == 1
                && result.deleted == 4_999
                && !result.exhausted_batch_budget
    ));
    assert!(matches!(
        actor.submit_next(&ownership, |_| Ok::<(), &'static str>(())),
        AdExposureCleanupAsyncSubmit::NotReady(AdExposureCleanupAsyncPhase::Terminal)
    ));
}

/// full statements remain strictly sequential until the first partial result
#[test]
fn async_ad_exposure_cleanup_full_then_partial_preserves_order() {
    let (ownership, mut actor) = selected_cleanup(901);
    let first = submit_statement(&mut actor, &ownership);
    assert!(matches!(
        actor.observe_statement(&ownership, first.complete::<&'static str>(Ok(5_000))),
        AdExposureCleanupAsyncObservation::BatchCompleted {
            batch_index: 0,
            deleted_in_batch: 5_000,
            deleted_total: 5_000,
        }
    ));
    let second = submit_statement(&mut actor, &ownership);
    assert!(matches!(
        actor.observe_statement(&ownership, second.complete::<&'static str>(Ok(3))),
        AdExposureCleanupAsyncObservation::Completed(result)
            if result.batches == 2
                && result.deleted == 5_003
                && !result.exhausted_batch_budget
    ));
}

/// exactly twenty full statements exhaust the hourly budget
#[test]
fn async_ad_exposure_cleanup_twenty_full_statements_stop_at_cap() {
    let (ownership, mut actor) = selected_cleanup(902);
    // each successor is unavailable until the prior exact receipt is observed
    for batch in 0..AD_EXPOSURE_CLEANUP_MAX_BATCHES {
        let command = submit_statement(&mut actor, &ownership);
        let observation = actor.observe_statement(
            &ownership,
            command.complete::<&'static str>(Ok(u64::from(AD_EXPOSURE_CLEANUP_BATCH_SIZE))),
        );
        // only the twentieth full result closes the bounded callback
        if batch + 1 == AD_EXPOSURE_CLEANUP_MAX_BATCHES {
            assert!(matches!(
                observation,
                AdExposureCleanupAsyncObservation::Completed(result)
                    if result.batches == AD_EXPOSURE_CLEANUP_MAX_BATCHES
                        && result.deleted == 100_000
                        && result.exhausted_batch_budget
            ));
        } else {
            assert!(matches!(
                observation,
                AdExposureCleanupAsyncObservation::BatchCompleted { batch_index, .. }
                    if batch_index == batch
            ));
        }
    }
    assert_eq!(actor.phase(), AdExposureCleanupAsyncPhase::Terminal);
}

/// an unknown second statement outcome is recorded once without retry
#[test]
fn async_ad_exposure_cleanup_unknown_outcome_stops_without_retry() {
    let (ownership, mut actor) = selected_cleanup(903);
    let first = submit_statement(&mut actor, &ownership);
    assert!(matches!(
        actor.observe_statement(&ownership, first.complete::<&'static str>(Ok(5_000))),
        AdExposureCleanupAsyncObservation::BatchCompleted { .. }
    ));
    let second = submit_statement(&mut actor, &ownership);
    assert!(matches!(
        actor.observe_statement(
            &ownership,
            second.complete(Err::<u64, _>("commit outcome unknown")),
        ),
        AdExposureCleanupAsyncObservation::StatementFailed {
            batch_index: 1,
            deleted_before_failure: 5_000,
            source: "commit outcome unknown",
        }
    ));
    assert_eq!(
        actor.terminal(),
        Some(AdExposureCleanupAsyncTerminal::Failed(
            AdExposureCleanupAsyncFailure::StatementOutcomeUnknown {
                batch_index: 1,
                deleted_before_failure: 5_000,
            }
        ))
    );
    assert!(matches!(
        actor.submit_next(&ownership, |_| Ok::<(), &'static str>(())),
        AdExposureCleanupAsyncSubmit::NotReady(AdExposureCleanupAsyncPhase::Terminal)
    ));

    let (driver_ownership, mut driver_actor) = selected_cleanup(909);
    assert!(matches!(
        driver_actor.submit_next(&driver_ownership, |_| {
            Err::<(), _>("driver submit outcome unknown")
        }),
        AdExposureCleanupAsyncSubmit::DriverFailed {
            batch_index: 0,
            deleted_before_failure: 0,
            source: "driver submit outcome unknown",
        }
    ));
    assert_eq!(
        driver_actor.terminal(),
        Some(AdExposureCleanupAsyncTerminal::Failed(
            AdExposureCleanupAsyncFailure::SubmissionOutcomeUnknown {
                batch_index: 0,
                deleted_before_failure: 0,
            }
        ))
    );

    let (panic_ownership, mut panic_actor) = selected_cleanup(910);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = panic_actor
            .submit_next::<&'static str>(&panic_ownership, |_| panic!("fake submit panic"));
    }));
    assert!(panicked.is_err());
    assert_eq!(
        panic_actor.phase(),
        AdExposureCleanupAsyncPhase::AwaitingStatement
    );
    let mut replay_calls = 0;
    assert!(matches!(
        panic_actor.submit_next(&panic_ownership, |_| {
            replay_calls += 1;
            Ok::<(), &'static str>(())
        }),
        AdExposureCleanupAsyncSubmit::NotReady(AdExposureCleanupAsyncPhase::AwaitingStatement)
    ));
    assert_eq!(replay_calls, 0);
}

/// replacement ownership makes a held result observation-only with no successor
#[test]
fn async_ad_exposure_cleanup_replacement_owner_cannot_continue_held_work() {
    let (mut pre_submit_ownership, mut pre_submit_actor) = selected_cleanup(904);
    pre_submit_ownership
        .lose_owner(OwnerEpoch::new(904))
        .unwrap();
    pre_submit_ownership
        .finish_takeover_quarantine(OwnerEpoch::new(904))
        .unwrap();
    pre_submit_ownership.activate(OwnerEpoch::new(905)).unwrap();
    let mut denied_submit_calls = 0;
    assert!(matches!(
        pre_submit_actor.submit_next(&pre_submit_ownership, |_| {
            denied_submit_calls += 1;
            Ok::<(), &'static str>(())
        }),
        AdExposureCleanupAsyncSubmit::AuthorityLost(AdmissionError::EpochMismatch { .. })
    ));
    assert_eq!(denied_submit_calls, 0);

    let (mut ownership, mut actor) = selected_cleanup(906);
    let command = submit_statement(&mut actor, &ownership);
    ownership.lose_owner(OwnerEpoch::new(906)).unwrap();
    ownership
        .finish_takeover_quarantine(OwnerEpoch::new(906))
        .unwrap();
    ownership.activate(OwnerEpoch::new(907)).unwrap();
    assert!(matches!(
        actor.observe_statement(&ownership, command.complete::<&'static str>(Ok(5_000)),),
        AdExposureCleanupAsyncObservation::AuthorityLost {
            outcome: Ok(5_000),
            source: AdmissionError::EpochMismatch { .. },
        }
    ));
    assert!(matches!(
        actor.submit_next(&ownership, |_| Ok::<(), &'static str>(())),
        AdExposureCleanupAsyncSubmit::NotReady(AdExposureCleanupAsyncPhase::Terminal)
    ));
}

/// foreign receipts retain both actors' held statement custody
#[test]
fn async_ad_exposure_cleanup_rejects_foreign_receipt_without_clearing_join() {
    let (ownership, mut first_actor) = selected_cleanup(906);
    let (_, mut second_actor) = selected_cleanup(906);
    let first = submit_statement(&mut first_actor, &ownership);
    let second = submit_statement(&mut second_actor, &ownership);
    let AdExposureCleanupAsyncObservation::Rejected(second_receipt) =
        first_actor.observe_statement(&ownership, second.complete::<&'static str>(Ok(0)))
    else {
        panic!("foreign receipt must remain intact");
    };
    assert!(matches!(
        second_actor.observe_statement(&ownership, second_receipt),
        AdExposureCleanupAsyncObservation::Completed(_)
    ));
    assert!(matches!(
        first_actor.observe_statement(&ownership, first.complete::<&'static str>(Ok(0))),
        AdExposureCleanupAsyncObservation::Completed(_)
    ));
}

/// invalid and overflowing counts fail closed before later submission
#[test]
fn async_ad_exposure_cleanup_invalid_counts_fail_closed() {
    let (ownership, mut actor) = selected_cleanup(907);
    let command = submit_statement(&mut actor, &ownership);
    assert!(matches!(
        actor.observe_statement(&ownership, command.complete::<&'static str>(Ok(5_001)),),
        AdExposureCleanupAsyncObservation::InvalidCount(
            AdExposureCleanupAsyncFailure::CountOutOfRange {
                observed: 5_001,
                ..
            }
        )
    ));
    assert_eq!(
        checked_deleted_total(u64::MAX, 1),
        Err(AdExposureCleanupCountError::Overflow)
    );
    assert!(matches!(
        actor.submit_next(&ownership, |_| Ok::<(), &'static str>(())),
        AdExposureCleanupAsyncSubmit::NotReady(AdExposureCleanupAsyncPhase::Terminal)
    ));
}

/// adjacent direct work is returned unchanged and remains executable by its owner
#[test]
fn async_ad_exposure_cleanup_rejects_adjacent_direct_work_intact() {
    let ownership = active_scheduler(908);
    let work = recurring_direct(&ownership, "automatic leaderboard cleanup");
    let AdExposureCleanupAsyncSelection::Rejected(work) = select_ad_exposure_cleanup_async(work)
    else {
        panic!("automatic leaderboard cleanup must remain outside this actor");
    };
    assert_eq!(
        work.job(),
        CurrentSchedulerDirectJob::AutomaticLeaderboardCleanup(
            crate::automatic_leaderboard_cleanup::AutomaticLeaderboardCleanupInvocation::DailySchedule
        )
    );
    assert!(work.validate_original_owner(&ownership).is_ok());
}
