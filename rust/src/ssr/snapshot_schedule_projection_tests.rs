use crate::snapshot_schedule_projection::*;

/// Build one minimal vessel with no optional live state.
fn vessel() -> ScheduleVesselInput<'static> {
    ScheduleVesselInput {
        abbreviation: "SUQ",
        id: "75",
        is_at_dock: OptionalBoolean::Missing,
        name: "Suquamish",
        scheduled_departure_time: OptionalNumber::Missing,
        speed: 18.0,
        tall_vehicle_capacity: 60.0,
        vehicle_capacity: 120.0,
        vessel_watch_url: "https://ferry.fyi/vessels/75",
    }
}

/// Build one crossing whose optional observations are absent.
fn crossing() -> ScheduleCrossingInput<'static> {
    ScheduleCrossingInput {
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
    }
}

/// Build one complete valid crossing estimate.
fn estimate() -> CrossingEstimateInput<'static> {
    static FACTORS: [ForecastFactorInput<'static>; 1] = [ForecastFactorInput {
        detail: "Normal service",
        impact: ForecastFactorImpact::Neutral,
        label: "Service",
    }];
    CrossingEstimateInput {
        confidence: Some(ForecastConfidence::High),
        drive_up_capacity: OptionalNumber::Number(57.0),
        factors: Some(&FACTORS),
        full_probability: OptionalNumber::Number(0.25),
        full_risk: Some(ForecastFullRisk::Unlikely),
        reservable_capacity: OptionalNumber::Null,
        route_class: Some(ForecastRouteClass::Standard),
        sample_size: OptionalNumber::Number(10.0),
        source: Some(ForecastSource::Blended),
    }
}

