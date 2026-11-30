use std::rc::Rc;

use crate::contract::{Crossing, Vessel, VesselInfo};

use super::super::{
    forecast_estimate_async_custody::ForecastEstimateAsyncState,
    forecast_exact_async_custody::{ExactForecastAsyncStart, start_exact_public_forecast_async},
    forecast_live_crossing::{ForecastLiveCrossing, LiveCrossingValue},
    forecast_public_request::PublicForecastLiveSchedule,
    forecast_worker_input::{
        ForecastCapacityReportingStartedAtObservation, ForecastWorkerCrossingIdentity,
        ForecastWorkerPrivateCrossingObservation, ForecastWorkerPrivateCrossingPort,
        ForecastWorkerRawRouteId,
    },
    wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
    wsf_capacity_refresh::{
        CapacityGroupStats, WsfCapacityDeparture, WsfCapacityRefreshPhase, WsfCapacitySpace,
        WsfCapacityTerminal,
    },
    wsf_capacity_transaction::{
        CapacityCrossingMutation, CapacityCrossingState, CapacityGroupTransactionStore,
        CapacityObservation, CapacityVesselSnapshot, PreparedCapacityGroup,
        execute_capacity_group_attempt,
    },
    wsf_schedule_pair_refresh::{WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel},
};
use super::*;

const DATE: &str = "2026-06-22";
const DEPARTURE: i64 = 1_782_144_000;
const REPORTING_STARTED_AT: f64 = 1_782_140_000.0;

/// Prove one committed group mutates only the first strict-equal slot and keeps private receipt data.
#[test]
fn committed_group_uses_copy_on_write_first_match_and_retained_private_receipt() {
    let cache = WsfPublicScheduleCache::default();
    let published = cache.publish(pair_data(
        "14",
        vec![
            slot("first", DEPARTURE as f64, Some(crossing("14", 99.0))),
            slot("duplicate", DEPARTURE as f64, None),
        ],
        1.0,
    ));
    let held = published.schedule.snapshot();
    let mut port = FixturePort::new(vec![terminal(vec![14], 70.0)]);

    let first = refresh_wsf_capacity_for_schedule_cache(&cache, &mut port).unwrap();
    let WsfCapacityRefreshResult::Refreshed {
        affected_schedules,
        committed_groups,
        linked_slots,
        stats,
        terminals,
    } = first
    else {
        panic!("expected refreshed capacity result");
    };
    assert_eq!(committed_groups, 1);
    assert_eq!(linked_slots, 1);
    assert_eq!(terminals, 1);
    assert_eq!(stats.created_crossings, 1);
    assert_eq!(affected_schedules.len(), 1);
    assert!(affected_schedules[0].same_object(&published.schedule));
    let current = published.schedule.snapshot();
    assert!(!Rc::ptr_eq(&held, &current));
    assert_eq!(
        held.slots[0].crossing.as_ref().unwrap().drive_up_capacity,
        LiveCrossingValue::Value(99.0)
    );
    assert_eq!(
        current.slots[0]
            .crossing
            .as_ref()
            .unwrap()
            .drive_up_capacity,
        LiveCrossingValue::Value(70.0)
    );
    assert!(current.slots[1].crossing.is_none());
    assert_eq!(
        current.slots[0].vessel,
        WsfScheduleSlotVessel::Cached(cached_vessel())
    );
    assert_eq!(port.reporting_reads, 1);
    assert_eq!(
        port.observations[0].projected_departure_at,
        DEPARTURE as f64 + 120.0
    );
    assert_eq!(
        port.observations[0].reporting_started_at_receipt,
        Some(REPORTING_STARTED_AT)
    );

    let mut forecast_state = ForecastEstimateAsyncState::new();
    let mut external_private = PanicPrivate;
    let start = start_exact_public_forecast_async(
        &mut forecast_state,
        &published.schedule,
        &mut external_private,
    );
    let ExactForecastAsyncStart::Held(held_forecast) = start else {
        panic!("committed schedule should produce exact forecast input");
    };
    let (request, _custody) = held_forecast.split();
    let (worker, _receipt) = request.into_parts();
    let worker_schedule = &worker.schedules()[0];
    let worker_slot = worker_schedule.slots().next().unwrap();
    let worker_crossing = worker_slot.crossing().unwrap();
    assert_eq!(
        worker_crossing.capacity_reporting_started_at().wire_value(),
        Some(REPORTING_STARTED_AT)
    );

    let held_first_commit = current;
    let second = refresh_wsf_capacity_for_schedule_cache(&cache, &mut port).unwrap();
    let WsfCapacityRefreshResult::Refreshed {
        affected_schedules,
        linked_slots,
        ..
    } = second
    else {
        panic!("expected second refreshed capacity result");
    };
    assert_eq!(linked_slots, 1);
    assert_eq!(affected_schedules.len(), 1);
    assert_eq!(port.reporting_reads, 1);
    assert_eq!(port.observations.len(), 2);
    assert_eq!(
        port.observations[1].reporting_started_at_receipt,
        Some(REPORTING_STARTED_AT)
    );
    assert!(!Rc::ptr_eq(
        &held_first_commit,
        &published.schedule.snapshot()
    ));
}

