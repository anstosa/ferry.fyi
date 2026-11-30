use std::{
    future::{Future, Ready, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use super::*;
use crate::{
    contract::Vessel,
    jobs::{
        forecast_live_crossing::ForecastLiveCrossing,
        forecast_worker_input::{
            ForecastCapacityReportingStartedAtObservation, ForecastWorkerRawRouteId,
        },
        leaderboard_vessel_snapshot_ingestion::{
            LeaderboardVesselSnapshotCoverage, LeaderboardVesselSnapshotPersistenceErrorKind,
            LeaderboardVesselSnapshotUpsertOutcome,
        },
        leaderboard_vessel_snapshot_row::LeaderboardVesselSnapshotRow,
        ownership::{OwnerEpoch, SchedulerOwnership},
        wsf_capacity_group_async::WsfCapacityGroupCommitSettlement,
        wsf_capacity_schedule_cache::WsfCapacityScheduleReceiptPort,
        wsf_corrected_departure::{CorrectedDepartureEffects, CorrectedDepartureSlot},
        wsf_gps_delay::GpsDelayTerminal,
        wsf_job_json_async_provider::{
            WsfJobJsonAdmissionError, WsfJobJsonAsyncBodyDelivery, WsfJobJsonAsyncClient,
            WsfJobJsonAsyncHeaderDelivery, WsfJobJsonAsyncTransport, WsfJobJsonRequestAdmission,
        },
        wsf_job_json_provider::{
            WsfJobJsonDocument, WsfJobJsonEndpoint, WsfJobJsonParser, WsfJobJsonProvider,
        },
        wsf_json_provider::WsfJsonRequest,
        wsf_scheduled_forecast::WsfScheduledForecasts,
        wsf_short_refresh::{WsfBackgroundDecision, WsfShortRefreshInvocation},
        wsf_vessel_status_projection::{
            WsfCachedVesselStatus, WsfVesselStatusSchedules, WsfVesselStatusUpdate,
        },
    },
    persistence::{
        wsf_capacity_crossing_sql::{
            WsfCapacityCrossingCommandResult, WsfCapacityCrossingCreateTimestamps,
            WsfCapacityCrossingRepairParams, WsfCapacityCrossingRouteParams,
            WsfCapacityCrossingRow, WsfCapacityCrossingSqlTransport, WsfCapacityCrossingStatement,
            WsfCapacityCrossingTimestamp,
        },
        wsf_capacity_observation_insert::{
            CapacityObservationInsertBind, CapacityObservationInsertTransport,
        },
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Event {
    VesselRequest,
    VesselClock,
    SnapshotPrune,
    CapacityRequest,
    LoadNotifications,
    Cancellation,
    Delay,
    SailingLifecycle,
    TideClock,
    Tide,
    WeatherClock,
    Weather,
}

/// Decode every synthetic response as the source's falsey null value.
struct NullJson;

impl Json for NullJson {
    type Node = ();

    /// Expose the one decoded null root.
    fn kind(&self, _node: Self::Node) -> Kind<'_> {
        Kind::Null
    }

    /// Null exposes no fields.
    fn field(&self, _node: Self::Node, _name: &str) -> Option<Self::Node> {
        None
    }

    /// Null is not an array.
    fn array_len(&self, _node: Self::Node) -> Option<usize> {
        None
    }

    /// Null exposes no array item.
    fn array_item(&self, _node: Self::Node, _index: usize) -> Option<Self::Node> {
        None
    }
}

#[derive(Default)]
struct Parser {
    calls: usize,
}

impl WsfJobJsonParser for Parser {
    type Error = ();
    type Node = ();
    type View<'body> = NullJson;

    /// Return one null document for each endpoint response body.
    fn decode<'body>(
        &mut self,
        _bytes: &'body [u8],
    ) -> Result<WsfJobJsonDocument<Self::View<'body>>, Self::Error> {
        self.calls += 1;
        Ok(WsfJobJsonDocument::new(NullJson, ()))
    }
}

struct Transport {
    events: Vec<Event>,
    close_after_vessel: Option<std::rc::Rc<std::cell::Cell<bool>>>,
}

impl WsfJobJsonAsyncTransport for Transport {
    type Error = ();
    type BodyFuture = Ready<WsfJobJsonAsyncBodyDelivery<Self::Error>>;
    type RequestFuture = Ready<WsfJobJsonAsyncHeaderDelivery<Self::Error, Self::BodyFuture>>;

    /// Settle both source endpoints through the same physical transport owner.
    fn start_wsf_job_json_request(
        &mut self,
        request: WsfJsonRequest,
    ) -> Result<Self::RequestFuture, Self::Error> {
        let url = request.logged_url();
        // preserve the two distinct physical starts and exact source endpoint order
        if url.contains("vessellocations") {
            self.events.push(Event::VesselRequest);
            // the admitted attempt survives a later gate loss before the capacity request
            if let Some(gate) = &self.close_after_vessel {
                gate.set(false);
            }
        } else {
            assert!(url.contains("terminalsailingspace"));
            self.events.push(Event::CapacityRequest);
        }
        Ok(ready(WsfJobJsonAsyncHeaderDelivery::Response {
            status: 200,
            body: ready(WsfJobJsonAsyncBodyDelivery::Bytes(b"null".to_vec())),
        }))
    }
}

struct VesselCache {
    events: Vec<Event>,
}

impl CorrectedDepartureEffects for VesselCache {
    type Crossing = ();
    type CrossingObjectIdentity = ();
    type Error = ();
    type Schedule = String;
    type UpdateTask = Ready<Result<(), ()>>;

    /// The falsey source never inspects a schedule.
    fn schedule_terminal_id<'a>(&mut self, _schedule: &'a Self::Schedule) -> &'a str {
        unreachable!("falsey vessel response has no correction schedule")
    }

    /// The falsey source never resolves a correction slot.
    fn corrected_slot(
        &mut self,
        _schedule: &Self::Schedule,
        _departure_time_seconds: i64,
    ) -> Option<CorrectedDepartureSlot<Self::Crossing>> {
        unreachable!("falsey vessel response has no correction slot")
    }

    /// The falsey source never observes crossing identity.
    fn crossing_object_identity(
        &mut self,
        _crossing: &Self::Crossing,
    ) -> Self::CrossingObjectIdentity {
        unreachable!("falsey vessel response has no crossing")
    }

    /// The falsey source never reads a crossing delay.
    fn crossing_departure_delta(&mut self, _crossing: &Self::Crossing) -> Option<i64> {
        unreachable!("falsey vessel response has no crossing")
    }

    /// The falsey source never starts correction work.
    fn start_crossing_update(
        &mut self,
        _crossing: Self::Crossing,
        _departure_delta_seconds: i64,
    ) -> Result<Self::UpdateTask, Self::Error> {
        unreachable!("falsey vessel response has no correction")
    }

    /// The async actor owns any correction barrier.
    fn await_crossing_updates(&mut self, _tasks: Vec<Self::UpdateTask>) -> Result<(), Self::Error> {
        unreachable!("falsey vessel response has no correction")
    }
}

