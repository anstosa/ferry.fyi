//! Load one admitted route-map snapshot through exact cached-source ports.

use super::{
    canonical_resolver::{catalog_id_for_slug, catalog_slug_for_id},
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
    render_request::RenderOrigin,
    route_match::{
        CanonicalResolution, ParsedPublicUrl, RouteView, StaticTerminalResolver,
        classify_public_route_pure,
    },
    snapshot_directional_schedule_loader::{
        DirectionalScheduleCalendarError, DirectionalScheduleRequest,
        DirectionalScheduleSelectionRequest, DirectionalScheduleSelectionView,
        DirectionalScheduleTerminalRead, DirectionalScheduleTerminalReadFailure,
        plan_directional_schedule_dates,
    },
    snapshot_notice_reads::SnapshotNoticesRead,
    snapshot_route_map_document::{RouteMapDocumentInput, produce_route_map_document},
    snapshot_route_map_vessels::{
        ProjectedRouteMapVesselsSource, RouteMapSchedule, RouteMapVesselsError,
        project_route_map_vessels,
    },
    snapshot_terminal_projection::{
        HtmlToPlainTextOptions, ProjectedTerminal, TerminalProjectionError,
        TerminalProjectionOutcome, project_terminal_source,
    },
};

/// Preserve the four cached schedule outcomes consumed by the map branch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RouteMapScheduleRead<'a> {
    Available(RouteMapScheduleHeader<'a>),
    NotFound,
    Refreshing,
    Warming,
}

/// Borrow only the available identity echoes and nonempty assigned vessel IDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RouteMapScheduleHeader<'a> {
    pub assigned_vessel_ids: &'a [&'a str],
    pub date: &'a str,
    pub mate_id: &'a str,
    pub terminal_id: &'a str,
}

/// Hide store and converter diagnostics from the public loader boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RouteMapSourceUnavailable;

/// Preserve whether malformed vessel state fails before or after later source reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteMapVesselProjectionInvalid {
    DirectoryStructure,
    PublicShape,
}

/// Expose one detached directory handle through a closure-scoped typed projection.
pub trait RouteMapVesselDirectoryRead {
    /// Project selected values while any source publication guards remain alive.
    fn with_projected_vessels<T>(
        &self,
        schedule: RouteMapSchedule<'_>,
        observed_at_millis: i64,
        use_source: impl FnOnce(
            Result<ProjectedRouteMapVesselsSource<'_>, RouteMapVesselProjectionInvalid>,
        ) -> T,
    ) -> T;
}

/// Typed ports preserve exact sequential read and conditional-directory custody.
pub trait RouteMapSnapshotServices {
    type Terminals: DirectionalScheduleTerminalRead;
    type VesselDirectory: RouteMapVesselDirectoryRead;
    type Notices: SnapshotNoticesRead;

    /// Read the canonical terminal directory before selecting the route pair.
    fn read_terminals(&self) -> Result<Self::Terminals, RouteMapSourceUnavailable>;

