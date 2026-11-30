//! accumulate and serialize pure direct forecast backtest reports

use std::cmp::Ordering;

use super::{
    forecast_backtest_metrics::{
        BacktestMetricSnapshot, BinaryForecastReport, BinaryForecastStats,
        add_binary_forecast_sample, create_binary_forecast_stats, has_forecast_coherence_violation,
        is_practical_full_event, is_strict_full_event, to_binary_forecast_report,
    },
    forecast_demand_shock_signal::ForecastDemandShockAdjustment,
    forecast_historical_numeric_pipeline::js_round,
    forecast_schedule_read_prepare::ForecastCalibrationDaypart,
};
use crate::contract::{ForecastFullRisk, ForecastRouteClass};

const LOW_MISS_THRESHOLD: f64 = 20.0;
const HIGH_MISS_THRESHOLD: f64 = 50.0;

/// hold unsupported report inputs before partially mutating an accumulator
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastBacktestReportError {
    InvalidDaypartKey { entry_index: usize },
    NonFiniteAbsoluteError,
    NonFiniteP90Error { error_index: usize },
}

/// bind one actual forecast result to its typed reporting dimensions
#[derive(Clone, Copy, Debug)]
pub struct BacktestReportSample<'a> {
    pub actual_available: f64,
    pub adjustment: Option<&'a ForecastDemandShockAdjustment>,
    pub forecast_available: f64,
    pub full_probability: f64,
    pub full_risk: ForecastFullRisk,
    pub route_class: ForecastRouteClass,
    pub total_capacity: f64,
}

/// preserve first-seen route-class order beside its count
#[derive(Clone, Copy, Debug, PartialEq)]
struct RouteClassCount {
    count: f64,
    route_class: ForecastRouteClass,
}

/// accumulate one route or route-daypart report without persistence effects
#[derive(Clone, Debug, PartialEq)]
pub struct RouteStats {
    actual_full: f64,
    base_occupied_share_count: f64,
    base_occupied_share_total: f64,
    capped_signals: f64,
    coherence_violations: f64,
    count: f64,
    forecast_full: f64,
    high_misses: f64,
    high_full: f64,
    likely_full: f64,
    low_misses: f64,
    practical_full: BinaryForecastStats,
    positive_signals: f64,
    regime_applied: f64,
    negative_signals: f64,
    same_day_applied: f64,
    signal_targets: f64,
    strict_full: BinaryForecastStats,
    unlikely_full: f64,
    p90_errors: Vec<f64>,
    route_class_counts: Vec<RouteClassCount>,
    skipped: f64,
    total_absolute_error: f64,
}

impl RouteStats {
    /// count one source row skipped before estimator reporting
    pub fn record_skipped(&mut self) {
        self.skipped += 1.0;
    }

    /// return the number of successfully accumulated samples
    pub const fn count(&self) -> f64 {
        self.count
    }

    /// return the number of source rows skipped by the caller
    pub const fn skipped(&self) -> f64 {
        self.skipped
    }
}

/// expose one insertion-ordered map entry without cloning its accumulator
#[derive(Clone, Copy, Debug)]
pub struct BacktestRouteStatsEntry<'a> {
    pub key: &'a str,
    pub stats: &'a RouteStats,
}

/// serialize the exact direct-backtest route fields
#[derive(Clone, Debug, PartialEq)]
pub struct RouteReport {
    pub actual_full: f64,
    pub capped_signals: f64,
    pub coherence_violation_rate: f64,
    pub count: f64,
    pub daypart: ForecastCalibrationDaypart,
    pub forecast_full: f64,
    pub full_bias: f64,
    pub high_misses: f64,
    pub high_miss_rate: f64,
    pub high_full: f64,
    pub likely_full: f64,
    pub low_misses: f64,
    pub low_miss_rate: f64,
    pub mae: f64,
    pub mean_base_occupied_share: f64,
    pub unlikely_full: f64,
    pub p90: f64,
    pub pair: String,
    pub practical_full: BinaryForecastReport,
    pub positive_signals: f64,
    pub regime_applied: f64,
    pub route_class: ForecastRouteClass,
    pub negative_signals: f64,
    pub skipped: f64,
    pub same_day_applied: f64,
    pub signal_targets: f64,
    pub strict_full: BinaryForecastReport,
    pub year: i32,
}

