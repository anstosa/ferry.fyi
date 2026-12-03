//! exact pure demand-shock signal math over already-held numeric observations

use std::cmp::Ordering;

const SAME_DAY_HALF_LIFE_SECONDS: f64 = 90.0 * 60.0;
const SAME_DAY_TARGET_HORIZON_HOURS: f64 = 6.0;
const MIN_SAME_DAY_ROWS: usize = 3;
const MAX_SAME_DAY_ROWS: usize = 5;
const REGIME_SHRINK_PRIOR: f64 = 8.0;
const SAME_DAY_SHRINK_PRIOR: f64 = 3.0;
const MAX_REGIME_DELTA: f64 = 0.12;
const MAX_SAME_DAY_DELTA: f64 = 0.18;
const MAX_COMBINED_DELTA: f64 = 0.25;
const MIN_MATERIAL_DELTA: f64 = 0.01;

/// Hold only source capacity fields needed to normalize one occupied share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemandShockCapacityObservation {
    pub drive_up_capacity: f64,
    pub reservable_capacity: Option<f64>,
    pub total_capacity: f64,
}

/// Hold one already-derived same-day observed/reference residual occurrence.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemandShockSameDaySample {
    pub age_minutes: f64,
    pub observed_occupied_share: f64,
    pub reference_occupied_share: f64,
}

/// Preserve the complete nullable signal shape consumed by later composition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastDemandShockSignal {
    pub base_occupied_share: Option<f64>,
    pub effective_sample_size: f64,
    pub occupied_share_delta: f64,
    pub observed_occupied_share: f64,
    pub raw_residual: f64,
    pub reference_occupied_share: f64,
    pub sample_size: usize,
    pub target_occupied_share: Option<f64>,
}

/// Preserve both source components beside the final material adjustment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastDemandShockAdjustment {
    pub occupied_share_delta: f64,
    pub recent_regime: Option<ForecastDemandShockSignal>,
    pub same_day: Option<ForecastDemandShockSignal>,
}

/// Supply the caller-proven `2 ** exponent` primitive without hiding runtime drift.
pub trait ForecastDemandShockPow2Port {
    /// Evaluate one source-equivalent binary exponent observation.
    fn pow2(&mut self, exponent: f64) -> f64;
}

/// Calculate elapsed half-life decay after exact finite and positive validation.
pub fn get_half_life_weight(
    age_seconds: f64,
    half_life_seconds: f64,
    pow2: &mut impl ForecastDemandShockPow2Port,
) -> f64 {
    // invalid decay inputs have no usable weight
    if !age_seconds.is_finite()
        || !half_life_seconds.is_finite()
        || age_seconds < 0.0
        || half_life_seconds <= 0.0
    {
        return 0.0;
    }
    pow2.pow2(-age_seconds / half_life_seconds)
}

/// Calculate effective sample size from positive finite weights only.
pub fn get_effective_sample_size(weights: &[f64]) -> f64 {
    let mut weight_total = 0.0;
    let mut squared_weight_total = 0.0;
    // preserve source order while excluding unusable weights
    for weight in weights {
        // only positive finite weights contribute
        if !weight.is_finite() || *weight <= 0.0 {
            continue;
        }
        weight_total += weight;
        squared_weight_total += weight * weight;
    }
    // an unusable denominator yields the source zero sentinel
    if squared_weight_total > 0.0 {
        (weight_total * weight_total) / squared_weight_total
    } else {
        0.0
    }
}

/// Normalize one source occupied count into the target capacity space.
pub fn normalize_occupied_share(
    source: DemandShockCapacityObservation,
    target_capacity: f64,
) -> Option<f64> {
    // nonpositive capacities are the source nullable domain
    if source.total_capacity <= 0.0 || target_capacity <= 0.0 {
        return None;
    }
    let available = js_constrain(
        source.drive_up_capacity + source.reservable_capacity.unwrap_or(0.0),
        0.0,
        source.total_capacity,
    );
    let occupied_vehicles = js_constrain(
        source.total_capacity - available,
        0.0,
        source.total_capacity,
    );
    Some(js_constrain(occupied_vehicles, 0.0, target_capacity) / target_capacity)
}

/// Calculate one incremental recent-regime component from held cohort statistics.
pub fn get_incremental_regime_signal(
    base_occupied_share: f64,
    effective_sample_size: f64,
    observed_occupied_share: f64,
    reference_occupied_share: f64,
    sample_size: usize,
) -> ForecastDemandShockSignal {
    let raw_residual = observed_occupied_share - reference_occupied_share;
    let shrink = effective_sample_size / (effective_sample_size + REGIME_SHRINK_PRIOR);
    let target_occupied_share = constrain_share(reference_occupied_share + shrink * raw_residual);
    let occupied_share_delta = js_constrain(
        target_occupied_share - base_occupied_share,
        -MAX_REGIME_DELTA,
        MAX_REGIME_DELTA,
    );
    ForecastDemandShockSignal {
        base_occupied_share: Some(base_occupied_share),
        effective_sample_size,
        occupied_share_delta,
        observed_occupied_share,
        raw_residual,
        reference_occupied_share,
        sample_size,
        target_occupied_share: Some(target_occupied_share),
    }
}

