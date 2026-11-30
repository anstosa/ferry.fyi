//! Build exact source-ordered operational forecast explanations from held slot data.

use super::forecast_live_crossing::ForecastLiveCrossing;
use crate::contract::{
    CancellationReason, ForecastFactor, ForecastFactorImpact, SlotTide, SlotWeather,
};

#[path = "../../spikes/js_number_text.rs"]
mod js_number_text;

pub use js_number_text::Error as OperationalForecastNumberTextError;

const VERY_LOW_TIDE_M: f64 = -0.6;
const FEET_PER_METER: f64 = 3.28084;
const INCHES_PER_FOOT: f64 = 12.0;
const TO_FIXED_DECIMAL_LIMIT: f64 = 1e21;

/// Hold the two capacity fields consumed by the operational delta.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OperationalForecastCapacityPair {
    pub drive_up_capacity: f64,
    pub reservable_capacity: Option<f64>,
}

/// Borrow only slot fields consumed by operational factors and tidal risk.
#[derive(Clone, Copy, Debug)]
pub struct OperationalForecastSlot<'a> {
    pub cancellation_reason: Option<CancellationReason>,
    pub crossing: Option<&'a ForecastLiveCrossing>,
    pub has_passed: bool,
    pub mate_id: &'a str,
    pub tide: Option<&'a SlotTide>,
    pub weather: Option<&'a SlotWeather>,
}

/// Borrow every already-held input without starting provider or storage work.
pub struct OperationalForecastFactorsInput<'a> {
    pub adjusted: OperationalForecastCapacityPair,
    pub blended: OperationalForecastCapacityPair,
    pub cancelled_run_labels: &'a [String],
    pub departure_terminal_id: &'a str,
    pub disrupted: bool,
    pub forecast_crossing: Option<&'a ForecastLiveCrossing>,
    pub historical_factors: Option<&'a [ForecastFactor]>,
    pub live_is_uninformative: bool,
    pub rollover_demand: f64,
    pub slot: OperationalForecastSlot<'a>,
}

/// Preserve the complete truthy object returned by the shared tidal helper.
#[derive(Clone, Debug, PartialEq)]
pub struct TidalCancellationRisk {
    pub explanation: String,
    pub tide_level_m: Option<f64>,
    pub title: String,
}

/// Preserve the accepted JavaScript number formatter's typed failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OperationalForecastFactorError {
    NumberText(OperationalForecastNumberTextError),
}

impl From<js_number_text::Error> for OperationalForecastFactorError {
    /// Retain formatter failures without inventing replacement copy.
    fn from(value: js_number_text::Error) -> Self {
        Self::NumberText(value)
    }
}

