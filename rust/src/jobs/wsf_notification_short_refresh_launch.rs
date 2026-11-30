//! Bind statically linked WSF notification actors to the async short-refresh launch seam.

use super::{
    forecast_worker_input::{
        ForecastWorkerCrossingIdentity, ForecastWorkerPrivateCrossingObservation,
        ForecastWorkerPrivateCrossingPort,
    },
    wsf_notification_actor_composition::{
        WsfCancellationActorCompositionError, WsfDelayActorCompositionError,
        WsfLifecycleActorCompositionError, WsfNotificationActorComposition,
        WsfNotificationCategorySource,
    },
    wsf_notification_recipients::{WsfNotificationRecipientsError, WsfNotificationRecipientsPort},
    wsf_scheduled_forecast::{WsfScheduledForecastAdmissionFault, WsfScheduledForecastStart},
    wsf_short_refresh::{WsfBackgroundRefresh, WsfBackgroundStart, WsfBackgroundToken},
    wsf_short_refresh_async_effects::WsfShortRefreshAsyncLaunchEffects,
};

/// Preserve delegated runtime failures separately from each actual notification actor.
#[derive(Debug, PartialEq)]
pub enum WsfNotificationShortRefreshLaunchError<L, C, D, S> {
    Delegate(L),
    Cancellation(C),
    Delay(D),
    SailingLifecycle(S),
}

/// Name the complete typed error graph for one source, recipient runtime, and launch delegate.
pub type WsfNotificationShortRefreshError<L, S, P> = WsfNotificationShortRefreshLaunchError<
    <L as WsfShortRefreshAsyncLaunchEffects>::Error,
    WsfCancellationActorCompositionError<
        <S as WsfNotificationCategorySource>::CancellationSnapshotError,
        <S as WsfNotificationCategorySource>::CancellationRuntimeError,
        WsfNotificationRecipientsError<<P as WsfNotificationRecipientsPort>::RuntimeError>,
    >,
    WsfDelayActorCompositionError<
        <S as WsfNotificationCategorySource>::DelaySnapshotError,
        <S as super::wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock>::Error,
        WsfNotificationRecipientsError<<P as WsfNotificationRecipientsPort>::RuntimeError>,
    >,
    WsfLifecycleActorCompositionError<
        <S as WsfNotificationCategorySource>::LifecycleSnapshotError,
        WsfNotificationRecipientsError<<P as WsfNotificationRecipientsPort>::RuntimeError>,
    >,
>;

/// Borrow persistent notification state while leaving non-notification custody with its owner.
pub struct WsfNotificationShortRefreshLaunch<'a, L, S, P> {
    delegate: &'a mut L,
    source: &'a mut S,
    notifications: &'a mut WsfNotificationActorComposition<P>,
}

impl<'a, L, S, P> WsfNotificationShortRefreshLaunch<'a, L, S, P> {
    /// Bind one short-refresh invocation to persistent actor state and current source access.
    pub const fn new(
        delegate: &'a mut L,
        source: &'a mut S,
        notifications: &'a mut WsfNotificationActorComposition<P>,
    ) -> Self {
        Self {
            delegate,
            source,
            notifications,
        }
    }
}

impl<L, S, P> ForecastWorkerPrivateCrossingPort for WsfNotificationShortRefreshLaunch<'_, L, S, P>
where
    L: WsfShortRefreshAsyncLaunchEffects,
{
    /// Delegate private crossing reads to the existing forecast authority.
    fn observe_private_crossing(
        &mut self,
        identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        self.delegate.observe_private_crossing(identity)
    }
}

impl<L, S, P> WsfShortRefreshAsyncLaunchEffects for WsfNotificationShortRefreshLaunch<'_, L, S, P>
where
    L: WsfShortRefreshAsyncLaunchEffects,
    S: WsfNotificationCategorySource,
    P: WsfNotificationRecipientsPort,
{
    type Error = WsfNotificationShortRefreshError<L, S, P>;

    /// Delegate only an outer background guard's admitted clock read.
    fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64 {
        self.delegate.now_ms(kind)
    }

    /// Confirm compile-time Rust linkage without emulating Node's dynamic module load.
    async fn load_notification_senders(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Run the actual cancellation actor against its independently observed source snapshot.
    async fn send_cancellation_notifications(&mut self) -> Result<(), Self::Error> {
        self.notifications
            .send_cancellations(self.source)
            .await
            .map(|_| ())
            .map_err(WsfNotificationShortRefreshLaunchError::Cancellation)
    }

    /// Run the actual delay actor only after the outer short-refresh sequence permits it.
    async fn send_delay_notifications(&mut self) -> Result<(), Self::Error> {
        self.notifications
            .send_delays(self.source)
            .await
            .map(|_| ())
            .map_err(WsfNotificationShortRefreshLaunchError::Delay)
    }

    /// Run the actual sailing-lifecycle actor as the final notification category.
    async fn send_sailing_lifecycle_notifications(&mut self) -> Result<(), Self::Error> {
        self.notifications
            .send_sailing_lifecycle(self.source)
            .await
            .map(|_| ())
            .map_err(WsfNotificationShortRefreshLaunchError::SailingLifecycle)
    }

    /// Transfer detached forecast custody through the existing listener authority.
    fn launch_estimates(&mut self, start: WsfScheduledForecastStart) {
        self.delegate.launch_estimates(start);
    }

    /// Preserve exact forecast admission evidence through the existing supervisor.
    fn reject_estimates(&mut self, fault: &WsfScheduledForecastAdmissionFault) {
        self.delegate.reject_estimates(fault);
    }

    /// Delegate admitted tide initiation without joining its detached custody.
    fn start_tide(&mut self, token: WsfBackgroundToken) -> Result<WsfBackgroundStart, Self::Error> {
        self.delegate
            .start_tide(token)
            .map_err(WsfNotificationShortRefreshLaunchError::Delegate)
    }

    /// Delegate admitted weather initiation independently after tide.
    fn start_weather(
        &mut self,
        token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        self.delegate
            .start_weather(token)
            .map_err(WsfNotificationShortRefreshLaunchError::Delegate)
    }
}
