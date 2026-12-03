// Verify full WSF startup keeps one lease while detached estimates use the shared supervisor.

use super::{
    ExactShortCall, ExactShortEffects, block_on_exact_short_ready, exact_short_schedule, finish_run,
};
use crate::{
    ownership::OwnerEpoch,
    wsf_admitted_registry_dispatch::{
        WsfAdmittedSchedulerRegistryDispatch, dispatch_admitted_scheduler_wsf_operation,
    },
    wsf_admitted_short_body::{WsfAdmittedShortBodyOutcome, WsfAdmittedShortBodyStart},
    wsf_admitted_startup_children::{
        WsfStartupAsyncShortCompletion, WsfStartupAsyncShortStart, WsfStartupShortError,
    },
    wsf_scheduled_forecast::{WsfScheduledForecastSettlement, WsfScheduledForecasts},
    wsf_short_refresh::{WsfBackgroundDecision, WsfShortRefreshPhase, WsfShortRefreshRunError},
};

/// Advance the actual two-provider long child to the sealed short boundary.
fn advance_exact_long_to_short(
    children: &mut AdmittedWsfStartupChildren,
    ownership: &SchedulerOwnership,
    long_state: &mut WsfLongRefreshState,
) {
    let mut long_effects = LongEffects::pending();
    assert!(matches!(
        children.start_long(ownership, long_state, &mut long_effects),
        WsfStartupLongStart::AwaitingBarrier
    ));
    let token = long_effects.token();
    assert!(matches!(
        children.complete_long_branch(
            ownership,
            long_state,
            &mut long_effects,
            WsfAdmittedLongBranchCompletion {
                token,
                branch: WsfLongParallelBranch::Cameras,
                result: Ok(()),
            },
        ),
        WsfStartupLongCompletion::StillPending
    ));
    assert!(matches!(
        children.complete_long_branch(
            ownership,
            long_state,
            &mut long_effects,
            WsfAdmittedLongBranchCompletion {
                token,
                branch: WsfLongParallelBranch::Vessels,
                result: Ok(()),
            },
        ),
        WsfStartupLongCompletion::AdvancedToShort
    ));
    assert_eq!(children.phase(), WsfStartupChildrenPhase::ShortReady);
}

/// Complete one real schedule child after the exact short foreground returns.
fn complete_exact_schedule(
    children: &mut AdmittedWsfStartupChildren,
    ownership: &SchedulerOwnership,
    schedule_state: &mut WsfScheduleRefreshState,
) {
    let mut schedule_effects = ScheduleEffects::with_pair_count(1);
    assert!(matches!(
        children.start_schedule(ownership, schedule_state, &mut schedule_effects),
        WsfStartupScheduleStart::AwaitingPairBarrier
    ));
    let token = schedule_effects.starts[0].token;
    assert!(matches!(
        children.observe_schedule_pair(
            ownership,
            schedule_state,
            &mut schedule_effects,
            token,
            Ok(1),
        ),
        WsfStartupSchedulePairObservation::Completed { .. }
    ));
    assert_eq!(children.terminal_outcome(), Some(LeaseOutcome::Succeeded));
}

