//! Deterministic sailing timing and vehicle-capacity probability computation.

extern crate alloc;

use alloc::{vec, vec::Vec};

use super::sailing_recommendations::generated_request::{
    FillTimingCapacity, FillTimingCapacityState, SailingAssessmentChance,
    SailingAssessmentChanceBasis, SailingAssessmentChanceDepletionRateRange,
    SailingAssessmentChanceModelVersion, SailingAssessmentEligibilityReason,
    SailingAssessmentSpacesAtArrivalRange, TravelMode, TravelUncertainty,
    TravelUncertaintyModelVersion,
};

pub const TRAVEL_QUANTILE_COUNT: usize = 101;
pub const MAX_MODELED_BUFFER_MINUTES: usize = 60;

/// Inputs used to derive the documented travel-time prior.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CreateTravelUncertaintyInput {
    pub duration_seconds: f64,
    pub mode: TravelMode,
    pub route_requested_at: f64,
    pub static_duration_seconds: Option<f64>,
    pub traffic_aware: bool,
}

/// Narrow projection produced by the existing fill-timing estimator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillTimingRateDistribution {
    pub anchor_at: f64,
    pub spaces_at_anchor: f64,
    pub minimum: f64,
    pub most_likely: f64,
    pub maximum: f64,
}

/// Inputs used to combine timing and vehicle-capacity probabilities.
#[derive(Clone, Copy, Debug)]
pub struct EstimateSailingChanceInput<'a> {
    pub arrival_at: f64,
    pub capacity: Option<&'a FillTimingCapacity>,
    pub eligibility_reason: Option<SailingAssessmentEligibilityReason>,
    pub forecast_full_probability: Option<f64>,
    pub latest_arrival_at: f64,
    pub mode: TravelMode,
    pub rate_distribution: Option<FillTimingRateDistribution>,
    pub travel_uncertainty: &'a TravelUncertainty,
}

/// Exact generated response projections owned by the chance computation.
#[derive(Clone, Debug, PartialEq)]
pub struct SailingChanceEstimate {
    pub chance: SailingAssessmentChance,
    pub spaces_at_arrival_range: Option<SailingAssessmentSpacesAtArrivalRange>,
}

/// Reproduce two-argument JavaScript `Math.max`, including NaN and signed zero.
fn javascript_max(left: f64, right: f64) -> f64 {
    // JavaScript propagates NaN instead of selecting the other operand
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // either positive zero wins when both operands compare equal to zero
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    // preserve the greater ordinary or infinite value
    if left > right { left } else { right }
}

/// Reproduce two-argument JavaScript `Math.min`, including NaN and signed zero.
fn javascript_min(left: f64, right: f64) -> f64 {
    // JavaScript propagates NaN instead of selecting the other operand
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // either negative zero wins when both operands compare equal to zero
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_negative() || right.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    // preserve the lesser ordinary or infinite value
    if left < right { left } else { right }
}

/// Normalize one trusted provider duration to finite nonnegative seconds.
fn finite_seconds(value: f64) -> f64 {
    // reject nonfinite provider input before arithmetic
    if value.is_finite() {
        javascript_max(0.0, value)
    } else {
        0.0
    }
}

/// Derive the exact triangular travel-time prior used by the TypeScript service.
pub fn create_travel_uncertainty(input: CreateTravelUncertaintyInput) -> TravelUncertainty {
    let duration = finite_seconds(input.duration_seconds);
    // replace a nonfinite request clock with the source default
    let requested_at = if input.route_requested_at.is_finite() {
        input.route_requested_at
    } else {
        0.0
    };
    // retain only a finite nonnegative static duration
    let static_duration = input
        .static_duration_seconds
        .filter(|value| value.is_finite() && *value >= 0.0)
        .unwrap_or(duration);
    let mut width_seconds = javascript_max(
        javascript_max(120.0, 0.15 * duration),
        (duration - static_duration).abs(),
    );
    // widen driving when the provider did not retain traffic awareness
    if input.mode == TravelMode::Drive && !input.traffic_aware {
        width_seconds = javascript_max(javascript_max(width_seconds, 300.0), 0.25 * duration);
    }
    TravelUncertainty {
        earliest_arrival_at: requested_at + javascript_max(0.0, duration - width_seconds),
        latest_arrival_at: requested_at + duration + width_seconds,
        model_version: TravelUncertaintyModelVersion::TriangularTravelV1,
        width_seconds,
    }
}

