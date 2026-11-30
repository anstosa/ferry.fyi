// Verify the common post-acquisition registry selects concrete actors without executing them.

use crate::{
    admitted_camera_line_detection_refresh::{
        AdmittedCameraLineDetectionPhase, AdmittedCameraLineDetectionProvenance,
    },
    admitted_capacity_observation_retention::AdmittedCapacityObservationRetentionProvenance,
    admitted_clear_wsf_memory_cache::AdmittedClearWsfMemoryCacheProvenance,
    admitted_demand_event_refresh::AdmittedDemandEventProvenance,
    admitted_fare_catalog_refresh::AdmittedFareCatalogRefreshProvenance,
    admitted_google_routes_usage_export::AdmittedGoogleRoutesUsageExportProvenance,
    admitted_openai_camera_refresh::{
        AdmittedOpenaiCameraRefreshPhase, AdmittedOpenaiCameraRefreshProvenance,
    },
    admitted_registry_dispatch::{
        AdmittedManualRegistryDispatch, AdmittedSchedulerRegistryDispatch,
        dispatch_admitted_scheduler_operation, dispatch_authorized_manual_operation,
    },
    admitted_supporter_action_window_cleanup::AdmittedSupporterActionWindowCleanupPhase,
    admitted_tide_forecast_refresh::AdmittedTideForecastPhase,
    current_scheduler_registrations::{
        SchedulerProcessRole as RegistrySchedulerProcessRole,
        SchedulerTask as RegistrySchedulerTask,
        current_scheduler_registrations as registry_scheduler_registrations,
    },
    schedule::TimeZone,
    wsf_admitted_registry_dispatch::{
        WsfAdmittedManualRegistryDispatch as RegistryWsfManualDispatch,
        WsfAdmittedSchedulerRegistryDispatch as RegistryWsfSchedulerDispatch,
    },
};

const REGISTRY_GOOGLE_ON: GoogleMonitoringRegistrationConfig<'static> =
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: Some("ferry-monitoring1"),
        workload_identity_provider: Some("//iam.googleapis.com/pool/provider"),
        aws_region: Some("us-west-2"),
    };
const REGISTRY_GOOGLE_CUTOFF_UTC_MS: i64 = 1_767_340_799_999;
const REGISTRY_GOOGLE_DUE_UTC_MS: i64 = 1_767_340_815_000;

struct RegistryGoogleClock {
    horizon_utc_ms: i64,
}

impl CurrentSchedulerRegistrationUtcClock for RegistryGoogleClock {
    type Error = Infallible;

    /// Place the configured interval export immediately before its known due instant.
    fn utc_cutoff_millis(
        &mut self,
        registration: CurrentSchedulerRegistration,
    ) -> Result<i64, Self::Error> {
        // unrelated sources cannot overtake the configured Google callback
        if registration.name != "Google Routes usage export" {
            return Ok(self.horizon_utc_ms - 2_000);
        }
        Ok(REGISTRY_GOOGLE_CUTOFF_UTC_MS)
    }
}

struct RegistryGoogleOffsets;

impl SchedulerOffsetSpanPort for RegistryGoogleOffsets {
    type Error = Infallible;

    /// Supply the real winter Pacific offset without consulting a system clock.
    fn offset_spans(
        &mut self,
        request: SchedulerOffsetSpanRequest,
    ) -> Result<Vec<SchedulerUtcOffsetSpan>, Self::Error> {
        let offset_minutes = match request.time_zone {
            TimeZone::ServerLocal => 0,
            TimeZone::AmericaLosAngeles => -8 * 60,
        };
        Ok(vec![SchedulerUtcOffsetSpan {
            start_utc_ms: request.start_utc_ms,
            end_utc_ms: request.end_utc_ms,
            offset_minutes,
        }])
    }
}

