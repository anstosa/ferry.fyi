//! Bind actual directional source owners to the held schedule and map loaders.

use std::{collections::BTreeMap, rc::Rc};

use crate::{
    api::{
        public_content_read::PublicContent,
        public_schedule_service::{PublicScheduleInput, PublicScheduleServiceResult},
    },
    contract::TerminalPoint,
    jobs::{
        wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
        wsf_public_schedule_record::WsfPublicScheduleRecord,
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
        wsf_vessel_model_cache::WsfVesselModelCacheRead,
    },
};

use super::{
    snapshot_actual_directional_schedule_group::ActualDirectionalScheduleGroup,
    snapshot_actual_route_map_schedule::with_actual_route_map_schedule,
    snapshot_directional_live_terminal_read::DirectionalLiveTerminalRead,
    snapshot_directional_schedule_loader::{
        DirectionalSchedulePendingReads, DirectionalScheduleRequest, DirectionalScheduleSettlement,
        DirectionalScheduleSnapshotServices, DirectionalScheduleSourceUnavailable,
    },
    snapshot_route_map_loader::{
        RouteMapScheduleRead, RouteMapSnapshotServices, RouteMapSourceUnavailable,
    },
    snapshot_terminal_projection::HtmlToPlainTextOptions,
};

/// Keep owned exact arguments for an independently retained passive schedule read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnedPassiveScheduleRequest {
    pub arriving_id: String,
    pub date: String,
    pub departing_id: String,
}

impl OwnedPassiveScheduleRequest {
    /// Borrow the actual service's passive request without converting or rounding dates.
    pub fn input(&self) -> PublicScheduleInput<'_> {
        PublicScheduleInput {
            arriving_id: &self.arriving_id,
            date: &self.date,
            departing_id: &self.departing_id,
        }
    }
}

impl From<DirectionalScheduleRequest<'_>> for OwnedPassiveScheduleRequest {
    /// Copy only the exact three source arguments across operation custody.
    fn from(request: DirectionalScheduleRequest<'_>) -> Self {
        Self {
            arriving_id: request.arriving_id.to_owned(),
            date: request.date.to_owned(),
            departing_id: request.departing_id.to_owned(),
        }
    }
}

/// Actual independently started directional schedule group effects.
pub trait ActualDirectionalScheduleEffects {
    type Authority: WsfBulletinNormalizationAuthority;
    type ScheduleRead;
    type WsfRead;
    type NoticesRead;
    type FailedDrain;
    type Error;

    /// Mint one actual terminal read authority after admission.
    fn terminal_authority(&self) -> Result<Self::Authority, Self::Error>;

    /// Start only the passive public schedule service.
    fn start_passive_schedule(&self, request: OwnedPassiveScheduleRequest) -> Self::ScheduleRead;

    /// Start the public WSF status independently.
    fn start_wsf(&self) -> Self::WsfRead;

    /// Start the actual public content independently.
    fn start_notices(&self) -> Self::NoticesRead;

    /// Observe first rejection or all exact owned source results.
    fn settle(
        &self,
        pending: DirectionalSchedulePendingReads<
            Self::ScheduleRead,
            Self::WsfRead,
            Self::NoticesRead,
        >,
    ) -> DirectionalScheduleSettlement<ActualDirectionalScheduleGroup, Self::FailedDrain>;

    /// Keep surviving source operations after first rejection.
    fn retain_failed(&self, drain: Self::FailedDrain);

    /// Read the source process default-zone offset only if required.
    fn schedule_source_offset_minutes(&self, epoch_millis: i64) -> Result<i32, Self::Error>;

    /// Replay the original HTML conversion on public terminal text.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, Self::Error>;
}

/// Bind one actual terminal cache and source owner to the directional schedule loader.
pub struct ActualDirectionalScheduleServices<'a, E> {
    cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    docks: &'a BTreeMap<String, TerminalPoint>,
    effects: E,
}