/// group overall, route and route-daypart reports
#[derive(Clone, Debug, PartialEq)]
pub struct BacktestReportSet {
    pub dayparts: Vec<RouteReport>,
    pub overall: RouteReport,
    pub routes: Vec<RouteReport>,
}

/// create one zeroed route accumulator using the canonical binary owners
pub fn create_route_stats() -> RouteStats {
    RouteStats {
        actual_full: 0.0,
        base_occupied_share_count: 0.0,
        base_occupied_share_total: 0.0,
        capped_signals: 0.0,
        coherence_violations: 0.0,
        count: 0.0,
        forecast_full: 0.0,
        high_misses: 0.0,
        high_full: 0.0,
        likely_full: 0.0,
        low_misses: 0.0,
        practical_full: create_binary_forecast_stats(),
        positive_signals: 0.0,
        regime_applied: 0.0,
        negative_signals: 0.0,
        same_day_applied: 0.0,
        signal_targets: 0.0,
        strict_full: create_binary_forecast_stats(),
        unlikely_full: 0.0,
        p90_errors: Vec::new(),
        route_class_counts: Vec::new(),
        skipped: 0.0,
        total_absolute_error: 0.0,
    }
}

/// accumulate one successful direct forecast sample
pub fn add_sample(
    stats: &mut RouteStats,
    sample: BacktestReportSample<'_>,
) -> Result<(), ForecastBacktestReportError> {
    let absolute_error = (sample.forecast_available - sample.actual_available).abs();
    // hold nonfinite capacity differences before mutating any counter
    if !absolute_error.is_finite() {
        return Err(ForecastBacktestReportError::NonFiniteAbsoluteError);
    }
    stats.count += 1.0;
    stats.total_absolute_error += absolute_error;
    stats.p90_errors.push(absolute_error);
    increment_route_class(stats, sample.route_class);
    add_binary_forecast_sample(
        &mut stats.strict_full,
        is_strict_full_event(sample.actual_available, sample.total_capacity),
        sample.full_probability,
    );
    add_binary_forecast_sample(
        &mut stats.practical_full,
        is_practical_full_event(sample.actual_available, sample.total_capacity),
        sample.full_probability,
    );
    // record serving-coherence failures through the existing metric owner
    if has_forecast_coherence_violation(
        sample.forecast_available,
        sample.total_capacity,
        sample.full_probability,
    ) {
        stats.coherence_violations += 1.0;
    }
    // record any nonzero final demand-shock target
    if sample
        .adjustment
        .is_some_and(|adjustment| adjustment.occupied_share_delta != 0.0)
    {
        stats.signal_targets += 1.0;
        // retain JavaScript's negative branch for NaN deltas
        if sample
            .adjustment
            .is_some_and(|adjustment| adjustment.occupied_share_delta > 0.0)
        {
            stats.positive_signals += 1.0;
        } else {
            stats.negative_signals += 1.0;
        }
    }
    // extract only the nullable recent-regime base observation
    let base_occupied_share = sample
        .adjustment
        .and_then(|adjustment| adjustment.recent_regime)
        .and_then(|signal| signal.base_occupied_share);
    // aggregate every explicit recent-regime base share
    if let Some(base_occupied_share) = base_occupied_share {
        stats.base_occupied_share_count += 1.0;
        stats.base_occupied_share_total += base_occupied_share;
    }
    // count material recent-regime components at the inclusive threshold
    if sample.adjustment.is_some_and(|adjustment| {
        adjustment
            .recent_regime
            .is_some_and(|signal| signal.occupied_share_delta.abs() >= 0.01)
    }) {
        stats.regime_applied += 1.0;
    }
    // count material same-day components at the inclusive threshold
    if sample.adjustment.is_some_and(|adjustment| {
        adjustment
            .same_day
            .is_some_and(|signal| signal.occupied_share_delta.abs() >= 0.01)
    }) {
        stats.same_day_applied += 1.0;
    }
    // sum both optional component deltas before testing the combined cap
    let component_total = sample.adjustment.map_or(0.0, |adjustment| {
        adjustment
            .recent_regime
            .map_or(0.0, |signal| signal.occupied_share_delta)
            + adjustment
                .same_day
                .map_or(0.0, |signal| signal.occupied_share_delta)
    });
    // count only component sums beyond the source epsilon-adjusted cap
    if sample.adjustment.is_some() && component_total.abs() > 0.25 + f64::EPSILON {
        stats.capped_signals += 1.0;
    }
    // count actual strict-full outcomes
    if is_strict_full_event(sample.actual_available, sample.total_capacity) {
        stats.actual_full += 1.0;
    }
    // count forecast strict-full outcomes
    if is_strict_full_event(sample.forecast_available, sample.total_capacity) {
        stats.forecast_full += 1.0;
    }
    // record a low-threshold miss only across the strict forecast boundary
    if sample.actual_available <= LOW_MISS_THRESHOLD
        && sample.forecast_available > LOW_MISS_THRESHOLD
    {
        stats.low_misses += 1.0;
    }
    // record a high-threshold miss only across the strict forecast boundary
    if sample.actual_available <= HIGH_MISS_THRESHOLD
        && sample.forecast_available > HIGH_MISS_THRESHOLD
    {
        stats.high_misses += 1.0;
    }
    // count only the three source risk labels included in the report
    match sample.full_risk {
        ForecastFullRisk::Unlikely => stats.unlikely_full += 1.0,
        ForecastFullRisk::Likely => stats.likely_full += 1.0,
        ForecastFullRisk::High => stats.high_full += 1.0,
        ForecastFullRisk::Low => {}
    }
    Ok(())
}

