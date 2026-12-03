//! Run one complete detached forecast worker batch through held schedule compute.

use std::convert::Infallible;

use crate::jobs::{
    forecast_candidate_telemetry::{
        ForecastCandidateTelemetry, create_forecast_candidate_telemetry,
    },
    forecast_capacity_reporting::CapacityReportingGate,
    forecast_demand_shock_cohorts::DemandShockCohortCalendarPort,
    forecast_demand_shock_signal::ForecastDemandShockPow2Port,
    forecast_exact_cache_identity::ExactForecastScheduleSnapshot,
    forecast_historical_candidates::ForecastLocalCalendarProjection,
    forecast_schedule_coordinator::{
        HeldForecastRouteEstimatorSource, HeldForecastScheduleCoordinatorPorts,
        HeldForecastScheduleError, HeldForecastScheduleInput, HeldForecastScheduleProjection,
        HeldForecastScheduleRouteInput, run_held_forecast_schedule,
    },
    forecast_schedule_slot_mode::ForecastScheduleDemandShockMode,
    forecast_worker_input::ForecastWorkerData,
};

/// Transfer inert worker data with one source-aligned held route bundle and shared controls.
pub struct ForecastWorkerHeldBatchInput<'a, T, B, D> {
    pub worker: ForecastWorkerData,
    pub routes: Vec<Option<HeldForecastScheduleRouteInput<'a, T, B, D>>>,
    pub mode: ForecastScheduleDemandShockMode,
    pub gate: CapacityReportingGate,
    pub now_milliseconds: f64,
}

/// Return only a complete source-ordered batch and its one aggregate telemetry value.
#[derive(Debug, PartialEq)]
pub struct ForecastWorkerHeldBatchOutput {
    pub snapshots: Vec<ExactForecastScheduleSnapshot>,
    pub telemetry: ForecastCandidateTelemetry,
}

/// Preserve alignment failures and the exact source schedule index of compute failure.
#[derive(Debug, PartialEq)]
pub enum ForecastWorkerHeldBatchError<Local, Projection, Pacific, Weight = Infallible> {
    RouteCountMismatch {
        schedules: usize,
        routes: usize,
    },
    Schedule {
        index: usize,
        error: HeldForecastScheduleError<Local, Projection, Pacific, Infallible, Weight>,
    },
}

/// Compute every detached schedule in source order without owning completion authority.
pub async fn run_held_forecast_worker_batch<T, D, L, P, C, W, Q>(
    input: ForecastWorkerHeldBatchInput<'_, T, L::Identity, D>,
    ports: HeldForecastScheduleCoordinatorPorts<'_, L, P, C, W, Q>,
) -> Result<
    ForecastWorkerHeldBatchOutput,
    ForecastWorkerHeldBatchError<L::Error, P::Error, C::Error, Q::Error>,
>
where
    L: ForecastLocalCalendarProjection,
    P: HeldForecastScheduleProjection<T, D, L::Identity>,
    C: DemandShockCohortCalendarPort,
    W: ForecastDemandShockPow2Port,
    Q: HeldForecastRouteEstimatorSource<T, D, L>,
{
    let ForecastWorkerHeldBatchInput {
        worker,
        routes,
        mode,
        gate,
        now_milliseconds,
    } = input;
    let schedules = worker.schedules();
    // refuse misaligned route ownership before touching telemetry or any compute authority
    if schedules.len() != routes.len() {
        return Err(ForecastWorkerHeldBatchError::RouteCountMismatch {
            schedules: schedules.len(),
            routes: routes.len(),
        });
    }
    let mut telemetry = create_forecast_candidate_telemetry();
    let mut snapshots = Vec::with_capacity(schedules.len());
    // consume each aligned held route once while reborrowing the same batch authorities
    for (index, (worker_schedule, route)) in schedules.iter().zip(routes).enumerate() {
        let snapshot = run_held_forecast_schedule(
            HeldForecastScheduleInput {
                worker_schedule,
                route,
                mode,
                gate,
                now_milliseconds,
            },
            HeldForecastScheduleCoordinatorPorts {
                local_calendar: &mut *ports.local_calendar,
                projection: &mut *ports.projection,
                pacific_calendar: &mut *ports.pacific_calendar,
                pow2: &mut *ports.pow2,
                weight_projection: &mut *ports.weight_projection,
            },
            &mut telemetry,
        )
        .await
        .map_err(|error| ForecastWorkerHeldBatchError::Schedule { index, error })?;
        snapshots.push(snapshot);
    }
    Ok(ForecastWorkerHeldBatchOutput {
        snapshots,
        telemetry,
    })
}

#[cfg(test)]
#[path = "forecast_worker_held_batch_tests.rs"]
mod tests;
