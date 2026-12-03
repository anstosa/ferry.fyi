//! Route foreground WSF refreshes through their existing detached flight and active owner.

use super::{CurrentWsfStatus, InvalidOutput, Output, State, live_scheduler::OperationRequests};
use ferry_application::{
    api::{
        bulletin_refresh::{BulletinRefreshEffects, BulletinRefreshGate},
        ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
        ordinary_wsf_refresh_application::{
            WsfRefreshApplication, WsfRefreshTask, begin_wsf_refresh,
        },
        vessel_refresh::{LocalVesselRefreshEffects, VesselRefreshGate},
    },
    http::{freshness::Freshness, ordinary_request_body::BoundOrdinaryApplicationRequest},
};
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Default)]
pub(super) struct Refresh {
    vessels: VesselRefreshGate,
    bulletins: BulletinRefreshGate,
    active: OnceLock<OperationRequests>,
}

impl Refresh {
    /// Accept only the separately launched active scheduler capability.
    pub(super) fn install(&self, active: OperationRequests) -> bool {
        self.active.set(active).is_ok()
    }

    /// Transfer the unique refresh task away from its request waiter.
    pub(super) async fn write(
        &self,
        request: BoundOrdinaryApplicationRequest<'_, Value>,
        environment: OrdinaryRuntimeEnvironment,
        state: &State,
        freshness: Freshness<'_>,
        output: &mut Output,
    ) -> Result<bool, InvalidOutput> {
        let mut status = CurrentWsfStatus(state);
        let marker = state.bulletin_publication.as_ref();
        let selected = begin_wsf_refresh(
            request,
            environment,
            &self.vessels,
            &self.bulletins,
            marker,
            &mut status,
        );
        let waiter = match selected {
            WsfRefreshApplication::Ready(response) => {
                response.write(freshness, output)?;
                return Ok(true);
            }
            WsfRefreshApplication::Join(waiter) => waiter,
            WsfRefreshApplication::Start { task, waiter } => {
                let mut effects = Effects {
                    active: self.active.get().cloned(),
                };
                // at most one detached task per installed route can outlive its client
                tokio::spawn(async move {
                    match task {
                        WsfRefreshTask::Bulletin(task) => task.run(&effects).await,
                        WsfRefreshTask::Vessel(task) => task.run_local(&mut effects).await,
                    }
                });
                waiter
            }
            WsfRefreshApplication::Other(_) => return Ok(false),
        };
        let response = waiter
            .finish_detached(
                async || {
                    state
                        .terminals
                        .as_ref()?
                        .read_vessel_refresh_snapshot()
                        .await
                },
                marker,
                &mut status,
            )
            .await
            .map_err(|_| InvalidOutput)?;
        response.write(freshness, output)?;
        Ok(true)
    }
}

struct Effects {
    active: Option<OperationRequests>,
}

impl BulletinRefreshEffects for Effects {
    type Error = ();

    /// Admit only the force-bulletins source lane, never widening cadence or provider scope.
    async fn refresh_terminals(&self, force_bulletins: bool) -> Result<(), ()> {
        if !force_bulletins {
            return Err(());
        }
        self.active
            .as_ref()
            .ok_or(())?
            .refresh_bulletins()
            .await
            .map_err(|_| ())
    }
}

impl LocalVesselRefreshEffects for Effects {
    type Error = ();

    /// Admit only the refresh-vessel-status effect, without any notification expansion.
    async fn update_vessel_status(&mut self) -> Result<(), ()> {
        self.active
            .as_ref()
            .ok_or(())?
            .refresh_vessels()
            .await
            .map_err(|_| ())
    }
}
