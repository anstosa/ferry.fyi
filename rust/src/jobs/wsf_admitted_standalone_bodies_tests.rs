//! verify scheduled standalone WSF bodies through real committed lease custody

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
    current_scheduler_clock::{
        SchedulerOffsetSpanPort, SchedulerOffsetSpanRequest, SchedulerUtcOffsetSpan,
    },
    current_scheduler_job_sink::{
        CurrentSchedulerDirectWork, CurrentSchedulerJobSink, CurrentSchedulerJobSubmission,
        CurrentSchedulerOwnerOperationStart, CurrentSchedulerOwnerOperationWork,
        CurrentSchedulerTrackedWork,
    },
    current_scheduler_owner_dispatch::{
        CurrentSchedulerOwnerDispatch, CurrentSchedulerOwnerRegistrationStep,
        CurrentSchedulerRegistrationUtcClock,
    },
    current_scheduler_registrations::{
        CurrentSchedulerRegistration, GoogleMonitoringRegistrationConfig,
    },
    current_scheduler_startup::CurrentSchedulerStartupClock,
    ownership::{OwnerEpoch, SchedulerOwnership},
    persistence::admin_operation_sql::AdminOperationStatement,
    wsf_long_refresh::{WsfLongBranchStart, WsfLongParallelBranch, WsfLongRefreshToken},
    wsf_normal_route_vessels::{
        NORMAL_ROUTE_REQUEST_CONCURRENCY, NORMAL_ROUTE_SAMPLE_DAYS, NormalRouteCapacity,
        NormalRoutePair, NormalRouteVesselAssignment, NormalRouteVesselObservation,
    },
};
use core::{cmp::Ordering, convert::Infallible};
use std::{collections::VecDeque, string::String, vec, vec::Vec};

const CUTOFF_UTC_MS: i64 = 1_767_240_299_999;
const HORIZON_UTC_MS: i64 = CUTOFF_UTC_MS + 86_400_001;
const GOOGLE_OFF: GoogleMonitoringRegistrationConfig<'static> =
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: None,
        workload_identity_provider: None,
        aws_region: None,
    };
const NODE_OPERATIONS: &str = include_str!("../../../server/lib/admin/operations.ts");
const WSF_SOURCE: &str = include_str!("../../../server/lib/wsf/index.ts");

#[derive(Default)]
struct StartupClock;

impl CurrentSchedulerStartupClock for StartupClock {
    type Error = Infallible;

    /// return one deterministic monotonic instant
    fn monotonic_millis(&mut self) -> Result<u64, Self::Error> {
        Ok(0)
    }
}

struct RegistrationClock {
    target: &'static str,
}

impl CurrentSchedulerRegistrationUtcClock for RegistrationClock {
    type Error = Infallible;

    /// make only the selected recurring registration due
    fn utc_cutoff_millis(
        &mut self,
        registration: CurrentSchedulerRegistration,
    ) -> Result<i64, Self::Error> {
        // non-target registrations remain beyond the dispatch horizon
        if registration.name == self.target {
            return Ok(CUTOFF_UTC_MS);
        }
        Ok(HORIZON_UTC_MS - 2_000)
    }
}

#[derive(Default)]
struct OffsetPort;

impl SchedulerOffsetSpanPort for OffsetPort {
    type Error = Infallible;

    /// return one exact zero-offset span
    fn offset_spans(
        &mut self,
        request: SchedulerOffsetSpanRequest,
    ) -> Result<Vec<SchedulerUtcOffsetSpan>, Self::Error> {
        Ok(vec![SchedulerUtcOffsetSpan {
            start_utc_ms: request.start_utc_ms,
            end_utc_ms: request.end_utc_ms,
            offset_minutes: 0,
        }])
    }
}

#[derive(Default)]
struct RecordingSubmission {
    tracked: Vec<CurrentSchedulerTrackedWork>,
}

impl CurrentSchedulerJobSubmission for RecordingSubmission {
    type Error = Infallible;

