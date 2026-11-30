//! Select one reviewed Rust snapshot owner without mounting the runtime dispatcher.

use super::{
    canonical_resolver::is_exact_terminal_ad_binding,
    document_cache_fill::EffectiveAdServingBinding,
    document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
    route_match::{PublicSsrSourceKey, ROUTES},
    snapshot_camera_route_loader::{CameraRouteSnapshotServices, load_camera_route_snapshot},
    snapshot_directional_alert_loader::{
        DirectionalAlertSnapshotServices, load_directional_alert_snapshot,
    },
    snapshot_directional_fare_loader::{
        DirectionalFareSnapshotServices, load_directional_fare_snapshot,
    },
    snapshot_directional_schedule_loader::{
        DirectionalScheduleSnapshotServices, load_directional_schedule_snapshot,
    },
    snapshot_fixed_loader::load_fixed_route_snapshot,
    snapshot_fixed_routes::FixedEditorial,
    snapshot_home_loader::{HomeSnapshotServices, load_home_route_snapshot},
    snapshot_identity::RouteKind,
    snapshot_json::AdCampaignCreative,
    snapshot_leaderboard_loader::{LeaderboardSnapshotServices, load_leaderboard_snapshot},
    snapshot_route_map_loader::{RouteMapSnapshotServices, load_route_map_snapshot},
    snapshot_terminal_details_loader::{
        TerminalDetailsSnapshotServices, load_terminal_details_snapshot,
    },
    snapshot_today_loader::{TodaySnapshotServices, load_today_route_snapshot},
};

/// Exact reviewed Rust owner selected before any service port is invoked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PendingPublicSnapshotOwner {
    Fixed,
    Home,
    Today,
    Leaderboard,
    Camera,
    Schedule,
    Map,
    Fare,
    Alert,
    TerminalDetails,
}

impl PendingPublicSnapshotOwner {
    /// Return whether this owner requires retained canonical ad state.
    const fn requires_ad(self) -> bool {
        matches!(
            self,
            Self::Home | Self::Camera | Self::Schedule | Self::Fare | Self::TerminalDetails
        )
    }
}

/// Preserve why an admitted route has no reviewed pending Rust owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PendingPublicSnapshotUnsupported {
    MateDetailsRedirect,
    Private,
    Redirect,
    UnreviewedDynamic,
}

/// Keep selection, ad custody, unsupported coverage, and owner failures distinct.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PendingPublicSnapshotDispatchError {
    AdBinding,
    MalformedAdmission,
    Unsupported(PendingPublicSnapshotUnsupported),
    Owner {
        owner: PendingPublicSnapshotOwner,
        failure: SnapshotLoadFailure,
    },
}

