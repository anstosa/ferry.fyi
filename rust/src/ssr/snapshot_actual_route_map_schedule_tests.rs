use std::rc::Rc;

use crate::{
    api::public_schedule_service::{PublicSchedulePayload, PublicScheduleServiceResult},
    contract::{Vessel, VesselInfo},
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

use super::*;

/// Construct a complete vessel for both actual cached branches.
fn vessel(id: &str) -> Vessel {
    Vessel {
        abbreviation: "TOK".to_owned(),
        arriving_terminal_id: None,
        beam: "private".to_owned(),
        class_id: "private".to_owned(),
        departed_time: None,
        departing_terminal_id: None,
        departure_delta: None,
        docked_time: None,
        estimated_arrival_time: None,
        gps_delay: None,
        has_car_deck_restroom: true,
        has_elevator: true,
        has_galley: false,
        has_restroom: true,
        has_wi_fi: false,
        heading: None,
        horsepower: 1.0,
        id: id.to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: None,
            crossing: None,
        },
        is_ada_accessible: true,
        is_at_dock: None,
        length: None,
        location: None,
        max_clearance: 1.0,
        mmsi: None,
        name: "Tokitae".to_owned(),
        passenger_capacity: 1.0,
        scheduled_departure_time: None,
        speed: 1.0,
        tall_vehicle_capacity: 1.0,
        vehicle_capacity: 1.0,
        vessel_watch_url: String::new(),
        weight: 1.0,
        year_built: 1.0,
        year_rebuilt: None,
    }
}

/// Construct one live slot whose unrelated crossing is deliberately malformed.
fn live_slot(vessel: WsfScheduleSlotVessel<Vessel>) -> WsfPublicScheduleSlot {
    WsfPublicScheduleSlot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: None,
        cancellation_reason: None,
        crossing: Some(ForecastLiveCrossing {
            arrival_id: "11".to_owned(),
            capacity_report_updated_at: None,
            departure_delta: None,
            departure_id: "17".to_owned(),
            departure_time: 1.0,
            drive_up_capacity: LiveCrossingValue::Missing,
            has_drive_up: LiveCrossingValue::Missing,
            has_reservations: LiveCrossingValue::Missing,
            is_cancelled: LiveCrossingValue::Missing,
            reservable_capacity: LiveCrossingValue::Missing,
            total_capacity: LiveCrossingValue::Missing,
            vessel_id: None,
            vessel_name: None,
        }),
        estimate: None,
        estimate_capacity: None,
        has_passed: false,
        mate_id: "11".to_owned(),
        time: 1.0,
        vessel,
        vessel_position: None,
        tide: None,
        weather: None,
        wuid: "Fri-12-00".to_owned(),
    }
}

/// Construct a live record with cached, fallback, and empty assignments in source order.
fn live_schedule() -> WsfPublicScheduleRecord {
    WsfPublicScheduleRecord {
        date: "2027-01-15".to_owned(),
        key: "17-11-2027-01-15".to_owned(),
        mate_id: "11".to_owned(),
        terminal_id: "17".to_owned(),
        slots: vec![
            live_slot(WsfScheduleSlotVessel::Cached(vessel("18"))),
            live_slot(WsfScheduleSlotVessel::Fallback {
                abbreviation: "WAL".to_owned(),
                id: "999".to_owned(),
                name: "Fallback".to_owned(),
                speed: 1.0,
                tall_vehicle_capacity: 1.0,
                vehicle_capacity: 1.0,
                vessel_watch_url: String::new(),
            }),
            live_slot(WsfScheduleSlotVessel::Fallback {
                abbreviation: String::new(),
                id: String::new(),
                name: String::new(),
                speed: 0.0,
                tall_vehicle_capacity: 0.0,
                vehicle_capacity: 0.0,
                vessel_watch_url: String::new(),
            }),
            live_slot(WsfScheduleSlotVessel::Cached(vessel("18"))),
        ],
        source_updated_at: None,
        forecast_source_updated_at: None,
        valid_range: None,
    }
}

