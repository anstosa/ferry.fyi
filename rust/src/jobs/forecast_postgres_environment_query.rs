//! build static PostgreSQL plans for forecast weather and tide reads

use super::{
    forecast_postgres_query::{
        ForecastPostgresBind, ForecastPostgresQuery, ForecastPostgresQueryKind,
    },
    forecast_schedule_environment_reads::{
        ScheduleTideRowsQuery, ScheduleWeatherRowsQuery, ScheduleWeatherRulesQuery,
    },
};

const WEATHER_FORECASTS_SQL: &str = "SELECT \"id\", \"cloudCoverPercent\", \"fetchedAt\", \"forecastFor\", \"latitude\", \"longitude\", \"precipitationMm\", \"provider\", \"temperatureC\", \"terminalId\", \"timezone\", \"windGustKmh\", \"windSpeedKmh\", \"createdAt\", \"updatedAt\" FROM \"WeatherForecasts\" AS \"WeatherForecast\" WHERE \"WeatherForecast\".\"fetchedAt\" >= $1::int4 AND \"WeatherForecast\".\"forecastFor\" = ANY($2::int4[]) AND \"WeatherForecast\".\"terminalId\" = $3::text";
const WEATHER_FORECASTS_IMPOSSIBLE_CUTOFF_SQL: &str = "SELECT \"id\", \"cloudCoverPercent\", \"fetchedAt\", \"forecastFor\", \"latitude\", \"longitude\", \"precipitationMm\", \"provider\", \"temperatureC\", \"terminalId\", \"timezone\", \"windGustKmh\", \"windSpeedKmh\", \"createdAt\", \"updatedAt\" FROM \"WeatherForecasts\" AS \"WeatherForecast\" WHERE \"WeatherForecast\".\"fetchedAt\" >= $1::int4 AND \"WeatherForecast\".\"forecastFor\" = ANY($2::int4[]) AND \"WeatherForecast\".\"terminalId\" = $3::text AND FALSE";
const WEATHER_RULES_SQL: &str = "SELECT \"id\", \"adjustmentSpaces\", \"arrivalId\", \"calculatedAt\", \"capacityType\", \"departureId\", \"effectSize\", \"isEnabled\", \"maxAdjustmentSpaces\", \"sampleSize\", \"weatherBucket\", \"createdAt\", \"updatedAt\" FROM \"WeatherCapacityAdjustments\" AS \"WeatherCapacityAdjustment\" WHERE \"WeatherCapacityAdjustment\".\"arrivalId\" = $1::text AND \"WeatherCapacityAdjustment\".\"departureId\" = $2::text";
const TIDE_FORECASTS_SQL: &str = "SELECT \"id\", \"datum\", \"fetchedAt\", \"forecastFor\", \"provider\", \"stationId\", \"terminalId\", \"timezone\", \"waterLevelM\", \"createdAt\", \"updatedAt\" FROM \"TideForecasts\" AS \"TideForecast\" WHERE \"TideForecast\".\"forecastFor\" = ANY($1::int4[]) AND \"TideForecast\".\"terminalId\" = $2::text";

/// select one of the three independent environment reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ForecastPostgresEnvironmentQueryInput<'a> {
    WeatherForecasts(ScheduleWeatherRowsQuery<'a>),
    WeatherRules(ScheduleWeatherRulesQuery<'a>),
    TideForecasts(ScheduleTideRowsQuery<'a>),
}

/// identify the invalid source number without erasing its array position.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPostgresEnvironmentNumericField {
    WeatherFetchedAtLowerBound,
    WeatherForecastHour(usize),
    TideForecastHour(usize),
}

/// reject clocks that Sequelize would emit as invalid unbound PostgreSQL tokens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPostgresEnvironmentQueryError {
    NonFinite(ForecastPostgresEnvironmentNumericField),
}

#[derive(Clone, Copy)]
enum ForecastHourSeries {
    Weather,
    Tide,
}

/// build one static parameterized environment read without performing I/O.
pub fn build_forecast_postgres_environment_query(
    input: ForecastPostgresEnvironmentQueryInput<'_>,
) -> Result<ForecastPostgresQuery, ForecastPostgresEnvironmentQueryError> {
    match input {
        ForecastPostgresEnvironmentQueryInput::WeatherForecasts(request) => {
            build_weather_forecasts_query(request)
        }
        ForecastPostgresEnvironmentQueryInput::WeatherRules(request) => Ok(ForecastPostgresQuery {
            kind: ForecastPostgresQueryKind::WeatherRules,
            sql: WEATHER_RULES_SQL,
            binds: vec![
                ForecastPostgresBind::Text(request.arrival_id.to_owned()),
                ForecastPostgresBind::Text(request.departure_id.to_owned()),
            ],
        }),
        ForecastPostgresEnvironmentQueryInput::TideForecasts(request) => {
            build_tide_forecasts_query(request)
        }
    }
}

