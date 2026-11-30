//! Pure forecast probability coherence without rollout or worker ownership.

/// Preserve the canonical forecast full-risk bands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastFullRisk {
    Low,
    Unlikely,
    Likely,
    High,
}

impl ForecastFullRisk {
    /// Return the canonical TypeScript literal.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Unlikely => "unlikely",
            Self::Likely => "likely",
            Self::High => "high",
        }
    }
}

/// Expose only coherence-owned fields while retaining the complete estimate value.
pub trait ForecastCoherenceEstimate {
    /// Return the current drive-up capacity.
    fn drive_up_capacity(&self) -> f64;

    /// Return the nullable reservable capacity.
    fn reservable_capacity(&self) -> Option<f64>;

    /// Return the optional pre-coherence probability.
    fn full_probability(&self) -> Option<f64>;

    /// Replace only the coherence-owned probability field.
    fn set_full_probability(&mut self, full_probability: f64);

    /// Replace only the coherence-owned risk field.
    fn set_full_risk(&mut self, full_risk: ForecastFullRisk);
}

/// Reproduce JavaScript `Math.round` including negative zero and positive ties.
fn javascript_math_round(input: f64) -> f64 {
    // non-finite, integral, and signed-zero values already match JavaScript
    if !input.is_finite() || input == 0.0 || input.fract() == 0.0 {
        return input;
    }
    let lower = input.floor();
    let rounded = if input - lower < 0.5 {
        lower
    } else {
        lower + 1.0
    };
    // negative values rounding to zero retain a negative zero result
    if rounded == 0.0 && input.is_sign_negative() {
        return -0.0;
    }
    rounded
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

/// Apply the shared math helper's exact epsilon-adjusted two-decimal rounding.
pub fn round_forecast_probability_two_decimals(input: f64) -> f64 {
    const SCALE: f64 = 100.0;
    javascript_math_round((input + f64::EPSILON) * SCALE) / SCALE
}

/// Apply the shared `constrain` helper with JavaScript numeric behavior.
fn constrain(input: f64, minimum: f64, maximum: f64) -> f64 {
    javascript_math_min(javascript_math_max(input, minimum), maximum)
}

/// Classify the exact forecast risk band from a probability.
pub fn get_full_risk(full_probability: f64) -> ForecastFullRisk {
    // only values strictly above eighty percent are high risk
    if full_probability > 0.8 {
        return ForecastFullRisk::High;
    }
    // fifty through eighty percent is likely
    if full_probability >= 0.5 {
        return ForecastFullRisk::Likely;
    }
    // twenty through below fifty percent is unlikely
    if full_probability >= 0.2 {
        return ForecastFullRisk::Unlikely;
    }
    ForecastFullRisk::Low
}

/// Reconcile probability and risk while returning the complete caller-owned estimate.
pub fn reconcile_forecast_coherence<Estimate>(
    mut estimate: Estimate,
    total_capacity: f64,
) -> Estimate
where
    Estimate: ForecastCoherenceEstimate,
{
    let available_capacity = constrain(
        estimate.drive_up_capacity() + estimate.reservable_capacity().unwrap_or(0.0),
        0.0,
        javascript_math_max(0.0, total_capacity),
    );
    let mut full_probability = constrain(estimate.full_probability().unwrap_or(0.0), 0.0, 1.0);
    let available_share = if total_capacity > 0.0 {
        available_capacity / total_capacity
    } else {
        0.0
    };
    // zero available capacity establishes at least a fifty-percent probability
    if available_capacity == 0.0 {
        full_probability = javascript_math_max(full_probability, 0.5);
    }
    // ten-percent available capacity excludes practical-full probability
    if available_share >= 0.1 {
        full_probability = javascript_math_min(full_probability, 0.49);
    }
    // more than thirty-five percent available enforces the ample-capacity ceiling
    if available_share > 0.35 {
        full_probability = javascript_math_min(full_probability, 0.19);
    }
    full_probability = round_forecast_probability_two_decimals(full_probability);
    let full_risk = get_full_risk(full_probability);
    estimate.set_full_probability(full_probability);
    estimate.set_full_risk(full_risk);
    estimate
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORECAST_SOURCE: &str = include_str!("../../../server/lib/forecast.ts");
    const MATH_SOURCE: &str = include_str!("../../../shared/lib/math.ts");
    const SCHEDULE_SOURCE: &str = include_str!("../../../shared/contracts/schedules.ts");
    const NODE_ORACLE: &str = include_str!("forecast_coherence_oracle.cjs");
    const ORACLE_BEGIN: &str = "forecast coherence oracle begin";
    const ORACLE_END: &str = "forecast coherence oracle end";

    /// Retain unrelated fields to prove complete estimate custody.
    #[derive(Clone, Debug, PartialEq)]
    struct OwnedEstimate {
        confidence: &'static str,
        drive_up_capacity: f64,
        full_probability: Option<f64>,
        full_risk: Option<ForecastFullRisk>,
        marker: &'static str,
        metadata: Vec<u8>,
        reservable_capacity: Option<f64>,
        source: &'static str,
    }

    impl ForecastCoherenceEstimate for OwnedEstimate {
        /// Return the test estimate's drive-up capacity.
        fn drive_up_capacity(&self) -> f64 {
            self.drive_up_capacity
        }

        /// Return the test estimate's nullable reservable capacity.
        fn reservable_capacity(&self) -> Option<f64> {
            self.reservable_capacity
        }

        /// Return the test estimate's optional full probability.
        fn full_probability(&self) -> Option<f64> {
            self.full_probability
        }

        /// Replace only the test estimate's probability.
        fn set_full_probability(&mut self, full_probability: f64) {
            self.full_probability = Some(full_probability);
        }

        /// Replace only the test estimate's risk.
        fn set_full_risk(&mut self, full_risk: ForecastFullRisk) {
            self.full_risk = Some(full_risk);
        }
    }

    /// Construct one complete estimate with unrelated custody fields.
    fn estimate(
        marker: &'static str,
        drive_up_capacity: f64,
        reservable_capacity: Option<f64>,
        full_probability: Option<f64>,
    ) -> OwnedEstimate {
        OwnedEstimate {
            confidence: "medium",
            drive_up_capacity,
            full_probability,
            full_risk: Some(ForecastFullRisk::Unlikely),
            marker,
            metadata: vec![3, 1, 4],
            reservable_capacity,
            source: "live",
        }
    }

    /// Encode a nullable binary64 value without standardizing signed zero.
    fn number_token(value: Option<f64>) -> String {
        match value {
            Some(number) if number.is_nan() => "nan".to_owned(),
            Some(number) => format!("x{:016x}", number.to_bits()),
            None => "n".to_owned(),
        }
    }

    /// Encode the complete estimate fields exercised by the differential checker.
    fn estimate_token(value: &OwnedEstimate) -> String {
        format!(
            "drive={};reserve={};prob={};risk={};marker={};confidence={};source={}",
            number_token(Some(value.drive_up_capacity)),
            number_token(value.reservable_capacity),
            number_token(value.full_probability),
            value
                .full_risk
                .expect("coherence always emits risk")
                .as_str(),
            value.marker,
            value.confidence,
            value.source,
        )
    }

    /// Reconcile and encode one named cross-language fixture.
    fn coherence_line(
        name: &'static str,
        drive_up_capacity: f64,
        reservable_capacity: Option<f64>,
        full_probability: Option<f64>,
        total_capacity: f64,
    ) -> String {
        let reconciled = reconcile_forecast_coherence(
            estimate(
                name,
                drive_up_capacity,
                reservable_capacity,
                full_probability,
            ),
            total_capacity,
        );
        format!("coherence/{name}={}", estimate_token(&reconciled))
    }

    /// Produce the cross-language cases from the public projection functions.
    fn oracle_vector_lines() -> Vec<String> {
        vec![
            format!("risk/zero={}", get_full_risk(0.0).as_str()),
            format!("risk/two-tenths={}", get_full_risk(0.2).as_str()),
            format!("risk/half={}", get_full_risk(0.5).as_str()),
            format!("risk/eight-tenths={}", get_full_risk(0.8).as_str()),
            format!(
                "risk/above-eight-tenths={}",
                get_full_risk(0.800_000_000_000_000_2).as_str()
            ),
            format!("risk/nan={}", get_full_risk(f64::NAN).as_str()),
            format!("risk/negative-zero={}", get_full_risk(-0.0).as_str()),
            format!("risk/infinity={}", get_full_risk(f64::INFINITY).as_str()),
            coherence_line("zero", 0.0, None, None, 100.0),
            coherence_line("negative-available", -1.0, None, Some(0.1), 100.0),
            coherence_line("below-tenth", 9.999, Some(0.0), Some(0.9), 100.0),
            coherence_line("exact-tenth", 10.0, Some(0.0), Some(0.9), 100.0),
            coherence_line("exact-thirty-five", 35.0, None, Some(0.9), 100.0),
            coherence_line(
                "above-thirty-five",
                35.000_000_000_000_01,
                None,
                Some(0.9),
                100.0,
            ),
            coherence_line("missing-probability", 20.0, None, None, 100.0),
            coherence_line("round-tie", 5.0, None, Some(0.145), 100.0),
            coherence_line("nan-probability", 20.0, None, Some(f64::NAN), 100.0),
            coherence_line("nan-capacity", f64::NAN, None, Some(0.555), 100.0),
            coherence_line("nan-total", 20.0, None, Some(0.555), f64::NAN),
            coherence_line(
                "infinite-capacity",
                f64::INFINITY,
                None,
                Some(0.555),
                f64::INFINITY,
            ),
            coherence_line("zero-total", 20.0, None, Some(0.1), 0.0),
            coherence_line("negative-zero-total", 20.0, None, Some(0.1), -0.0),
            coherence_line("negative-total", 20.0, None, Some(0.1), -100.0),
            coherence_line("signed-zero", 20.0, None, Some(-0.0), 100.0),
            coherence_line("positive-infinity", 5.0, None, Some(f64::INFINITY), 100.0),
            coherence_line(
                "negative-infinity",
                5.0,
                None,
                Some(f64::NEG_INFINITY),
                100.0,
            ),
        ]
    }

    /// Bind the pure projection to current helpers, contracts, and caller-side gating.
    #[test]
    fn source_contract_preserves_current_coherence_boundary() {
        assert!(FORECAST_SOURCE.contains("const getFullRisk = (fullProbability: number)"));
        assert!(FORECAST_SOURCE.contains("if (fullProbability > 0.8)"));
        assert!(FORECAST_SOURCE.contains("export const reconcileForecastCoherence = ("));
        assert!(FORECAST_SOURCE.contains("if (availableCapacity === 0)"));
        assert!(FORECAST_SOURCE.contains("if (availableShare >= 0.1)"));
        assert!(FORECAST_SOURCE.contains("if (availableShare > 0.35)"));
        assert!(FORECAST_SOURCE.contains("fullProbability = round(fullProbability, 2)"));
        assert!(FORECAST_SOURCE.contains("if (reconcile && !slot.crossing?.isCancelled)"));
        assert!(MATH_SOURCE.contains("Math.round((input + Number.EPSILON) * scale) / scale"));
        assert!(MATH_SOURCE.contains("Math.min(Math.max(input, min), max)"));
        assert!(SCHEDULE_SOURCE.contains("fullProbability?: number"));
        assert!(SCHEDULE_SOURCE.contains("fullRisk?: ForecastFullRisk"));
        assert!(NODE_ORACLE.contains("transpileModule"));
    }

    /// Preserve every caller-owned field while rewriting only probability and risk.
    #[test]
    fn reconciliation_preserves_complete_estimate_custody() {
        let original = estimate("custody", 10.0, Some(5.0), Some(0.9));
        let reconciled = reconcile_forecast_coherence(original, 100.0);
        assert_eq!(reconciled.confidence, "medium");
        assert_eq!(reconciled.drive_up_capacity, 10.0);
        assert_eq!(reconciled.marker, "custody");
        assert_eq!(reconciled.metadata, vec![3, 1, 4]);
        assert_eq!(reconciled.reservable_capacity, Some(5.0));
        assert_eq!(reconciled.source, "live");
        assert_eq!(reconciled.full_probability, Some(0.49));
        assert_eq!(reconciled.full_risk, Some(ForecastFullRisk::Unlikely));
    }

    /// Preserve exact zero, tenth, and ample-capacity share boundaries.
    #[test]
    fn coherence_uses_exact_available_share_boundaries() {
        let zero = reconcile_forecast_coherence(estimate("zero", 0.0, None, None), 100.0);
        assert_eq!(zero.full_probability, Some(0.5));
        assert_eq!(zero.full_risk, Some(ForecastFullRisk::Likely));
        let tenth = reconcile_forecast_coherence(estimate("tenth", 10.0, None, Some(0.9)), 100.0);
        assert_eq!(tenth.full_probability, Some(0.49));
        let exact_ample =
            reconcile_forecast_coherence(estimate("exact ample", 35.0, None, Some(0.9)), 100.0);
        assert_eq!(exact_ample.full_probability, Some(0.49));
        let above_ample = reconcile_forecast_coherence(
            estimate("above ample", 35.000_000_000_000_01, None, Some(0.9)),
            100.0,
        );
        assert_eq!(above_ample.full_probability, Some(0.19));
    }

    /// Preserve shared epsilon rounding, negative zero, and NaN semantics.
    #[test]
    fn two_decimal_round_matches_shared_javascript_helper() {
        assert_eq!(round_forecast_probability_two_decimals(0.145), 0.15);
        assert_eq!(round_forecast_probability_two_decimals(0.144), 0.14);
        assert_eq!(
            round_forecast_probability_two_decimals(-0.005).to_bits(),
            (-0.0_f64).to_bits()
        );
        assert!(round_forecast_probability_two_decimals(f64::NAN).is_nan());
        assert_eq!(
            round_forecast_probability_two_decimals(f64::INFINITY),
            f64::INFINITY
        );
    }

    /// Preserve strict high-risk and inclusive lower-risk thresholds.
    #[test]
    fn risk_uses_exact_probability_thresholds() {
        assert_eq!(get_full_risk(f64::NAN), ForecastFullRisk::Low);
        assert_eq!(get_full_risk(-0.0), ForecastFullRisk::Low);
        assert_eq!(get_full_risk(0.2), ForecastFullRisk::Unlikely);
        assert_eq!(get_full_risk(0.5), ForecastFullRisk::Likely);
        assert_eq!(get_full_risk(0.8), ForecastFullRisk::Likely);
        assert_eq!(
            get_full_risk(0.800_000_000_000_000_2),
            ForecastFullRisk::High
        );
    }

    /// Emit deterministic fixtures only when the closed checker explicitly requests them.
    #[test]
    fn closed_oracle_vectors() {
        let lines = oracle_vector_lines();
        assert_eq!(lines.len(), 26);
        // normal unit runs prove fixture construction without adding captured output
        if std::env::var_os("FORECAST_COHERENCE_EMIT_ORACLE").is_none() {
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
