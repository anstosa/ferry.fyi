//! Verify sealed scheduler work reaches real lease and direct-helper boundaries without a runtime.

use super::*;
use crate::{
    ad_exposure_cleanup::{AD_EXPOSURE_CLEANUP_BATCH_SIZE, AdExposureCleanupStore},
    admin_operation::{LeaseOutcome, LeaseToken, OperationStatus},
    admin_operation_acquisition::{
        AdminOperationAcquisitionDatabase, AdminOperationAcquisitionFailure,
        AdminOperationAcquisitionInputs, AdminOperationAcquisitionPhase, AdminOperationLeaseRow,
        MarkAdminOperationRunning,
    },
    admin_operation_run::{
        AdminOperationRunDatabase, AdminOperationRunInputs, FinishAdminOperationLease,
        RenewAdminOperationLease,
    },
    automatic_leaderboard_cleanup::{
        AutomaticLeaderboardCleanupEffects, AutomaticLeaderboardCleanupInvocation,
    },
    current_scheduler_clock::{
        SchedulerOffsetSpanPort, SchedulerOffsetSpanRequest, SchedulerUtcOffsetSpan,
    },
    current_scheduler_direct_jobs::{
        CurrentSchedulerDirectJobOutcome, CurrentSchedulerDirectOrigin,
    },
    current_scheduler_owner_dispatch::{
        CurrentSchedulerOwnerAdvanceError, CurrentSchedulerOwnerDispatch,
        CurrentSchedulerOwnerRegistrationStep, CurrentSchedulerRegistrationUtcClock,
    },
    current_scheduler_registrations::{
        CurrentSchedulerRegistration, GoogleMonitoringRegistrationConfig,
    },
    current_scheduler_startup::{CurrentSchedulerStartupClock, CurrentSchedulerStartupExecution},
    ownership::{AdmissionError, OwnerEpoch, SchedulerOwnership},
    persistence::admin_operation_sql::AdminOperationStatement,
    supporter_entitlement_reconcile::{
        SupporterEntitlementReconcileEffects, SupporterReconcileWorkQuery,
        SupporterWebhookEventQuery,
    },
    supporter_provider_action_window_cleanup::SupporterProviderActionWindowCleanupStore,
    wsf_admitted_notifying_body::{
        AdmittedWsfNotifyingBody, AdmittedWsfNotifyingBodySelection, AdmittedWsfNotifyingStep,
        AdmittedWsfNotifyingTerminalTransition,
    },
    wsf_admitted_short_body::{
        WsfAdmittedShortBodyError, WsfAdmittedShortBodyOutcome, WsfAdmittedShortBodyStart,
        run_admitted_wsf_short_body,
    },
    wsf_notifying_refresh::{WsfNotifyingRefreshEffects, WsfNotifyingRefreshPhase},
    wsf_seed::{WsfSeedEffects, WsfSeedRecord, WsfSeedState, WsfSeedTerminalRelations},
    wsf_short_refresh::{
        WSF_SHORT_REFRESH, WsfBackgroundDecision, WsfBackgroundRefresh, WsfBackgroundStart,
        WsfBackgroundToken, WsfShortRefreshEffects, WsfShortRefreshInvocation,
        WsfShortRefreshPhase, WsfShortRefreshProviderEffects, WsfShortRefreshRunError,
        WsfShortRefreshStart, WsfShortRefreshState,
    },
};
use core::convert::Infallible;
use std::{collections::VecDeque, string::String, vec, vec::Vec};

const CUTOFF_UTC_MS: i64 = 1_767_240_299_999;
const HORIZON_UTC_MS: i64 = CUTOFF_UTC_MS + 86_400_001;
const BUSINESS_NOW_MS: i64 = 1_767_999_123_456;
const GOOGLE_OFF: GoogleMonitoringRegistrationConfig<'static> =
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: None,
        workload_identity_provider: None,
        aws_region: None,
    };

#[derive(Default)]
struct StartupClock {
    now_ms: u64,
}

impl CurrentSchedulerStartupClock for StartupClock {
    type Error = Infallible;

    /// Return one deterministic monotonic registration instant.
    fn monotonic_millis(&mut self) -> Result<u64, Self::Error> {
        Ok(self.now_ms)
    }
}

struct RegistrationClock {
    target: Option<&'static str>,
}

impl CurrentSchedulerRegistrationUtcClock for RegistrationClock {
    type Error = Infallible;

    /// Give only the selected registration enough horizon for one due occurrence.
    fn utc_cutoff_millis(
        &mut self,
        registration: CurrentSchedulerRegistration,
    ) -> Result<i64, Self::Error> {
        Ok(if self.target == Some(registration.name) {
            CUTOFF_UTC_MS
        } else {
            HORIZON_UTC_MS - 2_000
        })
    }
}

#[derive(Default)]
struct OffsetPort;

impl SchedulerOffsetSpanPort for OffsetPort {
    type Error = Infallible;

    /// Return one exact UTC span so calendar selection remains deterministic.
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
    synchronous: Vec<CurrentSchedulerDirectWork>,
    tracked: Vec<CurrentSchedulerTrackedWork>,
    untracked_deferred: Vec<CurrentSchedulerDirectWork>,
}

impl CurrentSchedulerJobSubmission for RecordingSubmission {
    type Error = Infallible;

    /// Retain the synchronous work so the test can prove its real helper call.
    fn run_synchronous(&mut self, work: CurrentSchedulerDirectWork) -> Result<(), Self::Error> {
        self.synchronous.push(work);
        Ok(())
    }

    /// Retain one drain-owned occurrence without executing a runtime task.
    fn submit_tracked(&mut self, work: CurrentSchedulerTrackedWork) -> Result<(), Self::Error> {
        self.tracked.push(work);
        Ok(())
    }

    /// Retain the fired deferred callback in its distinct untracked lane.
    fn submit_untracked_deferred(
        &mut self,
        work: CurrentSchedulerDirectWork,
    ) -> Result<(), Self::Error> {
        self.untracked_deferred.push(work);
        Ok(())
    }
}

/// Construct one scheduler owner through every public lifecycle transition.
pub(crate) fn active_scheduler(epoch: u64) -> SchedulerOwnership {
    let mut ownership = SchedulerOwnership::booting();
    ownership.mark_web_ready().unwrap();
    ownership.activate(OwnerEpoch::new(epoch)).unwrap();
    ownership
}

/// Complete source registration with only one named recurring source inside the horizon.
fn registered_sink(
    ownership: &SchedulerOwnership,
    target: Option<&'static str>,
) -> (
    CurrentSchedulerOwnerDispatch,
    CurrentSchedulerJobSink<RecordingSubmission>,
    OffsetPort,
) {
    let mut dispatch =
        CurrentSchedulerOwnerDispatch::prepare(ownership, GOOGLE_OFF, HORIZON_UTC_MS).unwrap();
    let mut sink = CurrentSchedulerJobSink::new(RecordingSubmission::default());
    let mut startup_clock = StartupClock::default();
    let mut utc_clock = RegistrationClock { target };
    let mut offsets = OffsetPort;
    // advance only until the source roster reports its explicit committed terminal step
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
        // the complete step performs no work and closes the registration loop
        if step == CurrentSchedulerOwnerRegistrationStep::Complete {
            break;
        }
    }
    (dispatch, sink, offsets)
}

/// Return the synchronous seed occurrence emitted by the real source roster.
pub(crate) fn synchronous_seed(ownership: &SchedulerOwnership) -> CurrentSchedulerDirectWork {
    let (_, sink, _) = registered_sink(ownership, None);
    let mut submission = sink.into_submission();
    assert_eq!(submission.synchronous.len(), 1);
    submission.synchronous.pop().unwrap()
}