/// Append operational factors after historical factors in exact source order.
pub fn get_operational_forecast_factors(
    input: OperationalForecastFactorsInput<'_>,
) -> Result<Vec<ForecastFactor>, OperationalForecastFactorError> {
    let mut factors = input.historical_factors.unwrap_or_default().to_vec();
    // live source classification precedes every environmental factor
    if input.forecast_crossing.is_some() && input.historical_factors.is_some() {
        factors.push(factor(
            "Current WSF vehicle-space report data included",
            ForecastFactorImpact::Neutral,
            "",
        ));
    } else if input.forecast_crossing.is_some() {
        factors.push(factor(
            "Only the current WSF vehicle-space report is available.",
            ForecastFactorImpact::Higher,
            "",
        ));
    } else if input.live_is_uninformative {
        factors.push(factor(
            "No reported capacity data yet",
            ForecastFactorImpact::Neutral,
            "",
        ));
    } else {
        factors.push(factor(
            "Current WSF vehicle-space report data not available",
            ForecastFactorImpact::Neutral,
            "",
        ));
    }
    let adjusted_capacity = get_available_capacity(input.adjusted);
    let blended_capacity = get_available_capacity(input.blended);
    let weather_delta = adjusted_capacity - blended_capacity;
    let weather_text = get_weather_forecast_text(input.slot.weather)?;
    // a nonzero weather delta takes priority over the neutral weather explanation
    if weather_delta != 0.0 {
        let (label, impact) = if weather_delta < 0.0 {
            ("Good weather traffic", ForecastFactorImpact::Higher)
        } else {
            ("Bad weather traffic", ForecastFactorImpact::Lower)
        };
        factors.push(factor(label, impact, &weather_text));
    } else if input.slot.weather.is_some() {
        factors.push(factor(
            "No weather impact",
            ForecastFactorImpact::Neutral,
            &weather_text,
        ));
    }
    let tidal_cancellation_risk =
        get_tidal_cancellation_risk(input.departure_terminal_id, input.slot)?;
    let tide_text = get_tide_forecast_text(input.slot)?;
    // only an explicitly numeric precomputed lowest tide emits an operational factor
    if matches!(
        input.slot.tide.and_then(|tide| tide.lowest_water_level_m),
        Some(Some(_))
    ) {
        let (label, impact) = if tidal_cancellation_risk.is_some() {
            ("Tidal cancellation risk", ForecastFactorImpact::Higher)
        } else {
            ("No tidal cancellation risk", ForecastFactorImpact::Lower)
        };
        factors.push(factor(label, impact, &tide_text));
    }
    // a disrupted nonzero slot delay follows tide context
    if input.disrupted {
        let delay = input
            .slot
            .crossing
            .and_then(|crossing| crossing.departure_delta)
            .unwrap_or(0.0);
        // NaN differs from zero here exactly as it does under strict inequality
        if delay != 0.0 {
            factors.push(factor(
                "Sailing delayed",
                ForecastFactorImpact::Higher,
                &get_delay_forecast_text(Some(delay))?,
            ));
        }
    }
    // positive carry is explained after every slot-local factor
    if input.rollover_demand > 0.0 {
        factors.push(factor(
            "High demand due to previous cancellation",
            ForecastFactorImpact::Higher,
            &input.cancelled_run_labels.join(", "),
        ));
    }
    Ok(factors)
}

/// Reproduce the shared route-sensitive tidal result, including non-tidal cancellations.
pub fn get_tidal_cancellation_risk(
    departure_terminal_id: &str,
    slot: OperationalForecastSlot<'_>,
) -> Result<Option<TidalCancellationRisk>, OperationalForecastFactorError> {
    // insensitive routes return before reading any tide or cancellation detail
    if !is_tide_sensitive_route(departure_terminal_id, slot.mate_id) {
        return Ok(None);
    }
    let tide_level_m = get_slot_lowest_tide_level(slot.tide)?;
    let is_cancelled = slot
        .crossing
        .is_some_and(|crossing| crossing.is_cancelled.is_truthy());
    let is_confirmed_tidal_cancellation =
        is_cancelled && slot.cancellation_reason == Some(CancellationReason::Tidal);
    // confirmed tidal cancellation returns an object even without tide data
    if is_confirmed_tidal_cancellation {
        let explanation = if let Some(tide_level_m) = tide_level_m {
            let tide_verb = if slot.has_passed {
                "tide was"
            } else {
                "tide forecast is"
            };
            format!(
                "WSF has cancelled this sailing due to tidal conditions; {tide_verb} {} below the average low tide.",
                format_feet_below_average_low_tide(tide_level_m)?
            )
        } else {
            "This sailing is confirmed cancelled due to tidal conditions.".to_owned()
        };
        return Ok(Some(TidalCancellationRisk {
            explanation,
            tide_level_m,
            title: "Tidal cancellation".to_owned(),
        }));
    }
    // any other confirmed cancellation remains a truthy shared result
    if is_cancelled {
        return Ok(Some(TidalCancellationRisk {
            explanation: "WSF has cancelled this sailing for a reason other than tidal conditions. See route alerts for more."
                .to_owned(),
            tide_level_m,
            title: "Sailing Cancelled".to_owned(),
        }));
    }
    // settled sailings no longer expose predictive risk
    if slot.has_passed {
        return Ok(None);
    }
    let Some(tide_level_m) = tide_level_m else {
        return Ok(None);
    };
    // the exact negative threshold is not itself a risk
    if tide_level_m >= VERY_LOW_TIDE_M {
        return Ok(None);
    }
    Ok(Some(TidalCancellationRisk {
        explanation: format!(
            "This sailing is likely to be cancelled; tide forecast is {} below the average low tide. WSF typically cancels for low tides at that level on this route.",
            format_feet_below_average_low_tide(tide_level_m)?
        ),
        tide_level_m: Some(tide_level_m),
        title: "Tidal cancellation risk".to_owned(),
    }))
}

