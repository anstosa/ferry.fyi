use super::*;

use crate::{
    contract::{
        CancellationReason, Crossing, CrossingEstimate, ForecastConfidence, ForecastFactor,
        ForecastFactorImpact, ForecastFullRisk, ForecastRouteClass, ForecastSource,
        GpsDelayConfidence, GpsDelayDetails, GpsDelayDetailsSource, GpsDelaySignals, MapPoint,
        Schedule, Slot, SlotTide, SlotWeather, ValidRange, Vessel, VesselInfo,
    },
    jobs::{
        forecast_live_crossing::{
            ForecastEstimateCapacity, ForecastLiveCrossing, LiveCrossingValue,
        },
        public_schedule_historical_read::{PublicHistoricalSlot, PublicUnknownHistoricalVessel},
        wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
        wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
    },
};

/// Build one complete vessel covering every retained public field.
fn complete_vessel() -> Vessel {
    Vessel {
        abbreviation: "S\"Q\\\n".to_owned(),
        arriving_terminal_id: Some(14.0),
        departing_terminal_id: Some(5.0),
        beam: "78 ft".to_owned(),
        class_id: "Olympic".to_owned(),
        departed_time: Some(1_795_521_590.0),
        departure_delta: Some(-0.0),
        scheduled_departure_time: Some(1_795_521_600.0),
        gps_delay: Some(GpsDelayDetails {
            confidence: GpsDelayConfidence::High,
            delay_seconds: 125.0,
            explanation: "wind\nheld \"loading\"".to_owned(),
            signals: GpsDelaySignals {
                dock_delay_seconds: None,
                eta_delay_seconds: Some(90.0),
                progress: 0.375,
                scheduled_arrival_time: 1_795_525_100.0,
                scheduled_departure_time: 1_795_521_600.0,
            },
            source: GpsDelayDetailsSource::Gps,
        }),
        docked_time: Some(1_795_521_500.25),
        estimated_arrival_time: Some(1_795_525_200.0),
        has_car_deck_restroom: true,
        has_elevator: true,
        has_galley: false,
        has_restroom: true,
        has_wi_fi: false,
        heading: Some(271.5),
        horsepower: 8_000.0,
        id: "144".to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: Some("Elevator \u{2028} and \u{2029} accessible restroom".to_owned()),
            crossing: Some("Seattle to Bainbridge 😀".to_owned()),
        },
        is_ada_accessible: true,
        is_at_dock: Some(false),
        length: Some("362 ft".to_owned()),
        location: Some(MapPoint {
            latitude: 47.602,
            longitude: -122.339,
        }),
        max_clearance: 16.5,
        mmsi: Some(367_712_660.0),
        name: "Suquamish".to_owned(),
        passenger_capacity: 1_500.0,
        speed: 17.75,
        tall_vehicle_capacity: 60.0,
        vessel_watch_url: "https://ferry.fyi/vessels/144?x=\\\"".to_owned(),
        vehicle_capacity: 144.0,
        weight: 4_400.0,
        year_built: 2018.0,
        year_rebuilt: Some(2025.0),
    }
}

/// Build one complete crossing including finite and explicit-null optionals.
fn complete_crossing() -> Crossing {
    Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: Some(-0.0),
        departure_id: "5".to_owned(),
        departure_time: 1_795_521_600.0,
        drive_up_capacity: 45.0,
        capacity_report_updated_at: Some(Some(1_795_521_530.5)),
        has_drive_up: true,
        has_reservations: true,
        is_cancelled: false,
        reservable_capacity: 99.0,
        total_capacity: 144.0,
        vessel_id: Some(Some("144".to_owned())),
        vessel_name: Some(Some("Suquamish \"One\"".to_owned())),
    }
}

/// Build one estimate covering factors and all supported metadata.
fn complete_estimate() -> CrossingEstimate {
    CrossingEstimate {
        confidence: Some(ForecastConfidence::High),
        drive_up_capacity: 41.5,
        factors: Some(vec![ForecastFactor {
            detail: "holiday \"rush\"\nexpected".to_owned(),
            impact: ForecastFactorImpact::Higher,
            label: "Holiday 😀".to_owned(),
        }]),
        full_probability: Some(0.625),
        full_risk: Some(ForecastFullRisk::Likely),
        reservable_capacity: None,
        route_class: Some(ForecastRouteClass::HighVariance),
        sample_size: Some(128.0),
        source: Some(ForecastSource::Blended),
    }
}