    /// Read one cached schedule without initiating provider or forecast work.
    fn with_cached_schedule<T>(
        &self,
        request: DirectionalScheduleRequest<'_>,
        use_read: impl FnOnce(Result<RouteMapScheduleRead<'_>, RouteMapSourceUnavailable>) -> T,
    ) -> T;

    /// Return one detached held-directory handle for an exact conditional read.
    fn read_vessel_directory(&self) -> Result<Self::VesselDirectory, RouteMapSourceUnavailable>;

    /// Read public notices after schedule settlement and any required directory read.
    fn read_notices(&self) -> Result<Self::Notices, RouteMapSourceUnavailable>;

    /// Convert only reviewed terminal HTML fields with the original options.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, RouteMapSourceUnavailable>;
}

/// Retain normalized admission and the fixed Pacific route day before effects.
struct AdmittedRouteMap {
    fixed_clock_millis: i64,
    plan: PublicDocumentPlan,
    route_date: String,
}

/// Retain the validated schedule class separately from borrowed assigned IDs.
#[derive(Clone, Copy)]
enum ValidatedMapSchedule {
    Available,
    NotFound,
    Refreshing,
    Warming,
}

/// Load one exact map snapshot without provider refresh, ads or renderer work.
pub fn load_route_map_snapshot<S: RouteMapSnapshotServices>(
    request: SnapshotLoad<'_>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let admitted = admit_route_map(request)?;
    let terminal_slug = admitted
        .plan
        .matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(SnapshotLoadFailure::Integrity)?;
    let selection = DirectionalScheduleSelectionRequest {
        mate_slug: admitted.plan.matched.params.mate_slug.as_deref(),
        terminal_slug,
    };
    let terminals = services.read_terminals().map_err(source_unavailable)?;
    terminals
        .with_selected(selection, |selected| {
            load_selected_map(&admitted, selection, selected, services)
        })
        .map_err(terminal_read_failure)?
        .ok_or(SnapshotLoadFailure::Unavailable)?
}

/// Replay no-query/no-ad canonical admission and derive the fixed route day.
fn admit_route_map(request: SnapshotLoad<'_>) -> Result<AdmittedRouteMap, SnapshotLoadFailure> {
    // adjacent routes never receive terminal or schedule effects from this loader
    let DocumentLoad::Public(selected) = request.selected else {
        return Err(SnapshotLoadFailure::Unavailable);
    };
    let matched = &selected.matched;
    // only Ferry FYI map routes are dispatched to this source owner
    if selected.host != HostProfile::FerryFyi || matched.route.view != Some(RouteView::Map) {
        return Err(SnapshotLoadFailure::Unavailable);
    }
    let origin = request
        .canonical_url
        .strip_suffix(&matched.canonical_path)
        .and_then(|value| RenderOrigin::from_normalized(value).ok());
    let replay = classify_public_route_pure(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: &matched.canonical_path,
            raw_search: "",
        },
        Some(StaticTerminalResolver),
    );
    let normalized_match = match replay {
        CanonicalResolution::Eligible(expected) if expected.identity() == matched.identity() => {
            expected
        }
        CanonicalResolution::Eligible(_)
        | CanonicalResolution::Private(_)
        | CanonicalResolution::Redirect { .. }
        | CanonicalResolution::Unknown => return Err(SnapshotLoadFailure::Integrity),
    };
    // normalized map loads own no query, ad or non-terminal parameter state
    if origin.map(RenderOrigin::host_profile) != Some(selected.host)
        || selected.ad_placement_binding.is_some()
        || !matched.query.query_key().0.is_empty()
        || !matched.query.rejected.is_empty()
        || matched.params.terminal_id.is_some()
        || matched.params.vessel_id.is_some()
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    let fixed_clock_millis =
        i64::try_from(request.rendered_at_ms).map_err(|_| SnapshotLoadFailure::Integrity)?;
    let dates =
        plan_directional_schedule_dates(fixed_clock_millis, None).map_err(calendar_failure)?;
    Ok(AdmittedRouteMap {
        fixed_clock_millis,
        plan: PublicDocumentPlan {
            ad_placement_binding: None,
            host: selected.host,
            matched: normalized_match,
        },
        route_date: dates.route,
    })
}

/// Validate and project one selected pair before issuing the cached schedule read.
fn load_selected_map<S: RouteMapSnapshotServices>(
    admitted: &AdmittedRouteMap,
    selection: DirectionalScheduleSelectionRequest<'_>,
    selected: DirectionalScheduleSelectionView<'_>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    validate_selected_direction(admitted, selection, selected)?;
    let convert = |html: &str, options| services.html_to_plain_text(html, options);
    let mate = project_terminal_source(selected.mate, &admitted.route_date, convert)
        .map_err(terminal_failure)?;
    let convert = |html: &str, options| services.html_to_plain_text(html, options);
    let terminal = project_terminal_source(selected.terminal, &admitted.route_date, convert)
        .map_err(terminal_failure)?;
    validate_current_cardinality(admitted, selected)?;
    let mate_identity = selected.mate.identity();
    let terminal_identity = selected.terminal.identity();
    let schedule_request = DirectionalScheduleRequest {
        arriving_id: mate_identity.id,
        date: &admitted.route_date,
        departing_id: terminal_identity.id,
    };
    services.with_cached_schedule(schedule_request, |schedule| {
        let schedule = schedule.map_err(source_unavailable)?;
        let (status, assigned_ids) = validate_schedule(schedule, schedule_request)?;
        let status = public_vessel_schedule(status, assigned_ids);
        // only an available schedule with truthy assigned IDs reads the directory
        if !assigned_ids.is_empty() {
            let directory = services
                .read_vessel_directory()
                .map_err(source_unavailable)?;
            return directory.with_projected_vessels(
                status,
                admitted.fixed_clock_millis,
                |vessels| {
                    // impossible directory structure fails at its owning read boundary
                    if matches!(
                        &vessels,
                        Err(RouteMapVesselProjectionInvalid::DirectoryStructure)
                    ) {
                        return Err(SnapshotLoadFailure::Integrity);
                    }
                    finish_projected_map(
                        admitted,
                        mate_identity.id,
                        mate,
                        terminal,
                        vessels,
                        services,
                    )
                },
            );
        }
        let vessels = project_route_map_vessels(status, admitted.fixed_clock_millis, || {
            Err(RouteMapSourceUnavailable)
        })
        .map_err(vessel_failure)?;
        finish_projected_map(
            admitted,
            mate_identity.id,
            mate,
            terminal,
            Ok(vessels),
            services,
        )
    })
}

