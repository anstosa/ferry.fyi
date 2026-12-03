//! Acquire the original weather and tide read groups through explicit held ports.

use std::{collections::HashSet, future::Future};

use crate::jobs::{
    forecast_schedule_environment::HeldTideForecastRow,
    forecast_schedule_read_prepare::ForecastScheduleMetadata,
    forecast_weather_capacity_adjustment::{HeldWeatherAdjustmentRule, HeldWeatherForecastRow},
};

const WEATHER_FORECAST_MAX_AGE_MILLIS: f64 = 6.0 * 60.0 * 60.0 * 1000.0;
const JS_DATE_LIMIT_MILLIS: f64 = 8_640_000_000_000_000.0;

/// Carry the exact filters of the query for a route's weather observations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduleWeatherRowsQuery<'a> {
    pub terminal_id: &'a str,
    pub forecast_hours: &'a [f64],
    pub fetched_at_gte_seconds: f64,
}

/// Carry the directional rule filters without adding weather-bucket restrictions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScheduleWeatherRulesQuery<'a> {
    pub arrival_id: &'a str,
    pub departure_id: &'a str,
}

/// Carry one terminal's tide query with the original forecast-hour membership.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduleTideRowsQuery<'a> {
    pub terminal_id: &'a str,
    pub forecast_hours: &'a [f64],
}

/// Retain one read rule until the schedule computation borrows its text.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnedWeatherAdjustmentRule {
    pub adjustment_spaces: f64,
    pub capacity_type: String,
    pub is_enabled: bool,
    pub max_adjustment_spaces: f64,
    pub sample_size: f64,
    pub weather_bucket: String,
}

impl OwnedWeatherAdjustmentRule {
    /// Expose the actual held numeric and string shape without copying text.
    fn held(&self) -> HeldWeatherAdjustmentRule<'_> {
        HeldWeatherAdjustmentRule {
            adjustment_spaces: self.adjustment_spaces,
            capacity_type: &self.capacity_type,
            is_enabled: self.is_enabled,
            max_adjustment_spaces: self.max_adjustment_spaces,
            sample_size: self.sample_size,
            weather_bucket: &self.weather_bucket,
        }
    }
}

/// Preserve the returned tide row fields independently from its query key.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnedTideForecastRow {
    pub forecast_for_seconds: f64,
    pub station_id: String,
    pub water_level_m: Option<f64>,
}

/// Preserve the ordered simultaneous weather and adjustment query results.
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduleWeatherReadValues {
    pub forecasts: Vec<HeldWeatherForecastRow>,
    pub rules: Vec<OwnedWeatherAdjustmentRule>,
}

/// Identify the original weather branch that rejected first.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleWeatherReadBranch {
    Forecasts,
    AdjustmentRules,
}

/// Keep observation of the remaining original promise with its starting port.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleWeatherRemainingCustody {
    PortSettlementHandlers,
}

/// Preserve the first rejection without cancelling or dropping the other query.
#[derive(Debug, PartialEq)]
pub struct ScheduleWeatherFirstFailure<E> {
    pub branch: ScheduleWeatherReadBranch,
    pub error: E,
    pub remaining_custody: ScheduleWeatherRemainingCustody,
}

/// Represent one original fail-fast Promise.all outcome.
#[derive(Debug, PartialEq)]
pub enum ScheduleWeatherReadSettlement<E> {
    Complete(ScheduleWeatherReadValues),
    FirstFailure(ScheduleWeatherFirstFailure<E>),
}

/// Open the two weather queries before awaiting them and read each tide terminal in order.
pub trait ForecastEnvironmentReadPort {
    type Error;
    type WeatherPending;
    type RulesPending;

    /// Start the original timestamp-filtered weather query without awaiting it.
    fn start_weather_forecasts(
        &mut self,
        request: ScheduleWeatherRowsQuery<'_>,
    ) -> Self::WeatherPending;

    /// Start the original directional adjustment rule query without awaiting it.
    fn start_weather_rules(&mut self, request: ScheduleWeatherRulesQuery<'_>)
    -> Self::RulesPending;

    /// Return the first rejection while the port keeps the remaining settlement handlers.
    fn observe_weather_group(
        &mut self,
        forecasts: Self::WeatherPending,
        rules: Self::RulesPending,
    ) -> impl Future<Output = ScheduleWeatherReadSettlement<Self::Error>>;

    /// Complete exactly one original terminal's query before opening the next.
    fn read_tide_rows<'a>(
        &'a mut self,
        request: ScheduleTideRowsQuery<'a>,
    ) -> impl Future<Output = Result<Vec<OwnedTideForecastRow>, Self::Error>> + 'a;
}

/// Return grouped owned observations without reordering or filtering returned queries.
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduleEnvironmentReadValues<'a> {
    // absent terminal has null weather while an empty eligible schedule has an empty context
    pub weather: Option<ScheduleWeatherReadValues>,
    tides: Vec<(&'a str, Vec<OwnedTideForecastRow>)>,
}