/// Calculate one same-day component from held residual samples.
pub fn get_same_day_signal(
    hours_until_target: f64,
    samples: &[DemandShockSameDaySample],
    pow2: &mut impl ForecastDemandShockPow2Port,
) -> Option<ForecastDemandShockSignal> {
    let mut selected = samples
        .iter()
        .copied()
        .filter(|sample| {
            sample.age_minutes.is_finite()
                && sample.age_minutes >= 0.0
                && sample.observed_occupied_share.is_finite()
                && sample.reference_occupied_share.is_finite()
        })
        .collect::<Vec<_>>();
    // stable age ordering preserves equal-age input occurrences
    selected.sort_by(|left, right| {
        left.age_minutes
            .partial_cmp(&right.age_minutes)
            .expect("filtered finite ages compare")
    });
    selected.truncate(MAX_SAME_DAY_ROWS);
    // fewer than three usable completed residuals cannot form a signal
    if selected.len() < MIN_SAME_DAY_ROWS {
        return None;
    }
    let weights = selected
        .iter()
        .map(|sample| {
            get_half_life_weight(sample.age_minutes * 60.0, SAME_DAY_HALF_LIFE_SECONDS, pow2)
        })
        .collect::<Vec<_>>();
    let effective_sample_size = get_effective_sample_size(&weights);
    let raw_residual =
        get_weighted_mean(
            selected
                .iter()
                .zip(&weights)
                .map(|(sample, weight)| WeightedShare {
                    value: sample.observed_occupied_share - sample.reference_occupied_share,
                    weight: *weight,
                }),
        )
        .unwrap_or(0.0);
    let observed_occupied_share = get_weighted_mean(selected.iter().zip(&weights).map(
        |(sample, weight)| WeightedShare {
            value: sample.observed_occupied_share,
            weight: *weight,
        },
    ))
    .unwrap_or(0.0);
    let reference_occupied_share = get_weighted_mean(selected.iter().zip(&weights).map(
        |(sample, weight)| WeightedShare {
            value: sample.reference_occupied_share,
            weight: *weight,
        },
    ))
    .unwrap_or(0.0);
    let pre_decay = js_constrain(
        raw_residual * (effective_sample_size / (effective_sample_size + SAME_DAY_SHRINK_PRIOR)),
        -MAX_SAME_DAY_DELTA,
        MAX_SAME_DAY_DELTA,
    );
    // decay only inside the strict-positive inclusive six-hour horizon
    let horizon_decay =
        if hours_until_target > 0.0 && hours_until_target <= SAME_DAY_TARGET_HORIZON_HOURS {
            pow2.pow2(-hours_until_target / 2.0)
        } else {
            0.0
        };
    Some(ForecastDemandShockSignal {
        base_occupied_share: None,
        effective_sample_size,
        occupied_share_delta: pre_decay * horizon_decay,
        observed_occupied_share,
        raw_residual,
        reference_occupied_share,
        sample_size: selected.len(),
        target_occupied_share: None,
    })
}

/// Apply the source asymmetric warning-loss policy to one combined delta.
pub fn regularize_demand_shock_delta(occupied_share_delta: f64) -> f64 {
    let bounded_delta = js_constrain(
        occupied_share_delta,
        -MAX_COMBINED_DELTA,
        MAX_COMBINED_DELTA,
    );
    // positive overload evidence remains fully responsive
    if bounded_delta >= 0.0 {
        return bounded_delta;
    }
    let magnitude = bounded_delta.abs() / MAX_COMBINED_DELTA;
    -MAX_COMBINED_DELTA * magnitude * magnitude
}

/// Combine nullable bounded components and remove only strictly immaterial output.
pub fn combine_demand_shock_signals(
    recent_regime: Option<ForecastDemandShockSignal>,
    same_day: Option<ForecastDemandShockSignal>,
) -> ForecastDemandShockAdjustment {
    let combined = js_constrain(
        recent_regime.map_or(0.0, |signal| signal.occupied_share_delta)
            + same_day.map_or(0.0, |signal| signal.occupied_share_delta),
        -MAX_COMBINED_DELTA,
        MAX_COMBINED_DELTA,
    );
    let regularized = regularize_demand_shock_delta(combined);
    // only strictly sub-threshold output becomes the zero sentinel
    let occupied_share_delta = if regularized.abs() < MIN_MATERIAL_DELTA {
        0.0
    } else {
        regularized
    };
    ForecastDemandShockAdjustment {
        occupied_share_delta,
        recent_regime,
        same_day,
    }
}

#[derive(Clone, Copy)]
pub(super) struct WeightedShare {
    pub(super) value: f64,
    pub(super) weight: f64,
}

/// Calculate a source-ordered weighted mean over finite positive-weight values.
pub(super) fn get_weighted_mean(values: impl IntoIterator<Item = WeightedShare>) -> Option<f64> {
    let mut weighted_total = 0.0;
    let mut total_weight = 0.0;
    // preserve source accumulation order after exact validity filtering
    for value in values {
        // unusable values or weights are excluded rather than poisoning the mean
        if !value.value.is_finite() || !value.weight.is_finite() || value.weight <= 0.0 {
            continue;
        }
        weighted_total += value.value * value.weight;
        total_weight += value.weight;
    }
    // only a positive accumulated denominator produces a value
    if total_weight > 0.0 {
        Some(weighted_total / total_weight)
    } else {
        None
    }
}

/// Constrain one share to the source unit interval.
fn constrain_share(value: f64) -> f64 {
    js_constrain(value, 0.0, 1.0)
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
    // ordered inputs retain the greater source operand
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
    // ordered inputs retain the lesser source operand
    match left.partial_cmp(&right).expect("non-NaN values compare") {
        Ordering::Less | Ordering::Equal => left,
        Ordering::Greater => right,
    }
}

/// Match the shared TypeScript constrain helper.
fn js_constrain(input: f64, minimum: f64, maximum: f64) -> f64 {
    js_math_min(js_math_max(input, minimum), maximum)
}

#[cfg(test)]
#[path = "forecast_demand_shock_signal_tests.rs"]
mod tests;
