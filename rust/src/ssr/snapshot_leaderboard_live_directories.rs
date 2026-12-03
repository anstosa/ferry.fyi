//! Borrow leaderboard labels from current retained Terminal and Vessel publications.

use std::rc::Rc;

use crate::jobs::{
    wsf_bulletin_cache::WsfBulletinHandle, wsf_camera_model_cache::WsfCameraHandle,
    wsf_route_static_authority::WsfRouteStaticMetadata,
    wsf_terminal_cache_effects::WsfRefreshTerminalCache, wsf_terminal_refresh::TerminalCacheRecord,
    wsf_vessel_metadata_refresh::VesselMetadataRecord,
    wsf_vessel_model_cache::WsfVesselModelCacheRead,
};

use super::{
    snapshot_leaderboard_loader::{LeaderboardTerminalsRead, LeaderboardVesselsRead},
    snapshot_leaderboard_sources::{LeaderboardTerminalSummary, LeaderboardVesselSummary},
};

type ActualTerminalRecord = TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle>;

/// Retain current terminal record revisions without copying complete Terminal values.
pub struct LiveLeaderboardTerminals {
    records: Vec<Rc<ActualTerminalRecord>>,
}

impl LeaderboardTerminalsRead for LiveLeaderboardTerminals {
    /// Borrow only property key, public ID, and label for the callback lifetime.
    fn with_public_values<T>(
        &self,
        use_values: impl FnOnce(&[LeaderboardTerminalSummary<'_>]) -> T,
    ) -> T {
        let summaries = self
            .records
            .iter()
            .map(|record| LeaderboardTerminalSummary {
                id: &record.id,
                name: &record.name,
                source_key: &record.id,
            })
            .collect::<Vec<_>>();
        use_values(&summaries)
    }
}

/// Retain current vessel metadata revisions without retaining or validating status.
pub struct LiveLeaderboardVessels {
    records: Vec<Rc<VesselMetadataRecord>>,
}

impl LeaderboardVesselsRead for LiveLeaderboardVessels {
    /// Borrow only property key, public ID, and label for the callback lifetime.
    fn with_public_values<T>(
        &self,
        use_values: impl FnOnce(&[LeaderboardVesselSummary<'_>]) -> T,
    ) -> T {
        let summaries = self
            .records
            .iter()
            .map(|record| LeaderboardVesselSummary {
                id: &record.id,
                name: &record.name,
                source_key: &record.id,
            })
            .collect::<Vec<_>>();
        use_values(&summaries)
    }
}

/// Freeze current terminal record revisions in JavaScript own-property order.
pub fn capture_live_leaderboard_terminals(
    cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
) -> LiveLeaderboardTerminals {
    let records = cache
        .ordered_handles()
        .into_iter()
        .map(|terminal| Rc::clone(&terminal.publication().record))
        .collect();
    LiveLeaderboardTerminals { records }
}

/// Freeze current vessel metadata revisions in JavaScript own-property order.
pub fn capture_live_leaderboard_vessels(cache: &WsfVesselModelCacheRead) -> LiveLeaderboardVessels {
    let records = cache
        .ordered_handles()
        .into_iter()
        .map(|vessel| Rc::clone(&vessel.publication().metadata))
        .collect();
    LiveLeaderboardVessels { records }
}

#[cfg(test)]
#[path = "snapshot_leaderboard_live_directories_tests.rs"]
mod tests;
