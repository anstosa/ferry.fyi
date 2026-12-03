//! verify admitted fare catalog callback and detached custody

use super::*;
use crate::{
    admin_operation::{LeaseToken, OperationStatus},
    admin_operation_acquisition::{
        AdminOperationAcquisition, AdminOperationAcquisitionDatabase,
        AdminOperationAcquisitionInputs, AdminOperationLeaseRow, MarkAdminOperationRunning,
        acquire_admin_operation_lease,
    },
    admin_operation_run::{
        AdminOperationRunDatabase, AdminOperationRunInputs, FinishAdminOperationLease,
        RenewAdminOperationLease,
    },
    current_scheduler_registrations::{
        GoogleMonitoringRegistrationConfig, RegistrationTiming, SchedulerMinute,
        SchedulerProcessRole, current_scheduler_registrations,
    },
    fare_catalog_refresh::{FareCatalogRequest, FareCatalogWarmAdmission},
    ownership::OwnerEpoch,
    persistence::admin_operation_sql::AdminOperationStatement,
};
use std::collections::VecDeque;

#[derive(Default)]
struct Inputs {
    acquisition_now_ms: i64,
    lease_times: VecDeque<i64>,
    model_times: VecDeque<i64>,
    tokens: VecDeque<LeaseToken>,
}

impl AdminOperationAcquisitionInputs for Inputs {
    type Error = &'static str;
    /// return one acquisition clock
    fn acquisition_now_ms(&mut self) -> Result<i64, Self::Error> {
        Ok(self.acquisition_now_ms)
    }
    /// return one model clock
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.model_times.pop_front().ok_or("missing model clock")
    }
    /// return one opaque token
    fn new_lease_token(&mut self) -> Result<LeaseToken, Self::Error> {
        self.tokens.pop_front().ok_or("missing token")
    }
}

impl AdminOperationRunInputs for Inputs {
    type Error = &'static str;
    /// return one lease clock
    fn lease_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.lease_times.pop_front().ok_or("missing lease clock")
    }
    /// return one terminal model clock
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.model_times.pop_front().ok_or("missing model clock")
    }
}

#[derive(Default)]
struct LeaseDatabase {
    row: Option<AdminOperationLeaseRow>,
}

impl AdminOperationAcquisitionDatabase for LeaseDatabase {
    type Error = &'static str;
    /// accept begin
    fn begin(&mut self, _: AdminOperationStatement) -> Result<(), Self::Error> {
        Ok(())
    }
    /// reject unused begin disposal
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        Err("unexpected begin disposal")
    }
    /// return current row
    fn lock_row(
        &mut self,
        _: AdminOperationStatement,
        _: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        Ok(self.row.clone().into_iter().collect())
    }
    /// insert one idle row
    fn ensure_row(
        &mut self,
        _: AdminOperationStatement,
        operation: &'static str,
        at_ms: i64,
    ) -> Result<u64, Self::Error> {
        // only first use inserts
        if self.row.is_some() {
            return Ok(0);
        }
        self.row = Some(AdminOperationLeaseRow {
            created_at_ms: at_ms,
            ended_at_ms: None,
            error: None,
            lease_expires_at_ms: None,
            lease_token: None,
            operation: operation.to_owned(),
            result: None,
            started_at_ms: None,
            status: OperationStatus::Idle,
            updated_at_ms: at_ms,
        });
        Ok(1)
    }
    /// apply running state
    fn mark_running(
        &mut self,
        _: AdminOperationStatement,
        mutation: MarkAdminOperationRunning<'_>,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        let row = AdminOperationLeaseRow {
            created_at_ms: self.row.as_ref().unwrap().created_at_ms,
            ended_at_ms: None,
            error: None,
            lease_expires_at_ms: Some(mutation.lease_expires_at_ms),
            lease_token: Some(mutation.lease_token.to_owned()),
            operation: mutation.operation.to_owned(),
            result: None,
            started_at_ms: Some(mutation.started_at_ms),
            status: OperationStatus::Running,
            updated_at_ms: mutation.updated_at_ms,
        };
        self.row = Some(row.clone());
        Ok(vec![row])
    }
    /// accept commit
    fn commit(&mut self, _: AdminOperationStatement) -> Result<(), Self::Error> {
        Ok(())
    }
    /// reject unused commit disposal
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        Err("unexpected commit disposal")
    }
    /// reject unused rollback
    fn rollback(&mut self, _: AdminOperationStatement) -> Result<(), Self::Error> {
        Err("unexpected rollback")
    }
    /// reject unused rollback disposal
    fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        Err("unexpected rollback disposal")
    }
}

