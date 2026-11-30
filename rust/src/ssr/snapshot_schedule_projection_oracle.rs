//! Compare typed schedule projection with the exact current TypeScript closure.

#![allow(dead_code)]
#![forbid(unsafe_code)]

mod snapshot_scalars;
mod snapshot_schedule_projection;

use snapshot_schedule_projection::{
    CrossingEstimateInput, ForecastConfidence, ForecastFactorImpact, ForecastFactorInput,
    ForecastFullRisk, ForecastRouteClass, ForecastSource, NullableNumber, OptionalBoolean,
    OptionalNumber, OptionalString, PublicScheduleProjectionInput, ScheduleCancellation,
    ScheduleCrossingInput, ScheduleIdentifier, ScheduleResponseProjectionInput,
    ScheduleSlotProjectionInput, ScheduleValidRange, ScheduleVesselInput, SlotTideInput,
    SlotWeatherInput, project_schedule_response, project_schedule_slot,
    projected_schedule_response_json, projected_schedule_slot_json,
};
use std::io::{self, BufRead};

/// Execute the shared fixture matrix in its declared order.
fn main() {
    // keep every Node-provided case independent and deterministic
    for line in io::stdin().lock().lines() {
        let line = line.expect("fixture input");
        println!("{}", observe(&line));
    }
}

/// Project one named fixture and encode its exact JSON bytes.
fn observe(line: &str) -> String {
    let (kind, record) = line.split_once('\t').expect("fixture kind");
    // keep slot and outer schedule fixtures behind separate typed builders
    match kind {
        "slot" => observe_slot(record),
        "schedule" => observe_schedule(record),
        _ => panic!("bad schedule projection kind"),
    }
}

/// Project one named slot fixture and encode its exact JSON bytes.
fn observe_slot(record: &str) -> String {
    let fields: Vec<_> = record.split('\t').collect();
    let [
        id,
        vessel_mode,
        slot_mode,
        crossing_mode,
        estimate_mode,
        tide_mode,
        weather_mode,
    ] = fields.as_slice()
    else {
        panic!("bad schedule projection fixture");
    };
    let input = fixture(
        vessel_mode,
        slot_mode,
        crossing_mode,
        estimate_mode,
        tide_mode,
        weather_mode,
    );
    let projected = project_schedule_slot(input).expect("fixture projection");
    let json = projected_schedule_slot_json(&projected).expect("fixture json");
    format!("{id}\t{}", hex(&json))
}

/// Project one named outer schedule fixture with the shared slot builder.
fn observe_schedule(record: &str) -> String {
    let fields: Vec<_> = record.split('\t').collect();
    let [
        id,
        schedule_mode,
        vessel_mode,
        slot_mode,
        crossing_mode,
        estimate_mode,
        tide_mode,
        weather_mode,
    ] = fields.as_slice()
    else {
        panic!("bad outer schedule fixture");
    };
    let first = fixture(
        vessel_mode,
        slot_mode,
        crossing_mode,
        estimate_mode,
        tide_mode,
        weather_mode,
    );
    let mut slots = vec![first];
    // the two-slot case proves source-order mapping through the shared writer
    if *schedule_mode == "two-slots" {
        let mut second = first;
        second.time += 60.0;
        second.wuid = "fixture-slot-2";
        slots.push(second);
    }
    let (source_updated_at, valid_range, timestamp) = match *schedule_mode {
        "full" | "two-slots" => (
            OptionalNumber::Number(1_784_999_999.0),
            Some(ScheduleValidRange {
                from: 1_784_990_000.0,
                to: 1_785_090_000.0,
            }),
            1_785_000_000.0,
        ),
        "source-null" => (OptionalNumber::Null, None, 1_785_000_000.0),
        "source-missing" => (OptionalNumber::Missing, None, 1_785_000_000.0),
        "source-nonfinite" => (
            OptionalNumber::Number(f64::INFINITY),
            None,
            f64::NEG_INFINITY,
        ),
        "valid-nonfinite" => (
            OptionalNumber::Missing,
            Some(ScheduleValidRange {
                from: f64::NAN,
                to: f64::INFINITY,
            }),
            1_785_000_000.0,
        ),
        _ => panic!("bad schedule mode"),
    };
    let projected = project_schedule_response(ScheduleResponseProjectionInput {
        schedule: PublicScheduleProjectionInput {
            date: "2026-08-31",
            key: "5-14-2026-08-31",
            mate_id: "14",
            slots: &slots,
            source_updated_at,
            terminal_id: "5",
            valid_range,
        },
        timestamp,
    })
    .expect("schedule projection");
    let json = projected_schedule_response_json(&projected).expect("schedule json");
    format!("{id}\t{}", hex(&json))
}

