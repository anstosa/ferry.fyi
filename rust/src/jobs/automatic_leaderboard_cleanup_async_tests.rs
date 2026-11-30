// verify sealed automatic cleanup advances only through exact held unit receipts

use crate::{
    automatic_leaderboard_cleanup::{
        AutomaticLeaderboardCleanupInvocation as CleanupInvocation,
        AutomaticLeaderboardCleanupOutcome,
    },
    automatic_leaderboard_cleanup_async::{
        AutomaticLeaderboardCleanupAsync, AutomaticLeaderboardCleanupAsyncFailure,
        AutomaticLeaderboardCleanupAsyncObservation, AutomaticLeaderboardCleanupAsyncPhase,
        AutomaticLeaderboardCleanupAsyncSelection, AutomaticLeaderboardCleanupAsyncSubmit,
        AutomaticLeaderboardCleanupAsyncTerminal, AutomaticLeaderboardCleanupCompletedSteps,
        AutomaticLeaderboardCleanupSubmittedUnit, AutomaticLeaderboardCleanupUnit,
        AutomaticLeaderboardCleanupUnitOutcome, select_automatic_leaderboard_cleanup_async,
    },
    current_scheduler_direct_jobs::CurrentSchedulerDirectJob,
    current_scheduler_job_sink::CurrentSchedulerJobSource,
    current_scheduler_registrations::{RegistrationTiming, SchedulerMinute},
    schedule::TimeZone,
};

/// select one real sealed cleanup source
fn selected_automatic_cleanup(
    epoch: u64,
    invocation: CleanupInvocation,
) -> (SchedulerOwnership, AutomaticLeaderboardCleanupAsync) {
    let ownership = active_scheduler(epoch);
    // deferred and daily occurrences must come through their distinct real source lanes
    let work = match invocation {
        CleanupInvocation::DeferredStartup => deferred_leaderboard(&ownership),
        CleanupInvocation::DailySchedule => {
            recurring_direct(&ownership, "automatic leaderboard cleanup")
        }
    };
    let AutomaticLeaderboardCleanupAsyncSelection::Accepted(actor) =
        select_automatic_leaderboard_cleanup_async(work)
    else {
        panic!("real automatic cleanup source must select");
    };
    (ownership, actor)
}

/// perform one fake aggregate effect submit while checking its ordered unit
fn submit_automatic_cleanup_unit(
    actor: &mut AutomaticLeaderboardCleanupAsync,
    ownership: &SchedulerOwnership,
    expected: AutomaticLeaderboardCleanupUnit,
) -> AutomaticLeaderboardCleanupSubmittedUnit {
    let AutomaticLeaderboardCleanupAsyncSubmit::Submitted(submitted) =
        actor.submit_next(ownership, |view| {
            assert_eq!(view.unit(), expected);
            Ok::<(), &'static str>(())
        })
    else {
        panic!("current owner must submit one cleanup unit");
    };
    submitted
}

/// exact daily source completes aggregate units in source order
#[test]
fn async_automatic_leaderboard_cleanup_daily_completes_in_exact_order() {
    let (ownership, mut actor) =
        selected_automatic_cleanup(1_200, CleanupInvocation::DailySchedule);
    let metadata = actor.metadata();
    assert_eq!(actor.invocation(), CleanupInvocation::DailySchedule);
    assert!(matches!(
        metadata.source(),
        CurrentSchedulerJobSource::Recurring { .. }
    ));
    assert!(matches!(
        metadata.registration().timing,
        RegistrationTiming::Scheduled(calendar)
            if calendar.hour == Some(3)
                && calendar.minute == SchedulerMinute::Exact(30)
                && calendar.second == 0
                && calendar.time_zone == TimeZone::ServerLocal
    ));

    let receipts = submit_automatic_cleanup_unit(
        &mut actor,
        &ownership,
        AutomaticLeaderboardCleanupUnit::Receipts,
    );
    assert!(matches!(
        actor.observe_result(
            &ownership,
            receipts.complete(AutomaticLeaderboardCleanupUnitOutcome::Completed(7)),
        ),
        AutomaticLeaderboardCleanupAsyncObservation::UnitCompleted {
            unit: AutomaticLeaderboardCleanupUnit::Receipts,
            result,
        } if result.count == 7
            && result.outcome == AutomaticLeaderboardCleanupOutcome::Completed
    ));

    let enrollments = submit_automatic_cleanup_unit(
        &mut actor,
        &ownership,
        AutomaticLeaderboardCleanupUnit::Enrollments,
    );
    assert!(matches!(
        actor.observe_result(
            &ownership,
            enrollments.complete(AutomaticLeaderboardCleanupUnitOutcome::Failed),
        ),
        AutomaticLeaderboardCleanupAsyncObservation::UnitCompleted {
            unit: AutomaticLeaderboardCleanupUnit::Enrollments,
            result,
        } if result.count == 0
            && result.outcome == AutomaticLeaderboardCleanupOutcome::Failed
    ));

    let configurations = submit_automatic_cleanup_unit(
        &mut actor,
        &ownership,
        AutomaticLeaderboardCleanupUnit::Configurations,
    );
    let AutomaticLeaderboardCleanupAsyncObservation::Completed { invocation, result } = actor
        .observe_result(
            &ownership,
            configurations.complete(AutomaticLeaderboardCleanupUnitOutcome::Completed(3)),
        )
    else {
        panic!("third certain result must complete the aggregate cleanup");
    };
    assert_eq!(invocation, CleanupInvocation::DailySchedule);
    assert_eq!(result.receipts.count, 7);
    assert_eq!(result.enrollments.count, 0);
    assert_eq!(
        result.enrollments.outcome,
        AutomaticLeaderboardCleanupOutcome::Failed
    );
    assert_eq!(result.configs.count, 3);
    assert_eq!(result.telemetry().receipt_count, 7);
    assert_eq!(
        actor.terminal(),
        Some(AutomaticLeaderboardCleanupAsyncTerminal::Completed { invocation, result })
    );
}

