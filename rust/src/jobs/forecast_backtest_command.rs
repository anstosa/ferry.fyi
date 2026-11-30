//! compose source direct-backtest reads, actual sweep and command completion over held effects

use std::{collections::BTreeSet, future::Future};

use super::{
    forecast_backtest_cli::{
        BacktestCalibrationRead, BacktestCliError, BacktestCliOptions, BacktestCliPlan,
        BacktestCrossingRead, BacktestDemandEventRead, BacktestReadPlan, build_backtest_read_plan,
        plan_backtest_cli,
    },
    forecast_backtest_cli_calendar::{
        BacktestCliPacificCalendarError, BacktestCliPacificDateRange, BacktestCliPacificInstant,
        ReviewedBacktestCliCalendar,
    },
    forecast_backtest_comparison::BacktestComparisonSlice,
    forecast_backtest_completion::{
        BacktestCalibrationPersistence, BacktestCompletionEffects, BacktestCompletionError,
        BacktestCompletionOptions, complete_backtest,
    },
    forecast_backtest_estimator_adapter::{
        ForecastBacktestCalendars, ForecastBacktestEstimatorAdapter,
        ForecastBacktestEstimatorAdapterError, prepare_backtest_direction_indexes,
        prepare_backtest_direction_rows,
    },
    forecast_backtest_history::BacktestCrossing,
    forecast_backtest_invocation_streams::{
        BacktestInvocationSha256, BacktestInvocationStreams, BacktestSha256Stream,
    },
    forecast_backtest_source_profile::{
        ForecastBacktestSourceProfile, ForecastBacktestSourceProfileError,
        ForecastBacktestSourceRoute, ForecastBacktestTerminalLocation,
    },
    forecast_backtest_sweep::{
        BacktestSweepCalibration, BacktestSweepError, BacktestSweepEstimator, BacktestSweepInput,
        BacktestSweepOptions, BacktestSweepResult, run_backtest_sweep,
    },
    forecast_demand_shock_history::{DemandShockHistoryError, DemandShockRouteId},
    forecast_historical_candidates::ForecastLocalDate,
    forecast_local_calendar::{ForecastCalendarEvidenceError, ForecastServerLocalZone},
    forecast_pacific_calendar::ForecastPacificCalendarError,
    forecast_schedule_read_prepare::ForecastCalibrationDaypart,
    forecast_source_demand_calendar::DemandCalendarEvent,
    forecast_v8_pow2::ForecastV8Pow2,
};

/// retain one observed calibration in the actual database result order
#[derive(Clone, Debug, PartialEq)]
pub struct BacktestLoadedCalibration {
    pub arrival_id: String,
    pub daypart: ForecastCalibrationDaypart,
    pub departure_id: String,
    pub full_bias: f64,
}

/// preserve all five read results and their independently owned raw provider context
pub struct BacktestLoadedData<H, D> {
    pub targets: Vec<BacktestCrossing>,
    pub history: Vec<BacktestCrossing>,
    pub holidays: H,
    pub demand_events: D,
    pub calibrations: Vec<BacktestLoadedCalibration>,
}

/// keep every started read handle until the source Promise.all settlement
pub struct BacktestPendingReads<C, H, D, K> {
    pub targets: C,
    pub history: C,
    pub holidays: H,
    pub demand_events: D,
    pub calibrations: Option<K>,
}

/// hold database readiness and independent read ownership outside pure source math
pub trait BacktestReadEffects {
    type Error;
    type CrossingHandle;
    type HolidayHandle;
    type DemandHandle;
    type CalibrationHandle;
    type Holidays;
    type DemandEvents;

    /// await the existing database init result before any query starts
    fn database_ready(&mut self) -> impl Future<Output = Result<(), Self::Error>>;

    /// start one raw confirmed-crossing query using the canonical read shape
    fn start_crossings(&mut self, request: &BacktestCrossingRead) -> Self::CrossingHandle;

    /// start the source holiday map reads for the complete reviewed year set
    fn start_holidays(&mut self, years: &[i32]) -> Self::HolidayHandle;

    /// start the independent demand-event range read
    fn start_demand_events(&mut self, request: &BacktestDemandEventRead) -> Self::DemandHandle;

    /// start calibration read only when the direct script requested it
    fn start_calibrations(&mut self, request: &BacktestCalibrationRead) -> Self::CalibrationHandle;

