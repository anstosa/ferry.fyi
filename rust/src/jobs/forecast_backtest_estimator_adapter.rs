//! bind the direct backtest sweep to the actual raw historical estimator

use std::{
    borrow::Cow,
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

use super::{
    forecast_backtest_history::{BacktestCrossing, get_backtest_pair_key},
    forecast_backtest_sweep::{
        BacktestSweepEstimateError, BacktestSweepEstimateRequest, BacktestSweepEstimator,
    },
    forecast_demand_shock_adjustment::DemandShockAdjustmentHistory,
    forecast_demand_shock_cohorts::DemandShockCohortCalendarPort,
    forecast_demand_shock_history::{
        DemandShockCrossing, DemandShockHistoryError, DemandShockHistoryIndex,
        DemandShockPacificProjection, DemandShockPacificServiceCalendar, DemandShockRouteId,
        create_demand_shock_history_index,
    },
    forecast_demand_shock_signal::ForecastDemandShockPow2Port,
    forecast_historical_candidate_composition::ForecastHistoricalCandidateCompositionError,
    forecast_historical_candidates::{ForecastLocalCalendarProjection, ForecastLocalDate},
    forecast_historical_estimator_held::{
        ForecastHistoricalDeferredFactorError, ForecastHistoricalEstimatorDemandShock,
        ForecastHistoricalEstimatorHeldError,
    },
    forecast_historical_factors::{
        ForecastHistoricalDepartureTime, ForecastHistoricalRecordSummaryError,
    },
    forecast_historical_raw_estimate::{
        ForecastHistoricalRawEstimateError, ForecastHistoricalRawEstimateExplicit,
        ForecastHistoricalRawEstimateInput, ForecastHistoricalRawEstimateMode,
        ForecastHistoricalRawEstimateProfile, ForecastHistoricalRawWeightProjection,
        estimate_historical_raw,
    },
    forecast_historical_raw_estimator_input::{
        ForecastHistoricalExplicitRawRoute, ForecastHistoricalRawDepartureTimeMismatch,
        ForecastHistoricalRawOccurrence, ForecastHistoricalRawTargetProfilePort,
    },
    forecast_historical_sample_preparation::{
        ForecastHistoricalComparableObservation, ForecastHistoricalComparableOccurrence,
        ForecastHistoricalComparableOccurrenceError, ForecastHistoricalCrossing,
        ForecastHistoricalDirectCrossing, ForecastHistoricalRawCapacities,
        ForecastHistoricalSamplePreparationError,
    },
    forecast_local_calendar::{ForecastLocalCalendarAuthority, ForecastServerLocalZone},
    forecast_pacific_calendar::ForecastPacificCalendar,
    forecast_worker_input::ForecastWorkerRawRouteId,
};

/// Own one contiguous direction in canonical first-seen direction order.
pub struct ForecastBacktestDirectionRows {
    pair: String,
    rows: Vec<DemandShockCrossing>,
}

impl ForecastBacktestDirectionRows {
    /// Borrow the exact JavaScript-interpolated direction label.
    pub fn pair(&self) -> &str {
        &self.pair
    }

    /// Borrow stable chronological rows used to build the reusable index.
    pub fn rows(&self) -> &[DemandShockCrossing] {
        &self.rows
    }
}

/// Own one reusable index while borrowing its independently held contiguous rows.
pub struct ForecastBacktestDirectionIndex<'rows, I> {
    index: DemandShockHistoryIndex<'rows, I>,
    pair: &'rows str,
}

/// Group the distinct accepted local and Pacific calendar authorities.
pub struct ForecastBacktestCalendars<L, P> {
    local: L,
    pacific: P,
}

impl<L, P> ForecastBacktestCalendars<L, P> {
    /// Compose explicit local and Pacific authorities without host-zone discovery.
    pub const fn new(local: L, pacific: P) -> Self {
        Self { local, pacific }
    }
}

impl ForecastBacktestCalendars<ForecastLocalCalendarAuthority, ForecastPacificCalendar> {
    /// Construct the reviewed America/Los_Angeles authorities used by the source script.
    pub const fn reviewed_pacific() -> Self {
        Self::new(
            ForecastLocalCalendarAuthority::new(
                ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif,
            ),
            ForecastPacificCalendar::new(),
        )
    }
}

