//! exact pure peak calibration and capacity selection over accepted historical statistics

use std::cmp::Ordering;

use crate::{
    contract::{ForecastFullRisk, ForecastRouteClass},
    jobs::forecast_historical_capacity_statistics::{
        NormalizedHistoricalCapacitySample, WeightedHistoricalValue, WeightedQuantileError,
        get_route_class, get_weighted_share, weighted_mean, weighted_quantile,
    },
};

/// Preserve nullable mean capacity while peak splits always materialize reservable capacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastCapacityPair {
    pub drive_up_capacity: f64,
    pub reservable_capacity: Option<f64>,
}

/// Hold only target demand-profile fields consumed by peak calibration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastPeakDemandProfile {
    pub calendar_total_pressure: f64,
    pub days_until_holiday: Option<f64>,
    pub is_holiday_date: bool,
    pub is_holiday_window: bool,
}

/// Expose every source peak-calibration output with canonical generated classes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastPeakCalibration {
    pub demand_pressure: f64,
    pub full_probability: f64,
    pub full_risk: ForecastFullRisk,
    pub route_class: ForecastRouteClass,
    pub should_use_peak_capacity: bool,
    pub weighted_full_share: f64,
    pub weighted_fullish_share: f64,
    pub weighted_quantile: f64,
}

/// Pair the selected capacity with the exact calibration that selected it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastPeakDemandCapacity {
    pub calibration: ForecastPeakCalibration,
    pub capacity: ForecastCapacityPair,
}

/// Keep NaN sort values behind the accepted typed quantile integration gate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPeakCapacityError {
    UnclassifiedQuantileDomain(WeightedQuantileError),
}

impl From<WeightedQuantileError> for ForecastPeakCapacityError {
    /// Preserve the accepted quantile error without classifying or skipping a sample.
    fn from(value: WeightedQuantileError) -> Self {
        Self::UnclassifiedQuantileDomain(value)
    }
}

/// Calculate exact historical peak pressure, probability and route calibration.
pub fn get_peak_calibration(
    samples: &[NormalizedHistoricalCapacitySample],
    profile: ForecastPeakDemandProfile,
    target_total_capacity: f64,
    persisted_full_bias: Option<f64>,
) -> ForecastPeakCalibration {
    let full_threshold = js_math_max(1.0, js_round(target_total_capacity * 0.02, 0));
    let fullish_threshold = js_math_max(4.0, js_round(target_total_capacity * 0.1, 0));
    let scarce_threshold = js_math_max(8.0, js_round(target_total_capacity * 0.2, 0));
    let busy_threshold = js_math_max(12.0, js_round(target_total_capacity * 0.35, 0));
    let weighted_full_share = get_weighted_share(samples, |sample| {
        available_sample_capacity(sample) <= full_threshold
    });
    let weighted_fullish_share = get_weighted_share(samples, |sample| {
        available_sample_capacity(sample) <= fullish_threshold
    });
    let weighted_scarce_share = get_weighted_share(samples, |sample| {
        available_sample_capacity(sample) <= scarce_threshold
    });
    let weighted_busy_share = get_weighted_share(samples, |sample| {
        available_sample_capacity(sample) <= busy_threshold
    });
    let route_class = get_route_class(samples, weighted_scarce_share);
    let holiday_pressure = holiday_pressure(profile);
    let reservation_pressure = if route_class == ForecastRouteClass::Reservation {
        0.06
    } else {
        0.0
    };
    let variance_pressure = if route_class == ForecastRouteClass::HighVariance {
        0.08
    } else {
        0.0
    };
    let learned_pressure = js_constrain(persisted_full_bias.unwrap_or(1.0) - 1.0, -0.12, 0.2);
    let demand_pressure = js_constrain(
        weighted_full_share * 1.4
            + weighted_fullish_share * 0.6
            + weighted_scarce_share * 0.25
            + weighted_busy_share * 0.1
            + holiday_pressure
            + profile.calendar_total_pressure
            + reservation_pressure
            + variance_pressure
            + learned_pressure,
        0.0,
        1.0,
    );
    let full_probability = js_round(
        js_constrain(
            weighted_full_share
                + weighted_fullish_share * 0.35
                + holiday_pressure * weighted_scarce_share
                + profile.calendar_total_pressure * 0.35
                + variance_pressure,
            0.0,
            1.0,
        ),
        2,
    );
    let weighted_quantile = js_constrain(0.5 - demand_pressure * 0.35, 0.15, 0.5);
    ForecastPeakCalibration {
        demand_pressure,
        full_probability,
        full_risk: full_risk(full_probability),
        route_class,
        should_use_peak_capacity: profile.is_holiday_date
            || profile.days_until_holiday == Some(1.0)
            || profile.calendar_total_pressure >= 0.1
            || demand_pressure >= 0.35,
        weighted_full_share,
        weighted_fullish_share,
        weighted_quantile,
    }
}

/// Split selected total availability by the source weighted reservable share.
pub fn split_available_capacity(
    total_available: f64,
    samples: &[NormalizedHistoricalCapacitySample],
) -> ForecastCapacityPair {
    // retain source sample order for weighted binary64 accumulation
    let weighted_shares = samples
        .iter()
        .map(|sample| {
            let available_capacity = available_sample_capacity(sample);
            WeightedHistoricalValue {
                value: if js_truthy_number(available_capacity) {
                    sample.reservable_capacity / available_capacity
                } else {
                    0.0
                },
                weight: sample.weight,
            }
        })
        .collect::<Vec<_>>();
    let reservable_share = weighted_mean(&weighted_shares);
    let reservable_capacity = js_round(total_available * reservable_share, 0);
    ForecastCapacityPair {
        drive_up_capacity: total_available - reservable_capacity,
        reservable_capacity: Some(reservable_capacity),
    }
}