impl super::super::wsf_vessel_status_projection::WsfVesselStatusProjectionEffects for VesselCache {
    type Vessel = ();

    /// The falsey source never resolves cached vessel metadata.
    fn find_cached_vessel(&mut self, _vessel_id: &str) -> Option<Self::Vessel> {
        unreachable!("falsey vessel response has no vessel")
    }

    /// The falsey source never snapshots a cached vessel.
    fn cached_vessel_status(&mut self, _vessel: &Self::Vessel) -> WsfCachedVesselStatus {
        unreachable!("falsey vessel response has no vessel")
    }

    /// The falsey source never mutates a cached vessel.
    fn update_cached_vessel(&mut self, _vessel: &mut Self::Vessel, _update: WsfVesselStatusUpdate) {
        unreachable!("falsey vessel response has no vessel")
    }

    /// The falsey source never saves a cached vessel.
    fn save_cached_vessel(&mut self, _vessel: &mut Self::Vessel) {
        unreachable!("falsey vessel response has no vessel")
    }
}

impl super::super::leaderboard_vessel_snapshot_ingestion::LeaderboardVesselSnapshotMetadata
    for VesselCache
{
    /// The falsey source never hydrates snapshot metadata.
    fn in_maintenance(&mut self, _vessel_id: &str) -> Option<bool> {
        unreachable!("falsey vessel response has no snapshot row")
    }
}