impl AdminOperationRunDatabase for LeaseDatabase {
    type Error = &'static str;
    /// renew only exact active token
    fn renew_lease(
        &mut self,
        _: AdminOperationStatement,
        mutation: RenewAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        let Some(row) = self.row.as_mut() else {
            return Ok(0);
        };
        // replaced rows reject old token
        if row.status != OperationStatus::Running
            || row.lease_token.as_deref() != Some(mutation.lease_token)
        {
            return Ok(0);
        }
        row.lease_expires_at_ms = Some(mutation.lease_expires_at_ms);
        row.updated_at_ms = mutation.updated_at_ms;
        Ok(1)
    }
    /// finish only exact active token
    fn finish_operation(
        &mut self,
        _: AdminOperationStatement,
        mutation: FinishAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        let Some(row) = self.row.as_mut() else {
            return Ok(0);
        };
        // replaced rows reject old token
        if row.status != OperationStatus::Running
            || row.lease_token.as_deref() != Some(mutation.lease_token)
        {
            return Ok(0);
        }
        row.ended_at_ms = Some(mutation.ended_at_ms);
        row.error = mutation.error.map(str::to_owned);
        row.lease_expires_at_ms = None;
        row.lease_token = None;
        row.result = mutation.result.map(str::to_owned);
        row.status = mutation.status;
        row.updated_at_ms = mutation.updated_at_ms;
        Ok(1)
    }
    /// return authoritative row
    fn read_state(
        &mut self,
        _: AdminOperationStatement,
        _: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        Ok(self.row.clone().into_iter().collect())
    }
}

