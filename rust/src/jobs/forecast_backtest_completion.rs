//! direct backtest calibration writes and final threshold checks over held effect ports

use super::{
    forecast_backtest_comparison::forecast_regression_threshold_failures,
    forecast_backtest_output::{ForecastBacktestOutputError, render_backtest_summary},
    forecast_backtest_report::{BacktestReportSet, RouteReport},
    forecast_backtest_sweep::BacktestSweepResult,
    forecast_schedule_read_prepare::ForecastCalibrationDaypart,
};
use crate::contract::ForecastRouteClass;
use std::future::Future;

/// identify one persisted source calibration without converting raw route strings
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BacktestCalibrationKey<'a> {
    pub arrival_id: &'a str,
    pub daypart: ForecastCalibrationDaypart,
    pub departure_id: &'a str,
    pub year: i32,
}

/// project the exact source payload from one completed baseline report
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BacktestCalibrationPayload<'a> {
    pub key: BacktestCalibrationKey<'a>,
    pub calculated_at: i64,
    pub full_bias: f64,
    pub high_miss_rate: f64,
    pub low_miss_rate: f64,
    pub mae: f64,
    pub p90: f64,
    pub route_class: ForecastRouteClass,
    pub sample_size: f64,
}

/// retain a found model identity for the exact update branch
pub trait BacktestCalibrationPersistence {
    type Model;
    type Error;

    /// select one existing row using the complete source uniqueness predicate
    fn find_one<'a>(
        &'a mut self,
        key: BacktestCalibrationKey<'a>,
    ) -> impl Future<Output = Result<Option<Self::Model>, Self::Error>> + 'a;

    /// update the returned model rather than inserting an unrelated row
    fn update<'a>(
        &'a mut self,
        model: Self::Model,
        payload: BacktestCalibrationPayload<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'a;

    /// insert only after the corresponding lookup reports absence
    fn create<'a>(
        &'a mut self,
        payload: BacktestCalibrationPayload<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'a;
}

/// retain the precise failed operation and source report position
#[derive(Debug, PartialEq)]
pub enum BacktestCalibrationError<E> {
    Lookup { position: usize, source: E },
    Update { position: usize, source: E },
    Create { position: usize, source: E },
}

/// expose the actual baseline report set in either direct script mode
pub fn baseline_reports(result: &BacktestSweepResult) -> &BacktestReportSet {
    match result {
        BacktestSweepResult::Baseline(baseline) => baseline,
        BacktestSweepResult::Paired(comparison) => &comparison.baseline,
    }
}

/// reproduce the source split/zero-count guard and payload without allocating
fn calibration_payload(
    report: &RouteReport,
    calculated_at: i64,
) -> Option<BacktestCalibrationPayload<'_>> {
    let mut parts = report.pair.split('-');
    let departure_id = parts.next()?;
    let arrival_id = parts.next()?;
    // skip malformed pair and zero-count rows before starting persistence
    if departure_id.is_empty() || arrival_id.is_empty() || report.count == 0.0 {
        return None;
    }
    Some(BacktestCalibrationPayload {
        key: BacktestCalibrationKey {
            arrival_id,
            daypart: report.daypart,
            departure_id,
            year: report.year,
        },
        calculated_at,
        full_bias: report.full_bias,
        high_miss_rate: report.high_miss_rate,
        low_miss_rate: report.low_miss_rate,
        mae: report.mae,
        p90: report.p90,
        route_class: report.route_class,
        sample_size: report.count,
    })
}

/// await each baseline route then daypart lookup and write in original order
pub async fn persist_backtest_calibration<P: BacktestCalibrationPersistence>(
    result: &BacktestSweepResult,
    now_millis: i64,
    persistence: &mut P,
) -> Result<(), BacktestCalibrationError<P::Error>> {
    let baseline = baseline_reports(result);
    let calculated_at = now_millis.div_euclid(1000);
    // only baseline route and daypart reports are persisted even in paired mode
    for (position, report) in baseline.routes.iter().chain(&baseline.dayparts).enumerate() {
        let Some(payload) = calibration_payload(report, calculated_at) else {
            continue;
        };
        let existing = persistence
            .find_one(payload.key)
            .await
            .map_err(|source| BacktestCalibrationError::Lookup { position, source })?;
        // settle the selected source write before moving to the next report
        if let Some(model) = existing {
            persistence
                .update(model, payload)
                .await
                .map_err(|source| BacktestCalibrationError::Update { position, source })?;
        } else {
            persistence
                .create(payload)
                .await
                .map_err(|source| BacktestCalibrationError::Create { position, source })?;
        }
    }
    Ok(())
}

