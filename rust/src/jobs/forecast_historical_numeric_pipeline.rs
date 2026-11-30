//! exact pure numeric historical estimate stage after ordered sample normalization

use std::cmp::Ordering;

use crate::{
    contract::{ForecastFullRisk, ForecastRouteClass},
    jobs::{
        forecast_historical_capacity_statistics::{
            NormalizedHistoricalCapacitySample, WeightedHistoricalValue, weighted_mean,
        },
        forecast_peak_calibration::{
            ForecastCapacityPair, ForecastPeakCalibration, ForecastPeakCapacityError,
            ForecastPeakDemandProfile, get_peak_demand_capacity,
        },
    },
};

const MAX_COMBINED_DELTA: f64 = 0.25;

/// Hold only the already-computed demand-shock adjustment consumed by this numeric stage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHeldDemandShockAdjustment {
    pub occupied_share_delta: f64,
}

/// Distinguish the baseline path from an explicit candidate evaluation context.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ForecastHistoricalNumericContext {
    Baseline,
    Candidate {
        adjustment: Option<ForecastHeldDemandShockAdjustment>,
        baseline_full_probability: f64,
    },
}

/// Return only numeric estimate outputs needed by later factor and merge stages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalNumericEstimate {
    pub calibration: ForecastPeakCalibration,
    pub capacity: ForecastCapacityPair,
    pub full_probability: f64,
    pub full_risk: ForecastFullRisk,
    pub route_class: ForecastRouteClass,
    pub sample_size: usize,
    pub weight: f64,
}

/// Fail closed only on the accepted NaN quantile integration domain.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastHistoricalNumericError {
    PeakCapacity(ForecastPeakCapacityError),
}

impl From<ForecastPeakCapacityError> for ForecastHistoricalNumericError {
    /// Preserve the accepted peak-domain error without fallback capacity.
    fn from(value: ForecastPeakCapacityError) -> Self {
        Self::PeakCapacity(value)
    }
}

/// Execute baseline or explicit candidate numeric estimation over ordered samples.
pub fn get_historical_numeric_estimate(
    normalized_samples: &[NormalizedHistoricalCapacitySample],
    profile: ForecastPeakDemandProfile,
    target_total_capacity: f64,
    persisted_full_bias: Option<f64>,
    context: ForecastHistoricalNumericContext,
) -> Result<Option<ForecastHistoricalNumericEstimate>, ForecastHistoricalNumericError> {
    // empty comparable history is the source's normal no-estimate branch
    if normalized_samples.is_empty() {
        return Ok(None);
    }
    let adjustment = match context {
        ForecastHistoricalNumericContext::Baseline => None,
        ForecastHistoricalNumericContext::Candidate { adjustment, .. } => adjustment,
    };
    let shifted_samples;
    let estimation_samples = if let Some(adjustment) = adjustment {
        shifted_samples = shift_capacity_samples_for_demand(
            normalized_samples,
            adjustment.occupied_share_delta,
            target_total_capacity,
        );
        shifted_samples.as_slice()
    } else {
        normalized_samples
    };
    // retain source order for both weighted mean accumulations
    let drive_values = estimation_samples
        .iter()
        .map(|sample| WeightedHistoricalValue {
            value: sample.drive_up_capacity,
            weight: sample.weight,
        })
        .collect::<Vec<_>>();
    let reservable_values = estimation_samples
        .iter()
        .map(|sample| WeightedHistoricalValue {
            value: sample.reservable_capacity,
            weight: sample.weight,
        })
        .collect::<Vec<_>>();
    let mean_capacity = ForecastCapacityPair {
        drive_up_capacity: js_round(weighted_mean(&drive_values), 0),
        reservable_capacity: Some(js_round(weighted_mean(&reservable_values), 0)),
    };
    let demand_capacity = get_peak_demand_capacity(
        estimation_samples,
        mean_capacity,
        profile,
        target_total_capacity,
        persisted_full_bias,
    )?;
    let candidate_full_probability = match context {
        ForecastHistoricalNumericContext::Baseline => demand_capacity.calibration.full_probability,
        ForecastHistoricalNumericContext::Candidate {
            adjustment,
            baseline_full_probability,
        } => regularize_demand_shock_probability(
            baseline_full_probability,
            demand_capacity.calibration.full_probability,
            adjustment.map_or(0.0, |value| value.occupied_share_delta),
        ),
    };
    let mut candidate_calibration = demand_capacity.calibration;
    candidate_calibration.full_probability = candidate_full_probability;
    candidate_calibration.full_risk = full_risk(candidate_full_probability);
    let candidate_capacity = if let Some(adjustment) = adjustment {
        align_demand_shock_point_estimate(
            demand_capacity.capacity,
            candidate_full_probability,
            adjustment.occupied_share_delta,
            target_total_capacity,
        )
    } else {
        demand_capacity.capacity
    };
    let mut original_weight = 0.0;
    // sum original sampled weights rather than shifted estimation values
    for sample in normalized_samples {
        original_weight += sample.weight;
    }
    Ok(Some(ForecastHistoricalNumericEstimate {
        calibration: candidate_calibration,
        capacity: candidate_capacity,
        full_probability: candidate_full_probability,
        full_risk: candidate_calibration.full_risk,
        route_class: candidate_calibration.route_class,
        sample_size: normalized_samples.len(),
        weight: js_round(original_weight, 2),
    }))
}

