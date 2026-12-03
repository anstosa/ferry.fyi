//! Decode optional forecast tables and route aggregates from PostgreSQL row values.

use crate::jobs::{
    forecast_schedule_read_prepare::{ForecastCalibrationDaypart, ForecastCalibrationReadValue},
    forecast_source_demand_calendar::{DemandCalendarEvent, DemandCalendarEventType},
};

/// carry only demand-event columns consumed by forecast calculation.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastPostgresDemandRow {
    pub ends_at: i32,
    pub event_type: String,
    pub pressure: f64,
    pub starts_at: i32,
    pub title: String,
}

/// carry only calibration columns consumed after route and order selection.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastPostgresCalibrationRow {
    pub daypart: String,
    pub full_bias: f64,
    pub year: i32,
}

/// carry PostgreSQL `COUNT(*)` after the driver decodes its signed integer value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastPostgresCountRow {
    pub count: i64,
}

/// carry a nullable aggregate over the source `INTEGER` departure-time column.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastPostgresRangeRow {
    pub value: Option<i32>,
}

/// name the independently settled aggregate whose cardinality was invalid.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPostgresAggregateKind {
    HistoryCount,
    HistoryMaximum,
    HistoryMinimum,
}

/// reject a PostgreSQL aggregate response that cannot come from one aggregate query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPostgresOptionalError {
    AggregateCardinality {
        kind: ForecastPostgresAggregateKind,
        observed: usize,
    },
}

/// lower recognized demand-event variants without changing their database order.
pub fn decode_forecast_postgres_demand_rows(
    rows: Vec<ForecastPostgresDemandRow>,
) -> Vec<DemandCalendarEvent> {
    rows.into_iter()
        .filter_map(|row| {
            let event_type = match row.event_type.as_str() {
                "school-break" => DemandCalendarEventType::SchoolBreak,
                "sports" => DemandCalendarEventType::Sports,
                "summer-weekend" => DemandCalendarEventType::SummerWeekend,
                // every source consumer ignores unrecognized event-type strings
                _ => return None,
            };
            Some(DemandCalendarEvent {
                ends_at: f64::from(row.ends_at),
                event_type,
                pressure: row.pressure,
                starts_at: f64::from(row.starts_at),
                title: row.title,
            })
        })
        .collect()
}

/// lower recognized dayparts without sorting or resolving newest-wins duplicates.
pub fn decode_forecast_postgres_calibration_rows(
    rows: Vec<ForecastPostgresCalibrationRow>,
) -> Vec<ForecastCalibrationReadValue<Option<f64>>> {
    rows.into_iter()
        .filter_map(|row| {
            let daypart = match row.daypart.as_str() {
                "all" => ForecastCalibrationDaypart::All,
                "evening" => ForecastCalibrationDaypart::Evening,
                "midday" => ForecastCalibrationDaypart::Midday,
                "morning" => ForecastCalibrationDaypart::Morning,
                "overnight" => ForecastCalibrationDaypart::Overnight,
                // source lookup never requests an unrecognized map key
                _ => return None,
            };
            Some(ForecastCalibrationReadValue {
                daypart,
                year: row.year,
                value: Some(row.full_bias),
            })
        })
        .collect()
}

/// decode the only row produced by the independent `COUNT(*)` query.
pub fn decode_forecast_postgres_history_count(
    rows: &[ForecastPostgresCountRow],
) -> Result<f64, ForecastPostgresOptionalError> {
    let [row] = rows else {
        return Err(ForecastPostgresOptionalError::AggregateCardinality {
            kind: ForecastPostgresAggregateKind::HistoryCount,
            observed: rows.len(),
        });
    };
    // javascript receives the Sequelize count as one binary64 number
    Ok(row.count as f64)
}

/// decode the only nullable row produced by the independent minimum query.
pub fn decode_forecast_postgres_history_minimum(
    rows: &[ForecastPostgresRangeRow],
) -> Result<Option<f64>, ForecastPostgresOptionalError> {
    decode_range(rows, ForecastPostgresAggregateKind::HistoryMinimum)
}

/// decode the only nullable row produced by the independent maximum query.
pub fn decode_forecast_postgres_history_maximum(
    rows: &[ForecastPostgresRangeRow],
) -> Result<Option<f64>, ForecastPostgresOptionalError> {
    decode_range(rows, ForecastPostgresAggregateKind::HistoryMaximum)
}

/// share exact aggregate cardinality and `INTEGER` conversion for minimum and maximum.
fn decode_range(
    rows: &[ForecastPostgresRangeRow],
    kind: ForecastPostgresAggregateKind,
) -> Result<Option<f64>, ForecastPostgresOptionalError> {
    let [row] = rows else {
        return Err(ForecastPostgresOptionalError::AggregateCardinality {
            kind,
            observed: rows.len(),
        });
    };
    Ok(row.value.map(f64::from))
}

#[cfg(test)]
#[path = "forecast_postgres_optional_rows_tests.rs"]
mod tests;
