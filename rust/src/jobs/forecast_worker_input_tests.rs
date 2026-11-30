use super::*;
use crate::contract::{
    CancellationReason, Crossing, CrossingEstimate, ForecastConfidence, ForecastFactor,
    ForecastFactorImpact, ForecastFullRisk, ForecastRouteClass, ForecastSource, GpsDelayConfidence,
    GpsDelayDetails, GpsDelayDetailsSource, GpsDelaySignals, MapPoint, SlotTide, SlotWeather,
    ValidRange, VesselInfo,
};
use crate::jobs::forecast_live_crossing::{ForecastEstimateCapacity, LiveCrossingValue};

/// Build one full generated vessel containing every retained nested shape.
fn vessel() -> Vessel {
    Vessel {
        abbreviation: "SUQ".to_owned(),
        arriving_terminal_id: Some(14.0),
        departing_terminal_id: Some(5.0),
        beam: "83 ft".to_owned(),
        class_id: "OLY".to_owned(),
        departed_time: Some(100.0),
        departure_delta: Some(-0.0),
        scheduled_departure_time: Some(120.0),
        gps_delay: Some(GpsDelayDetails {
            confidence: GpsDelayConfidence::High,
            delay_seconds: 12.0,
            explanation: "signals".to_owned(),
            signals: GpsDelaySignals {
                dock_delay_seconds: Some(1.0),
                eta_delay_seconds: None,
                progress: 0.5,
                scheduled_arrival_time: 200.0,
                scheduled_departure_time: 100.0,
            },
            source: GpsDelayDetailsSource::Gps,
        }),
        docked_time: Some(90.0),
        estimated_arrival_time: Some(200.0),
        has_car_deck_restroom: true,
        has_elevator: true,
        has_galley: true,
        has_restroom: true,
        has_wi_fi: true,
        heading: Some(180.0),
        horsepower: 16_000.0,
        id: "22".to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: Some("ada".to_owned()),
            crossing: Some("crossing".to_owned()),
        },
        is_ada_accessible: true,
        is_at_dock: Some(false),
        length: Some("362 ft".to_owned()),
        location: Some(MapPoint {
            latitude: 47.6,
            longitude: -122.3,
        }),
        max_clearance: 15.0,
        mmsi: Some(123_456_789.0),
        name: "Suquamish".to_owned(),
        passenger_capacity: 1_500.0,
        speed: 18.0,
        tall_vehicle_capacity: 60.0,
        vessel_watch_url: "https://example.test/vessel".to_owned(),
        vehicle_capacity: 120.0,
        weight: 4_000.0,
        year_built: 2018.0,
        year_rebuilt: Some(2020.0),
    }
}

/// Borrow the complete vessel expected from a canonical schedule conversion.
fn complete_vessel(vessel: &ForecastWorkVessel) -> &Vessel {
    match vessel {
        ForecastWorkVessel::Complete(vessel) => vessel,
        ForecastWorkVessel::Partial { .. } => panic!("canonical vessel became partial"),
    }
}

/// Build one complete generated crossing before private field composition.
fn crossing() -> Crossing {
    Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: Some(-0.0),
        departure_id: "5".to_owned(),
        departure_time: 123.0,
        drive_up_capacity: 120.0,
        capacity_report_updated_at: None,
        has_drive_up: true,
        has_reservations: false,
        is_cancelled: false,
        reservable_capacity: 0.0,
        total_capacity: 120.0,
        vessel_id: None,
        vessel_name: Some(Some("Suquamish".to_owned())),
    }
}

