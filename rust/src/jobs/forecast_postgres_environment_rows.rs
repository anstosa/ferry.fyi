//! Decode forecast weather, adjustment-rule, and tide PostgreSQL row values.

use crate::jobs::{
    forecast_schedule_environment_reads::{OwnedTideForecastRow, OwnedWeatherAdjustmentRule},
    forecast_weather_capacity_adjustment::{HeldWeatherConditions, HeldWeatherForecastRow},
};

/// Carry the `int4`, nullable `float8` weather columns consumed by forecast calculation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastPostgresWeatherRow {
    pub cloud_cover_percent: Option<f64>,
    pub forecast_for: i32,
    pub precipitation_mm: Option<f64>,
    pub temperature_c: Option<f64>,
    pub wind_gust_kmh: Option<f64>,
    pub wind_speed_kmh: Option<f64>,
}

/// Carry the non-null adjustment columns without narrowing persisted string values.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastPostgresWeatherRuleRow {
    pub adjustment_spaces: f64,
    pub capacity_type: String,
    pub is_enabled: bool,
    pub max_adjustment_spaces: f64,
    pub sample_size: i32,
    pub weather_bucket: String,
}

/// Carry the `int4`, `varchar`, and nullable `float8` tide projection.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastPostgresTideRow {
    pub forecast_for: i32,
    pub station_id: String,
    pub water_level_m: Option<f64>,
}

/// Project weather rows without filtering, sorting, or resolving duplicate hours.
pub fn decode_forecast_postgres_weather_rows(
    rows: Vec<ForecastPostgresWeatherRow>,
) -> Vec<HeldWeatherForecastRow> {
    rows.into_iter()
        .map(|row| HeldWeatherForecastRow {
            forecast_for_seconds: f64::from(row.forecast_for),
            weather: HeldWeatherConditions {
                cloud_cover_percent: row.cloud_cover_percent,
                precipitation_mm: row.precipitation_mm,
                temperature_c: row.temperature_c,
                wind_gust_kmh: row.wind_gust_kmh,
                wind_speed_kmh: row.wind_speed_kmh,
            },
        })
        .collect()
}

/// Own adjustment rows without interpreting buckets or capacity-type strings.
pub fn decode_forecast_postgres_weather_rule_rows(
    rows: Vec<ForecastPostgresWeatherRuleRow>,
) -> Vec<OwnedWeatherAdjustmentRule> {
    rows.into_iter()
        .map(|row| OwnedWeatherAdjustmentRule {
            adjustment_spaces: row.adjustment_spaces,
            capacity_type: row.capacity_type,
            is_enabled: row.is_enabled,
            max_adjustment_spaces: row.max_adjustment_spaces,
            sample_size: f64::from(row.sample_size),
            weather_bucket: row.weather_bucket,
        })
        .collect()
}

/// Own tide rows without filtering, sorting, or resolving duplicate hours.
pub fn decode_forecast_postgres_tide_rows(
    rows: Vec<ForecastPostgresTideRow>,
) -> Vec<OwnedTideForecastRow> {
    rows.into_iter()
        .map(|row| OwnedTideForecastRow {
            forecast_for_seconds: f64::from(row.forecast_for),
            station_id: row.station_id,
            water_level_m: row.water_level_m,
        })
        .collect()
}

#[cfg(test)]
#[path = "forecast_postgres_environment_rows_tests.rs"]
mod tests;
