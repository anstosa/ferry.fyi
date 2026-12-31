//! Read the actual current WSF model publications for notification categories.

use std::rc::Rc;

use super::{
    wsf_lifecycle_vessel_observation::WsfLifecycleVesselObservation,
    wsf_notification_cache_source::{WsfNotificationCacheDirectory, WsfNotificationCacheTerminal},
    wsf_terminal_model_cache::WsfTerminalModelCache,
    wsf_vessel_model_cache::{WsfVesselModelCacheRead, WsfVesselPublication},
};

/// Resolve current models independently of retained schedule revisions.
pub struct WsfNotificationModelDirectory<'a, B, C, R> {
    terminals: &'a WsfTerminalModelCache<B, C, R>,
    vessels: WsfVesselModelCacheRead,
}

impl<'a, B, C, R> WsfNotificationModelDirectory<'a, B, C, R> {
    /// Borrow terminals and retain a lookup-only view of the actual Vessel index.
    pub fn new(
        terminals: &'a WsfTerminalModelCache<B, C, R>,
        vessels: WsfVesselModelCacheRead,
    ) -> Self {
        Self { terminals, vessels }
    }
}

impl<B, C, R> WsfNotificationCacheDirectory for WsfNotificationModelDirectory<'_, B, C, R> {
    /// Project only the fields read by notification categories.
    fn notification_terminal(&self, terminal_id: &str) -> Option<WsfNotificationCacheTerminal> {
        let publication = self.terminals.get(terminal_id)?.publication();
        let record = &publication.record;
        Some(WsfNotificationCacheTerminal {
            has_overhead_loading: record.has_overhead_loading,
            id: record.id.clone(),
            latitude: record.latitude,
            longitude: record.longitude,
            name: record.name.clone(),
            slug: publication
                .static_data
                .as_ref()
                .map(|data| data.slug.clone()),
        })
    }

    /// Resolve current vessel fields without requiring complete public metadata.
    fn notification_vessel(&self, vessel_id: &str) -> Option<WsfLifecycleVesselObservation> {
        self.vessels
            .get(vessel_id)
            .map(|vessel| WsfLifecycleVesselObservation::current(&vessel))
    }

    /// read the coherent live publication by stable vessel identity
    fn notification_vessel_publication(&self, vessel_id: &str) -> Option<Rc<WsfVesselPublication>> {
        self.vessels
            .get(vessel_id)
            .map(|vessel| vessel.publication())
    }
}

#[cfg(test)]
#[path = "wsf_notification_model_directory_tests.rs"]
mod tests;