/// Build one complete shared slot with geometry, forecast and environment inputs.
fn slot(wuid: &str, time: f64) -> Slot {
    Slot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: Some(time + 1.0),
        cancellation_reason: Some(CancellationReason::Tidal),
        crossing: Some(crossing()),
        estimate: Some(CrossingEstimate {
            confidence: Some(ForecastConfidence::High),
            drive_up_capacity: 100.0,
            factors: Some(vec![ForecastFactor {
                detail: "detail".to_owned(),
                impact: ForecastFactorImpact::Higher,
                label: "label".to_owned(),
            }]),
            full_probability: Some(0.25),
            full_risk: Some(ForecastFullRisk::Likely),
            reservable_capacity: Some(0.0),
            route_class: Some(ForecastRouteClass::Standard),
            sample_size: Some(42.0),
            source: Some(ForecastSource::Blended),
        }),
        has_passed: false,
        mate_id: "14".to_owned(),
        time,
        vessel: vessel(),
        vessel_position: Some(0.25),
        tide: Some(SlotTide {
            arrival_station_id: Some("arrive".to_owned()),
            arrival_water_level_m: Some(Some(1.2)),
            lowest_water_level_m: Some(None),
            station_id: "depart".to_owned(),
            water_level_m: Some(1.5),
        }),
        weather: Some(SlotWeather {
            cloud_cover_percent: Some(20.0),
            high_temperature_c: Some(18.0),
            precipitation_mm: Some(0.1),
            temperature_c: Some(16.0),
            wind_gust_kmh: Some(30.0),
            wind_speed_kmh: Some(15.0),
        }),
        wuid: wuid.to_owned(),
    }
}

/// Build one complete generated schedule.
fn schedule(key: &str, slots: Vec<Slot>) -> Schedule {
    Schedule {
        date: "2026-08-26".to_owned(),
        key: key.to_owned(),
        valid_range: Some(ValidRange {
            from: 100.0,
            to: 200.0,
        }),
        slots,
        terminal_id: "5".to_owned(),
        mate_id: "14".to_owned(),
        source_updated_at: Some(Some(99.0)),
    }
}

/// Build one indivisible private observation with exact raw route-ID shapes.
fn private_observation(
    arrival_id: ForecastWorkerRawRouteId,
    capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation,
    departure_id: ForecastWorkerRawRouteId,
) -> ForecastWorkerPrivateCrossingObservation {
    ForecastWorkerPrivateCrossingObservation {
        arrival_id,
        capacity_reporting_started_at,
        departure_id,
    }
}

/// Copy one borrowed native route-ID view back into an inert port observation.
fn owned_route_id(value: ForecastWorkerRouteIdRef<'_>) -> ForecastWorkerRawRouteId {
    match value {
        ForecastWorkerRouteIdRef::Int4(value) => ForecastWorkerRawRouteId::Int4(value),
        ForecastWorkerRouteIdRef::Text(value) => ForecastWorkerRawRouteId::Text(value.to_owned()),
    }
}

/// Bind one private source to every exact slot occurrence.

#[derive(Debug, Eq, PartialEq)]
struct PrivateCall {
    arrival_id: String,
    schedule_index: usize,
    schedule_key: String,
    slot_index: usize,
    slot_time_bits: u64,
    slot_wuid: String,
}

struct PrivatePort {
    calls: Vec<PrivateCall>,
    values: Vec<ForecastWorkerPrivateCrossingObservation>,
}

impl PrivatePort {
    /// Build one pure ordered private observation fixture.
    fn new(values: Vec<ForecastCapacityReportingStartedAtObservation>) -> Self {
        let values = values
            .into_iter()
            .map(
                |capacity_reporting_started_at| ForecastWorkerPrivateCrossingObservation {
                    arrival_id: ForecastWorkerRawRouteId::Text("14".to_owned()),
                    capacity_reporting_started_at,
                    departure_id: ForecastWorkerRawRouteId::Text("5".to_owned()),
                },
            )
            .collect();
        Self {
            calls: Vec::new(),
            values,
        }
    }

    /// Build exact raw route-shape observations for identity and parity cases.
    fn with_observations(values: Vec<ForecastWorkerPrivateCrossingObservation>) -> Self {
        Self {
            calls: Vec::new(),
            values,
        }
    }
}

