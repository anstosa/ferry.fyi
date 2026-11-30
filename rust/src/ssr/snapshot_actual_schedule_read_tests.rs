use std::rc::Rc;

use crate::{
    api::public_schedule_service::{PublicSchedulePayload, PublicScheduleServiceResult},
    contract::{
        CrossingEstimate, ForecastConfidence as ContractConfidence, ForecastFactor,
        ForecastFactorImpact as ContractImpact, ForecastFullRisk as ContractRisk,
        ForecastRouteClass as ContractRouteClass, ForecastSource as ContractSource, SlotTide,
        SlotWeather, ValidRange, Vessel, VesselInfo,
    },
    jobs::{
        forecast_live_crossing::{ForecastLiveCrossing, LiveCrossingValue},
        public_schedule_historical_read::{
            PublicHistoricalCrossing, PublicHistoricalSchedule, PublicHistoricalSlot,
            PublicHistoricalVessel, PublicUnknownHistoricalVessel,
        },
        wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
        wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
    },
};

use super::super::snapshot_schedule_projection::{
    project_schedule_response, projected_schedule_response_json,
};
use super::*;

const TIMESTAMP: f64 = 1_800_000_100.25;

/// Construct a complete vessel with private fields distinguishable from the SSR allow-list.
fn vessel() -> Vessel {
    Vessel {
        abbreviation: "TOK".to_owned(),
        arriving_terminal_id: Some(11.0),
        departing_terminal_id: Some(17.0),
        beam: "private beam".to_owned(),
        class_id: "private class".to_owned(),
        departed_time: Some(100.0),
        departure_delta: Some(-30.0),
        scheduled_departure_time: Some(1_800_000_200.0),
        gps_delay: None,
        docked_time: Some(90.0),
        estimated_arrival_time: Some(200.0),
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
            ada: Some("private ADA".to_owned()),
            crossing: Some("private crossing".to_owned()),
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
        vessel_watch_url: "https://ferry.fyi/vessels/18".to_owned(),
        vehicle_capacity: 144.0,
        weight: 4_320.0,
        year_built: 2014.0,
        year_rebuilt: None,
    }
}

/// Construct one complete live crossing with explicit nullable identity and freshness.
fn live_crossing() -> ForecastLiveCrossing {
    ForecastLiveCrossing {
        arrival_id: "11".to_owned(),
        departure_delta: None,
        departure_id: "17".to_owned(),
        departure_time: 1_800_000_000.0,
        drive_up_capacity: LiveCrossingValue::Value(100.0),
        capacity_report_updated_at: Some(None),
        has_drive_up: LiveCrossingValue::Value(true),
        has_reservations: LiveCrossingValue::Value(false),
        is_cancelled: LiveCrossingValue::Value(false),
        reservable_capacity: LiveCrossingValue::Null,
        total_capacity: LiveCrossingValue::Value(144.0),
        vessel_id: Some(Some("18".to_owned())),
        vessel_name: Some(None),
    }
}

/// Construct one forecast carrying every nested public family.
fn estimate() -> CrossingEstimate {
    CrossingEstimate {
        confidence: Some(ContractConfidence::High),
        drive_up_capacity: 100.0,
        factors: Some(vec![ForecastFactor {
            detail: "Heavy demand".to_owned(),
            impact: ContractImpact::Higher,
            label: "Demand".to_owned(),
        }]),
        full_probability: Some(0.75),
        full_risk: Some(ContractRisk::Likely),
        reservable_capacity: Some(20.0),
        route_class: Some(ContractRouteClass::Standard),
        sample_size: Some(42.0),
        source: Some(ContractSource::Blended),
    }
}

