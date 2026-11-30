//! Bind the actual enriched fare owner and retained directory to directional SSR.

use std::{collections::BTreeMap, sync::Arc};

use crate::{
    api::{
        public_content_read::PublicContent, public_fare_catalog_service::EnrichedPublicFareCatalog,
    },
    contract::{FareTripRequest, TerminalPoint},
    jobs::{
        wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
    },
};

use super::{
    snapshot_directional_fare_loader::{
        DirectionalFareRequest, DirectionalFareSnapshotServices, DirectionalFareSourceUnavailable,
    },
    snapshot_directional_live_terminal_read::DirectionalLiveTerminalRead,
    snapshot_terminal_projection::HtmlToPlainTextOptions,
};

/// Retain the actual public fare service and content invocation boundaries.
pub trait ActualDirectionalFareEffects {
    type Authority: WsfBulletinNormalizationAuthority;
    type Error;

    /// Mint the actual terminal projection authority after route admission.
    fn terminal_authority(&self) -> Result<Self::Authority, Self::Error>;

    /// Observe the actual owned enriched public catalog service result.
    fn read_enriched_catalog(
        &self,
        request: Arc<FareTripRequest>,
    ) -> Result<EnrichedPublicFareCatalog, Self::Error>;

    /// Read actual public content only after the fare source is accepted.
    fn read_notices(&self) -> Result<PublicContent, Self::Error>;

    /// Preserve the source process timezone offset when needed.
    fn fare_source_offset_minutes(&self, millis: i64) -> Result<i32, Self::Error>;

    /// Replay the original terminal information conversion.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, Self::Error>;
}

/// Bind one actual terminal directory and the existing enriched fare service owner.
pub struct ActualDirectionalFareServices<'a, E> {
    cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    docks: &'a BTreeMap<String, TerminalPoint>,
    effects: E,
}

impl<'a, E> ActualDirectionalFareServices<'a, E> {
    /// Hold source owners without issuing fare or notice work before admission.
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

impl<'a, E: ActualDirectionalFareEffects> DirectionalFareSnapshotServices
    for ActualDirectionalFareServices<'a, E>
{
    type Terminals = DirectionalLiveTerminalRead<'a, E::Authority>;
    type Fare = EnrichedPublicFareCatalog;
    type Notices = PublicContent;

    /// Retain the actual terminal cache exactly as the other directional loaders.
    fn read_terminals(&self) -> Result<Self::Terminals, DirectionalFareSourceUnavailable> {
        let authority = self
            .effects
            .terminal_authority()
            .map_err(|_| DirectionalFareSourceUnavailable)?;
        Ok(DirectionalLiveTerminalRead::new(
            self.cache, self.docks, authority,
        ))
    }

    /// Transfer the exact generated request to the detached enriched service owner.
    fn get_public_fare_catalog(
        &self,
        request: DirectionalFareRequest<'_>,
    ) -> Result<Self::Fare, DirectionalFareSourceUnavailable> {
        self.effects
            .read_enriched_catalog(Arc::new(FareTripRequest {
                arriving_terminal_id: request.arriving_terminal_id.to_owned(),
                departing_terminal_id: request.departing_terminal_id.to_owned(),
                round_trip: request.round_trip,
                trip_date: request.trip_date.to_owned(),
            }))
            .map_err(|_| DirectionalFareSourceUnavailable)
    }

    /// Move the actual owned public content into the final notice callback.
    fn read_notices(&self) -> Result<Self::Notices, DirectionalFareSourceUnavailable> {
        self.effects
            .read_notices()
            .map_err(|_| DirectionalFareSourceUnavailable)
    }

    /// Keep timezone diagnostics outside the public source boundary.
    fn fare_source_offset_minutes(
        &self,
        millis: i64,
    ) -> Result<i32, DirectionalFareSourceUnavailable> {
        self.effects
            .fare_source_offset_minutes(millis)
            .map_err(|_| DirectionalFareSourceUnavailable)
    }

    /// Keep converter diagnostics outside the public source boundary.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, DirectionalFareSourceUnavailable> {
        self.effects
            .html_to_plain_text(html, options)
            .map_err(|_| DirectionalFareSourceUnavailable)
    }
}