impl<L: ForecastLocalCalendarProjection, P> ForecastLocalCalendarProjection
    for ForecastBacktestCalendars<L, P>
{
    type Error = L::Error;
    type Identity = L::Identity;

    /// Return the exact local-zone projection identity.
    fn identity(&self) -> Self::Identity {
        self.local.identity()
    }

    /// Forward local fields without consulting the Pacific cohort owner.
    fn project_local_millis(
        &mut self,
        epoch_millis: f64,
    ) -> Result<Option<super::forecast_historical_candidates::ForecastLocalCalendar>, Self::Error>
    {
        self.local.project_local_millis(epoch_millis)
    }

    /// Forward local calendar-day shifts to the same local-zone authority.
    fn shift_local_days(
        &mut self,
        epoch_millis: f64,
        days: i8,
    ) -> Result<Option<super::forecast_historical_candidates::ForecastLocalCalendar>, Self::Error>
    {
        self.local.shift_local_days(epoch_millis, days)
    }
}

impl<L, P: DemandShockPacificProjection> DemandShockPacificProjection
    for ForecastBacktestCalendars<L, P>
{
    type Error = P::Error;
    type Identity = P::Identity;

    /// Return the exact Pacific projection identity.
    fn identity(&self) -> Self::Identity {
        self.pacific.identity()
    }

    /// Forward service-calendar projection to the Pacific owner.
    fn project_pacific_service_calendar(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error> {
        self.pacific.project_pacific_service_calendar(epoch_seconds)
    }
}

impl<L, P: DemandShockCohortCalendarPort> DemandShockCohortCalendarPort
    for ForecastBacktestCalendars<L, P>
{
    /// Forward cohort window observation to the Pacific owner.
    fn observe_cohort_calendar(
        &mut self,
        as_of: f64,
    ) -> Result<
        super::forecast_demand_shock_cohorts::DemandShockCohortCalendarObservation,
        Self::Error,
    > {
        self.pacific.observe_cohort_calendar(as_of)
    }
}

/// Preserve first-seen directions and stable chronological rows before target work.
pub fn prepare_backtest_direction_rows(
    history: &[BacktestCrossing],
    compare_demand_shock: bool,
) -> Vec<ForecastBacktestDirectionRows> {
    // baseline-only execution performs no candidate direction preparation
    if !compare_demand_shock {
        return Vec::new();
    }
    let mut positions = BTreeMap::<String, usize>::new();
    let mut directions = Vec::<ForecastBacktestDirectionRows>::new();
    // append each source occurrence to its first-seen direction owner
    for row in history {
        let pair = get_backtest_pair_key(row);
        let position = match positions.get(&pair) {
            Some(position) => *position,
            None => {
                let position = directions.len();
                positions.insert(pair.clone(), position);
                directions.push(ForecastBacktestDirectionRows {
                    pair,
                    rows: Vec::new(),
                });
                position
            }
        };
        directions[position].rows.push(row.demand_shock.clone());
    }
    // match the sweep index's stable chronological direction ordering
    for direction in &mut directions {
        direction.rows.sort_by(|left, right| {
            left.departure_time
                .partial_cmp(&right.departure_time)
                .unwrap_or(Ordering::Equal)
        });
    }
    directions
}

/// Build each actual demand-shock index once over independently owned contiguous rows.
pub fn prepare_backtest_direction_indexes<'rows, P>(
    directions: &'rows [ForecastBacktestDirectionRows],
    projection: &mut P,
) -> Result<
    Vec<ForecastBacktestDirectionIndex<'rows, P::Identity>>,
    DemandShockHistoryError<P::Error>,
>
where
    P: DemandShockPacificProjection,
{
    directions
        .iter()
        .map(|direction| {
            create_demand_shock_history_index(direction.rows(), projection).map(|index| {
                ForecastBacktestDirectionIndex {
                    index,
                    pair: direction.pair(),
                }
            })
        })
        .collect()
}

/// Refuse a direct row that cannot enter the exact raw estimator representation.
#[derive(Clone, Debug, PartialEq)]
pub enum ForecastBacktestOccurrenceError {
    Comparable(ForecastHistoricalComparableOccurrenceError),
    DepartureTime,
    DepartureTimeMismatch(ForecastHistoricalRawDepartureTimeMismatch),
}

