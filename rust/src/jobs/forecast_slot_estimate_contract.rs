//! assemble and finalize one generated crossing estimate from a held capacity stage

use crate::{
    contract::{
        CrossingEstimate, ForecastConfidence, ForecastFactor, ForecastFullRisk, ForecastRouteClass,
        ForecastSource,
    },
    jobs::{
        forecast_coherence::{ForecastCoherenceEstimate, ForecastFullRisk as CoherenceFullRisk},
        forecast_historical_candidate_composition::ForecastHistoricalCandidateEstimate,
        forecast_live_crossing::ForecastLiveCrossing,
        forecast_slot_capacity_stage::ForecastSlotCapacityStage,
        forecast_slot_context::{
            ForecastCrossingSignal, ForecastEstimateConfidence, ForecastEstimateSource,
            ForecastHistoricalSignal, get_confidence, get_source, is_disrupted,
        },
        forecast_slot_finalization::{
            FinalizedForecastSlot, ForecastFinalCapacity, ForecastFinalCrossing,
            ForecastSlotFinalEstimate, finalize_forecast_slot,
        },
    },
};

/// Distinguish a source crossing from an original crossing retained after suppression.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ForecastSlotEstimateLive<'a> {
    Absent,
    Reported(&'a ForecastLiveCrossing),
    Suppressed(&'a ForecastLiveCrossing),
}

impl<'a> ForecastSlotEstimateLive<'a> {
    /// Borrow the original crossing used for disruption and cancellation.
    const fn original(self) -> Option<&'a ForecastLiveCrossing> {
        match self {
            Self::Reported(crossing) | Self::Suppressed(crossing) => Some(crossing),
            Self::Absent => None,
        }
    }
}

/// Hold one complete assembly request after capacity and factor computation.
pub struct ForecastSlotEstimateContractInput<'a> {
    pub capacity: ForecastSlotCapacityStage,
    pub factors: Vec<ForecastFactor>,
    pub historical: Option<&'a ForecastHistoricalCandidateEstimate>,
    pub live: ForecastSlotEstimateLive<'a>,
    pub reconcile: bool,
    pub total_capacity: f64,
}

/// Map the accepted confidence decision to its generated wire enum.
const fn generated_confidence(value: ForecastEstimateConfidence) -> ForecastConfidence {
    match value {
        ForecastEstimateConfidence::Low => ForecastConfidence::Low,
        ForecastEstimateConfidence::Medium => ForecastConfidence::Medium,
        ForecastEstimateConfidence::High => ForecastConfidence::High,
    }
}

/// Map the accepted source decision to its generated wire enum.
const fn generated_source(value: ForecastEstimateSource) -> ForecastSource {
    match value {
        ForecastEstimateSource::Blended => ForecastSource::Blended,
        ForecastEstimateSource::Disruption => ForecastSource::Disruption,
        ForecastEstimateSource::Historical => ForecastSource::Historical,
        ForecastEstimateSource::Live => ForecastSource::Live,
    }
}

/// Map generated full risk into the accepted coherence enum.
const fn coherence_full_risk(value: ForecastFullRisk) -> CoherenceFullRisk {
    match value {
        ForecastFullRisk::Low => CoherenceFullRisk::Low,
        ForecastFullRisk::Unlikely => CoherenceFullRisk::Unlikely,
        ForecastFullRisk::Likely => CoherenceFullRisk::Likely,
        ForecastFullRisk::High => CoherenceFullRisk::High,
    }
}

/// Map accepted coherence risk back into the generated wire enum.
const fn generated_full_risk(value: CoherenceFullRisk) -> ForecastFullRisk {
    match value {
        CoherenceFullRisk::Low => ForecastFullRisk::Low,
        CoherenceFullRisk::Unlikely => ForecastFullRisk::Unlikely,
        CoherenceFullRisk::Likely => ForecastFullRisk::Likely,
        CoherenceFullRisk::High => ForecastFullRisk::High,
    }
}

impl ForecastCoherenceEstimate for CrossingEstimate {
    /// Return the generated drive-up capacity.
    fn drive_up_capacity(&self) -> f64 {
        self.drive_up_capacity
    }

