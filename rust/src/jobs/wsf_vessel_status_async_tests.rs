use super::*;
use crate::{
    leaderboard_vessel_snapshot_ingestion::{
        LeaderboardVesselSnapshotCoverage, LeaderboardVesselSnapshotPersistenceErrorKind,
        LeaderboardVesselSnapshotUpsertOutcome,
    },
    leaderboard_vessel_snapshot_row::LeaderboardVesselSnapshotRow,
    wsf_corrected_departure::{CorrectedDepartureEffects, CorrectedDepartureSlot},
    wsf_gps_delay::{GpsDelaySchedule, GpsDelayScheduleSlot},
    wsf_job_json_async_provider::{WsfJobJsonAsyncClient, WsfJobJsonAsyncTransport},
    wsf_job_json_provider::{WsfJobJsonDocument, WsfJobJsonParser, WsfJobJsonProvider},
    wsf_json_provider::{WsfJsonRequest, WsfJsonTimeout},
    wsf_json_shape::{WsfJsonActual, WsfJsonExpected},
    wsf_short_refresh_json::WsfOptionalNullable,
    wsf_vessel_status_projection::{
        WsfCachedVesselStatus, WsfVesselStatusInfo, WsfVesselStatusUpdate,
    },
    wsf_vessel_status_provider::WsfVesselLocationsCompletion,
    wsf_vessel_status_provider::{
        WsfVesselLocationsBodyDelivery, WsfVesselLocationsHeaderDelivery,
        WsfVesselLocationsProvider,
    },
};
use js_json_text::{Json, Kind};
use std::{
    cell::RefCell,
    future::{Future, Ready, ready},
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

const RECEIVED_AT_MS: i64 = 1_800_000_001_000;
const SOURCE_TIMESTAMP: &str = "/Date(1800000000000-0700)/";
const REPORTED_DEPARTURE: &str = "/Date(1800000000000-0700)/";
const OBSERVED_DEPARTURE: &str = "/Date(1799999400000-0700)/";
const NODE_SOURCE: &str = include_str!("../../../server/lib/wsf/updateVessels.ts");

struct EmptyJson;

impl Json for EmptyJson {
    type Node = ();

    /// Expose the one decoded empty-array root.
    fn kind(&self, _node: Self::Node) -> Kind<'_> {
        Kind::Array
    }

    /// Empty arrays expose no object fields.
    fn field(&self, _node: Self::Node, _name: &str) -> Option<Self::Node> {
        None
    }

    /// Return the decoded root's empty length.
    fn array_len(&self, _node: Self::Node) -> Option<usize> {
        Some(0)
    }

    /// Empty arrays expose no elements.
    fn array_item(&self, _node: Self::Node, _index: usize) -> Option<Self::Node> {
        None
    }
}

#[derive(Default)]
struct EmptyParser {
    calls: usize,
}

impl WsfJobJsonParser for EmptyParser {
    type Error = &'static str;
    type Node = ();
    type View<'body> = EmptyJson;

    /// Decode the fixed synthetic empty response.
    fn decode<'body>(
        &mut self,
        _bytes: &'body [u8],
    ) -> Result<WsfJobJsonDocument<Self::View<'body>>, Self::Error> {
        self.calls += 1;
        Ok(WsfJobJsonDocument::new(EmptyJson, ()))
    }
}

#[derive(Default)]
struct EmptyTransport {
    starts: usize,
}

impl WsfJobJsonAsyncTransport for EmptyTransport {
    type Error = &'static str;
    type BodyFuture = Ready<WsfVesselLocationsBodyDelivery<Self::Error>>;
    type RequestFuture = Ready<WsfVesselLocationsHeaderDelivery<Self::Error, Self::BodyFuture>>;

