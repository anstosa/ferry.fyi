//! Connect the published WSF cache to the cache-only route and passive SSR.

use std::{future::Future, rc::Rc};

use crate::{
    contract::{Vessel, WsfStatus},
    jobs::{
        forecast_public_background_refresh::PublicForecastWorkerStart,
        forecast_public_named_zone::{PublicForecastNamedZoneError, PublicForecastNamedZones},
        forecast_public_request::PublicForecastTimerPort,
        forecast_public_wait::PublicForecastTimeout,
        forecast_worker_input::{
            ForecastWorkerCrossingIdentity, ForecastWorkerPrivateCrossingObservation,
            ForecastWorkerPrivateCrossingPort,
        },
        public_schedule_historical_read::{
            PublicHistoricalCrossing, PublicScheduleHistoricalPort, PublicScheduleHistoricalQuery,
        },
        public_schedule_live_refresh::PublicLiveScheduleWork,
        wsf_public_schedule_cache::{WsfPublicScheduleCache, WsfPublicScheduleHandle},
        wsf_public_schedule_record::WsfPublicScheduleRecord,
    },
};

use super::{
    public_schedule_route_wire::{PublicScheduleRouteErrorPort, PublicScheduleRouteStatusPort},
    public_schedule_service::{
        PublicScheduleActivePort, PublicScheduleCachePort, PublicSchedulePassivePort,
        PublicScheduleRefreshInput,
    },
};

/// Sample clocks and status at the same service steps as the original owner loop.
pub trait WsfPublicScheduleReadClock {
    /// Sample the current ECMAScript epoch millisecond instant.
    fn now_milliseconds(&mut self) -> f64;

    /// Sample the current ordinary API WSF status object.
    fn wsf_status(&mut self) -> WsfStatus;
}

/// Own the active launch effects without granting them to passive schedule reads.
pub trait WsfPublicScheduleActiveEffects:
    PublicForecastTimerPort + ForecastWorkerPrivateCrossingPort
{
    /// Launch one directed provider refresh under its detached service claim.
    fn launch_live_refresh(
        &mut self,
        raw: PublicScheduleRefreshInput,
        work: PublicLiveScheduleWork,
    );

    /// Launch one separately admitted forecast worker under its exact receipt.
    fn launch_schedule_forecast(&mut self, worker: PublicForecastWorkerStart);
}

/// Borrow the live cache while keeping passive and active capabilities explicit.
pub struct WsfPublicScheduleRead<'a, C, H = (), N = (), E = ()> {
    pub cache: &'a WsfPublicScheduleCache,
    pub clock: C,
    pub effects: E,
    pub history: H,
    pub named_zones: N,
}

impl<C: WsfPublicScheduleReadClock, H, N, E> PublicScheduleCachePort
    for WsfPublicScheduleRead<'_, C, H, N, E>
{
    type LiveHandle = WsfPublicScheduleHandle;
    type LiveSnapshot = Rc<WsfPublicScheduleRecord>;

    /// Read the original WSF object without normalizing away partial fields.
    fn cached_schedule(&mut self, key: &str) -> Option<Self::LiveHandle> {
        self.cache.get(key)
    }

    /// Freeze the current revision only when the read is actually available.
    fn project_live_schedule(&mut self, original: &Self::LiveHandle) -> Self::LiveSnapshot {
        original.snapshot()
    }

    /// Read the bound clock instead of inferring time from the schedule.
    fn now_milliseconds(&mut self) -> f64 {
        self.clock.now_milliseconds()
    }
}

impl<C: WsfPublicScheduleReadClock, H, N, E> PublicScheduleRouteStatusPort
    for WsfPublicScheduleRead<'_, C, H, N, E>
{
    /// Obtain the current status only when the ordinary response is sent.
    fn wsf_status(&mut self) -> WsfStatus {
        self.clock.wsf_status()
    }
}

impl<C, H: PublicScheduleHistoricalPort, N, E> PublicScheduleRouteErrorPort<H::Error>
    for WsfPublicScheduleRead<'_, C, H, N, E>
where
    E: PublicScheduleRouteErrorPort<H::Error>,
{
    /// Preserve exact route error metadata from the active effects owner.
    fn schedule_error_hints<'a>(
        &self,
        error: &'a super::public_schedule_service::PublicScheduleServiceError<H::Error>,
    ) -> crate::http::api_policy::ErrorHints<'a> {
        self.effects.schedule_error_hints(error)
    }
}