    /// preserve first visible rejection and sibling custody until all started handlers retire
    fn settle_reads(
        &mut self,
        pending: BacktestPendingReads<
            Self::CrossingHandle,
            Self::HolidayHandle,
            Self::DemandHandle,
            Self::CalibrationHandle,
        >,
    ) -> impl Future<Output = Result<BacktestLoadedData<Self::Holidays, Self::DemandEvents>, Self::Error>>;
}

/// distinguish pre-query DB readiness from concurrent source read failures
#[derive(Debug, PartialEq)]
pub enum BacktestReadError<E> {
    DatabaseReady(E),
    Reads(E),
    UnexpectedCalibrationRows,
}

/// await DB readiness, launch every requested read in order, then settle them as one bundle
pub async fn load_backtest_data<P: BacktestReadEffects>(
    plan: &BacktestReadPlan,
    effects: &mut P,
) -> Result<BacktestLoadedData<P::Holidays, P::DemandEvents>, BacktestReadError<P::Error>> {
    effects
        .database_ready()
        .await
        .map_err(BacktestReadError::DatabaseReady)?;
    settle_backtest_data(plan, effects).await
}

/// start the required read set after the existing database initialization settles
async fn settle_backtest_data<P: BacktestReadEffects>(
    plan: &BacktestReadPlan,
    effects: &mut P,
) -> Result<BacktestLoadedData<P::Holidays, P::DemandEvents>, BacktestReadError<P::Error>> {
    let targets = effects.start_crossings(&plan.targets);
    let history = effects.start_crossings(&plan.history);
    let holidays = effects.start_holidays(&plan.holiday_years);
    let demand_events = effects.start_demand_events(&plan.demand_events);
    let calibrations = plan
        .calibrations
        .as_ref()
        .map(|request| effects.start_calibrations(request));
    let loaded = effects
        .settle_reads(BacktestPendingReads {
            targets,
            history,
            holidays,
            demand_events,
            calibrations,
        })
        .await
        .map_err(BacktestReadError::Reads)?;
    // disabled calibration mode resolves to the source's exact empty list
    if plan.calibrations.is_none() && !loaded.calibrations.is_empty() {
        return Err(BacktestReadError::UnexpectedCalibrationRows);
    }
    Ok(loaded)
}

/// retain parsed direct CLI controls alongside all actual source read results
pub struct BacktestPreparedCommand<H, D> {
    pub options: BacktestCliOptions<BacktestCliPacificInstant>,
    pub dates: BacktestCliPacificDateRange,
    pub loaded: BacktestLoadedData<H, D>,
}

/// stop after help or return the immutable effect inputs for estimator construction
pub enum BacktestCommandStart<H, D> {
    Help,
    Loaded(Box<BacktestPreparedCommand<H, D>>),
}

/// distinguish early CLI, calendar, help output and database read failures
#[derive(Debug)]
pub enum BacktestCommandStartError<E, O> {
    Cli(BacktestCliError<BacktestCliPacificCalendarError>),
    Calendar(BacktestCliPacificCalendarError),
    HelpOutput(O),
    Read(BacktestReadError<E>),
}

/// execute the actual help/parse/read setup without selecting any physical provider
pub async fn start_backtest_command<P>(
    args: &[String],
    calendar: &mut ReviewedBacktestCliCalendar,
    effects: &mut P,
) -> Result<
    BacktestCommandStart<P::Holidays, P::DemandEvents>,
    BacktestCommandStartError<
        <P as BacktestReadEffects>::Error,
        <P as BacktestCalibrationPersistence>::Error,
    >,
>
where
    P: BacktestReadEffects + BacktestCompletionEffects,
{
    let plan = plan_backtest_cli(args, calendar).map_err(BacktestCommandStartError::Cli)?;
    // help is terminal before DB readiness or any query and preserves console newline
    let options = match plan {
        BacktestCliPlan::Help(help) => {
            let mut bytes = help.as_bytes().to_vec();
            bytes.push(b'\n');
            effects
                .emit_summary(&bytes)
                .map_err(BacktestCommandStartError::HelpOutput)?;
            return Ok(BacktestCommandStart::Help);
        }
        BacktestCliPlan::Run(options) => options,
    };
    effects.database_ready().await.map_err(|source| {
        BacktestCommandStartError::Read(BacktestReadError::DatabaseReady(source))
    })?;
    let read_plan =
        build_backtest_read_plan(&options, calendar).map_err(BacktestCommandStartError::Cli)?;
    let loaded = settle_backtest_data(&read_plan, effects)
        .await
        .map_err(BacktestCommandStartError::Read)?;
    let dates = calendar
        .completion_date_range(&options)
        .map_err(BacktestCommandStartError::Calendar)?;
    Ok(BacktestCommandStart::Loaded(Box::new(
        BacktestPreparedCommand {
            options,
            dates,
            loaded,
        },
    )))
}

