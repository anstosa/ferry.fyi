//! Share one actual terminal cache and owned public content with notice-only route loaders.

use std::collections::BTreeMap;

use crate::{
    api::public_content_read::PublicContent,
    contract::TerminalPoint,
    jobs::{
        wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
    },
};

use super::{
    snapshot_directional_alert_loader::{
        DirectionalAlertSnapshotServices, DirectionalAlertSourceUnavailable,
    },
    snapshot_directional_live_terminal_read::DirectionalLiveTerminalRead,
    snapshot_terminal_details_loader::{
        TerminalDetailsSnapshotServices, TerminalDetailsSourceUnavailable,
    },
    snapshot_terminal_projection::HtmlToPlainTextOptions,
};

/// Bind both notice-only loaders to the same actual retained directory and content owner.
pub struct LiveDirectionalNoticeServices<'a, A, N, H> {
    cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    docks: &'a BTreeMap<String, TerminalPoint>,
    bulletin_authority: A,
    read_content: N,
    convert: H,
}

impl<'a, A, N, H> LiveDirectionalNoticeServices<'a, A, N, H> {
    /// Retain callbacks without starting any effect before route admission.
    pub const fn new(
        cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
        docks: &'a BTreeMap<String, TerminalPoint>,
        bulletin_authority: A,
        read_content: N,
        convert: H,
    ) -> Self {
        Self {
            cache,
            docks,
            bulletin_authority,
            read_content,
            convert,
        }
    }
}

impl<'a, A, N, H, Authority, ContentError, HtmlError> DirectionalAlertSnapshotServices
    for LiveDirectionalNoticeServices<'a, A, N, H>
where
    A: Fn() -> Authority,
    Authority: WsfBulletinNormalizationAuthority,
    N: Fn() -> Result<PublicContent, ContentError>,
    H: Fn(&str, HtmlToPlainTextOptions) -> Result<String, HtmlError>,
{
    type Terminals = DirectionalLiveTerminalRead<'a, Authority>;
    type Notices = PublicContent;

    /// Resolve one actual retained directory only when the route requests it.
    fn read_terminals(&self) -> Result<Self::Terminals, DirectionalAlertSourceUnavailable> {
        Ok(DirectionalLiveTerminalRead::new(
            self.cache,
            self.docks,
            (self.bulletin_authority)(),
        ))
    }

    /// Transfer the exact owned source result after terminal projection.
    fn read_notices(&self) -> Result<Self::Notices, DirectionalAlertSourceUnavailable> {
        (self.read_content)().map_err(|_| DirectionalAlertSourceUnavailable)
    }

    /// Preserve converter failures at the route boundary.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, DirectionalAlertSourceUnavailable> {
        (self.convert)(html, options).map_err(|_| DirectionalAlertSourceUnavailable)
    }
}

impl<'a, A, N, H, Authority, ContentError, HtmlError> TerminalDetailsSnapshotServices
    for LiveDirectionalNoticeServices<'a, A, N, H>
where
    A: Fn() -> Authority,
    Authority: WsfBulletinNormalizationAuthority,
    N: Fn() -> Result<PublicContent, ContentError>,
    H: Fn(&str, HtmlToPlainTextOptions) -> Result<String, HtmlError>,
{
    type Terminals = DirectionalLiveTerminalRead<'a, Authority>;
    type Notices = PublicContent;

    /// Reuse the same actual directory custody as the alerts loader.
    fn read_terminals(&self) -> Result<Self::Terminals, TerminalDetailsSourceUnavailable> {
        DirectionalAlertSnapshotServices::read_terminals(self)
            .map_err(|_| TerminalDetailsSourceUnavailable)
    }

    /// Reuse the same detached public content owner.
    fn read_notices(&self) -> Result<Self::Notices, TerminalDetailsSourceUnavailable> {
        DirectionalAlertSnapshotServices::read_notices(self)
            .map_err(|_| TerminalDetailsSourceUnavailable)
    }

    /// Reuse conversion without exposing adapter diagnostics.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, TerminalDetailsSourceUnavailable> {
        DirectionalAlertSnapshotServices::html_to_plain_text(self, html, options)
            .map_err(|_| TerminalDetailsSourceUnavailable)
    }
}
