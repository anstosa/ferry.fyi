//! Finalize one already-built slot estimate after the unported async forecast engine.

use super::forecast_coherence::{
    ForecastCoherenceEstimate, ForecastFullRisk, reconcile_forecast_coherence,
};

/// Match the TypeScript share of occupied capacity rolled into the next sailing.
pub const CANCELLED_CAPACITY_ROLLOVER_SHARE: f64 = 0.6;

/// Carry the already-constrained capacity used only for cancellation rollover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastFinalCapacity {
    pub drive_up_capacity: f64,
    pub reservable_capacity: Option<f64>,
}

/// Carry the actual slot crossing fields used by finalization.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastFinalCrossing {
    pub drive_up_capacity: f64,
    pub is_cancelled: bool,
    pub reservable_capacity: Option<f64>,
}

/// Expose only finalization-owned fields while retaining the complete estimate value.
pub trait ForecastSlotFinalEstimate: ForecastCoherenceEstimate {
    /// Return the optional current risk field.
    fn full_risk(&self) -> Option<ForecastFullRisk>;

    /// Replace only the estimate's drive-up capacity.
    fn set_drive_up_capacity(&mut self, drive_up_capacity: f64);

    /// Replace only the estimate's nullable reservable capacity.
    fn set_reservable_capacity(&mut self, reservable_capacity: Option<f64>);
}

/// Carry the exact synchronous result returned by the slot pipeline tail.
#[derive(Clone, Debug, PartialEq)]
pub struct FinalizedForecastSlot<Estimate> {
    pub coherence_rewritten: bool,
    pub estimate: Estimate,
    pub next_rollover_demand: f64,
    pub pre_coherence_probability: f64,
}

/// Reproduce JavaScript `Math.max` including NaN and positive-zero selection.
fn javascript_math_max(left: f64, right: f64) -> f64 {
    // either NaN makes the complete JavaScript result NaN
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
    // select the greater ordered nonzero value
    if left > right { left } else { right }
}

/// Reproduce JavaScript `Math.min` including NaN and negative-zero selection.
fn javascript_math_min(left: f64, right: f64) -> f64 {
    // either NaN makes the complete JavaScript result NaN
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
    // select the smaller ordered nonzero value
    if left < right { left } else { right }
}

/// Apply the shared `constrain` ordering used by occupied-capacity calculation.
fn constrain(input: f64, minimum: f64, maximum: f64) -> f64 {
    javascript_math_min(javascript_math_max(input, minimum), maximum)
}

/// Compute occupied capacity from an already-constrained available pair.
pub fn get_forecasted_occupied_capacity(
    capacity: ForecastFinalCapacity,
    total_capacity: f64,
) -> f64 {
    let available_capacity =
        capacity.drive_up_capacity + capacity.reservable_capacity.unwrap_or(0.0);
    constrain(total_capacity - available_capacity, 0.0, total_capacity)
}