/// Preserve every non-audit adapter failure at its owning source boundary.
#[derive(Debug, PartialEq)]
pub enum ForecastBacktestEstimatorAdapterError<P, L, C, Q> {
    MissingPreparedDirection {
        pair: String,
    },
    PreparedDirectionMismatch {
        pair: String,
    },
    Occurrence {
        candidate_index: usize,
        source: ForecastBacktestOccurrenceError,
    },
    Prelude(
        super::forecast_historical_raw_estimator_input::ForecastHistoricalRawEstimatorInputError<
            P,
            L,
        >,
    ),
    WeightProjection(ForecastHistoricalSamplePreparationError<Q>),
    Composition(
        ForecastHistoricalCandidateCompositionError<
            C,
            ForecastHistoricalDeferredFactorError<ForecastHistoricalRecordSummaryError>,
        >,
    ),
    ImplicitTargetMissing,
}

/// Hold only caller-owned contexts required by the actual raw estimator.
pub struct ForecastBacktestEstimatorAdapter<'context, 'rows, H, C, W, I> {
    calendar: &'context mut C,
    directions: &'context [ForecastBacktestDirectionIndex<'rows, I>],
    held: &'context mut H,
    holidays: &'context BTreeSet<ForecastLocalDate>,
    pow2: &'context mut W,
}

impl<'context, 'rows, H, C, W, I> ForecastBacktestEstimatorAdapter<'context, 'rows, H, C, W, I> {
    /// Borrow independently owned rows, indexes, calendar, and estimator effect ports.
    pub const fn new(
        directions: &'context [ForecastBacktestDirectionIndex<'rows, I>],
        holidays: &'context BTreeSet<ForecastLocalDate>,
        held: &'context mut H,
        calendar: &'context mut C,
        pow2: &'context mut W,
    ) -> Self {
        Self {
            calendar,
            directions,
            held,
            holidays,
            pow2,
        }
    }

    /// Resolve one exact prebuilt index without rebuilding it inside the target loop.
    fn direction(
        &self,
        pair: &str,
        rows: &[&BacktestCrossing],
    ) -> Result<&'context DemandShockHistoryIndex<'rows, I>, ForecastBacktestDirectionError> {
        let Some(prepared) = self
            .directions
            .iter()
            .find(|prepared| prepared.pair == pair)
        else {
            return Err(ForecastBacktestDirectionError::Missing);
        };
        let mut seen = vec![false; rows.len()];
        // bind every prepared row exactly once to its source occurrence position
        for indexed in prepared.index.rows() {
            let source_index = indexed.source_index();
            let Some(source) = rows.get(source_index) else {
                return Err(ForecastBacktestDirectionError::Mismatch);
            };
            // duplicate positions or substituted rows reject the complete index
            if std::mem::replace(&mut seen[source_index], true)
                || indexed.crossing() != &source.demand_shock
            {
                return Err(ForecastBacktestDirectionError::Mismatch);
            }
        }
        if prepared.index.len() != rows.len() || seen.iter().any(|observed| !observed) {
            return Err(ForecastBacktestDirectionError::Mismatch);
        }
        Ok(&prepared.index)
    }
}

/// Keep missing and substituted caller-owned direction evidence distinct.
enum ForecastBacktestDirectionError {
    Missing,
    Mismatch,
}

impl<'context, 'rows, 'profile, H, C, W, I> BacktestSweepEstimator
    for ForecastBacktestEstimatorAdapter<'context, 'rows, H, C, W, I>