/// Return the immediate tracked WSF owner operation emitted by the real source roster.
fn startup_wsf_operation(ownership: &SchedulerOwnership) -> CurrentSchedulerOwnerOperationWork {
    let (_, sink, _) = registered_sink(ownership, None);
    let submission = sink.into_submission();
    submission
        .tracked
        .into_iter()
        .find_map(|work| match work {
            CurrentSchedulerTrackedWork::OwnerOperation(work)
                if work.metadata().registration().name == "warm scheduler caches" =>
            {
                Some(work)
            }
            _ => None,
        })
        .expect("current owner startup must submit its notifying WSF operation")
}

/// Return one selected recurring direct occurrence through the actual due queue and sink.
pub(crate) fn recurring_direct(
    ownership: &SchedulerOwnership,
    registration_name: &'static str,
) -> CurrentSchedulerDirectWork {
    let (mut dispatch, mut sink, mut offsets) = registered_sink(ownership, Some(registration_name));
    dispatch
        .dispatch_due_recurring(ownership, HORIZON_UTC_MS - 1, &mut offsets, &mut sink)
        .unwrap()
        .expect("selected recurring registration must be due");
    let mut submission = sink.into_submission();
    match submission.tracked.pop().unwrap() {
        CurrentSchedulerTrackedWork::Direct(work) => work,
        CurrentSchedulerTrackedWork::OwnerOperation(_) => {
            panic!("selected direct registration became an owner operation")
        }
    }
}

/// Return one selected recurring owner operation through the actual due queue and sink.
pub(crate) fn recurring_owner_operation(
    ownership: &SchedulerOwnership,
    registration_name: &'static str,
) -> CurrentSchedulerOwnerOperationWork {
    let (mut dispatch, mut sink, mut offsets) = registered_sink(ownership, Some(registration_name));
    dispatch
        .dispatch_due_recurring(ownership, HORIZON_UTC_MS - 1, &mut offsets, &mut sink)
        .unwrap()
        .expect("selected recurring registration must be due");
    let mut submission = sink.into_submission();
    match submission.tracked.pop().unwrap() {
        CurrentSchedulerTrackedWork::OwnerOperation(work) => work,
        CurrentSchedulerTrackedWork::Direct(_) => {
            panic!("selected owner registration became direct work")
        }
    }
}

/// Return the deferred leaderboard occurrence through the real monotonic due queue and sink.
pub(crate) fn deferred_leaderboard(ownership: &SchedulerOwnership) -> CurrentSchedulerDirectWork {
    let (mut dispatch, mut sink, _) = registered_sink(ownership, None);
    dispatch
        .dispatch_due_deferred(ownership, 60_000, &mut sink)
        .unwrap()
        .expect("deferred leaderboard registration must be due first");
    let mut submission = sink.into_submission();
    assert_eq!(submission.untracked_deferred.len(), 1);
    submission.untracked_deferred.pop().unwrap()
}

#[derive(Default)]
pub(crate) struct SeedEffects {
    ready_calls: usize,
}

impl WsfSeedEffects for SeedEffects {
    type Camera = ();
    type CameraData = ();
    type Cameras = ();
    type Error = &'static str;
    type Mates = ();
    type Route = ();
    type RouteData = ();
    type Routes = ();
    type Terminal = String;
    type TerminalData = ();

    /// Return an empty bundled camera snapshot.
    fn seed_cameras(&mut self) -> Vec<WsfSeedRecord<Self::CameraData>> {
        Vec::new()
    }

    /// Provide an unreachable empty-snapshot camera implementation.
    fn get_or_create_camera(
        &mut self,
        _record: &WsfSeedRecord<Self::CameraData>,
    ) -> Result<(Self::Camera, bool), Self::Error> {
        Ok(((), true))
    }