/// Build the same bounded source slot selected by the Node fixture modes.
fn fixture<'a>(
    vessel_mode: &'a str,
    slot_mode: &'a str,
    crossing_mode: &'a str,
    estimate_mode: &'a str,
    tide_mode: &'a str,
    weather_mode: &'a str,
) -> ScheduleSlotProjectionInput<'a> {
    let mut input = ScheduleSlotProjectionInput {
        allows_passengers: true,
        allows_vehicles: false,
        arrival_time: OptionalNumber::Missing,
        cancellation_reason: None,
        crossing: crossing_fixture(crossing_mode),
        estimate: estimate_fixture(estimate_mode),
        has_passed: false,
        mate_id: "14",
        time: 1_785_000_000.0,
        tide: tide_fixture(tide_mode),
        vessel: vessel_fixture(vessel_mode),
        vessel_position: OptionalNumber::Missing,
        weather: weather_fixture(weather_mode),
        wuid: "fixture-slot",
    };
    // vary only the optional slot fields covered by this bounded projection
    match slot_mode {
        "missing" => {}
        "null" => {
            input.arrival_time = OptionalNumber::Null;
            input.vessel_position = OptionalNumber::Null;
        }
        "finite" => {
            input.arrival_time = OptionalNumber::Number(1_785_003_600.0);
            input.cancellation_reason = Some(ScheduleCancellation::Tidal);
            input.vessel_position = OptionalNumber::Number(1.0);
        }
        "nonfinite" => {
            input.arrival_time = OptionalNumber::Number(f64::INFINITY);
            input.cancellation_reason = Some(ScheduleCancellation::Other("weather"));
            input.time = f64::NEG_INFINITY;
            input.vessel_position = OptionalNumber::Number(f64::NAN);
        }
        "zero" => {
            input.arrival_time = OptionalNumber::Number(-0.0);
            input.cancellation_reason = Some(ScheduleCancellation::Tidal);
            input.vessel_position = OptionalNumber::Number(0.0);
        }
        _ => panic!("bad slot mode"),
    }
    input
}

/// Build one source vessel with the selected optional and scalar edge values.
fn vessel_fixture(mode: &str) -> ScheduleVesselInput<'_> {
    let mut vessel = ScheduleVesselInput {
        abbreviation: "SUQ",
        id: "75",
        is_at_dock: OptionalBoolean::Missing,
        name: "Suquamish",
        scheduled_departure_time: OptionalNumber::Missing,
        speed: 18.0,
        tall_vehicle_capacity: 60.0,
        vehicle_capacity: 120.0,
        vessel_watch_url: "https://ferry.fyi/vessels/75",
    };
    // retain separate missing, null, finite, and nonfinite source shapes
    match mode {
        "missing" => {}
        "live" => {
            vessel.is_at_dock = OptionalBoolean::Boolean(true);
            vessel.scheduled_departure_time = OptionalNumber::Number(1_785_000_000.0);
        }
        "null" => {
            vessel.is_at_dock = OptionalBoolean::Null;
            vessel.scheduled_departure_time = OptionalNumber::Null;
        }
        "nonfinite" => {
            vessel.is_at_dock = OptionalBoolean::Null;
            vessel.scheduled_departure_time = OptionalNumber::Number(f64::NAN);
            vessel.speed = f64::INFINITY;
            vessel.vehicle_capacity = f64::NEG_INFINITY;
        }
        "zero" => {
            vessel.is_at_dock = OptionalBoolean::Boolean(false);
            vessel.scheduled_departure_time = OptionalNumber::Number(-0.0);
            vessel.speed = -0.0;
        }
        "escaped" => {
            vessel.abbreviation = "S\\\"Q";
            vessel.id = "vessel\n75";
            vessel.name = "Suquamish 😀";
            vessel.vessel_watch_url = "https://ferry.fyi/vessels/75?x=\\";
        }
        _ => panic!("bad vessel mode"),
    }
    vessel
}

