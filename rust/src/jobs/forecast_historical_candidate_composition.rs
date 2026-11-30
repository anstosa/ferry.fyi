//! pure historical estimate composition after sample normalization and baseline factors

use crate::{
    contract::{ForecastFactor, ForecastFactorImpact},
    jobs::{
        forecast_demand_shock_adjustment::{
            DemandShockAdjustmentHistory, ForecastDemandShockAdjustmentError,
            get_demand_shock_adjustment,
        },
        forecast_demand_shock_cohorts::{DemandShockBaseSample, DemandShockCohortCalendarPort},
        forecast_demand_shock_history::DemandShockTarget,
        forecast_demand_shock_signal::{
            ForecastDemandShockAdjustment, ForecastDemandShockPow2Port,
        },
        forecast_historical_capacity_statistics::NormalizedHistoricalCapacitySample,
        forecast_historical_numeric_pipeline::{
            ForecastHeldDemandShockAdjustment, ForecastHistoricalNumericContext,
            ForecastHistoricalNumericError, ForecastHistoricalNumericEstimate,
            get_historical_numeric_estimate, js_round,
        },
        forecast_peak_calibration::ForecastPeakDemandProfile,
    },
};

#[path = "../../spikes/js_number_text.rs"]
mod js_number_text;

pub use js_number_text::Error as ForecastHistoricalCandidateNumberTextError;

/// Carry only the full demand-shock context absent from the baseline estimate.
pub struct ForecastHistoricalDemandShockContext<'a, 'h, 'i, I> {
    pub as_of: f64,
    pub baseline_full_probability: f64,
    pub history: DemandShockAdjustmentHistory<'h, 'i, I>,
    pub target: &'a DemandShockTarget,
}

/// Carry the already-held numeric inputs shared by baseline and candidate estimation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalCandidateNumericInput {
    pub persisted_full_bias: Option<f64>,
    pub profile: ForecastPeakDemandProfile,
    pub target_total_capacity: f64,
}

/// Return the accepted numeric estimate with exact adjustment presence and ordered factors.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastHistoricalCandidateEstimate {
    pub demand_shock_adjustment: Option<ForecastDemandShockAdjustment>,
    pub factors: Vec<ForecastFactor>,
    pub numeric: ForecastHistoricalNumericEstimate,
}

/// Preserve each accepted composition failure without fallback or reinterpretation.
#[derive(Debug, PartialEq)]
pub enum ForecastHistoricalCandidateCompositionError<C, F> {
    Adjustment(ForecastDemandShockAdjustmentError<C>),
    HistoricalFactors(F),
    NumberText(ForecastHistoricalCandidateNumberTextError),
    Numeric(ForecastHistoricalNumericError),
}

/// Compose a complete historical baseline or explicit demand-shock candidate.
pub fn compose_historical_candidate<'a, 'h, 'i, I, P, W, F, E>(
    normalized_samples: &[NormalizedHistoricalCapacitySample],
    numeric_input: ForecastHistoricalCandidateNumericInput,
    demand_shock: Option<ForecastHistoricalDemandShockContext<'a, 'h, 'i, I>>,
    calendar: &mut P,
    pow2: &mut W,
    historical_factors: F,
) -> Result<
    Option<ForecastHistoricalCandidateEstimate>,
    ForecastHistoricalCandidateCompositionError<P::Error, E>,