impl<C, H: PublicScheduleHistoricalPort, N, E> PublicScheduleHistoricalPort
    for WsfPublicScheduleRead<'_, C, H, N, E>
{
    type Error = H::Error;

    /// Delegate the exact directed read to the supplied historical statement owner.
    fn read_ordered_public_crossings<'a>(
        &'a mut self,
        query: PublicScheduleHistoricalQuery<'a>,
    ) -> impl Future<Output = Result<Vec<PublicHistoricalCrossing>, Self::Error>> + 'a {
        self.history.read_ordered_public_crossings(query)
    }

    /// Preserve historical vessel cache resolution from the same read authority.
    fn cached_historical_vessel(&mut self, id: &str) -> Option<Vessel> {
        self.history.cached_historical_vessel(id)
    }

    /// Preserve the bound server-local WUID formatting.
    fn historical_wuid(&mut self, departure_seconds: f64) -> Result<String, Self::Error> {
        self.history.historical_wuid(departure_seconds)
    }
}

impl<C, H, N: PublicForecastNamedZones, E> PublicForecastNamedZones
    for WsfPublicScheduleRead<'_, C, H, N, E>
{
    /// Query the explicitly bound named timezone authority only.
    fn offset_seconds(
        &mut self,
        name: &str,
        utc_millis: i64,
    ) -> Result<Option<i32>, PublicForecastNamedZoneError> {
        self.named_zones.offset_seconds(name, utc_millis)
    }

    /// Retain the provider's proven timezone interval.
    fn offset_bounds_seconds(&self, name: &str) -> (i32, i32) {
        self.named_zones.offset_bounds_seconds(name)
    }
}

impl<C, H, N, E> PublicSchedulePassivePort for WsfPublicScheduleRead<'_, C, H, N, E>
where
    C: WsfPublicScheduleReadClock,
    H: PublicScheduleHistoricalPort,
    N: PublicForecastNamedZones,
{
    /// Source truthiness treats missing readiness as not ready.
    fn core_ready(&mut self) -> bool {
        self.clock.wsf_status().core_ready == Some(true)
    }
}

impl<C, H, N, E: PublicForecastTimerPort> PublicForecastTimerPort
    for WsfPublicScheduleRead<'_, C, H, N, E>
{
    type Handle = E::Handle;

    /// Delegate the exact request deadline to the active effects owner.
    fn start_public_forecast_timer(
        &mut self,
        delay_milliseconds: u64,
        notify: PublicForecastTimeout,
    ) -> Self::Handle {
        self.effects
            .start_public_forecast_timer(delay_milliseconds, notify)
    }
}

impl<C, H, N, E: ForecastWorkerPrivateCrossingPort> ForecastWorkerPrivateCrossingPort
    for WsfPublicScheduleRead<'_, C, H, N, E>
{
    /// Delegate private crossing reads only after active forecast admission.
    fn observe_private_crossing(
        &mut self,
        identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        self.effects.observe_private_crossing(identity)
    }
}

impl<C, H, N, E> PublicScheduleActivePort for WsfPublicScheduleRead<'_, C, H, N, E>
where
    C: WsfPublicScheduleReadClock,
    H: PublicScheduleHistoricalPort,
    N: PublicForecastNamedZones,
    E: WsfPublicScheduleActiveEffects,
{
    /// Transfer a directed live refresh to the bound detached effects owner.
    fn launch_live_refresh(
        &mut self,
        raw: PublicScheduleRefreshInput,
        work: PublicLiveScheduleWork,
    ) {
        self.effects.launch_live_refresh(raw, work);
    }

    /// Transfer one admitted forecast worker to the bound supervisor.
    fn launch_schedule_forecast(&mut self, worker: PublicForecastWorkerStart) {
        self.effects.launch_schedule_forecast(worker);
    }
}

#[cfg(test)]
#[path = "wsf_public_schedule_read_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "wsf_public_schedule_history_tests.rs"]
mod history_tests;

#[cfg(test)]
#[path = "wsf_public_active_schedule_tests.rs"]
mod active_tests;