    /// Accept the unreachable empty-snapshot camera update.
    fn update_camera(
        &mut self,
        _camera: &mut Self::Camera,
        _data: &Self::CameraData,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept the unreachable empty-snapshot camera save.
    fn save_camera(&mut self, _camera: &mut Self::Camera) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Return an empty bundled route snapshot.
    fn seed_routes(&mut self) -> Vec<WsfSeedRecord<Self::RouteData>> {
        Vec::new()
    }

    /// Provide an unreachable empty-snapshot route implementation.
    fn get_or_create_route(
        &mut self,
        _record: &WsfSeedRecord<Self::RouteData>,
    ) -> Result<(Self::Route, bool), Self::Error> {
        Ok(((), true))
    }

    /// Accept the unreachable empty-snapshot route update.
    fn update_route(
        &mut self,
        _route: &mut Self::Route,
        _data: &Self::RouteData,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept the unreachable empty-snapshot route save.
    fn save_route(&mut self, _route: &mut Self::Route) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Return an empty bundled terminal snapshot.
    fn seed_terminals(&mut self) -> Vec<WsfSeedRecord<Self::TerminalData>> {
        Vec::new()
    }

    /// Provide an unreachable empty-snapshot terminal implementation.
    fn get_or_create_terminal(
        &mut self,
        record: &WsfSeedRecord<Self::TerminalData>,
    ) -> Result<(Self::Terminal, bool), Self::Error> {
        Ok((record.id.clone(), true))
    }

    /// Accept the unreachable empty-snapshot terminal update.
    fn update_terminal(
        &mut self,
        _terminal: &mut Self::Terminal,
        _data: &Self::TerminalData,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept the unreachable empty-snapshot terminal save.
    fn save_terminal(&mut self, _terminal: &mut Self::Terminal) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Model the required purge boundary without data.
    fn purge_removed_terminal_data(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Return no surviving terminals for relation linking.
    fn cached_terminals(&mut self) -> Vec<Self::Terminal> {
        Vec::new()
    }

    /// Return the provided terminal identity.
    fn terminal_id<'a>(&mut self, terminal: &'a Self::Terminal) -> &'a str {
        terminal
    }

    /// Return empty camera relations for the unreachable terminal path.
    fn sorted_cameras_by_terminal(
        &mut self,
        _terminal_id: &str,
    ) -> Result<Self::Cameras, Self::Error> {
        Ok(())
    }

    /// Return empty mate relations for the unreachable terminal path.
    fn route_mates_by_terminal(&mut self, _terminal_id: &str) -> Result<Self::Mates, Self::Error> {
        Ok(())
    }

    /// Return empty route relations for the unreachable terminal path.
    fn routes_by_terminal(&mut self, _terminal_id: &str) -> Result<Self::Routes, Self::Error> {
        Ok(())
    }

    /// Accept the unreachable relation update.
    fn update_terminal_relations(
        &mut self,
        _terminal: &mut Self::Terminal,
        _relations: WsfSeedTerminalRelations<Self::Cameras, Self::Mates, Self::Routes>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Return the empty terminal cache count.
    fn terminal_count(&mut self) -> usize {
        0
    }

    /// Ignore empty fixture telemetry.
    fn log_hydrated_seed(&mut self, _terminal_count: usize) {}

    /// Record actual WSF readiness publication by the existing helper.
    fn publish_core_ready(&mut self) {
        self.ready_calls += 1;
    }
}

#[derive(Default)]
pub(crate) struct AdStore {
    limits: Vec<u32>,
}

impl AdExposureCleanupStore for AdStore {
    type Error = &'static str;

    /// Return one partial empty batch so the real helper stops immediately.
    fn delete_expired_batch(&mut self, limit: u32) -> Result<u32, Self::Error> {
        self.limits.push(limit);
        Ok(0)
    }
}

#[derive(Default)]
pub(crate) struct LeaderboardEffects {
    calls: Vec<&'static str>,
}

impl AutomaticLeaderboardCleanupEffects for LeaderboardEffects {
    type Error = &'static str;

    /// Record the real helper's first receipt step.
    fn cleanup_receipts(&mut self) -> Result<u64, Self::Error> {
        self.calls.push("receipts");
        Ok(1)
    }

    /// Record the real helper's second enrollment step.
    fn cleanup_enrollments(&mut self) -> Result<u64, Self::Error> {
        self.calls.push("enrollments");
        Ok(2)
    }

    /// Record the real helper's final configuration step.
    fn cleanup_configs(&mut self) -> Result<u64, Self::Error> {
        self.calls.push("configs");
        Ok(3)
    }
}

#[derive(Default)]
pub(crate) struct SupporterEffects {
    clock_calls: usize,
    event_query: Option<SupporterWebhookEventQuery>,
    work_query: Option<SupporterReconcileWorkQuery>,
}

impl SupporterEntitlementReconcileEffects for SupporterEffects {
    type Error = &'static str;
    type ReconcileWork = ();
    type WebhookEvent = ();

    /// Sample the fixture business clock independently from scheduler telemetry.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        self.clock_calls += 1;
        BUSINESS_NOW_MS
    }

    /// Capture the real helper's business-time reconcile query.
    fn find_reconcile_work(
        &mut self,
        query: SupporterReconcileWorkQuery,
    ) -> Result<Vec<Self::ReconcileWork>, Self::Error> {
        self.work_query = Some(query);
        Ok(Vec::new())
    }

    /// Accept the unreachable empty-work reconcile path.
    fn run_reconcile(&mut self, _work: &Self::ReconcileWork) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Capture the real helper's business-time webhook query.
    fn find_webhook_events(
        &mut self,
        query: SupporterWebhookEventQuery,
    ) -> Result<Vec<Self::WebhookEvent>, Self::Error> {
        self.event_query = Some(query);
        Ok(Vec::new())
    }

    /// Accept the unreachable empty-event processing path.
    fn process_webhook_event(&mut self, _event: &Self::WebhookEvent) -> Result<(), Self::Error> {
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct ActionWindowStore {
    calls: usize,
}

impl SupporterProviderActionWindowCleanupStore for ActionWindowStore {
    type Error = &'static str;

    /// Record the real helper's single database-time cleanup statement.
    fn delete_expired_windows(&mut self) -> Result<u32, Self::Error> {
        self.calls += 1;
        Ok(7)
    }
}

#[derive(Default)]
pub(crate) struct DirectPorts {
    action: ActionWindowStore,
    ad: AdStore,
    borrows: Vec<&'static str>,
    leaderboard: LeaderboardEffects,
    seed_effects: SeedEffects,
    seed_state: WsfSeedState,
    supporter: SupporterEffects,
}

impl CurrentSchedulerDirectJobPorts for DirectPorts {
    type AdExposureCleanupStore = AdStore;
    type AutomaticLeaderboardCleanupEffects = LeaderboardEffects;
    type SupporterEntitlementReconcileEffects = SupporterEffects;
    type SupporterProviderActionWindowCleanupStore = ActionWindowStore;
    type WsfSeedEffects = SeedEffects;

    /// Expose the WSF seed boundary after owner validation.
    fn wsf_seed_parts(&mut self) -> (&mut WsfSeedState, &mut Self::WsfSeedEffects) {
        self.borrows.push("seed");
        (&mut self.seed_state, &mut self.seed_effects)
    }

    /// Expose the ad cleanup boundary after owner validation.
    fn ad_exposure_cleanup_store(&mut self) -> &mut Self::AdExposureCleanupStore {
        self.borrows.push("ad");
        &mut self.ad
    }

    /// Expose the leaderboard boundary after owner validation.
    fn automatic_leaderboard_cleanup_effects(
        &mut self,
    ) -> &mut Self::AutomaticLeaderboardCleanupEffects {
        self.borrows.push("leaderboard");
        &mut self.leaderboard
    }

    /// Expose the supporter recovery boundary after owner validation.
    fn supporter_entitlement_reconcile_effects(
        &mut self,
    ) -> &mut Self::SupporterEntitlementReconcileEffects {
        self.borrows.push("supporter");
        &mut self.supporter
    }

    /// Expose the provider-action cleanup boundary after owner validation.
    fn supporter_provider_action_window_cleanup_store(
        &mut self,
    ) -> &mut Self::SupporterProviderActionWindowCleanupStore {
        self.borrows.push("action");
        &mut self.action
    }
}

impl DirectPorts {
    /// expose effect borrows to sibling composition tests
    pub(crate) fn borrows(&self) -> &[&'static str] {
        &self.borrows
    }

    /// expose ordered leaderboard calls to sibling composition tests
    pub(crate) fn leaderboard_calls(&self) -> &[&'static str] {
        &self.leaderboard.calls
    }
}

#[derive(Default)]
pub(crate) struct AcquisitionInputs {
    acquisition_calls: usize,
    acquisition_now_ms: i64,
    lease_times: VecDeque<i64>,
    model_calls: usize,
    model_times: VecDeque<i64>,
    token_calls: usize,
    tokens: VecDeque<LeaseToken>,
}

impl AcquisitionInputs {
    /// expose acquisition clock calls to sibling composition tests
    pub(crate) const fn acquisition_calls(&self) -> usize {
        self.acquisition_calls
    }
}

impl AdminOperationRunInputs for AcquisitionInputs {
    type Error = &'static str;

    /// Return one explicitly scripted lease or terminal timestamp.
    fn lease_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.lease_times.pop_front().ok_or("unexpected lease clock")
    }

    /// Return one explicitly scripted Sequelize model timestamp.
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.model_calls += 1;
        self.model_times.pop_front().ok_or("unexpected model clock")
    }
}

impl AdminOperationAcquisitionInputs for AcquisitionInputs {
    type Error = &'static str;

    /// Return one callback execution clock, never its scheduled fire date.
    fn acquisition_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.acquisition_calls += 1;
        Ok(self.acquisition_now_ms)
    }

    /// Return one explicitly scripted model timestamp.
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.model_calls += 1;
        self.model_times.pop_front().ok_or("unexpected model clock")
    }

    /// Return one explicitly scripted lease token.
    fn new_lease_token(&mut self) -> Result<LeaseToken, Self::Error> {
        self.token_calls += 1;
        self.tokens.pop_front().ok_or("unexpected token")
    }
}

#[derive(Default)]
pub(crate) struct LeaseDatabase {
    begin_calls: usize,
    commit_calls: usize,
    discard_commit_calls: usize,
    ensure_calls: usize,
    fail_commit: bool,
    finish_calls: usize,
    lock_calls: usize,
    mark_calls: usize,
    read_calls: usize,
    renew_calls: usize,
    rollback_calls: usize,
    row: Option<AdminOperationLeaseRow>,
}

impl LeaseDatabase {
    /// expose transaction starts to sibling composition tests
    pub(crate) const fn begin_calls(&self) -> usize {
        self.begin_calls
    }

    /// expose committed running mutations to sibling composition tests
    pub(crate) const fn mark_calls(&self) -> usize {
        self.mark_calls
    }
}

impl AdminOperationRunDatabase for LeaseDatabase {
    type Error = &'static str;