/// bind the canonical CLI options, date projection and loaded row set for the sweep
pub struct BacktestLoadedCommand<'a, I, H, D> {
    pub options: &'a BacktestCliOptions<I>,
    pub dates: &'a BacktestCliPacificDateRange,
    pub loaded: &'a BacktestLoadedData<H, D>,
}

/// retain six independently initialized source digest contexts
pub struct BacktestCommandStreams<S> {
    pub baseline: BacktestInvocationStreams<S>,
    pub candidate: BacktestInvocationStreams<S>,
}

/// distinguish sweep failures from later persistence, output and assertion failures
#[derive(Debug)]
pub enum BacktestLoadedCommandError<E, H, S, C> {
    Sweep(BacktestSweepError<E, H, S>),
    Completion(BacktestCompletionError<C>),
}

/// compose the real sweep and completion once the held estimator owns its raw read context
pub async fn execute_loaded_backtest<I, R, D, E, H, S, C>(
    command: BacktestLoadedCommand<'_, I, R, D>,
    estimator: &mut E,
    hasher: &mut H,
    streams: BacktestCommandStreams<S>,
    completion: &mut C,
) -> Result<BacktestSweepResult, BacktestLoadedCommandError<E::Error, H::Error, S::Error, C::Error>>
where
    E: BacktestSweepEstimator,
    H: BacktestInvocationSha256,
    S: BacktestSha256Stream,
    C: BacktestCompletionEffects,
{
    let options = command.options;
    let dates = command.dates;
    let loaded = command.loaded;
    // derive the same pair key once per persisted calibration in returned order
    let pairs: Vec<String> = loaded
        .calibrations
        .iter()
        .map(|row| format!("{}-{}", row.departure_id, row.arrival_id))
        .collect();
    let calibrations: Vec<_> = loaded
        .calibrations
        .iter()
        .zip(&pairs)
        .map(|(row, pair)| BacktestSweepCalibration {
            pair,
            daypart: row.daypart,
            full_bias: row.full_bias,
        })
        .collect();
    let result = run_backtest_sweep(
        BacktestSweepInput {
            calibrations: &calibrations,
            history: &loaded.history,
            targets: &loaded.targets,
            options: BacktestSweepOptions {
                compare_demand_shock: options.compare_demand_shock,
                comparison_slice: BacktestComparisonSlice {
                    pair: options.pair.as_deref(),
                    from_iso_date: &dates.from_iso_date,
                    to_inclusive_iso_date: &dates.to_inclusive_iso_date,
                },
                lead_minutes: options.lead_minutes,
                max_candidates: options.max_candidates,
                year: dates.year,
            },
        },
        estimator,
        hasher,
        streams.baseline,
        streams.candidate,
    )
    .map_err(BacktestLoadedCommandError::Sweep)?;
    complete_backtest(
        &result,
        BacktestCompletionOptions {
            from_iso_date: &dates.from_iso_date,
            to_inclusive_iso_date: &dates.to_inclusive_iso_date,
            persist_calibration: options.persist_calibration,
            json: options.json,
            assert_thresholds: options.assert_thresholds,
        },
        completion,
    )
    .await
    .map_err(BacktestLoadedCommandError::Completion)?;
    Ok(result)
}

/// bind the actual source holiday and demand-event rows read by the direct script
pub type ReviewedBacktestData =
    BacktestLoadedData<BTreeSet<ForecastLocalDate>, Vec<DemandCalendarEvent>>;
pub type ReviewedBacktestPreparedCommand =
    BacktestPreparedCommand<BTreeSet<ForecastLocalDate>, Vec<DemandCalendarEvent>>;
pub type ReviewedBacktestEstimatorError = ForecastBacktestEstimatorAdapterError<
    ForecastBacktestSourceProfileError,
    ForecastCalendarEvidenceError,
    ForecastPacificCalendarError,
    ForecastBacktestSourceProfileError,
>;

/// preserve direct estimator context and held crypto failure boundaries
#[derive(Debug)]
pub enum ReviewedBacktestExecutionError<H, S, C> {
    UnreviewedServerLocalZone,
    Direction(DemandShockHistoryError<ForecastPacificCalendarError>),
    HashInitialization(H),
    Execution(BacktestLoadedCommandError<ReviewedBacktestEstimatorError, H, S, C>),
}

/// provide independently initialized SHA contexts only after the source reads settle
pub trait BacktestCommandHashFactory: BacktestInvocationSha256 {
    type Stream: BacktestSha256Stream;

