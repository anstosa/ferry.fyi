//! paired forecast report gates and direct-backtest regression assertions

use super::{
    forecast_backtest_audit::digest_hex,
    forecast_backtest_metrics::{
        BacktestComparisonGateOptions, get_backtest_comparison_failure_messages,
    },
    forecast_backtest_report::{BacktestReportSet, RouteReport, to_metric_snapshot},
};

/// exact standalone forecast regression limits from the canonical TypeScript policy
pub const FORECAST_REGRESSION_MAE: f64 = 45.0;
pub const FORECAST_REGRESSION_P90: f64 = 110.0;
pub const FORECAST_REGRESSION_LOW_MISS_RATE: f64 = 0.45;
pub const FORECAST_REGRESSION_HIGH_MISS_RATE: f64 = 0.35;

/// retain one completed digest set from the actual estimator invocation stream
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BacktestInvocationDigests {
    pub comparable: [u8; 32],
    pub as_of: [u8; 32],
    pub capacity: [u8; 32],
}

/// exact paired invariants in the canonical source order
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BacktestComparisonInvariants {
    pub as_of_match: bool,
    pub base_comparable_digest: String,
    pub base_comparable_digest_match: bool,
    pub target_capacity_match: bool,
    pub target_count_match: bool,
}

/// preserve the validated inclusive date range supplied by the direct script options
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BacktestComparisonSlice<'a> {
    pub pair: Option<&'a str>,
    pub from_iso_date: &'a str,
    pub to_inclusive_iso_date: &'a str,
}

impl BacktestComparisonSlice<'_> {
    /// retain the exact existing directional gate activation window
    pub fn is_clinton_slice(self) -> bool {
        self.pair == Some("5-14")
            && self.from_iso_date == "2026-08-17"
            && self.to_inclusive_iso_date == "2026-08-31"
    }
}

/// paired result from the actual baseline and candidate report sets
#[derive(Clone, Debug, PartialEq)]
pub struct BacktestComparison {
    pub baseline: BacktestReportSet,
    pub candidate: BacktestReportSet,
    pub failures: Vec<String>,
    pub invariants: BacktestComparisonInvariants,
}

/// compare all three actual invocation streams and the reported target counts
pub fn backtest_comparison_invariants(
    baseline: BacktestInvocationDigests,
    candidate: BacktestInvocationDigests,
    baseline_report: &RouteReport,
    candidate_report: &RouteReport,
) -> BacktestComparisonInvariants {
    BacktestComparisonInvariants {
        as_of_match: baseline.as_of == candidate.as_of,
        base_comparable_digest: digest_hex(baseline.comparable),
        base_comparable_digest_match: baseline.comparable == candidate.comparable,
        target_capacity_match: baseline.capacity == candidate.capacity,
        target_count_match: baseline_report.count == candidate_report.count,
    }
}

/// render absolute regression failures in canonical order without changing boundary semantics
pub fn forecast_regression_threshold_failures(
    report: &RouteReport,
) -> Result<Vec<String>, js_number_text::Error> {
    let mut failures = Vec::new();
    // preserve the source threshold order and strict greater-than comparisons
    for (name, observed, threshold) in [
        ("mae", report.mae, FORECAST_REGRESSION_MAE),
        ("p90", report.p90, FORECAST_REGRESSION_P90),
        (
            "lowMissRate",
            report.low_miss_rate,
            FORECAST_REGRESSION_LOW_MISS_RATE,
        ),
        (
            "highMissRate",
            report.high_miss_rate,
            FORECAST_REGRESSION_HIGH_MISS_RATE,
        ),
    ] {
        // equality is accepted and nonfinite comparison behavior remains JavaScript-compatible
        if observed > threshold {
            failures.push(format!(
                "{name} {} > {}",
                js_number_text::number_to_string(observed)?.as_str(),
                js_number_text::number_to_string(threshold)?.as_str()
            ));
        }
    }
    Ok(failures)
}

/// evaluate paired metrics, invocation invariants and directional recall activation gates
pub fn get_paired_failures(
    slice: BacktestComparisonSlice<'_>,
    baseline: &RouteReport,
    candidate: &RouteReport,
    invariants: &BacktestComparisonInvariants,
) -> Result<Vec<String>, js_number_text::Error> {
    let is_clinton_slice = slice.is_clinton_slice();
    let mut failures = get_backtest_comparison_failure_messages(
        to_metric_snapshot(baseline),
        to_metric_snapshot(candidate),
        BacktestComparisonGateOptions {
            require_no_worse_miss_rates: is_clinton_slice,
        },
    )?;
    // preserve canonical invariant order and exclude the digest value itself
    for (name, matches) in [
        ("asOfMatch", invariants.as_of_match),
        (
            "baseComparableDigestMatch",
            invariants.base_comparable_digest_match,
        ),
        ("targetCapacityMatch", invariants.target_capacity_match),
        ("targetCountMatch", invariants.target_count_match),
    ] {
        if !matches {
            failures.push(format!("{name} is not true"));
        }
    }
    // directional gates apply only to the exact canonical Clinton test interval
    if is_clinton_slice && candidate.signal_targets == 0.0 {
        failures.push("Clinton slice did not activate a demand signal".into());
    }
    if is_clinton_slice && candidate.strict_full.recall < baseline.strict_full.recall {
        failures.push("Clinton strict recall is worse".into());
    }
    if is_clinton_slice && candidate.practical_full.recall < baseline.practical_full.recall {
        failures.push("Clinton practical recall is worse".into());
    }
    if is_clinton_slice
        && baseline.practical_full.recall < 0.95
        && candidate.signal_targets >= 5.0
        && candidate.practical_full.recall < baseline.practical_full.recall + 0.02
    {
        failures.push("Clinton practical recall improvement is below 0.02".into());
    }
    Ok(failures)
}

/// compose both actual report sets without dropping failing evidence
pub fn build_backtest_comparison(
    slice: BacktestComparisonSlice<'_>,
    baseline: BacktestReportSet,
    candidate: BacktestReportSet,
    baseline_digests: BacktestInvocationDigests,
    candidate_digests: BacktestInvocationDigests,
) -> Result<BacktestComparison, js_number_text::Error> {
    let invariants = backtest_comparison_invariants(
        baseline_digests,
        candidate_digests,
        &baseline.overall,
        &candidate.overall,
    );
    let failures = get_paired_failures(slice, &baseline.overall, &candidate.overall, &invariants)?;
    Ok(BacktestComparison {
        baseline,
        candidate,
        failures,
        invariants,
    })
}

#[cfg(test)]
#[path = "forecast_backtest_comparison_tests.rs"]
mod tests;