    /// Return the generated nullable reservable capacity.
    fn reservable_capacity(&self) -> Option<f64> {
        self.reservable_capacity
    }

    /// Return the generated optional full probability.
    fn full_probability(&self) -> Option<f64> {
        self.full_probability
    }

    /// Replace only the generated full probability.
    fn set_full_probability(&mut self, full_probability: f64) {
        self.full_probability = Some(full_probability);
    }

    /// Replace only the generated full-risk field.
    fn set_full_risk(&mut self, full_risk: CoherenceFullRisk) {
        self.full_risk = Some(generated_full_risk(full_risk));
    }
}

impl ForecastSlotFinalEstimate for CrossingEstimate {
    /// Return generated risk through the accepted finalization enum.
    fn full_risk(&self) -> Option<CoherenceFullRisk> {
        self.full_risk.map(coherence_full_risk)
    }

    /// Replace only the generated drive-up capacity.
    fn set_drive_up_capacity(&mut self, drive_up_capacity: f64) {
        self.drive_up_capacity = drive_up_capacity;
    }

    /// Replace only the generated nullable reservable capacity.
    fn set_reservable_capacity(&mut self, reservable_capacity: Option<f64>) {
        self.reservable_capacity = reservable_capacity;
    }
}

/// Assemble the generated estimate and execute the accepted finalization tail.
pub fn build_forecast_slot_estimate(
    input: ForecastSlotEstimateContractInput<'_>,
) -> FinalizedForecastSlot<CrossingEstimate> {
    let ForecastSlotEstimateContractInput {
        capacity,
        factors,
        historical,
        live,
        reconcile,
        total_capacity,
    } = input;
    let original_signal = live.original().map(|crossing| ForecastCrossingSignal {
        departure_delta: crossing.departure_delta,
        is_cancelled: crossing.is_cancelled.is_truthy(),
    });
    let source_signal = match live {
        ForecastSlotEstimateLive::Reported(_) => original_signal.as_ref(),
        ForecastSlotEstimateLive::Absent | ForecastSlotEstimateLive::Suppressed(_) => None,
    };
    let disrupted = is_disrupted(original_signal.as_ref());
    let historical_signal = historical.map(|estimate| ForecastHistoricalSignal {
        sample_size: estimate.numeric.sample_size as f64,
    });
    let confidence = get_confidence(historical_signal.as_ref(), source_signal, disrupted);
    let source = get_source(historical_signal.as_ref(), source_signal, disrupted);
    let estimate = CrossingEstimate {
        confidence: Some(generated_confidence(confidence)),
        drive_up_capacity: capacity.rollover_adjusted.drive_up_capacity,
        factors: Some(factors),
        full_probability: Some(
            historical.map_or(0.0, |estimate| estimate.numeric.full_probability),
        ),
        full_risk: Some(
            historical.map_or(ForecastFullRisk::Low, |estimate| estimate.numeric.full_risk),
        ),
        reservable_capacity: capacity.rollover_adjusted.reservable_capacity,
        route_class: Some(historical.map_or(ForecastRouteClass::Standard, |estimate| {
            estimate.numeric.route_class
        })),
        sample_size: Some(historical.map_or(0.0, |estimate| estimate.numeric.sample_size as f64)),
        source: Some(generated_source(source)),
    };
    let historical_full_risk =
        historical.map(|estimate| coherence_full_risk(estimate.numeric.full_risk));
    let final_crossing = live.original().map(|crossing| ForecastFinalCrossing {
        // use numeric coercion only for the arithmetic projection; exact output carries source presence
        drive_up_capacity: crossing.drive_up_capacity.as_js_number(),
        is_cancelled: crossing.is_cancelled.is_truthy(),
        reservable_capacity: crossing.reservable_capacity.non_null(),
    });
    finalize_forecast_slot(
        estimate,
        historical_full_risk,
        reconcile,
        final_crossing.as_ref(),
        ForecastFinalCapacity {
            drive_up_capacity: capacity.constrained.drive_up_capacity,
            reservable_capacity: capacity.constrained.reservable_capacity,
        },
        total_capacity,
        capacity.next_rollover_demand,
    )
}

#[cfg(test)]
#[path = "forecast_slot_estimate_contract_tests.rs"]
mod tests;