/// Return total available drive-up and nullable reservation capacity.
fn get_available_capacity(capacity: OperationalForecastCapacityPair) -> f64 {
    capacity.drive_up_capacity + capacity.reservable_capacity.unwrap_or(0.0)
}

/// Convert one Celsius temperature with exact JavaScript rounding.
fn get_fahrenheit_temperature(temperature_c: f64) -> f64 {
    javascript_math_round((temperature_c * 9.0) / 5.0 + 32.0)
}

/// Convert one kilometer-per-hour speed with exact JavaScript rounding.
fn get_mph_wind_speed(wind_speed_kmh: f64) -> f64 {
    javascript_math_round(wind_speed_kmh * 0.621371)
}

/// Format nullable daily-high copy.
fn get_temperature_text(
    high_temperature_c: Option<f64>,
) -> Result<String, OperationalForecastFactorError> {
    // missing temperature retains the exact unavailable copy
    let Some(high_temperature_c) = high_temperature_c else {
        return Ok("high unavailable".to_owned());
    };
    let value = get_fahrenheit_temperature(high_temperature_c);
    Ok(format!("{}°F high", format_number_text(value)?))
}

/// Format nullable cloud-cover copy.
fn get_cloud_cover_text(
    cloud_cover_percent: Option<f64>,
) -> Result<String, OperationalForecastFactorError> {
    // missing cloud cover retains the exact unavailable copy
    let Some(cloud_cover_percent) = cloud_cover_percent else {
        return Ok("cloud cover unavailable".to_owned());
    };
    let rounded = javascript_math_round(cloud_cover_percent);
    // both signs of zero use the clear-sky label
    if rounded == 0.0 {
        return Ok("clear".to_owned());
    }
    Ok(format!("{}% cover", format_number_text(rounded)?))
}

/// Format nullable precipitation copy with exact binary64 `toFixed(2)` behavior.
fn get_precipitation_text(
    precipitation_mm: Option<f64>,
) -> Result<String, OperationalForecastFactorError> {
    // missing precipitation retains the exact unavailable copy
    let Some(precipitation_mm) = precipitation_mm else {
        return Ok("precipitation unavailable".to_owned());
    };
    let inches = precipitation_mm / 25.4;
    // values below one hundredth of an inch use the dry label
    if inches < 0.01 {
        return Ok("None".to_owned());
    }
    Ok(format!("{} in", javascript_to_fixed(inches, 2)?))
}

/// Format nullable sustained and gust wind copy.
fn get_wind_text(weather: &SlotWeather) -> Result<String, OperationalForecastFactorError> {
    // missing sustained speed prevents gust-only copy
    let Some(wind_speed_kmh) = weather.wind_speed_kmh else {
        return Ok("wind unavailable".to_owned());
    };
    let wind_speed_mph = get_mph_wind_speed(wind_speed_kmh);
    // missing gust emits only sustained wind
    let Some(wind_gust_kmh) = weather.wind_gust_kmh else {
        return Ok(format!("{} mph wind", format_number_text(wind_speed_mph)?));
    };
    let gust_speed_mph = get_mph_wind_speed(wind_gust_kmh);
    let low_wind_mph = javascript_math_min(wind_speed_mph, gust_speed_mph);
    let high_wind_mph = javascript_math_max(wind_speed_mph, gust_speed_mph);
    // equal rounded values collapse the range
    if low_wind_mph == high_wind_mph {
        return Ok(format!("{} mph wind", format_number_text(low_wind_mph)?));
    }
    Ok(format!(
        "{}-{} mph wind",
        format_number_text(low_wind_mph)?,
        format_number_text(high_wind_mph)?
    ))
}