/// Bind the selected raw pair to the canonical catalog slugs before effects.
fn validate_selected_direction(
    admitted: &AdmittedRouteMap,
    selection: DirectionalScheduleSelectionRequest<'_>,
    selected: DirectionalScheduleSelectionView<'_>,
) -> Result<(), SnapshotLoadFailure> {
    let matched = &admitted.plan.matched;
    let terminal_identity = selected.terminal.identity();
    let mate_identity = selected.mate.identity();
    let mates = selected.terminal.mates().unwrap_or(&[]);
    let terminal_matches = catalog_id_for_slug(selection.terminal_slug)
        == Some(terminal_identity.id)
        && catalog_slug_for_id(terminal_identity.id) == Some(selection.terminal_slug);
    let mate_matches = match matched.route.id {
        "terminal-map" => {
            selection.mate_slug.is_none()
                && mates
                    .first()
                    .is_some_and(|identity| identity.id == mate_identity.id)
        }
        "mate-map" => selection.mate_slug.is_some_and(|slug| {
            catalog_id_for_slug(slug) == Some(mate_identity.id)
                && catalog_slug_for_id(mate_identity.id) == Some(slug)
        }),
        _ => false,
    };
    // reject detached, nonmember or self directions before cached schedule access
    if !terminal_matches
        || !mate_matches
        || terminal_identity.id == mate_identity.id
        || !mates.iter().any(|identity| identity.id == mate_identity.id)
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    Ok(())
}

/// reject stale cardinality after both projections
fn validate_current_cardinality(
    admitted: &AdmittedRouteMap,
    selected: DirectionalScheduleSelectionView<'_>,
) -> Result<(), SnapshotLoadFailure> {
    let mate_count = selected.terminal.mates().unwrap_or(&[]).len();
    // a stale route shape is a late non-snapshot result at the document boundary
    match admitted.plan.matched.route.id {
        "terminal-map" if mate_count == 1 => Ok(()),
        "mate-map" if mate_count > 1 => Ok(()),
        _ => Err(SnapshotLoadFailure::Integrity),
    }
}

/// Validate available response echoes before exposing any slot vessel IDs.
fn validate_schedule<'a>(
    schedule: RouteMapScheduleRead<'a>,
    request: DirectionalScheduleRequest<'_>,
) -> Result<(ValidatedMapSchedule, &'a [&'a str]), SnapshotLoadFailure> {
    Ok(match schedule {
        RouteMapScheduleRead::Available(input)
            if input.terminal_id == request.departing_id
                && input.mate_id == request.arriving_id
                && input.date == request.date =>
        {
            (ValidatedMapSchedule::Available, input.assigned_vessel_ids)
        }
        RouteMapScheduleRead::Available(_) => return Err(SnapshotLoadFailure::Integrity),
        RouteMapScheduleRead::NotFound => (ValidatedMapSchedule::NotFound, &[]),
        RouteMapScheduleRead::Refreshing => (ValidatedMapSchedule::Refreshing, &[]),
        RouteMapScheduleRead::Warming => (ValidatedMapSchedule::Warming, &[]),
    })
}

/// Translate one validated cached response into the public vessel-source status.
fn public_vessel_schedule<'a>(
    status: ValidatedMapSchedule,
    assigned_ids: &'a [&'a str],
) -> RouteMapSchedule<'a> {
    match status {
        ValidatedMapSchedule::Available => RouteMapSchedule::Available {
            assigned_vessel_ids: assigned_ids,
        },
        ValidatedMapSchedule::NotFound => RouteMapSchedule::NotFound,
        ValidatedMapSchedule::Refreshing => RouteMapSchedule::Refreshing,
        ValidatedMapSchedule::Warming => RouteMapSchedule::Warming,
    }
}

