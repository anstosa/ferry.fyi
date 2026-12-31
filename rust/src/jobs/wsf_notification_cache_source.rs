//! project fresh notification-category snapshots from the actual public schedule cache.

use std::{borrow::Cow, convert::Infallible, rc::Rc};

use super::{
    wsf_cancellation_notifications::WsfNotificationTerminal,
    wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
    wsf_delay_notifications::{WsfDelayNotificationDirectory, WsfDelayNotificationTerminal},
    wsf_lifecycle_vessel_observation::WsfLifecycleVesselObservation,
    wsf_notification_actor_composition::WsfNotificationCategorySource,
    wsf_public_schedule_cache::{WsfPublicScheduleCache, WsfPublicScheduleHandle},
    wsf_public_schedule_record::WsfPublicScheduleRecord,
    wsf_sailing_lifecycle_notifications::{
        WsfSailingLifecycleBaseUrl, WsfSailingLifecycleCache, WsfSailingLifecycleClock,
        WsfSailingLifecycleTerminal,
    },
    wsf_terminal_refresh::WsfTerminalCoordinatePresence,
    wsf_vessel_model_cache::WsfVesselPublication,
};

/// own the actual cached terminal fields shared by all three notification categories.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfNotificationCacheTerminal {
    pub has_overhead_loading: bool,
    pub id: String,
    pub latitude: WsfTerminalCoordinatePresence,
    pub longitude: WsfTerminalCoordinatePresence,
    pub name: String,
    pub slug: Option<String>,
}

/// read current terminal and vessel records without copying their cache implementation.
pub trait WsfNotificationCacheDirectory {
    /// read only current terminal fields used by notification actors.
    fn notification_terminal(&self, terminal_id: &str) -> Option<WsfNotificationCacheTerminal>;

    /// retain one current lifecycle observation without requiring a complete Vessel.
    fn notification_vessel(&self, vessel_id: &str) -> Option<WsfLifecycleVesselObservation>;

    /// retain the current upstream and receipt status for delay projection
    fn notification_vessel_publication(
        &self,
        _vessel_id: &str,
    ) -> Option<Rc<WsfVesselPublication>> {
        None
    }
}

/// supply exact clock and formatter call sites without choosing a runtime implementation.
pub trait WsfNotificationCacheClock {
    type Error;
    type PacificServiceDate: PartialEq;

    /// sample local seconds for one projected-delay calculation.
    fn projected_timing_local_now_seconds(&mut self) -> f64;

    /// project one instant to its Pacific 03:00-boundary service date.
    fn projected_timing_pacific_service_date(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error>;

    /// resolve the current cancellation service date at its source call site.
    fn cancellation_service_date(&mut self) -> Result<String, Self::Error>;

    /// format one cancellation sailing instant through the runtime local authority.
    fn cancellation_sailing_time_label(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<String, Self::Error>;

    /// sample the cancellation message timestamp.
    fn cancellation_now_epoch_millis(&mut self) -> i64;

    /// sample the delay message timestamp.
    fn delay_now_epoch_millis(&mut self) -> i64;

    /// sample lifecycle local seconds before candidate projection.
    fn lifecycle_local_now_seconds(&mut self) -> f64;

    /// resolve the lifecycle service date for one schedule iteration.
    fn lifecycle_service_date(&mut self) -> String;

    /// sample one lifecycle message timestamp.
    fn lifecycle_date_now_millis(&mut self) -> i64;
}

/// retain schedule revisions and resolve directory rows only when the actor asks.
pub struct WsfNotificationLifecycleSnapshot<'a, D> {
    schedules: Vec<Rc<WsfPublicScheduleRecord>>,
    directory: &'a D,
}

impl<D> WsfSailingLifecycleCache for WsfNotificationLifecycleSnapshot<'_, D>
where
    D: WsfNotificationCacheDirectory,
{
    /// borrow schedules in the public cache's observed creation order.
    fn schedules(&self) -> &[Rc<WsfPublicScheduleRecord>] {
        &self.schedules
    }

    /// resolve one terminal at the actor's exact lookup call site.
    fn terminal(&self, terminal_id: &str) -> Option<WsfSailingLifecycleTerminal<'_>> {
        let terminal = self.directory.notification_terminal(terminal_id)?;
        Some(WsfSailingLifecycleTerminal {
            has_overhead_loading: terminal.has_overhead_loading,
            id: Cow::Owned(terminal.id),
            latitude: terminal.latitude,
            longitude: terminal.longitude,
            name: Cow::Owned(terminal.name),
            slug: Cow::Owned(source_terminal_slug(terminal.slug)),
        })
    }

    /// resolve the current same-object publication at the exact actor lookup.
    fn vessel(&self, vessel_id: &str) -> Option<WsfLifecycleVesselObservation> {
        self.directory.notification_vessel(vessel_id)
    }
}

/// Match the three source route URL template interpolations for an unset static slug.
fn source_terminal_slug(slug: Option<String>) -> String {
    // ${terminal.slug} stringifies JavaScript undefined at the URL consumer, not the cache
    slug.unwrap_or_else(|| "undefined".to_owned())
}

/// join the actual ordered schedule cache to injected runtime directories and authorities.
pub struct WsfNotificationCacheSource<'a, D, C> {
    base_url: WsfSailingLifecycleBaseUrl,
    cache: &'a WsfPublicScheduleCache,
    clock: &'a mut C,
    directory: &'a D,
}

impl<'a, D, C> WsfNotificationCacheSource<'a, D, C> {
    /// construct one held adapter around the canonical cache and validated public origin.
    pub const fn new(
        cache: &'a WsfPublicScheduleCache,
        directory: &'a D,
        clock: &'a mut C,
        base_url: WsfSailingLifecycleBaseUrl,
    ) -> Self {
        Self {
            base_url,
            cache,
            clock,
            directory,
        }
    }