/// Active full startup finishes its shared row before a detached exact worker exits.
#[test]
fn admitted_exact_full_startup_runs_long_short_schedule_then_detached_exit() {
    let mut ownership = active_scheduler(181);
    let mut inputs = lifecycle_inputs(181_000, 0x81);
    let mut database = LeaseDatabase::default();
    let mut children = startup_children(&ownership, &mut inputs, &mut database);
    let mut long_state = WsfLongRefreshState::idle();
    advance_exact_long_to_short(&mut children, &ownership, &mut long_state);

    let mut forecasts = WsfScheduledForecasts::new();
    let mut short_effects = ExactShortEffects::new(exact_short_schedule());
    assert!(matches!(
        forecasts.run_admitted_full_short(&mut children, &ownership, &mut short_effects),
        WsfStartupShortRun::AdvancedToSchedule
    ));
    assert!(short_effects.calls.contains(&ExactShortCall::Launch));
    assert!(short_effects.calls.contains(&ExactShortCall::Cancellation));
    assert!(short_effects.calls.contains(&ExactShortCall::Delay));
    assert!(
        short_effects
            .calls
            .contains(&ExactShortCall::SailingLifecycle)
    );
    let detached = short_effects.take_start();

    let mut schedule_state = WsfScheduleRefreshState::new();
    complete_exact_schedule(&mut children, &ownership, &mut schedule_state);
    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("full exact startup must expose terminal lease custody");
    };
    let finished = completed
        .finish(&mut inputs, &mut database, &mut schedule_state)
        .expect("full exact startup must finish its original shared row");
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 1);

    let recurring = recurring_owner_operation(&ownership, "short WSF refresh");
    let mut recurring_inputs = lifecycle_inputs(181_100, 0x85);
    let admitted =
        acquire_owner_operation(recurring, &ownership, &mut recurring_inputs, &mut database);
    let WsfAdmittedSchedulerRegistryDispatch::RecurringNotifyingShort(ready) =
        dispatch_admitted_scheduler_wsf_operation(admitted)
    else {
        panic!("recurring short must retain its sealed custody");
    };
    let mut recurring_effects = ExactShortEffects::new(exact_short_schedule());
    let WsfAdmittedShortBodyStart::Executed(recurring_body) =
        forecasts.run_admitted_scheduler_short(ready, &ownership, &mut recurring_effects)
    else {
        panic!("recurring short must execute through the shared supervisor");
    };
    let WsfAdmittedShortBodyOutcome::Completed(recurring_report) = recurring_body.outcome() else {
        panic!("recurring foreground must complete while estimates remain in flight");
    };
    assert_eq!(
        recurring_report.estimates,
        WsfBackgroundDecision::SkippedInFlight
    );
    assert!(!recurring_effects.calls.contains(&ExactShortCall::Launch));
    let (run, _, outcome) = recurring_body.into_parts();
    finish_run(
        run,
        outcome.lease_outcome(),
        &mut recurring_inputs,
        &mut database,
    );
    assert_eq!(database.mark_calls, 2);
    assert_eq!(database.finish_calls, 2);

    ownership.lose_owner(OwnerEpoch::new(181)).unwrap();
    let exit = detached.exit_receipt.observe_terminal_exit(0);
    let settlement = match forecasts.finish_exit(&detached.job, exit) {
        Ok(settlement) => settlement,
        Err(_) => panic!("detached startup worker must retain its exact listener"),
    };
    assert!(matches!(
        settlement,
        WsfScheduledForecastSettlement::Finished { .. }
    ));
}

/// Manual full refresh stays non-notifying while reusing the same exact supervisor.
#[test]
fn admitted_exact_manual_full_runs_long_short_schedule_without_notifications() {
    let ownership = active_scheduler(182);
    let mut inputs = lifecycle_inputs(182_000, 0x82);
    let mut database = LeaseDatabase::default();
    let run = acquire_manual_run(
        AdminOperationName::WsfRefresh,
        &ownership,
        &mut inputs,
        &mut database,
    );
    let AdmittedWsfManualChildrenSelection::Accepted(mut children) =
        AdmittedWsfStartupChildren::select_manual_operation(run)
    else {
        panic!("manual full refresh must select concrete child custody");
    };
    let mut long_state = WsfLongRefreshState::idle();
    advance_exact_long_to_short(&mut children, &ownership, &mut long_state);

    let mut forecasts = WsfScheduledForecasts::new();
    let mut short_effects = ExactShortEffects::new(exact_short_schedule());
    assert!(matches!(
        forecasts.run_admitted_full_short(&mut children, &ownership, &mut short_effects),
        WsfStartupShortRun::AdvancedToSchedule
    ));
    assert!(short_effects.calls.contains(&ExactShortCall::Launch));
    assert!(
        !short_effects
            .calls
            .contains(&ExactShortCall::LoadNotifications)
    );
    assert!(!short_effects.calls.contains(&ExactShortCall::Cancellation));
    assert!(!short_effects.calls.contains(&ExactShortCall::Delay));
    assert!(
        !short_effects
            .calls
            .contains(&ExactShortCall::SailingLifecycle)
    );
    let detached = short_effects.take_start();

    let mut schedule_state = WsfScheduleRefreshState::new();
    complete_exact_schedule(&mut children, &ownership, &mut schedule_state);
    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("manual full exact startup must expose terminal lease custody");
    };
    let finished = completed
        .finish(&mut inputs, &mut database, &mut schedule_state)
        .expect("manual full exact startup must finish its original shared row");
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(database.finish_calls, 1);

    let exit = detached.exit_receipt.observe_terminal_exit(0);
    let settlement = match forecasts.finish_exit(&detached.job, exit) {
        Ok(settlement) => settlement,
        Err(_) => panic!("manual full worker must retain its exact listener"),
    };
    assert!(matches!(
        settlement,
        WsfScheduledForecastSettlement::Finished { .. }
    ));
}

