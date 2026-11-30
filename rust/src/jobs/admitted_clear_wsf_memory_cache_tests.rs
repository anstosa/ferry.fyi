// Verify schedule-only cache replacement and admitted operation custody with fake local effects.

use crate::admitted_clear_wsf_memory_cache::{
    AdmittedClearWsfMemoryCacheBody, AdmittedClearWsfMemoryCacheError,
    AdmittedClearWsfMemoryCacheProvenance, AdmittedClearWsfMemoryCacheRun,
    AdmittedClearWsfMemoryCacheSelection, AdmittedClearWsfMemoryCacheTerminalTransition,
    AdmittedManualClearWsfMemoryCacheSelection, SCHEDULE_CACHE_KEY, ScheduleCachePartition,
};
use crate::{
    api::admin_operations_route::AdminOperationName,
    current_scheduler_registrations::{CalendarRegistration, RegistrationTiming, SchedulerMinute},
    schedule::TimeZone,
};
use std::collections::BTreeMap;

struct CatalogFixture {
    cameras: BTreeMap<&'static str, &'static str>,
    in_flight_job_count: usize,
    routes: BTreeMap<&'static str, &'static str>,
    schedules: ScheduleCachePartition<&'static str>,
    seed_complete: bool,
    terminals: BTreeMap<&'static str, &'static str>,
    updated_at_ms: i64,
    vessels: BTreeMap<&'static str, &'static str>,
}

impl CatalogFixture {
    /// Construct one populated cache fixture with non-schedule state alongside the typed partition.
    fn populated() -> Self {
        Self {
            cameras: BTreeMap::from([("camera-1", "Mukilteo")]),
            in_flight_job_count: 2,
            routes: BTreeMap::from([("muk-cl", "Mukilteo / Clinton")]),
            schedules: ScheduleCachePartition::new(BTreeMap::from([
                ("muk-cl-1".to_owned(), "morning"),
                ("muk-cl-2".to_owned(), "evening"),
            ])),
            seed_complete: true,
            terminals: BTreeMap::from([("7", "Mukilteo")]),
            updated_at_ms: 1_767_999_123_456,
            vessels: BTreeMap::from([("walla-walla", "Walla Walla")]),
        }
    }
}

struct FailingCache {
    purge_calls: usize,
}

impl crate::clear_wsf_memory_cache::WsfMemoryCache for FailingCache {
    type Error = &'static str;

    /// Record one local purge attempt and fail without any external effect.
    fn purge(&mut self) -> Result<(), Self::Error> {
        self.purge_calls += 1;
        Err("fake purge failure")
    }
}

struct CountingCache {
    purge_calls: usize,
}

impl crate::clear_wsf_memory_cache::WsfMemoryCache for CountingCache {
    type Error = core::convert::Infallible;

    /// Record a local purge that must remain behind owner admission.
    fn purge(&mut self) -> Result<(), Self::Error> {
        self.purge_calls += 1;
        Ok(())
    }
}

/// Acquire one explicit manual run after the real common-row transaction commits.
fn acquire_clear_cache_manual(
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
    .expect("manual clear-cache fixture acquisition must commit");
    // only a committed acquisition can expose the inert run controller
    let crate::admin_operation_acquisition::AdminOperationAcquisition::Acquired(committed) =
        acquired
    else {
        panic!("manual clear-cache fixture must acquire its row");
    };
    let run = committed
        .start(
            ownership,
            crate::admin_operation_run::AdminOperationRun::from_permit,
        )
        .expect("manual clear-cache fixture owner must remain active");
    (run, inputs, database)
}

