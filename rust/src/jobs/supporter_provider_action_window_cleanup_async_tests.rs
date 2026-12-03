// verify one direct Supporter cleanup statement remains sealed through observation

use crate::{
    current_scheduler_direct_jobs::CurrentSchedulerDirectJob,
    current_scheduler_job_sink::CurrentSchedulerJobSource,
    current_scheduler_registrations::{RegistrationTiming, SchedulerMinute},
    persistence::supporter_provider_action_window_cleanup_sql::DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS,
    schedule::TimeZone,
    supporter_provider_action_window_cleanup_async::{
        SupporterProviderActionWindowCleanupAsyncFailure,
        SupporterProviderActionWindowCleanupAsyncObservation,
        SupporterProviderActionWindowCleanupAsyncPhase,
        SupporterProviderActionWindowCleanupAsyncSelection,
        SupporterProviderActionWindowCleanupAsyncSubmit,
        SupporterProviderActionWindowCleanupAsyncTerminal,
        select_supporter_provider_action_window_cleanup_async,
    },
};

/// select one real sealed hourly cleanup source
fn selected_supporter_action_cleanup(
    epoch: u64,
) -> (
    SchedulerOwnership,
    crate::supporter_provider_action_window_cleanup_async::SupporterProviderActionWindowCleanupAsync,
){
    let ownership = active_scheduler(epoch);
    let work = recurring_direct(&ownership, "supporter action window cleanup");
    let SupporterProviderActionWindowCleanupAsyncSelection::Accepted(actor) =
        select_supporter_provider_action_window_cleanup_async(work)
    else {
        panic!("real hourly Supporter cleanup source must select");
    };
    (ownership, actor)
}

/// submit one fake executor command after checking its exact statement
fn submit_supporter_action_cleanup(
    actor: &mut crate::supporter_provider_action_window_cleanup_async::SupporterProviderActionWindowCleanupAsync,
    ownership: &SchedulerOwnership,
) -> crate::supporter_provider_action_window_cleanup_async::SupporterProviderActionWindowCleanupSubmittedStatement{
    let SupporterProviderActionWindowCleanupAsyncSubmit::Submitted(submitted) =
        actor.submit(ownership, |view| {
            assert_eq!(
                view.statement(),
                &DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS
            );
            Ok::<(), &'static str>(())
        })
    else {
        panic!("current owner must submit one Supporter cleanup statement");
    };
    submitted
}