    /// Apply one renewal only while the physical row and token fence still match.
    fn renew_lease(
        &mut self,
        _statement: AdminOperationStatement,
        mutation: RenewAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        self.renew_calls += 1;
        let Some(row) = self.row.as_mut() else {
            return Ok(0);
        };
        // a stolen or terminal row proves known lease loss without an update
        if row.operation != mutation.operation
            || row.lease_token.as_deref() != Some(mutation.lease_token)
            || row.status != OperationStatus::Running
        {
            return Ok(0);
        }
        row.lease_expires_at_ms = Some(mutation.lease_expires_at_ms);
        row.updated_at_ms = mutation.updated_at_ms;
        Ok(1)
    }

    /// Apply one terminal write only through the original physical token fence.
    fn finish_operation(
        &mut self,
        _statement: AdminOperationStatement,
        mutation: FinishAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        self.finish_calls += 1;
        let Some(row) = self.row.as_mut() else {
            return Ok(0);
        };
        // unrelated or stolen rows must never be finalized by this controller
        if row.operation != mutation.operation
            || row.lease_token.as_deref() != Some(mutation.lease_token)
            || row.status != OperationStatus::Running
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

    /// Return the one authoritative physical row after a known terminal acknowledgement.
    fn read_state(
        &mut self,
        _statement: AdminOperationStatement,
        operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        self.read_calls += 1;
        Ok(self
            .row
            .clone()
            .filter(|row| row.operation == operation)
            .into_iter()
            .collect())
    }
}

impl AdminOperationAcquisitionDatabase for LeaseDatabase {
    type Error = &'static str;

    /// Record one acquisition transaction start.
    fn begin(&mut self, _statement: AdminOperationStatement) -> Result<(), Self::Error> {
        self.begin_calls += 1;
        Ok(())
    }

    /// Reject unexpected begin retirement in this fixture.
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        Err("unexpected begin discard")
    }

    /// Return the current physical row projection under the requested key.
    fn lock_row(
        &mut self,
        _statement: AdminOperationStatement,
        operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        self.lock_calls += 1;
        assert!(
            self.row
                .as_ref()
                .is_none_or(|row| row.operation == operation)
        );
        Ok(self.row.clone().into_iter().collect())
    }

    /// Insert the first idle physical row once.
    fn ensure_row(
        &mut self,
        _statement: AdminOperationStatement,
        operation: &'static str,
        created_and_updated_at_ms: i64,
    ) -> Result<u64, Self::Error> {
        self.ensure_calls += 1;
        // exactly one absent fixture row can be inserted
        if self.row.is_none() {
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
            return Ok(1);
        }
        Ok(0)
    }

    /// Apply and return the exact running-row mutation.
    fn mark_running(
        &mut self,
        _statement: AdminOperationStatement,
        mutation: MarkAdminOperationRunning<'_>,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        self.mark_calls += 1;
        let created_at_ms = self.row.as_ref().unwrap().created_at_ms;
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

    /// Commit or return one deliberately ambiguous acknowledgement failure.
    fn commit(&mut self, _statement: AdminOperationStatement) -> Result<(), Self::Error> {
        self.commit_calls += 1;
        // the failure represents an unknown commit outcome and is never replayable
        if self.fail_commit {
            return Err("commit acknowledgement unknown");
        }
        Ok(())
    }

    /// Record disposal of the session after unknown commit outcome.
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.discard_commit_calls += 1;
        Ok(())
    }

    /// Record confirmed-precommit rollback attempts.
    fn rollback(&mut self, _statement: AdminOperationStatement) -> Result<(), Self::Error> {
        self.rollback_calls += 1;
        Ok(())
    }

    /// Reject unexpected failed-rollback retirement in this fixture.
    fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        Err("unexpected rollback discard")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WsfTrace {
    Long,
    Short(WsfShortRefreshInvocation),
    ScheduleCache,
    VesselStatus,
    Capacity,
    Clock(WsfBackgroundRefresh),
    Estimates,
    LoadNotifications,
    Cancellation,
    Delay,
    SailingLifecycle,
    Tide,
    Weather,
}

struct NotifyingEffects {
    calls: Vec<WsfTrace>,
    fail: Option<WsfNotifyingRefreshPhase>,
}

impl NotifyingEffects {
    /// Record one awaited composite child and return its deterministic result.
    fn record(
        &mut self,
        call: WsfTrace,
        phase: WsfNotifyingRefreshPhase,
    ) -> Result<(), &'static str> {
        self.calls.push(call);
        // only the selected child may fail and suppress its successors
        if self.fail == Some(phase) {
            return Err("child failed");
        }
        Ok(())
    }
}

impl WsfNotifyingRefreshEffects for NotifyingEffects {
    type Error = &'static str;

    /// Record the awaited long-refresh child.
    fn run_long_refresh(&mut self) -> Result<(), Self::Error> {
        self.record(WsfTrace::Long, WsfNotifyingRefreshPhase::Long)
    }

    /// Record the exact notification-capable short invocation.
    fn run_short_refresh(
        &mut self,
        invocation: WsfShortRefreshInvocation,
    ) -> Result<(), Self::Error> {
        self.record(
            WsfTrace::Short(invocation),
            WsfNotifyingRefreshPhase::NotificationCapableShort,
        )
    }

    /// Record the awaited schedule-cache child.
    fn run_schedule_cache_refresh(&mut self) -> Result<(), Self::Error> {
        self.record(
            WsfTrace::ScheduleCache,
            WsfNotifyingRefreshPhase::ScheduleCache,
        )
    }
}

struct ShortEffects {
    calls: Vec<WsfTrace>,
    fail: Option<WsfTrace>,
}

impl ShortEffects {
    /// Construct a deterministic notification-capable short-refresh adapter.
    fn new(fail: Option<WsfTrace>) -> Self {
        Self {
            calls: Vec::new(),
            fail,
        }
    }

    /// Record one rejecting foreground boundary.
    fn foreground(&mut self, call: WsfTrace) -> Result<(), &'static str> {
        self.calls.push(call);
        // the configured foreground error must still reach environment finally work
        if self.fail == Some(call) {
            return Err("short effect failed");
        }
        Ok(())
    }
}

impl WsfShortRefreshProviderEffects for ShortEffects {
    type Error = &'static str;
    type Schedules = Vec<u8>;

    /// Record vessel-status refresh before any later short work.
    fn update_vessel_status(&mut self) -> Result<(), Self::Error> {
        self.foreground(WsfTrace::VesselStatus)
    }

    /// Record capacity refresh and return one estimate-eligible schedule.
    fn update_capacity(&mut self) -> Result<Self::Schedules, Self::Error> {
        self.foreground(WsfTrace::Capacity)?;
        Ok(vec![1])
    }

    /// Preserve the helper's exact empty-schedule guard.
    fn schedules_are_empty(schedules: &Self::Schedules) -> bool {
        schedules.is_empty()
    }

    /// Record each independently sampled best-effort clock.
    fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64 {
        self.calls.push(WsfTrace::Clock(kind));
        1_800_000_000_000
    }

    /// Record notification-module loading before category sends.
    fn load_notification_senders(&mut self) -> Result<(), Self::Error> {
        self.foreground(WsfTrace::LoadNotifications)
    }

    /// Record the first notification category.
    fn send_cancellation_notifications(&mut self) -> Result<(), Self::Error> {
        self.foreground(WsfTrace::Cancellation)
    }

    /// Record the second notification category.
    fn send_delay_notifications(&mut self) -> Result<(), Self::Error> {
        self.foreground(WsfTrace::Delay)
    }

    /// Record the final notification category.
    fn send_sailing_lifecycle_notifications(&mut self) -> Result<(), Self::Error> {
        self.foreground(WsfTrace::SailingLifecycle)
    }

    /// Record independently admitted tide work from the finally path.
    fn start_tide(
        &mut self,
        _token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        self.calls.push(WsfTrace::Tide);
        Ok(WsfBackgroundStart::Completed)
    }

