//! pure forecast backtest metrics and gates

/// strict-full capacity threshold
pub const STRICT_FULL_AVAILABLE_THRESHOLD: f64 = 0.02;
/// practical-full capacity threshold
pub const PRACTICAL_FULL_AVAILABLE_THRESHOLD: f64 = 0.1;

/// paired candidate thresholds
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemandShockRegressionThresholds {
    pub brier_delta: f64,
    pub false_full_rate_delta: f64,
    pub mae_delta: f64,
    pub p90_delta: f64,
    pub precision_delta: f64,
    pub recall_delta: f64,
}

/// canonical regression thresholds
pub const DEMAND_SHOCK_REGRESSION_THRESHOLDS: DemandShockRegressionThresholds =
    DemandShockRegressionThresholds {
        brier_delta: 0.01,
        false_full_rate_delta: 0.02,
        mae_delta: 2.0,
        p90_delta: 5.0,
        precision_delta: -0.02,
        recall_delta: -0.01,
    };

/// binary probability counters
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BinaryForecastStats {
    pub actual_negative: f64,
    pub actual_positive: f64,
    pub brier_total: f64,
    pub count: f64,
    pub false_positive: f64,
    pub predicted_positive: f64,
    pub true_positive: f64,
}

/// final binary metrics
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BinaryForecastReport {
    pub brier: f64,
    pub false_full_rate: f64,
    pub precision: f64,
    pub recall: f64,
}

/// complete paired-gate snapshot
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BacktestMetricSnapshot {
    pub coherence_violation_rate: f64,
    pub high_miss_rate: f64,
    pub low_miss_rate: f64,
    pub mae: f64,
    pub p90: f64,
    pub practical_full: BinaryForecastReport,
    pub strict_full: BinaryForecastReport,
}

/// optional candidate policy
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BacktestComparisonGateOptions {
    pub require_no_worse_miss_rates: bool,
}

/// typed paired-gate failures
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BacktestComparisonFailure {
    MaeDelta { actual: f64, allowed: f64 },
    P90Delta { actual: f64, allowed: f64 },
    StrictBrierDelta,
    StrictRecallDelta,
    StrictPrecisionDelta,
    StrictFalseFullRateDelta,
    PracticalBrierDelta,
    PracticalRecallDelta,
    PracticalPrecisionDelta,
    PracticalFalseFullRateDelta,
    CoherenceViolation { rate: f64 },
    LowMissRateWorse,
    HighMissRateWorse,
}

impl BacktestComparisonFailure {
    /// render the canonical backtest diagnostic using javascript number spelling
    pub fn message(self) -> Result<String, js_number_text::Error> {
        use BacktestComparisonFailure::*;
        let thresholds = DEMAND_SHOCK_REGRESSION_THRESHOLDS;
        // render the delta-bearing and directional diagnostics at their owning boundary
        let (prefix, threshold) = match self {
            MaeDelta { actual, allowed } | P90Delta { actual, allowed } => {
                let metric = if matches!(self, MaeDelta { .. }) {
                    "mae"
                } else {
                    "p90"
                };
                return Ok(format!(
                    "{metric} delta {} > {}",
                    js_number_text::number_to_string(actual)?.as_str(),
                    js_number_text::number_to_string(allowed)?.as_str()
                ));
            }
            StrictBrierDelta => ("strict brier delta > ", thresholds.brier_delta),
            StrictRecallDelta => ("strict recall delta < ", thresholds.recall_delta),
            StrictPrecisionDelta => ("strict precision delta < ", thresholds.precision_delta),
            StrictFalseFullRateDelta => (
                "strict false-full delta > ",
                thresholds.false_full_rate_delta,
            ),
            PracticalBrierDelta => ("practical brier delta > ", thresholds.brier_delta),
            PracticalRecallDelta => ("practical recall delta < ", thresholds.recall_delta),
            PracticalPrecisionDelta => ("practical precision delta < ", thresholds.precision_delta),
            PracticalFalseFullRateDelta => (
                "practical false-full delta > ",
                thresholds.false_full_rate_delta,
            ),
            CoherenceViolation { rate } => {
                return Ok(format!(
                    "candidate coherence violation rate {} != 0",
                    js_number_text::number_to_string(rate)?.as_str()
                ));
            }
            LowMissRateWorse => return Ok("candidate low miss rate is worse".into()),
            HighMissRateWorse => return Ok("candidate high miss rate is worse".into()),
        };
        Ok(format!(
            "{prefix}{}",
            js_number_text::number_to_string(threshold)?.as_str()
        ))
    }
}