/// Prove missing slots fan out, missing schedules do not and first-key order remains stable.
#[test]
fn missing_slot_and_schedule_keep_distinct_stable_fanout_order() {
    let cache = WsfPublicScheduleCache::default();
    let schedule_14 = cache.publish(pair_data(
        "14",
        vec![slot("matched", DEPARTURE as f64, None)],
        1.0,
    ));
    let schedule_16 = cache.publish(pair_data(
        "16",
        vec![slot("unmatched", DEPARTURE as f64 + 60.0, None)],
        1.0,
    ));
    let preserved_unknown = schedule_14.schedule.snapshot().slots[0].vessel.clone();
    let mut port = FixturePort::new(vec![terminal(vec![16, 99, 14, 16], 70.0)]);
    port.known_vessel = None;

    let result = refresh_wsf_capacity_for_schedule_cache(&cache, &mut port).unwrap();
    let WsfCapacityRefreshResult::Refreshed {
        affected_schedules,
        linked_slots,
        stats,
        ..
    } = result
    else {
        panic!("expected refreshed capacity result");
    };
    let keys = affected_schedules
        .iter()
        .map(|schedule| schedule.with_forecast_key(str::to_owned))
        .collect::<Vec<_>>();
    assert_eq!(keys, vec![schedule_key("16"), schedule_key("14")]);
    assert_eq!(linked_slots, 1);
    assert_eq!(stats.missing_schedule_links, 1);
    assert_eq!(affected_schedules.len(), 2);
    assert!(affected_schedules[0].same_object(&schedule_16.schedule));
    assert!(affected_schedules[1].same_object(&schedule_14.schedule));
    assert_eq!(
        schedule_14.schedule.snapshot().slots[0].vessel,
        preserved_unknown
    );
    assert!(schedule_16.schedule.snapshot().slots[0].crossing.is_none());
}

/// Prove a provider replacement invalidates an old same-time target without losing fanout counts.
#[test]
fn stale_same_time_target_is_noop_but_remains_affected_and_linked() {
    let cache = WsfPublicScheduleCache::default();
    let original = cache.publish(pair_data(
        "14",
        vec![
            slot("old-first", DEPARTURE as f64, Some(crossing("14", 99.0))),
            slot(
                "old-duplicate",
                DEPARTURE as f64,
                Some(crossing("14", 98.0)),
            ),
        ],
        1.0,
    ));
    let mut port = FixturePort::new(vec![terminal(vec![14], 70.0)]);
    port.replacement = Some((
        &cache,
        pair_data(
            "14",
            vec![
                slot("new-first", DEPARTURE as f64, Some(crossing("14", 87.0))),
                slot(
                    "new-duplicate",
                    DEPARTURE as f64,
                    Some(crossing("14", 86.0)),
                ),
            ],
            2.0,
        ),
    ));

    let result = refresh_wsf_capacity_for_schedule_cache(&cache, &mut port).unwrap();
    let WsfCapacityRefreshResult::Refreshed {
        affected_schedules,
        linked_slots,
        ..
    } = result
    else {
        panic!("expected refreshed capacity result");
    };
    let current = original.schedule.snapshot();
    assert_eq!(linked_slots, 1);
    assert_eq!(affected_schedules.len(), 1);
    assert!(affected_schedules[0].same_object(&original.schedule));
    assert_eq!(current.slots[0].wuid, "new-first");
    assert_eq!(
        current.slots[0]
            .crossing
            .as_ref()
            .unwrap()
            .drive_up_capacity,
        LiveCrossingValue::Value(87.0)
    );
    assert_eq!(
        current.slots[1]
            .crossing
            .as_ref()
            .unwrap()
            .drive_up_capacity,
        LiveCrossingValue::Value(86.0)
    );
}