>
where
    P: DemandShockCohortCalendarPort<Identity = I>,
    W: ForecastDemandShockPow2Port,
    F: FnOnce(ForecastHistoricalNumericEstimate) -> Result<Vec<ForecastFactor>, E>,
    I: Eq,
{
    // empty normalized history stops before candidate, calendar, decay or formatting work
    if normalized_samples.is_empty() {
        return Ok(None);
    }
    let (adjustment, numeric_context, factor_context) = match demand_shock {
        None => (None, ForecastHistoricalNumericContext::Baseline, None),
        Some(context) => {
            let base_samples = normalized_samples
                .iter()
                .map(|sample| DemandShockBaseSample {
                    drive_up_capacity: sample.drive_up_capacity,
                    reservable_capacity: Some(sample.reservable_capacity),
                    weight: sample.weight,
                })
                .collect::<Vec<_>>();
            let adjustment = get_demand_shock_adjustment(
                context.as_of,
                &base_samples,
                context.history,
                context.target,
                numeric_input.target_total_capacity,
                calendar,
                pow2,
            )
            .map_err(ForecastHistoricalCandidateCompositionError::Adjustment)?;
            let numeric_context = ForecastHistoricalNumericContext::Candidate {
                adjustment: Some(ForecastHeldDemandShockAdjustment {
                    occupied_share_delta: adjustment.occupied_share_delta,
                }),
                baseline_full_probability: context.baseline_full_probability,
            };
            (
                Some(adjustment),
                numeric_context,
                Some((context.as_of, context.target.departure_time)),
            )
        }
    };
    let numeric = get_historical_numeric_estimate(
        normalized_samples,
        numeric_input.profile,
        numeric_input.target_total_capacity,
        numeric_input.persisted_full_bias,
        numeric_context,
    )
    .map_err(ForecastHistoricalCandidateCompositionError::Numeric)?
    .expect("nonempty normalized samples retain a numeric estimate");
    let mut factors = historical_factors(numeric)
        .map_err(ForecastHistoricalCandidateCompositionError::HistoricalFactors)?;
    // demand factors follow every already-derived baseline factor in source order
    if let (Some(adjustment), Some((as_of, target_departure_time))) = (adjustment, factor_context) {
        factors.extend(
            get_demand_shock_factors(
                adjustment,
                numeric_input.target_total_capacity,
                as_of,
                target_departure_time,
            )
            .map_err(ForecastHistoricalCandidateCompositionError::NumberText)?,
        );
    }
    Ok(Some(ForecastHistoricalCandidateEstimate {
        demand_shock_adjustment: adjustment,
        factors,
        numeric,
    }))
}

/// Build the exact recent-regime then same-day demand factor suffix.
pub fn get_demand_shock_factors(
    adjustment: ForecastDemandShockAdjustment,
    target_total_capacity: f64,
    as_of: f64,
    target_departure_time: f64,
) -> Result<Vec<ForecastFactor>, ForecastHistoricalCandidateNumberTextError> {
    let mut factors = Vec::new();
    // source strict equality suppresses both signs of exact zero
    if adjustment.occupied_share_delta == 0.0 {
        return Ok(factors);
    }
    // recent demand precedes every same-day explanation
    if let Some(recent) = adjustment
        .recent_regime
        .filter(|signal| signal.occupied_share_delta.abs() >= 0.01)
    {
        factors.push(ForecastFactor {
            detail: format!(
                "{} sailings in the last 21 days; {}",
                recent.sample_size,
                format_demand_vehicle_delta(recent.occupied_share_delta, target_total_capacity)?
            ),
            impact: factor_impact(recent.occupied_share_delta),
            label: "Recent route demand".to_owned(),
        });
    }
    // same-day demand retains source horizon clamping and suffix order
    if let Some(same_day) = adjustment
        .same_day
        .filter(|signal| signal.occupied_share_delta.abs() >= 0.01)
    {
        let vehicle_delta =
            format_demand_vehicle_delta(same_day.occupied_share_delta, target_total_capacity)?;
        let hours_until_target = js_math_max(0.0, (target_departure_time - as_of) / (60.0 * 60.0));
        let horizon = js_number_text::number_to_string(js_round(hours_until_target, 1))?;
        factors.push(ForecastFactor {
            detail: format!(
                "{} completed sailings today; {} after {}h horizon decay",
                same_day.sample_size,
                vehicle_delta,
                horizon.as_str(),
            ),
            impact: factor_impact(same_day.occupied_share_delta),
            label: "Sustained same-day demand".to_owned(),
        });
    }
    Ok(factors)
}

/// Format the exact rounded target-space vehicle count from one trusted observation.
fn format_demand_vehicle_delta(
    occupied_share_delta: f64,
    target_total_capacity: f64,
) -> Result<String, ForecastHistoricalCandidateNumberTextError> {
    let vehicles = js_round(occupied_share_delta * target_total_capacity, 0);
    let text = js_number_text::number_to_string(vehicles)?;
    let sign = if vehicles >= 0.0 { "+" } else { "" };
    Ok(format!(
        "{sign}{} vehicles for this sailing's assigned capacity",
        text.as_str()
    ))
}

/// Classify one material signal by its exact source sign branch.
const fn factor_impact(occupied_share_delta: f64) -> ForecastFactorImpact {
    // only strict positive deltas produce the higher label
    if occupied_share_delta > 0.0 {
        ForecastFactorImpact::Higher
    } else {
        ForecastFactorImpact::Lower
    }
}

/// Match two-argument JavaScript `Math.max` for horizon clamping.
fn js_math_max(left: f64, right: f64) -> f64 {
    // either NaN poisons the JavaScript result
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // equal zeros choose positive zero when either source is positive
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    // ordinary ordered inputs retain the greater source operand
    if left >= right { left } else { right }
}

#[cfg(test)]
#[path = "forecast_historical_candidate_composition_tests.rs"]
mod tests;