    /// ignore unrelated synchronous startup work
    fn run_synchronous(&mut self, _work: CurrentSchedulerDirectWork) -> Result<(), Self::Error> {
        Ok(())
    }

    /// retain every tracked occurrence for exact selection
    fn submit_tracked(&mut self, work: CurrentSchedulerTrackedWork) -> Result<(), Self::Error> {
        self.tracked.push(work);
        Ok(())
    }

    /// ignore unrelated deferred direct work
    fn submit_untracked_deferred(
        &mut self,
        _work: CurrentSchedulerDirectWork,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}

#[derive(Default)]
struct Inputs {
    acquisition_now_ms: i64,
    lease_times: VecDeque<i64>,
    model_times: VecDeque<i64>,
    tokens: VecDeque<LeaseToken>,
}

impl AdminOperationAcquisitionInputs for Inputs {
    type Error = &'static str;

    /// return callback execution time
    fn acquisition_now_ms(&mut self) -> Result<i64, Self::Error> {
        Ok(self.acquisition_now_ms)
    }

    /// return the next model timestamp
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.model_times.pop_front().ok_or("unexpected model clock")
    }

    /// return the one scripted opaque token
    fn new_lease_token(&mut self) -> Result<LeaseToken, Self::Error> {
        self.tokens.pop_front().ok_or("unexpected token")
    }
}

impl AdminOperationRunInputs for Inputs {
    type Error = &'static str;

    /// return the next lease timestamp
    fn lease_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.lease_times.pop_front().ok_or("unexpected lease clock")
    }

    /// return the next terminal model timestamp
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.model_times.pop_front().ok_or("unexpected model clock")
    }
}

#[derive(Default)]
struct LeaseDatabase {
    finish_calls: usize,
    row: Option<AdminOperationLeaseRow>,
}

impl AdminOperationAcquisitionDatabase for LeaseDatabase {
    type Error = &'static str;

    /// accept one transaction begin
    fn begin(&mut self, _statement: AdminOperationStatement) -> Result<(), Self::Error> {
        Ok(())
    }

    /// reject unused failed-begin disposal
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        Err("unexpected begin disposal")
    }

    /// return the current shared row
    fn lock_row(
        &mut self,
        _statement: AdminOperationStatement,
        operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        assert!(
            self.row
                .as_ref()
                .is_none_or(|row| row.operation == operation)
        );
        Ok(self.row.clone().into_iter().collect())
    }

    /// insert one idle shared row on first use
    fn ensure_row(
        &mut self,
        _statement: AdminOperationStatement,
        operation: &'static str,
        created_and_updated_at_ms: i64,
    ) -> Result<u64, Self::Error> {
        // only the absent fixture row is insertable
        if self.row.is_some() {
            return Ok(0);
        }
        self.row = Some(AdminOperationLeaseRow {
            created_at_ms: created_and_updated_at_ms,
            ended_at_ms: None,
            error: None,
            lease_expires_at_ms: None,
            lease_token: None,
            operation: operation.to_owned(),
            result: None,
            started_at_ms: None,
            status: OperationStatus::Idle,
            updated_at_ms: created_and_updated_at_ms,
        });
        Ok(1)
    }

    /// apply one exact running mutation
    fn mark_running(
        &mut self,
        _statement: AdminOperationStatement,
        mutation: MarkAdminOperationRunning<'_>,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        let created_at_ms = self
            .row
            .as_ref()
            .map(|row| row.created_at_ms)
            .ok_or("missing row")?;
        let row = AdminOperationLeaseRow {
            created_at_ms,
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

    /// accept one transaction commit
    fn commit(&mut self, _statement: AdminOperationStatement) -> Result<(), Self::Error> {
        Ok(())
    }

    /// reject unused failed-commit disposal
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        Err("unexpected commit disposal")
    }

    /// reject unused rollback
    fn rollback(&mut self, _statement: AdminOperationStatement) -> Result<(), Self::Error> {
        Err("unexpected rollback")
    }

    /// reject unused failed-rollback disposal
    fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        Err("unexpected rollback disposal")
    }
}

impl AdminOperationRunDatabase for LeaseDatabase {
    type Error = &'static str;