/// deferred startup retains its distinct untracked fired-task metadata
#[test]
fn async_automatic_leaderboard_cleanup_deferred_source_remains_distinct() {
    let (ownership, mut actor) =
        selected_automatic_cleanup(1_201, CleanupInvocation::DeferredStartup);
    let metadata = actor.metadata();
    assert_eq!(actor.invocation(), CleanupInvocation::DeferredStartup);
    assert!(matches!(
        metadata.source(),
        CurrentSchedulerJobSource::Startup {
            execution: CurrentSchedulerStartupExecution::UntrackedDeferredCallback,
        }
    ));
    assert!(matches!(
        metadata.registration().timing,
        RegistrationTiming::Deferred {
            delay_ms: 60_000,
            tracked: true,
            unref: true,
        }
    ));
    let submitted = submit_automatic_cleanup_unit(
        &mut actor,
        &ownership,
        AutomaticLeaderboardCleanupUnit::Receipts,
    );
    assert!(matches!(
        actor.observe_result(
            &ownership,
            submitted.complete(AutomaticLeaderboardCleanupUnitOutcome::Completed(0)),
        ),
        AutomaticLeaderboardCleanupAsyncObservation::UnitCompleted {
            unit: AutomaticLeaderboardCleanupUnit::Receipts,
            ..
        }
    ));
}

/// an outstanding join prevents overlapping or out-of-order effects
#[test]
fn async_automatic_leaderboard_cleanup_allows_only_one_ordered_handoff() {
    let (ownership, mut actor) =
        selected_automatic_cleanup(1_202, CleanupInvocation::DailySchedule);
    let receipts = submit_automatic_cleanup_unit(
        &mut actor,
        &ownership,
        AutomaticLeaderboardCleanupUnit::Receipts,
    );
    let mut overlap_calls = 0;
    assert!(matches!(
        actor.submit_next(&ownership, |_| {
            overlap_calls += 1;
            Ok::<(), &'static str>(())
        }),
        AutomaticLeaderboardCleanupAsyncSubmit::NotReady(
            AutomaticLeaderboardCleanupAsyncPhase::AwaitingResult(
                AutomaticLeaderboardCleanupUnit::Receipts
            )
        )
    ));
    assert_eq!(overlap_calls, 0);
    assert!(matches!(
        actor.observe_result(
            &ownership,
            receipts.complete(AutomaticLeaderboardCleanupUnitOutcome::Completed(1)),
        ),
        AutomaticLeaderboardCleanupAsyncObservation::UnitCompleted { .. }
    ));
    assert_eq!(
        actor.phase(),
        AutomaticLeaderboardCleanupAsyncPhase::Ready(AutomaticLeaderboardCleanupUnit::Enrollments)
    );
}

