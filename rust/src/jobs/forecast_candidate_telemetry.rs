//! Record aggregate candidate telemetry from already-held forecast values.

use crate::{
    contract::CrossingEstimate,
    jobs::{
        forecast_historical_candidate_composition::ForecastHistoricalCandidateEstimate,
        forecast_slot_finalization::FinalizedForecastSlot,
    },
};

const MIN_TELEMETRY_COMPONENT_DELTA: f64 = 0.01;
const MAX_COMBINED_DELTA: f64 = 0.25;

/// Retain the original aggregate-only telemetry fields as JavaScript numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastCandidateTelemetry {
    pub accepted_all_open_rows: f64,
    pub applied_recent_regime_signals: f64,
    pub applied_same_day_signals: f64,
    pub applied_signals: f64,
    pub capped_signals: f64,
    pub coherence_rewrites: f64,
    pub eligible_recent_regime_signals: f64,
    pub eligible_same_day_signals: f64,
    pub max_absolute_spaces: f64,
    pub probability_after: [f64; 4],
    pub probability_before: [f64; 4],
    pub stale_all_open_rows: f64,
    pub suppressed_all_open_rows: f64,
    pub total_absolute_spaces: f64,
}

/// Create a zeroed aggregate without reading configuration or a telemetry sink.
pub const fn create_forecast_candidate_telemetry() -> ForecastCandidateTelemetry {
    ForecastCandidateTelemetry {
        accepted_all_open_rows: 0.0,
        applied_recent_regime_signals: 0.0,
        applied_same_day_signals: 0.0,
        applied_signals: 0.0,
        capped_signals: 0.0,
        coherence_rewrites: 0.0,
        eligible_recent_regime_signals: 0.0,
        eligible_same_day_signals: 0.0,
        max_absolute_spaces: 0.0,
        probability_after: [0.0; 4],
        probability_before: [0.0; 4],
        stale_all_open_rows: 0.0,
        suppressed_all_open_rows: 0.0,
        total_absolute_spaces: 0.0,
    }
}

/// Map one probability through the exact ordered source thresholds.
pub const fn get_probability_bin(probability: f64) -> usize {
    // unordered values fail every threshold and enter the last bin
    if probability < 0.2 {
        0
    } else if probability < 0.5 {
        1
    } else if probability <= 0.8 {
        2
    } else {
        3
    }
}

/// Reproduce two-argument JavaScript `Math.max`, including NaN and signed zero.
fn javascript_math_max(left: f64, right: f64) -> f64 {
    // JavaScript propagates either unordered input
    if left.is_nan() || right.is_nan() {
        return f64::from_bits(0xfff8_0000_0000_0000);
    }
    // positive zero wins when both values compare equal to zero
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    if left > right { left } else { right }
}

/// Record one candidate result without publishing, logging, or loading data.
pub fn record_candidate_telemetry(
    telemetry: &mut ForecastCandidateTelemetry,
    historical: Option<&ForecastHistoricalCandidateEstimate>,
    result: &FinalizedForecastSlot<CrossingEstimate>,
    total_capacity: f64,
) {
    let adjustment = historical.and_then(|estimate| estimate.demand_shock_adjustment.as_ref());
    // component presence is eligibility even when its numeric delta is unordered
    if let Some(recent_regime) = adjustment.and_then(|value| value.recent_regime.as_ref()) {
        telemetry.eligible_recent_regime_signals += 1.0;
        // equality at the material threshold is applied
        if recent_regime.occupied_share_delta.abs() >= MIN_TELEMETRY_COMPONENT_DELTA {
            telemetry.applied_recent_regime_signals += 1.0;
        }
    }
    // same-day eligibility and materiality are counted independently
    if let Some(same_day) = adjustment.and_then(|value| value.same_day.as_ref()) {
        telemetry.eligible_same_day_signals += 1.0;
        // equality at the material threshold is applied
        if same_day.occupied_share_delta.abs() >= MIN_TELEMETRY_COMPONENT_DELTA {
            telemetry.applied_same_day_signals += 1.0;
        }
    }
    // strict inequality includes NaN and excludes both signed zeros like JavaScript
    if let Some(adjustment) = adjustment.filter(|value| value.occupied_share_delta != 0.0) {
        telemetry.applied_signals += 1.0;
        let absolute_spaces = (adjustment.occupied_share_delta * total_capacity).abs();
        telemetry.total_absolute_spaces += absolute_spaces;
        telemetry.max_absolute_spaces =
            javascript_math_max(telemetry.max_absolute_spaces, absolute_spaces);
        let component_total = adjustment
            .recent_regime
            .as_ref()
            .map_or(0.0, |signal| signal.occupied_share_delta)
            + adjustment
                .same_day
                .as_ref()
                .map_or(0.0, |signal| signal.occupied_share_delta);
        // preserve the source's strict cap boundary plus binary64 epsilon
        if component_total.abs() > MAX_COMBINED_DELTA + f64::EPSILON {
            telemetry.capped_signals += 1.0;
        }
    }
    // coherence is independent of adjustment presence
    if result.coherence_rewritten {
        telemetry.coherence_rewrites += 1.0;
    }
    telemetry.probability_before[get_probability_bin(result.pre_coherence_probability)] += 1.0;
    telemetry.probability_after
        [get_probability_bin(result.estimate.full_probability.unwrap_or(0.0))] += 1.0;
}

#[cfg(test)]
#[path = "forecast_candidate_telemetry_tests.rs"]
mod tests;