/// Return a configured Google occurrence through the actual registration queue and sink.
fn registry_google_owner_operation(
    ownership: &SchedulerOwnership,
) -> CurrentSchedulerOwnerOperationWork {
    let horizon_utc_ms = REGISTRY_GOOGLE_DUE_UTC_MS + 1_000;
    let mut dispatch =
        CurrentSchedulerOwnerDispatch::prepare(ownership, REGISTRY_GOOGLE_ON, horizon_utc_ms)
            .unwrap();
    let mut sink = CurrentSchedulerJobSink::new(RecordingSubmission::default());
    let mut startup_clock = StartupClock::default();
    let mut utc_clock = RegistryGoogleClock { horizon_utc_ms };
    let mut offsets = RegistryGoogleOffsets;
    // register the complete canonical source roster before consuming callbacks
    loop {
        let step = dispatch
            .advance_registration(
                ownership,
                &mut startup_clock,
                &mut utc_clock,
                &mut offsets,
                &mut sink,
            )
            .unwrap();
        // registration completes without dispatching an additional source
        if step == CurrentSchedulerOwnerRegistrationStep::Complete {
            break;
        }
    }
    // drain tied callbacks because the queue deliberately emits only one per wake
    loop {
        let due = dispatch
            .dispatch_due_recurring(ownership, horizon_utc_ms - 1, &mut offsets, &mut sink)
            .unwrap();
        // no due callback means the selected instant is fully drained
        if due.is_none() {
            break;
        }
    }
    let mut submission = sink.into_submission();
    submission
        .tracked
        .drain(..)
        .find_map(|work| match work {
            CurrentSchedulerTrackedWork::OwnerOperation(work)
                if work.metadata().registration().name == "Google Routes usage export" =>
            {
                Some(work)
            }
            _ => None,
        })
        .expect("configured Google source must emit one owner operation")
}

/// return the exact tracked and unref sixty-second camera startup occurrence
fn registry_deferred_camera_operation(
    ownership: &SchedulerOwnership,
) -> CurrentSchedulerOwnerOperationWork {
    let (mut dispatch, mut sink, _) = registered_sink(ownership, None);
    // drain all tied deferred callbacks without running any submitted actor
    while dispatch
        .dispatch_due_deferred(ownership, 60_000, &mut sink)
        .unwrap()
        .is_some()
    {}
    sink.into_submission()
        .tracked
        .into_iter()
        .find_map(|work| match work {
            CurrentSchedulerTrackedWork::OwnerOperation(work)
                if work.metadata().registration().name == "camera line detection" =>
            {
                Some(work)
            }
            _ => None,
        })
        .expect("deferred camera source must retain sealed owner work")
}

/// Acquire and select one real scheduler handoff while proving selection performs no lease I/O.
fn select_registry_scheduler_work(
    work: CurrentSchedulerOwnerOperationWork,
    ownership: &SchedulerOwnership,
    at_ms: i64,
    token_byte: u8,
) -> AdmittedSchedulerRegistryDispatch {
    let mut inputs = lifecycle_inputs(at_ms, token_byte);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, ownership, &mut inputs, &mut database);
    let before = (
        database.begin_calls,
        database.ensure_calls,
        database.lock_calls,
        database.mark_calls,
        database.commit_calls,
        database.renew_calls,
        database.finish_calls,
        database.read_calls,
    );
    let selected = dispatch_admitted_scheduler_operation(admitted);
    assert_eq!(
        (
            database.begin_calls,
            database.ensure_calls,
            database.lock_calls,
            database.mark_calls,
            database.commit_calls,
            database.renew_calls,
            database.finish_calls,
            database.read_calls,
        ),
        before
    );
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.renew_calls, 0);
    assert_eq!(database.finish_calls, 0);
    selected
}

/// Acquire and select one authorized manual run without adding scheduler provenance or lease I/O.
fn select_registry_manual_run(
    operation: AdminOperationName,
    ownership: &SchedulerOwnership,
    at_ms: i64,
    token_byte: u8,
) -> AdmittedManualRegistryDispatch {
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
    let run = committed
        .start(
            ownership,
            crate::admin_operation_run::AdminOperationRun::from_permit,
        )
        .expect("manual registry fixture owner must remain active");
    let before = (
        database.begin_calls,
        database.ensure_calls,
        database.lock_calls,
        database.mark_calls,
        database.commit_calls,
        database.renew_calls,
        database.finish_calls,
        database.read_calls,
    );
    let selected = dispatch_authorized_manual_operation(run);
    assert_eq!(
        (
            database.begin_calls,
            database.ensure_calls,
            database.lock_calls,
            database.mark_calls,
            database.commit_calls,
            database.renew_calls,
            database.finish_calls,
            database.read_calls,
        ),
        before
    );
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.renew_calls, 0);
    assert_eq!(database.finish_calls, 0);
    selected
}