    /// apply renewal only through the current token fence
    fn renew_lease(
        &mut self,
        _statement: AdminOperationStatement,
        mutation: RenewAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        let Some(row) = self.row.as_mut() else {
            return Ok(0);
        };
        // stale or terminal rows reject renewal
        if row.status != OperationStatus::Running
            || row.lease_token.as_deref() != Some(mutation.lease_token)
        {
            return Ok(0);
        }
        row.lease_expires_at_ms = Some(mutation.lease_expires_at_ms);
        row.updated_at_ms = mutation.updated_at_ms;
        Ok(1)
    }

    /// apply finish only through the current token fence
    fn finish_operation(
        &mut self,
        _statement: AdminOperationStatement,
        mutation: FinishAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        self.finish_calls += 1;
        let Some(row) = self.row.as_mut() else {
            return Ok(0);
        };
        // stale or terminal rows reject finish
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

    /// return the exact authoritative shared row
    fn read_state(
        &mut self,
        _statement: AdminOperationStatement,
        operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        Ok(self
            .row
            .clone()
            .filter(|row| row.operation == operation)
            .into_iter()
            .collect())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LongCall {
    Cameras,
    Ready(bool),
    Routes,
    Terminals,
    Vessels,
    Warming(bool),
}

struct LongEffects {
    calls: Vec<LongCall>,
}

impl WsfLongRefreshEffects for LongEffects {
    type Error = &'static str;

    /// record warming state
    fn set_warming(&mut self, warming: bool) {
        self.calls.push(LongCall::Warming(warming));
    }

    /// hand off the camera branch
    fn start_cameras(&mut self, _token: WsfLongRefreshToken) -> WsfLongBranchStart<Self::Error> {
        self.calls.push(LongCall::Cameras);
        WsfLongBranchStart::Pending
    }

    /// hand off the vessel branch
    fn start_vessels(&mut self, _token: WsfLongRefreshToken) -> WsfLongBranchStart<Self::Error> {
        self.calls.push(LongCall::Vessels);
        WsfLongBranchStart::Pending
    }

    /// record dependent route work
    fn update_routes(&mut self) -> Result<(), Self::Error> {
        self.calls.push(LongCall::Routes);
        Ok(())
    }

    /// record dependent terminal work
    fn update_terminals(&mut self) -> Result<(), Self::Error> {
        self.calls.push(LongCall::Terminals);
        Ok(())
    }

    /// record readiness publication
    fn set_core_ready(&mut self, ready: bool) {
        self.calls.push(LongCall::Ready(ready));
    }
}

struct DailyEffects {
    date_calls: usize,
    discovery_calls: usize,
    fail_discovery: bool,
    known_route_calls: usize,
}

impl DailyEffects {
    /// construct one empty successful inference
    fn empty() -> Self {
        Self {
            date_calls: 0,
            discovery_calls: 0,
            fail_discovery: false,
            known_route_calls: 0,
        }
    }
}

impl NormalRouteVesselEffects for DailyEffects {
    type Assignment = ();
    type Error = &'static str;
    type Route = ();

    /// count each source sample date
    fn sample_date(&mut self, offset_days: usize) -> String {
        self.date_calls += 1;
        format!("day-{offset_days:02}")
    }

    /// return one deterministic calculation clock
    fn calculated_at_seconds(&mut self) -> i64 {
        1_000
    }

    /// return empty discovery or one configured rejection
    fn discover_route_pairs(
        &mut self,
        date: &str,
        concurrency: usize,
    ) -> Result<Vec<NormalRoutePair>, Self::Error> {
        self.discovery_calls += 1;
        assert_eq!(date, "day-00");
        assert_eq!(concurrency, NORMAL_ROUTE_REQUEST_CONCURRENCY);
        // configured rejection proves no retry
        if self.fail_discovery {
            return Err("discovery failed");
        }
        Ok(Vec::new())
    }

    /// record the cache lookup after discovery
    fn known_route_ids(&mut self) -> Vec<String> {
        self.known_route_calls += 1;
        Vec::new()
    }

    /// reject unreachable observation work
    fn collect_route_observations(
        &mut self,
        _route_pair: &NormalRoutePair,
        _sample_dates: &[String],
        _concurrency: usize,
    ) -> Result<Vec<NormalRouteVesselObservation>, Self::Error> {
        Err("unexpected observations")
    }

    /// preserve deterministic label ordering
    fn compare_vessel_names(&self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }

    /// return no cached capacity
    fn vessel_capacity(&mut self, _vessel_id: &str) -> Option<f64> {
        None
    }

    /// reject unreachable route lookup
    fn find_route(&mut self, _route_id: &str) -> Result<Option<Self::Route>, Self::Error> {
        Err("unexpected route lookup")
    }

    /// reject unreachable route mutation
    fn update_route_capacity(
        &mut self,
        _route: &mut Self::Route,
        _capacity: NormalRouteCapacity,
    ) -> Result<(), Self::Error> {
        Err("unexpected route update")
    }

    /// reject unreachable route save
    fn save_route(&mut self, _route: &mut Self::Route) -> Result<(), Self::Error> {
        Err("unexpected route save")
    }

    /// reject unreachable stale deletion
    fn delete_stale_assignments(
        &mut self,
        _route_id: &str,
        _retained_vessel_ids: &[String],
    ) -> Result<(), Self::Error> {
        Err("unexpected stale delete")
    }

    /// reject unreachable assignment lookup
    fn find_assignment(
        &mut self,
        _route_id: &str,
        _vessel_id: &str,
    ) -> Result<Option<Self::Assignment>, Self::Error> {
        Err("unexpected assignment lookup")
    }

    /// reject unreachable assignment update
    fn update_assignment(
        &mut self,
        _existing: &mut Self::Assignment,
        _assignment: &NormalRouteVesselAssignment,
    ) -> Result<(), Self::Error> {
        Err("unexpected assignment update")
    }

    /// reject unreachable assignment save
    fn save_assignment(&mut self, _existing: &mut Self::Assignment) -> Result<(), Self::Error> {
        Err("unexpected assignment save")
    }

    /// reject unreachable assignment create
    fn create_assignment(
        &mut self,
        _assignment: &NormalRouteVesselAssignment,
    ) -> Result<(), Self::Error> {
        Err("unexpected assignment create")
    }
}

/// prove registry wrappers bind the intended source helpers
#[test]
fn source_contracts_pin_standalone_long_and_daily_work() {
    assert!(NODE_OPERATIONS.contains("\"wsf-daily-refresh\""));
    assert!(NODE_OPERATIONS.contains("run: updateDaily"));
    assert!(NODE_OPERATIONS.contains("\"wsf-long-refresh\""));
    assert!(NODE_OPERATIONS.contains("run: updateLong"));
    assert!(WSF_SOURCE.contains("export const updateDaily = async"));
    assert!(WSF_SOURCE.contains("await updateNormalRouteVessels();"));
    assert!(WSF_SOURCE.contains("export const updateLong = async"));
    assert!(WSF_SOURCE.contains("await Promise.all([updateCameras(), updateVessels()]);"));
    assert!(WSF_SOURCE.contains("await updateRoutes();"));
    assert!(WSF_SOURCE.contains("await updateTerminals();"));
}

/// prove the actual long barrier owns one lease through fenced success
#[test]
fn scheduled_long_waits_for_both_branches_and_finishes_once() {
    let scheduler = active_scheduler(20);
    let (admitted, mut inputs, mut database) = admitted(&scheduler, "long WSF refresh", 20_000);
    let WsfAdmittedStandaloneSelection::Long(mut body) =
        select_admitted_wsf_standalone_body(admitted)
    else {
        panic!("scheduled long must select the standalone long body");
    };
    assert!(matches!(
        body.provenance(),
        WsfAdmittedStandaloneProvenance::RecurringScheduler(_)
    ));
    assert!(body.scheduler_metadata().is_some());
    let mut state = WsfLongRefreshState::idle();
    let mut effects = LongEffects { calls: Vec::new() };
    let WsfAdmittedStandaloneLongStart::Pending { token } =
        body.start(&scheduler, &mut state, &mut effects)
    else {
        panic!("two handed-off branches must retain pending custody");
    };
    assert_eq!(
        effects.calls,
        vec![
            LongCall::Warming(true),
            LongCall::Cameras,
            LongCall::Vessels,
        ]
    );
    assert!(matches!(
        body.complete_branch(
            &scheduler,
            &mut state,
            &mut effects,
            WsfAdmittedLongBranchCompletion {
                token,
                branch: WsfLongParallelBranch::Cameras,
                result: Ok(()),
            },
        ),
        WsfAdmittedStandaloneLongCompletion::StillPending
    ));
    assert!(matches!(
        body.complete_branch(
            &scheduler,
            &mut state,
            &mut effects,
            WsfAdmittedLongBranchCompletion {
                token,
                branch: WsfLongParallelBranch::Vessels,
                result: Ok(()),
            },
        ),
        WsfAdmittedStandaloneLongCompletion::Completed
    ));
    assert_eq!(
        effects.calls,
        vec![
            LongCall::Warming(true),
            LongCall::Cameras,
            LongCall::Vessels,
            LongCall::Routes,
            LongCall::Terminals,
            LongCall::Ready(true),
            LongCall::Warming(false),
        ]
    );
    assert!(!state.is_in_flight());
    let WsfAdmittedStandaloneLongTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("completed barrier must expose terminal custody");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(database.finish_calls, 1);
}

/// prove observed heartbeat loss cools and releases exact pending long work
#[test]
fn long_heartbeat_loss_retires_exact_warming_generation() {
    let mut scheduler = active_scheduler(21);
    let (admitted, mut inputs, mut database) = admitted(&scheduler, "long WSF refresh", 21_000);
    let WsfAdmittedStandaloneSelection::Long(mut body) =
        select_admitted_wsf_standalone_body(admitted)
    else {
        panic!("scheduled long must select");
    };
    let renewal = body.begin_renewal().unwrap();
    let mut state = WsfLongRefreshState::idle();
    let mut effects = LongEffects { calls: Vec::new() };
    assert!(matches!(
        body.start(&scheduler, &mut state, &mut effects),
        WsfAdmittedStandaloneLongStart::Pending { .. }
    ));
    scheduler.lose_owner(OwnerEpoch::new(21)).unwrap();
    let receipt = renewal.execute(&scheduler, &mut inputs, &mut database);
    assert!(matches!(
        body.observe_renewal(receipt, &mut state, &mut effects),
        Ok(AdminOperationRenewalOutcome::Lost(_))
    ));
    assert!(!state.is_in_flight());
    assert_eq!(effects.calls.last(), Some(&LongCall::Warming(false)));
    assert!(!effects.calls.contains(&LongCall::Routes));
    assert_eq!(body.phase(), WsfAdmittedStandaloneLongPhase::Terminal);
    let WsfAdmittedStandaloneLongTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("loss must expose failed terminal custody");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert_eq!(finished.state.status, OperationStatus::Failed);
}

/// prove daily invokes exactly one inference and never retries terminal custody
#[test]
fn scheduled_daily_runs_exact_inference_once_and_finishes() {
    let scheduler = active_scheduler(22);
    let (admitted, mut inputs, mut database) =
        admitted(&scheduler, "daily WSF route-vessel inference", 22_000);
    let WsfAdmittedStandaloneSelection::Daily(mut body) =
        select_admitted_wsf_standalone_body(admitted)
    else {
        panic!("scheduled daily must select the standalone daily body");
    };
    let mut effects = DailyEffects::empty();
    let WsfAdmittedStandaloneDailyRun::Completed(result) = body.execute(&scheduler, &mut effects)
    else {
        panic!("empty inference must complete");
    };
    assert_eq!(result.routes_discovered, 0);
    assert_eq!(effects.date_calls, NORMAL_ROUTE_SAMPLE_DAYS);
    assert_eq!(effects.discovery_calls, 1);
    assert_eq!(effects.known_route_calls, 1);
    assert!(matches!(
        body.execute(&scheduler, &mut effects),
        WsfAdmittedStandaloneDailyRun::NotReady {
            phase: WsfAdmittedStandaloneDailyPhase::Terminal
        }
    ));
    assert_eq!(effects.discovery_calls, 1);
    let WsfAdmittedStandaloneDailyTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("daily success must expose terminal custody");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(database.finish_calls, 1);
}

/// prove daily provider rejection is terminal and non-replayable
#[test]
fn scheduled_daily_failure_is_not_retried() {
    let scheduler = active_scheduler(23);
    let (admitted, mut inputs, mut database) =
        admitted(&scheduler, "daily WSF route-vessel inference", 23_000);
    let WsfAdmittedStandaloneSelection::Daily(mut body) =
        select_admitted_wsf_standalone_body(admitted)
    else {
        panic!("scheduled daily must select");
    };
    let mut effects = DailyEffects::empty();
    effects.fail_discovery = true;
    assert!(matches!(
        body.execute(&scheduler, &mut effects),
        WsfAdmittedStandaloneDailyRun::Failed(WsfAdmittedStandaloneDailyError::Inference(_))
    ));
    assert_eq!(effects.discovery_calls, 1);
    assert!(matches!(
        body.execute(&scheduler, &mut effects),
        WsfAdmittedStandaloneDailyRun::NotReady { .. }
    ));
    assert_eq!(effects.discovery_calls, 1);
    let WsfAdmittedStandaloneDailyTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("daily failure must expose terminal custody");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert_eq!(finished.state.status, OperationStatus::Failed);
}

/// prove terminal custody joins an outstanding renewal before fenced finish
#[test]
fn terminal_daily_joins_renewal_before_finish() {
    let mut scheduler = active_scheduler(25);
    let (admitted, mut inputs, mut database) =
        admitted(&scheduler, "daily WSF route-vessel inference", 25_000);
    let WsfAdmittedStandaloneSelection::Daily(mut body) =
        select_admitted_wsf_standalone_body(admitted)
    else {
        panic!("scheduled daily must select");
    };
    let renewal = body.begin_renewal().unwrap();
    let mut effects = DailyEffects::empty();
    assert!(matches!(
        body.execute(&scheduler, &mut effects),
        WsfAdmittedStandaloneDailyRun::Completed(_)
    ));
    let WsfAdmittedStandaloneDailyTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("daily completion must expose terminal custody");
    };
    assert!(matches!(
        completed.finish(&mut inputs, &mut database),
        Err(AdminOperationFinishError::RenewalOutstanding)
    ));
    scheduler.lose_owner(OwnerEpoch::new(25)).unwrap();
    let receipt = renewal.execute(&scheduler, &mut inputs, &mut database);
    assert!(matches!(
        completed.observe_renewal(receipt),
        Ok(AdminOperationRenewalOutcome::Lost(_))
    ));
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert_eq!(finished.state.status, OperationStatus::Failed);
    assert_eq!(database.finish_calls, 1);
}

/// prove manual long uses the common barrier without scheduler metadata
#[test]
fn manual_long_uses_common_actor_without_fake_metadata() {
    let scheduler = active_scheduler(26);
    let (run, mut inputs, mut database) =
        manual_run(&scheduler, AdminOperationName::WsfLongRefresh, 26_000);
    let WsfAdmittedManualStandaloneSelection::Long(mut body) =
        select_admitted_wsf_manual_standalone_body(run)
    else {
        panic!("canonical manual long must select");
    };
    assert_eq!(
        body.provenance(),
        WsfAdmittedStandaloneProvenance::ManualAdmin
    );
    assert_eq!(body.scheduler_metadata(), None);
    let mut state = WsfLongRefreshState::idle();
    let mut effects = LongEffects { calls: Vec::new() };
    let WsfAdmittedStandaloneLongStart::Pending { token } =
        body.start(&scheduler, &mut state, &mut effects)
    else {
        panic!("manual long must await its actual branches");
    };
    assert!(matches!(
        body.complete_branch(
            &scheduler,
            &mut state,
            &mut effects,
            WsfAdmittedLongBranchCompletion {
                token,
                branch: WsfLongParallelBranch::Cameras,
                result: Ok(()),
            },
        ),
        WsfAdmittedStandaloneLongCompletion::StillPending
    ));
    assert!(matches!(
        body.complete_branch(
            &scheduler,
            &mut state,
            &mut effects,
            WsfAdmittedLongBranchCompletion {
                token,
                branch: WsfLongParallelBranch::Vessels,
                result: Ok(()),
            },
        ),
        WsfAdmittedStandaloneLongCompletion::Completed
    ));
    let WsfAdmittedStandaloneLongTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("manual long barrier must expose terminal custody");
    };
    assert_eq!(
        completed.provenance(),
        WsfAdmittedStandaloneProvenance::ManualAdmin
    );
    assert_eq!(completed.scheduler_metadata(), None);
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
}

/// prove manual daily runs one inference without scheduler metadata
#[test]
fn manual_daily_uses_common_actor_without_fake_metadata() {
    let mut scheduler = active_scheduler(27);
    let (run, mut inputs, mut database) =
        manual_run(&scheduler, AdminOperationName::WsfDailyRefresh, 27_000);
    let WsfAdmittedManualStandaloneSelection::Daily(mut body) =
        select_admitted_wsf_manual_standalone_body(run)
    else {
        panic!("canonical manual daily must select");
    };
    assert_eq!(
        body.provenance(),
        WsfAdmittedStandaloneProvenance::ManualAdmin
    );
    assert_eq!(body.scheduler_metadata(), None);
    let renewal = body.begin_renewal().unwrap();
    let mut effects = DailyEffects::empty();
    assert!(matches!(
        body.execute(&scheduler, &mut effects),
        WsfAdmittedStandaloneDailyRun::Completed(_)
    ));
    assert_eq!(effects.date_calls, NORMAL_ROUTE_SAMPLE_DAYS);
    assert_eq!(effects.discovery_calls, 1);
    let WsfAdmittedStandaloneDailyTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("manual daily must expose terminal custody");
    };
    assert_eq!(completed.scheduler_metadata(), None);
    scheduler.lose_owner(OwnerEpoch::new(27)).unwrap();
    let receipt = renewal.execute(&scheduler, &mut inputs, &mut database);
    assert!(matches!(
        completed.observe_renewal(receipt),
        Ok(AdminOperationRenewalOutcome::Lost(_))
    ));
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert_eq!(finished.state.status, OperationStatus::Failed);
}

