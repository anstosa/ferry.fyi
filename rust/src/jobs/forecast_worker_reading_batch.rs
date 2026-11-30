//! Read and compute one detached route at a time without holding a full batch of rows.

use std::{convert::Infallible, future::Future};

use crate::{
    contract::Crossing,
    jobs::{
        forecast_candidate_telemetry::create_forecast_candidate_telemetry,
        forecast_capacity_reporting::CapacityReportingGate,
        forecast_demand_shock_cohorts::DemandShockCohortCalendarPort,
        forecast_demand_shock_signal::ForecastDemandShockPow2Port,
        forecast_historical_candidates::ForecastLocalCalendarProjection,
        forecast_historical_sample_weight::ForecastWeightTerminalLocation,
        forecast_local_calendar::{ForecastCalendarEvidenceError, ForecastLocalCalendarAuthority},
        forecast_schedule_coordinator::{
            ForecastEnvironmentRequest, ForecastEnvironmentRows, ForecastEnvironmentSource,
            ForecastScheduleComputeInput, HeldForecastRouteEstimatorSource,
            HeldForecastScheduleCoordinatorPorts, HeldForecastScheduleError,
            HeldForecastScheduleProjection, compute_forecast_schedule_after_yield,
            forecast_snapshot_shell,
        },
        forecast_schedule_environment::HeldScheduleEnvironment,
        forecast_schedule_environment_reads::{
            ForecastEnvironmentReadError, ForecastEnvironmentReadPort,
            ScheduleEnvironmentReadValues, read_forecast_schedule_environment,
        },
        forecast_schedule_read_prepare::{
            ForecastScheduleCalendarProjection, ForecastScheduleReadPort, ForecastTerminalCache,
        },
        forecast_schedule_slot_mode::ForecastScheduleDemandShockMode,
        forecast_source_demand_calendar::DemandCalendarEvent,
        forecast_source_profile::{
            ForecastSourceProfileError, ForecastSourceRefreshYield,
            ForecastSourceScheduleProjection,
        },
        forecast_source_weight::{ForecastSourceWeightAuthority, ForecastSourceWeightError},
        forecast_worker_held_batch::ForecastWorkerHeldBatchOutput,
        forecast_worker_input::ForecastWorkerData,
        forecast_worker_route_reads::{
            ForecastWorkerRouteEnrichmentPort, ForecastWorkerRouteReadError,
            read_forecast_worker_route,
        },
    },
};

/// Hold the original single captured worker clock and mode for the whole batch.
pub struct ForecastWorkerReadingInput {
    pub worker: ForecastWorkerData,
    pub mode: ForecastScheduleDemandShockMode,
    pub gate: CapacityReportingGate,
    pub now_milliseconds: f64,
}

/// Separate acquisition effects from the existing accepted compute authorities.
pub struct ForecastWorkerReadingPorts<'a, L, P, C, W, Q, TC, R, N, E> {
    pub compute: HeldForecastScheduleCoordinatorPorts<'a, L, P, C, W, Q>,
    pub terminal_cache: &'a mut TC,
    pub route_reads: &'a mut R,
    pub enrichment: &'a mut N,
    pub environment_reads: &'a mut E,
}

/// Connect only runtime effects around the concrete source forecast algorithm.
pub struct ForecastSourceWorkerReadingPorts<'a, Y, C, W, TC, R, N, E> {
    pub local_calendar: ForecastLocalCalendarAuthority,
    pub yield_port: Y,
    pub pacific_calendar: &'a mut C,
    pub pow2: &'a mut W,
    pub terminal_cache: &'a mut TC,
    pub route_reads: &'a mut R,
    pub enrichment: &'a mut N,
    pub environment_reads: &'a mut E,
}

/// Attach original route or slot failure to its exact position in the detached input.
#[derive(Debug, PartialEq)]
pub enum ForecastWorkerReadingError<
    Local,
    Route,
    Enrichment,
    Projection,
    Pacific,
    Environment,
    Weight = Infallible,
> {
    MissingNonemptyRoute {
        index: usize,
    },
    Route {
        index: usize,
        error: ForecastWorkerRouteReadError<Local, Route, Enrichment>,
    },
    Compute {
        index: usize,
        error: HeldForecastScheduleError<
            Local,
            Projection,
            Pacific,
            ForecastEnvironmentReadError<Environment>,
            Weight,
        >,
    },
}

/// Retain typed calendar, projection, and crossing-weight failures for source compute.
pub type ForecastSourceWorkerReadingError<Route, Enrichment, Pacific, Environment> =
    ForecastWorkerReadingError<
        ForecastCalendarEvidenceError,
        Route,
        Enrichment,
        ForecastSourceProfileError,
        Pacific,
        Environment,
        ForecastSourceWeightError,
    >;

/// Compute through the actual source profile and weight authorities with one local clock.
pub async fn run_source_forecast_worker_batch<Y, C, W, TC, R, N, E>(
    input: ForecastWorkerReadingInput,
    ports: ForecastSourceWorkerReadingPorts<'_, Y, C, W, TC, R, N, E>,
) -> Result<
    ForecastWorkerHeldBatchOutput,
    ForecastSourceWorkerReadingError<R::Error, N::Error, C::Error, E::Error>,
