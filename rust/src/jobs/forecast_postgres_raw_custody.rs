//! Move one ordered batch of PostgreSQL observations to the exact ready crossings.

use std::{
    collections::VecDeque,
    mem::size_of,
    sync::{Arc, Mutex},
};

use crate::{
    contract::Crossing,
    jobs::{
        forecast_historical_sample_preparation::ForecastHistoricalComparableObservation,
        forecast_schedule_read_prepare::OptionalForecastReadDiagnostic,
        forecast_worker_route_reads::ForecastWorkerRouteObservationsPort,
    },
};

/// Reject partial, overlapping or incorrectly matched raw crossing handoffs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPostgresRawCustodyError {
    Poisoned,
    CountMismatch,
    PreviousBatchOutstanding,
    NoBatch,
    WrongOccurrence,
}

/// Retain the allocation identity as an address without reading through it.
struct RawBatch {
    base: usize,
    next: usize,
    rows: VecDeque<ForecastHistoricalComparableObservation>,
}

/// Associate the source request with exactly one outstanding batch.
#[derive(Default)]
struct Handoff {
    staged: Option<RawBatch>,
    receiving: bool,
}

pub(super) struct ForecastPostgresRawPublisher(Arc<Mutex<Handoff>>);

/// Consume raw SQL fields and deliver source optional-read diagnostics.
pub struct ForecastPostgresRawObservations<D> {
    handoff: Arc<Mutex<Handoff>>,
    active: Option<RawBatch>,
    diagnostic: D,
}

/// Pair one source reader with its own raw custody, never a shared global map.
pub(super) fn new_forecast_postgres_raw_custody<D>(
    diagnostic: D,
) -> (
    ForecastPostgresRawPublisher,
    ForecastPostgresRawObservations<D>,
) {
    let handoff = Arc::new(Mutex::new(Handoff::default()));
    (
        ForecastPostgresRawPublisher(Arc::clone(&handoff)),
        ForecastPostgresRawObservations {
            handoff,
            active: None,
            diagnostic,
        },
    )
}

impl ForecastPostgresRawPublisher {
    /// Publish only complete, aligned results, after every required query has settled.
    pub(super) fn publish(
        &self,
        crossings: &[Crossing],
        rows: Vec<ForecastHistoricalComparableObservation>,
    ) -> Result<(), ForecastPostgresRawCustodyError> {
        // no split result can move on to the route phase
        if crossings.len() != rows.len() {
            return Err(ForecastPostgresRawCustodyError::CountMismatch);
        }
        let mut handoff = self
            .0
            .lock()
            .map_err(|_| ForecastPostgresRawCustodyError::Poisoned)?;
        // a caller may not overwrite the observation buffer for an earlier route
        if handoff.staged.is_some() || handoff.receiving {
            return Err(ForecastPostgresRawCustodyError::PreviousBatchOutstanding);
        }
        // empty results do not need an observation call to release custody
        if !rows.is_empty() {
            handoff.staged = Some(RawBatch {
                base: crossings.as_ptr().addr(),
                next: 0,
                rows: rows.into(),
            });
        }
        Ok(())
    }
}

impl<D: FnMut(OptionalForecastReadDiagnostic)> ForecastWorkerRouteObservationsPort
    for ForecastPostgresRawObservations<D>
{
    type Error = ForecastPostgresRawCustodyError;

    /// Retain the existing source diagnostic boundary without opening another query.
    fn record_optional_read_diagnostic(&mut self, diagnostic: OptionalForecastReadDiagnostic) {
        (self.diagnostic)(diagnostic);
    }

    /// Move the next raw row only for that occurrence in the original allocation.
    fn read_historical_observation(
        &mut self,
        index: usize,
        crossing: &Crossing,
    ) -> Result<ForecastHistoricalComparableObservation, Self::Error> {
        // take the ordered buffer once, not under a lock for each historical row
        if self.active.is_none() {
            let mut handoff = self
                .handoff
                .lock()
                .map_err(|_| ForecastPostgresRawCustodyError::Poisoned)?;
            self.active = Some(
                handoff
                    .staged
                    .take()
                    .ok_or(ForecastPostgresRawCustodyError::NoBatch)?,
            );
            handoff.receiving = true;
        }
        let active = self
            .active
            .as_mut()
            .ok_or(ForecastPostgresRawCustodyError::NoBatch)?;
        // compare only the next valid address and never dereference an unowned pointer
        if active.next != index
            || (crossing as *const Crossing).addr() != active.base + index * size_of::<Crossing>()
        {
            return Err(ForecastPostgresRawCustodyError::WrongOccurrence);
        }
        let row = active
            .rows
            .pop_front()
            .ok_or(ForecastPostgresRawCustodyError::NoBatch)?;
        active.next += 1;
        // release the route only after its final original observation
        if active.rows.is_empty() {
            let mut handoff = self
                .handoff
                .lock()
                .map_err(|_| ForecastPostgresRawCustodyError::Poisoned)?;
            handoff.receiving = false;
            self.active = None;
        }
        Ok(row)
    }
}