/// Prove transaction failure cannot publish a crossing or a replacement vessel.
#[test]
fn transaction_failure_leaves_publication_untouched() {
    let cache = WsfPublicScheduleCache::default();
    let published = cache.publish(pair_data(
        "14",
        vec![slot("only", DEPARTURE as f64, Some(crossing("14", 99.0)))],
        1.0,
    ));
    let held = published.schedule.snapshot();
    let mut port = FixturePort::new(vec![terminal(vec![14], 70.0)]);
    port.fail_commit = true;

    let error = match refresh_wsf_capacity_for_schedule_cache(&cache, &mut port) {
        Ok(_) => panic!("expected rejected fixture commit"),
        Err(error) => error,
    };
    assert_eq!(
        error.phase,
        WsfCapacityRefreshPhase::ExecuteGroupTransaction
    );
    assert_eq!(error.committed_groups, 0);
    assert_eq!(error.stats, CapacityGroupStats::default());
    assert!(Rc::ptr_eq(&held, &published.schedule.snapshot()));
    assert!(port.observations.is_empty());
}

/// Prove service-date authority failure is not recast as a missing schedule transaction.
#[test]
fn service_date_failure_aborts_before_commit_or_missing_schedule_stats() {
    let cache = WsfPublicScheduleCache::default();
    let published = cache.publish(pair_data(
        "14",
        vec![slot("only", DEPARTURE as f64, None)],
        1.0,
    ));
    let held = published.schedule.snapshot();
    let mut port = FixturePort::new(vec![terminal(vec![14], 70.0)]);
    port.fail_service_date = true;

    let error = match refresh_wsf_capacity_for_schedule_cache(&cache, &mut port) {
        Ok(_) => panic!("expected rejected service-date projection"),
        Err(error) => error,
    };
    assert_eq!(
        error.phase,
        WsfCapacityRefreshPhase::ExecuteGroupTransaction
    );
    assert!(matches!(
        error.source,
        WsfCapacityScheduleCacheError::ResolveServiceDate(FixtureError::ServiceDate)
    ));
    assert_eq!(error.stats.missing_schedule_links, 0);
    assert_eq!(port.commit_attempts, 0);
    assert!(Rc::ptr_eq(&held, &published.schedule.snapshot()));
}