>
where
    Y: ForecastSourceRefreshYield,
    C: DemandShockCohortCalendarPort,
    W: ForecastDemandShockPow2Port,
    TC: ForecastTerminalCache<Terminal = ForecastWeightTerminalLocation>,
    R: ForecastScheduleReadPort<
            Crossing = Crossing,
            CalibrationValue = Option<f64>,
            DemandEvent = DemandCalendarEvent,
        >,
    N: ForecastWorkerRouteEnrichmentPort,
    E: ForecastEnvironmentReadPort,
{
    let mut calendar = ports.local_calendar;
    let mut projection = ForecastSourceScheduleProjection::new(calendar, ports.yield_port);
    run_route_reading_forecast_worker_batch(
        input,
        ForecastWorkerReadingPorts {
            compute: HeldForecastScheduleCoordinatorPorts {
                local_calendar: &mut calendar,
                projection: &mut projection,
                pacific_calendar: ports.pacific_calendar,
                pow2: ports.pow2,
                weight_projection: &mut ForecastSourceWeightAuthority,
            },
            terminal_cache: ports.terminal_cache,
            route_reads: ports.route_reads,
            enrichment: ports.enrichment,
            environment_reads: ports.environment_reads,
        },
    )
    .await
}

impl ForecastEnvironmentRows for ScheduleEnvironmentReadValues<'_> {
    /// Lower settled weather and tide text into the actual shared environment.
    fn build<'rows>(
        &'rows self,
        request: ForecastEnvironmentRequest<'rows, '_>,
    ) -> HeldScheduleEnvironment<'rows> {
        let rules = self.weather_rules().collect::<Vec<_>>();
        let tides = self.tide_rows().collect::<Vec<_>>();
        request.build(self.weather_rows(), &rules, &tides)
    }
}

/// Adapt one explicit environment port to the coordinator's acquisition point.
struct ReadEnvironment<'a, E>(&'a mut E);

impl<'schedule, E: ForecastEnvironmentReadPort> ForecastEnvironmentSource<'schedule>
    for ReadEnvironment<'_, E>
{
    type Error = ForecastEnvironmentReadError<E::Error>;
    type Rows = ScheduleEnvironmentReadValues<'schedule>;

    /// Read only after the coordinator settles indexed history and slot clocks.
    fn read(
        &mut self,
        request: ForecastEnvironmentRequest<'schedule, '_>,
    ) -> impl Future<Output = Result<Self::Rows, Self::Error>> {
        read_forecast_schedule_environment(
            request.schedule,
            request.hours,
            request.terminal_present,
            request.now_milliseconds,
            self.0,
        )
    }
}

/// Execute actual ordered route acquisition and the shared forecast estimation body.
pub async fn run_route_reading_forecast_worker_batch<L, P, C, W, Q, TC, R, N, E>(
    input: ForecastWorkerReadingInput,
    ports: ForecastWorkerReadingPorts<'_, L, P, C, W, Q, TC, R, N, E>,
) -> Result<
    ForecastWorkerHeldBatchOutput,
    ForecastWorkerReadingError<
        <L as ForecastLocalCalendarProjection>::Error,
        R::Error,
        N::Error,
        P::Error,
        C::Error,
        E::Error,
        Q::Error,
    >,
>
where
    L: ForecastLocalCalendarProjection
        + ForecastScheduleCalendarProjection<
            Binding = L::Identity,
            Error = <L as ForecastLocalCalendarProjection>::Error,
        >,
    P: HeldForecastScheduleProjection<TC::Terminal, R::DemandEvent, L::Identity>,
    C: DemandShockCohortCalendarPort,
    W: ForecastDemandShockPow2Port,
    Q: HeldForecastRouteEstimatorSource<TC::Terminal, R::DemandEvent, L>,
    TC: ForecastTerminalCache,
    R: ForecastScheduleReadPort<Crossing = Crossing, CalibrationValue = Option<f64>>,
    N: ForecastWorkerRouteEnrichmentPort,
    E: ForecastEnvironmentReadPort,
{
    let mut telemetry = create_forecast_candidate_telemetry();
    let mut snapshots = Vec::with_capacity(input.worker.schedules().len());
    // a completed iteration drops its route reads before the next schedule yields
    for (index, worker_schedule) in input.worker.schedules().iter().enumerate() {
        ports.compute.projection.yield_estimate_refresh().await;
        let schedule = worker_schedule.shared();
        // empty source schedules retain identity but open no reads
        if schedule.slots.is_empty() {
            snapshots.push(forecast_snapshot_shell(schedule));
            continue;
        }
        let prepared = read_forecast_worker_route(
            schedule,
            ports.compute.local_calendar,
            ports.terminal_cache,
            ports.route_reads,
            ports.enrichment,
        )
        .await
        .map_err(|error| ForecastWorkerReadingError::Route { index, error })?
        .ok_or(ForecastWorkerReadingError::MissingNonemptyRoute { index })?;
        let snapshot = compute_forecast_schedule_after_yield(
            ForecastScheduleComputeInput {
                worker_schedule,
                reads: &prepared.reads,
                historical_observations: &prepared.observations,
                holidays: &prepared.holidays,
                mode: input.mode,
                gate: input.gate,
                now_milliseconds: input.now_milliseconds,
            },
            HeldForecastScheduleCoordinatorPorts {
                local_calendar: &mut *ports.compute.local_calendar,
                projection: &mut *ports.compute.projection,
                pacific_calendar: &mut *ports.compute.pacific_calendar,
                pow2: &mut *ports.compute.pow2,
                weight_projection: &mut *ports.compute.weight_projection,
            },
            &mut ReadEnvironment(&mut *ports.environment_reads),
            &mut telemetry,
        )
        .await
        .map_err(|error| ForecastWorkerReadingError::Compute { index, error })?;
        snapshots.push(snapshot);
    }
    Ok(ForecastWorkerHeldBatchOutput {
        snapshots,
        telemetry,
    })
}
