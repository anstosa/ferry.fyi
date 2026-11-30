//! exact pure historical forecast sample weighting with source-compatible caching

use std::collections::HashMap;
use std::convert::Infallible;

const MIN_WEIGHT: f64 = 0.1;
const ZENITH_DEGREES: f64 = 90.833;
const CANONICAL_NAN_KEY: u64 = 0x7ff8_0000_0000_0000;

/// Hold only local calendar fields already resolved by the caller's zone authority.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastWeightLocalTime {
    pub hour: f64,
    pub minute: f64,
    pub month: f64,
    pub ordinal: f64,
    pub utc_offset_minutes: f64,
}

/// Hold the exact holiday classes consumed by the weighting chain.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastWeightHolidayFlags {
    pub is_date: bool,
    pub is_window: bool,
}

/// Hold only the demand-calendar pressures consumed by sample weighting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastWeightDemandProfile {
    pub sports_event_pressure: f64,
    pub total_pressure: f64,
}

/// Hold the terminal geometry used by the source daylight approximation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastWeightTerminalLocation {
    pub latitude: f64,
    pub longitude: f64,
}

/// Bind the immutable target context for one source per-slot cache.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalSampleWeightTarget {
    pub demand: ForecastWeightDemandProfile,
    pub holiday: ForecastWeightHolidayFlags,
    pub local: ForecastWeightLocalTime,
    pub terminal: Option<ForecastWeightTerminalLocation>,
}

/// Supply only crossing-specific held work at one cache miss.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalSampleWeightCrossing {
    pub demand: ForecastWeightDemandProfile,
    pub holiday: ForecastWeightHolidayFlags,
    pub local: ForecastWeightLocalTime,
    pub target_minus_crossing_weeks: f64,
}

/// Carry one complete stateless target-and-crossing comparison.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalSampleWeightInput {
    pub crossing: ForecastHistoricalSampleWeightCrossing,
    pub target: ForecastHistoricalSampleWeightTarget,
}

/// Reuse source weights by raw departure time with JavaScript SameValueZero keys.
#[derive(Debug)]
pub struct ForecastHistoricalSampleWeightCache {
    target: ForecastHistoricalSampleWeightTarget,
    target_is_daylight: bool,
    weights: HashMap<u64, f64>,
}

impl ForecastHistoricalSampleWeightCache {
    /// Create one cache permanently scoped to the source target slot.
    pub fn new(target: ForecastHistoricalSampleWeightTarget) -> Self {
        Self {
            target,
            target_is_daylight: is_daylight(target.local, target.terminal),
            weights: HashMap::new(),
        }
    }

    /// Return one cached weight or invoke the held miss boundary exactly once.
    pub fn get_sample_weight<F>(&mut self, raw_departure_time: f64, build: F) -> f64
    where
        F: FnOnce() -> ForecastHistoricalSampleWeightCrossing,
    {
        // the legacy wrapper cannot construct its error
        match self.try_get_sample_weight(raw_departure_time, || Ok::<_, Infallible>(build())) {
            Ok(weight) => weight,
            Err(error) => match error {},
        }
    }

    /// Return one cached weight or insert only after a fallible miss projection succeeds.
    pub fn try_get_sample_weight<E, F>(
        &mut self,
        raw_departure_time: f64,
        build: F,
    ) -> Result<f64, E>
    where
        F: FnOnce() -> Result<ForecastHistoricalSampleWeightCrossing, E>,
    {
        let key = same_value_zero_key(raw_departure_time);
        // a hit must skip profile, holiday and daylight preparation entirely
        if let Some(weight) = self.weights.get(&key) {
            return Ok(*weight);
        }
        let weight = calculate_with_target(self.target, self.target_is_daylight, build()?);
        self.weights.insert(key, weight);
        Ok(weight)
    }

    /// Report the exact number of distinct SameValueZero departure-time entries.
    pub fn len(&self) -> usize {
        self.weights.len()
    }

    /// Distinguish an unused cache from any cached raw departure-time key.
    pub fn is_empty(&self) -> bool {
        self.weights.is_empty()
    }
}

/// Calculate one cache-miss weight in the source multiplication order.
pub fn calculate_forecast_historical_sample_weight(
    input: &ForecastHistoricalSampleWeightInput,
) -> f64 {
    calculate_with_target(
        input.target,
        is_daylight(input.target.local, input.target.terminal),
        input.crossing,
    )
}

/// Calculate one crossing against a target whose daylight class is already held.
fn calculate_with_target(
    target: ForecastHistoricalSampleWeightTarget,
    target_is_daylight: bool,
    crossing: ForecastHistoricalSampleWeightCrossing,
) -> f64 {
    let weeks_ago = js_max(1.0, crossing.target_minus_crossing_weeks);
    let mut weight = 1.0 / weeks_ago;
    weight *= holiday_weight(target.holiday, crossing.holiday);
    weight *= demand_calendar_weight(target.demand, crossing.demand);
    // exact local hours receive the source boost
    if crossing.local.hour == target.local.hour {
        weight *= 1.5;
    }
    // adjacent calendar months include the year-wrap distance
    if month_distance(target.local.month, crossing.local.month) <= 1.0 {
        weight *= 1.25;
    }
    // equal daylight classes receive the final source boost
    if target_is_daylight == is_daylight(crossing.local, target.terminal) {
        weight *= 1.2;
    }
    js_max(weight, MIN_WEIGHT)
}