/// Ownership loss at ShortReady blocks every exact foreground and later schedule effect.
#[test]
fn admitted_exact_full_owner_loss_before_short_blocks_worker_and_schedule() {
    let mut ownership = active_scheduler(183);
    let mut inputs = lifecycle_inputs(183_000, 0x83);
    let mut database = LeaseDatabase::default();
    let mut children = startup_children(&ownership, &mut inputs, &mut database);
    let mut long_state = WsfLongRefreshState::idle();
    advance_exact_long_to_short(&mut children, &ownership, &mut long_state);
    ownership.lose_owner(OwnerEpoch::new(183)).unwrap();

    let mut forecasts = WsfScheduledForecasts::new();
    let mut short_effects = ExactShortEffects::new(exact_short_schedule());
    assert!(matches!(
        forecasts.run_admitted_full_short(&mut children, &ownership, &mut short_effects),
        WsfStartupShortRun::Failed(WsfStartupShortError::EffectAdmission(_))
    ));
    assert!(short_effects.calls.is_empty());
    assert_eq!(children.terminal_outcome(), Some(LeaseOutcome::Failed));
    let mut schedule_state = WsfScheduleRefreshState::new();
    let mut schedule_effects = ScheduleEffects::with_pair_count(1);
    assert!(matches!(
        children.start_schedule(&ownership, &mut schedule_state, &mut schedule_effects),
        WsfStartupScheduleStart::NotReady {
            phase: WsfStartupChildrenPhase::Terminal,
        }
    ));
    assert!(schedule_effects.calls.is_empty());

    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("failed exact startup must preserve terminal lease custody");
    };
    let finished = completed
        .finish(&mut inputs, &mut database, &mut schedule_state)
        .expect("failed exact startup must fence its original row");
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Failed);
}

/// Lease loss during an async short retains custody until its exact receipt is joined.
#[test]
fn admitted_exact_async_short_loss_stays_pending_and_never_starts_schedule() {
    let ownership = active_scheduler(186);
    let mut inputs = lifecycle_inputs(186_000, 0x87);
    let mut database = LeaseDatabase::default();
    let mut children = startup_children(&ownership, &mut inputs, &mut database);
    let mut long_state = WsfLongRefreshState::idle();
    advance_exact_long_to_short(&mut children, &ownership, &mut long_state);

    let WsfStartupAsyncShortStart::Started(ready) = children.start_short_async(&ownership) else {
        panic!("async startup short must retain one exact permit");
    };
    assert_eq!(children.phase(), WsfStartupChildrenPhase::ShortPending);
    let renewal = children.begin_renewal().unwrap();
    database.row.as_mut().unwrap().lease_token = Some("stolen-token".to_owned());
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        children.observe_renewal(receipt).unwrap(),
        AdminOperationRenewalOutcome::Lost(_)
    ));
    assert_eq!(children.phase(), WsfStartupChildrenPhase::ShortPending);
    assert_eq!(children.terminal_outcome(), None);
    let AdmittedWsfStartupChildrenTerminalTransition::Pending(pending) = children.into_terminal()
    else {
        panic!("lost async short must not expose the finish boundary before its receipt");
    };
    children = pending;

    let mut schedule_state = WsfScheduleRefreshState::new();
    let mut schedule_effects = ScheduleEffects::with_pair_count(1);
    assert!(matches!(
        children.start_schedule(&ownership, &mut schedule_state, &mut schedule_effects),
        WsfStartupScheduleStart::NotReady {
            phase: WsfStartupChildrenPhase::ShortPending,
        }
    ));
    assert!(schedule_effects.calls.is_empty());

    let mut forecasts = WsfScheduledForecasts::new();
    let mut short_effects = ExactShortEffects::new(exact_short_schedule());
    let completion = block_on_exact_short_ready(forecasts.run_admitted_full_short_async_body(
        ready,
        &ownership,
        &mut short_effects,
    ));
    assert!(matches!(
        children.complete_short_async(completion),
        WsfStartupAsyncShortCompletion::Failed(WsfStartupShortError::EffectAdmission(_))
    ));
    assert!(short_effects.calls.is_empty());
    assert_eq!(children.terminal_outcome(), Some(LeaseOutcome::Failed));
    assert!(matches!(
        children.start_schedule(&ownership, &mut schedule_state, &mut schedule_effects),
        WsfStartupScheduleStart::NotReady {
            phase: WsfStartupChildrenPhase::Terminal,
        }
    ));
}