/// Shift every exact estimator sample without changing order, weight or route class evidence.
pub fn shift_capacity_samples_for_demand(
    samples: &[NormalizedHistoricalCapacitySample],
    occupied_share_delta: f64,
    target_capacity: f64,
) -> Vec<NormalizedHistoricalCapacitySample> {
    samples
        .iter()
        .map(|sample| shift_capacity_for_demand(*sample, occupied_share_delta, target_capacity))
        .collect()
}

/// Regularize a shifted probability toward its exact explicit candidate baseline.
pub fn regularize_demand_shock_probability(
    baseline_probability: f64,
    shifted_probability: f64,
    occupied_share_delta: f64,
) -> f64 {
    let linear_weight = js_constrain(occupied_share_delta.abs() / MAX_COMBINED_DELTA, 0.0, 1.0);
    let weight = if occupied_share_delta > 0.0 {
        linear_weight * (2.0 - linear_weight)
    } else {
        linear_weight * linear_weight
    };
    let baseline = js_constrain(baseline_probability, 0.0, 1.0);
    let shifted = js_constrain(shifted_probability, 0.0, 1.0);
    baseline + weight * (shifted - baseline)
}

/// Align a material candidate point with a non-strict-full probability.
pub fn align_demand_shock_point_estimate(
    capacity: ForecastCapacityPair,
    full_probability: f64,
    occupied_share_delta: f64,
    target_capacity: f64,
) -> ForecastCapacityPair {
    // inactive, invalid or strict-full candidates preserve the selected point
    if occupied_share_delta == 0.0 || target_capacity <= 0.0 || full_probability >= 0.5 {
        return capacity;
    }
    let available_capacity = js_constrain(
        capacity.drive_up_capacity + capacity.reservable_capacity.unwrap_or(0.0),
        0.0,
        target_capacity,
    );
    let first_non_strict_capacity = (target_capacity * 0.02).floor() + 1.0;
    // already coherent point estimates remain unchanged
    if available_capacity >= first_non_strict_capacity {
        return capacity;
    }
    ForecastCapacityPair {
        drive_up_capacity: capacity.drive_up_capacity
            + (first_non_strict_capacity - available_capacity),
        ..capacity
    }
}

/// Shift one normalized capacity pair by the exact bounded occupied-share delta.
fn shift_capacity_for_demand(
    sample: NormalizedHistoricalCapacitySample,
    occupied_share_delta: f64,
    target_capacity: f64,
) -> NormalizedHistoricalCapacitySample {
    // invalid targets and exact signed zero preserve the sample
    if target_capacity <= 0.0 || occupied_share_delta == 0.0 {
        return sample;
    }
    let bounded_delta = js_constrain(
        occupied_share_delta,
        -MAX_COMBINED_DELTA,
        MAX_COMBINED_DELTA,
    );
    let available_total = js_constrain(
        sample.drive_up_capacity + sample.reservable_capacity,
        0.0,
        target_capacity,
    );
    let occupied_vehicle_delta = js_math_round(bounded_delta * target_capacity);
    // increased demand consumes drive-up capacity before reservable capacity
    if occupied_vehicle_delta > 0.0 {
        let drive_up_reduction = js_math_min(sample.drive_up_capacity, occupied_vehicle_delta);
        let reservable_reduction = js_math_min(
            sample.reservable_capacity,
            occupied_vehicle_delta - drive_up_reduction,
        );
        return NormalizedHistoricalCapacitySample {
            drive_up_capacity: sample.drive_up_capacity - drive_up_reduction,
            reservable_capacity: sample.reservable_capacity - reservable_reduction,
            ..sample
        };
    }
    let added_availability =
        js_math_min(-occupied_vehicle_delta, target_capacity - available_total);
    NormalizedHistoricalCapacitySample {
        drive_up_capacity: sample.drive_up_capacity + added_availability,
        ..sample
    }
}

/// Classify exact candidate probability bands after regularization.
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
pub(super) fn js_round(input: f64, decimals: i32) -> f64 {
    let scale = 10.0_f64.powi(decimals);
    js_math_round((input + f64::EPSILON) * scale) / scale
}

#[cfg(test)]
#[path = "forecast_historical_numeric_pipeline_tests.rs"]
mod tests;
