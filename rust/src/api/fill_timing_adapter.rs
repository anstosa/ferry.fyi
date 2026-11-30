//! Concrete fill-timing adapter for sailing recommendation computation.

use core::convert::Infallible;

use super::{
    fill_timing::{
        FillTimingObservation, PredictFillTimingInput, get_fill_timing_rate_distribution,
        predict_fill_timing,
    },
    sailing_chance::FillTimingRateDistribution,
    sailing_recommendation_compute::{
        FillTimingPredictionInput, SailingRecommendationCapacityModel,
        SailingRecommendationObservation,
    },
    sailing_recommendations::generated_request::FillTimingCapacity,
};

impl SailingRecommendationObservation for FillTimingObservation {
    /// Return the observation's exact scheduled departure epoch.
    fn departure_time(&self) -> f64 {
        self.departure_time
    }
}

/// Stateless owner of the deterministic fill-timing algorithm.
#[derive(Clone, Copy, Debug, Default)]
pub struct FillTimingModel;

impl SailingRecommendationCapacityModel<FillTimingObservation> for FillTimingModel {
    type Error = Infallible;

    /// Predict capacity from the caller's frozen matching observations.
    fn predict_fill_timing(
        &mut self,
        input: FillTimingPredictionInput<'_, FillTimingObservation>,
    ) -> Result<FillTimingCapacity, Self::Error> {
        Ok(predict_fill_timing(PredictFillTimingInput {
            arrival_at: input.arrival_at,
            as_of: input.as_of,
            departure_estimate: input.departure_estimate,
            observations: input.observations,
            projected_departure_at: input.projected_departure_at,
        }))
    }

    /// Return the exact rate distribution used by the same fill prediction.
    fn fill_timing_rate_distribution(
        &mut self,
        input: FillTimingPredictionInput<'_, FillTimingObservation>,
    ) -> Result<Option<FillTimingRateDistribution>, Self::Error> {
        Ok(get_fill_timing_rate_distribution(PredictFillTimingInput {
            arrival_at: input.arrival_at,
            as_of: input.as_of,
            departure_estimate: input.departure_estimate,
            observations: input.observations,
            projected_departure_at: input.projected_departure_at,
        }))
    }
}

#[cfg(test)]
#[path = "fill_timing_adapter_tests.rs"]
mod tests;