/// Sample one midpoint quantile from a triangular distribution.
fn triangular_quantile(probability: f64, minimum: f64, most_likely: f64, maximum: f64) -> f64 {
    // collapse an exact point distribution
    if minimum == maximum {
        return minimum;
    }
    let width = maximum - minimum;
    let mode_probability = (most_likely - minimum) / width;
    // invert the rising side before the modal probability
    if probability < mode_probability {
        return minimum + (probability * width * (most_likely - minimum)).sqrt();
    }
    maximum - ((1.0 - probability) * width * (maximum - most_likely)).sqrt()
}

/// Create the fixed midpoint quantiles used for deterministic integration.
fn travel_samples(arrival_at: f64, uncertainty: &TravelUncertainty) -> Vec<f64> {
    let minimum = uncertainty.earliest_arrival_at;
    let maximum = uncertainty.latest_arrival_at;
    let mode = javascript_min(maximum, javascript_max(minimum, arrival_at));
    // sample each fixed midpoint in ascending order
    (0..TRAVEL_QUANTILE_COUNT)
        .map(|index| {
            triangular_quantile(
                (index as f64 + 0.5) / TRAVEL_QUANTILE_COUNT as f64,
                minimum,
                mode,
                maximum,
            )
        })
        .collect()
}

/// Evaluate the strict CDF for one triangular depletion-rate prior.
fn strict_triangular_cdf(threshold: f64, distribution: FillTimingRateDistribution) -> f64 {
    // preserve strict comparison for a point-mass rate
    if distribution.minimum == distribution.maximum {
        return if threshold > distribution.minimum {
            1.0
        } else {
            0.0
        };
    }
    // reject rates at or below the support
    if threshold <= distribution.minimum {
        return 0.0;
    }
    // accept every rate above the support
    if threshold >= distribution.maximum {
        return 1.0;
    }
    let width = distribution.maximum - distribution.minimum;
    // integrate the rising density through the most likely value
    if threshold <= distribution.most_likely && distribution.most_likely > distribution.minimum {
        return ((threshold - distribution.minimum) * (threshold - distribution.minimum))
            / (width * (distribution.most_likely - distribution.minimum));
    }
    1.0 - ((distribution.maximum - threshold) * (distribution.maximum - threshold))
        / (width * (distribution.maximum - distribution.most_likely))
}

/// Calculate capacity survival for one sampled arrival.
fn capacity_probability_at(arrival_at: f64, distribution: FillTimingRateDistribution) -> f64 {
    let elapsed_minutes = javascript_max(0.0, arrival_at - distribution.anchor_at) / 60.0;
    // retain positive anchor space before any depletion interval
    if elapsed_minutes == 0.0 {
        return if distribution.spaces_at_anchor > 0.0 {
            1.0
        } else {
            0.0
        };
    }
    strict_triangular_cdf(
        distribution.spaces_at_anchor / elapsed_minutes,
        distribution,
    )
}

/// Return one repeated nullable probability band.
fn repeated(value: Option<f64>) -> Vec<Option<f64>> {
    vec![value; MAX_MODELED_BUFFER_MINUTES + 1]
}

/// Build one generated chance projection with common model metadata.
fn chance(
    basis: SailingAssessmentChanceBasis,
    capacity_probability: Option<f64>,
    depletion_rate_range: Option<SailingAssessmentChanceDepletionRateRange>,
    forecast_full_probability: Option<f64>,
    probabilities: Vec<Option<f64>>,
    timing_probabilities: Vec<f64>,
) -> SailingAssessmentChance {
    SailingAssessmentChance {
        basis,
        capacity_probability,
        depletion_rate_range,
        forecast_full_probability,
        model_version: SailingAssessmentChanceModelVersion::JointTriangularV1,
        probabilities,
        timing_probabilities,
    }
}