    /// retain current schedule revisions in one category's observed source order.
    fn schedule_records(&self) -> Vec<Rc<WsfPublicScheduleRecord>> {
        self.cache
            .ordered_handles()
            .into_iter()
            .map(|handle| handle.snapshot())
            .collect()
    }
}

impl<D, C> WsfCapacityProjectedTimingClock for WsfNotificationCacheSource<'_, D, C>
where
    C: WsfNotificationCacheClock,
{
    type Error = C::Error;
    type PacificServiceDate = C::PacificServiceDate;

    /// delegate each delay calculation's local-clock observation.
    fn local_now_seconds(&mut self) -> f64 {
        self.clock.projected_timing_local_now_seconds()
    }

    /// delegate each Pacific service-date projection without caching it.
    fn pacific_service_date(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        self.clock
            .projected_timing_pacific_service_date(epoch_seconds)
    }
}

impl<D, C> WsfDelayNotificationDirectory for WsfNotificationCacheSource<'_, D, C>
where
    D: WsfNotificationCacheDirectory,
{
    /// project the current terminal cache row to delay formatting fields.
    fn delay_notification_terminal(
        &self,
        terminal_id: &str,
    ) -> Option<WsfDelayNotificationTerminal> {
        let terminal = self.directory.notification_terminal(terminal_id)?;
        Some(WsfDelayNotificationTerminal {
            name: terminal.name,
            slug: source_terminal_slug(terminal.slug),
        })
    }

    /// borrow the same validated origin used by lifecycle formatting.
    fn delay_notification_base_url(&self) -> &str {
        self.base_url.as_str()
    }

    /// resolve live delay status through the same current vessel directory
    fn delay_notification_vessel(&self, vessel_id: &str) -> Option<Rc<WsfVesselPublication>> {
        self.directory.notification_vessel_publication(vessel_id)
    }
}

impl<D, C> WsfSailingLifecycleClock for WsfNotificationCacheSource<'_, D, C>
where
    C: WsfNotificationCacheClock,
{
    /// delegate the lifecycle actor's independent local-clock observation.
    fn local_now_seconds(&mut self) -> f64 {
        self.clock.lifecycle_local_now_seconds()
    }

    /// delegate every per-schedule lifecycle service-date observation.
    fn service_date(&mut self) -> String {
        self.clock.lifecycle_service_date()
    }

    /// delegate each lifecycle message timestamp observation.
    fn date_now_millis(&mut self) -> i64 {
        self.clock.lifecycle_date_now_millis()
    }
}

impl<'a, D, C> WsfNotificationCategorySource for WsfNotificationCacheSource<'a, D, C>
where
    D: WsfNotificationCacheDirectory,
    C: WsfNotificationCacheClock,
{
    type CancellationSnapshotError = Infallible;
    type DelaySnapshotError = Infallible;
    type LifecycleSnapshotError = Infallible;
    type CancellationRuntimeError = C::Error;
    type LifecycleSnapshot = WsfNotificationLifecycleSnapshot<'a, D>;

    /// retain cancellation revisions from a fresh ordered-handle observation.
    fn cancellation_records(
        &mut self,
    ) -> Result<Vec<Rc<WsfPublicScheduleRecord>>, Self::CancellationSnapshotError> {
        Ok(self.schedule_records())
    }

    /// return fresh live handles so delay projection retains cache identity and revisions.
    fn delay_handles(&mut self) -> Result<Vec<WsfPublicScheduleHandle>, Self::DelaySnapshotError> {
        Ok(self.cache.ordered_handles())
    }

    /// retain schedule revisions while leaving every directory lookup lazy.
    fn lifecycle_snapshot(
        &mut self,
    ) -> Result<Self::LifecycleSnapshot, Self::LifecycleSnapshotError> {
        Ok(WsfNotificationLifecycleSnapshot {
            schedules: self.schedule_records(),
            directory: self.directory,
        })
    }

    /// delegate cancellation service-date authority at its exact candidate call site.
    fn cancellation_service_date(&mut self) -> Result<String, Self::CancellationRuntimeError> {
        self.clock.cancellation_service_date()
    }

    /// project the current terminal cache row to cancellation formatting fields.
    fn cancellation_terminal(&mut self, terminal_id: &str) -> Option<WsfNotificationTerminal> {
        let terminal = self.directory.notification_terminal(terminal_id)?;
        Some(WsfNotificationTerminal {
            name: terminal.name,
            slug: source_terminal_slug(terminal.slug),
        })
    }

    /// delegate runtime-local sailing label formatting without approximating a timezone.
    fn cancellation_sailing_time_label(
        &mut self,
        time: f64,
    ) -> Result<String, Self::CancellationRuntimeError> {
        self.clock.cancellation_sailing_time_label(time)
    }

    /// borrow the same validated origin used by lifecycle formatting.
    fn cancellation_base_url(&self) -> &str {
        self.base_url.as_str()
    }

    /// delegate the cancellation message timestamp observation.
    fn cancellation_now_epoch_millis(&mut self) -> i64 {
        self.clock.cancellation_now_epoch_millis()
    }

    /// delegate the delay message timestamp observation.
    fn delay_now_epoch_millis(&mut self) -> i64 {
        self.clock.delay_now_epoch_millis()
    }

    /// borrow the already validated lifecycle origin.
    fn lifecycle_base_url(&self) -> &WsfSailingLifecycleBaseUrl {
        &self.base_url
    }
}

#[cfg(test)]
#[path = "wsf_notification_cache_source_tests.rs"]
mod tests;