    /// Settle one successful request and owned body without network access.
    fn start_wsf_job_json_request(
        &mut self,
        request: WsfJsonRequest,
    ) -> Result<Self::RequestFuture, Self::Error> {
        self.starts += 1;
        assert_eq!(request.method(), "GET");
        assert_eq!(request.accept(), "application/json");
        assert_eq!(request.timeout().delay_ms(), 1_000);
        assert_eq!(
            request.logged_url(),
            "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vessellocations?apiaccesscode=[redacted]"
        );
        Ok(ready(WsfVesselLocationsHeaderDelivery::Response {
            status: 200,
            body: ready(WsfVesselLocationsBodyDelivery::Bytes(b"[]".to_vec())),
        }))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Crossing {
    identity: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Slot {
    crossing: Crossing,
    time: i64,
    vessel_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Schedule {
    slots: Vec<Slot>,
    terminal_id: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CacheError {
    Correction,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum CacheCall {
    Clock,
    CorrectionPoll(u8),
    Find(String),
    LoadSchedules,
    LoadTerminals,
    Metadata(String),
    Save(u8),
    Snapshot(u8),
    Start(u8),
    Update(u8),
}

struct UpdateFuture {
    calls: Rc<RefCell<Vec<CacheCall>>>,
    fail: bool,
    identity: u8,
}

impl Future for UpdateFuture {
    type Output = Result<(), CacheError>;

    /// Record the first actual async observation after complete receipt attachment.
    fn poll(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        self.calls
            .borrow_mut()
            .push(CacheCall::CorrectionPoll(self.identity));
        // model one settled update rejection without delaying sibling attachment
        if self.fail {
            Poll::Ready(Err(CacheError::Correction))
        } else {
            Poll::Ready(Ok(()))
        }
    }
}

struct Cache {
    calls: Rc<RefCell<Vec<CacheCall>>>,
    fail_correction: bool,
    schedules: WsfVesselStatusSchedules<Schedule>,
    updates: Vec<WsfVesselStatusUpdate>,
}

impl Cache {
    /// Construct the direct projection and correction context.
    fn new(fail_correction: bool) -> Self {
        Self {
            calls: Rc::new(RefCell::new(Vec::new())),
            fail_correction,
            schedules: WsfVesselStatusSchedules {
                correction_schedules: vec![Schedule {
                    slots: vec![Slot {
                        crossing: Crossing { identity: 7 },
                        time: 1_799_999_400,
                        vessel_id: "9".into(),
                    }],
                    terminal_id: "1".into(),
                }],
                gps_schedules: vec![GpsDelaySchedule {
                    mate_id: "2".into(),
                    slots: vec![
                        GpsDelayScheduleSlot {
                            arrival_time: Some(1_800_000_500.0),
                            departure_delta: None,
                            time: 1_799_999_400.0,
                            vessel_id: Some("9".into()),
                        },
                        GpsDelayScheduleSlot {
                            arrival_time: Some(1_800_000_600.0),
                            departure_delta: None,
                            time: 1_800_000_000.0,
                            vessel_id: None,
                        },
                    ],
                    terminal_id: "1".into(),
                }],
            },
            updates: Vec::new(),
        }
    }
}

impl CorrectedDepartureEffects for Cache {
    type Crossing = Crossing;
    type CrossingObjectIdentity = u8;
    type Error = CacheError;
    type Schedule = Schedule;
    type UpdateTask = UpdateFuture;

    /// Return one correction schedule origin.
    fn schedule_terminal_id<'a>(&mut self, schedule: &'a Self::Schedule) -> &'a str {
        &schedule.terminal_id
    }

    /// Resolve one exact fixture departure slot.
    fn corrected_slot(
        &mut self,
        schedule: &Self::Schedule,
        departure_time_seconds: i64,
    ) -> Option<CorrectedDepartureSlot<Self::Crossing>> {
        schedule
            .slots
            .iter()
            .find(|slot| slot.time == departure_time_seconds)
            .map(|slot| CorrectedDepartureSlot {
                assigned_vessel_id: Some(slot.vessel_id.clone()),
                crossing: Some(slot.crossing.clone()),
            })
    }

    /// Use explicit fixture identity rather than a persistence key.
    fn crossing_object_identity(
        &mut self,
        crossing: &Self::Crossing,
    ) -> Self::CrossingObjectIdentity {
        crossing.identity
    }

    /// Keep the fixture crossing eligible for one correction.
    fn crossing_departure_delta(&mut self, _crossing: &Self::Crossing) -> Option<i64> {
        None
    }

    /// Create an unpolled future while the synchronous vessel loop continues.
    fn start_crossing_update(
        &mut self,
        crossing: Self::Crossing,
        _departure_delta_seconds: i64,
    ) -> Result<Self::UpdateTask, Self::Error> {
        self.calls
            .borrow_mut()
            .push(CacheCall::Start(crossing.identity));
        Ok(UpdateFuture {
            calls: Rc::clone(&self.calls),
            fail: self.fail_correction,
            identity: crossing.identity,
        })
    }

    /// The async actor owns task settlement instead of this legacy sync hook.
    fn await_crossing_updates(&mut self, _tasks: Vec<Self::UpdateTask>) -> Result<(), Self::Error> {
        unreachable!("async actor owns the correction barrier")
    }
}

impl WsfVesselStatusProjectionEffects for Cache {
    type Vessel = u8;

    /// Resolve only the one hydrated fixture vessel.
    fn find_cached_vessel(&mut self, vessel_id: &str) -> Option<Self::Vessel> {
        self.calls
            .borrow_mut()
            .push(CacheCall::Find(vessel_id.to_owned()));
        (vessel_id == "9").then_some(9)
    }

    /// Return the stable cached fields read before mutation.
    fn cached_vessel_status(&mut self, vessel: &Self::Vessel) -> WsfCachedVesselStatus {
        self.calls.borrow_mut().push(CacheCall::Snapshot(*vessel));
        WsfCachedVesselStatus {
            departure_delta: WsfOptionalNullable::Absent,
            info: WsfVesselStatusInfo {
                ada: WsfOptionalNullable::Absent,
                crossing: WsfOptionalNullable::Absent,
            },
            is_at_dock: WsfOptionalNullable::Value(false),
        }
    }

    /// Capture the exact accepted public-cache projection.
    fn update_cached_vessel(&mut self, vessel: &mut Self::Vessel, update: WsfVesselStatusUpdate) {
        self.calls.borrow_mut().push(CacheCall::Update(*vessel));
        self.updates.push(update);
    }

    /// Publish only after the cache object has been updated.
    fn save_cached_vessel(&mut self, vessel: &mut Self::Vessel) {
        self.calls.borrow_mut().push(CacheCall::Save(*vessel));
    }
}

impl LeaderboardVesselSnapshotMetadata for Cache {
    /// Resolve maintenance lazily after every public row guard.
    fn in_maintenance(&mut self, vessel_id: &str) -> Option<bool> {
        self.calls
            .borrow_mut()
            .push(CacheCall::Metadata(vessel_id.to_owned()));
        (vessel_id == "9").then_some(false)
    }
}

impl WsfVesselStatusAsyncCache for Cache {
    /// Return the single post-provider receive clock.
    fn now_ms(&mut self) -> i64 {
        self.calls.borrow_mut().push(CacheCall::Clock);
        RECEIVED_AT_MS
    }

    /// Snapshot schedules before terminal context.
    fn vessel_status_schedules(&mut self) -> WsfVesselStatusSchedules<Self::Schedule> {
        self.calls.borrow_mut().push(CacheCall::LoadSchedules);
        self.schedules.clone()
    }

    /// Snapshot empty terminal context after schedules.
    fn vessel_status_terminals(&mut self) -> Vec<GpsDelayTerminal> {
        self.calls.borrow_mut().push(CacheCall::LoadTerminals);
        Vec::new()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PersistenceError {
    Failure,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum PersistenceCall {
    Deployment,
    Prune(i64),
    Upsert(String),
}

struct Persistence {
    calls: Vec<PersistenceCall>,
    fail_prune: bool,
}

impl Persistence {
    /// Construct one deployed persistence fixture.
    const fn new() -> Self {
        Self {
            calls: Vec::new(),
            fail_prune: false,
        }
    }
}

impl LeaderboardVesselSnapshotPersistence for Persistence {
    type Error = PersistenceError;
    type DeploymentFuture<'a> = Ready<Result<bool, Self::Error>>;
    type UpsertFuture<'a> = Ready<Result<LeaderboardVesselSnapshotUpsertOutcome, Self::Error>>;
    type PruneFuture<'a> = Ready<Result<u64, Self::Error>>;
    type CoverageFuture<'a> = Ready<Result<LeaderboardVesselSnapshotCoverage, Self::Error>>;

    /// Admit the fixture snapshot migration.
    fn is_deployed(&mut self) -> Self::DeploymentFuture<'_> {
        self.calls.push(PersistenceCall::Deployment);
        ready(Ok(true))
    }

    /// Record only rows that survive public validation and metadata lookup.
    fn upsert_newest<'a>(
        &'a mut self,
        row: &'a LeaderboardVesselSnapshotRow,
    ) -> Self::UpsertFuture<'a> {
        self.calls
            .push(PersistenceCall::Upsert(row.vessel_id.clone()));
        ready(Ok(LeaderboardVesselSnapshotUpsertOutcome::Stored))
    }

    /// Record the exact inclusive same-receive-time prune boundary.
    fn prune(&mut self, now_ms: i64) -> Self::PruneFuture<'_> {
        self.calls.push(PersistenceCall::Prune(now_ms));
        // isolate a selected persistence failure from the public refresh
        if self.fail_prune {
            ready(Err(PersistenceError::Failure))
        } else {
            ready(Ok(1))
        }
    }

    /// Coverage reads belong to the separate readiness actor.
    fn read_coverage(&mut self) -> Self::CoverageFuture<'_> {
        unreachable!("status refresh never reads retained coverage")
    }

    /// Reduce opaque fixture errors to aggregate persistence health.
    fn classify_error(
        &self,
        _error: &Self::Error,
    ) -> LeaderboardVesselSnapshotPersistenceErrorKind {
        LeaderboardVesselSnapshotPersistenceErrorKind::Other
    }
}

struct LocalFailureProvider;

impl WsfVesselLocationsAsyncProvider for LocalFailureProvider {
    type LocalFailure = &'static str;
    type SourceFailure = ();
    type Request<'a> = Ready<Result<WsfVesselLocationsCompletion<()>, &'static str>>;

    /// Reject before any common-provider completion exists.
    fn fetch_vessel_locations(&mut self) -> Self::Request<'_> {
        ready(Err("local"))
    }
}

/// Poll one ready-only composed actor without selecting an async runtime.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("ready fixture cannot pend"),
    }
}