/// ambiguous submission and result outcomes stop without another unit
#[test]
fn async_automatic_leaderboard_cleanup_ambiguity_is_terminal_no_retry() {
    let (ownership, mut result_actor) =
        selected_automatic_cleanup(1_203, CleanupInvocation::DailySchedule);
    let submitted = submit_automatic_cleanup_unit(
        &mut result_actor,
        &ownership,
        AutomaticLeaderboardCleanupUnit::Receipts,
    );
    assert!(matches!(
        result_actor.observe_result(
            &ownership,
            submitted.complete(AutomaticLeaderboardCleanupUnitOutcome::OutcomeUnknown),
        ),
        AutomaticLeaderboardCleanupAsyncObservation::ResultFailed {
            unit: AutomaticLeaderboardCleanupUnit::Receipts,
        }
    ));
    assert_eq!(
        result_actor.terminal(),
        Some(AutomaticLeaderboardCleanupAsyncTerminal::Failed {
            completed: AutomaticLeaderboardCleanupCompletedSteps::None,
            failure: AutomaticLeaderboardCleanupAsyncFailure::ResultOutcomeUnknown {
                unit: AutomaticLeaderboardCleanupUnit::Receipts,
            },
        })
    );

    let (driver_ownership, mut driver_actor) =
        selected_automatic_cleanup(1_204, CleanupInvocation::DeferredStartup);
    assert!(matches!(
        driver_actor.submit_next(&driver_ownership, |_| {
            Err::<(), _>("submission outcome unknown")
        }),
        AutomaticLeaderboardCleanupAsyncSubmit::DriverFailed {
            unit: AutomaticLeaderboardCleanupUnit::Receipts,
        }
    ));
    let mut retry_calls = 0;
    assert!(matches!(
        driver_actor.submit_next(&driver_ownership, |_| {
            retry_calls += 1;
            Ok::<(), &'static str>(())
        }),
        AutomaticLeaderboardCleanupAsyncSubmit::NotReady(
            AutomaticLeaderboardCleanupAsyncPhase::Terminal
        )
    ));
    assert_eq!(retry_calls, 0);
}

/// a panicking submit remains held and cannot replay its uncertain effect
#[test]
fn async_automatic_leaderboard_cleanup_submit_panic_remains_held() {
    let (ownership, mut actor) =
        selected_automatic_cleanup(1_205, CleanupInvocation::DailySchedule);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = actor.submit_next::<&'static str>(&ownership, |_| panic!("fake submit panic"));
    }));
    assert!(panicked.is_err());
    assert_eq!(
        actor.phase(),
        AutomaticLeaderboardCleanupAsyncPhase::AwaitingResult(
            AutomaticLeaderboardCleanupUnit::Receipts
        )
    );
    let mut replay_calls = 0;
    assert!(matches!(
        actor.submit_next(&ownership, |_| {
            replay_calls += 1;
            Ok::<(), &'static str>(())
        }),
        AutomaticLeaderboardCleanupAsyncSubmit::NotReady(
            AutomaticLeaderboardCleanupAsyncPhase::AwaitingResult(
                AutomaticLeaderboardCleanupUnit::Receipts
            )
        )
    ));
    assert_eq!(replay_calls, 0);
}

/// replacement ownership blocks first and successor handoffs without effects
#[test]
fn async_automatic_leaderboard_cleanup_revalidates_before_every_handoff() {
    let (mut first_ownership, mut first_actor) =
        selected_automatic_cleanup(1_206, CleanupInvocation::DailySchedule);
    first_ownership.lose_owner(OwnerEpoch::new(1_206)).unwrap();
    first_ownership
        .finish_takeover_quarantine(OwnerEpoch::new(1_206))
        .unwrap();
    first_ownership.activate(OwnerEpoch::new(1_207)).unwrap();
    let mut denied_calls = 0;
    assert!(matches!(
        first_actor.submit_next(&first_ownership, |_| {
            denied_calls += 1;
            Ok::<(), &'static str>(())
        }),
        AutomaticLeaderboardCleanupAsyncSubmit::AuthorityLost(AdmissionError::EpochMismatch { .. })
    ));
    assert_eq!(denied_calls, 0);

    let (mut next_ownership, mut next_actor) =
        selected_automatic_cleanup(1_208, CleanupInvocation::DailySchedule);
    let receipts = submit_automatic_cleanup_unit(
        &mut next_actor,
        &next_ownership,
        AutomaticLeaderboardCleanupUnit::Receipts,
    );
    assert!(matches!(
        next_actor.observe_result(
            &next_ownership,
            receipts.complete(AutomaticLeaderboardCleanupUnitOutcome::Completed(2)),
        ),
        AutomaticLeaderboardCleanupAsyncObservation::UnitCompleted { .. }
    ));
    next_ownership.lose_owner(OwnerEpoch::new(1_208)).unwrap();
    next_ownership
        .finish_takeover_quarantine(OwnerEpoch::new(1_208))
        .unwrap();
    next_ownership.activate(OwnerEpoch::new(1_209)).unwrap();
    let mut successor_calls = 0;
    assert!(matches!(
        next_actor.submit_next(&next_ownership, |_| {
            successor_calls += 1;
            Ok::<(), &'static str>(())
        }),
        AutomaticLeaderboardCleanupAsyncSubmit::AuthorityLost(AdmissionError::EpochMismatch { .. })
    ));
    assert_eq!(successor_calls, 0);
    assert!(matches!(
        next_actor.terminal(),
        Some(AutomaticLeaderboardCleanupAsyncTerminal::Failed {
            completed: AutomaticLeaderboardCleanupCompletedSteps::Receipts { receipts },
            failure: AutomaticLeaderboardCleanupAsyncFailure::Ownership(
                AdmissionError::EpochMismatch { .. }
            ),
        }) if receipts.count == 2
            && receipts.outcome == AutomaticLeaderboardCleanupOutcome::Completed
    ));
}