/// Build one optional source crossing for the selected typed edge case.
fn crossing_fixture(mode: &str) -> Option<ScheduleCrossingInput<'_>> {
    // missing and explicit null are both false in the TypeScript crossing guard
    if mode == "missing" || mode == "null" {
        return None;
    }
    let mut crossing = ScheduleCrossingInput {
        arrival_id: ScheduleIdentifier::Number(14.0),
        capacity_report_updated_at: OptionalNumber::Missing,
        departure_delta: None,
        departure_id: ScheduleIdentifier::Number(5.0),
        departure_time: 1_785_000_000.0,
        drive_up_capacity: 57.0,
        has_drive_up: true,
        has_reservations: false,
        is_cancelled: false,
        reservable_capacity: OptionalNumber::Missing,
        total_capacity: 141.0,
        vessel_id: OptionalString::Missing,
        vessel_name: OptionalString::Missing,
    };
    // mutate only fields owned by the current crossing allow-list
    match mode {
        "numeric-null" => {
            crossing.capacity_report_updated_at = OptionalNumber::Null;
            crossing.reservable_capacity = OptionalNumber::Null;
            crossing.vessel_id = OptionalString::Null;
        }
        "numeric-live" => {
            crossing.capacity_report_updated_at = OptionalNumber::Number(1_784_999_999.0);
            crossing.departure_delta = Some(60.0);
            crossing.reservable_capacity = OptionalNumber::Number(20.0);
            crossing.vessel_id = OptionalString::String("75");
            crossing.vessel_name = OptionalString::String("Suquamish");
        }
        "string-missing" => {
            crossing.arrival_id = ScheduleIdentifier::String("014");
            crossing.departure_id = ScheduleIdentifier::String("005");
        }
        "null-strings" => {
            crossing.reservable_capacity = OptionalNumber::Number(-0.0);
            crossing.vessel_id = OptionalString::Null;
            crossing.vessel_name = OptionalString::Null;
        }
        "nonfinite" => {
            crossing.arrival_id = ScheduleIdentifier::Number(f64::NAN);
            crossing.capacity_report_updated_at = OptionalNumber::Number(f64::NEG_INFINITY);
            crossing.departure_delta = Some(f64::NEG_INFINITY);
            crossing.departure_id = ScheduleIdentifier::Number(f64::INFINITY);
            crossing.departure_time = f64::NAN;
            crossing.drive_up_capacity = f64::INFINITY;
            crossing.reservable_capacity = OptionalNumber::Number(f64::NAN);
            crossing.total_capacity = f64::NEG_INFINITY;
            crossing.vessel_id = OptionalString::String("nan-vessel");
        }
        "escaped" => {
            crossing.arrival_id = ScheduleIdentifier::String("arrival\\\"");
            crossing.departure_id = ScheduleIdentifier::String("departure\n5");
            crossing.vessel_id = OptionalString::String("vessel\\75");
            crossing.vessel_name = OptionalString::String("Ferry 😀");
        }
        "fractional-id" => {
            crossing.arrival_id = ScheduleIdentifier::Number(1e21);
            crossing.departure_id = ScheduleIdentifier::Number(-0.0);
        }
        _ => panic!("bad crossing mode"),
    }
    Some(crossing)
}

/// Build one optional estimate with exact required-field validity rules.
fn estimate_fixture(mode: &str) -> Option<CrossingEstimateInput<'static>> {
    static COMPLETE_FACTORS: [ForecastFactorInput<'static>; 2] = [
        ForecastFactorInput {
            detail: "Heavy recent demand",
            impact: ForecastFactorImpact::Higher,
            label: "Demand",
        },
        ForecastFactorInput {
            detail: "Normal service",
            impact: ForecastFactorImpact::Neutral,
            label: "Service",
        },
    ];
    static ALTERNATE_FACTORS: [ForecastFactorInput<'static>; 1] = [ForecastFactorInput {
        detail: "Lower historical demand",
        impact: ForecastFactorImpact::Lower,
        label: "History",
    }];
    // missing and explicit null both stop at the slot estimate truthy guard
    if mode == "missing" || mode == "null" {
        return None;
    }
    let mut estimate = CrossingEstimateInput {
        confidence: None,
        drive_up_capacity: OptionalNumber::Number(57.0),
        factors: None,
        full_probability: OptionalNumber::Missing,
        full_risk: None,
        reservable_capacity: OptionalNumber::Null,
        route_class: None,
        sample_size: OptionalNumber::Missing,
        source: None,
    };
    // cover required rejection, empty arrays, finite guards and every enum family
    match mode {
        "minimal" => {}
        "complete" => {
            estimate.confidence = Some(ForecastConfidence::High);
            estimate.factors = Some(&COMPLETE_FACTORS);
            estimate.full_probability = OptionalNumber::Number(0.82);
            estimate.full_risk = Some(ForecastFullRisk::High);
            estimate.reservable_capacity = OptionalNumber::Number(20.0);
            estimate.route_class = Some(ForecastRouteClass::Standard);
            estimate.sample_size = OptionalNumber::Number(20.0);
            estimate.source = Some(ForecastSource::Historical);
        }
        "empty-factors" => {
            estimate.confidence = Some(ForecastConfidence::Low);
            estimate.factors = Some(&[]);
            estimate.full_risk = Some(ForecastFullRisk::Low);
            estimate.route_class = Some(ForecastRouteClass::HighVariance);
            estimate.source = Some(ForecastSource::Live);
        }
        "alternate-enums" => {
            estimate.confidence = Some(ForecastConfidence::Medium);
            estimate.factors = Some(&ALTERNATE_FACTORS);
            estimate.full_risk = Some(ForecastFullRisk::Likely);
            estimate.route_class = Some(ForecastRouteClass::Reservation);
            estimate.source = Some(ForecastSource::Disruption);
        }
        "unlikely-risk" => {
            estimate.full_risk = Some(ForecastFullRisk::Unlikely);
            estimate.source = Some(ForecastSource::Blended);
        }
        "invalid-drive-missing" => estimate.drive_up_capacity = OptionalNumber::Missing,
        "invalid-drive-nonfinite" => {
            estimate.drive_up_capacity = OptionalNumber::Number(f64::NAN);
        }
        "invalid-reservable-missing" => {
            estimate.reservable_capacity = OptionalNumber::Missing;
        }
        "invalid-reservable-nonfinite" => {
            estimate.reservable_capacity = OptionalNumber::Number(f64::INFINITY);
        }
        "optional-nonfinite" => {
            estimate.full_probability = OptionalNumber::Number(f64::NAN);
            estimate.sample_size = OptionalNumber::Number(f64::NEG_INFINITY);
        }
        _ => panic!("bad estimate mode"),
    }
    Some(estimate)
}