/// Every accepted scheduled leaf receives its original sealed source without execution.
#[test]
fn common_admitted_registry_dispatch_selects_real_scheduler_leaves() {
    let ownership = active_scheduler(170);

    let wsf = select_registry_scheduler_work(
        startup_wsf_operation(&ownership),
        &ownership,
        170_000,
        0xa1,
    );
    let AdmittedSchedulerRegistryDispatch::Wsf(RegistryWsfSchedulerDispatch::StartupNotifyingFull(
        wsf,
    )) = wsf
    else {
        panic!("WSF startup must retain its concrete composite actor");
    };
    assert!(wsf.run().admission_open());

    let capacity = select_registry_scheduler_work(
        recurring_owner_operation(&ownership, "capacity observation retention"),
        &ownership,
        170_100,
        0xa2,
    );
    let AdmittedSchedulerRegistryDispatch::CapacityObservationRetention(capacity) = capacity else {
        panic!("capacity retention must select its concrete actor");
    };
    assert!(matches!(
        capacity.provenance(),
        AdmittedCapacityObservationRetentionProvenance::RecurringScheduler(metadata)
            if metadata.registration().name == "capacity observation retention"
    ));

    let recurring_camera = select_registry_scheduler_work(
        recurring_owner_operation(&ownership, "camera line detection refresh"),
        &ownership,
        170_150,
        0xa3,
    );
    let AdmittedSchedulerRegistryDispatch::CameraLineDetectionRefresh(recurring_camera) =
        recurring_camera
    else {
        panic!("ordinary recurring camera refresh must select its actor");
    };
    assert_eq!(
        recurring_camera.phase(),
        AdmittedCameraLineDetectionPhase::Ready
    );
    assert!(matches!(
        recurring_camera.provenance(),
        AdmittedCameraLineDetectionProvenance::Scheduler(metadata)
            if metadata.registration().name == "camera line detection refresh"
    ));

    let deferred_camera = select_registry_scheduler_work(
        registry_deferred_camera_operation(&ownership),
        &ownership,
        170_175,
        0xa4,
    );
    let AdmittedSchedulerRegistryDispatch::CameraLineDetectionRefresh(deferred_camera) =
        deferred_camera
    else {
        panic!("ordinary deferred camera refresh must select its actor");
    };
    assert!(matches!(
        deferred_camera.provenance(),
        AdmittedCameraLineDetectionProvenance::Scheduler(metadata)
            if metadata.registration().name == "camera line detection"
    ));

    let cache = select_registry_scheduler_work(
        recurring_owner_operation(&ownership, "daily in-memory cache purge"),
        &ownership,
        170_200,
        0xa5,
    );
    let AdmittedSchedulerRegistryDispatch::ClearWsfMemoryCache(cache) = cache else {
        panic!("cache purge must select its concrete actor");
    };
    assert!(matches!(
        cache.provenance(),
        AdmittedClearWsfMemoryCacheProvenance::RecurringScheduler(metadata)
            if metadata.registration().name == "daily in-memory cache purge"
    ));

    let demand = select_registry_scheduler_work(
        recurring_owner_operation(&ownership, "daily demand event refresh"),
        &ownership,
        170_300,
        0xa6,
    );
    let AdmittedSchedulerRegistryDispatch::DemandEventsRefresh(demand) = demand else {
        panic!("demand refresh must select its concrete actor");
    };
    assert!(matches!(
        demand.provenance(),
        AdmittedDemandEventProvenance::Scheduler(metadata)
            if metadata.registration().name == "daily demand event refresh"
    ));

    let fare = select_registry_scheduler_work(
        recurring_owner_operation(&ownership, "hourly fare catalog cache refresh"),
        &ownership,
        170_400,
        0xa7,
    );
    let AdmittedSchedulerRegistryDispatch::FareCatalogRefresh(fare) = fare else {
        panic!("fare refresh must select its concrete actor");
    };
    assert!(matches!(
        fare.provenance(),
        AdmittedFareCatalogRefreshProvenance::Scheduler(metadata)
            if metadata.registration().name == "hourly fare catalog cache refresh"
    ));

    let google = select_registry_scheduler_work(
        registry_google_owner_operation(&ownership),
        &ownership,
        170_500,
        0xa8,
    );
    let AdmittedSchedulerRegistryDispatch::GoogleRoutesUsageExport(google) = google else {
        panic!("Google export must select its concrete actor");
    };
    assert!(matches!(
        google.provenance(),
        AdmittedGoogleRoutesUsageExportProvenance::RecurringScheduler(metadata)
            if metadata.registration().name == "Google Routes usage export"
    ));

    let openai = select_registry_scheduler_work(
        recurring_owner_operation(&ownership, "OpenAI camera pipeline"),
        &ownership,
        170_600,
        0xa9,
    );
    let AdmittedSchedulerRegistryDispatch::OpenaiCameraLineDetectionRefresh(openai) = openai else {
        panic!("OpenAI camera refresh must select its fixed-slot actor");
    };
    assert_eq!(openai.phase(), AdmittedOpenaiCameraRefreshPhase::Ready);
    assert!(matches!(
        openai.provenance(),
        AdmittedOpenaiCameraRefreshProvenance::RecurringScheduler(metadata)
            if metadata.registration().name == "OpenAI camera pipeline"
    ));
    assert_eq!(openai.run().heartbeat_interval_ms(), None);
}