/// Build the canonical complete live slot used by the whole-schedule oracle.
fn complete_slot() -> Slot {
    Slot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: Some(1_795_525_200.0),
        cancellation_reason: Some(CancellationReason::Tidal),
        crossing: Some(complete_crossing()),
        estimate: Some(complete_estimate()),
        has_passed: false,
        mate_id: "14".to_owned(),
        time: 1_795_521_600.0,
        vessel: complete_vessel(),
        vessel_position: Some(2.0),
        tide: Some(SlotTide {
            arrival_station_id: Some("9447130".to_owned()),
            arrival_water_level_m: Some(None),
            lowest_water_level_m: Some(Some(-0.0)),
            station_id: "9447130".to_owned(),
            water_level_m: Some(1.25),
        }),
        weather: Some(SlotWeather {
            cloud_cover_percent: Some(75.0),
            high_temperature_c: Some(9.5),
            precipitation_mm: Some(0.25),
            temperature_c: Some(7.125),
            wind_gust_kmh: Some(40.0),
            wind_speed_kmh: Some(25.0),
        }),
        wuid: "Tue-08-00-\"north\"".to_owned(),
    }
}

/// Build one partial live slot with nullish and non-finite values.
fn partial_nullish_slot() -> Slot {
    Slot {
        allows_passengers: false,
        allows_vehicles: true,
        arrival_time: Some(f64::NAN),
        cancellation_reason: None,
        crossing: Some(Crossing {
            arrival_id: "014".to_owned(),
            departure_delta: None,
            departure_id: "5".to_owned(),
            departure_time: 1_795_530_000.0,
            drive_up_capacity: f64::NAN,
            capacity_report_updated_at: Some(Some(f64::NAN)),
            has_drive_up: false,
            has_reservations: false,
            is_cancelled: true,
            reservable_capacity: 0.0,
            total_capacity: f64::INFINITY,
            vessel_id: None,
            vessel_name: Some(None),
        }),
        estimate: Some(CrossingEstimate {
            confidence: None,
            drive_up_capacity: f64::NAN,
            factors: Some(Vec::new()),
            full_probability: Some(f64::NAN),
            full_risk: None,
            reservable_capacity: None,
            route_class: None,
            sample_size: Some(f64::INFINITY),
            source: None,
        }),
        has_passed: true,
        mate_id: "5".to_owned(),
        time: -0.0,
        vessel: complete_vessel(),
        vessel_position: Some(f64::INFINITY),
        tide: Some(SlotTide {
            arrival_station_id: Some(String::new()),
            arrival_water_level_m: Some(None),
            lowest_water_level_m: Some(Some(f64::NEG_INFINITY)),
            station_id: "9444900".to_owned(),
            water_level_m: None,
        }),
        weather: Some(SlotWeather {
            cloud_cover_percent: None,
            high_temperature_c: Some(f64::NAN),
            precipitation_mm: Some(-0.0),
            temperature_c: None,
            wind_gust_kmh: Some(f64::INFINITY),
            wind_speed_kmh: Some(0.0),
        }),
        wuid: "partial\nslot".to_owned(),
    }
}

/// Build one minimal slot whose missing optionals must stay omitted.
fn partial_missing_slot() -> Slot {
    Slot {
        allows_passengers: true,
        allows_vehicles: false,
        arrival_time: None,
        cancellation_reason: None,
        crossing: None,
        estimate: None,
        has_passed: false,
        mate_id: "14".to_owned(),
        time: 1e21,
        vessel: complete_vessel(),
        vessel_position: None,
        tide: None,
        weather: None,
        wuid: "Thu-00-00".to_owned(),
    }
}

/// Convert one successful wire buffer to the shared oracle line.
fn line(name: &str, bytes: Result<Vec<u8>, ScheduleWireError>) -> String {
    let bytes = bytes.expect("schedule wire fixture must encode");
    let body = String::from_utf8(bytes).expect("schedule wire output must be utf8");
    format!("case;{name};{body}")
}