/// Calculate the exact joint timing and vehicle-capacity prior.
pub fn estimate_sailing_chance(input: EstimateSailingChanceInput<'_>) -> SailingChanceEstimate {
    let is_drive = input.mode == TravelMode::Drive;
    // vehicle capacity contributes only to driving requests
    let basis = if is_drive {
        SailingAssessmentChanceBasis::TimingAndCapacity
    } else {
        SailingAssessmentChanceBasis::TimingOnly
    };
    let samples = travel_samples(input.arrival_at, input.travel_uncertainty);
    // evaluate every supported buffer minute against the same travel samples
    let timing_probabilities: Vec<f64> = (0..=MAX_MODELED_BUFFER_MINUTES)
        .map(|buffer_minutes| {
            let cutoff = input.latest_arrival_at - buffer_minutes as f64 * 60.0;
            samples
                .iter()
                .filter(|sample_arrival| **sample_arrival <= cutoff)
                .count() as f64
                / samples.len() as f64
        })
        .collect();
    // hard-zero structurally ineligible sailings while retaining timing context
    if input.eligibility_reason.is_some() {
        return SailingChanceEstimate {
            chance: chance(
                basis,
                None,
                None,
                None,
                repeated(Some(0.0)),
                timing_probabilities,
            ),
            spaces_at_arrival_range: None,
        };
    }
    // preserve direct observed fullness as a deterministic driver result
    if is_drive
        && input
            .capacity
            .is_some_and(|capacity| capacity.state == FillTimingCapacityState::AlreadyFull)
    {
        return SailingChanceEstimate {
            chance: chance(
                basis,
                Some(0.0),
                None,
                None,
                repeated(Some(0.0)),
                timing_probabilities,
            ),
            spaces_at_arrival_range: Some(SailingAssessmentSpacesAtArrivalRange {
                minimum: 0.0,
                maximum: 0.0,
            }),
        };
    }
    // ignore vehicle capacity for non-driving modes
    if !is_drive {
        return SailingChanceEstimate {
            chance: chance(
                basis,
                None,
                None,
                None,
                timing_probabilities.iter().copied().map(Some).collect(),
                timing_probabilities,
            ),
            spaces_at_arrival_range: None,
        };
    }
    let capacity_unavailable = input.capacity.is_none()
        || input
            .capacity
            .is_some_and(|capacity| capacity.state == FillTimingCapacityState::Unavailable)
        || input.rate_distribution.is_none();
    // use forecast risk only when live capacity cannot anchor a depletion curve
    if capacity_unavailable {
        // accept only a finite probability inside the closed unit interval
        let valid_forecast = input.forecast_full_probability.filter(|probability| {
            probability.is_finite() && *probability >= 0.0 && *probability <= 1.0
        });
        // retain calibrated risk without fabricating a live anchor or fill rate
        if let Some(forecast_full_probability) = valid_forecast {
            let capacity_probability = 1.0 - forecast_full_probability;
            let probabilities = timing_probabilities
                .iter()
                .map(|timing| Some(*timing * capacity_probability))
                .collect();
            return SailingChanceEstimate {
                chance: chance(
                    basis,
                    Some(capacity_probability),
                    None,
                    Some(forecast_full_probability),
                    probabilities,
                    timing_probabilities,
                ),
                spaces_at_arrival_range: None,
            };
        }
        return SailingChanceEstimate {
            chance: chance(
                basis,
                None,
                None,
                None,
                repeated(None),
                timing_probabilities,
            ),
            spaces_at_arrival_range: None,
        };
    }
    let distribution = input
        .rate_distribution
        .expect("capacity availability requires a rate distribution");
    // evaluate capacity survival for the exact shared travel samples
    let capacity_probabilities: Vec<f64> = samples
        .iter()
        .map(|sample_arrival| capacity_probability_at(*sample_arrival, distribution))
        .collect();
    let capacity_probability = capacity_probabilities.iter().sum::<f64>() / samples.len() as f64;
    // integrate joint timing and capacity at every buffer minute
    let probabilities = (0..=MAX_MODELED_BUFFER_MINUTES)
        .map(|buffer_minutes| {
            let cutoff = input.latest_arrival_at - buffer_minutes as f64 * 60.0;
            let probability = samples
                .iter()
                .zip(&capacity_probabilities)
                .map(|(sample_arrival, capacity_probability)| {
                    // retain capacity only for samples that also meet the timing cutoff
                    if *sample_arrival <= cutoff {
                        *capacity_probability
                    } else {
                        0.0
                    }
                })
                .sum::<f64>()
                / samples.len() as f64;
            Some(probability)
        })
        .collect();
    let earliest_elapsed_minutes = javascript_max(
        0.0,
        input.travel_uncertainty.earliest_arrival_at - distribution.anchor_at,
    ) / 60.0;
    let latest_elapsed_minutes = javascript_max(
        0.0,
        input.travel_uncertainty.latest_arrival_at - distribution.anchor_at,
    ) / 60.0;
    let spaces_at_arrival_range = SailingAssessmentSpacesAtArrivalRange {
        maximum: javascript_max(
            0.0,
            distribution.spaces_at_anchor - distribution.minimum * earliest_elapsed_minutes,
        ),
        minimum: javascript_max(
            0.0,
            distribution.spaces_at_anchor - distribution.maximum * latest_elapsed_minutes,
        ),
    };
    SailingChanceEstimate {
        chance: chance(
            basis,
            Some(capacity_probability),
            Some(SailingAssessmentChanceDepletionRateRange {
                minimum: distribution.minimum,
                most_likely: distribution.most_likely,
                maximum: distribution.maximum,
            }),
            None,
            probabilities,
            timing_probabilities,
        ),
        spaces_at_arrival_range: Some(spaces_at_arrival_range),
    }
}