/// select the source p90 index without sorting the retained accumulator
pub fn get_p90(errors: &[f64]) -> Result<f64, ForecastBacktestReportError> {
    // reject unsupported nonfinite comparator inputs explicitly
    if let Some(error_index) = errors.iter().position(|error| !error.is_finite()) {
        return Err(ForecastBacktestReportError::NonFiniteP90Error { error_index });
    }
    // preserve the source empty-array fallback
    if errors.is_empty() {
        return Ok(0.0);
    }
    let index = ((errors.len() as f64) * 0.9).floor() as usize;
    let mut selected = errors.to_vec();
    // select the same sorted index without changing the retained source order
    let (_, value, _) = selected.select_nth_unstable_by(index, |left, right| {
        left.partial_cmp(right)
            .expect("finite errors always compare")
    });
    Ok(*value)
}

/// return the largest first-seen route class or standard for no samples
pub fn get_dominant_route_class(stats: &RouteStats) -> ForecastRouteClass {
    let mut selected_class = ForecastRouteClass::Standard;
    let mut selected_count = 0.0;
    // update only for a strictly larger count to preserve first-seen ties
    for route_class_count in &stats.route_class_counts {
        // leave equal counts on the earlier inserted class
        if route_class_count.count > selected_count {
            selected_class = route_class_count.route_class;
            selected_count = route_class_count.count;
        }
    }
    selected_class
}