    /// Record independently admitted weather work after tide.
    fn start_weather(
        &mut self,
        _token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        self.calls.push(WsfTrace::Weather);
        Ok(WsfBackgroundStart::Completed)
    }
}

impl WsfShortRefreshEffects for ShortEffects {
    /// Complete estimate initiation synchronously without provider I/O.
    fn start_estimates(
        &mut self,
        _schedules: Self::Schedules,
        _token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        self.calls.push(WsfTrace::Estimates);
        Ok(WsfBackgroundStart::Completed)
    }
}

/// Acquire one sealed owner operation through the actual common-row transaction boundary.
fn acquire_owner_operation(
    work: CurrentSchedulerOwnerOperationWork,
    ownership: &SchedulerOwnership,
    inputs: &mut AcquisitionInputs,
    database: &mut LeaseDatabase,
) -> CurrentSchedulerAdmittedOwnerOperation {
    let CurrentSchedulerOwnerOperationStart::Admitted(admitted) = work
        .start(ownership, inputs, database)
        .expect("fixture acquisition must commit")
    else {
        panic!("fixture operation must acquire its shared row");
    };
    admitted
}

/// Script first-use acquisition followed by one later run clock pair.
pub(crate) fn lifecycle_inputs(at_ms: i64, token_byte: u8) -> AcquisitionInputs {
    AcquisitionInputs {
        acquisition_now_ms: at_ms,
        lease_times: [at_ms + 3].into(),
        model_times: [at_ms + 1, at_ms + 2, at_ms + 4].into(),
        tokens: [LeaseToken([token_byte; 16])].into(),
        ..AcquisitionInputs::default()
    }
}

/// Finish one stopped run through the real token-fenced terminal and readback boundary.
fn finish_run(
    mut run: crate::admin_operation_run::AdminOperationRun,
    outcome: LeaseOutcome,
    inputs: &mut AcquisitionInputs,
    database: &mut LeaseDatabase,
) {
    let finished = run
        .finish(inputs, database, outcome)
        .expect("stopped fixture run must finish");
    assert!(finished.updated);
    assert_eq!(
        finished.state.status,
        match outcome {
            LeaseOutcome::Succeeded => OperationStatus::Succeeded,
            LeaseOutcome::Failed => OperationStatus::Failed,
        }
    );
}

/// Startup notifying work reuses one committed row through ordered children and real finish.
#[test]
fn sealed_startup_notifying_body_reuses_one_lease_and_finishes_in_order() {
    let ownership = active_scheduler(90);
    let work = startup_wsf_operation(&ownership);
    let expected_metadata = work.metadata();
    let mut inputs = lifecycle_inputs(90_000, 0x90);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    assert_eq!(database.begin_calls, 1);
    assert_eq!(database.commit_calls, 1);
    assert_eq!(database.mark_calls, 1);
    assert_eq!(
        admitted.run().requested_operation(),
        AdminOperationName::WsfNotifyingRefresh
    );
    assert_eq!(
        admitted.run().lease_operation(),
        AdminOperationName::WsfRefresh
    );

    let AdmittedWsfNotifyingBodySelection::Accepted(mut body) =
        AdmittedWsfNotifyingBody::select(admitted)
    else {
        panic!("startup notifying body must match");
    };
    let mut effects = NotifyingEffects {
        calls: Vec::new(),
        fail: None,
    };
    assert_eq!(
        body.step(&ownership, &mut effects),
        AdmittedWsfNotifyingStep::Advanced {
            completed: WsfNotifyingRefreshPhase::Long,
            next: WsfNotifyingRefreshPhase::NotificationCapableShort,
        }
    );
    let renewal = body.begin_renewal().unwrap();
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        body.observe_renewal(receipt).unwrap(),
        crate::admin_operation_run::AdminOperationRenewalOutcome::Renewed { .. }
    ));
    assert_eq!(
        body.step(&ownership, &mut effects),
        AdmittedWsfNotifyingStep::Advanced {
            completed: WsfNotifyingRefreshPhase::NotificationCapableShort,
            next: WsfNotifyingRefreshPhase::ScheduleCache,
        }
    );
    assert_eq!(
        body.step(&ownership, &mut effects),
        AdmittedWsfNotifyingStep::Completed
    );
    assert_eq!(
        effects.calls,
        [
            WsfTrace::Long,
            WsfTrace::Short(WsfShortRefreshInvocation::SchedulerActiveNotifying),
            WsfTrace::ScheduleCache,
        ]
    );
    let AdmittedWsfNotifyingTerminalTransition::Ready(completed) = body.into_terminal() else {
        panic!("completed notifying sequence must expose terminal custody");
    };
    assert_eq!(completed.metadata(), expected_metadata);
    assert_eq!(completed.outcome(), LeaseOutcome::Succeeded);
    assert!(completed.run().is_stopped());
    let (run, metadata, outcome) = completed.into_parts();
    assert_eq!(metadata, expected_metadata);
    inputs.lease_times.push_back(90_005);
    inputs.model_times.push_back(90_006);
    finish_run(run, outcome, &mut inputs, &mut database);
    assert_eq!(database.finish_calls, 1);
    assert_eq!(database.read_calls, 1);
    assert_eq!(database.row.as_ref().unwrap().operation, "wsf-refresh");
    assert_eq!(
        database.row.as_ref().unwrap().status,
        OperationStatus::Succeeded
    );
    assert_eq!(inputs.acquisition_calls, 1);
    assert_eq!(inputs.token_calls, 1);
    assert_eq!(database.renew_calls, 1);
}

/// First child failure becomes terminal immediately and cannot replay or start later children.
#[test]
fn notifying_child_failure_stops_successors_without_retry() {
    let ownership = active_scheduler(91);
    let work = startup_wsf_operation(&ownership);
    let mut inputs = lifecycle_inputs(91_000, 0x91);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let AdmittedWsfNotifyingBodySelection::Accepted(mut body) =
        AdmittedWsfNotifyingBody::select(admitted)
    else {
        panic!("startup notifying body must match");
    };
    let mut effects = NotifyingEffects {
        calls: Vec::new(),
        fail: Some(WsfNotifyingRefreshPhase::Long),
    };
    assert!(matches!(
        body.step(&ownership, &mut effects),
        AdmittedWsfNotifyingStep::ChildFailed(error)
            if error.phase == WsfNotifyingRefreshPhase::Long && error.source == "child failed"
    ));
    assert_eq!(effects.calls, [WsfTrace::Long]);
    assert_eq!(body.terminal_outcome(), Some(LeaseOutcome::Failed));
    assert!(body.run().is_stopped());
    assert_eq!(
        body.step(&ownership, &mut effects),
        AdmittedWsfNotifyingStep::AlreadyTerminal {
            outcome: LeaseOutcome::Failed,
        }
    );
    assert_eq!(effects.calls, [WsfTrace::Long]);
    let AdmittedWsfNotifyingTerminalTransition::Ready(completed) = body.into_terminal() else {
        panic!("failed notifying sequence must expose terminal custody");
    };
    let (run, _, outcome) = completed.into_parts();
    finish_run(run, outcome, &mut inputs, &mut database);
    assert_eq!(
        database.row.as_ref().unwrap().status,
        OperationStatus::Failed
    );
}