/// Join exact weather detail fields in source order.
fn get_weather_forecast_text(
    weather: Option<&SlotWeather>,
) -> Result<String, OperationalForecastFactorError> {
    // missing weather is still used when a capacity delta exists
    let Some(weather) = weather else {
        return Ok("forecast unavailable".to_owned());
    };
    Ok([
        get_temperature_text(weather.high_temperature_c)?,
        get_cloud_cover_text(weather.cloud_cover_percent)?,
        get_precipitation_text(weather.precipitation_mm)?,
        get_wind_text(weather)?,
    ]
    .join(", "))
}

/// Format the explicitly stored lowest tide used by the operational factor.
fn get_tide_forecast_text(
    slot: OperationalForecastSlot<'_>,
) -> Result<String, OperationalForecastFactorError> {
    let tide_level = slot
        .tide
        .and_then(|tide| tide.lowest_water_level_m)
        .flatten();
    // absent and explicit null lowest tide share unavailable copy
    let Some(tide_level) = tide_level else {
        return Ok("tide forecast unavailable".to_owned());
    };
    Ok(format!(
        "{} below the average low tide",
        format_feet_below_average_low_tide(tide_level)?
    ))
}

/// Format a present nonzero departure delay.
fn get_delay_forecast_text(
    delay_seconds: Option<f64>,
) -> Result<String, OperationalForecastFactorError> {
    // null, NaN and both signs of zero are false under JavaScript number truthiness
    let Some(delay_seconds) = delay_seconds.filter(|value| javascript_number_truthy(*value)) else {
        return Ok("delay unavailable".to_owned());
    };
    let minutes = javascript_math_round(delay_seconds.abs() / 60.0);
    Ok(format!("{} mins late", format_number_text(minutes)?))
}

/// Resolve lowest tide with the shared precomputed-first fallback order.
fn get_slot_lowest_tide_level(
    tide: Option<&SlotTide>,
) -> Result<Option<f64>, OperationalForecastFactorError> {
    let Some(tide) = tide else {
        return Ok(None);
    };
    // any TypeScript number, including exceptional values, wins when precomputed
    if let Some(Some(level)) = tide.lowest_water_level_m {
        return Ok(Some(level));
    }
    let departure = tide.water_level_m;
    let arrival = tide.arrival_water_level_m.flatten();
    // Math.min propagates NaN and preserves negative zero over present levels
    Ok(match (departure, arrival) {
        (Some(left), Some(right)) => Some(javascript_math_min(left, right)),
        (Some(level), None) | (None, Some(level)) => Some(level),
        (None, None) => None,
    })
}

/// Format distance below average low tide using exact source units and precision.
fn format_feet_below_average_low_tide(
    water_level_m: f64,
) -> Result<String, OperationalForecastFactorError> {
    let feet = (water_level_m * FEET_PER_METER).abs();
    // sub-foot values are displayed as whole inches
    if feet < 1.0 {
        let inches = javascript_math_round(feet * INCHES_PER_FOOT);
        return Ok(format!("{}in", format_number_text(inches)?));
    }
    Ok(format!("{}ft", javascript_to_fixed(feet, 1)?))
}

/// Identify the exact shared route-key allow-list.
fn is_tide_sensitive_route(departure_terminal_id: &str, mate_id: &str) -> bool {
    matches!(
        (departure_terminal_id, mate_id),
        ("1", "10")
            | ("1", "13")
            | ("1", "15")
            | ("1", "18")
            | ("10", "1")
            | ("11", "17")
            | ("13", "1")
            | ("15", "1")
            | ("17", "11")
            | ("18", "1")
    )
}

