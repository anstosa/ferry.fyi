use super::*;

use crate::contract::{Slot, Vessel, VesselInfo};

const ORACLE_BEGIN: &str = "forecast exact cache identity begin";
const ORACLE_END: &str = "forecast exact cache identity end";

/// Construct an unrelated generated vessel that must survive forecast application.
fn vessel() -> Vessel {
    Vessel {
        abbreviation: "v".to_owned(),
        arriving_terminal_id: None,
        departing_terminal_id: None,
        beam: "beam".to_owned(),
        class_id: "class".to_owned(),
        departed_time: None,
        departure_delta: None,
        scheduled_departure_time: None,
        gps_delay: None,
        docked_time: None,
        estimated_arrival_time: None,
        has_car_deck_restroom: false,
        has_elevator: false,
        has_galley: false,
        has_restroom: false,
        has_wi_fi: false,
        heading: None,
        horsepower: 0.0,
        id: "vessel".to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: None,
            crossing: None,
        },
        is_ada_accessible: false,
        is_at_dock: None,
        length: None,
        location: None,
        max_clearance: 0.0,
        mmsi: None,
        name: "vessel".to_owned(),
        passenger_capacity: 0.0,
        speed: 0.0,
        tall_vehicle_capacity: 0.0,
        vessel_watch_url: "watch".to_owned(),
        vehicle_capacity: 0.0,
        weight: 0.0,
        year_built: 0.0,
        year_rebuilt: None,
    }
}

/// Construct one complete generated estimate identified by its drive-up marker.
fn estimate(marker: f64) -> CrossingEstimate {
    CrossingEstimate {
        confidence: None,
        drive_up_capacity: marker,
        factors: None,
        full_probability: None,
        full_risk: None,
        reservable_capacity: None,
        route_class: None,
        sample_size: None,
        source: None,
    }
}

/// Construct one generated tide identified by its departure water marker.
fn tide(marker: f64) -> SlotTide {
    SlotTide {
        arrival_station_id: None,
        arrival_water_level_m: None,
        lowest_water_level_m: None,
        station_id: "tide".to_owned(),
        water_level_m: Some(marker),
    }
}

/// Construct one generated weather value identified by its temperature marker.
fn weather(marker: f64) -> SlotWeather {
    SlotWeather {
        cloud_cover_percent: None,
        high_temperature_c: None,
        precipitation_mm: None,
        temperature_c: Some(marker),
        wind_gust_kmh: None,
        wind_speed_kmh: None,
    }
}

/// Construct a canonical generated slot with unrelated fields fixed as sentinels.
fn slot(time: f64, marker: Option<f64>) -> Slot {
    Slot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: Some(42.0),
        cancellation_reason: None,
        crossing: None,
        estimate: marker.map(estimate),
        has_passed: false,
        mate_id: "keep".to_owned(),
        time,
        vessel: vessel(),
        vessel_position: Some(0.25),
        tide: marker.map(tide),
        weather: marker.map(weather),
        wuid: "wuid".to_owned(),
    }
}

/// Construct one canonical schedule with exact nested revision shape.
fn schedule(key: &str, revision: Option<Option<f64>>, slots: Vec<Slot>) -> Schedule {
    Schedule {
        date: "2026-07-05".to_owned(),
        key: key.to_owned(),
        valid_range: None,
        slots,
        terminal_id: "schedule-keep".to_owned(),
        mate_id: "14".to_owned(),
        source_updated_at: revision,
    }
}

/// Construct one forecast-only snapshot from numeric markers.
fn snapshot(
    key: &str,
    revision: Option<Option<f64>>,
    slots: &[(f64, Option<f64>)],
) -> ExactForecastScheduleSnapshot {
    ExactForecastScheduleSnapshot {
        key: key.to_owned(),
        slots: slots
            .iter()
            .map(|(time, marker)| ExactForecastSlotSnapshot {
                estimate_capacity: None,
                estimate: marker.map(estimate),
                tide: marker.map(tide),
                time: *time,
                weather: marker.map(weather),
            })
            .collect(),
        source_updated_at: revision,
    }
}

/// Encode omitted, null and numeric JavaScript values without losing signed zero.
fn number(value: Option<Option<f64>>) -> String {
    match value {
        None => "u".to_owned(),
        Some(None) => "n".to_owned(),
        Some(Some(value)) if value.is_nan() => "nan".to_owned(),
        Some(Some(f64::INFINITY)) => "+inf".to_owned(),
        Some(Some(f64::NEG_INFINITY)) => "-inf".to_owned(),
        Some(Some(value)) if value == 0.0 && value.is_sign_negative() => "-z".to_owned(),
        Some(Some(0.0)) => "+z".to_owned(),
        Some(Some(value)) => format!("{:016x}", value.to_bits()),
    }
}