/// Prove nullable rows and missing live fields remain distinct while route IDs stay strict.
#[test]
fn committed_row_preserves_null_and_missing_capacity_with_strict_private_routes() {
    let private = private_observation(Some(REPORTING_STARTED_AT), "5", "14");
    let mut row = historical_crossing("14", None);
    let committed =
        WsfCommittedCapacityCrossing::from_decoded_row(row.clone(), private.clone()).unwrap();
    assert_eq!(
        committed.0.public().drive_up_capacity,
        LiveCrossingValue::Null
    );
    row.drive_up_capacity = Some(0.0);

    let mut mismatched = private.clone();
    mismatched.arrival_id = ForecastWorkerRawRouteId::Text("014".to_owned());
    assert!(matches!(
        WsfCommittedCapacityCrossing::from_decoded_row(row.clone(), mismatched),
        Err(WsfCapacityCrossingRowError::PrivateArrivalMismatch)
    ));
    let mut mismatched = private.clone();
    mismatched.departure_id = ForecastWorkerRawRouteId::Int4(6);
    assert!(matches!(
        WsfCommittedCapacityCrossing::from_decoded_row(row.clone(), mismatched),
        Err(WsfCapacityCrossingRowError::PrivateDepartureMismatch)
    ));

    let mut private = private;
    private.arrival_id = ForecastWorkerRawRouteId::Int4(14);
    let committed = WsfCommittedCapacityCrossing::from_decoded_row(row, private.clone()).unwrap();
    assert_eq!(
        committed.0.public().drive_up_capacity,
        LiveCrossingValue::Value(0.0)
    );
    assert_eq!(committed.0.private(), &private);

    let mut live = committed.0.public().clone();
    live.drive_up_capacity = LiveCrossingValue::Missing;
    let committed = WsfCommittedCapacityCrossing::from_live(live, private).unwrap();
    assert_eq!(
        committed.0.public().drive_up_capacity,
        LiveCrossingValue::Missing
    );
}

struct FixturePort<'a> {
    commit_attempts: usize,
    fail_commit: bool,
    fail_service_date: bool,
    known_vessel: Option<Vessel>,
    observations: Vec<CapacityObservation>,
    projected_reads: usize,
    provider: Vec<WsfCapacityTerminal>,
    replacement: Option<(
        &'a WsfPublicScheduleCache,
        WsfSchedulePairData<Crossing, Vessel>,
    )>,
    reporting_reads: usize,
    uuid: usize,
}

impl<'a> FixturePort<'a> {
    /// Construct one deterministic provider and committed transaction fixture.
    fn new(provider: Vec<WsfCapacityTerminal>) -> Self {
        Self {
            commit_attempts: 0,
            fail_commit: false,
            fail_service_date: false,
            known_vessel: Some(cached_vessel()),
            observations: Vec::new(),
            projected_reads: 0,
            provider,
            replacement: None,
            reporting_reads: 0,
            uuid: 0,
        }
    }
}

impl WsfCapacityScheduleCachePort for FixturePort<'_> {
    type Crossing = FixtureCrossing;

    /// Return only the in-memory provider fixture.
    fn fetch_capacity(&mut self) -> Result<Option<Vec<WsfCapacityTerminal>>, Self::Error> {
        Ok(Some(self.provider.clone()))
    }

    /// Return one stable receipt clock in milliseconds.
    fn now_ms(&mut self) -> i64 {
        (DEPARTURE + 1_000) * 1_000
    }

    /// Allocate deterministic poll and allocation identities.
    fn next_uuid(&mut self) -> String {
        self.uuid += 1;
        format!("fixture-{}", self.uuid)
    }

    /// Resolve only the explicitly installed vessel fixture.
    fn find_vessel(&mut self, provider_vessel_id: &str) -> Option<Vessel> {
        (provider_vessel_id == "18")
            .then(|| self.known_vessel.clone())
            .flatten()
    }

    /// Resolve the fixture provider timestamp to its exact integer epoch.
    fn parse_departure_time(&mut self, departure: &str) -> i64 {
        assert_eq!(departure, "/Date(fixture)/");
        DEPARTURE
    }

    /// Count reads of original crossing-private reporting state.
    fn reporting_started_at(&mut self, crossing: &ForecastLiveCrossing) -> Option<f64> {
        assert_eq!(crossing.departure_time, DEPARTURE as f64);
        self.reporting_reads += 1;
        Some(REPORTING_STARTED_AT)
    }

    /// Execute the real transaction attempt and expose results only after fixture commit.
    fn commit_capacity_group(
        &mut self,
        prepared: &PreparedCapacityGroup<WsfCapacityScheduleTarget>,
        vessel: Option<&CapacityVesselSnapshot>,
    ) -> Result<CapacityGroupCommit<WsfCapacityScheduleTarget, Self::Crossing>, Self::Error> {
        self.commit_attempts += 1;
        // a rejected commit never executes or publishes transaction output
        if self.fail_commit {
            return Err(FixtureError::Commit);
        }
        // a full provider publication between receipt and commit invalidates captured slots
        if let Some((cache, replacement)) = self.replacement.take() {
            cache.publish(replacement);
        }
        let mut store = FixtureStore::default();
        let result = execute_capacity_group_attempt(prepared, vessel, &mut store)
            .map_err(|_| FixtureError::Transaction);
        self.observations.extend(store.observations);
        result
    }

    /// Keep the inert fixture free of predecessor repairs.
    fn publish_repaired_crossing(
        &mut self,
        _crossing: &mut Self::Crossing,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Borrow the public and private values admitted from the same fixture row.
    fn committed_crossing<'a>(
        &self,
        crossing: &'a Self::Crossing,
    ) -> &'a WsfCommittedCapacityCrossing {
        &crossing.committed
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FixtureError {
    Commit,
    ServiceDate,
    Transaction,
}

