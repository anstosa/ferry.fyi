//! Bind the leaderboard SSR loader to actual privacy-filtered results and model publications.

use crate::{
    api::{
        leaderboards::{PublicLeaderboardKind, PublicLeaderboardReadRequest},
        public_content_read::PublicContent,
    },
    contract::Leaderboard,
    jobs::{
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
        wsf_vessel_model_cache::WsfVesselModelCacheRead,
    },
};

use super::{
    snapshot_leaderboard_live_directories::{
        LiveLeaderboardTerminals, LiveLeaderboardVessels, capture_live_leaderboard_terminals,
        capture_live_leaderboard_vessels,
    },
    snapshot_leaderboard_loader::{
        LeaderboardReadRequest, LeaderboardResultRead, LeaderboardSnapshotServices,
        LeaderboardSourceUnavailable,
    },
    snapshot_leaderboard_sources::LeaderboardEntityKind,
};

impl LeaderboardResultRead for Leaderboard {
    /// Borrow the actual privacy-filtered service result without copying its ranks.
    fn with_public_value<T>(&self, use_value: impl FnOnce(&Leaderboard) -> T) -> T {
        use_value(self)
    }
}

/// Hold actual cache custody and the three source-owner invocation boundaries.
pub struct LiveLeaderboardSnapshotServices<'a, F, C, L> {
    terminals: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    vessels: &'a WsfVesselModelCacheRead,
    feature: F,
    content: C,
    leaderboard: L,
}

impl<'a, F, C, L> LiveLeaderboardSnapshotServices<'a, F, C, L> {
    /// Retain source callbacks without reading anything before route/feature admission.
    pub const fn new(
        terminals: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
        vessels: &'a WsfVesselModelCacheRead,
        feature: F,
        content: C,
        leaderboard: L,
    ) -> Self {
        Self {
            terminals,
            vessels,
            feature,
            content,
            leaderboard,
        }
    }
}

impl<F, C, L, FeatureError, ContentError, LeaderboardError> LeaderboardSnapshotServices
    for LiveLeaderboardSnapshotServices<'_, F, C, L>
where
    F: Fn() -> Result<bool, FeatureError>,
    C: Fn() -> Result<PublicContent, ContentError>,
    L: Fn(PublicLeaderboardReadRequest) -> Result<Leaderboard, LeaderboardError>,
{
    type Content = PublicContent;
    type Terminals = LiveLeaderboardTerminals;
    type Vessels = LiveLeaderboardVessels;
    type Leaderboard = Leaderboard;

    /// Sample the actual anonymous feature before any other source.
    fn read_leaderboards_enabled(&self) -> Result<bool, LeaderboardSourceUnavailable> {
        (self.feature)().map_err(|_| LeaderboardSourceUnavailable)
    }

    /// Transfer the public SQL/service result without a notice or rank clone.
    fn read_content(&self) -> Result<Self::Content, LeaderboardSourceUnavailable> {
        (self.content)().map_err(|_| LeaderboardSourceUnavailable)
    }

    /// Capture only current terminal metadata in actual JavaScript property order.
    fn read_terminals(&self) -> Result<Self::Terminals, LeaderboardSourceUnavailable> {
        Ok(capture_live_leaderboard_terminals(self.terminals))
    }

    /// Capture only current vessel metadata, not status or unrelated children.
    fn read_vessels(&self) -> Result<Self::Vessels, LeaderboardSourceUnavailable> {
        Ok(capture_live_leaderboard_vessels(self.vessels))
    }

    /// Invoke the same actual privacy-filtered typed service used by the API owner.
    fn read_leaderboard(
        &self,
        request: LeaderboardReadRequest<'_>,
    ) -> Result<Self::Leaderboard, LeaderboardSourceUnavailable> {
        (self.leaderboard)(PublicLeaderboardReadRequest {
            entity_id: request.entity_id.to_owned(),
            kind: match request.kind {
                LeaderboardEntityKind::Terminal => PublicLeaderboardKind::Terminal,
                LeaderboardEntityKind::Vessel => PublicLeaderboardKind::Vessel,
            },
            period: request.period,
        })
        .map_err(|_| LeaderboardSourceUnavailable)
    }
}

#[cfg(test)]
#[path = "snapshot_live_leaderboard_services_tests.rs"]
mod tests;
