use super::*;
use crate::jobs::forecast_live_crossing::{ForecastLiveCrossing, LiveCrossingValue::Value};

const NOW: f64 = 1_750_000_000.0;

/// Construct one generated full, fresh, established report projection.
fn crossing() -> ForecastLiveCrossing {
    ForecastLiveCrossing {
        arrival_id: "17".to_owned(),
        departure_delta: None,
        departure_id: "11".to_owned(),
        departure_time: NOW + 900.0,
        drive_up_capacity: Value(120.0),
        capacity_report_updated_at: Some(Some(NOW - 60.0)),
        has_drive_up: Value(true),
        has_reservations: Value(false),
        is_cancelled: Value(false),
        reservable_capacity: Value(0.0),
        total_capacity: Value(120.0),
        vessel_id: None,
        vessel_name: None,
    }
}

/// Return the stable protocol token for one report-selection branch.
const fn selection_token(selection: ForecastScheduleReportSelection) -> &'static str {
    match selection {
        ForecastScheduleReportSelection::Absent => "absent",
        ForecastScheduleReportSelection::Reported => "reported",
        ForecastScheduleReportSelection::Suppressed => "suppressed",
    }
}

/// Print every outer-loop edge case for the actual TypeScript differential.
#[test]
fn report_selection_differential_corpus() {
    let base = crossing();
    let stale = ForecastLiveCrossing {
        capacity_report_updated_at: Some(Some(NOW - 1_801.0)),
        ..base.clone()
    };
    let zero_update = ForecastLiveCrossing {
        capacity_report_updated_at: Some(Some(0.0)),
        ..base.clone()
    };
    let null_update = ForecastLiveCrossing {
        capacity_report_updated_at: Some(None),
        ..base.clone()
    };
    let missing_update = ForecastLiveCrossing {
        capacity_report_updated_at: None,
        ..base.clone()
    };
    let infinite_update = ForecastLiveCrossing {
        capacity_report_updated_at: Some(Some(f64::INFINITY)),
        ..base.clone()
    };
    let partial = ForecastLiveCrossing {
        drive_up_capacity: Value(119.0),
        capacity_report_updated_at: Some(Some(NOW - 1_801.0)),
        ..base.clone()
    };
    let cancelled = ForecastLiveCrossing {
        is_cancelled: Value(true),
        capacity_report_updated_at: Some(Some(NOW - 1_801.0)),
        ..base.clone()
    };
    let nan_capacity = ForecastLiveCrossing {
        drive_up_capacity: Value(f64::NAN),
        capacity_report_updated_at: Some(Some(NOW - 1_801.0)),
        ..base.clone()
    };
    let nan_reserve = ForecastLiveCrossing {
        reservable_capacity: Value(f64::NAN),
        capacity_report_updated_at: Some(Some(NOW - 1_801.0)),
        ..base.clone()
    };
    let cases = [
        (
            "absent-on",
            None,
            CapacityReportingGate::On,
            NOW + 900.0,
            120.0,
            Some(NOW - 7_200.0),
            false,
        ),
        (
            "on-fresh-established",
            Some(&base),
            CapacityReportingGate::On,
            NOW + 900.0,
            120.0,
            Some(NOW - 7_200.0),
            false,
        ),
        (
            "on-stale-established",
            Some(&stale),
            CapacityReportingGate::On,
            NOW + 900.0,
            120.0,
            Some(NOW - 7_200.0),
            false,
        ),
        (
            "on-never-started",
            Some(&base),
            CapacityReportingGate::On,
            NOW + 900.0,
            120.0,
            None,
            false,
        ),
        (
            "on-nan-start",
            Some(&base),
            CapacityReportingGate::On,
            NOW + 900.0,
            120.0,
            Some(f64::NAN),
            false,
        ),
        (
            "on-infinite-start",
            Some(&base),
            CapacityReportingGate::On,
            NOW + 900.0,
            120.0,
            Some(f64::INFINITY),
            false,
        ),
        (
            "off-early-no-history",
            Some(&base),
            CapacityReportingGate::Off,
            NOW + 5.0 * 3_600.0,
            120.0,
            Some(NOW - 7_200.0),
            false,
        ),
        (
            "off-early-history",
            Some(&base),
            CapacityReportingGate::Off,
            NOW + 5.0 * 3_600.0,
            120.0,
            Some(NOW - 7_200.0),
            true,
        ),
        (
            "off-stale-no-history",
            Some(&stale),
            CapacityReportingGate::Off,
            NOW + 900.0,
            120.0,
            Some(NOW - 7_200.0),
            false,
        ),
        (
            "off-stale-history",
            Some(&stale),
            CapacityReportingGate::Off,
            NOW + 900.0,
            120.0,
            Some(NOW - 7_200.0),
            true,
        ),
        (
            "off-four-hours",
            Some(&base),
            CapacityReportingGate::Off,
            NOW + 4.0 * 3_600.0,
            120.0,
            Some(NOW - 7_200.0),
            true,
        ),
        (
            "on-partial-stale",
            Some(&partial),
            CapacityReportingGate::On,
            NOW + 900.0,
            120.0,
            Some(NOW - 7_200.0),
            true,
        ),
        (
            "on-cancelled-stale",
            Some(&cancelled),
            CapacityReportingGate::On,
            NOW + 900.0,
            120.0,
            Some(NOW - 7_200.0),
            true,
        ),
        (
            "on-passed",
            Some(&stale),
            CapacityReportingGate::On,
            NOW - 1.0,
            120.0,
            Some(NOW - 7_200.0),
            true,
        ),
        (
            "on-exact-now",
            Some(&stale),
            CapacityReportingGate::On,
            NOW,
            120.0,
            Some(NOW - 7_200.0),
            true,
        ),
        (
            "on-nan-slot-time",
            Some(&stale),
            CapacityReportingGate::On,
            f64::NAN,
            120.0,
            Some(NOW - 7_200.0),
            true,
        ),
        (
            "on-nan-capacity",
            Some(&nan_capacity),
            CapacityReportingGate::On,
            NOW + 900.0,
            120.0,
            Some(NOW - 7_200.0),
            true,
        ),
        (
            "on-nan-reserve",
            Some(&nan_reserve),
            CapacityReportingGate::On,
            NOW + 900.0,
            120.0,
            Some(NOW - 7_200.0),
            true,
        ),
        (
            "on-nan-total",
            Some(&stale),
            CapacityReportingGate::On,
            NOW + 900.0,
            f64::NAN,
            Some(NOW - 7_200.0),
            true,
        ),
        (
            "on-zero-update",
            Some(&zero_update),
            CapacityReportingGate::On,
            NOW + 900.0,
            120.0,
            Some(-0.0),
            false,
        ),
        (
            "on-null-update",
            Some(&null_update),
            CapacityReportingGate::On,
            NOW + 900.0,
            120.0,
            Some(NOW - 7_200.0),
            false,
        ),
        (
            "on-missing-update",
            Some(&missing_update),
            CapacityReportingGate::On,
            NOW + 900.0,
            120.0,
            Some(NOW - 7_200.0),
            false,
        ),
        (
            "on-infinite-update",
            Some(&infinite_update),
            CapacityReportingGate::On,
            NOW + 900.0,
            120.0,
            Some(NOW - 7_200.0),
            false,
        ),
    ];

    println!("forecast report selection corpus begin");
    // retain source order so the checker can compare complete protocol lines
    for (name, crossing, gate, slot_time_seconds, total_capacity, started, history) in cases {
        let result = select_forecast_schedule_report(ForecastScheduleReportSelectionInput {
            baseline_historical_present: history,
            capacity_reporting_started_at_seconds: started,
            crossing,
            gate,
            now_seconds: NOW,
            slot_time_seconds,
            total_capacity,
        });
        println!(
            "{};{};{};{};{};{}",
            name,
            result.live_is_uninformative,
            selection_token(result.selection),
            result.all_open.accepted_rows,
            result.all_open.suppressed_rows,
            result.all_open.stale_rows,
        );
    }
    println!("forecast report selection corpus end");
}

