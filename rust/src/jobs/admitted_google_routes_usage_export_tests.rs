// Verify admitted Google Routes export custody against real registrations and fake effects.

use crate::{
    admitted_google_routes_usage_export::{
        AdmittedGoogleRoutesUsageExportBody, AdmittedGoogleRoutesUsageExportEffects,
        AdmittedGoogleRoutesUsageExportError, AdmittedGoogleRoutesUsageExportProvenance,
        AdmittedGoogleRoutesUsageExportRun, AdmittedGoogleRoutesUsageExportSelection,
        AdmittedGoogleRoutesUsageExportTerminalTransition,
        AdmittedManualGoogleRoutesUsageExportSelection,
    },
    google_routes_usage_export::{
        GoogleRoutesExportInstant, GoogleRoutesMonitoringConfig, GoogleRoutesSku,
        GoogleRoutesUsageExportEffects, GoogleRoutesUsageExportError, GoogleRoutesUsageSnapshot,
        GoogleRoutesWriterInput,
    },
    schedule::TimeZone,
};

const GOOGLE_ON: GoogleMonitoringRegistrationConfig<'static> = GoogleMonitoringRegistrationConfig {
    monitoring_project_id: Some("ferry-monitoring1"),
    workload_identity_provider: Some("//iam.googleapis.com/pool/provider"),
    aws_region: Some("us-west-2"),
};
const GOOGLE_WINTER_CUTOFF_UTC_MS: i64 = 1_767_340_799_999;
const GOOGLE_WINTER_MIDNIGHT_UTC_MS: i64 = 1_767_340_800_000;
const GOOGLE_INTERVAL_DUE_UTC_MS: i64 = 1_767_340_815_000;

struct GoogleRegistrationClock {
    horizon_utc_ms: i64,
    target: &'static str,
}

impl CurrentSchedulerRegistrationUtcClock for GoogleRegistrationClock {
    type Error = Infallible;

    /// Place only the selected Google registration immediately before its known due instant.
    fn utc_cutoff_millis(
        &mut self,
        registration: CurrentSchedulerRegistration,
    ) -> Result<i64, Self::Error> {
        // non-target rows start near the horizon and cannot overtake the selected Google source
        if registration.name != self.target {
            return Ok(self.horizon_utc_ms - 2_000);
        }
        Ok(GOOGLE_WINTER_CUTOFF_UTC_MS)
    }
}

#[derive(Default)]
struct GoogleWinterOffsetPort;

impl SchedulerOffsetSpanPort for GoogleWinterOffsetPort {
    type Error = Infallible;

    /// Supply zero server-local offset and the real winter Pacific minus-eight-hour offset.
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

/// Return one configured Google Routes recurring occurrence through the sealed dispatcher.
fn google_routes_owner_operation(
    ownership: &SchedulerOwnership,
    registration_name: &'static str,
) -> CurrentSchedulerOwnerOperationWork {
    let horizon_utc_ms = match registration_name {
        "Google Routes usage export" => GOOGLE_INTERVAL_DUE_UTC_MS + 1_000,
        "Google Routes billing month reset" => GOOGLE_WINTER_MIDNIGHT_UTC_MS + 1_000,
        _ => panic!("unsupported Google Routes fixture registration"),
    };
    let mut dispatch =
        CurrentSchedulerOwnerDispatch::prepare(ownership, GOOGLE_ON, horizon_utc_ms).unwrap();
    let mut sink = CurrentSchedulerJobSink::new(RecordingSubmission::default());
    let mut startup_clock = StartupClock::default();
    let mut utc_clock = GoogleRegistrationClock {
        horizon_utc_ms,
        target: registration_name,
    };
    let mut offsets = GoogleWinterOffsetPort;
    // complete the source roster so the selected recurring occurrence reaches the sealed sink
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
        // the explicit committed terminal step closes source registration
        if step == CurrentSchedulerOwnerRegistrationStep::Complete {
            break;
        }
    }
    // drain all canonically tied or earlier wakes because the queue delivers one per call
    loop {
        let dispatched = dispatch
            .dispatch_due_recurring(ownership, horizon_utc_ms - 1, &mut offsets, &mut sink)
            .unwrap();
        // an empty wake proves every due callback through the selected instant was delivered
        if dispatched.is_none() {
            break;
        }
    }
    let mut submission = sink.into_submission();
    submission
        .tracked
        .drain(..)
        .find_map(|work| match work {
            CurrentSchedulerTrackedWork::OwnerOperation(work)
                if work.metadata().registration().name == registration_name =>
            {
                Some(work)
            }
            _ => None,
        })
        .expect("configured Google Routes registration must emit one owner operation")
}

