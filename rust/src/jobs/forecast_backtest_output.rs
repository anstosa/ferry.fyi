//! pure direct-backtest summary serialization without console or filesystem effects

use super::{
    forecast_backtest_comparison::{BacktestComparison, BacktestComparisonInvariants},
    forecast_backtest_metrics::BinaryForecastReport,
    forecast_backtest_report::{BacktestReportSet, RouteReport},
    forecast_backtest_sweep::BacktestSweepResult,
};
use crate::ssr::snapshot_scalars::push_json_string;

/// retain the approved javascript number formatter failure at the output boundary
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastBacktestOutputError {
    Number(js_number_text::Error),
}

struct JsonWriter {
    output: Vec<u8>,
    pretty: bool,
}

impl JsonWriter {
    /// create one compact or two-space-indented writer
    const fn new(pretty: bool) -> Self {
        Self {
            output: Vec::new(),
            pretty,
        }
    }

    /// start one member in canonical insertion order
    fn member(&mut self, depth: usize, first: bool, name: &str) {
        // separate every member after the first
        if !first {
            self.output.push(b',');
        }
        // pretty objects place every member on its own indented line
        if self.pretty {
            self.output.push(b'\n');
            self.indent(depth);
        }
        push_json_string(&mut self.output, name);
        self.output.push(b':');
        // pretty json separates names and values with one space
        if self.pretty {
            self.output.push(b' ');
        }
    }

    /// start one array element in source order
    fn element(&mut self, depth: usize, first: bool) {
        // separate every element after the first
        if !first {
            self.output.push(b',');
        }
        // pretty arrays place every element on its own indented line
        if self.pretty {
            self.output.push(b'\n');
            self.indent(depth);
        }
    }

    /// close a container at its parent indentation
    fn close(&mut self, depth: usize, empty: bool, closing: u8) {
        // empty containers stay on one line like JSON.stringify
        if self.pretty && !empty {
            self.output.push(b'\n');
            self.indent(depth);
        }
        self.output.push(closing);
    }

    /// append two spaces for each pretty-print depth
    fn indent(&mut self, depth: usize) {
        // append the fixed two-space unit once per depth
        for _ in 0..depth {
            self.output.extend_from_slice(b"  ");
        }
    }

    /// write one JSON.stringify-compatible number
    fn number(&mut self, value: f64) -> Result<(), ForecastBacktestOutputError> {
        // JSON.stringify converts every nonfinite number to null
        if !value.is_finite() {
            self.output.extend_from_slice(b"null");
            return Ok(());
        }
        let text =
            js_number_text::number_to_string(value).map_err(ForecastBacktestOutputError::Number)?;
        self.output.extend_from_slice(text.as_str().as_bytes());
        Ok(())
    }

    /// write one canonical json string
    fn string(&mut self, value: &str) {
        push_json_string(&mut self.output, value);
    }

    /// write one canonical boolean
    fn boolean(&mut self, value: bool) {
        self.output
            .extend_from_slice(if value { b"true" } else { b"false" });
    }
}

/// render the exact bytes written by the direct script's console.log branch
pub fn render_backtest_summary(
    result: &BacktestSweepResult,
    from: &str,
    to_inclusive: &str,
    json: bool,
) -> Result<Vec<u8>, ForecastBacktestOutputError> {
    let mut output = if json {
        let mut writer = JsonWriter::new(true);
        write_summary(&mut writer, from, to_inclusive, result)?;
        writer.output
    } else {
        forecast_backtest_summary_lines(from, to_inclusive, result)?
            .join("\n")
            .into_bytes()
    };
    output.push(b'\n');
    Ok(output)
}