/// A successful async receipt is downgraded when renewal loss arrives before its join.
#[test]
fn admitted_exact_async_short_success_cannot_advance_after_prejoin_loss() {
    let ownership = active_scheduler(187);
    let mut inputs = lifecycle_inputs(187_000, 0x88);
    let mut database = LeaseDatabase::default();
    let mut children = startup_children(&ownership, &mut inputs, &mut database);
    let mut long_state = WsfLongRefreshState::idle();
    advance_exact_long_to_short(&mut children, &ownership, &mut long_state);

    let WsfStartupAsyncShortStart::Started(ready) = children.start_short_async(&ownership) else {
        panic!("successful async startup short must retain one exact permit");
    };
    let mut forecasts = WsfScheduledForecasts::new();
    let mut short_effects = ExactShortEffects::new(exact_short_schedule());
    let completion = block_on_exact_short_ready(forecasts.run_admitted_full_short_async_body(
        ready,
        &ownership,
        &mut short_effects,
    ));
    assert!(short_effects.calls.contains(&ExactShortCall::Launch));
    assert_eq!(children.phase(), WsfStartupChildrenPhase::ShortPending);

    let renewal = children.begin_renewal().unwrap();
    database.row.as_mut().unwrap().lease_token = Some("stolen-token".to_owned());
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        children.observe_renewal(receipt).unwrap(),
        AdminOperationRenewalOutcome::Lost(_)
    ));
    assert_eq!(children.phase(), WsfStartupChildrenPhase::ShortPending);
    assert_eq!(children.terminal_outcome(), None);

    assert!(matches!(
        children.complete_short_async(completion),
        WsfStartupAsyncShortCompletion::Failed(WsfStartupShortError::EffectAdmission(_))
    ));
    assert_eq!(children.terminal_outcome(), Some(LeaseOutcome::Failed));
    let mut schedule_state = WsfScheduleRefreshState::new();
    let mut schedule_effects = ScheduleEffects::with_pair_count(1);
    assert!(matches!(
        children.start_schedule(&ownership, &mut schedule_state, &mut schedule_effects),
        WsfStartupScheduleStart::NotReady {
            phase: WsfStartupChildrenPhase::Terminal,
        }
    ));
    assert!(schedule_effects.calls.is_empty());
}

/// A bound async short receipt advances the full startup actor into its real schedule child.
#[test]
fn admitted_exact_async_short_success_advances_to_actual_schedule() {
    let ownership = active_scheduler(188);
    let mut inputs = lifecycle_inputs(188_000, 0x89);
    let mut database = LeaseDatabase::default();
    let mut children = startup_children(&ownership, &mut inputs, &mut database);
    let mut long_state = WsfLongRefreshState::idle();
    advance_exact_long_to_short(&mut children, &ownership, &mut long_state);

    let WsfStartupAsyncShortStart::Started(ready) = children.start_short_async(&ownership) else {
        panic!("async startup success must retain one exact permit");
    };
    let mut forecasts = WsfScheduledForecasts::new();
    let mut short_effects = ExactShortEffects::new(exact_short_schedule());
    let completion = block_on_exact_short_ready(forecasts.run_admitted_full_short_async_body(
        ready,
        &ownership,
        &mut short_effects,
    ));
    assert!(matches!(
        children.complete_short_async(completion),
        WsfStartupAsyncShortCompletion::AdvancedToSchedule
    ));
    assert_eq!(children.phase(), WsfStartupChildrenPhase::ScheduleReady);

    let mut schedule_state = WsfScheduleRefreshState::new();
    complete_exact_schedule(&mut children, &ownership, &mut schedule_state);
    assert_eq!(children.terminal_outcome(), Some(LeaseOutcome::Succeeded));
}