/// Require success without demanding identifying async task diagnostics.
fn expect_success<T, E>(result: Result<T, E>, context: &str) -> T {
    match result {
        Ok(value) => value,
        Err(_) => panic!("{context}"),
    }
}

/// Build one projected public location for cache and snapshot composition.
fn location(vessel_id: i64, departing_terminal_id: i64) -> WsfVesselLocation {
    WsfVesselLocation {
        arriving_terminal_id: WsfOptionalNullable::Value(2),
        at_dock: false,
        departing_terminal_id,
        eta: None,
        eta_basis: WsfOptionalNullable::Absent,
        heading: 90.0,
        in_service: true,
        latitude: 47.0,
        left_dock: Some(OBSERVED_DEPARTURE.into()),
        longitude: -122.0,
        mmsi: None,
        scheduled_departure: Some(REPORTED_DEPARTURE.into()),
        speed: 12.0,
        time_stamp: SOURCE_TIMESTAMP.into(),
        vessel_id,
    }
}

/// Construct the provider's initial status for one terminal completion fixture.
const fn status() -> WsfJsonStatus {
    WsfJsonStatus::new()
}

/// Public update consumes the actual endpoint-bound provider lifecycle once.
#[test]
fn public_update_composes_actual_common_provider_bridge() {
    let mut common = WsfJobJsonProvider::new();
    let mut transport = EmptyTransport::default();
    let mut parser = EmptyParser::default();
    let mut actor = WsfVesselStatusAsync::new();
    let mut cache = Cache::new(false);
    let mut persistence = Persistence::new();
    let result = {
        let client = WsfJobJsonAsyncClient::new(&mut common, &mut transport, &mut parser);
        let mut provider = WsfVesselLocationsProvider::new(
            &client,
            "fixture",
            WsfJsonTimeout::from_number(1_000.0),
        );
        expect_success(
            block_on(actor.update(&mut provider, &mut cache, &mut persistence)),
            "actual provider bridge refreshes",
        )
    };
    assert!(matches!(
        result,
        WsfVesselStatusAsyncResult::Refreshed { .. }
    ));
    assert_eq!(transport.starts, 1);
    assert_eq!(parser.calls, 1);
    assert_eq!(persistence.calls, [PersistenceCall::Prune(RECEIVED_AT_MS)]);
}