where
    H: ForecastHistoricalRawTargetProfilePort<
            Profile = ForecastHistoricalRawEstimateProfile<'profile>,
        > + ForecastHistoricalRawWeightProjection,
    C: ForecastLocalCalendarProjection
        + DemandShockCohortCalendarPort<Identity = I>
        + DemandShockPacificProjection<Identity = I>,
    W: ForecastDemandShockPow2Port,
    I: Eq,
{
    type DirectionHistory = &'context DemandShockHistoryIndex<'rows, I>;
    type Error = ForecastBacktestEstimatorAdapterError<
        <H as ForecastHistoricalRawTargetProfilePort>::Error,
        <C as ForecastLocalCalendarProjection>::Error,
        <C as DemandShockPacificProjection>::Error,
        <H as ForecastHistoricalRawWeightProjection>::Error,
    >;

    /// Return the exact external reusable index after source-row provenance validation.
    fn prepare_direction_history(
        &mut self,
        pair: &str,
        rows: &[&BacktestCrossing],
    ) -> Result<Self::DirectionHistory, Self::Error> {
        self.direction(pair, rows).map_err(|error| match error {
            ForecastBacktestDirectionError::Missing => {
                ForecastBacktestEstimatorAdapterError::MissingPreparedDirection {
                    pair: pair.to_owned(),
                }
            }
            ForecastBacktestDirectionError::Mismatch => {
                ForecastBacktestEstimatorAdapterError::PreparedDirectionMismatch {
                    pair: pair.to_owned(),
                }
            }
        })
    }

    /// Execute the accepted raw estimator and separate its audit failure from estimator failures.
    fn estimate<S: super::forecast_historical_estimator_held::ForecastHistoricalAuditSink>(
        &mut self,
        request: BacktestSweepEstimateRequest<'_, Self::DirectionHistory>,
        audit: &mut S,
    ) -> Result<
        Option<
            super::forecast_historical_candidate_composition::ForecastHistoricalCandidateEstimate,
        >,
        BacktestSweepEstimateError<Self::Error, S::Error>,
    > {
        let occurrences = request
            .comparable_candidates
            .iter()
            .enumerate()
            .map(|(candidate_index, row)| {
                raw_occurrence(row).map_err(|source| {
                    BacktestSweepEstimateError::Estimator(
                        ForecastBacktestEstimatorAdapterError::Occurrence {
                            candidate_index,
                            source,
                        },
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let arrival_id = route_text(&request.target.demand_shock.arrival_id);
        let departure_id = route_text(&request.target.demand_shock.departure_id);
        let demand_shock =
            request
                .demand_shock
                .map(|demand_shock| ForecastHistoricalEstimatorDemandShock {
                    as_of: request.as_of.epoch_seconds(),
                    baseline_full_probability: demand_shock.baseline_full_probability,
                    history: DemandShockAdjustmentHistory::Indexed(*demand_shock.history),
                });
        let result = estimate_historical_raw(
            ForecastHistoricalRawEstimateInput {
                mode: ForecastHistoricalRawEstimateMode::ExplicitRawRoute {
                    controls: ForecastHistoricalRawEstimateExplicit {
                        arrival_id: arrival_id.as_ref(),
                        audit: true,
                        demand_shock,
                        departure_id: departure_id.as_ref(),
                        persisted_full_bias: request.persisted_full_bias,
                        record_summary: None,
                    },
                    route: ForecastHistoricalExplicitRawRoute {
                        arrival_id: route_ref(&request.target.demand_shock.arrival_id),
                        departure_id: route_ref(&request.target.demand_shock.departure_id),
                    },
                },
                now_epoch_seconds: request.as_of.epoch_seconds(),
                occurrences,
                target_departure_time: request.target.demand_shock.departure_time,
                target_total_capacity: request.target.demand_shock.total_capacity,
            },
            self.holidays,
            self.held,
            self.calendar,
            self.pow2,
            audit,
        );
        map_raw_result(result)
    }
}

/// Preserve JavaScript route interpolation without coercing numeric-looking text.
fn route_text(route: &DemandShockRouteId) -> Cow<'_, str> {
    match route {
        DemandShockRouteId::Text(value) => Cow::Borrowed(value),
        DemandShockRouteId::Int4(value) => Cow::Owned(value.to_string()),
    }
}

/// Preserve the original runtime route-ID shape for estimator audit bytes.
fn raw_route(route: &DemandShockRouteId) -> ForecastWorkerRawRouteId {
    match route {
        DemandShockRouteId::Text(value) => ForecastWorkerRawRouteId::Text(value.clone()),
        DemandShockRouteId::Int4(value) => ForecastWorkerRawRouteId::Int4(*value),
    }
}

/// Borrow the target runtime route shape without converting numeric-looking text.
fn route_ref(
    route: &DemandShockRouteId,
) -> super::forecast_worker_input::ForecastWorkerRouteIdRef<'_> {
    match route {
        DemandShockRouteId::Text(value) => {
            super::forecast_worker_input::ForecastWorkerRouteIdRef::Text(value)
        }
        DemandShockRouteId::Int4(value) => {
            super::forecast_worker_input::ForecastWorkerRouteIdRef::Int4(*value)
        }
    }
}

/// Seal one reduced backtest row as an exact raw estimator occurrence.
fn raw_occurrence(
    row: &BacktestCrossing,
) -> Result<ForecastHistoricalRawOccurrence<'_>, ForecastBacktestOccurrenceError> {
    let crossing = ForecastHistoricalCrossing::direct(ForecastHistoricalDirectCrossing {
        arrival_id: route_text(&row.demand_shock.arrival_id),
        departure_id: route_text(&row.demand_shock.departure_id),
        departure_time: row.demand_shock.departure_time,
        drive_up_capacity: row.demand_shock.drive_up_capacity,
        has_reservations: row.has_reservations,
        is_cancelled: row.demand_shock.is_cancelled,
        reservable_capacity: row.demand_shock.reservable_capacity,
        total_capacity: row.demand_shock.total_capacity,
    });
    let comparable = ForecastHistoricalComparableOccurrence::from_historical_crossing(
        crossing,
        ForecastHistoricalComparableObservation {
            arrival_id: raw_route(&row.demand_shock.arrival_id),
            audit_id: row.id.clone(),
            capacities: ForecastHistoricalRawCapacities {
                drive_up_capacity: Some(row.demand_shock.drive_up_capacity),
                reservable_capacity: row.demand_shock.reservable_capacity,
                total_capacity: Some(row.demand_shock.total_capacity),
            },
            departure_id: raw_route(&row.demand_shock.departure_id),
        },
    )
    .map_err(ForecastBacktestOccurrenceError::Comparable)?;
    let departure_time = checked_departure_time(row.demand_shock.departure_time)
        .ok_or(ForecastBacktestOccurrenceError::DepartureTime)?;
    ForecastHistoricalRawOccurrence::new(comparable, departure_time)
        .map_err(ForecastBacktestOccurrenceError::DepartureTimeMismatch)
}

/// Admit only exact JavaScript-safe integer epoch seconds used by the raw database boundary.
fn checked_departure_time(value: f64) -> Option<ForecastHistoricalDepartureTime> {
    // reject fractional and nonfinite numbers before the saturating float-to-int cast
    if !value.is_finite() || value.fract() != 0.0 {
        return None;
    }
    let integer = value as i64;
    let departure_time = ForecastHistoricalDepartureTime::new(integer)?;
    (integer as f64)
        .to_bits()
        .eq(&value.to_bits())
        .then_some(departure_time)
}

/// Name the actual raw estimator result before separating its audit error.
type ForecastBacktestRawResult<P, L, C, A, Q> = Result<
    Option<super::forecast_historical_candidate_composition::ForecastHistoricalCandidateEstimate>,
    ForecastHistoricalRawEstimateError<
        P,
        L,
        C,
        A,
        ForecastHistoricalDeferredFactorError<ForecastHistoricalRecordSummaryError>,
        Q,
    >,
>;

/// Name the sweep-facing result after retaining adapter and audit ownership.
type ForecastBacktestMappedResult<P, L, C, A, Q> = Result<
    Option<super::forecast_historical_candidate_composition::ForecastHistoricalCandidateEstimate>,
    BacktestSweepEstimateError<ForecastBacktestEstimatorAdapterError<P, L, C, Q>, A>,
>;

/// Separate the generic audit error while preserving every actual raw-estimator failure.
fn map_raw_result<P, L, C, A, Q>(
    result: ForecastBacktestRawResult<P, L, C, A, Q>,
) -> ForecastBacktestMappedResult<P, L, C, A, Q> {
    result.map_err(|error| match error {
        ForecastHistoricalRawEstimateError::Prelude(source) => {
            BacktestSweepEstimateError::Estimator(ForecastBacktestEstimatorAdapterError::Prelude(
                source,
            ))
        }
        ForecastHistoricalRawEstimateError::Estimate(
            ForecastHistoricalEstimatorHeldError::WeightProjection(source),
        ) => BacktestSweepEstimateError::Estimator(
            ForecastBacktestEstimatorAdapterError::WeightProjection(source),
        ),
        ForecastHistoricalRawEstimateError::Estimate(
            ForecastHistoricalEstimatorHeldError::Audit(source),
        ) => BacktestSweepEstimateError::Audit(source),
        ForecastHistoricalRawEstimateError::Estimate(
            ForecastHistoricalEstimatorHeldError::Composition(source),
        ) => BacktestSweepEstimateError::Estimator(
            ForecastBacktestEstimatorAdapterError::Composition(source),
        ),
        ForecastHistoricalRawEstimateError::ImplicitTargetMissing => {
            BacktestSweepEstimateError::Estimator(
                ForecastBacktestEstimatorAdapterError::ImplicitTargetMissing,
            )
        }
    })
}

#[cfg(test)]
#[path = "forecast_backtest_estimator_adapter_tests.rs"]
mod tests;
