//! Bind true asynchronous WSF foreground effects to one shared JSON provider actor.

use std::future::Future;

use crate::persistence::wsf_capacity_observation_insert::CapacityObservationInsertTransport;

use super::{
    forecast_worker_input::{
        ForecastWorkerCrossingIdentity, ForecastWorkerPrivateCrossingObservation,
        ForecastWorkerPrivateCrossingPort,
    },
    leaderboard_vessel_snapshot_ingestion::LeaderboardVesselSnapshotPersistence,
    wsf_capacity_async_cache::{
        WsfCapacityAsyncCache, WsfCapacityAsyncCacheError, WsfCapacityAsyncCachePort,
    },
    wsf_capacity_group_async::{WsfCapacityGroupAsyncFailure, WsfCapacityGroupTransactionOwner},
    wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
    wsf_capacity_provider::{WsfCapacityLocalFailure, WsfCapacityProvider},
    wsf_capacity_refresh_async::{
        WsfCapacityRefreshAsyncError, WsfCapacityRefreshAsyncResult, refresh_wsf_capacity_async,
    },
    wsf_corrected_departure::CorrectedDepartureEffects,
    wsf_job_json_async_provider::{WsfJobJsonAsyncClient, WsfJobJsonAsyncTransport},
    wsf_job_json_provider::WsfJobJsonParser,
    wsf_json_provider::WsfJsonTimeout,
    wsf_public_schedule_cache::{WsfPublicScheduleCache, WsfPublicScheduleHandle},
    wsf_scheduled_forecast::{
        WsfScheduledForecastAdmissionFault, WsfScheduledForecastAsyncEffects,
        WsfScheduledForecastStart,
    },
    wsf_short_refresh::{
        WsfBackgroundRefresh, WsfBackgroundStart, WsfBackgroundToken, WsfShortRefreshAsyncEffects,
    },
    wsf_vessel_status_async::{
        WsfVesselStatusAsync, WsfVesselStatusAsyncCache, WsfVesselStatusAsyncError,
    },
    wsf_vessel_status_provider::{WsfVesselLocationsLocalFailure, WsfVesselLocationsProvider},
};

/// Delegate notification and detached background initiation without owning their runtimes.
pub trait WsfShortRefreshAsyncLaunchEffects: ForecastWorkerPrivateCrossingPort {
    type Error;

    /// Read the exact clock requested by an admitted background guard.
    fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64;