/// prove unsupported manual keys return their exact committed run
#[test]
fn wrong_manual_key_is_returned_unchanged() {
    let scheduler = active_scheduler(28);
    let (run, _inputs, database) =
        manual_run(&scheduler, AdminOperationName::ScheduleRefresh, 28_000);
    let WsfAdmittedManualStandaloneSelection::Rejected(run) =
        select_admitted_wsf_manual_standalone_body(run)
    else {
        panic!("manual schedule work belongs to the schedule actor");
    };
    assert_eq!(
        run.requested_operation(),
        AdminOperationName::ScheduleRefresh
    );
    assert_eq!(run.lease_operation(), AdminOperationName::WsfRefresh);
    assert!(run.admission_open());
    assert!(!run.is_stopped());
    assert_eq!(database.finish_calls, 0);
}

/// prove unrelated scheduled operations return untouched committed custody
#[test]
fn unrelated_scheduled_operation_is_returned_untouched() {
    let scheduler = active_scheduler(24);
    let (admitted, _inputs, _database) = admitted(&scheduler, "daily WSF schedule refresh", 24_000);
    let WsfAdmittedStandaloneSelection::Rejected(admitted) =
        select_admitted_wsf_standalone_body(admitted)
    else {
        panic!("schedule refresh must remain outside standalone bodies");
    };
    assert_eq!(
        admitted.run().requested_operation(),
        AdminOperationName::ScheduleRefresh
    );
    assert_eq!(
        admitted.run().lease_operation(),
        AdminOperationName::WsfRefresh
    );
    assert!(admitted.run().admission_open());
    assert!(!admitted.run().is_stopped());
}