/// Construct a historical record with cached, unknown, and empty assignments.
fn historical_schedule() -> PublicHistoricalSchedule {
    let crossing = PublicHistoricalCrossing {
        arrival_id: "11".to_owned(),
        capacity_report_updated_at: None,
        departure_delta: None,
        departure_id: "17".to_owned(),
        departure_time: 1.0,
        drive_up_capacity: None,
        has_drive_up: None,
        has_reservations: None,
        is_cancelled: None,
        reservable_capacity: None,
        total_capacity: None,
        vessel_id: None,
        vessel_name: None,
    };
    let slot = |vessel| PublicHistoricalSlot {
        allows_passengers: true,
        allows_vehicles: true,
        crossing: crossing.clone(),
        has_passed: true,
        mate_id: "11".to_owned(),
        time: 1.0,
        vessel,
        wuid: "Fri-12-00".to_owned(),
    };
    PublicHistoricalSchedule {
        date: "2020-01-15".to_owned(),
        key: "17-11-2020-01-15".to_owned(),
        mate_id: "11".to_owned(),
        slots: vec![
            slot(PublicHistoricalVessel::Cached(Box::new(vessel("18")))),
            slot(PublicHistoricalVessel::Unknown(
                PublicUnknownHistoricalVessel {
                    abbreviation: "Unknown".to_owned(),
                    id: "historical".to_owned(),
                    name: "Unknown".to_owned(),
                    speed: 0.0,
                    tall_vehicle_capacity: 0.0,
                    vehicle_capacity: None,
                    vessel_watch_url: String::new(),
                },
            )),
            slot(PublicHistoricalVessel::Cached(Box::new(vessel("18")))),
            slot(PublicHistoricalVessel::Unknown(
                PublicUnknownHistoricalVessel {
                    abbreviation: String::new(),
                    id: String::new(),
                    name: String::new(),
                    speed: 0.0,
                    tall_vehicle_capacity: 0.0,
                    vehicle_capacity: None,
                    vessel_watch_url: String::new(),
                },
            )),
        ],
        terminal_id: "17".to_owned(),
        valid_range: None,
    }
}

/// Live map headers ignore malformed crossings and retain nonempty vessel assignment order.
#[test]
fn borrows_live_identity_and_assignments_without_full_slot_projection() {
    let result = PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Live(Rc::new(live_schedule())),
        timestamp: 100.0,
    };
    with_actual_route_map_schedule(&result, |read| {
        let RouteMapScheduleRead::Available(header) = read else {
            panic!("live map header");
        };
        assert_eq!(header.date, "2027-01-15");
        assert_eq!(header.terminal_id, "17");
        assert_eq!(header.mate_id, "11");
        assert_eq!(header.assigned_vessel_ids, ["18", "999"]);
    });
}

/// Historical map headers ignore nullable crossing data and retain both vessel branches.
#[test]
fn borrows_historical_identity_and_assignments_without_crossing_validation() {
    let result = PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Historical(historical_schedule()),
        timestamp: 100.0,
    };
    with_actual_route_map_schedule(&result, |read| {
        let RouteMapScheduleRead::Available(header) = read else {
            panic!("historical map header");
        };
        assert_eq!(header.date, "2020-01-15");
        assert_eq!(header.assigned_vessel_ids, ["18", "historical"]);
    });
}

/// All passive non-value results cross the lightweight map adapter unchanged.
#[test]
fn preserves_map_passive_statuses() {
    let cases = [
        (
            PublicScheduleServiceResult::NotFound,
            RouteMapScheduleRead::NotFound,
        ),
        (
            PublicScheduleServiceResult::Refreshing,
            RouteMapScheduleRead::Refreshing,
        ),
        (
            PublicScheduleServiceResult::Warming,
            RouteMapScheduleRead::Warming,
        ),
    ];
    // verify every passive status without constructing schedule storage
    for (result, expected) in cases {
        with_actual_route_map_schedule(&result, |read| assert_eq!(read, expected));
    }
}

/// Emit the exact map-header protocol consumed by the TypeScript oracle.
#[test]
fn actual_typescript_map_protocol_trace() {
    println!("\nactual route map schedule oracle begin");
    // retain both available payload families in exact oracle order
    for (name, schedule) in [
        (
            "live",
            PublicSchedulePayload::Live(Rc::new(live_schedule())),
        ),
        (
            "historical",
            PublicSchedulePayload::Historical(historical_schedule()),
        ),
    ] {
        let result = PublicScheduleServiceResult::Available {
            schedule,
            timestamp: 100.0,
        };
        with_actual_route_map_schedule(&result, |read| {
            let RouteMapScheduleRead::Available(header) = read else {
                panic!("available protocol header");
            };
            println!(
                "ACTUAL_ROUTE_MAP_SCHEDULE\t{name}\t{}\t{}\t{}\t{}",
                header.date,
                header.terminal_id,
                header.mate_id,
                header.assigned_vessel_ids.join(",")
            );
        });
    }
    // retain the three passive cache classes after available rows
    for (name, result) in [
        ("not-found", PublicScheduleServiceResult::NotFound),
        ("refreshing", PublicScheduleServiceResult::Refreshing),
        ("warming", PublicScheduleServiceResult::Warming),
    ] {
        with_actual_route_map_schedule(&result, |read| {
            println!("ACTUAL_ROUTE_MAP_SCHEDULE\t{name}\t{read:?}");
        });
    }
    println!("actual route map schedule oracle end");
}