/// The real recurring source replaces only schedules and retains old published snapshots.
#[test]
fn admitted_clear_cache_selects_real_schedule_and_replaces_only_schedule_partition() {
    let ownership = active_scheduler(160);
    let work = recurring_owner_operation(&ownership, "daily in-memory cache purge");
    let metadata = work.metadata();
    assert_eq!(metadata.registration().name, "daily in-memory cache purge");
    assert!(matches!(
        metadata.registration().timing,
        RegistrationTiming::Scheduled(CalendarRegistration {
            hour: Some(4),
            minute: SchedulerMinute::Exact(0),
            second: 0,
            time_zone: TimeZone::ServerLocal,
        })
    ));
    let mut inputs = lifecycle_inputs(160_000, 0xa0);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let AdmittedClearWsfMemoryCacheSelection::Accepted(mut body) =
        AdmittedClearWsfMemoryCacheBody::select_scheduled(admitted)
    else {
        panic!("canonical 04:00 recurring cache purge must select");
    };
    assert!(matches!(
        body.provenance(),
        AdmittedClearWsfMemoryCacheProvenance::RecurringScheduler(source)
            if source == metadata
    ));
    assert_eq!(SCHEDULE_CACHE_KEY, "schedules");

    let mut catalogs = CatalogFixture::populated();
    let held_snapshot = catalogs.schedules.snapshot();
    let cameras = catalogs.cameras.clone();
    let routes = catalogs.routes.clone();
    let terminals = catalogs.terminals.clone();
    let vessels = catalogs.vessels.clone();
    assert_eq!(
        body.execute(&ownership, &mut catalogs.schedules),
        AdmittedClearWsfMemoryCacheRun::Completed
    );
    assert!(catalogs.schedules.is_empty());
    assert_eq!(held_snapshot.len(), 2);
    assert_eq!(held_snapshot.get("muk-cl-1"), Some(&"morning"));
    assert_eq!(catalogs.cameras, cameras);
    assert_eq!(catalogs.routes, routes);
    assert_eq!(catalogs.terminals, terminals);
    assert_eq!(catalogs.vessels, vessels);
    assert_eq!(catalogs.in_flight_job_count, 2);
    assert!(catalogs.seed_complete);
    assert_eq!(catalogs.updated_at_ms, 1_767_999_123_456);
    assert_eq!(
        body.execute(&ownership, &mut catalogs.schedules),
        AdmittedClearWsfMemoryCacheRun::AlreadyTerminal {
            outcome: LeaseOutcome::Succeeded,
        }
    );

    let AdmittedClearWsfMemoryCacheTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("successful schedule purge must expose terminal finish custody");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
}

/// Manual execution carries no scheduler metadata and never retries a failed purge.
#[test]
fn admitted_clear_cache_manual_failure_runs_once_without_scheduler_telemetry() {
    let ownership = active_scheduler(161);
    let (run, mut inputs, mut database) = acquire_clear_cache_manual(
        &ownership,
        AdminOperationName::ClearWsfMemoryCache,
        161_000,
        0xa1,
    );
    let AdmittedManualClearWsfMemoryCacheSelection::Accepted(mut body) =
        AdmittedClearWsfMemoryCacheBody::select_authorized_manual(run)
    else {
        panic!("authorized manual clear-cache run must select");
    };
    assert_eq!(
        body.provenance(),
        AdmittedClearWsfMemoryCacheProvenance::ManualAdmin
    );
    assert!(body.scheduler_metadata().is_none());
    let mut cache = FailingCache { purge_calls: 0 };
    assert_eq!(
        body.execute(&ownership, &mut cache),
        AdmittedClearWsfMemoryCacheRun::Failed(AdmittedClearWsfMemoryCacheError::Purge(
            "fake purge failure"
        ))
    );
    assert_eq!(cache.purge_calls, 1);
    assert_eq!(
        body.execute(&ownership, &mut cache),
        AdmittedClearWsfMemoryCacheRun::AlreadyTerminal {
            outcome: LeaseOutcome::Failed,
        }
    );
    assert_eq!(cache.purge_calls, 1);
    let AdmittedClearWsfMemoryCacheTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("failed manual purge must expose terminal finish custody");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Failed);
}