/// Acquire one selected scheduled operation while retaining its finish fixtures.
fn acquire_google_routes_scheduled(
    ownership: &SchedulerOwnership,
    registration_name: &'static str,
    at_ms: i64,
    token_byte: u8,
) -> (
    CurrentSchedulerAdmittedOwnerOperation,
    AcquisitionInputs,
    LeaseDatabase,
) {
    let work = google_routes_owner_operation(ownership, registration_name);
    let mut inputs = lifecycle_inputs(at_ms, token_byte);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, ownership, &mut inputs, &mut database);
    (admitted, inputs, database)
}

/// Acquire one explicit manual run with no scheduler registration metadata.
fn acquire_google_routes_manual(
    ownership: &SchedulerOwnership,
    operation: AdminOperationName,
    at_ms: i64,
    token_byte: u8,
) -> (
    crate::admin_operation_run::AdminOperationRun,
    AcquisitionInputs,
    LeaseDatabase,
) {
    let mut inputs = lifecycle_inputs(at_ms, token_byte);
    let mut database = LeaseDatabase::default();
    let acquired = crate::admin_operation_acquisition::acquire_admin_operation_lease(
        ownership,
        operation,
        &mut inputs,
        &mut database,
    )
    .expect("manual Google Routes fixture acquisition must commit");
    let crate::admin_operation_acquisition::AdminOperationAcquisition::Acquired(committed) =
        acquired
    else {
        panic!("manual Google Routes fixture must acquire its row");
    };
    let run = committed
        .start(
            ownership,
            crate::admin_operation_run::AdminOperationRun::from_permit,
        )
        .expect("manual Google Routes fixture owner must remain active");
    (run, inputs, database)
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum GoogleExportCall {
    Capture,
    Prepare,
    Read(GoogleRoutesExportInstant),
    Write(GoogleRoutesExportInstant),
}

struct GoogleExportEffects {
    calls: Vec<GoogleExportCall>,
    capture: Result<GoogleRoutesExportInstant, &'static str>,
    read: Result<Vec<GoogleRoutesUsageSnapshot>, &'static str>,
    write: Result<(), &'static str>,
}

impl GoogleRoutesUsageExportEffects for GoogleExportEffects {
    type Error = &'static str;

    /// Record inert configured-writer preparation without credentials or token exchange.
    fn prepare_configured_writer(
        &mut self,
        _config: GoogleRoutesMonitoringConfig<'_>,
    ) -> Result<(), Self::Error> {
        self.calls.push(GoogleExportCall::Prepare);
        Ok(())
    }

    /// Return privacy-safe fake snapshots while recording the exact captured instant.
    fn read_current_usage(
        &mut self,
        at: &GoogleRoutesExportInstant,
    ) -> Result<Vec<GoogleRoutesUsageSnapshot>, Self::Error> {
        self.calls.push(GoogleExportCall::Read(at.clone()));
        self.read.clone()
    }

    /// Record the exact write instant without contacting Google Monitoring.
    fn write_usage(
        &mut self,
        _snapshots: &[GoogleRoutesUsageSnapshot],
        at: &GoogleRoutesExportInstant,
    ) -> Result<(), Self::Error> {
        self.calls.push(GoogleExportCall::Write(at.clone()));
        self.write
    }
}

impl AdmittedGoogleRoutesUsageExportEffects for GoogleExportEffects {
    /// Capture one deterministic execution-time source instant.
    fn capture_export_instant(&mut self) -> Result<GoogleRoutesExportInstant, Self::Error> {
        self.calls.push(GoogleExportCall::Capture);
        self.capture.clone()
    }
}

/// Construct one origin-free fake usage snapshot.
fn google_usage_snapshot() -> GoogleRoutesUsageSnapshot {
    GoogleRoutesUsageSnapshot {
        attempt_count: 1,
        estimated_billable: 1,
        known_failure_count: 0,
        month: "2026-11".to_owned(),
        sku: GoogleRoutesSku::ComputeRoutesEssentials,
        success_count: 1,
        unresolved_count: 0,
    }
}

/// Both configured schedules select real metadata and execute with one captured instant.
#[test]
fn admitted_google_routes_selects_both_real_sources_and_executes_under_one_run() {
    let ownership = active_scheduler(150);
    let (admitted, mut inputs, mut database) =
        acquire_google_routes_scheduled(&ownership, "Google Routes usage export", 150_000, 0x9a);
    let scheduled_fire = admitted.metadata().scheduled_fire_utc_ms().unwrap();
    assert_eq!(scheduled_fire, GOOGLE_INTERVAL_DUE_UTC_MS);
    let AdmittedGoogleRoutesUsageExportSelection::Accepted(mut body) =
        AdmittedGoogleRoutesUsageExportBody::select_scheduled(admitted)
    else {
        panic!("five-minute Google Routes occurrence must select");
    };
    assert!(matches!(
        body.provenance(),
        AdmittedGoogleRoutesUsageExportProvenance::RecurringScheduler(metadata)
            if metadata.registration().name == "Google Routes usage export"
    ));
    let instant = GoogleRoutesExportInstant {
        pacific_month: "2026-11".to_owned(),
        rfc3339: "2026-11-24T06:15:31.123Z".to_owned(),
    };
    assert_ne!(scheduled_fire.to_string(), instant.rfc3339);
    let mut effects = GoogleExportEffects {
        calls: Vec::new(),
        capture: Ok(instant.clone()),
        read: Ok(vec![google_usage_snapshot()]),
        write: Ok(()),
    };
    assert!(matches!(
        body.execute(
            &ownership,
            &mut effects,
            GoogleRoutesWriterInput::Environment {
                aws_region: Some("us-west-2"),
                project_id: Some("ferry-monitoring1"),
                provider_resource: Some("//iam.googleapis.com/pool/provider"),
            },
        ),
        AdmittedGoogleRoutesUsageExportRun::Completed {
            instant: observed,
            result,
        } if observed == instant && result.series_count == 1
    ));
    assert_eq!(
        effects.calls,
        [
            GoogleExportCall::Capture,
            GoogleExportCall::Prepare,
            GoogleExportCall::Read(instant.clone()),
            GoogleExportCall::Write(instant),
        ]
    );
    let AdmittedGoogleRoutesUsageExportTerminalTransition::Ready(mut completed) =
        body.into_terminal()
    else {
        panic!("successful export must expose terminal finish custody");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);

    let (midnight, _, _) = acquire_google_routes_scheduled(
        &ownership,
        "Google Routes billing month reset",
        150_100,
        0x9b,
    );
    let AdmittedGoogleRoutesUsageExportSelection::Accepted(midnight) =
        AdmittedGoogleRoutesUsageExportBody::select_scheduled(midnight)
    else {
        panic!("midnight-Pacific Google Routes occurrence must select");
    };
    let metadata = midnight.scheduler_metadata().unwrap();
    assert_eq!(
        metadata.registration().name,
        "Google Routes billing month reset"
    );
    assert!(matches!(
        metadata.source(),
        CurrentSchedulerJobSource::Recurring {
            scheduled_fire_utc_ms: GOOGLE_WINTER_MIDNIGHT_UTC_MS,
        }
    ));
    assert!(midnight.run().admission_open());
}

/// Manual execution has no scheduler metadata and fails closed before reads or writes.
#[test]
fn admitted_google_routes_manual_missing_config_stops_before_usage_effects() {
    let ownership = active_scheduler(151);
    let (run, mut inputs, mut database) = acquire_google_routes_manual(
        &ownership,
        AdminOperationName::GoogleRoutesUsageExport,
        151_000,
        0x9c,
    );
    let AdmittedManualGoogleRoutesUsageExportSelection::Accepted(mut body) =
        AdmittedGoogleRoutesUsageExportBody::select_authorized_manual(run)
    else {
        panic!("authorized manual Google Routes run must select");
    };
    assert_eq!(
        body.provenance(),
        AdmittedGoogleRoutesUsageExportProvenance::ManualAdmin
    );
    assert!(body.scheduler_metadata().is_none());
    let instant = GoogleRoutesExportInstant {
        pacific_month: "2026-11".to_owned(),
        rfc3339: "2026-11-24T06:20:00.000Z".to_owned(),
    };
    let mut effects = GoogleExportEffects {
        calls: Vec::new(),
        capture: Ok(instant),
        read: Ok(vec![google_usage_snapshot()]),
        write: Ok(()),
    };
    assert_eq!(
        body.execute(
            &ownership,
            &mut effects,
            GoogleRoutesWriterInput::Environment {
                aws_region: Some("us-west-2"),
                project_id: None,
                provider_resource: Some("provider"),
            },
        ),
        AdmittedGoogleRoutesUsageExportRun::Failed(AdmittedGoogleRoutesUsageExportError::Export(
            GoogleRoutesUsageExportError::NotConfigured
        ))
    );
    assert_eq!(effects.calls, [GoogleExportCall::Capture]);
    let AdmittedGoogleRoutesUsageExportTerminalTransition::Ready(mut completed) =
        body.into_terminal()
    else {
        panic!("failed export must expose terminal finish custody");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Failed);
}

/// A late lost heartbeat downgrades successful export custody before fenced finish.
#[test]
fn admitted_google_routes_late_renewal_loss_forces_failed_terminal_outcome() {
    let ownership = active_scheduler(152);
    let (mut run, mut inputs, mut database) = acquire_google_routes_manual(
        &ownership,
        AdminOperationName::GoogleRoutesUsageExport,
        152_000,
        0x9d,
    );
    let renewal = run.begin_renewal().unwrap();
    let AdmittedManualGoogleRoutesUsageExportSelection::Accepted(mut body) =
        AdmittedGoogleRoutesUsageExportBody::select_authorized_manual(run)
    else {
        panic!("authorized manual Google Routes run must select");
    };
    let mut effects = GoogleExportEffects {
        calls: Vec::new(),
        capture: Ok(GoogleRoutesExportInstant {
            pacific_month: "2026-11".to_owned(),
            rfc3339: "2026-11-24T06:25:00.000Z".to_owned(),
        }),
        read: Ok(vec![google_usage_snapshot()]),
        write: Ok(()),
    };
    assert!(matches!(
        body.execute(&ownership, &mut effects, GoogleRoutesWriterInput::Injected),
        AdmittedGoogleRoutesUsageExportRun::Completed { .. }
    ));
    let AdmittedGoogleRoutesUsageExportTerminalTransition::Ready(mut completed) =
        body.into_terminal()
    else {
        panic!("successful export must expose terminal custody");
    };
    assert_eq!(completed.outcome(), LeaseOutcome::Succeeded);
    database.row.as_mut().unwrap().lease_token = Some("replacement-token".to_owned());
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        completed.observe_renewal(receipt).unwrap(),
        crate::admin_operation_run::AdminOperationRenewalOutcome::Lost(_)
    ));
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    inputs.lease_times.push_back(152_005);
    inputs.model_times.push_back(152_006);
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(!finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Running);
}