    /// Await loading all notification senders before any category send.
    fn load_notification_senders(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_;

    /// Await cancellation notification dispatch first.
    fn send_cancellation_notifications(
        &mut self,
    ) -> impl Future<Output = Result<(), Self::Error>> + '_;

    /// Await delay notification dispatch second.
    fn send_delay_notifications(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_;

    /// Await sailing-lifecycle notification dispatch third.
    fn send_sailing_lifecycle_notifications(
        &mut self,
    ) -> impl Future<Output = Result<(), Self::Error>> + '_;

    /// Transfer an exactly admitted estimate request to its detached listener.
    fn launch_estimates(&mut self, start: WsfScheduledForecastStart);

    /// Record typed estimate admission rejection without fabricating a worker result.
    fn reject_estimates(&mut self, fault: &WsfScheduledForecastAdmissionFault);

    /// Initiate detached tide refresh after its outer guard admits it.
    fn start_tide(&mut self, token: WsfBackgroundToken) -> Result<WsfBackgroundStart, Self::Error>;

    /// Initiate detached weather refresh independently after tide admission.
    fn start_weather(
        &mut self,
        token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error>;
}

/// Retain the exact actor or delegated launch boundary that rejected foreground work.
#[derive(Debug)]
pub enum WsfShortRefreshAsyncEffectError<V, C, L> {
    Vessel(V),
    Capacity(C),
    Launch(L),
}

/// Name the concrete failure graph produced by the actual vessel and capacity actors.
pub type WsfShortRefreshAsyncCompositionError<VC, CP, CD, L> = WsfShortRefreshAsyncEffectError<
    WsfVesselStatusAsyncError<
        WsfVesselLocationsLocalFailure,
        <VC as CorrectedDepartureEffects>::UpdateTask,
        <VC as CorrectedDepartureEffects>::Error,
    >,
    WsfCapacityRefreshAsyncError<
        WsfCapacityLocalFailure,
        WsfCapacityAsyncCacheError<<CP as WsfCapacityProjectedTimingClock>::Error>,
        WsfCapacityGroupAsyncFailure<
            CD,
            WsfCapacityAsyncCacheError<<CP as WsfCapacityProjectedTimingClock>::Error>,
        >,
    >,
    <L as WsfShortRefreshAsyncLaunchEffects>::Error,
>;

/// Borrow all per-run actors needed by one admitted short-refresh foreground.
///
/// The same endpoint client supplies both actors and revalidates any bound request admission.
/// No provider, parser, or transport borrow spans either awaited actor.
pub struct WsfShortRefreshAsyncComposition<'a, 'owner, T, P, VC, VD, CP, CD, L> {
    client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
    access_code: &'a str,
    timeout: WsfJsonTimeout,
    vessel_status: &'a mut WsfVesselStatusAsync,
    vessel_cache: &'a mut VC,
    vessel_persistence: &'a mut VD,
    schedule_cache: &'a WsfPublicScheduleCache,
    capacity_cache_port: &'a mut CP,
    capacity_persistence: &'a mut CD,
    launch: &'a mut L,
}

impl<'a, 'owner, T, P, VC, VD, CP, CD, L>
    WsfShortRefreshAsyncComposition<'a, 'owner, T, P, VC, VD, CP, CD, L>
{
    /// Borrow the one shared provider lifecycle and every existing actor authority.
    #[expect(
        clippy::too_many_arguments,
        reason = "the composition keeps independent runtime authorities explicit"
    )]
    pub fn new(
        client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
        access_code: &'a str,
        timeout: WsfJsonTimeout,
        vessel_status: &'a mut WsfVesselStatusAsync,
        vessel_cache: &'a mut VC,
        vessel_persistence: &'a mut VD,
        schedule_cache: &'a WsfPublicScheduleCache,
        capacity_cache_port: &'a mut CP,
        capacity_persistence: &'a mut CD,
        launch: &'a mut L,
    ) -> Self {
        Self {
            client,
            access_code,
            timeout,
            vessel_status,
            vessel_cache,
            vessel_persistence,
            schedule_cache,
            capacity_cache_port,
            capacity_persistence,
            launch,
        }
    }
}

impl<T, P, VC, VD, CP, CD, L> WsfShortRefreshAsyncEffects
    for WsfShortRefreshAsyncComposition<'_, '_, T, P, VC, VD, CP, CD, L>
where
    T: WsfJobJsonAsyncTransport,
    P: WsfJobJsonParser,
    P::Error: 'static,
    VC: WsfVesselStatusAsyncCache,
    VC::UpdateTask: Future<Output = Result<(), VC::Error>>,
    VD: LeaderboardVesselSnapshotPersistence,
    CP: WsfCapacityAsyncCachePort,
    CD: WsfCapacityGroupTransactionOwner,
    CD::Transaction: CapacityObservationInsertTransport,
    L: WsfShortRefreshAsyncLaunchEffects,
{
    type Error = WsfShortRefreshAsyncCompositionError<VC, CP, CD, L>;
    type Schedules = Vec<WsfPublicScheduleHandle>;

    /// Await the actual vessel actor before constructing the capacity request adapter.
    async fn update_vessel_status(&mut self) -> Result<(), Self::Error> {
        let mut provider =
            WsfVesselLocationsProvider::new(self.client, self.access_code, self.timeout);
        self.vessel_status
            .update(&mut provider, self.vessel_cache, self.vessel_persistence)
            .await
            .map(|_| ())
            .map_err(WsfShortRefreshAsyncEffectError::Vessel)
    }

    /// Await the actual capacity actor and normalize successful source skips to no schedules.
    async fn update_capacity(&mut self) -> Result<Self::Schedules, Self::Error> {
        let mut provider = WsfCapacityProvider::new(self.client, self.access_code, self.timeout);
        let mut cache = WsfCapacityAsyncCache::new(self.schedule_cache, self.capacity_cache_port);
        let outcome =
            refresh_wsf_capacity_async(&mut provider, &mut cache, self.capacity_persistence)
                .await
                .map_err(WsfShortRefreshAsyncEffectError::Capacity)?;
        // both decoded and upstream-unavailable skips launch no estimates
        Ok(match outcome {
            WsfCapacityRefreshAsyncResult::SkippedNoResponse { .. } => Vec::new(),
            WsfCapacityRefreshAsyncResult::Refreshed {
                affected_schedules, ..
            } => affected_schedules,
        })
    }

    /// Preserve the source empty-schedule guard before its estimate clock read.
    fn schedules_are_empty(schedules: &Self::Schedules) -> bool {
        schedules.is_empty()
    }

    /// Delegate only the exact clock admitted by the outer background guard.
    fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64 {
        self.launch.now_ms(kind)
    }

    /// Await notification module loading through the existing launch boundary.
    async fn load_notification_senders(&mut self) -> Result<(), Self::Error> {
        self.launch
            .load_notification_senders()
            .await
            .map_err(WsfShortRefreshAsyncEffectError::Launch)
    }

    /// Await cancellation dispatch before either later notification category.
    async fn send_cancellation_notifications(&mut self) -> Result<(), Self::Error> {
        self.launch
            .send_cancellation_notifications()
            .await
            .map_err(WsfShortRefreshAsyncEffectError::Launch)
    }

    /// Await delay dispatch only after cancellation completes successfully.
    async fn send_delay_notifications(&mut self) -> Result<(), Self::Error> {
        self.launch
            .send_delay_notifications()
            .await
            .map_err(WsfShortRefreshAsyncEffectError::Launch)
    }

    /// Await sailing-lifecycle dispatch as the final notification category.
    async fn send_sailing_lifecycle_notifications(&mut self) -> Result<(), Self::Error> {
        self.launch
            .send_sailing_lifecycle_notifications()
            .await
            .map_err(WsfShortRefreshAsyncEffectError::Launch)
    }

    /// Delegate tide initiation while preserving its detached task custody.
    fn start_tide(&mut self, token: WsfBackgroundToken) -> Result<WsfBackgroundStart, Self::Error> {
        self.launch
            .start_tide(token)
            .map_err(WsfShortRefreshAsyncEffectError::Launch)
    }

    /// Delegate weather initiation independently after tide admission.
    fn start_weather(
        &mut self,
        token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        self.launch
            .start_weather(token)
            .map_err(WsfShortRefreshAsyncEffectError::Launch)
    }
}

impl<T, P, VC, VD, CP, CD, L> ForecastWorkerPrivateCrossingPort
    for WsfShortRefreshAsyncComposition<'_, '_, T, P, VC, VD, CP, CD, L>
where
    L: WsfShortRefreshAsyncLaunchEffects,
{
    /// Delegate exact private crossing observation to the forecast launch owner.
    fn observe_private_crossing(
        &mut self,
        identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        self.launch.observe_private_crossing(identity)
    }
}

impl<T, P, VC, VD, CP, CD, L> WsfScheduledForecastAsyncEffects
    for WsfShortRefreshAsyncComposition<'_, '_, T, P, VC, VD, CP, CD, L>
where
    T: WsfJobJsonAsyncTransport,
    P: WsfJobJsonParser,
    P::Error: 'static,
    VC: WsfVesselStatusAsyncCache,
    VC::UpdateTask: Future<Output = Result<(), VC::Error>>,
    VD: LeaderboardVesselSnapshotPersistence,
    CP: WsfCapacityAsyncCachePort,
    CD: WsfCapacityGroupTransactionOwner,
    CD::Transaction: CapacityObservationInsertTransport,
    L: WsfShortRefreshAsyncLaunchEffects,
{
    /// Transfer exact worker custody to the existing detached forecast listener.
    fn launch_estimates(&mut self, start: WsfScheduledForecastStart) {
        self.launch.launch_estimates(start);
    }

    /// Preserve typed estimate rejection through the existing forecast supervisor.
    fn reject_estimates(&mut self, fault: &WsfScheduledForecastAdmissionFault) {
        self.launch.reject_estimates(fault);
    }
}

#[cfg(test)]
#[path = "wsf_short_refresh_async_effects_tests.rs"]
mod tests;