/// Lock telemetry exclusivity and report identity independently of the differential.
#[test]
fn report_selection_deltas_are_exclusive() {
    let current = crossing();
    let accepted = select_forecast_schedule_report(ForecastScheduleReportSelectionInput {
        baseline_historical_present: false,
        capacity_reporting_started_at_seconds: Some(NOW - 7_200.0),
        crossing: Some(&current),
        gate: CapacityReportingGate::On,
        now_seconds: NOW,
        slot_time_seconds: NOW + 900.0,
        total_capacity: 120.0,
    });
    assert_eq!(
        accepted.selection,
        ForecastScheduleReportSelection::Reported
    );
    assert_eq!(accepted.all_open.accepted_rows, 1);
    assert_eq!(accepted.all_open.suppressed_rows, 0);
    assert_eq!(accepted.all_open.stale_rows, 0);
}

/// Missing drive-up is unordered in comparisons while explicit null coerces to zero.
#[test]
fn null_and_missing_drive_follow_distinct_stateful_and_telemetry_guards() {
    use crate::jobs::forecast_live_crossing::LiveCrossingValue::{Missing, Null};

    let select = |crossing, gate| {
        select_forecast_schedule_report(ForecastScheduleReportSelectionInput {
            baseline_historical_present: false,
            capacity_reporting_started_at_seconds: None,
            crossing: Some(crossing),
            gate,
            now_seconds: NOW,
            slot_time_seconds: NOW + 900.0,
            total_capacity: 120.0,
        })
    };
    let nil = ForecastLiveCrossing {
        drive_up_capacity: Null,
        reservable_capacity: Missing,
        is_cancelled: Null,
        ..crossing()
    };
    let omitted = ForecastLiveCrossing {
        drive_up_capacity: Missing,
        ..nil.clone()
    };
    let nil_on = select(&nil, CapacityReportingGate::On);
    let missing_on = select(&omitted, CapacityReportingGate::On);
    let missing_off = select(&omitted, CapacityReportingGate::Off);
    assert_eq!(nil_on.selection, ForecastScheduleReportSelection::Reported);
    assert_eq!(
        missing_on.selection,
        ForecastScheduleReportSelection::Suppressed
    );
    assert_eq!(
        missing_off.selection,
        ForecastScheduleReportSelection::Reported
    );
    assert_eq!(
        missing_on.all_open,
        ForecastAllOpenTelemetryDelta::default()
    );
}