/// match javascript minimum behavior
fn javascript_math_min(left: f64, right: f64) -> f64 {
    // propagate nan exactly like javascript math functions
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // preserve javascript negative-zero selection
    if left == 0.0 && right == 0.0 {
        // choose negative zero
        return if left.is_sign_negative() || right.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    // select the ordered minimum
    if left < right { left } else { right }
}

/// match javascript maximum behavior
fn javascript_math_max(left: f64, right: f64) -> f64 {
    // propagate nan exactly like javascript math functions
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // preserve javascript positive-zero selection
    if left == 0.0 && right == 0.0 {
        // choose positive zero
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    // select the ordered maximum
    if left > right { left } else { right }
}

/// classify the strict-full event
pub fn is_strict_full_event(available_capacity: f64, total_capacity: f64) -> bool {
    total_capacity > 0.0 && available_capacity / total_capacity <= STRICT_FULL_AVAILABLE_THRESHOLD
}

/// classify the practical-full event
pub fn is_practical_full_event(available_capacity: f64, total_capacity: f64) -> bool {
    total_capacity > 0.0
        && (available_capacity == 0.0
            || available_capacity / total_capacity < PRACTICAL_FULL_AVAILABLE_THRESHOLD)
}

/// create empty binary counters
pub const fn create_binary_forecast_stats() -> BinaryForecastStats {
    BinaryForecastStats {
        actual_negative: 0.0,
        actual_positive: 0.0,
        brier_total: 0.0,
        count: 0.0,
        false_positive: 0.0,
        predicted_positive: 0.0,
        true_positive: 0.0,
    }
}

/// add one probability outcome
pub fn add_binary_forecast_sample(
    stats: &mut BinaryForecastStats,
    actual_positive: bool,
    probability: f64,
) {
    let bounded_probability = javascript_math_max(0.0, javascript_math_min(1.0, probability));
    // encode the actual class
    let numeric_outcome = if actual_positive { 1.0 } else { 0.0 };
    let predicted_positive = bounded_probability >= 0.5;
    stats.count += 1.0;
    stats.brier_total += (bounded_probability - numeric_outcome).powi(2);
    // record the actual class
    if actual_positive {
        stats.actual_positive += 1.0;
    } else {
        stats.actual_negative += 1.0;
    }
    // record the predicted class
    if predicted_positive {
        stats.predicted_positive += 1.0;
    }
    // record one true positive
    if actual_positive && predicted_positive {
        stats.true_positive += 1.0;
    }
    // record one false positive
    if !actual_positive && predicted_positive {
        stats.false_positive += 1.0;
    }
}

/// match javascript number truthiness
fn javascript_number_truthy(value: f64) -> bool {
    value != 0.0 && !value.is_nan()
}

/// finalize binary metrics
pub fn to_binary_forecast_report(stats: BinaryForecastStats) -> BinaryForecastReport {
    BinaryForecastReport {
        // match javascript number truthiness
        brier: if !javascript_number_truthy(stats.count) {
            0.0
        } else {
            stats.brier_total / stats.count
        },
        // match javascript number truthiness
        false_full_rate: if !javascript_number_truthy(stats.actual_negative) {
            0.0
        } else {
            stats.false_positive / stats.actual_negative
        },
        // match javascript number truthiness
        precision: if !javascript_number_truthy(stats.predicted_positive) {
            0.0
        } else {
            stats.true_positive / stats.predicted_positive
        },
        // match javascript number truthiness
        recall: if !javascript_number_truthy(stats.actual_positive) {
            0.0
        } else {
            stats.true_positive / stats.actual_positive
        },
    }
}

/// detect serving-coherence violations
pub fn has_forecast_coherence_violation(
    available_capacity: f64,
    total_capacity: f64,
    probability: f64,
) -> bool {
    // reject finite-range violations while preserving javascript nan comparisons
    if !(0.0..=1.0).contains(&probability) && !probability.is_nan() {
        return true;
    }
    // avoid an invalid capacity ratio
    let available_share = if total_capacity > 0.0 {
        available_capacity / total_capacity
    } else {
        0.0
    };
    (available_capacity == 0.0 && probability < 0.5)
        || (available_share >= 0.1 && probability > 0.49)
        || (available_share > 0.35 && probability > 0.19)
}

/// evaluate paired candidate thresholds
pub fn get_backtest_comparison_failures(
    baseline: BacktestMetricSnapshot,
    candidate: BacktestMetricSnapshot,
    options: BacktestComparisonGateOptions,
) -> Vec<BacktestComparisonFailure> {
    let thresholds = DEMAND_SHOCK_REGRESSION_THRESHOLDS;
    let mut failures = Vec::with_capacity(13);
    let mae_delta = candidate.mae - baseline.mae;
    // reject only a strictly worse mae delta
    if candidate.mae > baseline.mae + thresholds.mae_delta {
        failures.push(BacktestComparisonFailure::MaeDelta {
            actual: mae_delta,
            allowed: thresholds.mae_delta,
        });
    }
    let p90_delta = candidate.p90 - baseline.p90;
    // reject only a strictly worse p90 delta
    if candidate.p90 > baseline.p90 + thresholds.p90_delta {
        failures.push(BacktestComparisonFailure::P90Delta {
            actual: p90_delta,
            allowed: thresholds.p90_delta,
        });
    }
    // preserve strict binary metric gate order
    if candidate.strict_full.brier > baseline.strict_full.brier + thresholds.brier_delta {
        failures.push(BacktestComparisonFailure::StrictBrierDelta);
    }
    // preserve the signed lower-bound recall delta
    if candidate.strict_full.recall < baseline.strict_full.recall + thresholds.recall_delta {
        failures.push(BacktestComparisonFailure::StrictRecallDelta);
    }
    // preserve the signed lower-bound precision delta
    if candidate.strict_full.precision < baseline.strict_full.precision + thresholds.precision_delta
    {
        failures.push(BacktestComparisonFailure::StrictPrecisionDelta);
    }
    // preserve the strict false-full upper bound
    if candidate.strict_full.false_full_rate
        > baseline.strict_full.false_full_rate + thresholds.false_full_rate_delta
    {
        failures.push(BacktestComparisonFailure::StrictFalseFullRateDelta);
    }
    // preserve practical binary metric gate order
    if candidate.practical_full.brier > baseline.practical_full.brier + thresholds.brier_delta {
        failures.push(BacktestComparisonFailure::PracticalBrierDelta);
    }
    // preserve the signed practical recall delta
    if candidate.practical_full.recall < baseline.practical_full.recall + thresholds.recall_delta {
        failures.push(BacktestComparisonFailure::PracticalRecallDelta);
    }
    // preserve the signed practical precision delta
    if candidate.practical_full.precision
        < baseline.practical_full.precision + thresholds.precision_delta
    {
        failures.push(BacktestComparisonFailure::PracticalPrecisionDelta);
    }
    // preserve the practical false-full upper bound
    if candidate.practical_full.false_full_rate
        > baseline.practical_full.false_full_rate + thresholds.false_full_rate_delta
    {
        failures.push(BacktestComparisonFailure::PracticalFalseFullRateDelta);
    }
    // require exact zero coherence violations
    if candidate.coherence_violation_rate != 0.0 {
        failures.push(BacktestComparisonFailure::CoherenceViolation {
            rate: candidate.coherence_violation_rate,
        });
    }
    // apply optional directional miss-rate gates last
    if options.require_no_worse_miss_rates {
        // reject a strictly worse low miss rate
        if candidate.low_miss_rate > baseline.low_miss_rate {
            failures.push(BacktestComparisonFailure::LowMissRateWorse);
        }
        // reject a strictly worse high miss rate
        if candidate.high_miss_rate > baseline.high_miss_rate {
            failures.push(BacktestComparisonFailure::HighMissRateWorse);
        }
    }
    failures
}

/// produce the canonical ordered gate diagnostics for the reporting boundary
pub fn get_backtest_comparison_failure_messages(
    baseline: BacktestMetricSnapshot,
    candidate: BacktestMetricSnapshot,
    options: BacktestComparisonGateOptions,
) -> Result<Vec<String>, js_number_text::Error> {
    get_backtest_comparison_failures(baseline, candidate, options)
        .into_iter()
        .map(BacktestComparisonFailure::message)
        .collect()
}

#[cfg(test)]
#[path = "forecast_backtest_metrics_tests.rs"]
mod tests;