impl ForecastWorkerPrivateCrossingPort for PrivatePort {
    /// Bind the next fixture value to the exact crossing currently being consumed.
    fn observe_private_crossing(
        &mut self,
        identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        let value = self.values[self.calls.len()].clone();
        self.calls.push(PrivateCall {
            arrival_id: identity.crossing.arrival_id.clone(),
            schedule_index: identity.schedule_index,
            schedule_key: identity.schedule_key.to_owned(),
            slot_index: identity.slot_index,
            slot_time_bits: identity.slot_time.to_bits(),
            slot_wuid: identity.slot_wuid.to_owned(),
        });
        value
    }
}

#[test]
fn complete_shape_preserves_shared_geometry_environment_and_private_crossing() {
    let mut without_crossing = slot("Wed-09-00", 124.0);
    without_crossing.crossing = None;
    let source = schedule(
        "5-14-2026-08-26",
        vec![slot("Wed-08-00", 123.0), without_crossing],
    );
    let mut private =
        PrivatePort::new(vec![ForecastCapacityReportingStartedAtObservation::Number(
            123.25,
        )]);
    let data = normalize_forecast_worker_input(vec![source], &mut private).unwrap();
    let normalized = &data.schedules()[0];
    let paired_slots = normalized.slots().collect::<Vec<_>>();
    let slot = paired_slots[0].shared();

    assert_eq!(private.calls.len(), 1);
    assert_eq!(private.calls[0].slot_index, 0);
    assert_eq!(normalized.shared().date, "2026-08-26");
    assert_eq!(
        normalized.shared().valid_range.as_ref().unwrap().from,
        100.0
    );
    assert_eq!(slot.cancellation_reason, Some(CancellationReason::Tidal));
    assert_eq!(slot.estimate.as_ref().unwrap().sample_size, Some(42.0));
    assert_eq!(
        slot.tide.as_ref().unwrap().arrival_water_level_m,
        Some(Some(1.2))
    );
    assert_eq!(slot.weather.as_ref().unwrap().wind_speed_kmh, Some(15.0));
    let vessel = complete_vessel(&slot.vessel);
    assert_eq!(slot.vessel.vehicle_capacity(), 120.0);
    assert_eq!(slot.vessel.tall_vehicle_capacity(), 60.0);
    assert_eq!(vessel.location.as_ref().unwrap().latitude, 47.6);
    assert_eq!(
        vessel
            .gps_delay
            .as_ref()
            .unwrap()
            .signals
            .scheduled_arrival_time,
        200.0
    );
    assert_eq!(
        slot.crossing.as_ref().unwrap().capacity_report_updated_at,
        Some(None)
    );
    assert_eq!(slot.crossing.as_ref().unwrap().vessel_id, Some(None));
    assert_eq!(
        paired_slots[0]
            .crossing()
            .unwrap()
            .capacity_reporting_started_at()
            .wire_value(),
        Some(123.25)
    );
    assert!(paired_slots[1].crossing().is_none());
    assert_partial_vessel_remains_partial_without_synthetic_public_fields();
}

