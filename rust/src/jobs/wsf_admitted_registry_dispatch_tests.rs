// Verify the common post-acquisition WSF registry selector against real source handoffs.

use crate::{
    current_scheduler_registrations::{
        SchedulerProcessRole, SchedulerTask, current_scheduler_registrations,
    },
    wsf_admitted_registry_dispatch::{
        WsfAdmittedManualRegistryDispatch, WsfAdmittedSchedulerRegistryDispatch,
        dispatch_admitted_scheduler_wsf_operation, dispatch_authorized_manual_wsf_run,
        scheduler_route_contract,
    },
    wsf_admitted_standalone_bodies::WsfAdmittedStandaloneProvenance,
    wsf_admitted_startup_children::{WsfAdmittedChildrenProvenance, WsfAdmittedChildrenSequence},
};

/// Acquire and select one actual sealed scheduler occurrence without executing its body.
fn dispatch_scheduler_registry_work(
    work: CurrentSchedulerOwnerOperationWork,
    ownership: &SchedulerOwnership,
    at_ms: i64,
    token_byte: u8,
) -> WsfAdmittedSchedulerRegistryDispatch {
    let mut inputs = lifecycle_inputs(at_ms, token_byte);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, ownership, &mut inputs, &mut database);
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 0);
    dispatch_admitted_scheduler_wsf_operation(admitted)
}

/// Acquire one explicitly authorized manual run without constructing scheduler metadata.
fn acquire_registry_manual_run(
    operation: AdminOperationName,
    ownership: &SchedulerOwnership,
    at_ms: i64,
    token_byte: u8,
) -> crate::admin_operation_run::AdminOperationRun {
    let mut inputs = lifecycle_inputs(at_ms, token_byte);
    let mut database = LeaseDatabase::default();
    let acquired = crate::admin_operation_acquisition::acquire_admin_operation_lease(
        ownership,
        operation,
        &mut inputs,
        &mut database,
    )
    .expect("manual registry fixture acquisition must commit");
    let crate::admin_operation_acquisition::AdminOperationAcquisition::Acquired(committed) =
        acquired
    else {
        panic!("manual registry fixture must acquire its row");
    };
    committed
        .start(
            ownership,
            crate::admin_operation_run::AdminOperationRun::from_permit,
        )
        .expect("manual registry fixture owner must remain active")
}

/// Actual startup and recurring source handoffs select all five scheduler actor routes.
#[test]
fn admitted_registry_dispatch_selects_exact_scheduler_source_matrix() {
    let ownership = active_scheduler(140);

    let startup = dispatch_scheduler_registry_work(
        startup_wsf_operation(&ownership),
        &ownership,
        140_000,
        0x8c,
    );
    let WsfAdmittedSchedulerRegistryDispatch::StartupNotifyingFull(startup) = startup else {
        panic!("notifying startup must select the full startup actor");
    };
    assert!(matches!(
        startup.provenance(),
        WsfAdmittedChildrenProvenance::Scheduler(metadata)
            if matches!(
                metadata.source(),
                CurrentSchedulerJobSource::Startup {
                    execution: CurrentSchedulerStartupExecution::TrackedBackground,
                }
            )
    ));
    assert_eq!(
        startup.sequence(),
        WsfAdmittedChildrenSequence::Full {
            short_invocation: WsfShortRefreshInvocation::SchedulerActiveNotifying,
        }
    );
    assert!(startup.run().admission_open());

    let short = dispatch_scheduler_registry_work(
        recurring_owner_operation(&ownership, "short WSF refresh"),
        &ownership,
        140_100,
        0x8d,
    );
    let WsfAdmittedSchedulerRegistryDispatch::RecurringNotifyingShort(short) = short else {
        panic!("recurring notifying short must retain its sealed helper handoff");
    };
    assert_eq!(
        short.metadata().registration().task,
        SchedulerTask::OwnerOperation(AdminOperationName::WsfShortNotifyingRefresh)
    );
    assert!(short.run().admission_open());
    assert_eq!(
        short.into_admitted().run().requested_operation(),
        AdminOperationName::WsfShortNotifyingRefresh
    );

    let schedule = dispatch_scheduler_registry_work(
        recurring_owner_operation(&ownership, "daily WSF schedule refresh"),
        &ownership,
        140_200,
        0x8e,
    );
    let WsfAdmittedSchedulerRegistryDispatch::RecurringSchedule(schedule) = schedule else {
        panic!("recurring schedule must select schedule-only actor custody");
    };
    assert_eq!(
        schedule.sequence(),
        WsfAdmittedChildrenSequence::ScheduleOnly
    );
    assert!(schedule.scheduler_metadata().is_some());

    let long = dispatch_scheduler_registry_work(
        recurring_owner_operation(&ownership, "long WSF refresh"),
        &ownership,
        140_300,
        0x8f,
    );
    let WsfAdmittedSchedulerRegistryDispatch::RecurringLong(long) = long else {
        panic!("recurring long must select the standalone long actor");
    };
    assert!(matches!(
        long.provenance(),
        WsfAdmittedStandaloneProvenance::RecurringScheduler(_)
    ));
    assert!(long.run().admission_open());

    let daily = dispatch_scheduler_registry_work(
        recurring_owner_operation(&ownership, "daily WSF route-vessel inference"),
        &ownership,
        140_400,
        0x90,
    );
    let WsfAdmittedSchedulerRegistryDispatch::RecurringDaily(daily) = daily else {
        panic!("recurring daily must select the standalone daily actor");
    };
    assert!(matches!(
        daily.provenance(),
        WsfAdmittedStandaloneProvenance::RecurringScheduler(_)
    ));
    assert!(daily.run().admission_open());
}