#[cfg(test)]
mod tests {
    use super::super::sailing_recommendations::generated_request::{
        FillTimingCapacityConfidence, FillTimingCapacityModelVersion,
    };
    use super::*;

    const TYPESCRIPT_SOURCE: &str = include_str!("../../../server/lib/sailingChance.ts");
    const CONTRACT_SOURCE: &str =
        include_str!("../../../shared/contracts/sailingRecommendations.ts");

    /// Construct the minimal generated capacity projection required by this computation.
    fn capacity(state: FillTimingCapacityState) -> FillTimingCapacity {
        FillTimingCapacity {
            anchor_age_seconds: None,
            anchor_at: None,
            confidence: FillTimingCapacityConfidence::Low,
            fill_at: None,
            fill_range: None,
            model_version: FillTimingCapacityModelVersion::FillLinearV1,
            observed_spaces_at_anchor: None,
            predicted_spaces_at_arrival: None,
            prior_kind: None,
            projection: None,
            state,
        }
    }

    /// Construct one exact point travel prior for branch-focused tests.
    fn point_uncertainty(arrival_at: f64) -> TravelUncertainty {
        TravelUncertainty {
            earliest_arrival_at: arrival_at,
            latest_arrival_at: arrival_at,
            model_version: TravelUncertaintyModelVersion::TriangularTravelV1,
            width_seconds: 0.0,
        }
    }

    /// Bind constants, branch order, and strict capacity comparison to canonical TypeScript.
    #[test]
    fn source_contract_preserves_probability_boundaries() {
        assert!(TYPESCRIPT_SOURCE.contains("export const TRAVEL_QUANTILE_COUNT = 101"));
        assert!(TYPESCRIPT_SOURCE.contains("export const MAX_MODELED_BUFFER_MINUTES = 60"));
        assert!(TYPESCRIPT_SOURCE.contains("return threshold > minimum ? 1 : 0"));
        assert!(TYPESCRIPT_SOURCE.contains("if (eligibilityReason !== null)"));
        assert!(TYPESCRIPT_SOURCE.contains("if (isDrive && capacity?.state === \"already-full\")"));
        assert!(CONTRACT_SOURCE.contains("modelVersion: \"joint-triangular-v1\""));
    }