    /// create one independent streaming hash context with the admitted crypto owner
    fn create_sha256_stream(&mut self) -> Result<Self::Stream, Self::Error>;
}

/// create the six canonical independent hash contexts in source order
fn create_command_streams<H: BacktestCommandHashFactory>(
    hasher: &mut H,
) -> Result<BacktestCommandStreams<H::Stream>, H::Error> {
    let baseline_comparable = hasher.create_sha256_stream()?;
    let candidate_comparable = hasher.create_sha256_stream()?;
    let baseline_as_of = hasher.create_sha256_stream()?;
    let candidate_as_of = hasher.create_sha256_stream()?;
    let baseline_capacity = hasher.create_sha256_stream()?;
    let candidate_capacity = hasher.create_sha256_stream()?;
    Ok(BacktestCommandStreams {
        baseline: BacktestInvocationStreams::new(
            baseline_comparable,
            baseline_as_of,
            baseline_capacity,
        ),
        candidate: BacktestInvocationStreams::new(
            candidate_comparable,
            candidate_as_of,
            candidate_capacity,
        ),
    })
}

/// convert only the raw route ID shapes admitted by the actual backtest read
fn canonical_route_id(id: &DemandShockRouteId) -> String {
    match id {
        DemandShockRouteId::Text(value) => value.clone(),
        DemandShockRouteId::Int4(value) => value.to_string(),
    }
}

/// bind explicit reviewed server-zone and terminal-cache evidence to one direct command
pub struct ReviewedBacktestContext<'a, H> {
    pub server_local_zone: ForecastServerLocalZone,
    pub terminals: &'a [ForecastBacktestTerminalLocation<'a>],
    pub hashes: &'a mut H,
}

/// execute actual historical selection and weighting over the exact loaded read bundle
pub async fn execute_reviewed_backtest<H, C>(
    prepared: &ReviewedBacktestPreparedCommand,
    context: ReviewedBacktestContext<'_, H>,
    completion: &mut C,
) -> Result<
    BacktestSweepResult,
    ReviewedBacktestExecutionError<H::Error, <H::Stream as BacktestSha256Stream>::Error, C::Error>,
>
where
    H: BacktestCommandHashFactory,
    C: BacktestCompletionEffects,
{
    // the canonical direct runner's target is Pacific and reviewed deployment TZ matches it
    // mixed-zone direct selection is not admitted until its distinct target/crossing projection is proven
    if context.server_local_zone != ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif {
        return Err(ReviewedBacktestExecutionError::UnreviewedServerLocalZone);
    }
    let loaded = &prepared.loaded;
    let pairs: BTreeSet<_> = loaded
        .targets
        .iter()
        .map(|row| {
            (
                canonical_route_id(&row.demand_shock.arrival_id),
                canonical_route_id(&row.demand_shock.departure_id),
            )
        })
        .collect();
    let routes: Vec<_> = pairs
        .iter()
        .map(|(arrival_id, departure_id)| ForecastBacktestSourceRoute {
            arrival_id,
            departure_id,
        })
        .collect();
    let mut held = ForecastBacktestSourceProfile::new(
        context.server_local_zone,
        &loaded.holidays,
        &loaded.demand_events,
        &routes,
        context.terminals,
    );
    let mut calendars = ForecastBacktestCalendars::reviewed_pacific();
    let direction_rows =
        prepare_backtest_direction_rows(&loaded.history, prepared.options.compare_demand_shock);
    let directions = prepare_backtest_direction_indexes(&direction_rows, &mut calendars)
        .map_err(ReviewedBacktestExecutionError::Direction)?;
    let mut pow2 = ForecastV8Pow2;
    let mut estimator = ForecastBacktestEstimatorAdapter::new(
        &directions,
        &loaded.holidays,
        &mut held,
        &mut calendars,
        &mut pow2,
    );
    let streams = create_command_streams(context.hashes)
        .map_err(ReviewedBacktestExecutionError::HashInitialization)?;
    execute_loaded_backtest(
        BacktestLoadedCommand {
            options: &prepared.options,
            dates: &prepared.dates,
            loaded,
        },
        &mut estimator,
        context.hashes,
        streams,
        completion,
    )
    .await
    .map_err(ReviewedBacktestExecutionError::Execution)
}

#[cfg(test)]
#[path = "forecast_backtest_command_tests.rs"]
mod tests;

/// retain the command's source catch/finally effects outside all pure estimator logic
pub trait BacktestCommandLifecycle<E> {
    type ReportError;
    type CloseError;