/// construct one active owner
fn active_scheduler(epoch: u64) -> SchedulerOwnership {
    let mut scheduler = SchedulerOwnership::booting();
    scheduler.mark_web_ready().unwrap();
    scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
    scheduler
}

/// emit one real recurring owner operation
fn recurring_owner_operation(
    scheduler: &SchedulerOwnership,
    registration_name: &'static str,
) -> CurrentSchedulerOwnerOperationWork {
    let mut dispatch =
        CurrentSchedulerOwnerDispatch::prepare(scheduler, GOOGLE_OFF, HORIZON_UTC_MS).unwrap();
    let mut sink = CurrentSchedulerJobSink::new(RecordingSubmission::default());
    let mut startup_clock = StartupClock;
    let mut registration_clock = RegistrationClock {
        target: registration_name,
    };
    let mut offsets = OffsetPort;
    // register the complete source roster before dispatching due work
    loop {
        let step = dispatch
            .advance_registration(
                scheduler,
                &mut startup_clock,
                &mut registration_clock,
                &mut offsets,
                &mut sink,
            )
            .unwrap();
        // complete performs no work and seals registration
        if step == CurrentSchedulerOwnerRegistrationStep::Complete {
            break;
        }
    }
    dispatch
        .dispatch_due_recurring(scheduler, HORIZON_UTC_MS - 1, &mut offsets, &mut sink)
        .unwrap()
        .expect("selected recurring registration must be due");
    sink.into_submission()
        .tracked
        .into_iter()
        .find_map(|work| match work {
            CurrentSchedulerTrackedWork::OwnerOperation(work)
                if work.metadata().registration().name == registration_name =>
            {
                Some(work)
            }
            _ => None,
        })
        .expect("selected occurrence must be an owner operation")
}