/// Build one supported slot input around the supplied crossing.
fn slot(crossing: Option<ScheduleCrossingInput<'static>>) -> ScheduleSlotProjectionInput<'static> {
    ScheduleSlotProjectionInput {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: OptionalNumber::Missing,
        cancellation_reason: None,
        crossing,
        estimate: None,
        has_passed: false,
        mate_id: "14",
        time: 1_785_000_000.0,
        tide: None,
        vessel: vessel(),
        vessel_position: OptionalNumber::Missing,
        weather: None,
        wuid: "slot-1",
    }
}

/// Numeric source IDs become strings and the sole nullish capacity default is zero.
#[test]
fn projects_crossing_ids_and_nullish_capacity() {
    let projection = project_schedule_slot(slot(Some(crossing()))).expect("projection");
    let crossing = projection.crossing.expect("crossing");
    assert_eq!(crossing.arrival_id, "14");
    assert_eq!(crossing.departure_id, "5");
    assert_eq!(crossing.reservable_capacity.to_bits(), 0.0_f64.to_bits());
}

/// Finite optional numbers survive while null, missing and nonfinite values are omitted.
#[test]
fn filters_optional_numbers_exactly() {
    let mut input = slot(None);
    input.arrival_time = OptionalNumber::Number(-0.0);
    input.vessel_position = OptionalNumber::Number(f64::INFINITY);
    input.vessel.scheduled_departure_time = OptionalNumber::Null;
    let projection = project_schedule_slot(input).expect("projection");
    assert_eq!(
        projection.arrival_time.map(f64::to_bits),
        Some((-0.0_f64).to_bits())
    );
    assert_eq!(projection.vessel_position, None);
    assert_eq!(projection.vessel.scheduled_departure_time, None);
}

/// Boolean and string guards distinguish explicit values, null and omission.
#[test]
fn preserves_guarded_boolean_and_nullable_strings() {
    let mut input = slot(Some(crossing()));
    input.vessel.is_at_dock = OptionalBoolean::Boolean(false);
    let crossing = input.crossing.as_mut().expect("crossing");
    crossing.vessel_id = OptionalString::Null;
    crossing.vessel_name = OptionalString::String("Suquamish");
    let projection = project_schedule_slot(input).expect("projection");
    assert_eq!(projection.vessel.is_at_dock, Some(false));
    let crossing = projection.crossing.expect("crossing");
    assert_eq!(crossing.vessel_id, Some(ProjectedNullableString::Null));
    assert_eq!(
        crossing.vessel_name,
        Some(ProjectedNullableString::String("Suquamish"))
    );
}

/// Only the exact tidal cancellation literal is projected.
#[test]
fn admits_only_tidal_cancellation() {
    let mut input = slot(None);
    input.cancellation_reason = Some(ScheduleCancellation::Other("weather"));
    assert!(
        !project_schedule_slot(input)
            .expect("projection")
            .cancellation_reason
    );
    input.cancellation_reason = Some(ScheduleCancellation::Tidal);
    assert!(
        project_schedule_slot(input)
            .expect("projection")
            .cancellation_reason
    );
}

/// Invalid required estimate capacities drop the estimate without dropping the slot.
#[test]
fn drops_incomplete_or_nonfinite_estimates() {
    let mut input = slot(None);
    let mut value = estimate();
    value.drive_up_capacity = OptionalNumber::Number(f64::NAN);
    input.estimate = Some(value);
    assert_eq!(
        project_schedule_slot(input).expect("projection").estimate,
        None
    );
    value.drive_up_capacity = OptionalNumber::Number(57.0);
    value.reservable_capacity = OptionalNumber::Missing;
    input.estimate = Some(value);
    assert_eq!(
        project_schedule_slot(input).expect("projection").estimate,
        None
    );
}

/// Present empty factors remain distinct from an omitted factors field.
#[test]
fn retains_empty_estimate_factors() {
    let mut input = slot(None);
    let mut value = estimate();
    value.factors = Some(&[]);
    value.full_probability = OptionalNumber::Number(f64::INFINITY);
    value.sample_size = OptionalNumber::Null;
    input.estimate = Some(value);
    let estimate = project_schedule_slot(input)
        .expect("projection")
        .estimate
        .expect("estimate");
    assert_eq!(estimate.factors, Some(&[][..]));
    assert_eq!(estimate.full_probability, None);
    assert_eq!(estimate.sample_size, None);
}

/// Tide string, null, and finite guards match the current source predicates.
#[test]
fn projects_tide_optional_fields() {
    let mut input = slot(None);
    input.tide = Some(SlotTideInput {
        arrival_station_id: OptionalString::Null,
        arrival_water_level_m: OptionalNumber::Null,
        lowest_water_level_m: OptionalNumber::Number(f64::NAN),
        station_id: "9447659",
        water_level_m: NullableNumber::Number(-0.0),
    });
    let tide = project_schedule_slot(input)
        .expect("projection")
        .tide
        .expect("tide");
    assert_eq!(tide.arrival_station_id, None);
    assert_eq!(tide.arrival_water_level_m, Some(NullableNumber::Null));
    assert_eq!(tide.lowest_water_level_m, None);
}

/// Weather copies all six required nullable fields without synthesizing values.
#[test]
fn projects_complete_weather_shape() {
    let mut input = slot(None);
    input.weather = Some(SlotWeatherInput {
        cloud_cover_percent: NullableNumber::Null,
        high_temperature_c: NullableNumber::Number(20.0),
        precipitation_mm: NullableNumber::Number(0.0),
        temperature_c: NullableNumber::Number(15.0),
        wind_gust_kmh: NullableNumber::Number(f64::INFINITY),
        wind_speed_kmh: NullableNumber::Null,
    });
    let projection = project_schedule_slot(input).expect("projection");
    let json =
        String::from_utf8(projected_schedule_slot_json(&projection).expect("json")).expect("utf8");
    assert!(json.contains(
        r#""weather":{"cloudCoverPercent":null,"highTemperatureC":20,"precipitationMm":0,"temperatureC":15,"windGustKmh":null,"windSpeedKmh":null}"#
    ));
}

/// Outer schedule projection maps slots and retains finite freshness and valid range.
#[test]
fn projects_complete_schedule_response() {
    let slots = [slot(None), {
        let mut second = slot(None);
        second.wuid = "slot-2";
        second.time = 1_785_000_060.0;
        second
    }];
    let input = ScheduleResponseProjectionInput {
        schedule: PublicScheduleProjectionInput {
            date: "2026-08-31",
            key: "5-14-2026-08-31",
            mate_id: "14",
            slots: &slots,
            source_updated_at: OptionalNumber::Number(1_784_999_999.0),
            terminal_id: "5",
            valid_range: Some(ScheduleValidRange {
                from: 1_784_990_000.0,
                to: 1_785_090_000.0,
            }),
        },
        timestamp: 1_785_000_000.0,
    };
    let projection = project_schedule_response(input).expect("projection");
    assert_eq!(projection.schedule.slots.len(), 2);
    assert_eq!(projection.schedule.slots[1].wuid, "slot-2");
    assert_eq!(
        projection.schedule.source_updated_at,
        Some(NullableNumber::Number(1_784_999_999.0))
    );
    let json = String::from_utf8(projected_schedule_response_json(&projection).expect("json"))
        .expect("utf8");
    assert!(json.contains(r#""validRange":{"from":1784990000,"to":1785090000}"#));
    assert!(json.contains(r#""sourceUpdatedAt":1784999999"#));
}

/// Outer freshness preserves null and omits missing or nonfinite values.
#[test]
fn projects_schedule_source_freshness_guard() {
    let slots = [slot(None)];
    // vary only the optional source freshness input
    let build = |source_updated_at| ScheduleResponseProjectionInput {
        schedule: PublicScheduleProjectionInput {
            date: "2026-08-31",
            key: "5-14-2026-08-31",
            mate_id: "14",
            slots: &slots,
            source_updated_at,
            terminal_id: "5",
            valid_range: None,
        },
        timestamp: 1_785_000_000.0,
    };
    let explicit_null = project_schedule_response(build(OptionalNumber::Null))
        .expect("projection")
        .schedule
        .source_updated_at;
    let missing = project_schedule_response(build(OptionalNumber::Missing))
        .expect("projection")
        .schedule
        .source_updated_at;
    let nonfinite = project_schedule_response(build(OptionalNumber::Number(f64::NAN)))
        .expect("projection")
        .schedule
        .source_updated_at;
    assert_eq!(explicit_null, Some(NullableNumber::Null));
    assert_eq!(missing, None);
    assert_eq!(nonfinite, None);
}

/// The bounded serializer follows current object insertion and omission semantics.
#[test]
fn serializes_the_supported_subset() {
    let mut input = slot(Some(crossing()));
    input.arrival_time = OptionalNumber::Number(1_785_003_600.0);
    input.vessel.is_at_dock = OptionalBoolean::Boolean(true);
    input.vessel.scheduled_departure_time = OptionalNumber::Number(1_785_000_000.0);
    let crossing = input.crossing.as_mut().expect("crossing");
    crossing.capacity_report_updated_at = OptionalNumber::Number(1_784_999_999.0);
    crossing.vessel_id = OptionalString::Null;
    let projection = project_schedule_slot(input).expect("projection");
    let json = projected_schedule_slot_json(&projection).expect("json");
    let text = String::from_utf8(json).expect("utf8");
    assert_eq!(
        text,
        r#"{"allowsPassengers":true,"allowsVehicles":true,"hasPassed":false,"mateId":"14","time":1785000000,"vessel":{"abbreviation":"SUQ","id":"75","name":"Suquamish","speed":18,"tallVehicleCapacity":60,"vehicleCapacity":120,"vesselWatchUrl":"https://ferry.fyi/vessels/75","isAtDock":true,"scheduledDepartureTime":1785000000},"wuid":"slot-1","arrivalTime":1785003600,"crossing":{"arrivalId":"14","departureDelta":null,"departureId":"5","departureTime":1785000000,"driveUpCapacity":57,"hasDriveUp":true,"hasReservations":false,"isCancelled":false,"reservableCapacity":0,"totalCapacity":141,"capacityReportUpdatedAt":1784999999,"vesselId":null}}"#
    );
}

/// JSON output uses null for required nonfinite values like `JSON.stringify`.
#[test]
fn serializes_required_nonfinite_numbers_as_null() {
    let mut input = slot(Some(crossing()));
    input.vessel.speed = f64::NAN;
    let crossing = input.crossing.as_mut().expect("crossing");
    crossing.departure_time = f64::NEG_INFINITY;
    let projection = project_schedule_slot(input).expect("projection");
    let json = projected_schedule_slot_json(&projection).expect("json");
    let text = String::from_utf8(json).expect("utf8");
    assert!(text.contains(r#""speed":null"#));
    assert!(text.contains(r#""departureTime":null"#));
}