/// An observed token-fence loss between children closes later effect admission.
#[test]
fn observed_lease_loss_between_notifying_steps_blocks_later_children() {
    let ownership = active_scheduler(92);
    let work = startup_wsf_operation(&ownership);
    let mut inputs = lifecycle_inputs(92_000, 0x92);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let AdmittedWsfNotifyingBodySelection::Accepted(mut body) =
        AdmittedWsfNotifyingBody::select(admitted)
    else {
        panic!("startup notifying body must match");
    };
    let mut effects = NotifyingEffects {
        calls: Vec::new(),
        fail: None,
    };
    assert!(matches!(
        body.step(&ownership, &mut effects),
        AdmittedWsfNotifyingStep::Advanced {
            completed: WsfNotifyingRefreshPhase::Long,
            ..
        }
    ));
    let renewal = body.begin_renewal().unwrap();
    database.row.as_mut().unwrap().lease_token = Some("stolen-token".to_owned());
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        body.observe_renewal(receipt).unwrap(),
        crate::admin_operation_run::AdminOperationRenewalOutcome::Lost(_)
    ));
    assert_eq!(
        body.step(&ownership, &mut effects),
        AdmittedWsfNotifyingStep::AlreadyTerminal {
            outcome: LeaseOutcome::Failed,
        }
    );
    assert_eq!(effects.calls, [WsfTrace::Long]);
    assert_eq!(body.terminal_outcome(), Some(LeaseOutcome::Failed));
    assert_eq!(database.renew_calls, 1);
    assert_eq!(database.finish_calls, 0);
}

/// Owner loss after renewal execution blocks the next child and preserves receipt join ordering.
#[test]
fn owner_loss_with_renewal_receipt_joins_before_original_token_finish() {
    let mut ownership = active_scheduler(97);
    let work = startup_wsf_operation(&ownership);
    let mut inputs = lifecycle_inputs(97_000, 0x97);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let AdmittedWsfNotifyingBodySelection::Accepted(mut body) =
        AdmittedWsfNotifyingBody::select(admitted)
    else {
        panic!("startup notifying body must match");
    };
    let mut effects = NotifyingEffects {
        calls: Vec::new(),
        fail: None,
    };
    assert!(matches!(
        body.step(&ownership, &mut effects),
        AdmittedWsfNotifyingStep::Advanced {
            completed: WsfNotifyingRefreshPhase::Long,
            ..
        }
    ));
    let renewal = body.begin_renewal().unwrap();
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    ownership.lose_owner(OwnerEpoch::new(97)).unwrap();
    assert!(matches!(
        body.step(&ownership, &mut effects),
        AdmittedWsfNotifyingStep::EffectAdmissionFailed {
            phase: WsfNotifyingRefreshPhase::NotificationCapableShort,
            source: crate::admin_operation_run::AdminOperationEffectAdmissionError::Admission(_),
        }
    ));
    assert_eq!(effects.calls, [WsfTrace::Long]);
    let AdmittedWsfNotifyingTerminalTransition::Ready(mut completed) = body.into_terminal() else {
        panic!("owner loss must publish a failed terminal decision");
    };
    assert!(completed.run().is_stopped());
    let outcome = completed.outcome();
    assert!(matches!(
        completed
            .run_mut()
            .finish(&mut inputs, &mut database, outcome),
        Err(crate::admin_operation_run::AdminOperationFinishError::RenewalOutstanding)
    ));
    assert_eq!(database.finish_calls, 0);
    assert!(matches!(
        completed.run_mut().observe_renewal(receipt).unwrap(),
        crate::admin_operation_run::AdminOperationRenewalOutcome::Renewed { .. }
    ));
    let (run, _, outcome) = completed.into_parts();
    inputs.lease_times.push_back(97_005);
    inputs.model_times.push_back(97_006);
    finish_run(run, outcome, &mut inputs, &mut database);
    assert_eq!(database.renew_calls, 1);
    assert_eq!(database.finish_calls, 1);
    assert_eq!(
        database.row.as_ref().unwrap().status,
        OperationStatus::Failed
    );
}

/// Both admitted WSF bodies return unrelated logical work untouched and never finalize it.
#[test]
fn admitted_wsf_bodies_reject_unrelated_operation_without_effect_or_finish() {
    let ownership = active_scheduler(93);
    let work = recurring_owner_operation(&ownership, "long WSF refresh");
    let mut inputs = lifecycle_inputs(93_000, 0x93);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let AdmittedWsfNotifyingBodySelection::Rejected(admitted) =
        AdmittedWsfNotifyingBody::select(admitted)
    else {
        panic!("long refresh must not become notifying startup body");
    };
    let mut state = WsfShortRefreshState::idle();
    let mut effects = ShortEffects::new(None);
    let WsfAdmittedShortBodyStart::Mismatch(admitted) =
        run_admitted_wsf_short_body(admitted, &ownership, &mut state, &mut effects)
    else {
        panic!("long refresh must not become notifying short body");
    };
    assert_eq!(
        admitted.run().requested_operation(),
        AdminOperationName::WsfLongRefresh
    );
    assert_eq!(
        admitted.run().lease_operation(),
        AdminOperationName::WsfRefresh
    );
    assert!(effects.calls.is_empty());
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 0);
    assert_eq!(
        database.row.as_ref().unwrap().status,
        OperationStatus::Running
    );
}

/// Recurring notifying-short work executes the real local helper and token-fenced finish once.
#[test]
fn sealed_recurring_short_body_preserves_notifications_finally_and_shared_finish() {
    let ownership = active_scheduler(94);
    let work = recurring_owner_operation(&ownership, "short WSF refresh");
    let expected_metadata = work.metadata();
    let mut inputs = lifecycle_inputs(94_000, 0x94);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let mut state = WsfShortRefreshState::idle();
    let mut effects = ShortEffects::new(None);
    let WsfAdmittedShortBodyStart::Executed(body) =
        run_admitted_wsf_short_body(admitted, &ownership, &mut state, &mut effects)
    else {
        panic!("recurring notifying short body must match");
    };
    assert_eq!(body.metadata(), expected_metadata);
    assert!(body.run().is_stopped());
    let WsfAdmittedShortBodyOutcome::Completed(report) = body.outcome() else {
        panic!("short fixture must complete");
    };
    assert_eq!(report.notifications_sent, 3);
    assert_eq!(report.estimates, WsfBackgroundDecision::StartedCompleted);
    assert_eq!(
        report.environment.tide,
        WsfBackgroundDecision::StartedCompleted
    );
    assert_eq!(
        report.environment.weather,
        WsfBackgroundDecision::StartedCompleted
    );
    assert_eq!(
        effects.calls,
        [
            WsfTrace::VesselStatus,
            WsfTrace::Capacity,
            WsfTrace::Clock(WsfBackgroundRefresh::Estimates),
            WsfTrace::Estimates,
            WsfTrace::LoadNotifications,
            WsfTrace::Cancellation,
            WsfTrace::Delay,
            WsfTrace::SailingLifecycle,
            WsfTrace::Clock(WsfBackgroundRefresh::Tide),
            WsfTrace::Tide,
            WsfTrace::Clock(WsfBackgroundRefresh::Weather),
            WsfTrace::Weather,
        ]
    );
    assert!(!state.short_refresh_in_flight());
    let (run, metadata, outcome) = body.into_parts();
    assert_eq!(metadata, expected_metadata);
    let lease_outcome = outcome.lease_outcome();
    finish_run(run, lease_outcome, &mut inputs, &mut database);
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 1);
    assert_eq!(database.row.as_ref().unwrap().operation, "wsf-refresh");
}