/// Already-authorized raw runs select all five manual routes without scheduler metadata.
#[test]
fn admitted_registry_dispatch_selects_exact_manual_matrix_without_fake_metadata() {
    let ownership = active_scheduler(141);

    let full = dispatch_authorized_manual_wsf_run(acquire_registry_manual_run(
        AdminOperationName::WsfRefresh,
        &ownership,
        141_000,
        0x91,
    ));
    let WsfAdmittedManualRegistryDispatch::Full(full) = full else {
        panic!("manual full must select the concrete full actor");
    };
    assert_eq!(
        full.provenance(),
        WsfAdmittedChildrenProvenance::ManualAdmin
    );
    assert!(full.scheduler_metadata().is_none());
    assert_eq!(
        full.sequence(),
        WsfAdmittedChildrenSequence::Full {
            short_invocation: WsfShortRefreshInvocation::ManualNonNotifying,
        }
    );

    let schedule = dispatch_authorized_manual_wsf_run(acquire_registry_manual_run(
        AdminOperationName::ScheduleRefresh,
        &ownership,
        141_100,
        0x92,
    ));
    let WsfAdmittedManualRegistryDispatch::Schedule(schedule) = schedule else {
        panic!("manual schedule must select schedule-only actor custody");
    };
    assert!(schedule.scheduler_metadata().is_none());
    assert_eq!(
        schedule.sequence(),
        WsfAdmittedChildrenSequence::ScheduleOnly
    );

    let short = dispatch_authorized_manual_wsf_run(acquire_registry_manual_run(
        AdminOperationName::WsfShortRefresh,
        &ownership,
        141_200,
        0x93,
    ));
    let WsfAdmittedManualRegistryDispatch::Short(short) = short else {
        panic!("manual short must retain its raw helper handoff");
    };
    assert_eq!(
        short.into_run().requested_operation(),
        AdminOperationName::WsfShortRefresh
    );

    let long = dispatch_authorized_manual_wsf_run(acquire_registry_manual_run(
        AdminOperationName::WsfLongRefresh,
        &ownership,
        141_300,
        0x94,
    ));
    let WsfAdmittedManualRegistryDispatch::Long(long) = long else {
        panic!("manual long must select standalone long custody");
    };
    assert_eq!(
        long.provenance(),
        WsfAdmittedStandaloneProvenance::ManualAdmin
    );
    assert!(long.scheduler_metadata().is_none());

    let daily = dispatch_authorized_manual_wsf_run(acquire_registry_manual_run(
        AdminOperationName::WsfDailyRefresh,
        &ownership,
        141_400,
        0x95,
    ));
    let WsfAdmittedManualRegistryDispatch::Daily(daily) = daily else {
        panic!("manual daily must select standalone daily custody");
    };
    assert_eq!(
        daily.provenance(),
        WsfAdmittedStandaloneProvenance::ManualAdmin
    );
    assert!(daily.scheduler_metadata().is_none());
}