/// serialize one route accumulator with canonical rounding and constraints
pub fn to_route_report(
    pair: &str,
    stats: &RouteStats,
    year: i32,
    daypart: ForecastCalibrationDaypart,
) -> Result<RouteReport, ForecastBacktestReportError> {
    let low_miss_rate = nonzero_rate(stats.low_misses, stats.count);
    let high_miss_rate = nonzero_rate(stats.high_misses, stats.count);
    let forecast_full_rate = nonzero_rate(stats.forecast_full, stats.count);
    let raw_full_bias = js_round(
        1.0 + high_miss_rate * 1.8 + low_miss_rate * 0.8 - forecast_full_rate * 0.25,
        2,
    );
    let full_bias = raw_full_bias.clamp(0.85, 1.45);
    Ok(RouteReport {
        actual_full: stats.actual_full,
        capped_signals: stats.capped_signals,
        coherence_violation_rate: if stats.count != 0.0 {
            js_round(stats.coherence_violations / stats.count, 4)
        } else {
            0.0
        },
        count: stats.count,
        daypart,
        forecast_full: stats.forecast_full,
        full_bias,
        high_misses: stats.high_misses,
        high_miss_rate: js_round(high_miss_rate, 3),
        high_full: stats.high_full,
        likely_full: stats.likely_full,
        low_misses: stats.low_misses,
        low_miss_rate: js_round(low_miss_rate, 3),
        mae: if stats.count != 0.0 {
            js_round(stats.total_absolute_error / stats.count, 1)
        } else {
            0.0
        },
        mean_base_occupied_share: if stats.base_occupied_share_count != 0.0 {
            js_round(
                stats.base_occupied_share_total / stats.base_occupied_share_count,
                3,
            )
        } else {
            0.0
        },
        unlikely_full: stats.unlikely_full,
        p90: js_round(get_p90(&stats.p90_errors)?, 1),
        pair: pair.to_owned(),
        practical_full: to_binary_forecast_report(stats.practical_full),
        positive_signals: stats.positive_signals,
        regime_applied: stats.regime_applied,
        route_class: get_dominant_route_class(stats),
        negative_signals: stats.negative_signals,
        skipped: stats.skipped,
        same_day_applied: stats.same_day_applied,
        signal_targets: stats.signal_targets,
        strict_full: to_binary_forecast_report(stats.strict_full),
        year,
    })
}

/// merge one source accumulator into the existing target order
pub fn merge_route_stats(target: &mut RouteStats, source: &RouteStats) {
    target.actual_full += source.actual_full;
    target.base_occupied_share_count += source.base_occupied_share_count;
    target.base_occupied_share_total += source.base_occupied_share_total;
    target.capped_signals += source.capped_signals;
    target.coherence_violations += source.coherence_violations;
    target.count += source.count;
    target.forecast_full += source.forecast_full;
    target.high_misses += source.high_misses;
    target.high_full += source.high_full;
    target.likely_full += source.likely_full;
    target.low_misses += source.low_misses;
    target.negative_signals += source.negative_signals;
    target.positive_signals += source.positive_signals;
    target.regime_applied += source.regime_applied;
    target.same_day_applied += source.same_day_applied;
    target.signal_targets += source.signal_targets;
    target.unlikely_full += source.unlikely_full;
    target.p90_errors.extend_from_slice(&source.p90_errors);
    merge_binary_forecast_stats(&mut target.practical_full, source.practical_full);
    merge_binary_forecast_stats(&mut target.strict_full, source.strict_full);
    // preserve target insertion order before appending new source classes
    for source_count in &source.route_class_counts {
        add_route_class_count(target, source_count.route_class, source_count.count);
    }
    target.skipped += source.skipped;
    target.total_absolute_error += source.total_absolute_error;
}

