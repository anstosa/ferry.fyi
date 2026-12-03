//! Execute detached exact forecast data without transferring live completion custody.

use super::ForecastExecutionIdentity;
use crate::jobs::forecast_postgres_read_adapter::ForecastPostgresReadTransport;
use crate::jobs::{
    forecast_capacity_reporting::CapacityReportingGate,
    forecast_demand_shock_cohorts::DemandShockCohortCalendarPort,
    forecast_demand_shock_signal::ForecastDemandShockPow2Port,
    forecast_historical_sample_weight::ForecastWeightTerminalLocation,
    forecast_holiday_acquisition::ForecastHolidayReadPort,
    forecast_schedule_read_prepare::{ForecastTerminalCache, OptionalForecastReadDiagnostic},
    forecast_schedule_slot_mode::ForecastScheduleDemandShockMode,
    forecast_source_profile::ForecastSourceRefreshYield,
    forecast_worker_held_batch::ForecastWorkerHeldBatchOutput,
    forecast_worker_input::ForecastWorkerData,
    forecast_worker_postgres_reads::{
        ForecastPostgresWorkerError, ForecastPostgresWorkerPorts,
        run_source_forecast_worker_with_postgres,
    },
    forecast_worker_reading_batch::ForecastWorkerReadingInput,
};

/// Carry only inert worker input and its opaque completion correlation.
#[must_use = "exact PostgreSQL forecast work must be executed or returned to its owner"]
pub struct ExactPostgresForecastWork {
    pub(super) identity: ForecastExecutionIdentity,
    pub(super) worker: ForecastWorkerData,
}

/// Return the typed worker settlement with its unchanged opaque correlation.
#[must_use = "the exact PostgreSQL forecast result must be observed by its owner"]
pub struct ExactPostgresForecastResult<E> {
    pub(super) identity: ForecastExecutionIdentity,
    pub(super) result: Result<ForecastWorkerHeldBatchOutput, E>,
}

/// Freeze resolved compute controls before detached work begins.
#[derive(Clone, Copy)]
#[must_use = "exact PostgreSQL forecast controls must be supplied to detached work"]
pub struct ExactPostgresForecastControls {
    pub mode: ForecastScheduleDemandShockMode,
    pub gate: CapacityReportingGate,
    pub now_milliseconds: f64,
}

/// Execute only the sealed worker data and preserve its exact typed outcome.
pub async fn execute_exact_postgres_forecast_work<Y, C, W, TC, Pg, H, E, D>(
    work: ExactPostgresForecastWork,
    controls: ExactPostgresForecastControls,
    ports: ForecastPostgresWorkerPorts<'_, Y, C, W, TC, Pg, H, E, D>,
) -> ExactPostgresForecastResult<ForecastPostgresWorkerError<Pg::Error, C::Error, E::Error>>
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
    let ExactPostgresForecastWork { identity, worker } = work;
    let result = run_source_forecast_worker_with_postgres(
        ForecastWorkerReadingInput {
            worker,
            mode: controls.mode,
            gate: controls.gate,
            now_milliseconds: controls.now_milliseconds,
        },
        ports,
    )
    .await;
    ExactPostgresForecastResult { identity, result }
}
