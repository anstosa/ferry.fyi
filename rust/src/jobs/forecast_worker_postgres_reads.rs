//! Connect the actual source forecast algorithm to detached PostgreSQL and holiday effects.

use crate::jobs::{
    forecast_demand_shock_cohorts::DemandShockCohortCalendarPort,
    forecast_demand_shock_signal::ForecastDemandShockPow2Port,
    forecast_historical_sample_weight::ForecastWeightTerminalLocation,
    forecast_holiday_acquisition::ForecastHolidayReadPort,
    forecast_local_calendar::ForecastLocalCalendarAuthority,
    forecast_postgres_environment_adapter::{
        ForecastPostgresEnvironmentAdapter, ForecastPostgresEnvironmentError,
    },
    forecast_postgres_raw_custody::ForecastPostgresRawCustodyError,
    forecast_postgres_read_adapter::{
        ForecastPostgresAdapterError, ForecastPostgresReadTransport, bind_forecast_postgres_reads,
    },
    forecast_schedule_read_prepare::{ForecastTerminalCache, OptionalForecastReadDiagnostic},
    forecast_source_profile::ForecastSourceRefreshYield,
    forecast_worker_held_batch::ForecastWorkerHeldBatchOutput,
    forecast_worker_holiday_reads::{
        ForecastHolidayWorkerError, run_source_forecast_worker_with_holidays,
    },
    forecast_worker_reading_batch::{ForecastSourceWorkerReadingPorts, ForecastWorkerReadingInput},
};

/// Supply only independent external ports around the actual source forecast worker.
pub struct ForecastPostgresWorkerPorts<'a, Y, C, W, TC, Pg, H, E, D> {
    pub local_calendar: ForecastLocalCalendarAuthority,
    pub yield_port: Y,
    pub pacific_calendar: &'a mut C,
    pub pow2: &'a mut W,
    pub terminal_cache: &'a mut TC,
    pub database: &'a mut Pg,
    pub holidays: &'a mut H,
    /// Supply a weather/tide dispatcher handle, which may share the route reader's pool.
    pub environment_database: &'a mut E,
    pub diagnostic: D,
}

/// Retain the original phase and exact typed database, calendar and provider failures.
pub type ForecastPostgresWorkerError<Driver, Pacific, Environment> = ForecastHolidayWorkerError<
    ForecastPostgresAdapterError<Driver>,
    ForecastPostgresRawCustodyError,
    Pacific,
    ForecastPostgresEnvironmentError<Environment>,
>;

/// Bind both PostgreSQL query surfaces and the original raw observations to one detached batch.
pub async fn run_source_forecast_worker_with_postgres<Y, C, W, TC, Pg, H, E, D>(
    input: ForecastWorkerReadingInput,
    ports: ForecastPostgresWorkerPorts<'_, Y, C, W, TC, Pg, H, E, D>,
) -> Result<ForecastWorkerHeldBatchOutput, ForecastPostgresWorkerError<Pg::Error, C::Error, E::Error>>
where
    Y: ForecastSourceRefreshYield,
    C: DemandShockCohortCalendarPort,
    W: ForecastDemandShockPow2Port,
    TC: ForecastTerminalCache<Terminal = ForecastWeightTerminalLocation>,
    Pg: ForecastPostgresReadTransport,
    H: ForecastHolidayReadPort,
    E: ForecastPostgresReadTransport,
    D: FnMut(OptionalForecastReadDiagnostic),
{
    let (mut route_reads, mut observations) =
        bind_forecast_postgres_reads(ports.database, ports.diagnostic);
    let mut environment_reads = ForecastPostgresEnvironmentAdapter::new(ports.environment_database);
    run_source_forecast_worker_with_holidays(
        input,
        ForecastSourceWorkerReadingPorts {
            local_calendar: ports.local_calendar,
            yield_port: ports.yield_port,
            pacific_calendar: ports.pacific_calendar,
            pow2: ports.pow2,
            terminal_cache: ports.terminal_cache,
            route_reads: &mut route_reads,
            enrichment: &mut observations,
            environment_reads: &mut environment_reads,
        },
        ports.holidays,
    )
    .await
}