/// project the exact printSummary console.log arguments without performing console I/O
pub fn forecast_backtest_summary_lines(
    from: &str,
    to_inclusive: &str,
    result: &BacktestSweepResult,
) -> Result<Vec<String>, ForecastBacktestOutputError> {
    let (baseline, comparison) = result_parts(result);
    let mut lines = vec![
        format!("Forecast backtest {from} through {to_inclusive}"),
        "pair,daypart,count,mae,p90,actualFull,forecastFull,unlikelyFull,likelyFull,highFull,lowMisses,highMisses,lowMissRate,highMissRate,fullBias,routeClass,skipped".into(),
    ];
    // routes precede daypart routes exactly like printSummary
    for report in baseline.routes.iter().chain(&baseline.dayparts) {
        lines.push(route_csv(report)?);
    }
    lines.push(baseline_line(&baseline.overall)?);
    // paired mode adds candidate and compact evidence lines
    if let Some(comparison) = comparison {
        lines.push(candidate_line(&comparison.candidate.overall)?);
        let mut invariants = JsonWriter::new(false);
        write_invariants(&mut invariants, &comparison.invariants, 0);
        let mut failures = JsonWriter::new(false);
        write_strings(&mut failures, &comparison.failures, 0);
        lines.push(format!(
            "paired,invariants={},failures={}",
            String::from_utf8(invariants.output).expect("json writer preserves utf-8"),
            String::from_utf8(failures.output).expect("json writer preserves utf-8")
        ));
    }
    Ok(lines)
}

/// select the baseline report and optional paired comparison without cloning either
fn result_parts(result: &BacktestSweepResult) -> (&BacktestReportSet, Option<&BacktestComparison>) {
    match result {
        BacktestSweepResult::Baseline(baseline) => (baseline, None),
        BacktestSweepResult::Paired(comparison) => (&comparison.baseline, Some(comparison)),
    }
}

/// write the canonical top-level summary member order
fn write_summary(
    writer: &mut JsonWriter,
    from: &str,
    to_inclusive: &str,
    result: &BacktestSweepResult,
) -> Result<(), ForecastBacktestOutputError> {
    let (baseline, comparison) = result_parts(result);
    writer.output.push(b'{');
    writer.member(1, true, "adjustmentMode");
    writer.string(if comparison.is_some() {
        "paired-demand-shock"
    } else {
        "historical-calendar-baseline"
    });
    // undefined comparison is omitted by JSON.stringify
    if let Some(comparison) = comparison {
        writer.member(1, false, "comparison");
        write_comparison(writer, comparison, 1)?;
    }
    writer.member(1, false, "dayparts");
    write_reports(writer, &baseline.dayparts, 1)?;
    writer.member(1, false, "from");
    writer.string(from);
    writer.member(1, false, "overall");
    write_route_report(writer, &baseline.overall, 1)?;
    writer.member(1, false, "routes");
    write_reports(writer, &baseline.routes, 1)?;
    writer.member(1, false, "to");
    writer.string(to_inclusive);
    writer.close(0, false, b'}');
    Ok(())
}

/// write one paired comparison in its construction order
fn write_comparison(
    writer: &mut JsonWriter,
    comparison: &BacktestComparison,
    depth: usize,
) -> Result<(), ForecastBacktestOutputError> {
    writer.output.push(b'{');
    writer.member(depth + 1, true, "baseline");
    write_report_set(writer, &comparison.baseline, depth + 1)?;
    writer.member(depth + 1, false, "candidate");
    write_report_set(writer, &comparison.candidate, depth + 1)?;
    writer.member(depth + 1, false, "failures");
    write_strings(writer, &comparison.failures, depth + 1);
    writer.member(depth + 1, false, "invariants");
    write_invariants(writer, &comparison.invariants, depth + 1);
    writer.close(depth, false, b'}');
    Ok(())
}

/// write one report set in canonical property order
fn write_report_set(
    writer: &mut JsonWriter,
    reports: &BacktestReportSet,
    depth: usize,
) -> Result<(), ForecastBacktestOutputError> {
    writer.output.push(b'{');
    writer.member(depth + 1, true, "dayparts");
    write_reports(writer, &reports.dayparts, depth + 1)?;
    writer.member(depth + 1, false, "overall");
    write_route_report(writer, &reports.overall, depth + 1)?;
    writer.member(depth + 1, false, "routes");
    write_reports(writer, &reports.routes, depth + 1)?;
    writer.close(depth, false, b'}');
    Ok(())
}