/// Closed loader calls let tests prove dispatch without substituting string ownership.
pub trait PendingPublicSnapshotLoaders {
    /// Invoke the accepted fixed or neutral loader.
    fn load_fixed(
        &self,
        request: SnapshotLoad<'_>,
        editorial: Option<FixedEditorial<'_>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure>;

    /// Invoke the accepted home loader with retained ad state.
    fn load_home(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure>;

    /// Invoke the accepted Today loader.
    fn load_today(
        &self,
        request: SnapshotLoad<'_>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure>;

    /// Invoke the accepted leaderboard loader.
    fn load_leaderboard(
        &self,
        request: SnapshotLoad<'_>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure>;

    /// Invoke the accepted camera loader with retained ad state.
    fn load_camera(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure>;

    /// Invoke the accepted directional schedule loader with retained ad state.
    fn load_schedule(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure>;

    /// Invoke the accepted route-map loader.
    fn load_map(
        &self,
        request: SnapshotLoad<'_>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure>;

    /// Invoke the accepted fare loader with retained ad state.
    fn load_fare(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure>;

    /// Invoke the accepted alerts or subscribe loader.
    fn load_alert(
        &self,
        request: SnapshotLoad<'_>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure>;

    /// Invoke the accepted terminal-details loader with retained ad state.
    fn load_terminal_details(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure>;
}

/// Concrete adapter joining this selector to every accepted typed service trait.
pub struct TypedPendingPublicSnapshotLoaders<'a, H, T, L, C, S, M, F, A, D> {
    pub alerts: &'a A,
    pub cameras: &'a C,
    pub fares: &'a F,
    pub home: &'a H,
    pub leaderboards: &'a L,
    pub maps: &'a M,
    pub schedules: &'a S,
    pub terminal_details: &'a D,
    pub today: &'a T,
}

impl<H, T, L, C, S, M, F, A, D> PendingPublicSnapshotLoaders
    for TypedPendingPublicSnapshotLoaders<'_, H, T, L, C, S, M, F, A, D>
where
    H: HomeSnapshotServices,
    T: TodaySnapshotServices,
    L: LeaderboardSnapshotServices,
    C: CameraRouteSnapshotServices,
    S: DirectionalScheduleSnapshotServices,
    M: RouteMapSnapshotServices,
    F: DirectionalFareSnapshotServices,
    A: DirectionalAlertSnapshotServices,
    D: TerminalDetailsSnapshotServices,
{
    /// Call the real fixed loader without a source adapter.
    fn load_fixed(
        &self,
        request: SnapshotLoad<'_>,
        editorial: Option<FixedEditorial<'_>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        load_fixed_route_snapshot(request, editorial)
    }

    /// Call the real home loader and its typed source adapter.
    fn load_home(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        load_home_route_snapshot(request, selected_ad, self.home)
    }

    /// Call the real Today loader and its typed source adapter.
    fn load_today(
        &self,
        request: SnapshotLoad<'_>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        load_today_route_snapshot(request, self.today)
    }

    /// Call the real leaderboard loader and its typed source adapter.
    fn load_leaderboard(
        &self,
        request: SnapshotLoad<'_>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        load_leaderboard_snapshot(request, self.leaderboards)
    }

    /// Call the real camera loader and its typed source adapter.
    fn load_camera(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        load_camera_route_snapshot(request, selected_ad, self.cameras)
    }

    /// Call the real schedule loader and its typed source adapter.
    fn load_schedule(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        load_directional_schedule_snapshot(request, selected_ad, self.schedules)
    }

    /// Call the real map loader and its typed source adapter.
    fn load_map(
        &self,
        request: SnapshotLoad<'_>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        load_route_map_snapshot(request, self.maps)
    }

    /// Call the real fare loader and its typed source adapter.
    fn load_fare(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        load_directional_fare_snapshot(request, selected_ad, self.fares)
    }

    /// Call the real alerts loader and its typed source adapter.
    fn load_alert(
        &self,
        request: SnapshotLoad<'_>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        load_directional_alert_snapshot(request, self.alerts)
    }

    /// Call the real terminal-details loader and its independent typed adapter.
    fn load_terminal_details(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        load_terminal_details_snapshot(request, selected_ad, self.terminal_details)
    }
}

/// Dispatch one admitted attempt to one reviewed owner with no retry or fallback.
pub fn load_pending_public_snapshot<L: PendingPublicSnapshotLoaders>(
    request: SnapshotLoad<'_>,
    selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    editorial: FixedEditorial<'_>,
    loaders: &L,
) -> Result<LoadedPublicSnapshot, PendingPublicSnapshotDispatchError> {
    let owner = select_owner(request)?;
    validate_ad_binding(request, owner, selected_ad.as_ref())?;
    let result = match owner {
        PendingPublicSnapshotOwner::Fixed => {
            let editorial = match request.selected {
                DocumentLoad::NotFound(_) => None,
                DocumentLoad::Public(_) => Some(editorial),
            };
            loaders.load_fixed(request, editorial)
        }
        PendingPublicSnapshotOwner::Home => loaders.load_home(request, selected_ad),
        PendingPublicSnapshotOwner::Today => loaders.load_today(request),
        PendingPublicSnapshotOwner::Leaderboard => loaders.load_leaderboard(request),
        PendingPublicSnapshotOwner::Camera => loaders.load_camera(request, selected_ad),
        PendingPublicSnapshotOwner::Schedule => loaders.load_schedule(request, selected_ad),
        PendingPublicSnapshotOwner::Map => loaders.load_map(request),
        PendingPublicSnapshotOwner::Fare => loaders.load_fare(request, selected_ad),
        PendingPublicSnapshotOwner::Alert => loaders.load_alert(request),
        PendingPublicSnapshotOwner::TerminalDetails => {
            loaders.load_terminal_details(request, selected_ad)
        }
    };
    result.map_err(|failure| PendingPublicSnapshotDispatchError::Owner { owner, failure })
}

/// Select only canonical generated route definitions with currently reviewed owners.
fn select_owner(
    request: SnapshotLoad<'_>,
) -> Result<PendingPublicSnapshotOwner, PendingPublicSnapshotDispatchError> {
    let matched = match request.selected {
        DocumentLoad::NotFound(plan) => &plan.matched,
        DocumentLoad::Public(plan) => &plan.matched,
    };
    let canonical = ROUTES.iter().find(|route| route.id == matched.route.id);
    // altered route definitions cannot choose an owner by retaining only an ID string
    if canonical != Some(matched.route) {
        return Err(PendingPublicSnapshotDispatchError::MalformedAdmission);
    }
    match request.selected {
        DocumentLoad::NotFound(_) if matched.route.kind == RouteKind::NotFound => {
            Ok(PendingPublicSnapshotOwner::Fixed)
        }
        DocumentLoad::NotFound(_) => Err(PendingPublicSnapshotDispatchError::MalformedAdmission),
        DocumentLoad::Public(_) => match matched.route.id {
            "home" => Ok(PendingPublicSnapshotOwner::Home),
            "today" => Ok(PendingPublicSnapshotOwner::Today),
            "leaderboards" | "leaderboards-terminal" | "leaderboards-vessel" => {
                Ok(PendingPublicSnapshotOwner::Leaderboard)
            }
            "terminal-cameras" | "mate-cameras" => Ok(PendingPublicSnapshotOwner::Camera),
            "terminal-schedule" | "mate-schedule" => Ok(PendingPublicSnapshotOwner::Schedule),
            "terminal-map" | "mate-map" => Ok(PendingPublicSnapshotOwner::Map),
            "terminal-fares" | "mate-fares" => Ok(PendingPublicSnapshotOwner::Fare),
            "terminal-alerts" | "mate-alerts" | "terminal-subscribe" | "mate-subscribe" => {
                Ok(PendingPublicSnapshotOwner::Alert)
            }
            "terminal-details" => Ok(PendingPublicSnapshotOwner::TerminalDetails),
            "mate-details" => Err(PendingPublicSnapshotDispatchError::Unsupported(
                PendingPublicSnapshotUnsupported::MateDetailsRedirect,
            )),
            _ if matched.route.kind == RouteKind::Static => Ok(PendingPublicSnapshotOwner::Fixed),
            _ if matched.route.kind == RouteKind::Private => {
                Err(PendingPublicSnapshotDispatchError::Unsupported(
                    PendingPublicSnapshotUnsupported::Private,
                ))
            }
            _ if matched.route.kind == RouteKind::Redirect => {
                Err(PendingPublicSnapshotDispatchError::Unsupported(
                    PendingPublicSnapshotUnsupported::Redirect,
                ))
            }
            _ if matched.route.kind == RouteKind::Dynamic => {
                Err(PendingPublicSnapshotDispatchError::Unsupported(
                    PendingPublicSnapshotUnsupported::UnreviewedDynamic,
                ))
            }
            _ => Err(PendingPublicSnapshotDispatchError::MalformedAdmission),
        },
    }
}

/// Validate required or absent selected ad state before invoking any owner adapter.
fn validate_ad_binding(
    request: SnapshotLoad<'_>,
    owner: PendingPublicSnapshotOwner,
    selected_ad: Option<&EffectiveAdServingBinding<'_, AdCampaignCreative>>,
) -> Result<(), PendingPublicSnapshotDispatchError> {
    let plan = match request.selected {
        DocumentLoad::NotFound(_) => {
            // neutral documents never carry canonical or selected ad state
            if selected_ad.is_some() || owner.requires_ad() {
                return Err(PendingPublicSnapshotDispatchError::AdBinding);
            }
            return Ok(());
        }
        DocumentLoad::Public(plan) => plan,
    };
    let declared_ad = plan
        .matched
        .route
        .required_sources
        .contains(&PublicSsrSourceKey::Ad);
    // the generated manifest and reviewed owner matrix must agree before dispatch
    if declared_ad != owner.requires_ad() {
        return Err(PendingPublicSnapshotDispatchError::MalformedAdmission);
    }
    match (
        owner.requires_ad(),
        plan.ad_placement_binding.as_ref(),
        selected_ad,
    ) {
        (false, None, None) => Ok(()),
        (true, Some(canonical), Some(selected))
            if canonical_binding_matches_owner(owner, &plan.matched, canonical)
                && selected.canonical == canonical
                && selected
                    .creative
                    .is_none_or(|creative| creative.placement_key == canonical.placement_key) =>
        {
            Ok(())
        }
        _ => Err(PendingPublicSnapshotDispatchError::AdBinding),
    }
}

/// Re-derive canonical placement grammar before trusting two agreeing supplied bindings.
fn canonical_binding_matches_owner(
    owner: PendingPublicSnapshotOwner,
    matched: &super::route_match::PublicRouteMatch,
    canonical: &super::canonical_resolver::CanonicalAdPlacementBinding,
) -> bool {
    // home owns the only reviewed site-wide placement without a terminal pair
    if owner == PendingPublicSnapshotOwner::Home {
        let route = &canonical.route_identity;
        return canonical.placement_key == "home"
            && route.route_id == "home"
            && route.canonical_path == "/"
            && route.departure_terminal_id.is_none()
            && route.arrival_terminal_id.is_none();
    }
    // directional ad owners use the accepted catalog and placement grammar proof
    matches!(
        owner,
        PendingPublicSnapshotOwner::Camera
            | PendingPublicSnapshotOwner::Schedule
            | PendingPublicSnapshotOwner::Fare
            | PendingPublicSnapshotOwner::TerminalDetails
    ) && is_exact_terminal_ad_binding(matched, canonical)
}