/// Normalize JavaScript Map SameValueZero number identity into one hash key.
fn same_value_zero_key(value: f64) -> u64 {
    // every NaN payload is one JavaScript Map key
    if value.is_nan() {
        return CANONICAL_NAN_KEY;
    }
    // positive and negative zero are the same JavaScript Map key
    if value == 0.0 {
        return 0;
    }
    value.to_bits()
}

/// Preserve JavaScript Math.max NaN propagation instead of Rust's f64::max rule.
fn js_max(left: f64, right: f64) -> f64 {
    // JavaScript returns NaN when either operand is NaN
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    if left > right { left } else { right }
}

/// Preserve JavaScript Math.min NaN propagation instead of Rust's f64::min rule.
fn js_min(left: f64, right: f64) -> f64 {
    // JavaScript returns NaN when either operand is NaN
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    if left < right { left } else { right }
}

/// Apply exact holiday-class precedence and multipliers.
fn holiday_weight(target: ForecastWeightHolidayFlags, crossing: ForecastWeightHolidayFlags) -> f64 {
    // matching actual holiday dates take precedence over every window class
    if target.is_date && crossing.is_date {
        return 8.0;
    }
    // matching travel windows include actual dates and nearby days
    if target.is_window && crossing.is_window {
        return 4.0;
    }
    // an unmatched target holiday or window is strongly down-weighted
    if target.is_date || target.is_window {
        return 0.25;
    }
    // a historical-only holiday or window is moderately down-weighted
    if crossing.is_date || crossing.is_window {
        return 0.5;
    }
    1.1
}

/// Apply exact demand pressure thresholds and multiplication order.
fn demand_calendar_weight(
    target: ForecastWeightDemandProfile,
    crossing: ForecastWeightDemandProfile,
) -> f64 {
    let mut weight = 1.0;
    let pressure_difference = (target.total_pressure - crossing.total_pressure).abs();
    // similar positive pressure receives the matching-surge boost
    if target.total_pressure > 0.0 && pressure_difference <= 0.05 {
        weight *= 1.35;
    }
    // a materially different pressure receives the mismatch penalty
    if pressure_difference > 0.12 {
        weight *= 0.75;
    }
    // target sports demand distinguishes matching from missing sample pressure
    if target.sports_event_pressure > 0.0 {
        weight *= if crossing.sports_event_pressure > 0.0 {
            1.4
        } else {
            0.8
        };
    }
    weight
}

/// Calculate circular month distance with source Math.min behavior.
fn month_distance(left: f64, right: f64) -> f64 {
    let raw = (left - right).abs();
    js_min(raw, 12.0 - raw)
}

/// Apply the exact source terminal solar approximation or local-hour fallback.
fn is_daylight(
    time: ForecastWeightLocalTime,
    terminal: Option<ForecastWeightTerminalLocation>,
) -> bool {
    // missing geometry uses the source local-hour fallback
    let Some(terminal) = terminal else {
        return time.hour >= 7.0 && time.hour < 19.0;
    };
    let longitude_hour = terminal.longitude / 15.0;
    let approximate_time = time.ordinal + (12.0 - longitude_hour) / 24.0;
    let mean_anomaly = 0.9856 * approximate_time - 3.289;
    let true_longitude = normalize_degrees(
        mean_anomaly
            + 1.916 * to_radians(mean_anomaly).sin()
            + 0.02 * to_radians(2.0 * mean_anomaly).sin()
            + 282.634,
    );
    let sin_declination = 0.39782 * to_radians(true_longitude).sin();
    let cos_declination = sin_declination.asin().cos();
    let cos_local_hour = (to_radians(ZENITH_DEGREES).cos()
        - sin_declination * to_radians(terminal.latitude).sin())
        / (cos_declination * to_radians(terminal.latitude).cos());
    // polar summer remains daylight all day
    if cos_local_hour < -1.0 {
        return true;
    }
    // polar winter remains dark all day
    if cos_local_hour > 1.0 {
        return false;
    }
    let hour_angle = to_degrees(cos_local_hour.acos()) / 15.0;
    let solar_noon = 12.0 - longitude_hour + time.utc_offset_minutes / 60.0;
    let sunrise = solar_noon - hour_angle;
    let sunset = solar_noon + hour_angle;
    let local_hour = time.hour + time.minute / 60.0;
    local_hour >= sunrise && local_hour <= sunset
}

/// Normalize degrees with JavaScript remainder sign behavior.
fn normalize_degrees(degrees: f64) -> f64 {
    ((degrees % 360.0) + 360.0) % 360.0
}

/// Convert degrees to radians in the exact source arithmetic order.
fn to_radians(degrees: f64) -> f64 {
    (degrees * std::f64::consts::PI) / 180.0
}

/// Convert radians to degrees in the exact source arithmetic order.
fn to_degrees(radians: f64) -> f64 {
    (radians * 180.0) / std::f64::consts::PI
}

#[cfg(test)]
#[path = "forecast_historical_sample_weight_tests.rs"]
mod tests;