impl WsfCapacityProjectedTimingClock for FixturePort<'_> {
    type Error = FixtureError;
    type PacificServiceDate = String;

    /// Return a stable clock after the fixture's observed departure.
    fn local_now_seconds(&mut self) -> f64 {
        self.projected_reads += 1;
        DEPARTURE as f64 + 1_000.0
    }

    /// Resolve every admitted fixture instant to its reviewed service date.
    fn pacific_service_date(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        assert!(epoch_seconds.is_finite());
        // an authority failure must abort rather than become a cache miss
        if self.fail_service_date {
            return Err(FixtureError::ServiceDate);
        }
        Ok(DATE.to_owned())
    }
}

struct PanicPrivate;

impl ForecastWorkerPrivateCrossingPort for PanicPrivate {
    /// Reject any fresh lookup because the committed cache must own this observation.
    fn observe_private_crossing(
        &mut self,
        _identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        panic!("committed cache unexpectedly requested external private crossing data")
    }
}

struct FixtureCrossing {
    committed: WsfCommittedCapacityCrossing,
    state: CapacityCrossingState,
}

#[derive(Default)]
struct FixtureStore {
    observations: Vec<CapacityObservation>,
}

impl CapacityGroupTransactionStore for FixtureStore {
    type Crossing = FixtureCrossing;
    type Error = &'static str;
    type Schedule = WsfCapacityScheduleTarget;

    /// Retain immutable direct evidence in the fixture transaction.
    fn insert_observations(
        &mut self,
        observations: &[CapacityObservation],
    ) -> Result<(), Self::Error> {
        self.observations.extend_from_slice(observations);
        Ok(())
    }

    /// Materialize one committed row without nullable substitutions.
    fn find_or_create_crossing(
        &mut self,
        mutation: &CapacityCrossingMutation,
    ) -> Result<(Self::Crossing, bool), Self::Error> {
        Ok((fixture_crossing(mutation)?, true))
    }

    /// Return the transaction-local state paired with the committed row.
    fn crossing_state(&mut self, crossing: &Self::Crossing) -> CapacityCrossingState {
        crossing.state.clone()
    }

    /// Replace an existing row from the complete mutation without defaulting nulls.
    fn update_crossing(
        &mut self,
        crossing: &mut Self::Crossing,
        mutation: &CapacityCrossingMutation,
    ) -> Result<(), Self::Error> {
        *crossing = fixture_crossing(mutation)?;
        Ok(())
    }

    /// Keep predecessor lookup inert for cache-publication integration coverage.
    fn previous_crossing(
        &mut self,
        _departure_id: &str,
        _arrival_id: &str,
        _departure_time: i64,
    ) -> Result<Option<Self::Crossing>, Self::Error> {
        Ok(None)
    }

    /// Reject impossible predecessor mutation in the inert fixture.
    fn mark_previous_crossing_full(
        &mut self,
        _crossing: &Self::Crossing,
    ) -> Result<(), Self::Error> {
        Err("unexpected predecessor repair")
    }
}