/// Nullish response records skipped health while an empty array runs the full path.
#[test]
fn nullish_and_empty_responses_keep_distinct_source_branches() {
    let mut actor = WsfVesselStatusAsync::new();
    let mut cache = Cache::new(false);
    let mut persistence = Persistence::new();
    persistence.fail_prune = true;
    let result = expect_success(
        block_on(actor.apply_completion::<(), _, _, _>(
            status(),
            WsfVesselLocationsOutcome::<()>::Value(None),
            &mut cache,
            &mut persistence,
        )),
        "nullish response skips",
    );
    let WsfVesselStatusAsyncResult::SkippedNoResponse {
        prune,
        snapshot,
        source,
        ..
    } = result
    else {
        panic!("nullish response must skip")
    };
    assert!(matches!(
        source,
        WsfVesselStatusSkipSource::DecodedNoResponse
    ));
    assert_eq!(prune, WsfVesselHistoryPruneOutcome::Failed);
    assert_eq!(snapshot.counts.skipped_refresh, 1);
    assert_eq!(*cache.calls.borrow(), [CacheCall::Clock]);
    assert_eq!(persistence.calls, [PersistenceCall::Prune(RECEIVED_AT_MS)]);

    let mut actor = WsfVesselStatusAsync::new();
    let mut cache = Cache::new(false);
    let mut persistence = Persistence::new();
    let result = expect_success(
        block_on(actor.apply_completion::<(), _, _, _>(
            status(),
            WsfVesselLocationsOutcome::<()>::Value(Some(Vec::new())),
            &mut cache,
            &mut persistence,
        )),
        "empty response refreshes",
    );
    let WsfVesselStatusAsyncResult::Refreshed {
        corrections,
        counts,
        snapshot,
        ..
    } = result
    else {
        panic!("empty array is truthy")
    };
    assert_eq!(counts, empty_counts());
    assert_eq!(corrections.receipts_attached, 0);
    assert_eq!(snapshot.counts.skipped_refresh, 1);
    assert_eq!(
        *cache.calls.borrow(),
        [
            CacheCall::Clock,
            CacheCall::LoadSchedules,
            CacheCall::LoadTerminals,
        ]
    );
    assert_eq!(persistence.calls, [PersistenceCall::Prune(RECEIVED_AT_MS)]);
    assert!(NODE_SOURCE.contains("if (!vessels)"));
}

