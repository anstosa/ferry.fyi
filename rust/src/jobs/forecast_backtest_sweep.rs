//! pure direct-backtest target sweep over held history and estimator effects

use super::{
    forecast_backtest_comparison::{
        BacktestComparison, BacktestComparisonSlice, build_backtest_comparison,
    },
    forecast_backtest_history::{
        BacktestAsOf, BacktestCrossing, ForecastBacktestHistoryError, build_backtest_history_index,
        get_backtest_as_of, get_backtest_comparable_candidates, get_backtest_full_direction_rows,
        get_backtest_pair_key,
    },
    forecast_backtest_invocation_streams::{
        BacktestInvocationAuditError, BacktestInvocationAuditSink, BacktestInvocationSha256,
        BacktestInvocationStreamCompletionError, BacktestInvocationStreams, BacktestSha256Stream,
    },
    forecast_backtest_report::{
        BacktestReportSample, BacktestReportSet, BacktestRouteStatsEntry,
        ForecastBacktestReportError, RouteStats, add_sample, create_backtest_report_set,
        create_route_stats,
    },
    forecast_coherence::{
        ForecastCoherenceEstimate, ForecastFullRisk as CoherenceFullRisk,
        reconcile_forecast_coherence,
    },
    forecast_historical_candidate_composition::ForecastHistoricalCandidateEstimate,
    forecast_historical_estimator_held::ForecastHistoricalAuditSink,
    forecast_schedule_read_prepare::ForecastCalibrationDaypart,
};
use crate::contract::ForecastFullRisk;

/// retain one persisted calibration row in database result order
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BacktestSweepCalibration<'a> {
    pub pair: &'a str,
    pub daypart: ForecastCalibrationDaypart,
    pub full_bias: f64,
}

/// hold the pure controls already validated by the direct script boundary
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BacktestSweepOptions<'a> {
    pub compare_demand_shock: bool,
    pub comparison_slice: BacktestComparisonSlice<'a>,
    pub lead_minutes: f64,
    pub max_candidates: f64,
    pub year: i32,
}

/// bind all immutable source rows and controls for one sweep
pub struct BacktestSweepInput<'a> {
    pub calibrations: &'a [BacktestSweepCalibration<'a>],
    pub history: &'a [BacktestCrossing],
    pub options: BacktestSweepOptions<'a>,
    pub targets: &'a [BacktestCrossing],
}

/// bind a candidate invocation to its once-prepared full direction history
pub struct BacktestSweepDemandShock<'a, D> {
    pub baseline_full_probability: f64,
    pub history: &'a D,
}

/// expose only the exact inputs selected by the target sweep
pub struct BacktestSweepEstimateRequest<'a, D> {
    pub as_of: BacktestAsOf,
    pub comparable_candidates: &'a [&'a BacktestCrossing],
    pub daypart: ForecastCalibrationDaypart,
    pub demand_shock: Option<BacktestSweepDemandShock<'a, D>>,
    pub pair: &'a str,
    pub persisted_full_bias: Option<f64>,
    pub target: &'a BacktestCrossing,
}

/// keep estimator-owned failures separate from the actual audit callback
#[derive(Debug, PartialEq)]
pub enum BacktestSweepEstimateError<E, A> {
    Estimator(E),
    Audit(A),
}

/// supply held database, calendar and provider context without duplicating estimator arithmetic
pub trait BacktestSweepEstimator {
    type DirectionHistory;
    type Error;

    /// prepare one complete direction exactly once before a paired target sweep
    fn prepare_direction_history(
        &mut self,
        pair: &str,
        rows: &[&BacktestCrossing],
    ) -> Result<Self::DirectionHistory, Self::Error>;

    /// execute the existing estimator and emit its actual prepared-input audit
    fn estimate<S: ForecastHistoricalAuditSink>(
        &mut self,
        request: BacktestSweepEstimateRequest<'_, Self::DirectionHistory>,
        audit: &mut S,
    ) -> Result<
        Option<ForecastHistoricalCandidateEstimate>,
        BacktestSweepEstimateError<Self::Error, S::Error>,
    >;
}

/// preserve complete baseline-only or paired report custody
#[derive(Clone, Debug, PartialEq)]
pub enum BacktestSweepResult {
    Baseline(Box<BacktestReportSet>),
    Paired(Box<BacktestComparison>),
}

