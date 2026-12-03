// Verify manual short-refresh execution without scheduler metadata or notification calls.

use crate::wsf_admitted_short_body::{
    WsfAdmittedManualShortBodyStart, run_admitted_wsf_manual_short_body,
};

/// Acquire one logical operation directly without constructing scheduler-source metadata.
fn acquire_manual_operation_run(
    operation: AdminOperationName,
    ownership: &SchedulerOwnership,
    inputs: &mut AcquisitionInputs,
    database: &mut LeaseDatabase,
) -> crate::admin_operation_run::AdminOperationRun {
    let acquired = crate::admin_operation_acquisition::acquire_admin_operation_lease(
        ownership, operation, inputs, database,
    )
    .expect("manual fixture acquisition must commit");
    let crate::admin_operation_acquisition::AdminOperationAcquisition::Acquired(committed) =
        acquired
    else {
        panic!("manual fixture must acquire the shared row");
    };
    committed
        .start(
            ownership,
            crate::admin_operation_run::AdminOperationRun::from_permit,
        )
        .expect("manual fixture owner must remain active")
}

/// Manual short refresh uses the shared row while omitting every notification boundary.
#[test]
fn manual_short_registry_runs_actual_non_notifying_helper_and_fenced_finish() {
    let ownership = active_scheduler(130);
    let mut inputs = lifecycle_inputs(130_000, 0x82);
    let mut database = LeaseDatabase::default();
    let run = acquire_manual_operation_run(
        AdminOperationName::WsfShortRefresh,
        &ownership,
        &mut inputs,
        &mut database,
    );
    let mut state = WsfShortRefreshState::idle();
    let mut effects = ShortEffects::new(None);
    let WsfAdmittedManualShortBodyStart::Executed(mut body) =
        run_admitted_wsf_manual_short_body(run, &ownership, &mut state, &mut effects)
    else {
        panic!("manual short registry key must match");
    };
    assert!(body.run().is_stopped());
    let WsfAdmittedShortBodyOutcome::Completed(report) = body.outcome() else {
        panic!("manual short fixture must complete");
    };
    assert_eq!(report.notifications_sent, 0);
    assert_eq!(
        effects.calls,
        [
            WsfTrace::VesselStatus,
            WsfTrace::Capacity,
            WsfTrace::Clock(WsfBackgroundRefresh::Estimates),
            WsfTrace::Estimates,
            WsfTrace::Clock(WsfBackgroundRefresh::Tide),
            WsfTrace::Tide,
            WsfTrace::Clock(WsfBackgroundRefresh::Weather),
            WsfTrace::Weather,
        ]
    );
    let finished = body.finish(&mut inputs, &mut database).unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(finished.state.operation, AdminOperationName::WsfRefresh);
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 1);
}

/// A different logical WSF key remains untouched and cannot reach provider effects.
#[test]
fn manual_short_registry_rejects_wrong_logical_key_without_effects_or_finish() {
    let ownership = active_scheduler(131);
    let mut inputs = lifecycle_inputs(131_000, 0x83);
    let mut database = LeaseDatabase::default();
    let run = acquire_manual_operation_run(
        AdminOperationName::WsfLongRefresh,
        &ownership,
        &mut inputs,
        &mut database,
    );
    let mut state = WsfShortRefreshState::idle();
    let mut effects = ShortEffects::new(None);
    let WsfAdmittedManualShortBodyStart::Mismatch(run) =
        run_admitted_wsf_manual_short_body(run, &ownership, &mut state, &mut effects)
    else {
        panic!("long refresh must not become a manual short body");
    };
    assert_eq!(
        run.requested_operation(),
        AdminOperationName::WsfLongRefresh
    );
    assert_eq!(run.lease_operation(), AdminOperationName::WsfRefresh);
    assert!(run.admission_open());
    assert!(effects.calls.is_empty());
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 0);
}

/// Foreground failure still runs tide and weather but never loads notification senders.
#[test]
fn manual_short_registry_failure_preserves_finally_without_notifications() {
    let ownership = active_scheduler(132);
    let mut inputs = lifecycle_inputs(132_000, 0x84);
    let mut database = LeaseDatabase::default();
    let run = acquire_manual_operation_run(
        AdminOperationName::WsfShortRefresh,
        &ownership,
        &mut inputs,
        &mut database,
    );
    let mut state = WsfShortRefreshState::idle();
    let mut effects = ShortEffects::new(Some(WsfTrace::Capacity));
    let WsfAdmittedManualShortBodyStart::Executed(mut body) =
        run_admitted_wsf_manual_short_body(run, &ownership, &mut state, &mut effects)
    else {
        panic!("manual short registry key must match");
    };
    assert!(matches!(
        body.outcome(),
        WsfAdmittedShortBodyOutcome::Failed(WsfAdmittedShortBodyError::ShortRun(
            WsfShortRefreshRunError::Effect(error)
        )) if error.phase == WsfShortRefreshPhase::Capacity
    ));
    assert_eq!(
        effects.calls,
        [
            WsfTrace::VesselStatus,
            WsfTrace::Capacity,
            WsfTrace::Clock(WsfBackgroundRefresh::Tide),
            WsfTrace::Tide,
            WsfTrace::Clock(WsfBackgroundRefresh::Weather),
            WsfTrace::Weather,
        ]
    );
    let finished = body.finish(&mut inputs, &mut database).unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Failed);
}

/// A late heartbeat loss downgrades a completed body before its terminal write.
#[test]
fn manual_short_registry_late_renewal_loss_forces_failed_terminal_outcome() {
    let ownership = active_scheduler(133);
    let mut inputs = lifecycle_inputs(133_000, 0x85);
    let mut database = LeaseDatabase::default();
    let mut run = acquire_manual_operation_run(
        AdminOperationName::WsfShortRefresh,
        &ownership,
        &mut inputs,
        &mut database,
    );
    let renewal = run.begin_renewal().unwrap();
    let mut state = WsfShortRefreshState::idle();
    let mut effects = ShortEffects::new(None);
    let WsfAdmittedManualShortBodyStart::Executed(mut body) =
        run_admitted_wsf_manual_short_body(run, &ownership, &mut state, &mut effects)
    else {
        panic!("manual short registry key must match");
    };
    assert_eq!(body.lease_outcome(), LeaseOutcome::Succeeded);
    database.row.as_mut().unwrap().lease_token = Some("replacement-token".to_owned());
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        body.observe_renewal(receipt).unwrap(),
        crate::admin_operation_run::AdminOperationRenewalOutcome::Lost(_)
    ));
    assert_eq!(body.lease_outcome(), LeaseOutcome::Failed);
    inputs.lease_times.push_back(133_005);
    inputs.model_times.push_back(133_006);
    let finished = body.finish(&mut inputs, &mut database).unwrap();
    assert!(!finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Running);
    assert_eq!(database.finish_calls, 1);
}