/// Encode an optional forecast number as JavaScript undefined or a numeric token.
fn optional_number(value: Option<f64>) -> String {
    number(value.map(Some))
}

/// Encode one canonical generated schedule after snapshot application.
fn encode_schedule(schedule: &Schedule) -> String {
    let mut fields = vec![
        schedule.key.clone(),
        number(schedule.source_updated_at),
        schedule.terminal_id.clone(),
    ];
    // preserve source slot order and all three independently optional forecast fields
    for slot in &schedule.slots {
        fields.push(
            [
                optional_number(Some(slot.time)),
                optional_number(slot.estimate.as_ref().map(|value| value.drive_up_capacity)),
                optional_number(slot.tide.as_ref().and_then(|value| value.water_level_m)),
                optional_number(slot.weather.as_ref().and_then(|value| value.temperature_c)),
                slot.mate_id.clone(),
            ]
            .join(","),
        );
    }
    fields.join(";")
}

/// Encode one captured snapshot with the same synthetic unrelated labels as Node.
fn encode_snapshot(snapshot: &ExactForecastScheduleSnapshot) -> String {
    let mut fields = vec![
        snapshot.key.clone(),
        number(snapshot.source_updated_at),
        "snapshot".to_owned(),
    ];
    // captured slots remain source-ordered with exact optional values
    for slot in &snapshot.slots {
        fields.push(
            [
                optional_number(Some(slot.time)),
                optional_number(slot.estimate.as_ref().map(|value| value.drive_up_capacity)),
                optional_number(slot.tide.as_ref().and_then(|value| value.water_level_m)),
                optional_number(slot.weather.as_ref().and_then(|value| value.temperature_c)),
                "slot".to_owned(),
            ]
            .join(","),
        );
    }
    fields.join(";")
}

/// Apply one case and emit its complete canonical schedule state.
fn apply_case(name: &str, mut live: Schedule, snapshots: Vec<ExactForecastScheduleSnapshot>) {
    apply_exact_forecast_snapshots(std::slice::from_mut(&mut live), &snapshots);
    println!("{name};{}", encode_schedule(&live));
}

/// Match actual TypeScript capture, strict revision and Map identity cases byte for byte.
#[test]
fn exact_cache_identity_oracle() {
    println!("{ORACLE_BEGIN}");
    let captured = capture_exact_forecast_snapshots(&[
        schedule("capture-u", None, vec![slot(f64::NAN, Some(1.0))]),
        schedule("capture-n", Some(None), vec![slot(-0.0, None)]),
        schedule(
            "capture-z",
            Some(Some(-0.0)),
            vec![slot(f64::INFINITY, Some(3.0))],
        ),
    ]);
    // capture output retains source schedule order
    for snapshot in &captured {
        println!("capture;{}", encode_snapshot(snapshot));
    }
    apply_case(
        "matching",
        schedule(
            "route",
            Some(Some(12.0)),
            vec![slot(100.0, Some(1.0)), slot(200.0, Some(2.0))],
        ),
        vec![snapshot("route", Some(Some(12.0)), &[(100.0, Some(9.0))])],
    );
    apply_case(
        "undefined-null",
        schedule("route", None, vec![slot(100.0, Some(1.0))]),
        vec![snapshot("route", Some(None), &[(100.0, Some(9.0))])],
    );
    apply_case(
        "null-clear",
        schedule("route", Some(None), vec![slot(100.0, Some(1.0))]),
        vec![snapshot("route", Some(None), &[(100.0, None)])],
    );
    apply_case(
        "nan-revision",
        schedule("route", Some(Some(f64::NAN)), vec![slot(100.0, Some(1.0))]),
        vec![snapshot(
            "route",
            Some(Some(f64::NAN)),
            &[(100.0, Some(9.0))],
        )],
    );
    apply_case(
        "signed-zero",
        schedule("route", Some(Some(0.0)), vec![slot(-0.0, Some(1.0))]),
        vec![snapshot("route", Some(Some(-0.0)), &[(0.0, Some(9.0))])],
    );
    apply_case(
        "nan-time-last-duplicates",
        schedule("route", Some(None), vec![slot(f64::NAN, Some(1.0))]),
        vec![
            snapshot("route", Some(None), &[(f64::NAN, Some(5.0))]),
            snapshot(
                "route",
                Some(None),
                &[(f64::NAN, Some(8.0)), (f64::NAN, Some(9.0))],
            ),
        ],
    );
    apply_case(
        "infinity",
        schedule(
            "route",
            Some(Some(f64::INFINITY)),
            vec![slot(f64::NEG_INFINITY, Some(1.0))],
        ),
        vec![snapshot(
            "route",
            Some(Some(f64::INFINITY)),
            &[(f64::NEG_INFINITY, Some(9.0))],
        )],
    );
    apply_case(
        "last-schedule-mismatch",
        schedule("route", Some(Some(4.0)), vec![slot(100.0, Some(1.0))]),
        vec![
            snapshot("route", Some(Some(4.0)), &[(100.0, Some(8.0))]),
            snapshot("route", Some(Some(5.0)), &[(100.0, Some(9.0))]),
        ],
    );
    apply_case(
        "missing",
        schedule("route", Some(Some(4.0)), vec![slot(100.0, Some(1.0))]),
        vec![snapshot("other", Some(Some(4.0)), &[(100.0, Some(9.0))])],
    );
    println!("{ORACLE_END}");
}