#[test]
fn finite_filters_and_pass_through_numbers_match_source_normalizers() {
    let mut source = schedule("A", vec![slot("zero", -0.0)]);
    source.source_updated_at = Some(Some(f64::NAN));
    source.valid_range.as_mut().unwrap().from = f64::NEG_INFINITY;
    let slot = &mut source.slots[0];
    slot.arrival_time = Some(f64::INFINITY);
    slot.vessel_position = Some(f64::NAN);
    slot.crossing.as_mut().unwrap().capacity_report_updated_at = Some(Some(f64::NAN));
    slot.crossing.as_mut().unwrap().departure_time = -0.0;
    slot.vessel.arriving_terminal_id = Some(f64::INFINITY);
    slot.vessel.scheduled_departure_time = Some(f64::NAN);
    slot.vessel.year_rebuilt = Some(f64::NEG_INFINITY);
    slot.vessel.info.ada = Some(String::new());
    slot.vessel.info.crossing = Some(" ".to_owned());
    slot.vessel.departing_terminal_id = Some(f64::INFINITY);
    slot.vessel.location.as_mut().unwrap().latitude = f64::NAN;
    slot.vessel.gps_delay.as_mut().unwrap().signals.progress = f64::NAN;
    slot.vessel
        .gps_delay
        .as_mut()
        .unwrap()
        .signals
        .dock_delay_seconds = Some(f64::INFINITY);
    let mut private =
        PrivatePort::new(vec![ForecastCapacityReportingStartedAtObservation::Number(
            f64::INFINITY,
        )]);
    let data = normalize_forecast_worker_input(vec![source], &mut private).unwrap();
    let schedule = &data.schedules[0];
    let slot = &schedule.shared.slots[0];

    assert_eq!(schedule.shared.source_updated_at, None);
    assert!(
        schedule
            .shared
            .valid_range
            .as_ref()
            .unwrap()
            .from
            .is_infinite()
    );
    assert_eq!(slot.arrival_time, None);
    assert_eq!(slot.vessel_position, None);
    assert!(slot.time.is_sign_negative());
    assert!(
        slot.crossing
            .as_ref()
            .unwrap()
            .departure_time
            .is_sign_negative()
    );
    assert!(
        slot.crossing
            .as_ref()
            .unwrap()
            .capacity_report_updated_at
            .unwrap()
            .unwrap()
            .is_nan()
    );
    let vessel = complete_vessel(&slot.vessel);
    assert_eq!(vessel.arriving_terminal_id, None);
    assert_eq!(vessel.scheduled_departure_time, None);
    assert_eq!(vessel.year_rebuilt, None);
    assert_eq!(vessel.info.ada, None);
    assert_eq!(vessel.info.crossing.as_deref(), Some(" "));
    assert!(vessel.departing_terminal_id.unwrap().is_infinite());
    assert!(vessel.location.as_ref().unwrap().latitude.is_nan());
    assert!(vessel.gps_delay.as_ref().unwrap().signals.progress.is_nan());
    let private = &schedule.crossing_private_by_slot[0]
        .as_ref()
        .unwrap()
        .capacity_reporting_started_at;
    assert_eq!(private.wire_value(), None);
    assert!(private.nonfinite_source_value().unwrap().is_infinite());
}

/// Preserve missing, explicit null, and present zero or false through normalization.
#[test]
fn live_crossing_required_values_keep_their_exact_source_categories() {
    let mut source = ForecastWorkSchedule::from(schedule(
        "nullable-live-crossing",
        vec![slot("nullable-live-crossing", 100.0)],
    ));
    let crossing = source.slots[0].crossing.as_mut().expect("fixture crossing");
    crossing.drive_up_capacity = LiveCrossingValue::Missing;
    crossing.reservable_capacity = LiveCrossingValue::Null;
    crossing.total_capacity = LiveCrossingValue::Value(-0.0);
    crossing.has_drive_up = LiveCrossingValue::Missing;
    crossing.has_reservations = LiveCrossingValue::Null;
    crossing.is_cancelled = LiveCrossingValue::Value(false);
    source.slots[0].estimate_capacity = Some(ForecastEstimateCapacity {
        drive_up: LiveCrossingValue::Null,
        reservable: LiveCrossingValue::Value(-0.0),
    });
    let mut private =
        PrivatePort::new(vec![ForecastCapacityReportingStartedAtObservation::Number(
            50.0,
        )]);

    let data = normalize_forecast_work_input(vec![source], &mut private).unwrap();
    let crossing = data.schedules()[0].shared().slots[0]
        .crossing
        .as_ref()
        .expect("normalized crossing");

    assert_eq!(crossing.drive_up_capacity, LiveCrossingValue::Missing);
    assert_eq!(crossing.reservable_capacity, LiveCrossingValue::Null);
    assert_eq!(crossing.total_capacity, LiveCrossingValue::Value(-0.0));
    assert!(
        crossing
            .total_capacity
            .non_null()
            .expect("present zero")
            .is_sign_negative()
    );
    assert_eq!(crossing.has_drive_up, LiveCrossingValue::Missing);
    assert_eq!(crossing.has_reservations, LiveCrossingValue::Null);
    assert_eq!(crossing.is_cancelled, LiveCrossingValue::Value(false));
    assert_eq!(
        data.schedules()[0].shared().slots[0].estimate_capacity,
        Some(ForecastEstimateCapacity {
            drive_up: LiveCrossingValue::Null,
            reservable: LiveCrossingValue::Value(-0.0),
        })
    );
}