/// Finalize an injected candidate without owning blend, weather, factor, or schedule work.
pub fn finalize_forecast_slot<Estimate>(
    mut estimate: Estimate,
    historical_full_risk: Option<ForecastFullRisk>,
    reconcile: bool,
    slot_crossing: Option<&ForecastFinalCrossing>,
    constrained_capacity: ForecastFinalCapacity,
    total_capacity: f64,
    mut next_rollover_demand: f64,
) -> FinalizedForecastSlot<Estimate>
where
    Estimate: ForecastSlotFinalEstimate,
{
    let pre_coherence_probability = estimate.full_probability().unwrap_or(0.0);
    let is_cancelled = slot_crossing.is_some_and(|crossing| crossing.is_cancelled);
    // only noncancelled candidates selected by the caller enter coherence
    if reconcile && !is_cancelled {
        estimate = reconcile_forecast_coherence(estimate, total_capacity);
    }
    let coherence_rewritten = pre_coherence_probability
        != estimate.full_probability().unwrap_or(0.0)
        || Some(historical_full_risk.unwrap_or(ForecastFullRisk::Low)) != estimate.full_risk();
    // cancellation rollover uses constrained capacity before live values replace the estimate
    if let Some(crossing) = slot_crossing.filter(|crossing| crossing.is_cancelled) {
        next_rollover_demand +=
            get_forecasted_occupied_capacity(constrained_capacity, total_capacity)
                * CANCELLED_CAPACITY_ROLLOVER_SHARE;
        estimate.set_drive_up_capacity(crossing.drive_up_capacity);
        estimate.set_reservable_capacity(crossing.reservable_capacity);
    }
    FinalizedForecastSlot {
        coherence_rewritten,
        estimate,
        next_rollover_demand,
        pre_coherence_probability,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORECAST_SOURCE: &str = include_str!("../../../server/lib/forecast.ts");
    const NODE_ORACLE: &str = include_str!("forecast_slot_finalization_oracle.cjs");
    const ORACLE_BEGIN: &str = "forecast slot finalization oracle begin";
    const ORACLE_END: &str = "forecast slot finalization oracle end";

    /// Retain unrelated candidate fields to prove complete estimate custody.
    #[derive(Clone, Debug, PartialEq)]
    struct OwnedEstimate {
        confidence: &'static str,
        drive_up_capacity: f64,
        full_probability: Option<f64>,
        full_risk: Option<ForecastFullRisk>,
        marker: &'static str,
        reservable_capacity: Option<f64>,
        source: &'static str,
    }

    impl ForecastCoherenceEstimate for OwnedEstimate {
        /// Return the candidate drive-up capacity.
        fn drive_up_capacity(&self) -> f64 {
            self.drive_up_capacity
        }

        /// Return the candidate reservable capacity.
        fn reservable_capacity(&self) -> Option<f64> {
            self.reservable_capacity
        }

        /// Return the candidate probability.
        fn full_probability(&self) -> Option<f64> {
            self.full_probability
        }

        /// Replace only the candidate probability.
        fn set_full_probability(&mut self, full_probability: f64) {
            self.full_probability = Some(full_probability);
        }

        /// Replace only the candidate risk.
        fn set_full_risk(&mut self, full_risk: ForecastFullRisk) {
            self.full_risk = Some(full_risk);
        }
    }

    impl ForecastSlotFinalEstimate for OwnedEstimate {
        /// Return the candidate's optional risk.
        fn full_risk(&self) -> Option<ForecastFullRisk> {
            self.full_risk
        }

        /// Replace only the candidate drive-up capacity.
        fn set_drive_up_capacity(&mut self, drive_up_capacity: f64) {
            self.drive_up_capacity = drive_up_capacity;
        }

        /// Replace only the candidate reservable capacity.
        fn set_reservable_capacity(&mut self, reservable_capacity: Option<f64>) {
            self.reservable_capacity = reservable_capacity;
        }
    }

    /// Construct one complete already-built candidate.
    fn estimate(
        marker: &'static str,
        drive_up_capacity: f64,
        reservable_capacity: Option<f64>,
        full_probability: Option<f64>,
        full_risk: Option<ForecastFullRisk>,
    ) -> OwnedEstimate {
        OwnedEstimate {
            confidence: "medium",
            drive_up_capacity,
            full_probability,
            full_risk,
            marker,
            reservable_capacity,
            source: "live",
        }
    }

    /// Encode a nullable binary64 value while retaining signed zero.
    fn number_token(value: Option<f64>) -> String {
        match value {
            Some(number) if number.is_nan() => "nan".to_owned(),
            Some(number) => format!("x{:016x}", number.to_bits()),
            None => "n".to_owned(),
        }
    }

    /// Encode one complete finalized result with stable field order.
    fn result_token(value: &FinalizedForecastSlot<OwnedEstimate>) -> String {
        format!(
            "rewritten={};next={};pre={};drive={};reserve={};prob={};risk={};marker={};confidence={};source={}",
            u8::from(value.coherence_rewritten),
            number_token(Some(value.next_rollover_demand)),
            number_token(Some(value.pre_coherence_probability)),
            number_token(Some(value.estimate.drive_up_capacity)),
            number_token(value.estimate.reservable_capacity),
            number_token(value.estimate.full_probability),
            value
                .estimate
                .full_risk
                .map_or("u", ForecastFullRisk::as_str),
            value.estimate.marker,
            value.estimate.confidence,
            value.estimate.source,
        )
    }

    /// Finalize and encode one named cross-language fixture.
    #[allow(clippy::too_many_arguments)]
    fn finalization_line(
        name: &'static str,
        drive_up_capacity: f64,
        reservable_capacity: Option<f64>,
        full_probability: Option<f64>,
        full_risk: Option<ForecastFullRisk>,
        historical_full_risk: Option<ForecastFullRisk>,
        reconcile: bool,
        crossing: Option<&ForecastFinalCrossing>,
        constrained_capacity: ForecastFinalCapacity,
        total_capacity: f64,
        next_rollover_demand: f64,
    ) -> String {
        let result = finalize_forecast_slot(
            estimate(
                name,
                drive_up_capacity,
                reservable_capacity,
                full_probability,
                full_risk,
            ),
            historical_full_risk,
            reconcile,
            crossing,
            constrained_capacity,
            total_capacity,
            next_rollover_demand,
        );
        format!("final/{name}={}", result_token(&result))
    }

    /// Produce the cross-language cases from the public finalization functions.
    fn oracle_vector_lines() -> Vec<String> {
        let open_crossing = ForecastFinalCrossing {
            drive_up_capacity: 77.0,
            is_cancelled: false,
            reservable_capacity: Some(11.0),
        };
        let cancelled_crossing = ForecastFinalCrossing {
            is_cancelled: true,
            ..open_crossing
        };
        let ordinary_capacity = ForecastFinalCapacity {
            drive_up_capacity: 30.0,
            reservable_capacity: Some(10.0),
        };
        let zero_capacity = ForecastFinalCapacity {
            drive_up_capacity: 0.0,
            reservable_capacity: None,
        };
        let excessive_capacity = ForecastFinalCapacity {
            drive_up_capacity: 120.0,
            reservable_capacity: Some(10.0),
        };
        let nan_capacity = ForecastFinalCapacity {
            drive_up_capacity: f64::NAN,
            reservable_capacity: None,
        };
        vec![
            format!(
                "occupied/zero={}",
                number_token(Some(
                    get_forecasted_occupied_capacity(zero_capacity, 100.0,)
                ))
            ),
            format!(
                "occupied/ordinary={}",
                number_token(Some(get_forecasted_occupied_capacity(
                    ordinary_capacity,
                    100.0,
                )))
            ),
            format!(
                "occupied/excessive={}",
                number_token(Some(get_forecasted_occupied_capacity(
                    excessive_capacity,
                    100.0,
                )))
            ),
            format!(
                "occupied/nan={}",
                number_token(Some(get_forecasted_occupied_capacity(nan_capacity, 100.0,)))
            ),
            format!(
                "occupied/negative-total={}",
                number_token(Some(get_forecasted_occupied_capacity(
                    zero_capacity,
                    -100.0
                )))
            ),
            format!(
                "occupied/negative-zero-total={}",
                number_token(Some(get_forecasted_occupied_capacity(zero_capacity, -0.0)))
            ),
            finalization_line(
                "disabled",
                10.0,
                Some(5.0),
                Some(0.9),
                Some(ForecastFullRisk::High),
                Some(ForecastFullRisk::High),
                false,
                Some(&open_crossing),
                ordinary_capacity,
                100.0,
                4.0,
            ),
            finalization_line(
                "enabled-no-crossing",
                0.0,
                None,
                Some(0.0),
                Some(ForecastFullRisk::Low),
                Some(ForecastFullRisk::Low),
                true,
                None,
                zero_capacity,
                100.0,
                0.0,
            ),
            finalization_line(
                "enabled-open-crossing",
                5.0,
                None,
                Some(0.145),
                Some(ForecastFullRisk::Low),
                Some(ForecastFullRisk::Low),
                true,
                Some(&open_crossing),
                ordinary_capacity,
                100.0,
                0.0,
            ),
            finalization_line(
                "cancelled-skip-and-override",
                10.0,
                Some(5.0),
                Some(0.9),
                Some(ForecastFullRisk::High),
                Some(ForecastFullRisk::High),
                true,
                Some(&cancelled_crossing),
                ordinary_capacity,
                100.0,
                5.0,
            ),
            finalization_line(
                "cancelled-full-rollover",
                10.0,
                Some(5.0),
                Some(0.9),
                Some(ForecastFullRisk::High),
                Some(ForecastFullRisk::High),
                false,
                Some(&cancelled_crossing),
                zero_capacity,
                100.0,
                0.0,
            ),
            finalization_line(
                "cancelled-no-rollover",
                10.0,
                Some(5.0),
                Some(0.9),
                Some(ForecastFullRisk::High),
                Some(ForecastFullRisk::High),
                false,
                Some(&cancelled_crossing),
                excessive_capacity,
                100.0,
                2.0,
            ),
            finalization_line(
                "risk-only-rewrite",
                10.0,
                None,
                Some(0.3),
                Some(ForecastFullRisk::Unlikely),
                Some(ForecastFullRisk::Low),
                false,
                Some(&open_crossing),
                ordinary_capacity,
                100.0,
                0.0,
            ),
            finalization_line(
                "nan-pre-probability",
                10.0,
                None,
                Some(f64::NAN),
                Some(ForecastFullRisk::Low),
                Some(ForecastFullRisk::Low),
                false,
                Some(&open_crossing),
                ordinary_capacity,
                100.0,
                0.0,
            ),
            finalization_line(
                "signed-zero-probability",
                10.0,
                None,
                Some(-0.0),
                Some(ForecastFullRisk::Low),
                Some(ForecastFullRisk::Low),
                false,
                Some(&open_crossing),
                ordinary_capacity,
                100.0,
                0.0,
            ),
            finalization_line(
                "missing-risk",
                10.0,
                None,
                Some(0.3),
                None,
                None,
                false,
                Some(&open_crossing),
                ordinary_capacity,
                100.0,
                0.0,
            ),
            finalization_line(
                "cancelled-nan-rollover",
                10.0,
                None,
                Some(0.3),
                Some(ForecastFullRisk::Unlikely),
                Some(ForecastFullRisk::Unlikely),
                false,
                Some(&cancelled_crossing),
                nan_capacity,
                f64::NAN,
                1.0,
            ),
        ]
    }

    /// Bind the projection to the exact contiguous TypeScript tail and its helper.
    #[test]
    fn source_contract_preserves_finalization_order() {
        let pre = FORECAST_SOURCE
            .find("const preCoherenceProbability = estimate.fullProbability ?? 0")
            .expect("pre-coherence capture remains present");
        let reconcile = FORECAST_SOURCE
            .find("if (reconcile && !slot.crossing?.isCancelled)")
            .expect("reconcile gate remains present");
        let rewritten = FORECAST_SOURCE
            .find("const coherenceRewritten =")
            .expect("rewrite comparison remains present");
        let cancelled = FORECAST_SOURCE
            .find("if (slot.crossing?.isCancelled)")
            .expect("cancelled override remains present");
        assert!(pre < reconcile);
        assert!(reconcile < rewritten);
        assert!(rewritten < cancelled);
        assert!(
            FORECAST_SOURCE.contains("getForecastedOccupiedCapacity(constrained, totalCapacity)")
        );
        assert!(
            FORECAST_SOURCE.contains("estimate.driveUpCapacity = slot.crossing.driveUpCapacity")
        );
        assert!(
            FORECAST_SOURCE
                .contains("estimate.reservableCapacity = slot.crossing.reservableCapacity")
        );
        assert!(NODE_ORACLE.contains("finalBody"));
    }

    /// Preserve coherence selection before rewrite detection for open candidates.
    #[test]
    fn open_candidate_reconciles_only_when_selected() {
        let capacity = ForecastFinalCapacity {
            drive_up_capacity: 0.0,
            reservable_capacity: None,
        };
        let disabled = finalize_forecast_slot(
            estimate(
                "disabled",
                0.0,
                None,
                Some(0.0),
                Some(ForecastFullRisk::Low),
            ),
            Some(ForecastFullRisk::Low),
            false,
            None,
            capacity,
            100.0,
            0.0,
        );
        assert_eq!(disabled.estimate.full_probability, Some(0.0));
        assert!(!disabled.coherence_rewritten);
        let enabled = finalize_forecast_slot(
            estimate("enabled", 0.0, None, Some(0.0), Some(ForecastFullRisk::Low)),
            Some(ForecastFullRisk::Low),
            true,
            None,
            capacity,
            100.0,
            0.0,
        );
        assert_eq!(enabled.estimate.full_probability, Some(0.5));
        assert_eq!(enabled.estimate.full_risk, Some(ForecastFullRisk::Likely));
        assert!(enabled.coherence_rewritten);
    }

    /// Preserve cancelled rollover input order and final live-capacity override.
    #[test]
    fn cancelled_candidate_skips_coherence_then_overrides_capacity() {
        let crossing = ForecastFinalCrossing {
            drive_up_capacity: 77.0,
            is_cancelled: true,
            reservable_capacity: Some(11.0),
        };
        let result = finalize_forecast_slot(
            estimate(
                "cancelled",
                10.0,
                Some(5.0),
                Some(0.9),
                Some(ForecastFullRisk::High),
            ),
            Some(ForecastFullRisk::High),
            true,
            Some(&crossing),
            ForecastFinalCapacity {
                drive_up_capacity: 30.0,
                reservable_capacity: Some(10.0),
            },
            100.0,
            5.0,
        );
        assert_eq!(result.pre_coherence_probability, 0.9);
        assert_eq!(result.estimate.full_probability, Some(0.9));
        assert!(!result.coherence_rewritten);
        assert_eq!(result.next_rollover_demand, 41.0);
        assert_eq!(result.estimate.drive_up_capacity, 77.0);
        assert_eq!(result.estimate.reservable_capacity, Some(11.0));
        assert_eq!(result.estimate.marker, "cancelled");
    }

    /// Preserve NaN inequality and signed-zero equality in rewrite detection.
    #[test]
    fn rewrite_detection_matches_javascript_strict_inequality() {
        let capacity = ForecastFinalCapacity {
            drive_up_capacity: 10.0,
            reservable_capacity: None,
        };
        let nan = finalize_forecast_slot(
            estimate(
                "nan",
                10.0,
                None,
                Some(f64::NAN),
                Some(ForecastFullRisk::Low),
            ),
            Some(ForecastFullRisk::Low),
            false,
            None,
            capacity,
            100.0,
            0.0,
        );
        assert!(nan.coherence_rewritten);
        let negative_zero = finalize_forecast_slot(
            estimate(
                "negative zero",
                10.0,
                None,
                Some(-0.0),
                Some(ForecastFullRisk::Low),
            ),
            Some(ForecastFullRisk::Low),
            false,
            None,
            capacity,
            100.0,
            0.0,
        );
        assert!(!negative_zero.coherence_rewritten);
        assert_eq!(
            negative_zero.pre_coherence_probability.to_bits(),
            (-0.0_f64).to_bits()
        );
    }

    /// Emit deterministic fixtures only when the closed checker explicitly requests them.
    #[test]
    fn closed_oracle_vectors() {
        let lines = oracle_vector_lines();
        assert_eq!(lines.len(), 17);
        // normal unit runs prove fixture construction without adding captured output
        if std::env::var_os("FORECAST_SLOT_FINALIZATION_EMIT_ORACLE").is_none() {
            return;
        }
        println!("\n{ORACLE_BEGIN}");
        // print every stable cross-language vector for the checker
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}