/// acquire one actual committed recurring operation
fn admitted(
    scheduler: &SchedulerOwnership,
    registration_name: &'static str,
    now_ms: i64,
) -> (
    CurrentSchedulerAdmittedOwnerOperation,
    Inputs,
    LeaseDatabase,
) {
    let work = recurring_owner_operation(scheduler, registration_name);
    let mut inputs = Inputs {
        acquisition_now_ms: now_ms,
        lease_times: [now_ms + 3, now_ms + 5].into(),
        model_times: [now_ms + 1, now_ms + 2, now_ms + 4, now_ms + 6].into(),
        tokens: [LeaseToken([registration_name.as_bytes()[0]; 16])].into(),
    };
    let mut database = LeaseDatabase::default();
    let CurrentSchedulerOwnerOperationStart::Admitted(admitted) =
        work.start(scheduler, &mut inputs, &mut database).unwrap()
    else {
        panic!("first-use shared row must acquire");
    };
    (admitted, inputs, database)
}

/// acquire one canonical manual operation without scheduler metadata
fn manual_run(
    scheduler: &SchedulerOwnership,
    operation: AdminOperationName,
    now_ms: i64,
) -> (AdminOperationRun, Inputs, LeaseDatabase) {
    let mut inputs = Inputs {
        acquisition_now_ms: now_ms,
        lease_times: [now_ms + 3, now_ms + 5].into(),
        model_times: [now_ms + 1, now_ms + 2, now_ms + 4, now_ms + 6].into(),
        tokens: [LeaseToken([operation.as_str().as_bytes()[0]; 16])].into(),
    };
    let mut database = LeaseDatabase::default();
    let acquisition =
        acquire_admin_operation_lease(scheduler, operation, &mut inputs, &mut database).unwrap();
    let AdminOperationAcquisition::Acquired(committed) = acquisition else {
        panic!("manual first-use shared row must acquire");
    };
    let run = committed
        .start(scheduler, AdminOperationRun::from_permit)
        .unwrap();
    (run, inputs, database)
}