#[test]
fn private_capacity_categories_remain_distinct_after_required_null_normalization() {
    let source = schedule(
        "A",
        vec![
            slot("absent", 1.0),
            slot("null", 2.0),
            slot("nonfinite", 3.0),
            slot("zero", 4.0),
        ],
    );
    let mut private = PrivatePort::new(vec![
        ForecastCapacityReportingStartedAtObservation::Absent,
        ForecastCapacityReportingStartedAtObservation::Null,
        ForecastCapacityReportingStartedAtObservation::Number(f64::NAN),
        ForecastCapacityReportingStartedAtObservation::Number(-0.0),
    ]);
    let data = normalize_forecast_worker_input(vec![source], &mut private).unwrap();
    let values = &data.schedules[0].crossing_private_by_slot;

    assert!(matches!(
        values[0].as_ref().unwrap().capacity_reporting_started_at,
        ForecastWorkerCapacityReportingStartedAt::NullFromAbsent
    ));
    assert!(matches!(
        values[1].as_ref().unwrap().capacity_reporting_started_at,
        ForecastWorkerCapacityReportingStartedAt::Null
    ));
    let nonfinite = &values[2].as_ref().unwrap().capacity_reporting_started_at;
    assert!(matches!(
        nonfinite,
        ForecastWorkerCapacityReportingStartedAt::NullFromNonFinite { .. }
    ));
    assert!(nonfinite.nonfinite_source_value().unwrap().is_nan());
    let zero = &values[3].as_ref().unwrap().capacity_reporting_started_at;
    assert_eq!(zero.wire_value(), Some(-0.0));
    assert!(zero.wire_value().unwrap().is_sign_negative());
}