impl<'a, E> ActualDirectionalScheduleServices<'a, E> {
    /// Retain owners without beginning any source work before admission.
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

impl<'a, E: ActualDirectionalScheduleEffects> DirectionalScheduleSnapshotServices
    for ActualDirectionalScheduleServices<'a, E>
{
    type Terminals = DirectionalLiveTerminalRead<'a, E::Authority>;
    type Group = ActualDirectionalScheduleGroup;
    type ScheduleRead = E::ScheduleRead;
    type WsfRead = E::WsfRead;
    type NoticesRead = E::NoticesRead;
    type FailedDrain = E::FailedDrain;

    /// Retain the actual directory only after route admission.
    fn read_terminals(&self) -> Result<Self::Terminals, DirectionalScheduleSourceUnavailable> {
        let authority = self
            .effects
            .terminal_authority()
            .map_err(|_| DirectionalScheduleSourceUnavailable)?;
        Ok(DirectionalLiveTerminalRead::new(
            self.cache, self.docks, authority,
        ))
    }

    /// Transfer the exact owned passive request to its source owner.
    fn start_schedule(&self, request: DirectionalScheduleRequest<'_>) -> Self::ScheduleRead {
        self.effects.start_passive_schedule(request.into())
    }

    /// Begin the independent actual WSF read.
    fn start_wsf(&self) -> Self::WsfRead {
        self.effects.start_wsf()
    }

    /// Begin the independent actual public content read.
    fn start_notices(&self) -> Self::NoticesRead {
        self.effects.start_notices()
    }

    /// Return exact owned schedule results without rebuilding their collections.
    fn publish_schedule_group(
        &self,
        pending: DirectionalSchedulePendingReads<
            Self::ScheduleRead,
            Self::WsfRead,
            Self::NoticesRead,
        >,
    ) -> DirectionalScheduleSettlement<Self::Group, Self::FailedDrain> {
        self.effects.settle(pending)
    }

    /// Retain detached sibling custody after first failure.
    fn retain_failed_schedule_group(&self, drain: Self::FailedDrain) {
        self.effects.retain_failed(drain);
    }

    /// Preserve source timezone failure at the held boundary.
    fn schedule_source_offset_minutes(
        &self,
        millis: i64,
    ) -> Result<i32, DirectionalScheduleSourceUnavailable> {
        self.effects
            .schedule_source_offset_minutes(millis)
            .map_err(|_| DirectionalScheduleSourceUnavailable)
    }

    /// Preserve converter failure without exposing its diagnostics.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, DirectionalScheduleSourceUnavailable> {
        self.effects
            .html_to_plain_text(html, options)
            .map_err(|_| DirectionalScheduleSourceUnavailable)
    }
}

/// Sequential route-map operations using actual source result types.
pub trait ActualRouteMapEffects {
    type Authority: WsfBulletinNormalizationAuthority;
    type Error;

    /// Obtain one normalization authority after admission.
    fn terminal_authority(&self) -> Result<Self::Authority, Self::Error>;

    /// Read the actual passive schedule without exposing launch authority.
    fn read_passive_schedule(
        &self,
        input: PublicScheduleInput<'_>,
    ) -> Result<PublicScheduleServiceResult<Rc<WsfPublicScheduleRecord>>, Self::Error>;

    /// Read the actual public content only after earlier map sources settle.
    fn read_notices(&self) -> Result<PublicContent, Self::Error>;

    /// Apply the original public terminal HTML conversion.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, Self::Error>;
}

/// Bind actual cache directories and passive schedule/content owners to the route map.
pub struct ActualRouteMapServices<'a, E> {
    cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    docks: &'a BTreeMap<String, TerminalPoint>,
    vessels: &'a WsfVesselModelCacheRead,
    effects: E,
}

impl<'a, E> ActualRouteMapServices<'a, E> {
    /// Retain the lookup-only vessel cache without projecting any vessel yet.
    pub const fn new(
        cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
        docks: &'a BTreeMap<String, TerminalPoint>,
        vessels: &'a WsfVesselModelCacheRead,
        effects: E,
    ) -> Self {
        Self {
            cache,
            docks,
            vessels,
            effects,
        }
    }
}

impl<'a, E: ActualRouteMapEffects> RouteMapSnapshotServices for ActualRouteMapServices<'a, E> {
    type Terminals = DirectionalLiveTerminalRead<'a, E::Authority>;
    type VesselDirectory = WsfVesselModelCacheRead;
    type Notices = PublicContent;

    /// Retain the exact actual directory before selecting a direction.
    fn read_terminals(&self) -> Result<Self::Terminals, RouteMapSourceUnavailable> {
        let authority = self
            .effects
            .terminal_authority()
            .map_err(|_| RouteMapSourceUnavailable)?;
        Ok(DirectionalLiveTerminalRead::new(
            self.cache, self.docks, authority,
        ))
    }

    /// Borrow only the actual header and assigned IDs from a retained passive result.
    fn with_cached_schedule<T>(
        &self,
        request: DirectionalScheduleRequest<'_>,
        use_read: impl FnOnce(Result<RouteMapScheduleRead<'_>, RouteMapSourceUnavailable>) -> T,
    ) -> T {
        match self.effects.read_passive_schedule(PublicScheduleInput {
            arriving_id: request.arriving_id,
            date: request.date,
            departing_id: request.departing_id,
        }) {
            Ok(result) => with_actual_route_map_schedule(&result, |read| use_read(Ok(read))),
            Err(_) => use_read(Err(RouteMapSourceUnavailable)),
        }
    }

    /// Clone only the lookup handle after the loader finds assigned vessel IDs.
    fn read_vessel_directory(&self) -> Result<Self::VesselDirectory, RouteMapSourceUnavailable> {
        Ok(self.vessels.clone())
    }

    /// Move the actual owned notice result into final callback custody.
    fn read_notices(&self) -> Result<Self::Notices, RouteMapSourceUnavailable> {
        self.effects
            .read_notices()
            .map_err(|_| RouteMapSourceUnavailable)
    }

    /// Preserve converter failure at the map source boundary.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, RouteMapSourceUnavailable> {
        self.effects
            .html_to_plain_text(html, options)
            .map_err(|_| RouteMapSourceUnavailable)
    }
}