/// owner loss keeps a matching result observation-only and never folds it into progress
#[test]
fn async_automatic_leaderboard_cleanup_owner_loss_observes_held_result_only() {
    let (mut ownership, mut actor) =
        selected_automatic_cleanup(1_210, CleanupInvocation::DeferredStartup);
    let submitted = submit_automatic_cleanup_unit(
        &mut actor,
        &ownership,
        AutomaticLeaderboardCleanupUnit::Receipts,
    );
    ownership.lose_owner(OwnerEpoch::new(1_210)).unwrap();
    ownership
        .finish_takeover_quarantine(OwnerEpoch::new(1_210))
        .unwrap();
    ownership.activate(OwnerEpoch::new(1_211)).unwrap();
    assert!(matches!(
        actor.observe_result(
            &ownership,
            submitted.complete(AutomaticLeaderboardCleanupUnitOutcome::Completed(9)),
        ),
        AutomaticLeaderboardCleanupAsyncObservation::AuthorityLost {
            outcome: AutomaticLeaderboardCleanupUnitOutcome::Completed(9),
            source: AdmissionError::EpochMismatch { .. },
            unit: AutomaticLeaderboardCleanupUnit::Receipts,
        }
    ));
    assert!(matches!(
        actor.terminal(),
        Some(AutomaticLeaderboardCleanupAsyncTerminal::Failed {
            completed: AutomaticLeaderboardCleanupCompletedSteps::None,
            failure: AutomaticLeaderboardCleanupAsyncFailure::Ownership(
                AdmissionError::EpochMismatch { .. }
            ),
        })
    ));
}

/// foreign receipts cannot consume another actor's pending join
#[test]
fn async_automatic_leaderboard_cleanup_rejects_cross_run_result_without_state_change() {
    let (ownership, mut first_actor) =
        selected_automatic_cleanup(1_212, CleanupInvocation::DailySchedule);
    let (_, mut second_actor) = selected_automatic_cleanup(1_212, CleanupInvocation::DailySchedule);
    let first = submit_automatic_cleanup_unit(
        &mut first_actor,
        &ownership,
        AutomaticLeaderboardCleanupUnit::Receipts,
    );
    let second = submit_automatic_cleanup_unit(
        &mut second_actor,
        &ownership,
        AutomaticLeaderboardCleanupUnit::Receipts,
    );
    let AutomaticLeaderboardCleanupAsyncObservation::Rejected(second_receipt) = first_actor
        .observe_result(
            &ownership,
            second.complete(AutomaticLeaderboardCleanupUnitOutcome::Completed(4)),
        )
    else {
        panic!("foreign result must remain intact");
    };
    assert_eq!(
        first_actor.phase(),
        AutomaticLeaderboardCleanupAsyncPhase::AwaitingResult(
            AutomaticLeaderboardCleanupUnit::Receipts
        )
    );
    assert!(matches!(
        second_actor.observe_result(&ownership, second_receipt),
        AutomaticLeaderboardCleanupAsyncObservation::UnitCompleted { .. }
    ));
    assert!(matches!(
        first_actor.observe_result(
            &ownership,
            first.complete(AutomaticLeaderboardCleanupUnitOutcome::Completed(5)),
        ),
        AutomaticLeaderboardCleanupAsyncObservation::UnitCompleted {
            result,
            ..
        } if result.count == 5
    ));
}

/// adjacent direct work is returned unchanged with its owner ticket intact
#[test]
fn async_automatic_leaderboard_cleanup_rejects_adjacent_work_intact() {
    let ownership = active_scheduler(1_213);
    let work = recurring_direct(&ownership, "expired ad exposure cleanup");
    let AutomaticLeaderboardCleanupAsyncSelection::Rejected(work) =
        select_automatic_leaderboard_cleanup_async(work)
    else {
        panic!("ad cleanup must remain outside this actor");
    };
    assert_eq!(work.job(), CurrentSchedulerDirectJob::AdExposureCleanup);
    assert!(work.validate_original_owner(&ownership).is_ok());
}