    /// report the primary error and set the process exit status to one
    fn report_failure(&mut self, failure: &E) -> Result<(), Self::ReportError>;

    /// await the database close on each non-help terminal path
    fn close_database(&mut self) -> impl Future<Output = Result<(), Self::CloseError>>;
}

/// preserve the command value or the primary error already handled by the source catch
#[derive(Debug, PartialEq)]
pub enum BacktestCommandOutcome<T, E> {
    Success(T),
    ReportedFailure(E),
}

/// preserve the exact later failure precedence of Promise.finally
#[derive(Debug, PartialEq)]
pub enum BacktestCommandLifecycleError<E, R, C> {
    Report {
        primary: E,
        source: R,
    },
    Close {
        primary: Option<E>,
        report_failure: Option<R>,
        source: C,
    },
}

/// settle source catch and finally after the actual command body returns
async fn finalize_backtest_lifecycle<P, T, E>(
    args: &[String],
    effects: &mut P,
    result: Result<T, E>,
) -> Result<
    BacktestCommandOutcome<T, E>,
    BacktestCommandLifecycleError<E, P::ReportError, P::CloseError>,
>
where
    P: BacktestCommandLifecycle<E>,
{
    let report_failure = match &result {
        Ok(_) => None,
        Err(primary) => effects.report_failure(primary).err(),
    };
    let help_requested = args
        .iter()
        .any(|argument| argument == "--help" || argument == "-h");
    // the original finally skips the database module entirely for help
    if !help_requested {
        // preserve a close rejection over the prior fulfilled or rejected catch
        if let Err(source) = effects.close_database().await {
            return Err(BacktestCommandLifecycleError::Close {
                primary: result.err(),
                report_failure,
                source,
            });
        }
    }
    match (result, report_failure) {
        (Ok(result), _) => Ok(BacktestCommandOutcome::Success(result)),
        (Err(primary), None) => Ok(BacktestCommandOutcome::ReportedFailure(primary)),
        (Err(primary), Some(source)) => {
            Err(BacktestCommandLifecycleError::Report { primary, source })
        }
    }
}

/// preserve startup and actual reviewed execution failures at the process boundary
#[derive(Debug)]
pub enum ReviewedBacktestRunError<R, H, S, C> {
    Start(BacktestCommandStartError<R, C>),
    Execute(ReviewedBacktestExecutionError<H, S, C>),
}

/// bind the closed error shape to the actual held read, hash and completion providers
pub type ReviewedBacktestFailure<P, H> = ReviewedBacktestRunError<
    <P as BacktestReadEffects>::Error,
    <H as BacktestInvocationSha256>::Error,
    <<H as BacktestCommandHashFactory>::Stream as BacktestSha256Stream>::Error,
    <P as BacktestCalibrationPersistence>::Error,
>;

/// preserve help success, completed summary, reported primary error and late close rejection
pub type ReviewedBacktestRunResult<P, H> = Result<
    BacktestCommandOutcome<Option<BacktestSweepResult>, ReviewedBacktestFailure<P, H>>,
    BacktestCommandLifecycleError<
        ReviewedBacktestFailure<P, H>,
        <P as BacktestCommandLifecycle<ReviewedBacktestFailure<P, H>>>::ReportError,
        <P as BacktestCommandLifecycle<ReviewedBacktestFailure<P, H>>>::CloseError,
    >,
>;

/// compose the full direct command from argument dispatch through database close
pub async fn run_reviewed_backtest_command<P, H>(
    args: &[String],
    calendar: &mut ReviewedBacktestCliCalendar,
    context: ReviewedBacktestContext<'_, H>,
    effects: &mut P,
) -> ReviewedBacktestRunResult<P, H>
where
    H: BacktestCommandHashFactory,
    P: BacktestReadEffects<
            Holidays = BTreeSet<ForecastLocalDate>,
            DemandEvents = Vec<DemandCalendarEvent>,
        > + BacktestCompletionEffects
        + BacktestCommandLifecycle<ReviewedBacktestFailure<P, H>>,
{
    let result = async {
        let started = start_backtest_command(args, calendar, effects)
            .await
            .map_err(ReviewedBacktestRunError::Start)?;
        match started {
            BacktestCommandStart::Help => Ok(None),
            BacktestCommandStart::Loaded(prepared) => {
                execute_reviewed_backtest(&prepared, context, effects)
                    .await
                    .map(Some)
                    .map_err(ReviewedBacktestRunError::Execute)
            }
        }
    }
    .await;
    finalize_backtest_lifecycle(args, effects, result).await
}