/// Build one optional tide with exact string, null, and finite guards.
fn tide_fixture(mode: &str) -> Option<SlotTideInput<'_>> {
    // missing and explicit null both stop at the slot tide truthy guard
    if mode == "missing" || mode == "null" {
        return None;
    }
    let mut tide = SlotTideInput {
        arrival_station_id: OptionalString::Missing,
        arrival_water_level_m: OptionalNumber::Missing,
        lowest_water_level_m: OptionalNumber::Missing,
        station_id: "9447659",
        water_level_m: NullableNumber::Null,
    };
    // exercise only fields copied by the current tide projector
    match mode {
        "minimal" => {}
        "complete" => {
            tide.arrival_station_id = OptionalString::String("9447130");
            tide.arrival_water_level_m = OptionalNumber::Null;
            tide.lowest_water_level_m = OptionalNumber::Number(-0.5);
            tide.water_level_m = NullableNumber::Number(0.1);
        }
        "optionals-nonfinite" => {
            tide.arrival_station_id = OptionalString::Null;
            tide.arrival_water_level_m = OptionalNumber::Number(f64::NAN);
            tide.lowest_water_level_m = OptionalNumber::Number(f64::INFINITY);
            tide.water_level_m = NullableNumber::Number(f64::NEG_INFINITY);
        }
        "signed-zero" => {
            tide.arrival_station_id = OptionalString::String("zero-station");
            tide.arrival_water_level_m = OptionalNumber::Number(-0.0);
            tide.lowest_water_level_m = OptionalNumber::Null;
            tide.water_level_m = NullableNumber::Number(-0.0);
        }
        _ => panic!("bad tide mode"),
    }
    Some(tide)
}

/// Build one optional weather object without adding value defaults.
fn weather_fixture(mode: &str) -> Option<SlotWeatherInput> {
    // missing and explicit null both stop at the slot weather truthy guard
    if mode == "missing" || mode == "null" {
        return None;
    }
    let weather = match mode {
        "nulls" => SlotWeatherInput {
            cloud_cover_percent: NullableNumber::Null,
            high_temperature_c: NullableNumber::Null,
            precipitation_mm: NullableNumber::Null,
            temperature_c: NullableNumber::Null,
            wind_gust_kmh: NullableNumber::Null,
            wind_speed_kmh: NullableNumber::Null,
        },
        "finite" => SlotWeatherInput {
            cloud_cover_percent: NullableNumber::Number(25.0),
            high_temperature_c: NullableNumber::Number(20.0),
            precipitation_mm: NullableNumber::Number(0.0),
            temperature_c: NullableNumber::Number(15.0),
            wind_gust_kmh: NullableNumber::Null,
            wind_speed_kmh: NullableNumber::Number(10.0),
        },
        "nonfinite" => SlotWeatherInput {
            cloud_cover_percent: NullableNumber::Number(f64::NAN),
            high_temperature_c: NullableNumber::Number(f64::INFINITY),
            precipitation_mm: NullableNumber::Number(f64::NEG_INFINITY),
            temperature_c: NullableNumber::Number(-0.0),
            wind_gust_kmh: NullableNumber::Null,
            wind_speed_kmh: NullableNumber::Number(0.0),
        },
        _ => panic!("bad weather mode"),
    };
    Some(weather)
}

/// Encode exact output bytes without JSON or tab ambiguity.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    // append two lowercase hexadecimal digits for every byte
    for byte in bytes {
        output.push(char::from(DIGITS[usize::from(byte >> 4)]));
        output.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    output
}

#[cfg(test)]
#[path = "snapshot_schedule_projection_tests.rs"]
mod tests;