/// write one report array without reordering its source entries
fn write_reports(
    writer: &mut JsonWriter,
    reports: &[RouteReport],
    depth: usize,
) -> Result<(), ForecastBacktestOutputError> {
    writer.output.push(b'[');
    // preserve the source report order
    for (index, report) in reports.iter().enumerate() {
        writer.element(depth + 1, index == 0);
        write_route_report(writer, report, depth + 1)?;
    }
    writer.close(depth, reports.is_empty(), b']');
    Ok(())
}

/// write one route report in the exact toRouteReport construction order
fn write_route_report(
    writer: &mut JsonWriter,
    report: &RouteReport,
    depth: usize,
) -> Result<(), ForecastBacktestOutputError> {
    writer.output.push(b'{');
    for (index, (name, value)) in [
        ("actualFull", report.actual_full),
        ("cappedSignals", report.capped_signals),
        ("coherenceViolationRate", report.coherence_violation_rate),
        ("count", report.count),
    ]
    .into_iter()
    .enumerate()
    {
        writer.member(depth + 1, index == 0, name);
        writer.number(value)?;
    }
    writer.member(depth + 1, false, "daypart");
    writer.string(report.daypart.as_str());
    for (name, value) in [
        ("forecastFull", report.forecast_full),
        ("fullBias", report.full_bias),
        ("highMisses", report.high_misses),
        ("highMissRate", report.high_miss_rate),
        ("highFull", report.high_full),
        ("likelyFull", report.likely_full),
        ("lowMisses", report.low_misses),
        ("lowMissRate", report.low_miss_rate),
        ("mae", report.mae),
        ("meanBaseOccupiedShare", report.mean_base_occupied_share),
        ("unlikelyFull", report.unlikely_full),
        ("p90", report.p90),
    ] {
        writer.member(depth + 1, false, name);
        writer.number(value)?;
    }
    writer.member(depth + 1, false, "pair");
    writer.string(&report.pair);
    writer.member(depth + 1, false, "practicalFull");
    write_binary_report(writer, report.practical_full, depth + 1)?;
    for (name, value) in [
        ("positiveSignals", report.positive_signals),
        ("regimeApplied", report.regime_applied),
    ] {
        writer.member(depth + 1, false, name);
        writer.number(value)?;
    }
    writer.member(depth + 1, false, "routeClass");
    writer.string(report.route_class.as_str());
    for (name, value) in [
        ("negativeSignals", report.negative_signals),
        ("skipped", report.skipped),
        ("sameDayApplied", report.same_day_applied),
        ("signalTargets", report.signal_targets),
    ] {
        writer.member(depth + 1, false, name);
        writer.number(value)?;
    }
    writer.member(depth + 1, false, "strictFull");
    write_binary_report(writer, report.strict_full, depth + 1)?;
    writer.member(depth + 1, false, "year");
    writer.number(f64::from(report.year))?;
    writer.close(depth, false, b'}');
    Ok(())
}

/// write one binary metric family in canonical object order
fn write_binary_report(
    writer: &mut JsonWriter,
    report: BinaryForecastReport,
    depth: usize,
) -> Result<(), ForecastBacktestOutputError> {
    writer.output.push(b'{');
    for (index, (name, value)) in [
        ("brier", report.brier),
        ("falseFullRate", report.false_full_rate),
        ("precision", report.precision),
        ("recall", report.recall),
    ]
    .into_iter()
    .enumerate()
    {
        writer.member(depth + 1, index == 0, name);
        writer.number(value)?;
    }
    writer.close(depth, false, b'}');
    Ok(())
}

/// write paired invariant evidence in canonical object order
fn write_invariants(
    writer: &mut JsonWriter,
    invariants: &BacktestComparisonInvariants,
    depth: usize,
) {
    writer.output.push(b'{');
    writer.member(depth + 1, true, "asOfMatch");
    writer.boolean(invariants.as_of_match);
    writer.member(depth + 1, false, "baseComparableDigest");
    writer.string(&invariants.base_comparable_digest);
    writer.member(depth + 1, false, "baseComparableDigestMatch");
    writer.boolean(invariants.base_comparable_digest_match);
    writer.member(depth + 1, false, "targetCapacityMatch");
    writer.boolean(invariants.target_capacity_match);
    writer.member(depth + 1, false, "targetCountMatch");
    writer.boolean(invariants.target_count_match);
    writer.close(depth, false, b'}');
}

