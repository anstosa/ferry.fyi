//! Bind actual retained terminal and frame-service owners to the held camera route.

use std::collections::BTreeMap;

use crate::{
    contract::TerminalPoint,
    jobs::{
        wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
    },
};

use super::{
    snapshot_actual_camera_group::ActualCameraRouteGroup,
    snapshot_camera_route_loader::{
        CameraFramesReadRequest, CameraRoutePendingReads, CameraRouteSettlement,
        CameraRouteSnapshotServices, CameraRouteSourceUnavailable,
    },
    snapshot_directional_live_terminal_read::DirectionalLiveTerminalRead,
    snapshot_terminal_projection::HtmlToPlainTextOptions,
};

/// Remaining runtime effect custody for actual frame and public-content starts.
pub trait ActualCameraRouteEffects {
    type Authority: WsfBulletinNormalizationAuthority;
    type FramesRead;
    type NoticesRead;
    type FailedDrain;
    type Error;

    /// Obtain the current terminal normalization authority only at directory admission.
    fn terminal_authority(&self) -> Result<Self::Authority, Self::Error>;

    /// Start the actual frame service with the owned exact identifier occurrences.
    fn start_camera_frames(&self, camera_ids: Vec<String>) -> Self::FramesRead;

    /// Start the actual content service independently.
    fn start_notices(&self) -> Self::NoticesRead;

    /// Observe first rejection or both successful source results.
    fn settle(
        &self,
        pending: CameraRoutePendingReads<Self::FramesRead, Self::NoticesRead>,
    ) -> CameraRouteSettlement<ActualCameraRouteGroup, Self::FailedDrain>;

    /// Keep the unrejected sibling under its original source owner.
    fn retain_failed_group(&self, drain: Self::FailedDrain);

    /// Apply the original terminal HTML conversion authority.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, Self::Error>;
}

/// Retain actual source owners without creating a terminal or frame snapshot early.
pub struct ActualCameraRouteServices<'a, E> {
    cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    docks: &'a BTreeMap<String, TerminalPoint>,
    effects: E,
}

impl<'a, E> ActualCameraRouteServices<'a, E> {
    /// Bind the same actual directory used by the other directional loaders.
    pub const fn new(
        cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
        docks: &'a BTreeMap<String, TerminalPoint>,
        effects: E,
    ) -> Self {
        Self {
            cache,
            docks,
            effects,
        }
    }
}

impl<'a, E: ActualCameraRouteEffects> CameraRouteSnapshotServices
    for ActualCameraRouteServices<'a, E>
{
    type Terminals = DirectionalLiveTerminalRead<'a, E::Authority>;
    type FramesRead = E::FramesRead;
    type NoticesRead = E::NoticesRead;
    type Group = ActualCameraRouteGroup;
    type FailedDrain = E::FailedDrain;

    /// Retain the actual directory and normalization authority after admission.
    fn read_terminals(&self) -> Result<Self::Terminals, CameraRouteSourceUnavailable> {
        let authority = self
            .effects
            .terminal_authority()
            .map_err(|_| CameraRouteSourceUnavailable)?;
        Ok(DirectionalLiveTerminalRead::new(
            self.cache, self.docks, authority,
        ))
    }

    /// Transfer only raw ID occurrences to the detached frame operation.
    fn start_camera_frames(&self, request: CameraFramesReadRequest<'_>) -> Self::FramesRead {
        self.effects.start_camera_frames(
            request
                .camera_ids
                .iter()
                .map(|id| (*id).to_owned())
                .collect(),
        )
    }

    /// Keep the public content read independent of the frame result.
    fn start_notices(&self) -> Self::NoticesRead {
        self.effects.start_notices()
    }

    /// Observe the actual joined results without rebuilding their payload maps.
    fn settle_camera_group(
        &self,
        pending: CameraRoutePendingReads<Self::FramesRead, Self::NoticesRead>,
    ) -> CameraRouteSettlement<Self::Group, Self::FailedDrain> {
        self.effects.settle(pending)
    }

    /// Transfer unrejected handler custody instead of cancelling it with the fill.
    fn retain_failed_camera_group(&self, drain: Self::FailedDrain) {
        self.effects.retain_failed_group(drain);
    }

    /// Keep private converter diagnostics outside the public failure boundary.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, CameraRouteSourceUnavailable> {
        self.effects
            .html_to_plain_text(html, options)
            .map_err(|_| CameraRouteSourceUnavailable)
    }
}