#[test]
fn private_port_observes_exact_duplicate_occurrences_and_skips_absent_crossing() {
    let mut no_crossing = slot("same", 100.0);
    no_crossing.crossing = None;
    let first = schedule(
        "duplicate",
        vec![slot("same", 100.0), slot("same", 100.0), no_crossing],
    );
    let mut second = schedule("duplicate", vec![slot("same", 100.0)]);
    second.date = "2026-08-27".to_owned();
    let mut private = PrivatePort::with_observations(vec![
        private_observation(
            ForecastWorkerRawRouteId::Int4(14),
            ForecastCapacityReportingStartedAtObservation::Number(1.0),
            ForecastWorkerRawRouteId::Int4(5),
        ),
        private_observation(
            ForecastWorkerRawRouteId::Text("14".to_owned()),
            ForecastCapacityReportingStartedAtObservation::Number(2.0),
            ForecastWorkerRawRouteId::Text("5".to_owned()),
        ),
        private_observation(
            ForecastWorkerRawRouteId::Int4(14),
            ForecastCapacityReportingStartedAtObservation::Number(3.0),
            ForecastWorkerRawRouteId::Int4(5),
        ),
    ]);
    let data = normalize_forecast_worker_input(vec![first, second], &mut private).unwrap();

    assert_eq!(private.calls.len(), 3);
    assert_eq!(private.calls[0].schedule_index, 0);
    assert_eq!(private.calls[0].slot_index, 0);
    assert_eq!(private.calls[1].schedule_index, 0);
    assert_eq!(private.calls[1].slot_index, 1);
    assert_eq!(private.calls[2].schedule_index, 1);
    assert_eq!(private.calls[2].slot_index, 0);
    assert_eq!(private.calls[0].schedule_key, "duplicate");
    assert_eq!(private.calls[0].slot_wuid, "same");
    assert_eq!(private.calls[0].slot_time_bits, 100.0_f64.to_bits());
    assert!(data.schedules[0].crossing_private_by_slot[2].is_none());
    let first_slots = data.schedules()[0].slots().collect::<Vec<_>>();
    let second_slots = data.schedules()[1].slots().collect::<Vec<_>>();
    assert_eq!(
        first_slots[0].crossing().unwrap().arrival_id(),
        ForecastWorkerRouteIdRef::Int4(14)
    );
    assert_eq!(first_slots[0].crossing().unwrap().shared().arrival_id, "14");
    assert_eq!(
        first_slots[1].crossing().unwrap().arrival_id(),
        ForecastWorkerRouteIdRef::Text("14")
    );
    assert_eq!(
        second_slots[0].crossing().unwrap().departure_id(),
        ForecastWorkerRouteIdRef::Int4(5)
    );
    assert_eq!(
        data.schedules[0].crossing_private_by_slot[0]
            .as_ref()
            .unwrap()
            .capacity_reporting_started_at
            .wire_value(),
        Some(1.0)
    );
    assert_eq!(
        data.schedules[0].crossing_private_by_slot[1]
            .as_ref()
            .unwrap()
            .capacity_reporting_started_at
            .wire_value(),
        Some(2.0)
    );
    assert_eq!(
        data.schedules[1].crossing_private_by_slot[0]
            .as_ref()
            .unwrap()
            .capacity_reporting_started_at
            .wire_value(),
        Some(3.0)
    );
}

#[test]
fn worker_entry_second_normalization_keeps_shared_and_private_wire_shape() {
    let first = schedule("duplicate", vec![slot("same", 100.0), slot("same", 100.0)]);
    let mut second = schedule("duplicate", vec![slot("same", 100.0)]);
    second.date = "2026-08-27".to_owned();
    second.source_updated_at = Some(None);
    let mut first_private = PrivatePort::with_observations(vec![
        private_observation(
            ForecastWorkerRawRouteId::Int4(14),
            ForecastCapacityReportingStartedAtObservation::Number(1.0),
            ForecastWorkerRawRouteId::Int4(5),
        ),
        private_observation(
            ForecastWorkerRawRouteId::Text("14".to_owned()),
            ForecastCapacityReportingStartedAtObservation::Number(2.0),
            ForecastWorkerRawRouteId::Text("5".to_owned()),
        ),
        private_observation(
            ForecastWorkerRawRouteId::Int4(14),
            ForecastCapacityReportingStartedAtObservation::Absent,
            ForecastWorkerRawRouteId::Int4(5),
        ),
    ]);
    let data = normalize_forecast_worker_input(vec![first, second], &mut first_private).unwrap();
    let shared = data
        .schedules
        .iter()
        .map(|schedule| schedule.shared.clone())
        .collect::<Vec<_>>();
    let observations = data
        .schedules()
        .iter()
        .flat_map(ForecastWorkerScheduleInput::slots)
        .filter_map(|slot| slot.crossing())
        .map(|crossing| {
            let capacity_reporting_started_at =
                match crossing.capacity_reporting_started_at().wire_value() {
                    Some(value) => ForecastCapacityReportingStartedAtObservation::Number(value),
                    None => ForecastCapacityReportingStartedAtObservation::Null,
                };
            private_observation(
                owned_route_id(crossing.arrival_id()),
                capacity_reporting_started_at,
                owned_route_id(crossing.departure_id()),
            )
        })
        .collect();
    let mut second_private = PrivatePort::with_observations(observations);
    let renormalized = normalize_forecast_work_input(shared, &mut second_private).unwrap();

    assert_eq!(
        renormalized
            .schedules
            .iter()
            .map(|schedule| &schedule.shared)
            .collect::<Vec<_>>(),
        data.schedules
            .iter()
            .map(|schedule| &schedule.shared)
            .collect::<Vec<_>>()
    );
    // the second entry pass preserves every native route shape and required wire value
    for (first, second) in data.schedules().iter().zip(renormalized.schedules()) {
        // exact paired slots prevent duplicate-looking occurrences from being rescanned by key
        for (first, second) in first.slots().zip(second.slots()) {
            let first = first.crossing();
            let second = second.crossing();
            assert_eq!(
                first
                    .as_ref()
                    .map(|value| value.capacity_reporting_started_at().wire_value()),
                second
                    .as_ref()
                    .map(|value| value.capacity_reporting_started_at().wire_value())
            );
            assert_eq!(
                first.as_ref().map(ForecastWorkerCrossingInput::arrival_id),
                second.as_ref().map(ForecastWorkerCrossingInput::arrival_id)
            );
            assert_eq!(
                first
                    .as_ref()
                    .map(ForecastWorkerCrossingInput::departure_id),
                second
                    .as_ref()
                    .map(ForecastWorkerCrossingInput::departure_id)
            );
        }
    }
    assert_eq!(
        renormalized.schedules[1].shared.source_updated_at,
        Some(None)
    );
}