/// Build one canonical committed crossing from the exact transaction mutation.
fn fixture_crossing(mutation: &CapacityCrossingMutation) -> Result<FixtureCrossing, &'static str> {
    let private = private_observation(
        mutation.capacity_reporting_started_at,
        &mutation.departure_id,
        &mutation.arrival_id,
    );
    let row = PublicHistoricalCrossing {
        arrival_id: mutation.arrival_id.clone(),
        departure_delta: mutation.departure_delta,
        departure_id: mutation.departure_id.clone(),
        departure_time: mutation.departure_time as f64,
        drive_up_capacity: mutation.drive_up_capacity,
        capacity_report_updated_at: Some(Some(mutation.capacity_report_updated_at as f64)),
        has_drive_up: Some(mutation.has_drive_up),
        has_reservations: Some(mutation.has_reservations),
        is_cancelled: Some(mutation.is_cancelled),
        reservable_capacity: mutation.reservable_capacity,
        total_capacity: Some(mutation.total_capacity),
        vessel_id: Some(mutation.vessel_id.clone()),
        vessel_name: Some(mutation.vessel_name.clone()),
    };
    let committed = WsfCommittedCapacityCrossing::from_decoded_row(row, private)
        .map_err(|_| "fixture row route identity mismatch")?;
    Ok(FixtureCrossing {
        state: CapacityCrossingState {
            arrival_id: mutation.arrival_id.clone(),
            capacity_reporting_started_at: mutation.capacity_reporting_started_at,
            departure_delta: mutation.departure_delta,
            departure_id: mutation.departure_id.clone(),
            departure_time: mutation.departure_time,
            has_drive_up: mutation.has_drive_up,
            has_passed: false,
            has_reservations: mutation.has_reservations,
            is_cancelled: mutation.is_cancelled,
            is_empty: false,
            is_full: false,
            total_capacity: mutation.total_capacity,
            vessel_id: mutation.vessel_id.clone(),
        },
        committed,
    })
}

/// Build one private row observation with exact route text and nullable timing.
fn private_observation(
    started_at: Option<f64>,
    departure_id: &str,
    arrival_id: &str,
) -> ForecastWorkerPrivateCrossingObservation {
    ForecastWorkerPrivateCrossingObservation {
        arrival_id: ForecastWorkerRawRouteId::Text(arrival_id.to_owned()),
        capacity_reporting_started_at: started_at.map_or(
            ForecastCapacityReportingStartedAtObservation::Null,
            ForecastCapacityReportingStartedAtObservation::Number,
        ),
        departure_id: ForecastWorkerRawRouteId::Text(departure_id.to_owned()),
    }
}

/// Build one concrete terminal capacity response.
fn terminal(arrivals: Vec<i64>, drive_up_spaces: f64) -> WsfCapacityTerminal {
    WsfCapacityTerminal {
        terminal_id: 5,
        departures: vec![WsfCapacityDeparture {
            departure: "/Date(fixture)/".to_owned(),
            is_cancelled: false,
            spaces: vec![WsfCapacitySpace {
                arrival_terminal_ids: arrivals,
                display_drive_up_space: true,
                display_reservable_space: true,
                drive_up_space_count: Some(drive_up_spaces),
                max_space_count: 120.0,
                reservable_space_count: Some(10.0),
            }],
            vessel_id: 18,
        }],
    }
}

/// Build one directed publication for a fixture arrival.
fn pair_data(
    arrival_id: &str,
    slots: Vec<WsfSchedulePairSlot<Crossing, Vessel>>,
    source_updated_at: f64,
) -> WsfSchedulePairData<Crossing, Vessel> {
    WsfSchedulePairData {
        date: DATE.to_owned(),
        forecast_source_updated_at: None,
        key: schedule_key(arrival_id),
        mate_id: arrival_id.to_owned(),
        slots,
        source_updated_at,
        terminal_id: "5".to_owned(),
        valid_range: None,
    }
}