impl ScheduleEnvironmentReadValues<'_> {
    /// Borrow the held weather rows without copying records or interpreting ORM values.
    pub fn weather_rows(&self) -> &[HeldWeatherForecastRow] {
        self.weather
            .as_ref()
            .map_or(&[], |weather| weather.forecasts.as_slice())
    }

    /// Borrow every ordered raw rule from the settled weather query.
    pub fn weather_rules(&self) -> impl Iterator<Item = HeldWeatherAdjustmentRule<'_>> {
        self.weather
            .iter()
            .flat_map(|weather| weather.rules.iter().map(OwnedWeatherAdjustmentRule::held))
    }

    /// Bind tide rows to their original selected terminal rather than a provider echo.
    pub fn tide_rows(&self) -> impl Iterator<Item = HeldTideForecastRow<'_>> {
        self.tides.iter().flat_map(|(terminal_id, rows)| {
            rows.iter().map(|row| HeldTideForecastRow {
                forecast_for_seconds: row.forecast_for_seconds,
                station_id: &row.station_id,
                terminal_id,
                water_level_m: row.water_level_m,
            })
        })
    }
}

/// Attribute failures to their original acquisition group without fabricating empty results.
#[derive(Debug, PartialEq)]
pub enum ForecastEnvironmentReadError<E> {
    SlotClockCount { slots: usize, clocks: usize },
    Weather(ScheduleWeatherFirstFailure<E>),
    Tide { terminal_id: String, error: E },
}

/// Use one SameValueZero key and the canonical JS Set iteration value.
fn hour_key(value: f64) -> u64 {
    // Set normalizes both zeros to positive zero
    if value == 0.0 {
        return 0;
    }
    // every NaN value occupies the same Set position
    if value.is_nan() {
        return f64::NAN.to_bits();
    }
    value.to_bits()
}

/// Match Luxon's duration subtraction for weather freshness in absolute milliseconds.
fn oldest_weather_seconds(now_milliseconds: f64) -> f64 {
    // invalid DateTimes propagate an invalid forecast query timestamp
    if !(-JS_DATE_LIMIT_MILLIS..=JS_DATE_LIMIT_MILLIS).contains(&now_milliseconds) {
        return f64::NAN;
    }
    let cutoff = now_milliseconds.trunc() - WEATHER_FORECAST_MAX_AGE_MILLIS;
    // Luxon does not return a valid epoch outside the JavaScript calendar
    if cutoff < -JS_DATE_LIMIT_MILLIS {
        return f64::NAN;
    }
    cutoff / 1000.0
}

/// Execute the original read order using only route-aligned preprojected hour keys.
pub async fn read_forecast_schedule_environment<'a, S, P>(
    schedule: &'a S,
    slot_hours: &[f64],
    terminal_present: bool,
    now_milliseconds: f64,
    port: &mut P,
) -> Result<ScheduleEnvironmentReadValues<'a>, ForecastEnvironmentReadError<P::Error>>
where
    S: ForecastScheduleMetadata + ?Sized,
    P: ForecastEnvironmentReadPort,
{
    // the original slot times are projected from this exact schedule
    if schedule.slot_count() != slot_hours.len() {
        return Err(ForecastEnvironmentReadError::SlotClockCount {
            slots: schedule.slot_count(),
            clocks: slot_hours.len(),
        });
    }
    let mut distinct = HashSet::with_capacity(slot_hours.len());
    let hours = slot_hours
        .iter()
        .copied()
        .filter_map(|value| {
            let key = hour_key(value);
            // retain first-seen Set order and its observable positive-zero value
            distinct
                .insert(key)
                .then_some(if value == 0.0 { 0.0 } else { value })
        })
        .collect::<Vec<_>>();
    // absent terminal bypasses weather entirely while empty hours retain an empty context
    let weather = if !terminal_present {
        None
    } else if hours.is_empty() {
        Some(ScheduleWeatherReadValues {
            forecasts: Vec::new(),
            rules: Vec::new(),
        })
    } else {
        let forecasts = port.start_weather_forecasts(ScheduleWeatherRowsQuery {
            terminal_id: schedule.terminal_id(),
            forecast_hours: &hours,
            fetched_at_gte_seconds: oldest_weather_seconds(now_milliseconds),
        });
        let rules = port.start_weather_rules(ScheduleWeatherRulesQuery {
            arrival_id: schedule.mate_id(),
            departure_id: schedule.terminal_id(),
        });
        match port.observe_weather_group(forecasts, rules).await {
            ScheduleWeatherReadSettlement::Complete(values) => Some(values),
            ScheduleWeatherReadSettlement::FirstFailure(failure) => {
                return Err(ForecastEnvironmentReadError::Weather(failure));
            }
        }
    };
    let mut tides = Vec::new();
    // empty schedules do not start any per-terminal tide query
    if !hours.is_empty() {
        let mut terminal_set = HashSet::new();
        let terminal_ids = std::iter::once(schedule.terminal_id()).chain(schedule.slot_mate_ids());
        // source Set starts with the departure and retains each mate's first position
        for terminal_id in terminal_ids {
            // duplicate terminal ids are never scheduled again
            if !terminal_set.insert(terminal_id) {
                continue;
            }
            let rows = port
                .read_tide_rows(ScheduleTideRowsQuery {
                    terminal_id,
                    forecast_hours: &hours,
                })
                .await
                .map_err(|error| ForecastEnvironmentReadError::Tide {
                    terminal_id: terminal_id.to_owned(),
                    error,
                })?;
            tides.push((terminal_id, rows));
        }
    }
    Ok(ScheduleEnvironmentReadValues { weather, tides })
}

#[cfg(test)]
#[path = "forecast_schedule_environment_reads_tests.rs"]
mod tests;
