//! The internal public vessel refresh POST and one detached provider update.

use std::convert::Infallible;
use std::future::Future;

use super::vessels::{
    VesselResponse, VesselSnapshotReadOutcome, handle_get_vessel_snapshot,
    vessel_refresh_failure_response,
};
use crate::contract::{VesselSnapshot, WsfStatus};

// both request-triggered routes share the same flight implementation
use super::request_refresh_flight::{
    FlightAdmission, RefreshFailure, RefreshSlot, RefreshTask, RefreshWait,
};

/// Admission happens after the existing POST origin, method and rate policies.
#[derive(Default)]
pub struct VesselRefreshGate(RefreshSlot);

/// Read operations remain separate from the provider update's lifetime.
pub trait VesselRefreshEffects: Sync {
    type UpstreamError;
    type SnapshotError;

    /// Complete an update without projecting a snapshot into the shared task.
    fn update_vessel_status(&self) -> impl Future<Output = Result<(), Self::UpstreamError>> + Send;

    /// Read one coherent snapshot for this specific request.
    fn read_snapshot(
        &self,
    ) -> impl Future<Output = Result<VesselSnapshot, Self::SnapshotError>> + Send;

    /// Read the ordinary envelope status after effects settle.
    fn wsf_status(&self) -> WsfStatus;
}

/// Actor-local update authority for the actual process-local vessel cache and provider.
pub trait LocalVesselRefreshEffects {
    type Error;

    /// Complete the actual update without forcing model custody across threads.
    fn update_vessel_status(&mut self) -> impl Future<Output = Result<(), Self::Error>>;
}

/// All overlapping POST requests share refresh work but not snapshot results.
pub enum VesselRefreshAdmission {
    Join(VesselRefreshWait),
    Start {
        task: VesselRefreshTask,
        wait: VesselRefreshWait,
    },
}

impl VesselRefreshGate {
    /// Claim new work or join the current worker; this POST has no freshness bypass.
    pub fn admit(&self) -> VesselRefreshAdmission {
        match self.0.admit(|| None::<Infallible>) {
            Ok(FlightAdmission::Join(wait)) => {
                VesselRefreshAdmission::Join(VesselRefreshWait(wait))
            }
            Ok(FlightAdmission::Start { task, wait }) => VesselRefreshAdmission::Start {
                task: VesselRefreshTask(task),
                wait: VesselRefreshWait(wait),
            },
            Err(never) => match never {},
        }
    }
}

/// Unique authority to run the provider effect outside the request future.
#[must_use = "start the detached work or hold it through the task guard"]
pub struct VesselRefreshTask(RefreshTask);

impl VesselRefreshTask {
    /// Run only the upstream update on the detached supervisor.
    pub async fn run(self, effects: &impl VesselRefreshEffects) {
        self.0.complete(effects.update_vessel_status().await);
    }

    /// Run the same detached update authority on the process-local owner lane.
    pub async fn run_local(self, effects: &mut impl LocalVesselRefreshEffects) {
        self.0.complete(effects.update_vessel_status().await);
    }
}

/// A waiter can be dropped without cancelling the provider effect.
#[must_use = "await the request outcome or drop the waiter on disconnect"]
pub struct VesselRefreshWait(RefreshWait);

/// Shutdown interruption has no established route-level wire equivalent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VesselRefreshWorkerStopped;

/// Preserve a rejected update separately from interrupted worker custody.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalVesselRefreshFailure {
    Rejected,
    WorkerStopped,
}

impl VesselRefreshWait {
    /// Await shared work before an actor-local waiter reads its own current publication.
    pub async fn await_local_update(self) -> Result<(), LocalVesselRefreshFailure> {
        self.0.await.map_err(|failure| match failure {
            RefreshFailure::Rejected => LocalVesselRefreshFailure::Rejected,
            RefreshFailure::WorkerStopped => LocalVesselRefreshFailure::WorkerStopped,
        })
    }

    /// Read a snapshot only after successful shared work; failures return route 502.
    pub async fn response(
        self,
        effects: &impl VesselRefreshEffects,
    ) -> Result<VesselResponse, VesselRefreshWorkerStopped> {
        match self.0.await {
            Ok(()) => match effects.read_snapshot().await {
                Ok(snapshot) => Ok(handle_get_vessel_snapshot(
                    VesselSnapshotReadOutcome::Completed(snapshot),
                    effects.wsf_status(),
                )),
                Err(_) => Ok(vessel_refresh_failure_response(effects.wsf_status())),
            },
            Err(RefreshFailure::Rejected) => {
                Ok(vessel_refresh_failure_response(effects.wsf_status()))
            }
            Err(RefreshFailure::WorkerStopped) => Err(VesselRefreshWorkerStopped),
        }
    }
}