impl WsfVesselStatusAsyncCache for VesselCache {
    /// Sample the post-provider receive clock before the skip branch.
    fn now_ms(&mut self) -> i64 {
        self.events.push(Event::VesselClock);
        1_800_000_000_000
    }

    /// Falsey input returns before schedule capture.
    fn vessel_status_schedules(&mut self) -> WsfVesselStatusSchedules<Self::Schedule> {
        unreachable!("falsey vessel response returns before schedules")
    }

    /// Falsey input returns before terminal capture.
    fn vessel_status_terminals(&mut self) -> Vec<GpsDelayTerminal> {
        unreachable!("falsey vessel response returns before terminals")
    }
}

struct SnapshotPersistence {
    events: Vec<Event>,
}

impl LeaderboardVesselSnapshotPersistence for SnapshotPersistence {
    type Error = ();
    type DeploymentFuture<'a> = Ready<Result<bool, Self::Error>>;
    type UpsertFuture<'a> = Ready<Result<LeaderboardVesselSnapshotUpsertOutcome, Self::Error>>;
    type PruneFuture<'a> = Ready<Result<u64, Self::Error>>;
    type CoverageFuture<'a> = Ready<Result<LeaderboardVesselSnapshotCoverage, Self::Error>>;

    /// Falsey input never checks deployment before pruning.
    fn is_deployed(&mut self) -> Self::DeploymentFuture<'_> {
        unreachable!("falsey vessel response skips ingestion")
    }

    /// Falsey input never writes a snapshot row.
    fn upsert_newest<'a>(
        &'a mut self,
        _row: &'a LeaderboardVesselSnapshotRow,
    ) -> Self::UpsertFuture<'a> {
        unreachable!("falsey vessel response has no snapshot row")
    }

    /// Record the exact best-effort prune after the skipped refresh.
    fn prune(&mut self, _now_ms: i64) -> Self::PruneFuture<'_> {
        self.events.push(Event::SnapshotPrune);
        ready(Ok(0))
    }

    /// Status refresh never reads readiness coverage.
    fn read_coverage(&mut self) -> Self::CoverageFuture<'_> {
        unreachable!("status refresh does not read coverage")
    }

    /// Classify the unreachable fixture persistence error.
    fn classify_error(
        &self,
        _error: &Self::Error,
    ) -> LeaderboardVesselSnapshotPersistenceErrorKind {
        LeaderboardVesselSnapshotPersistenceErrorKind::Other
    }
}

struct CapacityPort;

impl WsfCapacityProjectedTimingClock for CapacityPort {
    type Error = ();
    type PacificServiceDate = String;

    /// Falsey input never samples the capacity model clock.
    fn local_now_seconds(&mut self) -> f64 {
        unreachable!("falsey capacity response has no cache work")
    }

    /// Falsey input never resolves a service date.
    fn pacific_service_date(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        unreachable!("falsey capacity response has no cache work")
    }
}

impl WsfCapacityScheduleReceiptPort for CapacityPort {
    /// Falsey input never observes cached reporting state.
    fn reporting_started_at(&mut self, _crossing: &ForecastLiveCrossing) -> Option<f64> {
        unreachable!("falsey capacity response has no cache work")
    }
}

impl WsfCapacityAsyncCachePort for CapacityPort {
    type VesselHandle = Vessel;

    /// Falsey input never samples capacity receipt time.
    fn now_ms(&mut self) -> i64 {
        unreachable!("falsey capacity response has no cache work")
    }

    /// Falsey input never allocates a poll identity.
    fn next_uuid(&mut self) -> String {
        unreachable!("falsey capacity response has no cache work")
    }

    /// Falsey input never performs a vessel lookup.
    fn find_capacity_vessel(&mut self, _provider_vessel_id: &str) -> Option<Self::VesselHandle> {
        unreachable!("falsey capacity response has no cache work")
    }

    /// Borrow the already-owned vessel handle without another lookup.
    fn capacity_vessel<'a>(&self, vessel: &'a Self::VesselHandle) -> &'a Vessel {
        vessel
    }
}

struct Transaction;

impl CapacityObservationInsertTransport for Transaction {
    type Error = ();
    type ExecuteFuture<'a> = Ready<Result<(), Self::Error>>;