/// serialize overall, route and daypart reports with stable count ordering
pub fn create_backtest_report_set(
    route_stats: &[BacktestRouteStatsEntry<'_>],
    daypart_stats: &[BacktestRouteStatsEntry<'_>],
    year: i32,
) -> Result<BacktestReportSet, ForecastBacktestReportError> {
    let mut overall_stats = create_route_stats();
    // merge routes in their original map insertion order
    for entry in route_stats {
        merge_route_stats(&mut overall_stats, entry.stats);
    }
    let mut dayparts = Vec::with_capacity(daypart_stats.len());
    // decode and serialize each canonical pair-daypart map key
    for (entry_index, entry) in daypart_stats.iter().enumerate() {
        let mut parts = entry.key.split("::");
        let pair = parts.next().unwrap_or_default();
        let daypart = parts
            .next()
            .and_then(parse_daypart)
            .ok_or(ForecastBacktestReportError::InvalidDaypartKey { entry_index })?;
        dayparts.push(to_route_report(pair, entry.stats, year, daypart)?);
    }
    // retain insertion order when counts compare equal
    dayparts.sort_by(descending_report_count);
    let mut routes = Vec::with_capacity(route_stats.len());
    // serialize every route in its original map insertion order
    for entry in route_stats {
        routes.push(to_route_report(
            entry.key,
            entry.stats,
            year,
            ForecastCalibrationDaypart::All,
        )?);
    }
    // retain insertion order when counts compare equal
    routes.sort_by(descending_report_count);
    Ok(BacktestReportSet {
        dayparts,
        overall: to_route_report(
            "overall",
            &overall_stats,
            year,
            ForecastCalibrationDaypart::All,
        )?,
        routes,
    })
}

/// project one route report into the existing comparison-gate snapshot
pub const fn to_metric_snapshot(report: &RouteReport) -> BacktestMetricSnapshot {
    BacktestMetricSnapshot {
        coherence_violation_rate: report.coherence_violation_rate,
        high_miss_rate: report.high_miss_rate,
        low_miss_rate: report.low_miss_rate,
        mae: report.mae,
        p90: report.p90,
        practical_full: report.practical_full,
        strict_full: report.strict_full,
    }
}

/// increment one class without disturbing first-seen order
fn increment_route_class(stats: &mut RouteStats, route_class: ForecastRouteClass) {
    add_route_class_count(stats, route_class, 1.0);
}

/// add one class count with object-entry insertion semantics
fn add_route_class_count(stats: &mut RouteStats, route_class: ForecastRouteClass, count: f64) {
    // update an existing key without moving its insertion position
    if let Some(existing) = stats
        .route_class_counts
        .iter_mut()
        .find(|entry| entry.route_class == route_class)
    {
        existing.count += count;
    } else {
        stats
            .route_class_counts
            .push(RouteClassCount { count, route_class });
    }
}

/// merge the existing binary accumulator fields without reimplementing metric math
fn merge_binary_forecast_stats(target: &mut BinaryForecastStats, source: BinaryForecastStats) {
    target.actual_negative += source.actual_negative;
    target.actual_positive += source.actual_positive;
    target.brier_total += source.brier_total;
    target.count += source.count;
    target.false_positive += source.false_positive;
    target.predicted_positive += source.predicted_positive;
    target.true_positive += source.true_positive;
}

/// divide only when the source count is truthy
fn nonzero_rate(numerator: f64, denominator: f64) -> f64 {
    // route counts are finite nonnegative integers created by this module
    if denominator != 0.0 {
        numerator / denominator
    } else {
        0.0
    }
}

/// parse one exact forecast daypart literal
fn parse_daypart(value: &str) -> Option<ForecastCalibrationDaypart> {
    // preserve the canonical TypeScript daypart set
    match value {
        "all" => Some(ForecastCalibrationDaypart::All),
        "evening" => Some(ForecastCalibrationDaypart::Evening),
        "midday" => Some(ForecastCalibrationDaypart::Midday),
        "morning" => Some(ForecastCalibrationDaypart::Morning),
        "overnight" => Some(ForecastCalibrationDaypart::Overnight),
        _ => None,
    }
}

/// compare route reports by descending count with stable ties
fn descending_report_count(left: &RouteReport, right: &RouteReport) -> Ordering {
    right
        .count
        .partial_cmp(&left.count)
        .unwrap_or(Ordering::Equal)
}

#[cfg(test)]
#[path = "forecast_backtest_report_tests.rs"]
mod tests;
