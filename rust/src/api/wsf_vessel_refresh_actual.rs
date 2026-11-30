//! Connect the internal public vessel refresh flight to actual process-local owners.

use std::future::Future;

use crate::jobs::{
    leaderboard_vessel_snapshot_ingestion::LeaderboardVesselSnapshotPersistence,
    wsf_vessel_model_cache::WsfVesselModelCacheRead,
    wsf_vessel_status_async::{
        WsfVesselStatusAsync, WsfVesselStatusAsyncCache, WsfVesselStatusAsyncError,
    },
    wsf_vessel_status_provider::WsfVesselLocationsAsyncProvider,
};

use super::{
    public_schedule_json::ScheduleWireError,
    vessel_refresh::{LocalVesselRefreshEffects, LocalVesselRefreshFailure, VesselRefreshWait},
    wsf_vessel_public_wire::encode_wsf_vessel_snapshot_wire_from_view,
};

/// Retain the actual provider, cache and persistence authorities for one admitted update.
pub struct WsfVesselRefreshActor<'a, P, C, D> {
    state: &'a mut WsfVesselStatusAsync,
    provider: &'a mut P,
    cache: &'a mut C,
    persistence: &'a mut D,
}

impl<'a, P, C, D> WsfVesselRefreshActor<'a, P, C, D> {
    /// Bind the same owners used by scheduled vessel status work.
    pub fn new(
        state: &'a mut WsfVesselStatusAsync,
        provider: &'a mut P,
        cache: &'a mut C,
        persistence: &'a mut D,
    ) -> Self {
        Self {
            state,
            provider,
            cache,
            persistence,
        }
    }
}

impl<P, C, D> LocalVesselRefreshEffects for WsfVesselRefreshActor<'_, P, C, D>
where
    P: WsfVesselLocationsAsyncProvider,
    C: WsfVesselStatusAsyncCache,
    C::UpdateTask: Future<Output = Result<(), C::Error>>,
    D: LeaderboardVesselSnapshotPersistence,
{
    type Error = WsfVesselStatusAsyncError<P::LocalFailure, C::UpdateTask, C::Error>;

    /// Await the actual update only; each public waiter reads its own subsequent snapshot.
    async fn update_vessel_status(&mut self) -> Result<(), Self::Error> {
        self.state
            .update(self.provider, self.cache, self.persistence)
            .await
            .map(|_| ())
    }
}

/// Keep update rejection, actual snapshot encoding failure and worker stop distinct.
#[derive(Debug)]
pub enum WsfVesselRefreshWireFailure {
    Rejected,
    SnapshotEncoding(ScheduleWireError),
    WorkerStopped,
}

impl WsfVesselRefreshWireFailure {
    /// Preserve the existing 502 for update/read failures, not an interrupted supervisor.
    pub const fn route_error(&self) -> Option<(u16, &'static str)> {
        match self {
            Self::Rejected | Self::SnapshotEncoding(_) => {
                Some((502, "Unable to refresh vessel data"))
            }
            Self::WorkerStopped => None,
        }
    }
}

/// Read the live public snapshot separately for this waiter after shared work succeeds.
pub async fn read_wsf_vessel_refresh_wire(
    wait: VesselRefreshWait,
    cache: &WsfVesselModelCacheRead,
) -> Result<Vec<u8>, WsfVesselRefreshWireFailure> {
    wait.await_local_update()
        .await
        .map_err(|failure| match failure {
            LocalVesselRefreshFailure::Rejected => WsfVesselRefreshWireFailure::Rejected,
            LocalVesselRefreshFailure::WorkerStopped => WsfVesselRefreshWireFailure::WorkerStopped,
        })?;
    encode_wsf_vessel_snapshot_wire_from_view(cache)
        .map_err(WsfVesselRefreshWireFailure::SnapshotEncoding)
}
