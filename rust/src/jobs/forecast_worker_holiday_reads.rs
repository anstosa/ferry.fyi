//! Wire exact holiday acquisition into the detached source forecast worker.

use std::collections::BTreeSet;

use crate::{
    contract::Crossing,
    jobs::{
        forecast_demand_shock_cohorts::DemandShockCohortCalendarPort,
        forecast_demand_shock_signal::ForecastDemandShockPow2Port,
        forecast_historical_candidates::ForecastLocalDate,
        forecast_historical_sample_preparation::ForecastHistoricalComparableObservation,
        forecast_historical_sample_weight::ForecastWeightTerminalLocation,
        forecast_holiday_acquisition::{
            ForecastHolidayAcquisitionError, ForecastHolidayReadPort, acquire_forecast_holidays,
        },
        forecast_holiday_request_cache::ForecastHolidayRequestCache,
        forecast_local_calendar::{ForecastCalendarEvidenceError, ForecastLocalCalendarAuthority},
        forecast_schedule_environment_reads::ForecastEnvironmentReadPort,
        forecast_schedule_read_prepare::{
            ForecastScheduleMetadata, ForecastScheduleReadPort, ForecastTerminalCache,
            OptionalForecastReadDiagnostic,
        },
        forecast_source_demand_calendar::DemandCalendarEvent,
        forecast_source_profile::ForecastSourceRefreshYield,
        forecast_worker_held_batch::ForecastWorkerHeldBatchOutput,
        forecast_worker_reading_batch::{
            ForecastSourceWorkerReadingError, ForecastSourceWorkerReadingPorts,
            ForecastWorkerReadingInput, run_source_forecast_worker_batch,
        },
        forecast_worker_route_reads::{
            ForecastWorkerRouteEnrichmentPort, ForecastWorkerRouteObservationsPort,
        },
    },
};

/// Keep provider-state failures distinct from held database observation failures.
#[derive(Debug, PartialEq)]
pub enum ForecastHolidayRouteError<Observation> {
    Holiday(ForecastHolidayAcquisitionError<ForecastCalendarEvidenceError>),
    Observation(Observation),
}

/// Bind provider state and raw reads without granting either the other's effects.
struct HolidayRouteEnrichment<'a, H: ForecastHolidayReadPort, N> {
    calendar: ForecastLocalCalendarAuthority,
    cache: &'a mut ForecastHolidayRequestCache<H::Pending>,
    port: &'a mut H,
    observations: &'a mut N,
}

impl<H: ForecastHolidayReadPort, N: ForecastWorkerRouteObservationsPort>
    ForecastWorkerRouteObservationsPort for HolidayRouteEnrichment<'_, H, N>
{
    type Error = ForecastHolidayRouteError<N::Error>;

    /// Preserve the timing of the caller's optional table diagnostic.
    fn record_optional_read_diagnostic(&mut self, diagnostic: OptionalForecastReadDiagnostic) {
        self.observations
            .record_optional_read_diagnostic(diagnostic);
    }

    /// Bind the caller's raw observation to the original crossing occurrence.
    fn read_historical_observation(
        &mut self,
        index: usize,
        crossing: &Crossing,
    ) -> Result<ForecastHistoricalComparableObservation, Self::Error> {
        self.observations
            .read_historical_observation(index, crossing)
            .map_err(ForecastHolidayRouteError::Observation)
    }
}

impl<H: ForecastHolidayReadPort, N: ForecastWorkerRouteObservationsPort>
    ForecastWorkerRouteEnrichmentPort for HolidayRouteEnrichment<'_, H, N>
{
    /// Resolve provider misses and warnings through the original local year selection.
    async fn read_holidays<'a, S>(
        &'a mut self,
        schedule: &'a S,
        crossings: &'a [Crossing],
    ) -> Result<BTreeSet<ForecastLocalDate>, Self::Error>
    where
        S: ForecastScheduleMetadata + ?Sized + 'a,
    {
        acquire_forecast_holidays(
            schedule,
            crossings,
            &mut self.calendar,
            self.port,
            self.cache,
        )
        .await
        .map_err(ForecastHolidayRouteError::Holiday)
    }
}

/// Preserve nested source-worker errors while selecting the actual holiday provider path.
pub type ForecastHolidayWorkerError<Route, Observation, Pacific, Environment> =
    ForecastSourceWorkerReadingError<
        Route,
        ForecastHolidayRouteError<Observation>,
        Pacific,
        Environment,
    >;

/// Run the concrete source forecast path with a fresh cache for each detached worker.
pub async fn run_source_forecast_worker_with_holidays<Y, C, W, TC, R, N, E, H>(
    input: ForecastWorkerReadingInput,
    ports: ForecastSourceWorkerReadingPorts<'_, Y, C, W, TC, R, N, E>,
    holiday_port: &mut H,
) -> Result<
    ForecastWorkerHeldBatchOutput,
    ForecastHolidayWorkerError<R::Error, N::Error, C::Error, E::Error>,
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
    N: ForecastWorkerRouteObservationsPort,
    E: ForecastEnvironmentReadPort,
    H: ForecastHolidayReadPort,
{
    // the source imports its holiday module inside each new production worker
    let mut holiday_cache = ForecastHolidayRequestCache::default();
    let mut enrichment = HolidayRouteEnrichment {
        calendar: ports.local_calendar,
        cache: &mut holiday_cache,
        port: holiday_port,
        observations: ports.enrichment,
    };
    run_source_forecast_worker_batch(
        input,
        ForecastSourceWorkerReadingPorts {
            local_calendar: ports.local_calendar,
            yield_port: ports.yield_port,
            pacific_calendar: ports.pacific_calendar,
            pow2: ports.pow2,
            terminal_cache: ports.terminal_cache,
            route_reads: ports.route_reads,
            enrichment: &mut enrichment,
            environment_reads: ports.environment_reads,
        },
    )
    .await
}