/// write one string array in source order
fn write_strings(writer: &mut JsonWriter, values: &[String], depth: usize) {
    writer.output.push(b'[');
    // preserve failure ordering
    for (index, value) in values.iter().enumerate() {
        writer.element(depth + 1, index == 0);
        writer.string(value);
    }
    writer.close(depth, values.is_empty(), b']');
}

/// append one source number using template-literal spelling
fn push_text_number(output: &mut String, value: f64) -> Result<(), ForecastBacktestOutputError> {
    let text =
        js_number_text::number_to_string(value).map_err(ForecastBacktestOutputError::Number)?;
    output.push_str(text.as_str());
    Ok(())
}

/// render one route or daypart CSV row
fn route_csv(report: &RouteReport) -> Result<String, ForecastBacktestOutputError> {
    let mut output = format!("{},{}", report.pair, report.daypart.as_str());
    for value in [
        report.count,
        report.mae,
        report.p90,
        report.actual_full,
        report.forecast_full,
        report.unlikely_full,
        report.likely_full,
        report.high_full,
        report.low_misses,
        report.high_misses,
        report.low_miss_rate,
        report.high_miss_rate,
        report.full_bias,
    ] {
        output.push(',');
        push_text_number(&mut output, value)?;
    }
    output.push(',');
    output.push_str(report.route_class.as_str());
    output.push(',');
    push_text_number(&mut output, report.skipped)?;
    Ok(output)
}

/// render the baseline metric summary line
fn baseline_line(report: &RouteReport) -> Result<String, ForecastBacktestOutputError> {
    named_metric_line(
        "baseline",
        &[
            ("count", report.count),
            ("mae", report.mae),
            ("p90", report.p90),
            ("strictBrier", report.strict_full.brier),
            ("strictRecall", report.strict_full.recall),
            ("strictPrecision", report.strict_full.precision),
            ("strictFalseFullRate", report.strict_full.false_full_rate),
            ("practicalBrier", report.practical_full.brier),
            ("practicalRecall", report.practical_full.recall),
            ("practicalPrecision", report.practical_full.precision),
            (
                "practicalFalseFullRate",
                report.practical_full.false_full_rate,
            ),
            ("coherenceViolationRate", report.coherence_violation_rate),
            ("lowMissRate", report.low_miss_rate),
            ("highMissRate", report.high_miss_rate),
            ("skipped", report.skipped),
        ],
    )
}

/// render the paired candidate metric summary line
fn candidate_line(report: &RouteReport) -> Result<String, ForecastBacktestOutputError> {
    named_metric_line(
        "candidate",
        &[
            ("count", report.count),
            ("mae", report.mae),
            ("p90", report.p90),
            ("strictBrier", report.strict_full.brier),
            ("strictRecall", report.strict_full.recall),
            ("strictPrecision", report.strict_full.precision),
            ("strictFalseFullRate", report.strict_full.false_full_rate),
            ("practicalBrier", report.practical_full.brier),
            ("practicalRecall", report.practical_full.recall),
            ("practicalPrecision", report.practical_full.precision),
            (
                "practicalFalseFullRate",
                report.practical_full.false_full_rate,
            ),
            ("coherenceViolationRate", report.coherence_violation_rate),
            ("lowMissRate", report.low_miss_rate),
            ("highMissRate", report.high_miss_rate),
            ("signalTargets", report.signal_targets),
            ("positiveSignals", report.positive_signals),
            ("negativeSignals", report.negative_signals),
            ("cappedSignals", report.capped_signals),
        ],
    )
}

/// render one named comma-separated metric sequence
fn named_metric_line(
    prefix: &str,
    metrics: &[(&str, f64)],
) -> Result<String, ForecastBacktestOutputError> {
    let mut output = prefix.to_owned();
    // preserve source metric order
    for (name, value) in metrics {
        output.push(',');
        output.push_str(name);
        output.push('=');
        push_text_number(&mut output, *value)?;
    }
    Ok(output)
}

#[cfg(test)]
#[path = "forecast_backtest_output_tests.rs"]
mod tests;
