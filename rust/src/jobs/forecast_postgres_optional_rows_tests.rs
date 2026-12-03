use std::collections::BTreeMap;

use super::*;
use crate::jobs::{
    forecast_historical_candidates::ForecastLocalCalendar,
    forecast_source_demand_calendar::{
        DemandCalendarInput, DemandCalendarTime, get_demand_calendar_profile,
    },
};

const FIXTURE_TIME: i32 = 1_783_771_200;

/// encode exact binary64 values without hiding NaN or rounded large counts.
fn bits(value: f64) -> String {
    format!("{:016x}", value.to_bits())
}

/// spell a recognized event type using its exact TypeScript literal.
const fn event_type_name(event_type: DemandCalendarEventType) -> &'static str {
    match event_type {
        DemandCalendarEventType::SchoolBreak => "school-break",
        DemandCalendarEventType::Sports => "sports",
        DemandCalendarEventType::SummerWeekend => "summer-weekend",
    }
}

/// compare recognized events and their downstream pressure with the TypeScript source.
#[test]
fn optional_rows_differential_protocol() {
    let demand = decode_forecast_postgres_demand_rows(vec![
        ForecastPostgresDemandRow {
            ends_at: FIXTURE_TIME + 300,
            event_type: "ignored-new-event".to_owned(),
            pressure: 0.35,
            starts_at: FIXTURE_TIME - 600,
            title: "ignored".to_owned(),
        },
        ForecastPostgresDemandRow {
            ends_at: FIXTURE_TIME + 400,
            event_type: "school-break".to_owned(),
            pressure: 0.2,
            starts_at: FIXTURE_TIME - 600,
            title: "first school".to_owned(),
        },
        ForecastPostgresDemandRow {
            ends_at: FIXTURE_TIME + 401,
            event_type: "sports".to_owned(),
            pressure: f64::NAN,
            starts_at: FIXTURE_TIME - 500,
            title: "Seattle Storm".to_owned(),
        },
        ForecastPostgresDemandRow {
            ends_at: FIXTURE_TIME + 402,
            event_type: "summer-weekend".to_owned(),
            pressure: -0.0,
            starts_at: FIXTURE_TIME - 499,
            title: String::new(),
        },
    ]);
    let local = ForecastLocalCalendar::new(2026, 7, 11, 12).expect("fixture date");
    let profile = get_demand_calendar_profile(DemandCalendarInput {
        arrival_id: "14",
        departure_id: "5",
        events: &demand,
        time: DemandCalendarTime::valid(f64::from(FIXTURE_TIME), local),
    });
    let calibrations = decode_forecast_postgres_calibration_rows(vec![
        ForecastPostgresCalibrationRow {
            daypart: "morning".to_owned(),
            full_bias: 1.125,
            year: 2026,
        },
        ForecastPostgresCalibrationRow {
            daypart: "future-daypart".to_owned(),
            full_bias: 9.0,
            year: 2026,
        },
        ForecastPostgresCalibrationRow {
            daypart: "morning".to_owned(),
            full_bias: 0.875,
            year: 2025,
        },
        ForecastPostgresCalibrationRow {
            daypart: "all".to_owned(),
            full_bias: f64::NAN,
            year: 2024,
        },
    ]);
    let mut newest = BTreeMap::new();
    // reproduce the accepted first-row-per-daypart transition after SQL ordering
    for row in calibrations {
        newest.entry(row.daypart).or_insert(row);
    }
    println!("forecast postgres optional rows oracle begin");
    println!(
        "demand;{};{};{};{};{};{};{};{};{}",
        demand.len(),
        event_type_name(demand[0].event_type),
        demand[0].starts_at,
        demand[0].ends_at,
        bits(demand[0].pressure),
        demand[0].title,
        bits(profile.school_break_pressure),
        bits(profile.sports_event_pressure),
        bits(profile.total_pressure),
    );
    println!(
        "calibration;{};{};{};{};{}",
        newest.len(),
        newest[&ForecastCalibrationDaypart::Morning].year,
        bits(newest[&ForecastCalibrationDaypart::Morning].value.unwrap()),
        newest[&ForecastCalibrationDaypart::All].year,
        bits(newest[&ForecastCalibrationDaypart::All].value.unwrap()),
    );
    println!(
        "aggregates;{};{};{};{}",
        bits(
            decode_forecast_postgres_history_count(&[ForecastPostgresCountRow { count: i64::MAX }])
                .unwrap()
        ),
        bits(
            decode_forecast_postgres_history_minimum(&[ForecastPostgresRangeRow {
                value: Some(i32::MIN),
            }])
            .unwrap()
            .unwrap()
        ),
        bits(
            decode_forecast_postgres_history_maximum(&[ForecastPostgresRangeRow {
                value: Some(i32::MAX),
            }])
            .unwrap()
            .unwrap()
        ),
        decode_forecast_postgres_history_minimum(&[ForecastPostgresRangeRow { value: None }])
            .unwrap()
            .is_none(),
    );
    println!("forecast postgres optional rows oracle end");
}

/// reject zero or multiple aggregate rows without choosing a fallback value.
#[test]
fn aggregate_cardinality_is_exact() {
    assert_eq!(
        decode_forecast_postgres_history_count(&[]),
        Err(ForecastPostgresOptionalError::AggregateCardinality {
            kind: ForecastPostgresAggregateKind::HistoryCount,
            observed: 0,
        })
    );
    assert_eq!(
        decode_forecast_postgres_history_maximum(&[
            ForecastPostgresRangeRow { value: None },
            ForecastPostgresRangeRow { value: Some(1) },
        ]),
        Err(ForecastPostgresOptionalError::AggregateCardinality {
            kind: ForecastPostgresAggregateKind::HistoryMaximum,
            observed: 2,
        })
    );
}