/// fail closed at the exact phase that could not complete
#[derive(Debug)]
pub enum BacktestSweepError<E, H, S> {
    History(ForecastBacktestHistoryError),
    MissingIndexedDirection {
        pair: String,
    },
    PrepareDirection {
        pair: String,
        source: E,
    },
    BaselineEstimate {
        target_index: usize,
        source: BacktestSweepEstimateError<E, BacktestInvocationAuditError<H, S>>,
    },
    CandidateEstimate {
        target_index: usize,
        source: BacktestSweepEstimateError<E, BacktestInvocationAuditError<H, S>>,
    },
    Report(ForecastBacktestReportError),
    BaselineStreams(BacktestInvocationStreamCompletionError<S>),
    CandidateStreams(BacktestInvocationStreamCompletionError<S>),
    Comparison(js_number_text::Error),
}

/// preserve the three independent failure owners without repeating the complete signature
pub type BacktestSweepRunResult<E, H, S> = Result<BacktestSweepResult, BacktestSweepError<E, H, S>>;

/// retain one insertion-ordered string-keyed report accumulator
struct OrderedRouteStats {
    entries: Vec<(String, RouteStats)>,
}

impl OrderedRouteStats {
    /// create an empty insertion-ordered accumulator map
    const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// return an existing position or append one zeroed accumulator
    fn get_or_insert(&mut self, key: &str) -> usize {
        // updating an existing key must not move its insertion position
        if let Some(position) = self.entries.iter().position(|entry| entry.0 == key) {
            return position;
        }
        self.entries.push((key.to_owned(), create_route_stats()));
        self.entries.len() - 1
    }

    /// borrow one accumulator at its stable insertion position
    fn stats_mut(&mut self, position: usize) -> &mut RouteStats {
        &mut self.entries[position].1
    }

    /// project borrowed entries for the existing report owner
    fn report_entries(&self) -> Vec<BacktestRouteStatsEntry<'_>> {
        self.entries
            .iter()
            .map(|(key, stats)| BacktestRouteStatsEntry { key, stats })
            .collect()
    }
}

/// retain one prepared direction beside its first-seen source key
struct PreparedDirection<D> {
    history: D,
    pair: String,
}

/// adapt only the candidate numeric fields owned by coherence reconciliation
struct CoherentCandidate(ForecastHistoricalCandidateEstimate);

impl ForecastCoherenceEstimate for CoherentCandidate {
    /// return the candidate drive-up capacity
    fn drive_up_capacity(&self) -> f64 {
        self.0.numeric.capacity.drive_up_capacity
    }

    /// return the candidate nullable reservable capacity
    fn reservable_capacity(&self) -> Option<f64> {
        self.0.numeric.capacity.reservable_capacity
    }

    /// return the candidate probability before reconciliation
    fn full_probability(&self) -> Option<f64> {
        Some(self.0.numeric.full_probability)
    }

    /// replace only the candidate probability
    fn set_full_probability(&mut self, full_probability: f64) {
        self.0.numeric.full_probability = full_probability;
    }

    /// replace only the candidate risk through the generated contract
    fn set_full_risk(&mut self, full_risk: CoherenceFullRisk) {
        self.0.numeric.full_risk = generated_full_risk(full_risk);
    }
}

/// map the coherence owner's risk into the generated shared contract
const fn generated_full_risk(value: CoherenceFullRisk) -> ForecastFullRisk {
    match value {
        CoherenceFullRisk::Low => ForecastFullRisk::Low,
        CoherenceFullRisk::Unlikely => ForecastFullRisk::Unlikely,
        CoherenceFullRisk::Likely => ForecastFullRisk::Likely,
        CoherenceFullRisk::High => ForecastFullRisk::High,
    }
}

/// select the source Pacific daypart from one validated local hour
const fn daypart_for_hour(hour: u8) -> ForecastCalibrationDaypart {
    // preserve the source's ascending exclusive hour boundaries
    if hour < 5 {
        ForecastCalibrationDaypart::Overnight
    } else if hour < 11 {
        ForecastCalibrationDaypart::Morning
    } else if hour < 16 {
        ForecastCalibrationDaypart::Midday
    } else {
        ForecastCalibrationDaypart::Evening
    }
}