/// Select mean or peak availability and preserve the source strict full branch.
pub fn get_peak_demand_capacity(
    samples: &[NormalizedHistoricalCapacitySample],
    mean_capacity: ForecastCapacityPair,
    profile: ForecastPeakDemandProfile,
    target_total_capacity: f64,
    persisted_full_bias: Option<f64>,
) -> Result<ForecastPeakDemandCapacity, ForecastPeakCapacityError> {
    let calibration =
        get_peak_calibration(samples, profile, target_total_capacity, persisted_full_bias);
    // non-peak paths preserve the actual nullable mean reservable capacity
    if !calibration.should_use_peak_capacity {
        return Ok(ForecastPeakDemandCapacity {
            calibration,
            capacity: mean_capacity,
        });
    }
    // retain source sample order before the accepted stable quantile
    let available_samples = samples
        .iter()
        .map(|sample| WeightedHistoricalValue {
            value: available_sample_capacity(sample),
            weight: sample.weight,
        })
        .collect::<Vec<_>>();
    let quantile_available = weighted_quantile(&available_samples, calibration.weighted_quantile)?;
    let mean_available = available_pair_capacity(mean_capacity);
    let mut selected_available = js_math_min(mean_available, quantile_available);
    // likely or high risk becomes strict full only with observed full weighted history
    if matches!(
        calibration.full_risk,
        ForecastFullRisk::Likely | ForecastFullRisk::High
    ) && calibration.weighted_full_share > 0.0
        && calibration.weighted_fullish_share >= calibration.weighted_full_share
    {
        selected_available = 0.0;
    }
    Ok(ForecastPeakDemandCapacity {
        calibration,
        capacity: split_available_capacity(js_round(selected_available, 0), samples),
    })
}

/// Return one normalized sample's total available capacity.
fn available_sample_capacity(sample: &NormalizedHistoricalCapacitySample) -> f64 {
    sample.drive_up_capacity + sample.reservable_capacity
}

/// Return one nullable capacity pair's total available capacity.
fn available_pair_capacity(capacity: ForecastCapacityPair) -> f64 {
    capacity.drive_up_capacity + capacity.reservable_capacity.unwrap_or(0.0)
}

/// Apply exact holiday pressure precedence.
fn holiday_pressure(profile: ForecastPeakDemandProfile) -> f64 {
    // actual holiday dates take first priority
    if profile.is_holiday_date {
        return 0.18;
    }
    // the day before a holiday takes second priority
    if profile.days_until_holiday == Some(1.0) {
        return 0.12;
    }
    // the remaining nearby travel window takes third priority
    if profile.is_holiday_window {
        return 0.07;
    }
    0.0
}

/// Classify exact rounded full probability bands.
fn full_risk(full_probability: f64) -> ForecastFullRisk {
    // high risk is strictly above eighty percent
    if full_probability > 0.8 {
        return ForecastFullRisk::High;
    }
    // likely risk includes exactly one half
    if full_probability >= 0.5 {
        return ForecastFullRisk::Likely;
    }
    // unlikely risk includes exactly one fifth
    if full_probability >= 0.2 {
        return ForecastFullRisk::Unlikely;
    }
    ForecastFullRisk::Low
}

/// Match JavaScript numeric truthiness for split denominators.
fn js_truthy_number(value: f64) -> bool {
    value != 0.0 && !value.is_nan()
}

/// Match two-argument JavaScript Math.max including NaN and signed zero.
fn js_math_max(left: f64, right: f64) -> f64 {
    // any NaN poisons JavaScript Math.max
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // equal zeros choose positive zero when either input is positive
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    // ordinary ordered inputs retain the greater source operand
    match left.partial_cmp(&right).expect("non-NaN values compare") {
        Ordering::Less => right,
        Ordering::Equal | Ordering::Greater => left,
    }
}

/// Match two-argument JavaScript Math.min including NaN and signed zero.
fn js_math_min(left: f64, right: f64) -> f64 {
    // any NaN poisons JavaScript Math.min
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // equal zeros choose negative zero when either input is negative
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_negative() || right.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    // ordinary ordered inputs retain the lesser source operand
    match left.partial_cmp(&right).expect("non-NaN values compare") {
        Ordering::Less | Ordering::Equal => left,
        Ordering::Greater => right,
    }
}

/// Match the shared TypeScript constrain helper.
fn js_constrain(input: f64, minimum: f64, maximum: f64) -> f64 {
    js_math_min(js_math_max(input, minimum), maximum)
}

/// Match JavaScript Math.round including its negative-zero interval.
fn js_math_round(value: f64) -> f64 {
    // exceptional values and signed zero return unchanged
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let floor = value.floor();
    let fraction = value - floor;
    let rounded = if fraction < 0.5 { floor } else { floor + 1.0 };
    // results between negative one-half and zero retain a negative sign
    if rounded == 0.0 && value < 0.0 {
        -0.0
    } else {
        rounded
    }
}

/// Match the shared decimal round helper's addition and scaling order.
fn js_round(input: f64, decimals: i32) -> f64 {
    let scale = 10.0_f64.powi(decimals);
    js_math_round((input + f64::EPSILON) * scale) / scale
}

#[cfg(test)]
#[path = "forecast_peak_calibration_tests.rs"]
mod tests;