/// preserve the source weather filters with an exact int4 cutoff and membership array.
fn build_weather_forecasts_query(
    request: ScheduleWeatherRowsQuery<'_>,
) -> Result<ForecastPostgresQuery, ForecastPostgresEnvironmentQueryError> {
    let (cutoff, impossible_cutoff) = normalize_weather_cutoff(request.fetched_at_gte_seconds)?;
    let hours = normalize_forecast_hours(request.forecast_hours, ForecastHourSeries::Weather)?;
    // preserve a complete statement when the finite cutoff proves an empty result
    let sql = if impossible_cutoff {
        WEATHER_FORECASTS_IMPOSSIBLE_CUTOFF_SQL
    } else {
        WEATHER_FORECASTS_SQL
    };
    Ok(ForecastPostgresQuery {
        kind: ForecastPostgresQueryKind::WeatherForecasts,
        sql,
        binds: vec![
            ForecastPostgresBind::Int4(cutoff),
            ForecastPostgresBind::Int4Array(hours),
            ForecastPostgresBind::Text(request.terminal_id.to_owned()),
        ],
    })
}

/// preserve the source tide filters with exact int4 membership.
fn build_tide_forecasts_query(
    request: ScheduleTideRowsQuery<'_>,
) -> Result<ForecastPostgresQuery, ForecastPostgresEnvironmentQueryError> {
    let hours = normalize_forecast_hours(request.forecast_hours, ForecastHourSeries::Tide)?;
    Ok(ForecastPostgresQuery {
        kind: ForecastPostgresQueryKind::TideForecasts,
        sql: TIDE_FORECASTS_SQL,
        binds: vec![
            ForecastPostgresBind::Int4Array(hours),
            ForecastPostgresBind::Text(request.terminal_id.to_owned()),
        ],
    })
}

/// convert a finite numeric lower bound into an index-compatible int4 cutoff.
fn normalize_weather_cutoff(
    value: f64,
) -> Result<(i32, bool), ForecastPostgresEnvironmentQueryError> {
    // reject the invalid bare tokens emitted by the source query generator
    if !value.is_finite() {
        return Err(ForecastPostgresEnvironmentQueryError::NonFinite(
            ForecastPostgresEnvironmentNumericField::WeatherFetchedAtLowerBound,
        ));
    }
    let cutoff = value.ceil();
    // clamp a tautological nonnull int4 lower bound to the lowest exact value
    if cutoff <= f64::from(i32::MIN) {
        return Ok((i32::MIN, false));
    }
    // retain the complete read while proving no int4 row can satisfy the cutoff
    if cutoff > f64::from(i32::MAX) {
        return Ok((i32::MAX, true));
    }
    Ok((cutoff as i32, false))
}

/// retain only finite source numbers that can equal an int4 column value.
fn normalize_forecast_hours(
    values: &[f64],
    series: ForecastHourSeries,
) -> Result<Vec<i32>, ForecastPostgresEnvironmentQueryError> {
    let mut hours = Vec::with_capacity(values.len());
    // preserve every matching source occurrence without sorting or deduplicating
    for (index, value) in values.iter().copied().enumerate() {
        // reject tokens that Sequelize would send as identifiers rather than numbers
        if !value.is_finite() {
            let field = match series {
                ForecastHourSeries::Weather => {
                    ForecastPostgresEnvironmentNumericField::WeatherForecastHour(index)
                }
                ForecastHourSeries::Tide => {
                    ForecastPostgresEnvironmentNumericField::TideForecastHour(index)
                }
            };
            return Err(ForecastPostgresEnvironmentQueryError::NonFinite(field));
        }
        // fractional and out-of-range numbers cannot equal a PostgreSQL int4
        if value.fract() != 0.0 || value < f64::from(i32::MIN) || value > f64::from(i32::MAX) {
            continue;
        }
        hours.push(value as i32);
    }
    Ok(hours)
}

#[cfg(test)]
#[path = "forecast_postgres_environment_query_tests.rs"]
mod tests;