    /// Preserve finite normalization and the non-traffic driving width floor.
    #[test]
    fn travel_uncertainty_matches_documented_width_rules() {
        let uncertainty = create_travel_uncertainty(CreateTravelUncertaintyInput {
            duration_seconds: 600.0,
            mode: TravelMode::Drive,
            route_requested_at: 1_000.0,
            static_duration_seconds: Some(300.0),
            traffic_aware: false,
        });
        assert_eq!(uncertainty.earliest_arrival_at, 1_300.0);
        assert_eq!(uncertainty.latest_arrival_at, 1_900.0);
        assert_eq!(uncertainty.width_seconds, 300.0);
        let invalid = create_travel_uncertainty(CreateTravelUncertaintyInput {
            duration_seconds: f64::NAN,
            mode: TravelMode::Walk,
            route_requested_at: f64::INFINITY,
            static_duration_seconds: Some(-1.0),
            traffic_aware: true,
        });
        assert_eq!(invalid.earliest_arrival_at, 0.0);
        assert_eq!(invalid.latest_arrival_at, 120.0);
    }

    /// Preserve the strict point-rate boundary rather than treating equality as survival.
    #[test]
    fn point_rate_capacity_boundary_is_strict() {
        let capacity = capacity(FillTimingCapacityState::Available);
        let uncertainty = point_uncertainty(1_060.0);
        let estimate = estimate_sailing_chance(EstimateSailingChanceInput {
            arrival_at: 1_060.0,
            capacity: Some(&capacity),
            eligibility_reason: None,
            forecast_full_probability: None,
            latest_arrival_at: 2_000.0,
            mode: TravelMode::Drive,
            rate_distribution: Some(FillTimingRateDistribution {
                anchor_at: 1_000.0,
                spaces_at_anchor: 1.0,
                minimum: 1.0,
                most_likely: 1.0,
                maximum: 1.0,
            }),
            travel_uncertainty: &uncertainty,
        });
        assert_eq!(estimate.chance.capacity_probability, Some(0.0));
        assert!(
            estimate
                .chance
                .probabilities
                .iter()
                .all(|value| *value == Some(0.0))
        );
    }

    /// Preserve timing-only custody for every non-driving mode.
    #[test]
    fn walking_ignores_vehicle_capacity() {
        let capacity = capacity(FillTimingCapacityState::AlreadyFull);
        let uncertainty = point_uncertainty(1_000.0);
        let estimate = estimate_sailing_chance(EstimateSailingChanceInput {
            arrival_at: 1_000.0,
            capacity: Some(&capacity),
            eligibility_reason: None,
            forecast_full_probability: Some(1.0),
            latest_arrival_at: 1_000.0,
            mode: TravelMode::Walk,
            rate_distribution: None,
            travel_uncertainty: &uncertainty,
        });
        assert_eq!(
            estimate.chance.basis,
            SailingAssessmentChanceBasis::TimingOnly
        );
        assert_eq!(estimate.chance.capacity_probability, None);
        assert_eq!(estimate.chance.probabilities[0], Some(1.0));
        assert_eq!(estimate.chance.probabilities[1], Some(0.0));
    }

    /// Preserve calibrated forecast multiplication without inventing a live range.
    #[test]
    fn forecast_risk_substitutes_only_for_unavailable_live_capacity() {
        let uncertainty = point_uncertainty(1_000.0);
        let estimate = estimate_sailing_chance(EstimateSailingChanceInput {
            arrival_at: 1_000.0,
            capacity: None,
            eligibility_reason: None,
            forecast_full_probability: Some(0.25),
            latest_arrival_at: 1_000.0,
            mode: TravelMode::Drive,
            rate_distribution: None,
            travel_uncertainty: &uncertainty,
        });
        assert_eq!(estimate.chance.capacity_probability, Some(0.75));
        assert_eq!(estimate.chance.forecast_full_probability, Some(0.25));
        assert_eq!(estimate.chance.probabilities[0], Some(0.75));
        assert_eq!(estimate.chance.probabilities[1], Some(0.0));
        assert_eq!(estimate.spaces_at_arrival_range, None);
    }
}