/// Existing local short custody yields the source-compatible fulfilled overlap skip.
#[test]
fn sealed_recurring_short_overlap_skips_all_provider_effects() {
    let ownership = active_scheduler(95);
    let mut state = WsfShortRefreshState::idle();
    let WsfShortRefreshStart::Started(existing) = WSF_SHORT_REFRESH
        .start(
            &ownership,
            &mut state,
            WsfShortRefreshInvocation::SchedulerActiveNotifying,
        )
        .unwrap()
    else {
        panic!("first local short invocation must reserve overlap custody");
    };
    let work = recurring_owner_operation(&ownership, "short WSF refresh");
    let mut inputs = lifecycle_inputs(95_000, 0x95);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let mut effects = ShortEffects::new(None);
    let WsfAdmittedShortBodyStart::Executed(body) =
        run_admitted_wsf_short_body(admitted, &ownership, &mut state, &mut effects)
    else {
        panic!("recurring notifying short body must match");
    };
    assert_eq!(body.outcome(), &WsfAdmittedShortBodyOutcome::Overlapping);
    assert!(body.run().is_stopped());
    assert!(effects.calls.is_empty());
    existing.cancel(&mut state);
    assert!(!state.short_refresh_in_flight());
    let (run, _, outcome) = body.into_parts();
    finish_run(run, outcome.lease_outcome(), &mut inputs, &mut database);
    assert_eq!(
        database.row.as_ref().unwrap().status,
        OperationStatus::Succeeded
    );
}

/// Delay failure suppresses sailing but still runs tide and weather before failed finish.
#[test]
fn sealed_recurring_short_failure_preserves_finally_and_failure_phase() {
    let ownership = active_scheduler(96);
    let work = recurring_owner_operation(&ownership, "short WSF refresh");
    let mut inputs = lifecycle_inputs(96_000, 0x96);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let mut state = WsfShortRefreshState::idle();
    let mut effects = ShortEffects::new(Some(WsfTrace::Delay));
    let WsfAdmittedShortBodyStart::Executed(body) =
        run_admitted_wsf_short_body(admitted, &ownership, &mut state, &mut effects)
    else {
        panic!("recurring notifying short body must match");
    };
    assert!(matches!(
        body.outcome(),
        WsfAdmittedShortBodyOutcome::Failed(WsfAdmittedShortBodyError::ShortRun(
            WsfShortRefreshRunError::Effect(error)
        )) if error.phase == WsfShortRefreshPhase::DelayNotifications
    ));
    assert_eq!(
        effects.calls,
        [
            WsfTrace::VesselStatus,
            WsfTrace::Capacity,
            WsfTrace::Clock(WsfBackgroundRefresh::Estimates),
            WsfTrace::Estimates,
            WsfTrace::LoadNotifications,
            WsfTrace::Cancellation,
            WsfTrace::Delay,
            WsfTrace::Clock(WsfBackgroundRefresh::Tide),
            WsfTrace::Tide,
            WsfTrace::Clock(WsfBackgroundRefresh::Weather),
            WsfTrace::Weather,
        ]
    );
    assert!(!effects.calls.contains(&WsfTrace::SailingLifecycle));
    assert!(!state.short_refresh_in_flight());
    let (run, _, outcome) = body.into_parts();
    finish_run(run, outcome.lease_outcome(), &mut inputs, &mut database);
    assert_eq!(
        database.row.as_ref().unwrap().status,
        OperationStatus::Failed
    );
}

/// The real source stream routes all five existing direct helpers through exact lifetime lanes.
#[test]
fn direct_sources_execute_existing_helpers_with_exact_lifetime_policies() {
    let ownership = active_scheduler(70);
    let seed = synchronous_seed(&ownership);
    let deferred = deferred_leaderboard(&ownership);
    let ad = recurring_direct(&ownership, "expired ad exposure cleanup");
    let daily = recurring_direct(&ownership, "automatic leaderboard cleanup");
    let supporter = recurring_direct(&ownership, "supporter reconciliation recovery");
    let action = recurring_direct(&ownership, "supporter action window cleanup");

    assert_eq!(
        seed.job().origin(),
        CurrentSchedulerDirectOrigin::SynchronousStartup
    );
    assert_eq!(
        seed.metadata().source(),
        CurrentSchedulerJobSource::Startup {
            execution: CurrentSchedulerStartupExecution::Synchronous,
        }
    );
    assert_eq!(
        deferred.job().origin(),
        CurrentSchedulerDirectOrigin::UntrackedDeferredCallback
    );
    assert_eq!(
        deferred.metadata().source(),
        CurrentSchedulerJobSource::Startup {
            execution: CurrentSchedulerStartupExecution::UntrackedDeferredCallback,
        }
    );
    // every scheduled direct callback must retain tracked policy and fire telemetry
    for work in [&ad, &daily, &supporter, &action] {
        assert_eq!(
            work.job().origin(),
            CurrentSchedulerDirectOrigin::TrackedRecurringCallback
        );
        assert!(work.metadata().scheduled_fire_utc_ms().is_some());
    }

    let supporter_fire_ms = supporter.metadata().scheduled_fire_utc_ms().unwrap();
    assert_ne!(supporter_fire_ms, BUSINESS_NOW_MS);
    let mut ports = DirectPorts::default();
    assert!(matches!(
        seed.start(&ownership, &mut ports).unwrap(),
        CurrentSchedulerDirectJobOutcome::WsfSeed(_)
    ));
    let deferred_outcome = deferred.start(&ownership, &mut ports).unwrap();
    let ad_outcome = ad.start(&ownership, &mut ports).unwrap();
    let daily_outcome = daily.start(&ownership, &mut ports).unwrap();
    let supporter_outcome = supporter.start(&ownership, &mut ports).unwrap();
    let action_outcome = action.start(&ownership, &mut ports).unwrap();
    assert!(matches!(
        deferred_outcome,
        CurrentSchedulerDirectJobOutcome::AutomaticLeaderboardCleanup {
            invocation: AutomaticLeaderboardCleanupInvocation::DeferredStartup,
            ..
        }
    ));
    assert!(matches!(
        daily_outcome,
        CurrentSchedulerDirectJobOutcome::AutomaticLeaderboardCleanup {
            invocation: AutomaticLeaderboardCleanupInvocation::DailySchedule,
            ..
        }
    ));
    assert!(matches!(
        ad_outcome,
        CurrentSchedulerDirectJobOutcome::AdExposureCleanup(_)
    ));
    assert!(matches!(
        supporter_outcome,
        CurrentSchedulerDirectJobOutcome::SupporterReconciliationRecovery(_)
    ));
    assert!(matches!(
        action_outcome,
        CurrentSchedulerDirectJobOutcome::SupporterActionWindowCleanup(_)
    ));
    assert_eq!(ports.seed_effects.ready_calls, 1);
    assert_eq!(ports.ad.limits, [AD_EXPOSURE_CLEANUP_BATCH_SIZE]);
    assert_eq!(
        ports.leaderboard.calls,
        [
            "receipts",
            "enrollments",
            "configs",
            "receipts",
            "enrollments",
            "configs",
        ]
    );
    assert_eq!(ports.supporter.clock_calls, 1);
    assert_eq!(
        ports.supporter.work_query.unwrap().due_at_or_before_ms,
        BUSINESS_NOW_MS
    );
    assert_eq!(
        ports.supporter.event_query.unwrap().due_at_or_before_ms,
        BUSINESS_NOW_MS
    );
    assert_eq!(ports.action.calls, 1);
    assert_eq!(
        ports.borrows,
        [
            "seed",
            "leaderboard",
            "ad",
            "leaderboard",
            "supporter",
            "action"
        ]
    );
}