/// Construct the exact live record returned by the passive cache hit.
fn live_record(crossing: ForecastLiveCrossing) -> WsfPublicScheduleRecord {
    WsfPublicScheduleRecord {
        date: "2027-01-15".to_owned(),
        key: "17-11-2027-01-15".to_owned(),
        mate_id: "11".to_owned(),
        terminal_id: "17".to_owned(),
        slots: vec![WsfPublicScheduleSlot {
            allows_passengers: true,
            allows_vehicles: true,
            arrival_time: Some(1_800_000_900.0),
            cancellation_reason: None,
            crossing: Some(crossing),
            estimate: Some(estimate()),
            estimate_capacity: None,
            has_passed: false,
            mate_id: "11".to_owned(),
            time: 1_800_000_000.0,
            vessel: WsfScheduleSlotVessel::Cached(vessel()),
            vessel_position: Some(1.0),
            tide: Some(SlotTide {
                arrival_station_id: Some("9447130".to_owned()),
                arrival_water_level_m: Some(None),
                lowest_water_level_m: Some(Some(-0.5)),
                station_id: "9447130".to_owned(),
                water_level_m: Some(1.25),
            }),
            weather: Some(SlotWeather {
                cloud_cover_percent: Some(80.0),
                high_temperature_c: None,
                precipitation_mm: Some(2.5),
                temperature_c: Some(9.0),
                wind_gust_kmh: None,
                wind_speed_kmh: Some(20.0),
            }),
            wuid: "Fri-12-00".to_owned(),
        }],
        source_updated_at: Some(None),
        forecast_source_updated_at: Some(Some(1_800_000_050.0)),
        valid_range: Some(ValidRange { from: 1.0, to: 2.0 }),
    }
}

/// Construct one historical result with the actual crossing-derived unknown capacity.
fn historical_schedule(total_capacity: Option<f64>) -> PublicHistoricalSchedule {
    PublicHistoricalSchedule {
        date: "2020-01-15".to_owned(),
        key: "17-11-2020-01-15".to_owned(),
        mate_id: "11".to_owned(),
        slots: vec![PublicHistoricalSlot {
            allows_passengers: true,
            allows_vehicles: true,
            crossing: PublicHistoricalCrossing {
                arrival_id: "11".to_owned(),
                departure_delta: None,
                departure_id: "17".to_owned(),
                departure_time: 1_579_089_600.0,
                drive_up_capacity: Some(80.0),
                capacity_report_updated_at: Some(Some(1_579_089_000.0)),
                has_drive_up: Some(true),
                has_reservations: Some(false),
                is_cancelled: Some(false),
                reservable_capacity: None,
                total_capacity,
                vessel_id: Some(None),
                vessel_name: None,
            },
            has_passed: true,
            mate_id: "11".to_owned(),
            time: 1_579_089_600.0,
            vessel: PublicHistoricalVessel::Unknown(PublicUnknownHistoricalVessel {
                abbreviation: "Unknown".to_owned(),
                id: "historical".to_owned(),
                name: "Unknown vessel".to_owned(),
                speed: 0.0,
                tall_vehicle_capacity: 0.0,
                vehicle_capacity: total_capacity,
                vessel_watch_url: String::new(),
            }),
            wuid: "Wed-12-00".to_owned(),
        }],
        terminal_id: "17".to_owned(),
        valid_range: None,
    }
}

/// Convert one available projection to its exact public JSON bytes.
fn projected_json(
    result: &PublicScheduleServiceResult<Rc<WsfPublicScheduleRecord>>,
) -> Result<String, ActualScheduleProjectionGap> {
    with_actual_schedule_projection(result, |read| match read {
        ActualScheduleProjectionRead::Available(input) => input.map(|input| {
            let projected = project_schedule_response(input).expect("schedule projection");
            String::from_utf8(projected_schedule_response_json(&projected).expect("schedule JSON"))
                .expect("UTF-8")
        }),
        ActualScheduleProjectionRead::NotFound
        | ActualScheduleProjectionRead::Refreshing
        | ActualScheduleProjectionRead::Warming => panic!("expected available result"),
    })
}