/// Construct one generated factor without copying runtime-owned objects.
fn factor(label: &str, impact: ForecastFactorImpact, detail: &str) -> ForecastFactor {
    ForecastFactor {
        detail: detail.to_owned(),
        impact,
        label: label.to_owned(),
    }
}

/// Reproduce JavaScript number truthiness for delay copy.
fn javascript_number_truthy(value: f64) -> bool {
    value != 0.0 && !value.is_nan()
}

/// Reproduce JavaScript `Math.min` NaN and signed-zero behavior.
fn javascript_math_min(left: f64, right: f64) -> f64 {
    // any NaN operand makes the result NaN
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // negative zero wins when both operands compare equal to zero
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_negative() || right.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    left.min(right)
}

/// Reproduce JavaScript `Math.max` NaN and signed-zero behavior.
fn javascript_math_max(left: f64, right: f64) -> f64 {
    // any NaN operand makes the result NaN
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // positive zero wins when both operands compare equal to zero
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    left.max(right)
}

/// Reproduce JavaScript `Math.round`, including its negative-zero interval.
fn javascript_math_round(value: f64) -> f64 {
    // exceptional, integral and signed-zero values return unchanged
    if !value.is_finite() || value == 0.0 || value.fract() == 0.0 {
        return value;
    }
    let lower = value.floor();
    let rounded = if value - lower < 0.5 {
        lower
    } else {
        lower + 1.0
    };
    // negative values rounded to zero retain a negative zero result
    if rounded == 0.0 && value.is_sign_negative() {
        -0.0
    } else {
        rounded
    }
}

/// Format any binary64 value with accepted JavaScript `Number::toString` authority.
fn format_number_text(value: f64) -> Result<String, OperationalForecastFactorError> {
    Ok(js_number_text::number_to_string(value)?.as_str().to_owned())
}

/// Reproduce `Number.prototype.toFixed` for the source's one or two digits.
fn javascript_to_fixed(value: f64, digits: u32) -> Result<String, OperationalForecastFactorError> {
    // exceptional and large values delegate to JavaScript number text
    if !value.is_finite() || value.abs() >= TO_FIXED_DECIMAL_LIMIT {
        return format_number_text(value);
    }
    let negative = value < 0.0;
    let absolute = value.abs();
    let bits = absolute.to_bits();
    let exponent_bits = ((bits >> 52) & 0x7ff) as i32;
    let fraction_bits = bits & ((1_u64 << 52) - 1);
    let (significand, exponent) = if exponent_bits == 0 {
        (fraction_bits, -1074)
    } else {
        ((1_u64 << 52) | fraction_bits, exponent_bits - 1023 - 52)
    };
    let scale = match digits {
        1 => 10,
        2 => 100,
        _ => return Err(js_number_text::Error::FormatterContract.into()),
    };
    let scaled_significand = u128::from(significand) * scale;
    let rounded = if exponent >= 0 {
        scaled_significand << exponent
    } else {
        round_binary_fraction(scaled_significand, exponent.unsigned_abs())
    };
    let integer = rounded / scale;
    let fraction = rounded % scale;
    let sign = if negative { "-" } else { "" };
    Ok(format!(
        "{sign}{integer}.{fraction:0width$}",
        width = digits as usize
    ))
}

/// Round one nonnegative binary fraction with ties toward the larger integer.
fn round_binary_fraction(numerator: u128, shift: u32) -> u128 {
    // an integral numerator requires no rounding
    if shift == 0 {
        return numerator;
    }
    // every numerator here is below 2^60, so larger shifts round to zero
    if shift >= 128 {
        return 0;
    }
    let quotient = numerator >> shift;
    let remainder_mask = (1_u128 << shift) - 1;
    let remainder = numerator & remainder_mask;
    let halfway = 1_u128 << (shift - 1);
    // exact halves choose the larger decimal integer
    if remainder >= halfway {
        quotient + 1
    } else {
        quotient
    }
}

#[cfg(test)]
#[path = "forecast_operational_factors_tests.rs"]
mod tests;