/// Known commit creates a real run while a second logical WSF source sees the shared busy row.
#[test]
fn wsf_sources_share_one_committed_row_and_busy_never_exposes_a_body() {
    let ownership = active_scheduler(71);
    let startup = startup_wsf_operation(&ownership);
    let mut inputs = AcquisitionInputs {
        acquisition_now_ms: 10_000,
        model_times: [10_001, 10_002].into(),
        tokens: [LeaseToken([0x11; 16])].into(),
        ..AcquisitionInputs::default()
    };
    let mut database = LeaseDatabase::default();
    let CurrentSchedulerOwnerOperationStart::Admitted(admitted) = startup
        .start(&ownership, &mut inputs, &mut database)
        .unwrap()
    else {
        panic!("known commit must grant inert run custody");
    };
    assert_eq!(
        admitted.run().requested_operation(),
        AdminOperationName::WsfNotifyingRefresh
    );
    assert_eq!(
        admitted.run().lease_operation(),
        AdminOperationName::WsfRefresh
    );
    assert_eq!(database.commit_calls, 1);
    assert_eq!(database.mark_calls, 1);
    let committed_row = database.row.clone();

    let contender = recurring_owner_operation(&ownership, "long WSF refresh");
    let mut busy_inputs = AcquisitionInputs {
        acquisition_now_ms: 10_100,
        ..AcquisitionInputs::default()
    };
    let CurrentSchedulerOwnerOperationStart::Busy { metadata, state } = contender
        .start(&ownership, &mut busy_inputs, &mut database)
        .unwrap()
    else {
        panic!("unexpired shared WSF row must remain busy");
    };
    assert_eq!(metadata.registration().name, "long WSF refresh");
    assert_eq!(state.operation, AdminOperationName::WsfRefresh);
    assert_eq!(state.status, OperationStatus::Running);
    assert_eq!(database.row, committed_row);
    assert_eq!(database.mark_calls, 1);
    assert_eq!(busy_inputs.token_calls, 0);
    assert_eq!(busy_inputs.model_calls, 0);
}

/// An ambiguous commit is discarded once with no rollback, body permit, or occurrence replay.
#[test]
fn unknown_acquisition_outcome_is_consumed_without_replay() {
    let ownership = active_scheduler(72);
    let work = startup_wsf_operation(&ownership);
    let mut inputs = AcquisitionInputs {
        acquisition_now_ms: 20_000,
        model_times: [20_001, 20_002].into(),
        tokens: [LeaseToken([0x22; 16])].into(),
        ..AcquisitionInputs::default()
    };
    let mut database = LeaseDatabase {
        fail_commit: true,
        ..LeaseDatabase::default()
    };
    let result = work.start(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        result,
        Err(CurrentSchedulerOwnerOperationStartError::Acquisition(error))
            if matches!(
                error.failure,
                AdminOperationAcquisitionFailure::Database {
                    phase: AdminOperationAcquisitionPhase::Commit,
                    ..
                }
            )
    ));
    assert_eq!(database.commit_calls, 1);
    assert_eq!(database.discard_commit_calls, 1);
    assert_eq!(database.rollback_calls, 0);
    assert_eq!(database.mark_calls, 1);
}

/// A replaced owner rejects queued admin work before any clock, transaction, or row write.
#[test]
fn stale_admin_work_stops_before_acquisition_ports() {
    let mut ownership = active_scheduler(73);
    let work = recurring_owner_operation(&ownership, "long WSF refresh");
    ownership.lose_owner(OwnerEpoch::new(73)).unwrap();
    ownership
        .finish_takeover_quarantine(OwnerEpoch::new(73))
        .unwrap();
    ownership.activate(OwnerEpoch::new(74)).unwrap();
    let mut inputs = AcquisitionInputs::default();
    let mut database = LeaseDatabase::default();
    assert!(matches!(
        work.start(&ownership, &mut inputs, &mut database),
        Err(CurrentSchedulerOwnerOperationStartError::Ownership(
            AdmissionError::EpochMismatch {
                active,
                ticket,
            }
        )) if active == OwnerEpoch::new(74) && ticket == OwnerEpoch::new(73)
    ));
    assert_eq!(inputs.acquisition_calls, 0);
    assert_eq!(database.begin_calls, 0);
    assert_eq!(database.lock_calls, 0);
    assert_eq!(database.mark_calls, 0);
}

/// A replaced owner rejects queued direct work before port borrowing or supporter clock sampling.
#[test]
fn stale_direct_work_stops_before_business_effects() {
    let mut ownership = active_scheduler(75);
    let work = recurring_direct(&ownership, "supporter reconciliation recovery");
    ownership.lose_owner(OwnerEpoch::new(75)).unwrap();
    ownership
        .finish_takeover_quarantine(OwnerEpoch::new(75))
        .unwrap();
    ownership.activate(OwnerEpoch::new(76)).unwrap();
    let mut ports = DirectPorts::default();
    assert!(matches!(
        work.start(&ownership, &mut ports),
        Err(crate::current_scheduler_direct_jobs::CurrentSchedulerDirectJobError::Ownership(
            AdmissionError::EpochMismatch {
                active,
                ticket,
            }
        )) if active == OwnerEpoch::new(76) && ticket == OwnerEpoch::new(75)
    ));
    assert!(ports.borrows.is_empty());
    assert_eq!(ports.supporter.clock_calls, 0);
}

/// A submission failure consumes the sealed occurrence and preserves no local retry handle.
#[test]
fn sink_submission_failure_is_not_replayed_by_owner_dispatch() {
    struct FailingSubmission {
        attempts: usize,
    }

    impl CurrentSchedulerJobSubmission for FailingSubmission {
        type Error = &'static str;

        /// Fail the first synchronous occurrence with an unknown runtime outcome.
        fn run_synchronous(
            &mut self,
            _work: CurrentSchedulerDirectWork,
        ) -> Result<(), Self::Error> {
            self.attempts += 1;
            Err("submission outcome unknown")
        }

        /// Reject unexpected tracked submission in this focused fixture.
        fn submit_tracked(
            &mut self,
            _work: CurrentSchedulerTrackedWork,
        ) -> Result<(), Self::Error> {
            panic!("first source occurrence must be synchronous")
        }

        /// Reject unexpected deferred submission in this focused fixture.
        fn submit_untracked_deferred(
            &mut self,
            _work: CurrentSchedulerDirectWork,
        ) -> Result<(), Self::Error> {
            panic!("first source occurrence must be synchronous")
        }
    }

    let ownership = active_scheduler(77);
    let mut dispatch =
        CurrentSchedulerOwnerDispatch::prepare(&ownership, GOOGLE_OFF, HORIZON_UTC_MS).unwrap();
    let mut sink = CurrentSchedulerJobSink::new(FailingSubmission { attempts: 0 });
    let mut startup_clock = StartupClock::default();
    let mut utc_clock = RegistrationClock { target: None };
    let mut offsets = OffsetPort;
    assert!(matches!(
        dispatch.advance_registration(
            &ownership,
            &mut startup_clock,
            &mut utc_clock,
            &mut offsets,
            &mut sink,
        ),
        Err(CurrentSchedulerOwnerAdvanceError::Sink(
            CurrentSchedulerJobSinkError::Submission("submission outcome unknown")
        ))
    ));
    assert_eq!(sink.submission().attempts, 1);
    let next = dispatch
        .advance_registration(
            &ownership,
            &mut startup_clock,
            &mut utc_clock,
            &mut offsets,
            &mut sink,
        )
        .unwrap();
    assert_eq!(
        next,
        CurrentSchedulerOwnerRegistrationStep::RecurringRegistered(
            crate::current_scheduler_registrations::current_scheduler_registrations(
                crate::current_scheduler_registrations::SchedulerProcessRole::SchedulerOwner,
                GOOGLE_OFF,
            )[1]
        )
    );
    assert_eq!(sink.submission().attempts, 1);
}

#[path = "wsf_admitted_startup_children_tests.rs"]
mod startup_children_tests;