    /// Falsey capacity input never inserts observations.
    fn execute<'a>(
        &'a mut self,
        _sql: &'a str,
        _binds: &'a [CapacityObservationInsertBind<'a>],
    ) -> Self::ExecuteFuture<'a> {
        unreachable!("falsey capacity response has no transaction")
    }
}

struct CapacityPersistence;

impl WsfCapacityCrossingSqlTransport for CapacityPersistence {
    type Error = ();
    type Transaction = Transaction;
    type SavepointFuture<'a> = Ready<Result<(), Self::Error>>;
    type FindFuture<'a> = Ready<Result<Vec<WsfCapacityCrossingRow>, Self::Error>>;
    type InsertFuture<'a> = Ready<Result<Vec<WsfCapacityCrossingRow>, Self::Error>>;
    type UpdateFuture<'a> = Ready<Result<Vec<WsfCapacityCrossingRow>, Self::Error>>;
    type RepairFuture<'a> = Ready<Result<WsfCapacityCrossingCommandResult, Self::Error>>;

    /// Falsey capacity input never opens a find-or-create savepoint.
    fn begin_find_or_create_savepoint<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
    ) -> Self::SavepointFuture<'a> {
        unreachable!("falsey capacity response has no transaction")
    }

    /// Falsey capacity input never reads a crossing.
    fn find_crossing<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        _sql: &'static str,
        _params: WsfCapacityCrossingRouteParams,
    ) -> Self::FindFuture<'a> {
        unreachable!("falsey capacity response has no transaction")
    }

    /// Falsey capacity input never creates a crossing.
    fn insert_crossing<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        _statement: &'a WsfCapacityCrossingStatement<'a>,
    ) -> Self::InsertFuture<'a> {
        unreachable!("falsey capacity response has no transaction")
    }

    /// Falsey capacity input never updates a crossing.
    fn update_crossing_by_id<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        _statement: &'a WsfCapacityCrossingStatement<'a>,
    ) -> Self::UpdateFuture<'a> {
        unreachable!("falsey capacity response has no transaction")
    }

    /// Falsey capacity input never repairs a predecessor.
    fn repair_predecessors<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        _sql: &'static str,
        _params: WsfCapacityCrossingRepairParams,
    ) -> Self::RepairFuture<'a> {
        unreachable!("falsey capacity response has no transaction")
    }
}

impl WsfCapacityGroupTransactionOwner for CapacityPersistence {
    type BeginError = ();
    type CommitError = ();
    type RollbackError = ();
    type BeginFuture<'a> = Ready<Result<Self::Transaction, Self::BeginError>>;
    type CommitFuture<'a> = Ready<WsfCapacityGroupCommitSettlement<Self::CommitError>>;
    type RollbackFuture<'a> = Ready<Result<(), Self::RollbackError>>;

    /// Falsey capacity input never begins a group.
    fn begin_capacity_group(&mut self) -> Self::BeginFuture<'_> {
        unreachable!("falsey capacity response has no transaction")
    }

    /// Falsey capacity input never samples create timestamps.
    fn crossing_create_timestamps(&mut self) -> WsfCapacityCrossingCreateTimestamps {
        unreachable!("falsey capacity response has no transaction")
    }

    /// Falsey capacity input never samples update timestamps.
    fn crossing_updated_at(&mut self) -> WsfCapacityCrossingTimestamp {
        unreachable!("falsey capacity response has no transaction")
    }

    /// Falsey capacity input never commits a group.
    fn commit_capacity_group(&mut self, _transaction: Self::Transaction) -> Self::CommitFuture<'_> {
        unreachable!("falsey capacity response has no transaction")
    }

    /// Falsey capacity input never rolls back a group.
    fn rollback_capacity_group(
        &mut self,
        _transaction: Self::Transaction,
    ) -> Self::RollbackFuture<'_> {
        unreachable!("falsey capacity response has no transaction")
    }
}

struct Launch {
    events: Vec<Event>,
}

impl ForecastWorkerPrivateCrossingPort for Launch {
    /// Exact forecast observation is unreachable after an empty schedule result.
    fn observe_private_crossing(
        &mut self,
        _identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(0),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Absent,
            departure_id: ForecastWorkerRawRouteId::Int4(0),
        }
    }
}

impl WsfShortRefreshAsyncLaunchEffects for Launch {
    type Error = ();

