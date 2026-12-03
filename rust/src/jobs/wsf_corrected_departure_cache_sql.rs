//! Bind retained WSF schedule crossings to their exact physical SQL update tasks.

use std::{
    future::Future,
    marker::PhantomData,
    pin::Pin,
    task::{Context, Poll},
};

use crate::persistence::wsf_corrected_departure_sql::{
    WsfCorrectedDepartureIntegerError, WsfCorrectedDepartureIntegerField, WsfCorrectedDepartureRow,
    WsfCorrectedDepartureSqlError, WsfCorrectedDepartureSqlStart,
    WsfCorrectedDepartureSqlTransport, start_wsf_corrected_departure_sql,
};

use super::{
    wsf_corrected_departure::{CorrectedDepartureEffects, CorrectedDepartureSlot},
    wsf_public_schedule_cache::WsfPublicScheduleCorrectedCrossing,
    wsf_vessel_status_cache_effects::WsfVesselStatusCachedSchedule,
};

/// Preserve every synchronous launch failure and asynchronous settlement source.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfCorrectedDepartureCacheSqlError<T, B> {
    Barrier(B),
    Integer(WsfCorrectedDepartureIntegerError),
    PublicationLost,
    Transport(T),
    UnexpectedUnchanged,
}

/// Own one exact already-started SQL task until the correction barrier settles it.
#[must_use = "a started corrected-departure SQL task must remain in barrier custody"]
pub struct WsfCorrectedDepartureCacheSqlTask<F, T, B> {
    inner: Pin<Box<F>>,
    marker: PhantomData<fn() -> (T, B)>,
}

impl<F, T, B> Future for WsfCorrectedDepartureCacheSqlTask<F, T, B>
where
    F: Future<Output = Result<(), WsfCorrectedDepartureSqlError<T>>>,
{
    type Output = Result<(), WsfCorrectedDepartureCacheSqlError<T, B>>;

    /// Map only the settled driver result without changing task ownership or polling order.
    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        self.inner.as_mut().poll(context).map(|result| {
            result.map_err(|WsfCorrectedDepartureSqlError::Transport(source)| {
                WsfCorrectedDepartureCacheSqlError::Transport(source)
            })
        })
    }
}

/// Join legacy synchronous callers without weakening the actual async task contract.
pub trait WsfCorrectedDepartureCacheSqlBarrier<F, T> {
    type Error;

    /// Settle every transferred task or preserve its first typed source failure.
    fn await_tasks(
        &mut self,
        tasks: Vec<WsfCorrectedDepartureCacheSqlTask<F, T, Self::Error>>,
    ) -> Result<(), WsfCorrectedDepartureCacheSqlError<T, Self::Error>>;
}

/// Borrow the physical SQL authority and its legacy join boundary for one refresh.
pub struct WsfCorrectedDepartureCacheSql<'a, T, B> {
    barrier: &'a mut B,
    transport: &'a mut T,
}

impl<'a, T, B> WsfCorrectedDepartureCacheSql<'a, T, B> {
    /// Bind the existing transport and barrier without introducing crossing state.
    pub fn new(transport: &'a mut T, barrier: &'a mut B) -> Self {
        Self { barrier, transport }
    }
}

impl<T, B> CorrectedDepartureEffects for WsfCorrectedDepartureCacheSql<'_, T, B>
where
    T: WsfCorrectedDepartureSqlTransport,
    B: WsfCorrectedDepartureCacheSqlBarrier<T::UpdateTask, T::Error>,
{
    type Crossing = WsfPublicScheduleCorrectedCrossing;
    type CrossingObjectIdentity = u64;
    type Error = WsfCorrectedDepartureCacheSqlError<T::Error, B::Error>;
    type Schedule = WsfVesselStatusCachedSchedule;
    type UpdateTask = WsfCorrectedDepartureCacheSqlTask<T::UpdateTask, T::Error, B::Error>;

    /// Read the original terminal identity retained beside the schedule handle.
    fn schedule_terminal_id<'a>(&mut self, schedule: &'a Self::Schedule) -> &'a str {
        schedule.terminal_id()
    }

    /// Resolve the current source slot and preserve its actual assigned vessel identity.
    fn corrected_slot(
        &mut self,
        schedule: &Self::Schedule,
        departure_time_seconds: i64,
    ) -> Option<CorrectedDepartureSlot<Self::Crossing>> {
        let crossing = schedule.corrected_departure_slot(departure_time_seconds as f64)?;
        Some(CorrectedDepartureSlot {
            assigned_vessel_id: crossing.assigned_vessel_id().map(str::to_owned),
            crossing: Some(crossing),
        })
    }

    /// Preserve process-local object identity rather than substituting the physical row key.
    fn crossing_object_identity(
        &mut self,
        crossing: &Self::Crossing,
    ) -> Self::CrossingObjectIdentity {
        crossing.object_identity()
    }

    /// Read the current live instance field before deciding whether an update is needed.
    fn crossing_departure_delta(&mut self, crossing: &Self::Crossing) -> Option<i64> {
        crossing.physical().departure_delta.map(i64::from)
    }

    /// Publish the instance assignment synchronously, then start SQL against its captured row.
    fn start_crossing_update(
        &mut self,
        crossing: Self::Crossing,
        departure_delta_seconds: i64,
    ) -> Result<Self::UpdateTask, Self::Error> {
        let physical = crossing.physical();
        let row = WsfCorrectedDepartureRow::try_new(
            i64::from(physical.row_id),
            physical.departure_delta.map(i64::from),
        )
        .map_err(WsfCorrectedDepartureCacheSqlError::Integer)?;
        let departure_delta = i32::try_from(departure_delta_seconds).map_err(|_| {
            WsfCorrectedDepartureCacheSqlError::Integer(WsfCorrectedDepartureIntegerError {
                field: WsfCorrectedDepartureIntegerField::DepartureDelta,
                value: departure_delta_seconds,
            })
        })?;
        // discovery normally rejects equality, but direct callers must not republish or resave it
        if row.departure_delta == Some(departure_delta) {
            return Err(WsfCorrectedDepartureCacheSqlError::UnexpectedUnchanged);
        }
        // Sequelize assigns the model field before its save promise can settle or reject
        if !crossing.publish_departure_delta(departure_delta) {
            return Err(WsfCorrectedDepartureCacheSqlError::PublicationLost);
        }
        let started =
            start_wsf_corrected_departure_sql(self.transport, row, departure_delta_seconds)
                .map_err(WsfCorrectedDepartureCacheSqlError::Integer)?;
        let WsfCorrectedDepartureSqlStart::Started(inner) = started else {
            return Err(WsfCorrectedDepartureCacheSqlError::UnexpectedUnchanged);
        };
        Ok(WsfCorrectedDepartureCacheSqlTask {
            inner: Box::pin(inner),
            marker: PhantomData,
        })
    }

    /// Delegate legacy settlement while the actual async actor directly owns these futures.
    fn await_crossing_updates(&mut self, tasks: Vec<Self::UpdateTask>) -> Result<(), Self::Error> {
        self.barrier.await_tasks(tasks)
    }
}

#[cfg(test)]
#[path = "wsf_corrected_departure_cache_sql_tests.rs"]
mod tests;
