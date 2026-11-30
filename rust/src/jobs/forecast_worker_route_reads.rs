//! compose one source-ordered forecast route read through held enrichment authorities

use std::{collections::BTreeSet, future::Future};

use crate::{
    contract::Crossing,
    jobs::{
        forecast_historical_candidates::ForecastLocalDate,
        forecast_historical_sample_preparation::ForecastHistoricalComparableObservation,
        forecast_schedule_read_prepare::{
            DemandEventsStartError, ForecastCalibrationsReadError, ForecastReadDatabaseError,
            ForecastScheduleCalendarProjection, ForecastScheduleMetadata,
            ForecastSchedulePrepareError, ForecastScheduleReadPort, ForecastScheduleReadsReady,
            ForecastTerminalCache, OptionalForecastReadDiagnostic,
            RequiredHistoricalReadFirstFailure, observe_demand_events_read,
            observe_forecast_calibrations_read, observe_historical_forecast_reads,
            prepare_forecast_schedule_read, start_demand_events_read,
            start_forecast_calibrations_read, start_historical_forecast_reads,
        },
    },
};

/// supply held raw observations at the exact source crossings and diagnostic points
pub trait ForecastWorkerRouteObservationsPort {
    type Error;

    /// record one optional-table diagnostic at its original settled transition
    fn record_optional_read_diagnostic(&mut self, diagnostic: OptionalForecastReadDiagnostic);

    /// read raw database shapes for one exact canonical crossing occurrence
    fn read_historical_observation(
        &mut self,
        index: usize,
        crossing: &Crossing,
    ) -> Result<ForecastHistoricalComparableObservation, Self::Error>;
}

/// combine raw observations with route-scoped holiday acquisition
pub trait ForecastWorkerRouteEnrichmentPort: ForecastWorkerRouteObservationsPort {
    /// read held holiday dates for this exact schedule and crossing occurrence list
    /// with each date retained only when its year matches its originating provider map key
    /// ordinary provider failures emit the source diagnostic and return an empty bucket
    /// while `Err` is reserved for authority or integrity failure
    fn read_holidays<'a, S>(
        &'a mut self,
        schedule: &'a S,
        crossings: &'a [Crossing],
    ) -> impl Future<Output = Result<BTreeSet<ForecastLocalDate>, Self::Error>> + 'a
    where
        S: ForecastScheduleMetadata + ?Sized + 'a;
}

/// own the fully settled route reads and their occurrence-bound enrichment inputs
#[derive(Debug)]
pub struct ForecastWorkerRouteReadsReady<T, B, D> {
    pub reads: ForecastScheduleReadsReady<T, B, Crossing, D, Option<f64>>,
    pub observations: Vec<ForecastHistoricalComparableObservation>,
    pub holidays: BTreeSet<ForecastLocalDate>,
}

/// preserve the first failed source phase without losing its typed cause
#[derive(Debug, Eq, PartialEq)]
pub enum ForecastWorkerRouteReadError<Calendar, Read, Enrichment> {
    Prepare(ForecastSchedulePrepareError<Calendar>),
    Historical(RequiredHistoricalReadFirstFailure<Read>),
    DemandStart(DemandEventsStartError<Calendar>),
    Demand(ForecastReadDatabaseError<Read>),
    Calibrations(ForecastCalibrationsReadError<Read>),
    Holidays(Enrichment),
    HistoricalObservation { index: usize, source: Enrichment },
}

/// bind the route result to the associated types of its four caller-owned ports
pub type ForecastWorkerRouteReadResult<C, TC, P, E> = Result<
    Option<
        ForecastWorkerRouteReadsReady<
            <TC as ForecastTerminalCache>::Terminal,
            <C as ForecastScheduleCalendarProjection>::Binding,
            <P as ForecastScheduleReadPort>::DemandEvent,
        >,
    >,
    ForecastWorkerRouteReadError<
        <C as ForecastScheduleCalendarProjection>::Error,
        <P as ForecastScheduleReadPort>::Error,
        <E as ForecastWorkerRouteObservationsPort>::Error,
    >,
>;

/// prepare, settle and enrich one route in the TypeScript source order
pub async fn read_forecast_worker_route<S, C, TC, P, E>(
    schedule: &S,
    calendar: &mut C,
    terminal_cache: &mut TC,
    route_port: &mut P,
    route_enrichment: &mut E,
) -> ForecastWorkerRouteReadResult<C, TC, P, E>
where
    S: ForecastScheduleMetadata + ?Sized,
    C: ForecastScheduleCalendarProjection,
    TC: ForecastTerminalCache,
    P: ForecastScheduleReadPort<Crossing = Crossing, CalibrationValue = Option<f64>>,
    E: ForecastWorkerRouteEnrichmentPort,
{
    let Some(prepared) = prepare_forecast_schedule_read(schedule, calendar, terminal_cache)
        .map_err(ForecastWorkerRouteReadError::Prepare)?
    else {
        return Ok(None);
    };
    let historical = observe_historical_forecast_reads(
        start_historical_forecast_reads(prepared, route_port),
        route_port,
    )
    .await
    .map_err(ForecastWorkerRouteReadError::Historical)?;
    let demand = observe_demand_events_read(
        start_demand_events_read(historical, calendar, route_port)
            .map_err(ForecastWorkerRouteReadError::DemandStart)?,
        route_port,
    )
    .await
    .map_err(ForecastWorkerRouteReadError::Demand)?;
    let demand_diagnostic_count = demand.diagnostics.len();
    // source logging occurs after demand settlement and before calibration starts
    for diagnostic in demand.diagnostics.iter().copied() {
        route_enrichment.record_optional_read_diagnostic(diagnostic);
    }
    let reads = observe_forecast_calibrations_read(
        start_forecast_calibrations_read(demand, route_port),
        route_port,
    )
    .await
    .map_err(ForecastWorkerRouteReadError::Calibrations)?;
    // calibration logging follows its settlement and precedes holiday preparation
    for diagnostic in reads
        .diagnostics
        .iter()
        .copied()
        .skip(demand_diagnostic_count)
    {
        route_enrichment.record_optional_read_diagnostic(diagnostic);
    }
    let holidays = route_enrichment
        .read_holidays(schedule, &reads.crossings)
        .await
        .map_err(ForecastWorkerRouteReadError::Holidays)?;
    let mut observations = Vec::with_capacity(reads.crossings.len());
    // raw shapes remain aligned to the exact source occurrence order
    for (index, crossing) in reads.crossings.iter().enumerate() {
        let observation = route_enrichment
            .read_historical_observation(index, crossing)
            .map_err(
                |source| ForecastWorkerRouteReadError::HistoricalObservation { index, source },
            )?;
        observations.push(observation);
    }
    Ok(Some(ForecastWorkerRouteReadsReady {
        reads,
        observations,
        holidays,
    }))
}

#[cfg(test)]
#[path = "forecast_worker_route_reads_tests.rs"]
mod tests;