/// Read notices only after typed vessel projection, then produce the document.
fn finish_projected_map<S: RouteMapSnapshotServices>(
    admitted: &AdmittedRouteMap,
    mate_id: &str,
    mate: TerminalProjectionOutcome<'_>,
    terminal: TerminalProjectionOutcome<'_>,
    vessels: Result<ProjectedRouteMapVesselsSource<'_>, RouteMapVesselProjectionInvalid>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let notices = services.read_notices().map_err(source_unavailable)?;
    validate_final_implicit_mate_slug(admitted, mate_id)?;
    // actual public-shape errors settle only at final snapshot validation
    let vessels = vessels.map_err(|_| SnapshotLoadFailure::Integrity)?;
    let mate = require_complete_terminal(mate)?;
    let terminal = require_complete_terminal(terminal)?;
    notices.with_notices(|notices| {
        produce_route_map_document(RouteMapDocumentInput {
            mate: &mate,
            notices,
            observed_at_millis: admitted.fixed_clock_millis,
            plan: &admitted.plan,
            terminal: &terminal,
            vessels: &vessels,
        })
        .map(|document| document.into_loaded_snapshot())
        .map_err(|_| SnapshotLoadFailure::Integrity)
    })
}

/// require the final implicit SEO mate after all owned sources settle
fn validate_final_implicit_mate_slug(
    admitted: &AdmittedRouteMap,
    mate_id: &str,
) -> Result<(), SnapshotLoadFailure> {
    // the TypeScript metadata owner requires a catalog slug only at final SEO assembly
    if admitted.plan.matched.params.mate_slug.is_none() && catalog_slug_for_id(mate_id).is_none() {
        return Err(SnapshotLoadFailure::Unavailable);
    }
    Ok(())
}

/// Materialize only a complete terminal after map effects and final SEO settle.
fn require_complete_terminal(
    outcome: TerminalProjectionOutcome<'_>,
) -> Result<ProjectedTerminal<'_>, SnapshotLoadFailure> {
    outcome
        .into_projected()
        .ok_or(SnapshotLoadFailure::Integrity)
}

/// Map calendar admission failures to immutable request integrity.
fn calendar_failure(_: DirectionalScheduleCalendarError) -> SnapshotLoadFailure {
    SnapshotLoadFailure::Integrity
}

/// Hide source adapter diagnostics from the public failure boundary.
fn source_unavailable(_: RouteMapSourceUnavailable) -> SnapshotLoadFailure {
    SnapshotLoadFailure::Unavailable
}

/// Preserve typed terminal directory failures before interpreting missing selection.
fn terminal_read_failure(failure: DirectionalScheduleTerminalReadFailure) -> SnapshotLoadFailure {
    match failure {
        DirectionalScheduleTerminalReadFailure::SourceUnavailable => {
            SnapshotLoadFailure::Unavailable
        }
        DirectionalScheduleTerminalReadFailure::Integrity => SnapshotLoadFailure::Integrity,
    }
}

/// Distinguish adapter unavailability from malformed directory projection.
fn vessel_failure(error: RouteMapVesselsError<RouteMapSourceUnavailable>) -> SnapshotLoadFailure {
    match error {
        RouteMapVesselsError::Directory(_) => SnapshotLoadFailure::Unavailable,
        RouteMapVesselsError::DuplicateDirectoryKey { .. }
        | RouteMapVesselsError::InvalidObservedAt
        | RouteMapVesselsError::InvalidVesselNumber { .. } => SnapshotLoadFailure::Integrity,
    }
}

/// Preserve converter failures as source unavailability rather than public absence.
fn terminal_failure(
    error: TerminalProjectionError<RouteMapSourceUnavailable>,
) -> SnapshotLoadFailure {
    match error {
        TerminalProjectionError::HtmlToPlainText(_) => SnapshotLoadFailure::Unavailable,
        TerminalProjectionError::DuplicateInfoKey
        | TerminalProjectionError::DuplicateRouteKey
        | TerminalProjectionError::NumberFormatting => SnapshotLoadFailure::Integrity,
    }
}