#[derive(Clone)]
struct Fetch {
    token: FareCatalogWarmToken,
}
struct Effects {
    due: Vec<FareCatalogRequest>,
    fetches: Vec<Fetch>,
    saves: Vec<(FareCatalogWarmToken, &'static str)>,
}
impl Effects {
    /// construct inert ports
    fn new() -> Self {
        Self {
            due: Vec::new(),
            fetches: Vec::new(),
            saves: Vec::new(),
        }
    }
}
impl FareCatalogRefreshEffects for Effects {
    type Catalog = &'static str;
    type Error = &'static str;
    /// return Pacific service date
    fn current_pacific_trip_date(&mut self) -> String {
        "2026-07-20".to_owned()
    }
    /// retain provider start
    fn start_catalog_provider(&mut self, _: &FareCatalogRequest, token: FareCatalogWarmToken) {
        self.fetches.push(Fetch { token });
    }
    /// retain store start
    fn start_catalog_store(&mut self, catalog: Self::Catalog, token: FareCatalogWarmToken) {
        self.saves.push((token, catalog));
    }
    /// return due clock
    fn now_epoch_milliseconds(&mut self) -> i64 {
        1_778_000_000_999
    }
    /// return due candidates
    fn find_refresh_candidates(
        &mut self,
        before: i64,
        limit: usize,
    ) -> Result<Vec<FareCatalogRequest>, Self::Error> {
        assert_eq!((before, limit), (1_777_978_400, 12));
        Ok(self.due.clone())
    }
}

/// prove exact stage checks reject premature and duplicate callbacks
#[test]
fn daily_callbacks_require_exact_stage() {
    let scheduler = active_scheduler(51);
    let (run, _, _) = manual_run(&scheduler, 51_000);
    let AdmittedManualFareCatalogRefreshSelection::Accepted(mut body) =
        select_admitted_manual_fare_catalog_refresh(run)
    else {
        panic!("must select");
    };
    assert_eq!(body.scheduler_metadata(), None);
    let mut warms = FareCatalogWarmState::new();
    let mut effects = Effects::new();
    assert!(matches!(
        body.start(&scheduler, &mut warms, &mut effects),
        AdmittedFareCatalogRefreshStep::Running
    ));
    let token = effects.fetches[0].token;
    assert!(matches!(
        body.complete_store(
            &scheduler,
            token,
            Ok::<_, &'static str>(()),
            &mut warms,
            &mut effects
        ),
        AdmittedFareCatalogStoreCallback::Rejected { .. }
    ));
    assert!(matches!(
        body.complete_provider(
            &scheduler,
            token,
            Ok::<_, &'static str>(FareCatalogProviderResult::Cacheable("catalog")),
            &mut warms,
            &mut effects
        ),
        AdmittedFareCatalogProviderCallback::Accepted(AdmittedFareCatalogRefreshStep::Running)
    ));
    assert_eq!(effects.saves, vec![(token, "catalog")]);
    assert!(matches!(
        body.complete_provider(
            &scheduler,
            token,
            Ok::<_, &'static str>(FareCatalogProviderResult::Unavailable),
            &mut warms,
            &mut effects
        ),
        AdmittedFareCatalogProviderCallback::Rejected { .. }
    ));
    assert!(matches!(
        body.complete_store(
            &scheduler,
            token,
            Ok::<_, &'static str>(()),
            &mut warms,
            &mut effects
        ),
        AdmittedFareCatalogStoreCallback::Accepted(AdmittedFareCatalogRefreshStep::Running)
    ));
}

/// prove due provider storage remains detached after outer completion
#[test]
fn due_provider_stores_after_outer_completion() {
    let scheduler = active_scheduler(52);
    let (run, _, _) = manual_run(&scheduler, 52_000);
    let AdmittedManualFareCatalogRefreshSelection::Accepted(mut body) =
        select_admitted_manual_fare_catalog_refresh(run)
    else {
        panic!("must select");
    };
    let mut warms = FareCatalogWarmState::new();
    let mut effects = Effects::new();
    effects.due = vec![request("16", "21", "2026-07-21")];
    assert!(matches!(
        body.start(&scheduler, &mut warms, &mut effects),
        AdmittedFareCatalogRefreshStep::Running
    ));
    let result = finish_today(&mut body, &scheduler, &mut warms, &mut effects);
    assert_eq!((result.today.started, result.due.started), (31, 1));
    let token = effects.fetches.last().unwrap().token;
    let AdmittedFareCatalogTerminalTransition::Ready(mut completed) = body.into_terminal() else {
        panic!("must complete");
    };
    assert!(matches!(
        completed.complete_detached_provider(
            &scheduler,
            token,
            Ok::<_, &'static str>(FareCatalogProviderResult::Cacheable("due")),
            &mut warms,
            &mut effects
        ),
        DetachedFareCatalogProviderCallback::Accepted(FareCatalogWarmEvent::Saving { .. })
    ));
    assert_eq!(effects.saves.last(), Some(&(token, "due")));
    assert!(matches!(
        completed.complete_detached_store(token, Ok::<_, &'static str>(()), &mut warms),
        DetachedFareCatalogStoreCallback::Accepted(FareCatalogWarmEvent::Finished { .. })
    ));
}

/// prove renewal join preserves detached callback outcome
#[test]
fn detached_provider_waits_for_renewal_join() {
    let scheduler = active_scheduler(53);
    let (run, mut inputs, mut database) = manual_run(&scheduler, 53_000);
    let AdmittedManualFareCatalogRefreshSelection::Accepted(mut body) =
        select_admitted_manual_fare_catalog_refresh(run)
    else {
        panic!("must select");
    };
    let renewal = body.begin_renewal().unwrap();
    let mut warms = FareCatalogWarmState::new();
    let mut effects = Effects::new();
    effects.due = vec![request("16", "21", "2026-07-21")];
    assert!(matches!(
        body.start(&scheduler, &mut warms, &mut effects),
        AdmittedFareCatalogRefreshStep::Running
    ));
    finish_today(&mut body, &scheduler, &mut warms, &mut effects);
    let token = effects.fetches.last().unwrap().token;
    let AdmittedFareCatalogTerminalTransition::Ready(mut completed) = body.into_terminal() else {
        panic!("must complete");
    };
    assert!(matches!(
        completed.complete_detached_provider(
            &scheduler,
            token,
            Ok::<_, &'static str>(FareCatalogProviderResult::Unavailable),
            &mut warms,
            &mut effects
        ),
        DetachedFareCatalogProviderCallback::Rejected { .. }
    ));
    let receipt = renewal.execute(&scheduler, &mut inputs, &mut database);
    assert!(matches!(
        completed.observe_renewal(receipt, &mut warms),
        Ok(AdminOperationRenewalOutcome::Renewed { .. })
    ));
    assert!(matches!(
        completed.complete_detached_provider(
            &scheduler,
            token,
            Ok::<_, &'static str>(FareCatalogProviderResult::Unavailable),
            &mut warms,
            &mut effects
        ),
        DetachedFareCatalogProviderCallback::Accepted(FareCatalogWarmEvent::Finished { .. })
    ));
}

/// prove owner loss retires this actor while preserving unrelated warm custody
#[test]
fn owner_loss_retires_only_daily_actor_tokens() {
    let mut scheduler = active_scheduler(54);
    let (run, _, _) = manual_run(&scheduler, 54_000);
    let AdmittedManualFareCatalogRefreshSelection::Accepted(mut body) =
        select_admitted_manual_fare_catalog_refresh(run)
    else {
        panic!("must select");
    };
    let mut warms = FareCatalogWarmState::new();
    let mut effects = Effects::new();
    let unrelated = request("16", "21", "2026-07-21");
    assert!(matches!(
        warms.start(&unrelated, &mut effects),
        FareCatalogWarmAdmission::Started(_)
    ));
    assert!(matches!(
        body.start(&scheduler, &mut warms, &mut effects),
        AdmittedFareCatalogRefreshStep::Running
    ));
    let actor_token = effects.fetches[1].token;
    scheduler.lose_owner(OwnerEpoch::new(54)).unwrap();
    assert!(matches!(
        body.complete_provider(
            &scheduler,
            actor_token,
            Ok::<_, &'static str>(FareCatalogProviderResult::Cacheable("catalog")),
            &mut warms,
            &mut effects,
        ),
        AdmittedFareCatalogProviderCallback::Failed(
            AdmittedFareCatalogRefreshError::EffectAdmission(_)
        )
    ));
    assert!(effects.saves.is_empty());
    assert!(warms.is_in_flight(&unrelated));
}

/// prove a replacement token at finish seals detached provider-to-store custody
#[test]
fn finish_fence_loss_seals_detached_custody() {
    let scheduler = active_scheduler(55);
    let (run, mut inputs, mut database) = manual_run(&scheduler, 55_000);
    let AdmittedManualFareCatalogRefreshSelection::Accepted(mut body) =
        select_admitted_manual_fare_catalog_refresh(run)
    else {
        panic!("must select");
    };
    let mut warms = FareCatalogWarmState::new();
    let mut effects = Effects::new();
    effects.due = vec![request("16", "21", "2026-07-21")];
    assert!(matches!(
        body.start(&scheduler, &mut warms, &mut effects),
        AdmittedFareCatalogRefreshStep::Running
    ));
    finish_today(&mut body, &scheduler, &mut warms, &mut effects);
    let due_token = effects.fetches.last().unwrap().token;
    let AdmittedFareCatalogTerminalTransition::Ready(mut completed) = body.into_terminal() else {
        panic!("must complete");
    };
    database.row.as_mut().unwrap().lease_token = Some("replacement-token".to_owned());
    let finished = completed
        .finish(&mut inputs, &mut database, &mut warms)
        .unwrap();
    assert!(!finished.updated);
    assert!(completed.detached().is_empty());
    assert!(matches!(
        completed.complete_detached_provider(
            &scheduler,
            due_token,
            Ok::<_, &'static str>(FareCatalogProviderResult::Cacheable("due")),
            &mut warms,
            &mut effects,
        ),
        DetachedFareCatalogProviderCallback::Rejected { .. }
    ));
}

/// prove the three sealed source registrations retain exact timing
#[test]
fn scheduled_sources_remain_deferred_hourly_and_daily() {
    let registrations = current_scheduler_registrations(
        SchedulerProcessRole::SchedulerOwner,
        GoogleMonitoringRegistrationConfig {
            monitoring_project_id: None,
            workload_identity_provider: None,
            aws_region: None,
        },
    );
    let deferred = registrations
        .iter()
        .find(|registration| registration.name == "fare catalog cache")
        .unwrap();
    assert_eq!(
        deferred.timing,
        RegistrationTiming::Deferred {
            delay_ms: 60_000,
            tracked: true,
            unref: true,
        }
    );
    let hourly = registrations
        .iter()
        .find(|registration| registration.name == "hourly fare catalog cache refresh")
        .unwrap();
    assert!(matches!(
        hourly.timing,
        RegistrationTiming::Scheduled(calendar)
            if calendar.hour.is_none()
                && calendar.minute == SchedulerMinute::Exact(15)
                && calendar.second == 0
                && calendar.time_zone == TimeZone::ServerLocal
    ));
    let daily = registrations
        .iter()
        .find(|registration| registration.name == "daily fare catalog warmup")
        .unwrap();
    assert!(matches!(
        daily.timing,
        RegistrationTiming::Scheduled(calendar)
            if calendar.hour == Some(0)
                && calendar.minute == SchedulerMinute::Exact(5)
                && calendar.second == 0
                && calendar.time_zone == TimeZone::AmericaLosAngeles
    ));
}

/// finish today providers as unavailable
fn finish_today(
    body: &mut AdmittedFareCatalogRefreshBody,
    scheduler: &SchedulerOwnership,
    warms: &mut FareCatalogWarmState,
    effects: &mut Effects,
) -> FareCatalogRefreshResult {
    let mut processed = 0;
    // final callback in each slice may start the next three
    loop {
        let tokens = effects
            .fetches
            .iter()
            .take(31)
            .map(|fetch| fetch.token)
            .collect::<Vec<_>>();
        // settle current daily tokens in source order
        while processed < tokens.len() {
            let callback = body.complete_provider(
                scheduler,
                tokens[processed],
                Ok(FareCatalogProviderResult::Unavailable),
                warms,
                effects,
            );
            processed += 1;
            // only final daily callback completes outer operation
            if let AdmittedFareCatalogProviderCallback::Accepted(
                AdmittedFareCatalogRefreshStep::Completed(result),
            ) = callback
            {
                return result;
            }
        }
    }
}

/// construct active owner
fn active_scheduler(epoch: u64) -> SchedulerOwnership {
    let mut scheduler = SchedulerOwnership::booting();
    scheduler.mark_web_ready().unwrap();
    scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
    scheduler
}

/// acquire original dedicated manual run
fn manual_run(
    scheduler: &SchedulerOwnership,
    now_ms: i64,
) -> (AdminOperationRun, Inputs, LeaseDatabase) {
    let mut inputs = Inputs {
        acquisition_now_ms: now_ms,
        lease_times: [now_ms + 3, now_ms + 5].into(),
        model_times: [now_ms + 1, now_ms + 2, now_ms + 4, now_ms + 6].into(),
        tokens: [LeaseToken([0x61; 16])].into(),
    };
    let mut database = LeaseDatabase::default();
    let acquisition = acquire_admin_operation_lease(
        scheduler,
        AdminOperationName::FareCatalogRefresh,
        &mut inputs,
        &mut database,
    )
    .unwrap();
    let AdminOperationAcquisition::Acquired(committed) = acquisition else {
        panic!("must acquire");
    };
    let run = committed
        .start(scheduler, AdminOperationRun::from_permit)
        .unwrap();
    (run, inputs, database)
}

/// construct directional request
fn request(departing: &str, arriving: &str, trip_date: &str) -> FareCatalogRequest {
    FareCatalogRequest {
        arriving_terminal_id: arriving.to_owned(),
        departing_terminal_id: departing.to_owned(),
        round_trip: true,
        trip_date: trip_date.to_owned(),
    }
}
