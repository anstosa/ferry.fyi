//! Load one admitted camera route from exact held terminal, frame and notice sources.

use crate::contract::CameraFrameStatusEnvelope;

use super::{
    canonical_resolver::{catalog_id_for_slug, catalog_slug_for_id, is_exact_terminal_ad_binding},
    document_cache_fill::EffectiveAdServingBinding,
    document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
    render_request::RenderOrigin,
    route_match::{
        CanonicalResolution, ParsedPublicUrl, RouteView, StaticTerminalResolver,
        classify_public_route_pure,
    },
    snapshot_camera_frames_projection::CameraFramesProjectionInput,
    snapshot_camera_frames_source::project_camera_frames_source,
    snapshot_camera_route::produce_camera_route_snapshot,
    snapshot_camera_route_sources::CameraRouteSourcesInput,
    snapshot_directional_schedule_loader::{
        DirectionalScheduleSelectionRequest, DirectionalScheduleSelectionView,
        DirectionalScheduleTerminalRead, DirectionalScheduleTerminalReadFailure,
        plan_directional_schedule_dates,
    },
    snapshot_home::{HomeNotices, HomeSelectedAd},
    snapshot_json::AdCampaignCreative,
    snapshot_scalars::MAX_JAVASCRIPT_DATE_MILLIS,
    snapshot_terminal_projection::{
        HtmlToPlainTextOptions, TerminalProjectionError, project_terminal_source,
    },
};

/// Pass only the exact ordered camera identifiers selected from the held terminal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraFramesReadRequest<'a> {
    pub camera_ids: &'a [&'a str],
}

/// Retain both independently started reads until their explicit shared join.
pub struct CameraRoutePendingReads<F, N> {
    pub frames: F,
    pub notices: N,
}

/// Separate completed frame/notice group values from surviving handlers on rejection.
pub enum CameraRouteSettlement<G, D> {
    Complete(G),
    Failed(D),
}

/// Borrow the settled canonical frame envelope, its object order and public notices.
#[derive(Clone, Copy, Debug)]
pub struct CameraRouteGroupView<'a> {
    pub frame_order: &'a [String],
    pub frames: &'a CameraFrameStatusEnvelope,
    pub notices: HomeNotices<'a>,
}