    /// Record only clocks admitted by the outer background guards.
    fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64 {
        self.events.push(match kind {
            WsfBackgroundRefresh::Estimates => panic!("empty schedules skip the estimate clock"),
            WsfBackgroundRefresh::Tide => Event::TideClock,
            WsfBackgroundRefresh::Weather => Event::WeatherClock,
        });
        4_000_000
    }

    /// Record notification module loading before category dispatch.
    async fn load_notification_senders(&mut self) -> Result<(), Self::Error> {
        self.events.push(Event::LoadNotifications);
        Ok(())
    }

    /// Record cancellation as the first notification category.
    async fn send_cancellation_notifications(&mut self) -> Result<(), Self::Error> {
        self.events.push(Event::Cancellation);
        Ok(())
    }

    /// Record delay as the second notification category.
    async fn send_delay_notifications(&mut self) -> Result<(), Self::Error> {
        self.events.push(Event::Delay);
        Ok(())
    }

    /// Record sailing lifecycle as the third notification category.
    async fn send_sailing_lifecycle_notifications(&mut self) -> Result<(), Self::Error> {
        self.events.push(Event::SailingLifecycle);
        Ok(())
    }

    /// Empty schedules never produce an exact worker handoff.
    fn launch_estimates(&mut self, _start: WsfScheduledForecastStart) {
        panic!("empty schedules skip exact forecast admission")
    }

    /// Empty schedules never produce an exact admission fault.
    fn reject_estimates(&mut self, _fault: &WsfScheduledForecastAdmissionFault) {
        panic!("empty schedules skip exact forecast admission")
    }

    /// Record accepted detached tide initiation.
    fn start_tide(
        &mut self,
        _token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        self.events.push(Event::Tide);
        Ok(WsfBackgroundStart::Completed)
    }

    /// Record independent detached weather initiation.
    fn start_weather(
        &mut self,
        _token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        self.events.push(Event::Weather);
        Ok(WsfBackgroundStart::Completed)
    }
}

/// Poll one fixture whose injected futures are all immediately ready.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("ready fixture unexpectedly remained pending"),
    }
}

/// Construct the exact active scheduler admission required by the short supervisor.
fn active_scheduler() -> SchedulerOwnership {
    let mut scheduler = SchedulerOwnership::booting();
    scheduler.mark_web_ready().expect("web ready");
    scheduler
        .activate(OwnerEpoch::new(1))
        .expect("owner active");
    scheduler
}

/// Sequence one shared provider through real vessel and capacity skip actors before notifications.
#[test]
fn shared_provider_sequences_falsey_actors_and_exact_foreground() {
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport {
        events: Vec::new(),
        close_after_vessel: None,
    };
    let mut parser = Parser::default();
    let mut vessel_status = WsfVesselStatusAsync::new();
    let mut vessel_cache = VesselCache { events: Vec::new() };
    let mut vessel_persistence = SnapshotPersistence { events: Vec::new() };
    let schedule_cache = WsfPublicScheduleCache::default();
    let mut capacity_cache_port = CapacityPort;
    let mut capacity_persistence = CapacityPersistence;
    let mut launch = Launch { events: Vec::new() };
    let mut forecasts = WsfScheduledForecasts::new();
    let report = {
        let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
        let mut effects = WsfShortRefreshAsyncComposition::new(
            &client,
            "fixture key",
            WsfJsonTimeout::from_number(2_500.0),
            &mut vessel_status,
            &mut vessel_cache,
            &mut vessel_persistence,
            &schedule_cache,
            &mut capacity_cache_port,
            &mut capacity_persistence,
            &mut launch,
        );
        // avoid requiring diagnostic formatting from the held supervisor error graph
        match block_on(forecasts.run_short_staged_async(
            &active_scheduler(),
            WsfShortRefreshInvocation::SchedulerActiveNotifying,
            &mut effects,
        )) {
            Ok(Some(report)) => report,
            Ok(None) => panic!("first short refresh must start"),
            Err(_) => panic!("short refresh must succeed"),
        }
    };
    assert_eq!(report.notifications_sent, 3);
    assert_eq!(report.estimates, WsfBackgroundDecision::SkippedEmpty);
    assert_eq!(
        transport.events,
        [Event::VesselRequest, Event::CapacityRequest]
    );
    assert_eq!(vessel_cache.events, [Event::VesselClock]);
    assert_eq!(vessel_persistence.events, [Event::SnapshotPrune]);
    assert_eq!(parser.calls, 2);
    assert_eq!(provider.pending_requests(), 0);
    assert_eq!(
        launch.events,
        [
            Event::LoadNotifications,
            Event::Cancellation,
            Event::Delay,
            Event::SailingLifecycle,
            Event::TideClock,
            Event::Tide,
            Event::WeatherClock,
            Event::Weather,
        ]
    );
}