/// Verify the detached path never invents the complete public vessel shape.
fn assert_partial_vessel_remains_partial_without_synthetic_public_fields() {
    let mut source =
        ForecastWorkSchedule::from(schedule("partial", vec![slot("partial-vessel", 100.0)]));
    source.slots[0].vessel = ForecastWorkVessel::Partial {
        abbreviation: "PUY".to_owned(),
        id: "19".to_owned(),
        name: "Puyallup".to_owned(),
        speed: f64::INFINITY,
        tall_vehicle_capacity: 30.0,
        vehicle_capacity: 60.0,
        vessel_watch_url: "https://example.test/partial".to_owned(),
    };
    let mut private =
        PrivatePort::new(vec![ForecastCapacityReportingStartedAtObservation::Number(
            50.0,
        )]);

    let data = normalize_forecast_work_input(vec![source], &mut private).unwrap();
    let vessel = &data.schedules()[0].shared().slots[0].vessel;

    assert_eq!(vessel.vehicle_capacity(), 60.0);
    assert_eq!(vessel.tall_vehicle_capacity(), 30.0);
    match vessel {
        ForecastWorkVessel::Partial {
            abbreviation,
            id,
            name,
            speed,
            tall_vehicle_capacity,
            vehicle_capacity,
            vessel_watch_url,
        } => {
            assert_eq!(abbreviation, "PUY");
            assert_eq!(id, "19");
            assert_eq!(name, "Puyallup");
            assert!(speed.is_infinite());
            assert_eq!(*tall_vehicle_capacity, 30.0);
            assert_eq!(*vehicle_capacity, 60.0);
            assert_eq!(vessel_watch_url, "https://example.test/partial");
        }
        ForecastWorkVessel::Complete(_) => panic!("partial vessel became complete"),
    }
}

#[test]
fn mismatched_int4_route_id_is_rejected_without_shape_conversion() {
    let source = schedule("A", vec![slot("mismatch", 100.0)]);
    let mut private = PrivatePort::with_observations(vec![private_observation(
        ForecastWorkerRawRouteId::Int4(15),
        ForecastCapacityReportingStartedAtObservation::Number(1.0),
        ForecastWorkerRawRouteId::Int4(5),
    )]);
    let error = normalize_forecast_worker_input(vec![source], &mut private).unwrap_err();

    assert_eq!(
        error,
        ForecastWorkerRouteIdMismatch {
            canonical: "14".to_owned(),
            field: ForecastWorkerRouteIdField::ArrivalId,
            observed: ForecastWorkerRawRouteId::Int4(15),
            schedule_index: 0,
            slot_index: 0,
        }
    );
    assert_eq!(private.calls.len(), 1);
}