/// Upstream unavailability remains typed while following nullish skip effects.
#[test]
fn provider_unavailability_preserves_failure_evidence() {
    let mut actor = WsfVesselStatusAsync::new();
    let mut cache = Cache::new(false);
    let mut persistence = Persistence::new();
    let result = expect_success(
        block_on(actor.apply_completion::<(), _, _, _>(
            status(),
            WsfVesselLocationsOutcome::Unavailable {
                failure: Some("upstream"),
            },
            &mut cache,
            &mut persistence,
        )),
        "source unavailability skips",
    );
    let WsfVesselStatusAsyncResult::SkippedNoResponse { source, .. } = result else {
        panic!("source unavailability is nullish")
    };
    assert!(matches!(
        source,
        WsfVesselStatusSkipSource::UpstreamUnavailable {
            failure: Some("upstream")
        }
    ));
    assert_eq!(*cache.calls.borrow(), [CacheCall::Clock]);
    assert_eq!(persistence.calls, [PersistenceCall::Prune(RECEIVED_AT_MS)]);
}

/// Complete batch defers task polling, ingests original rows, and prunes last.
#[test]
fn complete_batch_preserves_projection_barrier_snapshot_and_prune_order() {
    let mut actor = WsfVesselStatusAsync::new();
    let mut cache = Cache::new(false);
    let mut persistence = Persistence::new();
    let result = expect_success(
        block_on(actor.apply_completion::<(), _, _, _>(
            status(),
            WsfVesselLocationsOutcome::<()>::Value(Some(vec![location(9, 1), location(99, 2)])),
            &mut cache,
            &mut persistence,
        )),
        "complete batch",
    );
    let WsfVesselStatusAsyncResult::Refreshed {
        corrections,
        counts,
        departing_terminal_ids,
        snapshot,
        prune,
        ..
    } = result
    else {
        panic!("present batch refreshes")
    };
    assert_eq!(
        counts,
        WsfVesselStatusCounts {
            at_dock: 0,
            received_vessels: 2,
            skipped_vessels: 1,
            underway: 1,
            updated_vessels: 1,
        }
    );
    assert_eq!(cache.updates[0].scheduled_departure_time, 1_799_999_400.0);
    assert_eq!(corrections.receipts_attached, 1);
    assert_eq!(corrections.started_receipts, 1);
    assert_eq!(corrections.updates_started, 1);
    assert_eq!(departing_terminal_ids, [1, 2]);
    assert_eq!(snapshot.counts.stored, 1);
    assert_eq!(snapshot.counts.missing_vessel, 1);
    assert_eq!(prune, WsfVesselHistoryPruneOutcome::Completed);
    assert_eq!(
        *cache.calls.borrow(),
        [
            CacheCall::Clock,
            CacheCall::LoadSchedules,
            CacheCall::LoadTerminals,
            CacheCall::Find("9".into()),
            CacheCall::Snapshot(9),
            CacheCall::Start(7),
            CacheCall::Update(9),
            CacheCall::Save(9),
            CacheCall::Find("99".into()),
            CacheCall::CorrectionPoll(7),
            CacheCall::Metadata("9".into()),
            CacheCall::Metadata("99".into()),
        ]
    );
    assert_eq!(
        persistence.calls,
        [
            PersistenceCall::Deployment,
            PersistenceCall::Upsert("9".into()),
            PersistenceCall::Prune(RECEIVED_AT_MS),
        ]
    );
    assert!(NODE_SOURCE.contains("await Promise.all(correctedCrossingUpdates);"));
    assert!(NODE_SOURCE.contains("await ingestLeaderboardVesselStatusRefresh(vessels"));
}