/// Live projection borrows the retained publication and excludes complete private vessel fields.
#[test]
fn projects_live_schedule_with_forecast_nullish_and_privacy_fields() {
    let result = PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Live(Rc::new(live_record(live_crossing()))),
        timestamp: TIMESTAMP,
    };
    let json = projected_json(&result).expect("live projection");
    assert!(json.contains(r#""sourceUpdatedAt":null"#));
    assert!(json.contains(r#""confidence":"high""#));
    assert!(!json.contains("capacityReportUpdatedAt"));
    assert!(json.contains(r#""vesselName":null"#));
    assert!(!json.contains("private"));
    assert!(!json.contains("forecastSourceUpdatedAt"));
}

/// Empty live arrival-station identity remains omitted after both public projections.
#[test]
fn omits_empty_first_stage_arrival_station_id() {
    let mut record = live_record(live_crossing());
    record.slots[0]
        .tide
        .as_mut()
        .expect("live tide")
        .arrival_station_id = Some(String::new());
    let result = PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Live(Rc::new(record)),
        timestamp: TIMESTAMP,
    };
    let json = projected_json(&result).expect("empty station projection");
    assert!(!json.contains("arrivalStationId"));
    assert!(json.contains(r#""stationId":"9447130""#));
}

/// The partial live vessel and complete historical vessel use the same final allow-list.
#[test]
fn projects_live_fallback_and_historical_cached_vessels() {
    let mut live = live_record(live_crossing());
    live.slots[0].vessel = WsfScheduleSlotVessel::Fallback {
        abbreviation: "WAL".to_owned(),
        id: "999".to_owned(),
        name: "Fallback vessel".to_owned(),
        speed: 12.0,
        tall_vehicle_capacity: 7.0,
        vehicle_capacity: 88.0,
        vessel_watch_url: "https://ferry.fyi/vessels/999".to_owned(),
    };
    let result = PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Live(Rc::new(live)),
        timestamp: TIMESTAMP,
    };
    let json = projected_json(&result).expect("fallback live vessel");
    assert!(json.contains(r#""name":"Fallback vessel""#));
    assert!(!json.contains("scheduledDepartureTime"));

    let mut historical = historical_schedule(Some(120.0));
    historical.slots[0].vessel = PublicHistoricalVessel::Cached(Box::new(vessel()));
    let result = PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Historical(historical),
        timestamp: TIMESTAMP,
    };
    let json = projected_json(&result).expect("cached historical vessel");
    assert!(json.contains(r#""name":"Tokitae""#));
    assert!(json.contains(r#""scheduledDepartureTime":1800000200"#));
    assert!(!json.contains("private"));
}

/// Historical projection retains source order and omits unavailable source freshness.
#[test]
fn projects_historical_schedule_without_fabricating_freshness() {
    let result = PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Historical(historical_schedule(Some(120.0))),
        timestamp: TIMESTAMP,
    };
    let json = projected_json(&result).expect("historical projection");
    assert!(json.contains(r#""id":"historical""#));
    assert!(json.contains(r#""vehicleCapacity":120"#));
    assert!(!json.contains("sourceUpdatedAt"));
}

/// Both actual payload families retain their already established slot order.
#[test]
fn preserves_live_and_historical_slot_order() {
    let mut live = live_record(live_crossing());
    let mut second_live = live.slots[0].clone();
    second_live.time += 3_600.0;
    second_live.wuid = "Fri-13-00".to_owned();
    live.slots.push(second_live);
    let result = PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Live(Rc::new(live)),
        timestamp: TIMESTAMP,
    };
    let json = projected_json(&result).expect("ordered live projection");
    let first = json.find("Fri-12-00").expect("first live slot");
    let second = json.find("Fri-13-00").expect("second live slot");
    assert!(first < second);

    let mut historical = historical_schedule(Some(120.0));
    let mut second_historical = historical.slots[0].clone();
    second_historical.time += 3_600.0;
    second_historical.wuid = "Wed-13-00".to_owned();
    historical.slots.push(second_historical);
    let result = PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Historical(historical),
        timestamp: TIMESTAMP,
    };
    let json = projected_json(&result).expect("ordered historical projection");
    let first = json.find("Wed-12-00").expect("first historical slot");
    let second = json.find("Wed-13-00").expect("second historical slot");
    assert!(first < second);
}

/// Passive non-value outcomes do not manufacture a schedule payload.
#[test]
fn preserves_all_passive_nonvalue_outcomes() {
    let cases = [
        (
            PublicScheduleServiceResult::NotFound,
            ActualScheduleProjectionRead::NotFound,
        ),
        (
            PublicScheduleServiceResult::Refreshing,
            ActualScheduleProjectionRead::Refreshing,
        ),
        (
            PublicScheduleServiceResult::Warming,
            ActualScheduleProjectionRead::Warming,
        ),
    ];
    // each status crosses the adapter without reading or allocating a payload
    for (result, expected) in cases {
        with_actual_schedule_projection(&result, |actual| assert_eq!(actual, expected));
    }
}

/// Missing live required fields retain source presence and exact slot identity.
#[test]
fn rejects_unrepresentable_live_crossing_without_defaults() {
    let mut crossing = live_crossing();
    crossing.has_drive_up = LiveCrossingValue::Missing;
    let result = PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Live(Rc::new(live_record(crossing))),
        timestamp: TIMESTAMP,
    };
    assert_eq!(
        projected_json(&result),
        Err(ActualScheduleProjectionGap {
            field: ActualScheduleRequiredField::CrossingHasDriveUp,
            slot_index: 0,
            state: ActualScheduleRequiredState::Missing,
        })
    );
}

/// Historical SQL NULL remains an integrity gap before the derived fallback vessel.
#[test]
fn rejects_unrepresentable_historical_nulls_without_defaults() {
    let result = PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Historical(historical_schedule(None)),
        timestamp: TIMESTAMP,
    };
    assert_eq!(
        projected_json(&result),
        Err(ActualScheduleProjectionGap {
            field: ActualScheduleRequiredField::CrossingTotalCapacity,
            slot_index: 0,
            state: ActualScheduleRequiredState::Null,
        })
    );
}

/// Emit exact held adapter results for the actual TypeScript oracle.
#[test]
fn actual_typescript_protocol_trace() {
    println!("\nactual SSR schedule oracle begin");
    let mut empty_station = live_record(live_crossing());
    empty_station.slots[0]
        .tide
        .as_mut()
        .expect("live tide")
        .arrival_station_id = Some(String::new());
    let mut fallback = live_record(live_crossing());
    fallback.slots[0].vessel = WsfScheduleSlotVessel::Fallback {
        abbreviation: "WAL".to_owned(),
        id: "999".to_owned(),
        name: "Fallback vessel".to_owned(),
        speed: 12.0,
        tall_vehicle_capacity: 7.0,
        vehicle_capacity: 88.0,
        vessel_watch_url: "https://ferry.fyi/vessels/999".to_owned(),
    };
    let mut historical_cached = historical_schedule(Some(120.0));
    historical_cached.slots[0].vessel = PublicHistoricalVessel::Cached(Box::new(vessel()));
    let cases = [
        (
            "live",
            PublicSchedulePayload::Live(Rc::new(live_record(live_crossing()))),
        ),
        (
            "historical",
            PublicSchedulePayload::Historical(historical_schedule(Some(120.0))),
        ),
        (
            "live-empty-arrival-station",
            PublicSchedulePayload::Live(Rc::new(empty_station)),
        ),
        (
            "live-fallback-vessel",
            PublicSchedulePayload::Live(Rc::new(fallback)),
        ),
        (
            "historical-cached-vessel",
            PublicSchedulePayload::Historical(historical_cached),
        ),
    ];
    // retain the two available source kinds in reviewed oracle order
    for (name, schedule) in cases {
        let result = PublicScheduleServiceResult::Available {
            schedule,
            timestamp: TIMESTAMP,
        };
        println!(
            "ACTUAL_SSR_SCHEDULE\t{name}\t{}",
            projected_json(&result).expect("protocol projection")
        );
    }
    for (name, result) in [
        ("not-found", PublicScheduleServiceResult::NotFound),
        ("refreshing", PublicScheduleServiceResult::Refreshing),
        ("warming", PublicScheduleServiceResult::Warming),
    ] {
        with_actual_schedule_projection(&result, |read| {
            println!("ACTUAL_SSR_SCHEDULE\t{name}\t{read:?}");
        });
    }
    println!("actual SSR schedule oracle end");
}