/// Retain one synthetic request gate while the accepted vessel attempt settles.
struct ClosingRequestGate {
    open: std::rc::Rc<std::cell::Cell<bool>>,
    calls: std::cell::RefCell<Vec<&'static str>>,
}

impl WsfJobJsonRequestAdmission for ClosingRequestGate {
    /// Record the exact second endpoint admission even when it is rejected.
    fn admit_request(&self, endpoint: &WsfJobJsonEndpoint) -> Result<(), WsfJobJsonAdmissionError> {
        let label = match endpoint {
            WsfJobJsonEndpoint::VesselLocations => "vessel",
            WsfJobJsonEndpoint::Capacity => "capacity",
            _ => panic!("unexpected short provider endpoint"),
        };
        self.calls.borrow_mut().push(label);
        // gate loss refuses new physical requests without cancelling the accepted vessel attempt
        if self.open.get() {
            Ok(())
        } else {
            Err(WsfJobJsonAdmissionError::OwnerUnavailable)
        }
    }
}

/// Exercise real short actor endpoints with a gate loss between physical attempts.
#[test]
fn shared_provider_refuses_capacity_after_admitted_vessel_settles() {
    use crate::jobs::{
        wsf_capacity_provider::WsfCapacityLocalFailure,
        wsf_capacity_refresh_async::{
            WsfCapacityRefreshAsyncError, WsfCapacityRefreshAsyncFailure,
        },
        wsf_short_refresh::WsfShortRefreshAsyncEffects,
        wsf_short_refresh_async_effects::WsfShortRefreshAsyncEffectError,
    };

    let gate = ClosingRequestGate {
        open: std::rc::Rc::new(std::cell::Cell::new(true)),
        calls: std::cell::RefCell::new(Vec::new()),
    };
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport {
        events: Vec::new(),
        close_after_vessel: Some(std::rc::Rc::clone(&gate.open)),
    };
    let mut parser = Parser::default();
    let mut vessel_status = WsfVesselStatusAsync::new();
    let mut vessel_cache = VesselCache { events: Vec::new() };
    let mut vessel_persistence = SnapshotPersistence { events: Vec::new() };
    let schedule_cache = WsfPublicScheduleCache::default();
    let mut capacity_cache_port = CapacityPort;
    let mut capacity_persistence = CapacityPersistence;
    let mut launch = Launch { events: Vec::new() };
    {
        let client =
            WsfJobJsonAsyncClient::new_admitted(&mut provider, &mut transport, &mut parser, &gate);
        let mut effects = WsfShortRefreshAsyncComposition::new(
            &client,
            "fixture key",
            WsfJsonTimeout::from_number(2_500.0),
            &mut vessel_status,
            &mut vessel_cache,
            &mut vessel_persistence,
            &schedule_cache,
            &mut capacity_cache_port,
            &mut capacity_persistence,
            &mut launch,
        );
        assert!(block_on(effects.update_vessel_status()).is_ok());
        let rejected = block_on(effects.update_capacity());
        assert!(matches!(
            rejected,
            Err(WsfShortRefreshAsyncEffectError::Capacity(
                WsfCapacityRefreshAsyncError {
                    source: WsfCapacityRefreshAsyncFailure::ProviderLocal(
                        WsfCapacityLocalFailure::Admission {
                            endpoint: WsfJobJsonEndpoint::Capacity,
                            source: WsfJobJsonAdmissionError::OwnerUnavailable,
                        }
                    ),
                    ..
                }
            ))
        ));
        assert_eq!(client.pending_requests(), 0);
    }
    assert_eq!(*gate.calls.borrow(), ["vessel", "capacity"]);
    assert_eq!(transport.events, [Event::VesselRequest]);
    assert_eq!(parser.calls, 1);
    assert_eq!(provider.pending_requests(), 0);
    assert!(launch.events.is_empty());
}