/// Every accepted manual leaf remains metadata-free and uses its concrete actor.
#[test]
fn common_admitted_registry_dispatch_selects_authorized_manual_leaves() {
    let ownership = active_scheduler(171);

    let wsf = select_registry_manual_run(AdminOperationName::WsfRefresh, &ownership, 171_000, 0xa7);
    let AdmittedManualRegistryDispatch::Wsf(RegistryWsfManualDispatch::Full(wsf)) = wsf else {
        panic!("manual WSF full must retain its concrete composite actor");
    };
    assert!(wsf.scheduler_metadata().is_none());

    let other_wsf = [
        AdminOperationName::ScheduleRefresh,
        AdminOperationName::WsfShortRefresh,
        AdminOperationName::WsfLongRefresh,
        AdminOperationName::WsfDailyRefresh,
    ];
    // all remaining public WSF keys must reach a concrete nested actor rather than a stub
    for (index, operation) in other_wsf.into_iter().enumerate() {
        let selected = select_registry_manual_run(
            operation,
            &ownership,
            171_100 + index as i64,
            0xa8 + index as u8,
        );
        match selected {
            AdmittedManualRegistryDispatch::Wsf(RegistryWsfManualDispatch::Rejected(_)) => {
                panic!("supported manual WSF key was rejected")
            }
            AdmittedManualRegistryDispatch::Wsf(_) => {}
            _ => panic!("supported manual WSF key bypassed the WSF composite"),
        }
    }

    let capacity = select_registry_manual_run(
        AdminOperationName::CapacityObservationRetention,
        &ownership,
        171_200,
        0xac,
    );
    let AdmittedManualRegistryDispatch::CapacityObservationRetention(capacity) = capacity else {
        panic!("manual capacity retention must select its actor");
    };
    assert_eq!(capacity.scheduler_metadata(), None);

    let camera = select_registry_manual_run(
        AdminOperationName::CameraLineDetectionRefresh,
        &ownership,
        171_250,
        0xad,
    );
    let AdmittedManualRegistryDispatch::CameraLineDetectionRefresh(camera) = camera else {
        panic!("manual ordinary camera refresh must select its actor");
    };
    assert!(camera.scheduler_metadata().is_none());
    assert_eq!(camera.phase(), AdmittedCameraLineDetectionPhase::Ready);

    let cache = select_registry_manual_run(
        AdminOperationName::ClearWsfMemoryCache,
        &ownership,
        171_300,
        0xae,
    );
    let AdmittedManualRegistryDispatch::ClearWsfMemoryCache(cache) = cache else {
        panic!("manual cache purge must select its actor");
    };
    assert!(cache.scheduler_metadata().is_none());

    let demand = select_registry_manual_run(
        AdminOperationName::DemandEventsRefresh,
        &ownership,
        171_400,
        0xaf,
    );
    let AdmittedManualRegistryDispatch::DemandEventsRefresh(demand) = demand else {
        panic!("manual demand refresh must select its actor");
    };
    assert!(demand.scheduler_metadata().is_none());

    let fare = select_registry_manual_run(
        AdminOperationName::FareCatalogRefresh,
        &ownership,
        171_500,
        0xb0,
    );
    let AdmittedManualRegistryDispatch::FareCatalogRefresh(fare) = fare else {
        panic!("manual fare refresh must select its actor");
    };
    assert!(fare.scheduler_metadata().is_none());

    let google = select_registry_manual_run(
        AdminOperationName::GoogleRoutesUsageExport,
        &ownership,
        171_600,
        0xb1,
    );
    let AdmittedManualRegistryDispatch::GoogleRoutesUsageExport(google) = google else {
        panic!("manual Google export must select its actor");
    };
    assert!(google.scheduler_metadata().is_none());

    let leaderboard = select_registry_manual_run(
        AdminOperationName::LeaderboardRebuild,
        &ownership,
        171_650,
        0xb2,
    );
    let AdmittedManualRegistryDispatch::LeaderboardRebuild(leaderboard) = leaderboard else {
        panic!("manual leaderboard rebuild must select its actor");
    };
    assert!(!leaderboard.has_scheduler_metadata());
    assert_eq!(
        leaderboard.phase(),
        crate::admitted_leaderboard_rebuild::AdmittedLeaderboardRebuildPhase::Ready
    );

    let openai = select_registry_manual_run(
        AdminOperationName::OpenaiCameraLineDetectionRefresh,
        &ownership,
        171_675,
        0xb3,
    );
    let AdmittedManualRegistryDispatch::OpenaiCameraLineDetectionRefresh(openai) = openai else {
        panic!("manual OpenAI camera refresh must select its fixed-slot actor");
    };
    assert_eq!(openai.phase(), AdmittedOpenaiCameraRefreshPhase::Ready);
    assert!(openai.scheduler_metadata().is_none());
    assert_eq!(openai.run().heartbeat_interval_ms(), None);

    let tide = select_registry_manual_run(
        AdminOperationName::TideForecastRefresh,
        &ownership,
        171_700,
        0xb4,
    );
    let AdmittedManualRegistryDispatch::TideForecastRefresh(tide) = tide else {
        panic!("manual tide refresh must select its actor");
    };
    assert_eq!(tide.phase(), AdmittedTideForecastPhase::Ready);

    let weather = select_registry_manual_run(
        AdminOperationName::WeatherForecastRefresh,
        &ownership,
        171_800,
        0xb5,
    );
    let AdmittedManualRegistryDispatch::WeatherForecastRefresh(weather) = weather else {
        panic!("manual weather refresh must select its actor");
    };
    assert!(weather.scheduler_metadata().is_none());
}