/// Emit exact whole-schedule JSON for comparison with the actual source projector.
#[test]
fn source_json_stringify_parity() {
    println!("public schedule wire oracle begin");

    let complete = Schedule {
        date: "2026-11-24".to_owned(),
        key: "5-14-2026-11-24".to_owned(),
        valid_range: Some(ValidRange {
            from: 1_795_478_400.0,
            to: 1_795_564_800.0,
        }),
        slots: vec![complete_slot()],
        terminal_id: "5".to_owned(),
        mate_id: "14".to_owned(),
        source_updated_at: Some(Some(1_795_521_599.125)),
    };
    let complete_input: PublicLiveScheduleWireInput<'_> = (&complete).into();
    let complete_bytes = encode_public_live_schedule(complete_input).unwrap();
    // the enclosing route payload writer must reuse the exact standalone schedule bytes
    let mut payload_writer = ScheduleJsonWriter::new();
    write_public_schedule_payload(
        &mut payload_writer,
        &PublicSchedulePayload::Live(complete_input),
    )
    .unwrap();
    assert_eq!(payload_writer.finish(), complete_bytes);
    println!("{}", line("live-complete", Ok(complete_bytes)));

    let partial_nullish = partial_nullish_slot();
    let mut partial_nullish_view = PublicScheduleSlotView::from(&partial_nullish);
    partial_nullish_view.vessel = PublicScheduleVesselView::Partial(PublicPartialVessel {
        abbreviation: "Unknown",
        id: "live-partial",
        name: "Unknown vessel",
        speed: f64::NAN,
        tall_vehicle_capacity: -0.0,
        vehicle_capacity: Some(0.0),
        vessel_watch_url: "",
    });
    let partial_nullish_views = [partial_nullish_view];
    println!(
        "{}",
        line(
            "live-partial-nullish",
            encode_public_live_schedule(PublicLiveScheduleWireInput {
                date: "2026-11-25",
                key: "14-5-2026-11-25",
                mate_id: "5",
                terminal_id: "14",
                valid_range: None,
                source_updated_at: Some(None),
                slots: PublicLiveScheduleSlots::Views(&partial_nullish_views),
            })
        )
    );

    let partial_missing = partial_missing_slot();
    let mut partial_missing_view = PublicScheduleSlotView::from(&partial_missing);
    partial_missing_view.vessel = PublicScheduleVesselView::Partial(PublicPartialVessel {
        abbreviation: "Unknown",
        id: "missing",
        name: "Unknown vessel",
        speed: 0.000_001,
        tall_vehicle_capacity: -0.0,
        vehicle_capacity: Some(64.0),
        vessel_watch_url: "",
    });
    let partial_missing_views = [partial_missing_view];
    let nonfinite_range = ValidRange {
        from: f64::NEG_INFINITY,
        to: f64::NAN,
    };
    println!(
        "{}",
        line(
            "live-partial-missing",
            encode_public_live_schedule(PublicLiveScheduleWireInput {
                date: "2026-11-26\n\"escaped\"",
                key: "5-14-missing",
                mate_id: "14",
                terminal_id: "5",
                valid_range: Some(&nonfinite_range),
                source_updated_at: Some(Some(f64::NAN)),
                slots: PublicLiveScheduleSlots::Views(&partial_missing_views),
            })
        )
    );

    let historical = PublicHistoricalSchedule {
        date: "2026-11-20".to_owned(),
        key: "5-14-2026-11-20".to_owned(),
        mate_id: "14".to_owned(),
        slots: vec![
            PublicHistoricalSlot {
                allows_passengers: true,
                allows_vehicles: true,
                crossing: complete_crossing().into(),
                has_passed: true,
                mate_id: "14".to_owned(),
                time: 1_795_176_000.0,
                vessel: PublicHistoricalVessel::Cached(Box::new(complete_vessel())),
                wuid: "Fri-08-00".to_owned(),
            },
            PublicHistoricalSlot {
                allows_passengers: true,
                allows_vehicles: true,
                crossing: crate::jobs::public_schedule_historical_read::PublicHistoricalCrossing {
                    arrival_id: "14".to_owned(),
                    departure_delta: None,
                    departure_id: "5".to_owned(),
                    departure_time: 1_795_179_600.0,
                    drive_up_capacity: None,
                    capacity_report_updated_at: Some(None),
                    has_drive_up: None,
                    has_reservations: None,
                    is_cancelled: None,
                    reservable_capacity: None,
                    total_capacity: None,
                    vessel_id: Some(None),
                    vessel_name: None,
                },
                has_passed: true,
                mate_id: "14".to_owned(),
                time: 1_795_179_600.0,
                vessel: PublicHistoricalVessel::Unknown(PublicUnknownHistoricalVessel {
                    abbreviation: "Unknown".to_owned(),
                    id: "historical".to_owned(),
                    name: "Unknown vessel".to_owned(),
                    speed: 0.0,
                    tall_vehicle_capacity: -0.0,
                    vehicle_capacity: None,
                    vessel_watch_url: String::new(),
                }),
                wuid: "Fri-09-00".to_owned(),
            },
        ],
        terminal_id: "5".to_owned(),
        valid_range: None,
    };
    println!(
        "{}",
        line(
            "historical-mixed",
            encode_public_historical_schedule(&historical)
        )
    );

    let produced = std::rc::Rc::new(WsfPublicScheduleRecord {
        date: "2026-11-27".to_owned(),
        key: "5-14-2026-11-27".to_owned(),
        mate_id: "14".to_owned(),
        terminal_id: "5".to_owned(),
        slots: vec![
            WsfPublicScheduleSlot {
                allows_passengers: true,
                allows_vehicles: true,
                arrival_time: None,
                cancellation_reason: None,
                crossing: Some(ForecastLiveCrossing {
                    arrival_id: "14".to_owned(),
                    departure_delta: None,
                    departure_id: "5".to_owned(),
                    departure_time: 1_795_608_000.0,
                    drive_up_capacity: LiveCrossingValue::Missing,
                    capacity_report_updated_at: Some(None),
                    has_drive_up: LiveCrossingValue::Value(false),
                    has_reservations: LiveCrossingValue::Missing,
                    is_cancelled: LiveCrossingValue::Value(true),
                    reservable_capacity: LiveCrossingValue::Null,
                    total_capacity: LiveCrossingValue::Value(0.0),
                    vessel_id: None,
                    vessel_name: None,
                }),
                estimate: Some(CrossingEstimate {
                    confidence: None,
                    drive_up_capacity: 0.0,
                    factors: None,
                    full_probability: None,
                    full_risk: None,
                    reservable_capacity: None,
                    route_class: None,
                    sample_size: None,
                    source: None,
                }),
                estimate_capacity: Some(ForecastEstimateCapacity {
                    drive_up: LiveCrossingValue::Null,
                    reservable: LiveCrossingValue::Missing,
                }),
                has_passed: false,
                mate_id: "14".to_owned(),
                time: 1_795_608_000.0,
                vessel: WsfScheduleSlotVessel::Cached(complete_vessel()),
                vessel_position: None,
                tide: None,
                weather: None,
                wuid: "Fri-08-00".to_owned(),
            },
            WsfPublicScheduleSlot {
                allows_passengers: true,
                allows_vehicles: true,
                arrival_time: None,
                cancellation_reason: None,
                crossing: Some(ForecastLiveCrossing {
                    arrival_id: "14".to_owned(),
                    departure_delta: Some(0.0),
                    departure_id: "5".to_owned(),
                    departure_time: 1_795_611_600.0,
                    drive_up_capacity: LiveCrossingValue::Value(0.0),
                    capacity_report_updated_at: None,
                    has_drive_up: LiveCrossingValue::Missing,
                    has_reservations: LiveCrossingValue::Value(false),
                    is_cancelled: LiveCrossingValue::Value(false),
                    reservable_capacity: LiveCrossingValue::Missing,
                    total_capacity: LiveCrossingValue::Null,
                    vessel_id: None,
                    vessel_name: None,
                }),
                estimate: Some(CrossingEstimate {
                    confidence: None,
                    drive_up_capacity: 0.0,
                    factors: None,
                    full_probability: None,
                    full_risk: None,
                    reservable_capacity: None,
                    route_class: None,
                    sample_size: None,
                    source: None,
                }),
                estimate_capacity: Some(ForecastEstimateCapacity {
                    drive_up: LiveCrossingValue::Value(0.0),
                    reservable: LiveCrossingValue::Null,
                }),
                has_passed: false,
                mate_id: "14".to_owned(),
                time: 1_795_611_600.0,
                vessel: WsfScheduleSlotVessel::Cached(complete_vessel()),
                vessel_position: None,
                tide: None,
                weather: None,
                wuid: "Fri-09-00".to_owned(),
            },
        ],
        source_updated_at: Some(Some(1_795_607_900.0)),
        forecast_source_updated_at: None,
        valid_range: None,
    });
    let produced_json = String::from_utf8(
        encode_public_live_schedule(produced.public_wire_input()).expect("producer wire"),
    )
    .expect("producer utf8");
    let crossing_json = produced_json
        .split_once("\"crossing\":")
        .map(|(_, crossing)| crossing)
        .expect("crossing property")
        .split_once(",\"estimate\":")
        .map(|(crossing, _)| crossing)
        .expect("crossing object");
    assert!(!crossing_json.contains("driveUpCapacity"));
    assert!(crossing_json.contains("\"hasDriveUp\":false"));
    assert!(!crossing_json.contains("hasReservations"));
    assert!(crossing_json.contains("\"isCancelled\":true"));
    assert!(crossing_json.contains("\"reservableCapacity\":null"));
    let estimate_json = produced_json
        .split_once("\"estimate\":")
        .map(|(_, estimate)| estimate)
        .expect("estimate property")
        .split_once("},{\"allowsPassengers\"")
        .map(|(estimate, _)| estimate)
        .expect("estimate object");
    assert!(estimate_json.starts_with("{\"driveUpCapacity\":null}"));
    assert!(!estimate_json.contains("reservableCapacity"));
    println!(
        "{}",
        line("live-produced-nullable", Ok(produced_json.into_bytes()))
    );

    println!("public schedule wire oracle end");
}