/// Keep settled read storage private while projection borrows one consistent group.
pub trait CameraRouteGroupRead {
    /// Borrow both results only after the adapter has joined the started handles.
    fn with_public_values<T>(&self, use_values: impl FnOnce(CameraRouteGroupView<'_>) -> T) -> T;
}

/// Hide terminal, frame and notice adapter diagnostics from the public loader boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraRouteSourceUnavailable;

/// Exact camera loader ports with explicit start-before-join custody.
pub trait CameraRouteSnapshotServices {
    type Terminals: DirectionalScheduleTerminalRead;
    type FramesRead;
    type NoticesRead;
    type Group: CameraRouteGroupRead;
    type FailedDrain;

    /// Read the canonical terminal directory into one detached handle.
    fn read_terminals(&self) -> Result<Self::Terminals, CameraRouteSourceUnavailable>;

    /// Start the canonical frame read and return its unjoined handle.
    fn start_camera_frames(&self, request: CameraFramesReadRequest<'_>) -> Self::FramesRead;

    /// Start the public notice read without waiting for the frame handle.
    fn start_notices(&self) -> Self::NoticesRead;

    /// Join both already-started handles once and retain their typed settled values.
    fn settle_camera_group(
        &self,
        pending: CameraRoutePendingReads<Self::FramesRead, Self::NoticesRead>,
    ) -> CameraRouteSettlement<Self::Group, Self::FailedDrain>;

    /// Retain the surviving operation after a rejected group settles.
    fn retain_failed_camera_group(&self, drain: Self::FailedDrain);

    /// Convert only public terminal fields with the original HTML options.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, CameraRouteSourceUnavailable>;
}

/// Retain pre-read request authority and the already selected creative.
struct AdmittedCameraRoute<'request, 'creative> {
    creative: Option<&'creative AdCampaignCreative>,
    fixed_clock_millis: i64,
    placement_key: &'request str,
    plan: &'request super::document_admission::PublicDocumentPlan,
    selection: DirectionalScheduleSelectionRequest<'request>,
    route_date: String,
}

/// Load one admitted camera snapshot without rereading ads or invoking a renderer.
pub fn load_camera_route_snapshot<S: CameraRouteSnapshotServices>(
    request: SnapshotLoad<'_>,
    selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let admitted = admit_camera_route(request, selected_ad)?;
    let terminals = services.read_terminals().map_err(source_unavailable)?;
    terminals
        .with_selected(admitted.selection, |selected| {
            load_selected_camera_route(&admitted, selected, services)
        })
        .map_err(terminal_read_failure)?
        .ok_or(SnapshotLoadFailure::Unavailable)?
}

/// Keep converter work and late source/cardinality failures in their source order.
fn load_selected_camera_route<S: CameraRouteSnapshotServices>(
    admitted: &AdmittedCameraRoute<'_, '_>,
    selected: DirectionalScheduleSelectionView<'_>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    validate_raw_direction(admitted, selected)?;
    let convert = |html: &str, options| services.html_to_plain_text(html, options);
    let mate = project_terminal_source(selected.mate, &admitted.route_date, convert)
        .map_err(terminal_failure)?;
    let convert = |html: &str, options| services.html_to_plain_text(html, options);
    let terminal = project_terminal_source(selected.terminal, &admitted.route_date, convert)
        .map_err(terminal_failure)?;
    validate_selected_direction(admitted, selected)?;
    // use the raw camera IDs even when an unrelated field will fail final validation
    let frames = selected.terminal.with_camera_ids(|camera_ids| {
        services.start_camera_frames(CameraFramesReadRequest { camera_ids })
    });
    let notices = services.start_notices();
    let group = match services.settle_camera_group(CameraRoutePendingReads { frames, notices }) {
        CameraRouteSettlement::Complete(group) => group,
        CameraRouteSettlement::Failed(drain) => {
            // retain the independently started sibling after first failure
            services.retain_failed_camera_group(drain);
            return Err(SnapshotLoadFailure::Unavailable);
        }
    };
    group.with_public_values(|values| {
        let frame_order: Vec<&str> = values.frame_order.iter().map(String::as_str).collect();
        let camera_frames = project_camera_frames_source(
            CameraFramesProjectionInput {
                envelope: values.frames,
                ordered_frame_ids: &frame_order,
            },
            admitted.fixed_clock_millis,
        )
        .map_err(|_| SnapshotLoadFailure::Integrity)?;
        validate_final_implicit_mate_slug(admitted, selected)?;
        // malformed terminal shape is rejected only after both source reads and metadata
        let mate = mate
            .into_projected()
            .ok_or(SnapshotLoadFailure::Integrity)?;
        let terminal = terminal
            .into_projected()
            .ok_or(SnapshotLoadFailure::Integrity)?;
        produce_camera_route_snapshot(CameraRouteSourcesInput {
            ad: HomeSelectedAd {
                creative: admitted.creative,
                placement_key: admitted.placement_key,
            },
            camera_frames: &camera_frames,
            mate: &mate,
            notices: values.notices,
            observed_at_millis: admitted.fixed_clock_millis,
            plan: admitted.plan,
            terminal: &terminal,
        })
        .map(|snapshot| snapshot.into_loaded_snapshot())
        .map_err(|_| SnapshotLoadFailure::Integrity)
    })
}

/// Validate immutable route, clock and effective-ad state before any source read.
fn admit_camera_route<'request, 'creative>(
    request: SnapshotLoad<'request>,
    selected_ad: Option<EffectiveAdServingBinding<'creative, AdCampaignCreative>>,
) -> Result<AdmittedCameraRoute<'request, 'creative>, SnapshotLoadFailure> {
    // adjacent modes and route families never use camera loader effects
    let DocumentLoad::Public(plan) = request.selected else {
        return Err(SnapshotLoadFailure::Unavailable);
    };
    let matched = &plan.matched;
    // non-camera public routes dispatch elsewhere without selecting a route seed
    if matched.route.view != Some(RouteView::Cameras) {
        return Err(SnapshotLoadFailure::Unavailable);
    }
    let terminal_slug = matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(SnapshotLoadFailure::Integrity)?;
    // replay the canonical matcher on its normalized host and route path
    let hostname = match plan.host {
        super::document_cache::HostProfile::FerryFyi => "ferry.fyi",
        super::document_cache::HostProfile::HowManyBoatsToday => "howmanyboats.today",
    };
    let resolution = classify_public_route_pure(
        ParsedPublicUrl {
            hostname,
            pathname: &matched.route_path,
            raw_search: "",
        },
        Some(StaticTerminalResolver),
    );
    // only a publicly eligible route can own loader effects
    let expected_match = match resolution {
        CanonicalResolution::Eligible(expected) => Some(expected),
        CanonicalResolution::Private(_)
        | CanonicalResolution::Redirect { .. }
        | CanonicalResolution::Unknown => None,
    };
    let expected_origin = request
        .canonical_url
        .strip_suffix(&matched.canonical_path)
        .and_then(|origin| RenderOrigin::from_normalized(origin).ok())
        .map(RenderOrigin::host_profile);
    // malformed admission must stop before terminal, frame or notice effects
    if expected_match.as_ref() != Some(matched)
        || !matched.query.query_key().0.is_empty()
        || matched.params.terminal_id.is_some()
        || matched.params.vessel_id.is_some()
        || expected_origin != Some(plan.host)
        || request.rendered_at_ms > MAX_JAVASCRIPT_DATE_MILLIS as u64
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    // every admitted camera route requires an authoritative placement direction
    let Some(canonical_ad) = plan.ad_placement_binding.as_ref() else {
        return Err(SnapshotLoadFailure::Integrity);
    };
    let ad_route = &canonical_ad.route_identity;
    // replay the canonical placement grammar before trusting any selected serving state
    if ad_route.route_id != matched.route.id
        || ad_route.canonical_path != matched.canonical_path
        || !is_exact_terminal_ad_binding(matched, canonical_ad)
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    // absence of an outer serving decision is an integrity failure, not a null creative
    let Some(selected_ad) = selected_ad else {
        return Err(SnapshotLoadFailure::Integrity);
    };
    // externally selected serving state must be the exact admitted binding
    if selected_ad.canonical != canonical_ad
        || selected_ad
            .creative
            .is_some_and(|creative| creative.placement_key != canonical_ad.placement_key)
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    let fixed_clock_millis =
        i64::try_from(request.rendered_at_ms).map_err(|_| SnapshotLoadFailure::Integrity)?;
    let dates = plan_directional_schedule_dates(fixed_clock_millis, None)
        .map_err(|_| SnapshotLoadFailure::Integrity)?;
    Ok(AdmittedCameraRoute {
        creative: selected_ad.creative,
        fixed_clock_millis,
        placement_key: &canonical_ad.placement_key,
        plan,
        route_date: dates.route,
        selection: DirectionalScheduleSelectionRequest {
            mate_slug: matched.params.mate_slug.as_deref(),
            terminal_slug,
        },
    })
}

/// Reject detached directory identity before the original mate-first conversion.
fn validate_raw_direction(
    admitted: &AdmittedCameraRoute<'_, '_>,
    selected: DirectionalScheduleSelectionView<'_>,
) -> Result<(), SnapshotLoadFailure> {
    let terminal = selected.terminal.identity();
    let mate = selected.mate.identity();
    let mates = selected.terminal.mates().unwrap_or(&[]);
    let selected_mate = match admitted.selection.mate_slug {
        Some(slug) => catalog_id_for_slug(slug) == Some(mate.id),
        None => mates.first().is_some_and(|identity| identity.id == mate.id),
    };
    // the selected pair must still refer to the exact original directory request
    if catalog_id_for_slug(admitted.selection.terminal_slug) != Some(terminal.id)
        || !selected_mate
        || !mates.iter().any(|identity| identity.id == mate.id)
        || terminal.id == mate.id
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    Ok(())
}

/// Fence the held pair and effective ad direction before starting frame or notice reads.
fn validate_selected_direction(
    admitted: &AdmittedCameraRoute<'_, '_>,
    selected: DirectionalScheduleSelectionView<'_>,
) -> Result<(), SnapshotLoadFailure> {
    let matched = &admitted.plan.matched;
    // admission already required this binding, so later absence indicates detached state
    let Some(binding) = admitted.plan.ad_placement_binding.as_ref() else {
        return Err(SnapshotLoadFailure::Integrity);
    };
    let route = &binding.route_identity;
    // terminal and explicit-mate routes use distinct canonical cardinality rules
    let cardinality_matches = match matched.route.id {
        "terminal-cameras" => {
            selected.terminal.mates().unwrap_or(&[]).len() == 1
                && admitted.selection.mate_slug.is_none()
        }
        "mate-cameras" => {
            selected.terminal.mates().unwrap_or(&[]).len() > 1
                && admitted.selection.mate_slug.is_some()
        }
        _ => false,
    };
    // every identity-bearing field must describe this exact held direction
    if !cardinality_matches
        || selected.terminal.identity().id == selected.mate.identity().id
        || !selected
            .terminal
            .mates()
            .unwrap_or(&[])
            .iter()
            .any(|mate| mate.id == selected.mate.identity().id)
        || route.route_id != matched.route.id
        || route.canonical_path != matched.canonical_path
        || route.departure_terminal_id.as_deref() != Some(selected.terminal.identity().id)
        || route.arrival_terminal_id.as_deref() != Some(selected.mate.identity().id)
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    Ok(())
}

/// require the final implicit SEO mate after all owned sources settle
fn validate_final_implicit_mate_slug(
    admitted: &AdmittedCameraRoute<'_, '_>,
    selected: DirectionalScheduleSelectionView<'_>,
) -> Result<(), SnapshotLoadFailure> {
    // the TypeScript metadata owner requires a catalog slug only at final SEO assembly
    if admitted.selection.mate_slug.is_none()
        && catalog_slug_for_id(selected.mate.identity().id).is_none()
    {
        return Err(SnapshotLoadFailure::Unavailable);
    }
    Ok(())
}

/// Map a held-source outage without manufacturing a successful snapshot.
fn source_unavailable(_: CameraRouteSourceUnavailable) -> SnapshotLoadFailure {
    SnapshotLoadFailure::Unavailable
}

/// Hide the live selection adapter's typed source and integrity failures.
fn terminal_read_failure(error: DirectionalScheduleTerminalReadFailure) -> SnapshotLoadFailure {
    match error {
        DirectionalScheduleTerminalReadFailure::SourceUnavailable => {
            SnapshotLoadFailure::Unavailable
        }
        DirectionalScheduleTerminalReadFailure::Integrity => SnapshotLoadFailure::Integrity,
    }
}

/// Retain converter failure separately from malformed projected terminal fields.
fn terminal_failure(
    error: TerminalProjectionError<CameraRouteSourceUnavailable>,
) -> SnapshotLoadFailure {
    match error {
        TerminalProjectionError::HtmlToPlainText(_) => SnapshotLoadFailure::Unavailable,
        TerminalProjectionError::DuplicateInfoKey
        | TerminalProjectionError::DuplicateRouteKey
        | TerminalProjectionError::NumberFormatting => SnapshotLoadFailure::Integrity,
    }
}