/// Owner loss before the synchronous gate prevents any cache mutation.
#[test]
fn admitted_clear_cache_owner_loss_suppresses_the_local_effect() {
    let mut ownership = active_scheduler(162);
    let (run, mut inputs, mut database) = acquire_clear_cache_manual(
        &ownership,
        AdminOperationName::ClearWsfMemoryCache,
        162_000,
        0xa2,
    );
    let AdmittedManualClearWsfMemoryCacheSelection::Accepted(mut body) =
        AdmittedClearWsfMemoryCacheBody::select_authorized_manual(run)
    else {
        panic!("authorized manual clear-cache run must select");
    };
    ownership.lose_owner(OwnerEpoch::new(162)).unwrap();
    let mut cache = CountingCache { purge_calls: 0 };
    assert!(matches!(
        body.execute(&ownership, &mut cache),
        AdmittedClearWsfMemoryCacheRun::Failed(AdmittedClearWsfMemoryCacheError::EffectAdmission(
            _
        ))
    ));
    assert_eq!(cache.purge_calls, 0);
    let AdmittedClearWsfMemoryCacheTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("denied purge must retain failed finish custody");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Failed);
}

/// Late renewal loss downgrades an already-completed purge before fenced finish.
#[test]
fn admitted_clear_cache_late_renewal_loss_forces_failed_terminal_outcome() {
    let ownership = active_scheduler(163);
    let (mut run, mut inputs, mut database) = acquire_clear_cache_manual(
        &ownership,
        AdminOperationName::ClearWsfMemoryCache,
        163_000,
        0xa3,
    );
    let renewal = run.begin_renewal().unwrap();
    let AdmittedManualClearWsfMemoryCacheSelection::Accepted(mut body) =
        AdmittedClearWsfMemoryCacheBody::select_authorized_manual(run)
    else {
        panic!("authorized manual clear-cache run must select");
    };
    let mut schedules =
        ScheduleCachePartition::new(BTreeMap::from([("muk-cl-1".to_owned(), "morning")]));
    assert_eq!(
        body.execute(&ownership, &mut schedules),
        AdmittedClearWsfMemoryCacheRun::Completed
    );
    let AdmittedClearWsfMemoryCacheTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("successful purge must expose terminal custody");
    };
    assert_eq!(completed.outcome(), LeaseOutcome::Succeeded);
    database.row.as_mut().unwrap().lease_token = Some("replacement-token".to_owned());
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        completed.observe_renewal(receipt).unwrap(),
        crate::admin_operation_run::AdminOperationRenewalOutcome::Lost(_)
    ));
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    inputs.lease_times.push_back(163_005);
    inputs.model_times.push_back(163_006);
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(!finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Running);
}

/// Unsupported scheduled and manual custody is returned without opening any effect.
#[test]
fn admitted_clear_cache_rejects_unrelated_custody_intact() {
    let ownership = active_scheduler(164);
    let work = recurring_owner_operation(&ownership, "long WSF refresh");
    let mut inputs = lifecycle_inputs(164_000, 0xa4);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let AdmittedClearWsfMemoryCacheSelection::Rejected(admitted) =
        AdmittedClearWsfMemoryCacheBody::select_scheduled(admitted)
    else {
        panic!("WSF long custody must not become a cache purge");
    };
    assert_eq!(
        admitted.run().requested_operation(),
        AdminOperationName::WsfLongRefresh
    );
    assert!(admitted.run().admission_open());

    let (run, _, _) = acquire_clear_cache_manual(
        &ownership,
        AdminOperationName::WsfLongRefresh,
        164_100,
        0xa5,
    );
    let AdmittedManualClearWsfMemoryCacheSelection::Rejected(run) =
        AdmittedClearWsfMemoryCacheBody::select_authorized_manual(run)
    else {
        panic!("manual WSF long custody must not become a cache purge");
    };
    assert_eq!(
        run.requested_operation(),
        AdminOperationName::WsfLongRefresh
    );
    assert_eq!(run.lease_operation(), AdminOperationName::WsfRefresh);
    assert!(run.admission_open());
}