/// Select both actual manual Supporter bodies after their original fixture acquisitions.
#[test]
fn common_admitted_registry_dispatch_selects_actual_supporter_actors() {
    let ownership = active_scheduler(173);
    let selected = select_registry_manual_run(
        AdminOperationName::SupporterEntitlementReconcile,
        &ownership,
        173_000,
        0xb7,
    );
    let AdmittedManualRegistryDispatch::SupporterEntitlementReconcile(body) = selected else {
        panic!("manual Supporter recovery must select its actual retained body");
    };
    assert_eq!(
        body.run().requested_operation(),
        AdminOperationName::SupporterEntitlementReconcile
    );
    assert_eq!(
        body.run().lease_operation(),
        AdminOperationName::SupporterEntitlementReconcile
    );
    assert!(body.run().admission_open());

    let selected = select_registry_manual_run(
        AdminOperationName::SupporterProviderActionWindowCleanup,
        &ownership,
        173_100,
        0xb8,
    );
    let AdmittedManualRegistryDispatch::SupporterProviderActionWindowCleanup(body) = selected
    else {
        panic!("manual Supporter cleanup must select its actual joined SQL body");
    };
    assert_eq!(
        body.run().requested_operation(),
        AdminOperationName::SupporterProviderActionWindowCleanup
    );
    assert_eq!(
        body.run().lease_operation(),
        AdminOperationName::SupporterProviderActionWindowCleanup
    );
    assert_eq!(
        body.phase(),
        AdmittedSupporterActionWindowCleanupPhase::Ready
    );
}

/// Scheduler rosters exclude manual-only and direct-only actors without inventing provenance.
#[test]
fn common_admitted_registry_dispatch_rejects_partial_scope_intact() {
    let ownership = active_scheduler(172);

    let owner_roster =
        registry_scheduler_registrations(RegistrySchedulerProcessRole::SchedulerOwner, GOOGLE_OFF);
    let passive_roster =
        registry_scheduler_registrations(RegistrySchedulerProcessRole::PassiveWeb, GOOGLE_OFF);
    // neither real scheduler role can construct sealed custody for these manual-only actors
    assert!(
        owner_roster
            .iter()
            .chain(&passive_roster)
            .all(|registration| {
                !matches!(
                    registration.task,
                    RegistrySchedulerTask::OwnerOperation(
                        AdminOperationName::LeaderboardRebuild
                            | AdminOperationName::SupporterEntitlementReconcile
                            | AdminOperationName::SupporterProviderActionWindowCleanup
                            | AdminOperationName::TideForecastRefresh
                            | AdminOperationName::WeatherForecastRefresh
                    )
                )
            })
    );

    let internal = select_registry_manual_run(
        AdminOperationName::WsfNotifyingRefresh,
        &ownership,
        172_100,
        0xb5,
    );
    let AdmittedManualRegistryDispatch::Rejected(internal) = internal else {
        panic!("internal WSF notifying key must remain unsupported manually");
    };
    assert_eq!(
        internal.requested_operation(),
        AdminOperationName::WsfNotifyingRefresh
    );
    assert!(internal.admission_open());
}