/// Build one vehicle slot with a deliberately partial provider vessel.
fn slot(
    wuid: &str,
    time: f64,
    crossing: Option<Crossing>,
) -> WsfSchedulePairSlot<Crossing, Vessel> {
    WsfSchedulePairSlot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: Some(time + 1_800.0),
        cancellation_reason: None,
        crossing,
        has_passed: true,
        mate_id: "14".to_owned(),
        time,
        vessel: WsfScheduleSlotVessel::Fallback {
            abbreviation: "Unknown".to_owned(),
            id: "fixture".to_owned(),
            name: "Fixture vessel".to_owned(),
            speed: 0.0,
            tall_vehicle_capacity: 0.0,
            vehicle_capacity: 0.0,
            vessel_watch_url: String::new(),
        },
        vessel_position: None,
        wuid: wuid.to_owned(),
    }
}

/// Build one pre-capacity public crossing.
fn crossing(arrival_id: &str, drive_up_capacity: f64) -> Crossing {
    Crossing {
        arrival_id: arrival_id.to_owned(),
        departure_delta: Some(120.0),
        departure_id: "5".to_owned(),
        departure_time: DEPARTURE as f64,
        drive_up_capacity,
        capacity_report_updated_at: Some(Some(DEPARTURE as f64 - 30.0)),
        has_drive_up: true,
        has_reservations: true,
        is_cancelled: false,
        reservable_capacity: 10.0,
        total_capacity: 120.0,
        vessel_id: Some(Some("18".to_owned())),
        vessel_name: Some(Some("Old vessel".to_owned())),
    }
}

/// Build one decoded row while preserving an explicitly nullable drive-up value.
fn historical_crossing(
    arrival_id: &str,
    drive_up_capacity: Option<f64>,
) -> PublicHistoricalCrossing {
    PublicHistoricalCrossing {
        arrival_id: arrival_id.to_owned(),
        departure_delta: None,
        departure_id: "5".to_owned(),
        departure_time: DEPARTURE as f64,
        drive_up_capacity,
        capacity_report_updated_at: Some(Some(DEPARTURE as f64)),
        has_drive_up: Some(true),
        has_reservations: Some(true),
        is_cancelled: Some(false),
        reservable_capacity: Some(10.0),
        total_capacity: Some(120.0),
        vessel_id: Some(Some("18".to_owned())),
        vessel_name: Some(Some("Tokitae".to_owned())),
    }
}

/// Build one cache key in the production directed schedule format.
fn schedule_key(arrival_id: &str) -> String {
    format!("5-{arrival_id}-{DATE}")
}

/// Build one complete vessel with transaction timing aligned to the fixture departure.
fn cached_vessel() -> Vessel {
    Vessel {
        abbreviation: "TOK".to_owned(),
        arriving_terminal_id: Some(14.0),
        departing_terminal_id: Some(5.0),
        beam: "78 feet".to_owned(),
        class_id: "144".to_owned(),
        departed_time: Some(DEPARTURE as f64 + 60.0),
        departure_delta: Some(60.0),
        scheduled_departure_time: Some(DEPARTURE as f64),
        gps_delay: None,
        docked_time: Some(DEPARTURE as f64 - 300.0),
        estimated_arrival_time: Some(DEPARTURE as f64 + 1_800.0),
        has_car_deck_restroom: true,
        has_elevator: true,
        has_galley: false,
        has_restroom: true,
        has_wi_fi: false,
        heading: Some(270.0),
        horsepower: 16_000.0,
        id: "18".to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: Some("accessible".to_owned()),
            crossing: Some("route notes".to_owned()),
        },
        is_ada_accessible: true,
        is_at_dock: Some(false),
        length: Some("460 feet".to_owned()),
        location: None,
        max_clearance: 15.5,
        mmsi: Some(366_772_750.0),
        name: "Tokitae".to_owned(),
        passenger_capacity: 1_500.0,
        speed: 17.0,
        tall_vehicle_capacity: 40.0,
        vessel_watch_url: "https://example.test/vessels/18".to_owned(),
        vehicle_capacity: 144.0,
        weight: 4_320.0,
        year_built: 2014.0,
        year_rebuilt: None,
    }
}