/// First correction rejection keeps typed custody and prevents snapshot side effects.
#[test]
fn correction_rejection_stops_before_snapshot_and_prune() {
    let mut actor = WsfVesselStatusAsync::new();
    let mut cache = Cache::new(true);
    let mut persistence = Persistence::new();
    let error = match block_on(actor.apply_completion::<(), _, _, _>(
        status(),
        WsfVesselLocationsOutcome::<()>::Value(Some(vec![location(9, 1), location(99, 2)])),
        &mut cache,
        &mut persistence,
    )) {
        Ok(_) => panic!("correction rejection must reject refresh"),
        Err(error) => error,
    };
    let telemetry = error.telemetry();
    assert_eq!(
        telemetry.phase,
        WsfVesselStatusAsyncPhase::CorrectedDepartures
    );
    assert_eq!(telemetry.counts.received_vessels, 2);
    assert_eq!(telemetry.counts.updated_vessels, 1);
    assert!(matches!(
        error.source,
        WsfVesselStatusAsyncFailure::CorrectedDepartures(
            WsfCorrectedDepartureAsyncOutcome::Rejected { .. }
        )
    ));
    assert!(persistence.calls.is_empty());
    assert_eq!(
        cache.calls.borrow().last(),
        Some(&CacheCall::CorrectionPoll(7))
    );
    assert!(!actor.snapshots().runtime_health().ingest_healthy);
}

/// Invalid decoded shape reads the clock while local fetch failure does not.
#[test]
fn invalid_shape_and_local_failure_keep_distinct_clock_order() {
    let mut actor = WsfVesselStatusAsync::new();
    let mut cache = Cache::new(false);
    let mut persistence = Persistence::new();
    let shape = WsfJsonShapeError {
        path: "$".into(),
        expected: WsfJsonExpected::Array,
        actual: WsfJsonActual::Object,
    };
    let error = match block_on(actor.apply_completion::<(), _, _, _>(
        status(),
        WsfVesselLocationsOutcome::<()>::InvalidShape(shape),
        &mut cache,
        &mut persistence,
    )) {
        Ok(_) => panic!("truthy invalid shape must reject"),
        Err(error) => error,
    };
    assert!(matches!(
        error.source,
        WsfVesselStatusAsyncFailure::ProviderInvalidShape(_)
    ));
    assert_eq!(
        error.telemetry().phase,
        WsfVesselStatusAsyncPhase::ProviderShape
    );
    assert_eq!(*cache.calls.borrow(), [CacheCall::Clock]);
    assert!(persistence.calls.is_empty());

    let mut actor = WsfVesselStatusAsync::new();
    let mut provider = LocalFailureProvider;
    let mut cache = Cache::new(false);
    let mut persistence = Persistence::new();
    let error = match block_on(actor.update(&mut provider, &mut cache, &mut persistence)) {
        Ok(_) => panic!("local provider failure must reject"),
        Err(error) => error,
    };
    assert!(matches!(
        error.source,
        WsfVesselStatusAsyncFailure::ProviderLocal("local")
    ));
    assert_eq!(error.telemetry().phase, WsfVesselStatusAsyncPhase::Provider);
    assert!(cache.calls.borrow().is_empty());
    assert!(persistence.calls.is_empty());
}