/// Guard exact revision equality separately from SameValueZero time equality.
#[test]
fn strict_revision_and_same_value_zero_are_distinct() {
    assert!(same_source_revision(None, None));
    assert!(same_source_revision(Some(None), Some(None)));
    assert!(same_source_revision(Some(Some(0.0)), Some(Some(-0.0))));
    assert!(!same_source_revision(None, Some(None)));
    assert!(!same_source_revision(
        Some(Some(f64::NAN)),
        Some(Some(f64::NAN)),
    ));
    assert_eq!(
        SameValueZeroNumber::new(f64::from_bits(0x7ff8_0000_0000_0001)),
        SameValueZeroNumber::new(f64::from_bits(0xfff8_0000_0000_0002)),
    );
    assert_eq!(
        SameValueZeroNumber::new(0.0),
        SameValueZeroNumber::new(-0.0)
    );
}

/// Reuse one winning schedule and slot index across distinct live objects.
#[test]
fn exact_snapshot_index_reuses_last_duplicate_winners() {
    let snapshots = vec![
        snapshot("route", Some(None), &[(100.0, Some(4.0))]),
        snapshot(
            "route",
            Some(None),
            &[(100.0, Some(8.0)), (100.0, Some(9.0))],
        ),
    ];
    let index = ExactForecastSnapshotIndex::new(&snapshots);
    let mut live = [
        schedule("route", Some(None), vec![slot(100.0, Some(1.0))]),
        schedule("route", Some(None), vec![slot(100.0, Some(2.0))]),
    ];

    // both live handles reuse the same last-winner slot index
    for schedule in &mut live {
        index.apply_to(schedule);
    }

    // the last duplicate schedule and sailing value win for every live handle
    for schedule in &live {
        assert_eq!(
            schedule.slots[0]
                .estimate
                .as_ref()
                .map(|value| value.drive_up_capacity),
            Some(9.0),
        );
        assert_eq!(
            schedule.slots[0]
                .tide
                .as_ref()
                .and_then(|value| value.water_level_m),
            Some(9.0),
        );
        assert_eq!(
            schedule.slots[0]
                .weather
                .as_ref()
                .and_then(|value| value.temperature_c),
            Some(9.0),
        );
    }
}

/// Expose generic patches without weakening duplicate or strict-revision identity.
#[test]
fn generic_patch_lookup_is_cloneable_empty_and_revision_exact() {
    let snapshots = vec![
        snapshot("route", Some(None), &[(0.0, Some(4.0))]),
        snapshot("route", Some(None), &[(0.0, Some(8.0)), (-0.0, Some(9.0))]),
        snapshot("empty", None, &[]),
        snapshot("zero-revision", Some(Some(-0.0)), &[(1.0, Some(7.0))]),
        snapshot("nan-revision", Some(Some(f64::NAN)), &[(1.0, Some(6.0))]),
    ];
    let index = ExactForecastSnapshotIndex::new(&snapshots);

    assert!(index.patch_for("missing", Some(None)).is_none());
    assert!(index.patch_for("route", None).is_none());
    assert!(
        index
            .patch_for("nan-revision", Some(Some(f64::NAN)))
            .is_none()
    );

    let patch = index
        .patch_for("route", Some(None))
        .expect("the last matching schedule snapshot should produce a patch");
    let cloned_patch = patch.clone();
    let forecast = cloned_patch
        .for_time(0.0)
        .expect("signed-zero time should select the last duplicate slot");
    assert_eq!(
        forecast
            .estimate
            .as_ref()
            .map(|value| value.drive_up_capacity),
        Some(9.0),
    );
    assert!(cloned_patch.for_time(2.0).is_none());

    let empty_patch = index
        .patch_for("empty", None)
        .expect("an exact empty snapshot remains a valid patch");
    assert!(empty_patch.for_time(f64::NAN).is_none());
    assert!(index.patch_for("zero-revision", Some(Some(0.0))).is_some());
}