/// select the last exact calibration row before the last pair-wide fallback row
fn calibration_bias(
    calibrations: &[BacktestSweepCalibration<'_>],
    pair: &str,
    daypart: ForecastCalibrationDaypart,
) -> Option<f64> {
    calibrations
        .iter()
        .rev()
        .find(|calibration| calibration.pair == pair && calibration.daypart == daypart)
        .or_else(|| {
            calibrations.iter().rev().find(|calibration| {
                calibration.pair == pair && calibration.daypart == ForecastCalibrationDaypart::All
            })
        })
        .map(|calibration| calibration.full_bias)
}

/// append one successful estimate to both route and route-daypart accumulators
fn add_estimate_sample(
    route: &mut RouteStats,
    daypart: &mut RouteStats,
    target: &BacktestCrossing,
    estimate: &ForecastHistoricalCandidateEstimate,
    include_adjustment: bool,
) -> Result<(), ForecastBacktestReportError> {
    let numeric = estimate.numeric;
    let sample = BacktestReportSample {
        actual_available: target.demand_shock.drive_up_capacity
            + target.demand_shock.reservable_capacity.unwrap_or(0.0),
        adjustment: include_adjustment
            .then_some(estimate.demand_shock_adjustment.as_ref())
            .flatten(),
        forecast_available: numeric.capacity.drive_up_capacity
            + numeric.capacity.reservable_capacity.unwrap_or(0.0),
        full_probability: numeric.full_probability,
        full_risk: numeric.full_risk,
        route_class: numeric.route_class,
        total_capacity: target.demand_shock.total_capacity,
    };
    add_sample(route, sample)?;
    add_sample(daypart, sample)
}

/// build one report set from insertion-ordered accumulator maps
fn report_set(
    routes: &OrderedRouteStats,
    dayparts: &OrderedRouteStats,
    year: i32,
) -> Result<BacktestReportSet, ForecastBacktestReportError> {
    create_backtest_report_set(&routes.report_entries(), &dayparts.report_entries(), year)
}

/// execute the actual source target sweep without database, CLI or persistence effects
pub fn run_backtest_sweep<E, H, S>(
    input: BacktestSweepInput<'_>,
    estimator: &mut E,
    hasher: &mut H,
    mut baseline_streams: BacktestInvocationStreams<S>,
    mut candidate_streams: BacktestInvocationStreams<S>,
) -> BacktestSweepRunResult<E::Error, H::Error, S::Error>
where
    E: BacktestSweepEstimator,
    H: BacktestInvocationSha256,
    S: BacktestSha256Stream,
{
    let BacktestSweepInput {
        calibrations,
        history,
        options,
        targets,
    } = input;
    let history_index =
        build_backtest_history_index(history).map_err(BacktestSweepError::History)?;
    let mut prepared_directions = Vec::<PreparedDirection<E::DirectionHistory>>::new();
    // paired mode prepares every first-seen source direction exactly once
    if options.compare_demand_shock {
        for row in history {
            let pair = get_backtest_pair_key(row);
            // repeated source directions retain their first preparation and position
            if prepared_directions
                .iter()
                .any(|prepared| prepared.pair == pair)
            {
                continue;
            }
            let rows =
                get_backtest_full_direction_rows(&pair, &history_index).ok_or_else(|| {
                    BacktestSweepError::MissingIndexedDirection { pair: pair.clone() }
                })?;
            let prepared = estimator
                .prepare_direction_history(&pair, &rows)
                .map_err(|source| BacktestSweepError::PrepareDirection {
                    pair: pair.clone(),
                    source,
                })?;
            prepared_directions.push(PreparedDirection {
                history: prepared,
                pair,
            });
        }
    }
    let mut baseline_routes = OrderedRouteStats::new();
    let mut baseline_dayparts = OrderedRouteStats::new();
    let mut candidate_routes = OrderedRouteStats::new();
    let mut candidate_dayparts = OrderedRouteStats::new();
    // preserve target query order through selection, estimation and reporting
    for (target_index, target) in targets.iter().enumerate() {
        let pair = get_backtest_pair_key(target);
        let as_of = get_backtest_as_of(target.demand_shock.departure_time, options.lead_minutes)
            .map_err(BacktestSweepError::History)?;
        let target_time = get_backtest_as_of(target.demand_shock.departure_time, 0.0)
            .map_err(BacktestSweepError::History)?;
        let daypart = daypart_for_hour(
            target_time
                .local_hour()
                .map_err(BacktestSweepError::History)?,
        );
        let daypart_key = format!("{pair}::{}", daypart.as_str());
        let route_position = baseline_routes.get_or_insert(&pair);
        let daypart_position = baseline_dayparts.get_or_insert(&daypart_key);
        let candidate_route_position = options
            .compare_demand_shock
            .then(|| candidate_routes.get_or_insert(&pair));
        let candidate_daypart_position = options
            .compare_demand_shock
            .then(|| candidate_dayparts.get_or_insert(&daypart_key));
        let comparable_candidates = get_backtest_comparable_candidates(
            target,
            &history_index,
            options.max_candidates,
            as_of.epoch_seconds(),
        )
        .map_err(BacktestSweepError::History)?;
        let persisted_full_bias = calibration_bias(calibrations, &pair, daypart);
        let mut baseline_audit =
            BacktestInvocationAuditSink::new(target, hasher, &mut baseline_streams);
        let baseline = estimator
            .estimate(
                BacktestSweepEstimateRequest {
                    as_of,
                    comparable_candidates: &comparable_candidates,
                    daypart,
                    demand_shock: None,
                    pair: &pair,
                    persisted_full_bias,
                    target,
                },
                &mut baseline_audit,
            )
            .map_err(|source| BacktestSweepError::BaselineEstimate {
                target_index,
                source,
            })?;
        let Some(baseline) = baseline else {
            baseline_routes.stats_mut(route_position).record_skipped();
            baseline_dayparts
                .stats_mut(daypart_position)
                .record_skipped();
            // baseline misses preserve paired candidate skip counts without invoking it
            if let (Some(route), Some(daypart)) =
                (candidate_route_position, candidate_daypart_position)
            {
                candidate_routes.stats_mut(route).record_skipped();
                candidate_dayparts.stats_mut(daypart).record_skipped();
            }
            continue;
        };
        add_estimate_sample(
            baseline_routes.stats_mut(route_position),
            baseline_dayparts.stats_mut(daypart_position),
            target,
            &baseline,
            false,
        )
        .map_err(BacktestSweepError::Report)?;
        // baseline-only execution stops before all candidate work
        if !options.compare_demand_shock {
            continue;
        }
        let route_position = candidate_route_position.expect("paired route stats exist");
        let daypart_position = candidate_daypart_position.expect("paired daypart stats exist");
        let Some(direction) = prepared_directions
            .iter()
            .find(|prepared| prepared.pair == pair)
        else {
            candidate_routes.stats_mut(route_position).record_skipped();
            candidate_dayparts
                .stats_mut(daypart_position)
                .record_skipped();
            continue;
        };
        let mut candidate_audit =
            BacktestInvocationAuditSink::new(target, hasher, &mut candidate_streams);
        let candidate = estimator
            .estimate(
                BacktestSweepEstimateRequest {
                    as_of,
                    comparable_candidates: &comparable_candidates,
                    daypart,
                    demand_shock: Some(BacktestSweepDemandShock {
                        baseline_full_probability: baseline.numeric.full_probability,
                        history: &direction.history,
                    }),
                    pair: &pair,
                    persisted_full_bias,
                    target,
                },
                &mut candidate_audit,
            )
            .map_err(|source| BacktestSweepError::CandidateEstimate {
                target_index,
                source,
            })?;
        let Some(candidate) = candidate else {
            candidate_routes.stats_mut(route_position).record_skipped();
            candidate_dayparts
                .stats_mut(daypart_position)
                .record_skipped();
            continue;
        };
        let candidate = reconcile_forecast_coherence(
            CoherentCandidate(candidate),
            target.demand_shock.total_capacity,
        )
        .0;
        add_estimate_sample(
            candidate_routes.stats_mut(route_position),
            candidate_dayparts.stats_mut(daypart_position),
            target,
            &candidate,
            true,
        )
        .map_err(BacktestSweepError::Report)?;
    }
    let baseline = report_set(&baseline_routes, &baseline_dayparts, options.year)
        .map_err(BacktestSweepError::Report)?;
    // baseline-only mode leaves both unused digest contexts unfinalized like the source
    if !options.compare_demand_shock {
        return Ok(BacktestSweepResult::Baseline(Box::new(baseline)));
    }
    let candidate = report_set(&candidate_routes, &candidate_dayparts, options.year)
        .map_err(BacktestSweepError::Report)?;
    let baseline_digests = baseline_streams
        .finish()
        .map_err(BacktestSweepError::BaselineStreams)?;
    let candidate_digests = candidate_streams
        .finish()
        .map_err(BacktestSweepError::CandidateStreams)?;
    build_backtest_comparison(
        options.comparison_slice,
        baseline,
        candidate,
        baseline_digests,
        candidate_digests,
    )
    .map(|comparison| BacktestSweepResult::Paired(Box::new(comparison)))
    .map_err(BacktestSweepError::Comparison)
}

#[cfg(test)]
#[path = "forecast_backtest_sweep_tests.rs"]
mod tests;