/// Capacity failure preserves the run stage, executes finally, and suppresses schedules.
#[test]
fn admitted_exact_full_capacity_failure_runs_finally_and_blocks_schedule() {
    let ownership = active_scheduler(185);
    let mut inputs = lifecycle_inputs(185_000, 0x86);
    let mut database = LeaseDatabase::default();
    let mut children = startup_children(&ownership, &mut inputs, &mut database);
    let mut long_state = WsfLongRefreshState::idle();
    advance_exact_long_to_short(&mut children, &ownership, &mut long_state);

    let mut forecasts = WsfScheduledForecasts::new();
    let mut short_effects = ExactShortEffects::new(exact_short_schedule());
    short_effects.fail_capacity = true;
    let result = forecasts.run_admitted_full_short(&mut children, &ownership, &mut short_effects);
    let WsfStartupShortRun::Failed(WsfStartupShortError::Run(WsfShortRefreshRunError::Effect(
        error,
    ))) = result
    else {
        panic!("capacity failure must remain an exact short run failure");
    };
    assert_eq!(error.phase, WsfShortRefreshPhase::Capacity);
    assert_eq!(error.source, "capacity failure");
    assert_eq!(
        error.environment.tide,
        WsfBackgroundDecision::StartedCompleted
    );
    assert_eq!(
        error.environment.weather,
        WsfBackgroundDecision::StartedCompleted
    );
    assert_eq!(
        short_effects.calls,
        [
            ExactShortCall::Vessel,
            ExactShortCall::Capacity,
            ExactShortCall::TideClock,
            ExactShortCall::Tide,
            ExactShortCall::WeatherClock,
            ExactShortCall::Weather,
        ]
    );
    assert!(!short_effects.calls.contains(&ExactShortCall::Launch));
    assert_eq!(children.terminal_outcome(), Some(LeaseOutcome::Failed));

    let mut schedule_state = WsfScheduleRefreshState::new();
    let mut schedule_effects = ScheduleEffects::with_pair_count(1);
    assert!(matches!(
        children.start_schedule(&ownership, &mut schedule_state, &mut schedule_effects),
        WsfStartupScheduleStart::NotReady {
            phase: WsfStartupChildrenPhase::Terminal,
        }
    ));
    assert!(schedule_effects.calls.is_empty());

    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("failed exact short must preserve its original lease custody");
    };
    let finished = completed
        .finish(&mut inputs, &mut database, &mut schedule_state)
        .expect("failed exact short must finish its original shared row");
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Failed);
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 1);
}

/// Schedule-only work cannot enter the full-refresh exact short boundary.
#[test]
fn admitted_exact_schedule_only_never_starts_short_worker() {
    let ownership = active_scheduler(184);
    let work = recurring_owner_operation(&ownership, "daily WSF schedule refresh");
    let mut inputs = lifecycle_inputs(184_000, 0x84);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let AdmittedWsfSchedulerChildrenSelection::Accepted(mut children) =
        AdmittedWsfStartupChildren::select_scheduler_operation(admitted)
    else {
        panic!("scheduled schedule-only work must retain concrete child custody");
    };
    let mut forecasts = WsfScheduledForecasts::new();
    let mut short_effects = ExactShortEffects::new(exact_short_schedule());
    assert!(matches!(
        forecasts.run_admitted_full_short(&mut children, &ownership, &mut short_effects),
        WsfStartupShortRun::NotReady {
            phase: WsfStartupChildrenPhase::ScheduleReady,
        }
    ));
    assert!(short_effects.calls.is_empty());

    let mut schedule_state = WsfScheduleRefreshState::new();
    let mut schedule_effects = ScheduleEffects::with_pair_count(0);
    assert!(matches!(
        children.start_schedule(&ownership, &mut schedule_state, &mut schedule_effects),
        WsfStartupScheduleStart::Completed(_)
    ));
    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("schedule-only work must retain terminal lease custody");
    };
    let finished = completed
        .finish(&mut inputs, &mut database, &mut schedule_state)
        .expect("schedule-only work must finish its original shared row");
    assert!(finished.updated);
}