/// Unsupported scheduler and manual operations retain their original committed custody.
#[test]
fn admitted_google_routes_rejects_unrelated_custody_without_effects() {
    let ownership = active_scheduler(153);
    let work = recurring_owner_operation(&ownership, "long WSF refresh");
    let mut inputs = lifecycle_inputs(153_000, 0x9e);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let AdmittedGoogleRoutesUsageExportSelection::Rejected(admitted) =
        AdmittedGoogleRoutesUsageExportBody::select_scheduled(admitted)
    else {
        panic!("WSF long custody must not become Google Routes export");
    };
    assert_eq!(
        admitted.run().requested_operation(),
        AdminOperationName::WsfLongRefresh
    );
    assert!(admitted.run().admission_open());

    let (run, _, _) = acquire_google_routes_manual(
        &ownership,
        AdminOperationName::WsfLongRefresh,
        153_100,
        0x9f,
    );
    let AdmittedManualGoogleRoutesUsageExportSelection::Rejected(run) =
        AdmittedGoogleRoutesUsageExportBody::select_authorized_manual(run)
    else {
        panic!("manual WSF long custody must not become Google Routes export");
    };
    assert_eq!(
        run.requested_operation(),
        AdminOperationName::WsfLongRefresh
    );
    assert_eq!(run.lease_operation(), AdminOperationName::WsfRefresh);
    assert!(run.admission_open());
}