/// Internal notifying keys and passive fallback registrations remain unsupported intact custody.
#[test]
fn admitted_registry_dispatch_rejects_manual_internals_and_passive_fallback_schema() {
    let ownership = active_scheduler(142);
    let notifying = dispatch_authorized_manual_wsf_run(acquire_registry_manual_run(
        AdminOperationName::WsfNotifyingRefresh,
        &ownership,
        142_000,
        0x96,
    ));
    let WsfAdmittedManualRegistryDispatch::Rejected(notifying) = notifying else {
        panic!("manual callers cannot select the internal notifying composite");
    };
    assert_eq!(
        notifying.requested_operation(),
        AdminOperationName::WsfNotifyingRefresh
    );
    assert!(notifying.admission_open());

    let short_notifying = dispatch_authorized_manual_wsf_run(acquire_registry_manual_run(
        AdminOperationName::WsfShortNotifyingRefresh,
        &ownership,
        142_100,
        0x97,
    ));
    let WsfAdmittedManualRegistryDispatch::Rejected(short_notifying) = short_notifying else {
        panic!("manual callers cannot select the internal notifying short key");
    };
    assert_eq!(
        short_notifying.requested_operation(),
        AdminOperationName::WsfShortNotifyingRefresh
    );
    assert!(short_notifying.admission_open());

    let passive = current_scheduler_registrations(SchedulerProcessRole::PassiveWeb, GOOGLE_OFF);
    let mut passive_ownership = SchedulerOwnership::booting();
    passive_ownership
        .mark_web_ready()
        .expect("passive web fixture must reach ready state");
    assert!(matches!(
        passive_ownership.admit(),
        Err(AdmissionError::Closed(
            crate::ownership::SchedulerState::WebReadySchedulerPassive
        ))
    ));
    assert!(matches!(
        CurrentSchedulerOwnerDispatch::prepare(&passive_ownership, GOOGLE_OFF, HORIZON_UTC_MS,),
        Err(
            crate::current_scheduler_owner_dispatch::CurrentSchedulerOwnerPrepareError::Ownership(
                AdmissionError::Closed(crate::ownership::SchedulerState::WebReadySchedulerPassive)
            )
        )
    ));
    let passive_full = passive
        .iter()
        .find(|registration| {
            registration.task == SchedulerTask::OwnerOperation(AdminOperationName::WsfRefresh)
        })
        .copied()
        .expect("frozen passive roster retains its dormant full fallback");
    assert_eq!(
        scheduler_route_contract(
            AdminOperationName::WsfRefresh,
            passive_full.name,
            passive_full.timing,
            CurrentSchedulerJobSource::Startup {
                execution: CurrentSchedulerStartupExecution::TrackedBackground,
            },
        ),
        None
    );
    let passive_short = passive
        .iter()
        .find(|registration| {
            registration.task == SchedulerTask::OwnerOperation(AdminOperationName::WsfShortRefresh)
        })
        .copied()
        .expect("frozen passive roster retains its dormant short fallback");
    assert_eq!(
        scheduler_route_contract(
            AdminOperationName::WsfShortRefresh,
            passive_short.name,
            passive_short.timing,
            CurrentSchedulerJobSource::Recurring {
                scheduled_fire_utc_ms: CUTOFF_UTC_MS,
            },
        ),
        None
    );

    let (_, sink, _) = registered_sink(&ownership, None);
    // the sealed owner dispatcher must never emit either dormant passive operation
    for work in sink.into_submission().tracked {
        // only owner-operation handoffs carry logical registry keys
        if let CurrentSchedulerTrackedWork::OwnerOperation(work) = work {
            assert_ne!(work.operation(), AdminOperationName::WsfRefresh);
            assert_ne!(work.operation(), AdminOperationName::WsfShortRefresh);
        }
    }
}