/// distinguish exact script diagnostics from a scalar rendering failure
#[derive(Debug, PartialEq)]
pub enum BacktestAssertionError {
    Number(js_number_text::Error),
    Threshold(String),
    Paired(String),
}

/// render the exact first absolute threshold rejection for one report
fn assert_absolute(report: &RouteReport) -> Result<(), BacktestAssertionError> {
    let failures =
        forecast_regression_threshold_failures(report).map_err(BacktestAssertionError::Number)?;
    // threshold failure preempts later candidate and paired failures
    if !failures.is_empty() {
        return Err(BacktestAssertionError::Threshold(format!(
            "Forecast regression thresholds failed: {}",
            failures.join("; ")
        )));
    }
    Ok(())
}

/// evaluate baseline thresholds then candidate thresholds then paired invariants
pub fn assert_backtest_result(result: &BacktestSweepResult) -> Result<(), BacktestAssertionError> {
    assert_absolute(&baseline_reports(result).overall)?;
    // the standalone baseline mode has no paired gate
    if let BacktestSweepResult::Paired(comparison) = result {
        assert_absolute(&comparison.candidate.overall)?;
        // preserve the original paired failure message and ordering
        if !comparison.failures.is_empty() {
            return Err(BacktestAssertionError::Paired(format!(
                "Forecast demand-shock comparison failed: {}",
                comparison.failures.join("; ")
            )));
        }
    }
    Ok(())
}

/// hold the exact post-sweep controls already projected by the CLI owner
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BacktestCompletionOptions<'a> {
    pub from_iso_date: &'a str,
    pub to_inclusive_iso_date: &'a str,
    pub persist_calibration: bool,
    pub json: bool,
    pub assert_thresholds: bool,
}

/// supply only the held clock, persistence and output effects required after a sweep
pub trait BacktestCompletionEffects: BacktestCalibrationPersistence {
    /// read the clock once only when calibration persistence is requested
    fn now_millis(&mut self) -> Result<i64, Self::Error>;

    /// write the complete canonical summary before evaluating assertions
    fn emit_summary(&mut self, bytes: &[u8]) -> Result<(), Self::Error>;
}

/// keep post-sweep failures at their actual execution boundaries
#[derive(Debug)]
pub enum BacktestCompletionError<E> {
    Clock(E),
    Calibration(BacktestCalibrationError<E>),
    Render(ForecastBacktestOutputError),
    Output(E),
    Assertion(BacktestAssertionError),
}

/// execute calibration then summary emission then optional assertions in source order
pub async fn complete_backtest<E: BacktestCompletionEffects>(
    result: &BacktestSweepResult,
    options: BacktestCompletionOptions<'_>,
    effects: &mut E,
) -> Result<(), BacktestCompletionError<E::Error>> {
    // writes are explicitly requested and must settle before any summary output
    if options.persist_calibration {
        let now_millis = effects
            .now_millis()
            .map_err(BacktestCompletionError::Clock)?;
        persist_backtest_calibration(result, now_millis, effects)
            .await
            .map_err(BacktestCompletionError::Calibration)?;
    }
    let bytes = render_backtest_summary(
        result,
        options.from_iso_date,
        options.to_inclusive_iso_date,
        options.json,
    )
    .map_err(BacktestCompletionError::Render)?;
    effects
        .emit_summary(&bytes)
        .map_err(BacktestCompletionError::Output)?;
    // the original script emits the summary even when a later assertion rejects it
    if options.assert_thresholds {
        assert_backtest_result(result).map_err(BacktestCompletionError::Assertion)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "forecast_backtest_completion_tests.rs"]
mod tests;