/// exact source submits the accepted statement once and zero rows remains success
#[test]
fn async_supporter_action_cleanup_selects_real_source_and_completes_once() {
    let (ownership, mut actor) = selected_supporter_action_cleanup(1_100);
    let metadata = actor.metadata();
    assert!(matches!(
        metadata.source(),
        CurrentSchedulerJobSource::Recurring { .. }
    ));
    assert!(matches!(
        metadata.registration().timing,
        RegistrationTiming::Scheduled(calendar)
            if calendar.hour.is_none()
                && calendar.minute == SchedulerMinute::Exact(35)
                && calendar.second == 30
                && calendar.time_zone == TimeZone::ServerLocal
    ));
    let mut submit_calls = 0;
    let SupporterProviderActionWindowCleanupAsyncSubmit::Submitted(command) =
        actor.submit(&ownership, |view| {
            submit_calls += 1;
            assert_eq!(view.statement().expiry_minutes, 10);
            assert_eq!(view.statement().max_rows, 5_000);
            assert!(
                view.statement()
                    .sql
                    .contains("NOW() - INTERVAL '10 minutes'")
            );
            assert!(!view.statement().sql.contains('$'));
            Ok::<(), &'static str>(())
        })
    else {
        panic!("current owner must submit the cleanup");
    };
    assert_eq!(submit_calls, 1);
    let mut overlapping_calls = 0;
    assert!(matches!(
        actor.submit(&ownership, |_| {
            overlapping_calls += 1;
            Ok::<(), &'static str>(())
        }),
        SupporterProviderActionWindowCleanupAsyncSubmit::NotReady(
            SupporterProviderActionWindowCleanupAsyncPhase::AwaitingStatement
        )
    ));
    assert_eq!(overlapping_calls, 0);
    assert!(matches!(
        actor.observe(&ownership, command.complete::<&'static str>(Ok(0))),
        SupporterProviderActionWindowCleanupAsyncObservation::Completed(result)
            if result.deleted == 0
    ));
    assert_eq!(
        actor.terminal(),
        Some(SupporterProviderActionWindowCleanupAsyncTerminal::Completed(
            crate::supporter_provider_action_window_cleanup::SupporterProviderActionWindowCleanupResult {
                deleted: 0,
            }
        ))
    );
    assert!(matches!(
        actor.submit(&ownership, |_| Ok::<(), &'static str>(())),
        SupporterProviderActionWindowCleanupAsyncSubmit::NotReady(
            SupporterProviderActionWindowCleanupAsyncPhase::Terminal
        )
    ));
}

/// original owner loss blocks submission before the callback
#[test]
fn async_supporter_action_cleanup_owner_loss_before_submit_has_no_effect() {
    let (mut ownership, mut actor) = selected_supporter_action_cleanup(1_101);
    ownership.lose_owner(OwnerEpoch::new(1_101)).unwrap();
    ownership
        .finish_takeover_quarantine(OwnerEpoch::new(1_101))
        .unwrap();
    ownership.activate(OwnerEpoch::new(1_102)).unwrap();
    let mut calls = 0;
    assert!(matches!(
        actor.submit(&ownership, |_| {
            calls += 1;
            Ok::<(), &'static str>(())
        }),
        SupporterProviderActionWindowCleanupAsyncSubmit::AuthorityLost(
            AdmissionError::EpochMismatch { .. }
        )
    ));
    assert_eq!(calls, 0);
    assert!(matches!(
        actor.terminal(),
        Some(SupporterProviderActionWindowCleanupAsyncTerminal::Failed(
            SupporterProviderActionWindowCleanupAsyncFailure::Ownership(
                AdmissionError::EpochMismatch { .. }
            )
        ))
    ));
}

/// replacement ownership turns the arrived result into observation-only evidence
#[test]
fn async_supporter_action_cleanup_owner_loss_after_submit_cannot_continue() {
    let (mut ownership, mut actor) = selected_supporter_action_cleanup(1_103);
    let command = submit_supporter_action_cleanup(&mut actor, &ownership);
    ownership.lose_owner(OwnerEpoch::new(1_103)).unwrap();
    ownership
        .finish_takeover_quarantine(OwnerEpoch::new(1_103))
        .unwrap();
    ownership.activate(OwnerEpoch::new(1_104)).unwrap();
    assert!(matches!(
        actor.observe(&ownership, command.complete::<&'static str>(Ok(27))),
        SupporterProviderActionWindowCleanupAsyncObservation::AuthorityLost {
            outcome: Ok(27),
            source: AdmissionError::EpochMismatch { .. },
        }
    ));
    assert!(matches!(
        actor.submit(&ownership, |_| Ok::<(), &'static str>(())),
        SupporterProviderActionWindowCleanupAsyncSubmit::NotReady(
            SupporterProviderActionWindowCleanupAsyncPhase::Terminal
        )
    ));
}

/// uncertain driver and statement results stop without retry
#[test]
fn async_supporter_action_cleanup_unknown_outcomes_stop_without_retry() {
    let (driver_ownership, mut driver_actor) = selected_supporter_action_cleanup(1_105);
    assert!(matches!(
        driver_actor.submit(&driver_ownership, |_| Err::<(), _>("submit uncertain")),
        SupporterProviderActionWindowCleanupAsyncSubmit::DriverFailed {
            source: "submit uncertain"
        }
    ));
    assert_eq!(
        driver_actor.terminal(),
        Some(SupporterProviderActionWindowCleanupAsyncTerminal::Failed(
            SupporterProviderActionWindowCleanupAsyncFailure::SubmissionOutcomeUnknown
        ))
    );

    let (statement_ownership, mut statement_actor) = selected_supporter_action_cleanup(1_106);
    let command = submit_supporter_action_cleanup(&mut statement_actor, &statement_ownership);
    assert!(matches!(
        statement_actor.observe(
            &statement_ownership,
            command.complete(Err::<u64, _>("commit uncertain")),
        ),
        SupporterProviderActionWindowCleanupAsyncObservation::StatementFailed {
            source: "commit uncertain"
        }
    ));
    assert_eq!(
        statement_actor.terminal(),
        Some(SupporterProviderActionWindowCleanupAsyncTerminal::Failed(
            SupporterProviderActionWindowCleanupAsyncFailure::StatementOutcomeUnknown
        ))
    );
}

/// panic after effect handoff leaves the actor held without replay
#[test]
fn async_supporter_action_cleanup_submit_panic_keeps_join_held() {
    let (ownership, mut actor) = selected_supporter_action_cleanup(1_107);
    let panic_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = actor.submit::<&'static str>(&ownership, |_| panic!("executor panic"));
    }));
    assert!(panic_result.is_err());
    assert_eq!(
        actor.phase(),
        SupporterProviderActionWindowCleanupAsyncPhase::AwaitingStatement
    );
    let mut replay_calls = 0;
    assert!(matches!(
        actor.submit(&ownership, |_| {
            replay_calls += 1;
            Ok::<(), &'static str>(())
        }),
        SupporterProviderActionWindowCleanupAsyncSubmit::NotReady(
            SupporterProviderActionWindowCleanupAsyncPhase::AwaitingStatement
        )
    ));
    assert_eq!(replay_calls, 0);
}

/// foreign receipts preserve both actors' held statement custody
#[test]
fn async_supporter_action_cleanup_rejects_foreign_receipt_without_clearing_join() {
    let (ownership, mut first_actor) = selected_supporter_action_cleanup(1_108);
    let (_, mut second_actor) = selected_supporter_action_cleanup(1_108);
    let first = submit_supporter_action_cleanup(&mut first_actor, &ownership);
    let second = submit_supporter_action_cleanup(&mut second_actor, &ownership);
    let SupporterProviderActionWindowCleanupAsyncObservation::Rejected(second_receipt) =
        first_actor.observe(&ownership, second.complete::<&'static str>(Ok(2)))
    else {
        panic!("foreign receipt must remain intact");
    };
    assert!(matches!(
        second_actor.observe(&ownership, second_receipt),
        SupporterProviderActionWindowCleanupAsyncObservation::Completed(result)
            if result.deleted == 2
    ));
    assert!(matches!(
        first_actor.observe(&ownership, first.complete::<&'static str>(Ok(1))),
        SupporterProviderActionWindowCleanupAsyncObservation::Completed(result)
            if result.deleted == 1
    ));
}

/// impossible row counts fail closed without narrowing
#[test]
fn async_supporter_action_cleanup_rejects_count_beyond_statement_limit() {
    let (ownership, mut actor) = selected_supporter_action_cleanup(1_109);
    let command = submit_supporter_action_cleanup(&mut actor, &ownership);
    assert!(matches!(
        actor.observe(&ownership, command.complete::<&'static str>(Ok(5_001)),),
        SupporterProviderActionWindowCleanupAsyncObservation::InvalidCount(
            SupporterProviderActionWindowCleanupAsyncFailure::CountOutOfRange { observed: 5_001 }
        )
    ));
    assert!(matches!(
        actor.submit(&ownership, |_| Ok::<(), &'static str>(())),
        SupporterProviderActionWindowCleanupAsyncSubmit::NotReady(
            SupporterProviderActionWindowCleanupAsyncPhase::Terminal
        )
    ));
}

/// adjacent direct work returns unchanged to its original owner
#[test]
fn async_supporter_action_cleanup_rejects_adjacent_direct_work_intact() {
    let ownership = active_scheduler(1_110);
    let work = recurring_direct(&ownership, "expired ad exposure cleanup");
    let SupporterProviderActionWindowCleanupAsyncSelection::Rejected(work) =
        select_supporter_provider_action_window_cleanup_async(work)
    else {
        panic!("ad cleanup must remain outside the Supporter actor");
    };
    assert_eq!(work.job(), CurrentSchedulerDirectJob::AdExposureCleanup);
    assert!(work.validate_original_owner(&ownership).is_ok());
}
