//! Load one admitted directional alerts or subscribe snapshot from held sources.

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
    snapshot_directional_alert_documents::{
        DirectionalAlertDocumentInput, produce_directional_alert_document,
    },
    snapshot_directional_schedule_loader::{
        DirectionalScheduleCalendarError, DirectionalScheduleSelectionRequest,
        DirectionalScheduleSelectionView, DirectionalScheduleTerminalRead,
        DirectionalScheduleTerminalReadFailure, plan_directional_schedule_dates,
    },
    snapshot_notice_reads::SnapshotNoticesRead,
    snapshot_terminal_projection::{
        HtmlToPlainTextOptions, ProjectedTerminal, TerminalProjectionError,
        TerminalProjectionOutcome, project_terminal_source,
    },
};

/// Hide held-store and converter diagnostics from the public loader boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirectionalAlertSourceUnavailable;

/// Typed ports expose only detached terminals, notices, and reviewed conversion.
pub trait DirectionalAlertSnapshotServices {
    type Terminals: DirectionalScheduleTerminalRead;
    type Notices: SnapshotNoticesRead;

    /// Return one detached held terminal directory before route selection.
    fn read_terminals(&self) -> Result<Self::Terminals, DirectionalAlertSourceUnavailable>;

    /// Read public notices once after both terminals finish their conversion work.
    fn read_notices(&self) -> Result<Self::Notices, DirectionalAlertSourceUnavailable>;

    /// Convert only terminal fields already admitted by the shared projector.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, DirectionalAlertSourceUnavailable>;
}

/// Retain normalized admission and the fixed Pacific route day before effects.
struct AdmittedDirectionalAlert {
    fixed_clock_millis: i64,
    plan: PublicDocumentPlan,
    route_date: String,
}

/// Load one exact alerts or subscribe snapshot without provider or account work.
pub fn load_directional_alert_snapshot<S: DirectionalAlertSnapshotServices>(
    request: SnapshotLoad<'_>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let admitted = admit_directional_alert(request)?;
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
            load_selected_direction(&admitted, selection, selected, services)
        })
        .map_err(terminal_read_failure)?
        .ok_or(SnapshotLoadFailure::Unavailable)?
}

/// Replay canonical no-query/no-ad admission and derive the fixed route day.
fn admit_directional_alert(
    request: SnapshotLoad<'_>,
) -> Result<AdmittedDirectionalAlert, SnapshotLoadFailure> {
    // adjacent routes never receive terminal or notice effects from this loader
    let DocumentLoad::Public(selected) = request.selected else {
        return Err(SnapshotLoadFailure::Unavailable);
    };
    let matched = &selected.matched;
    // only the two directional alert views are dispatched to this source owner
    if selected.host != HostProfile::FerryFyi
        || !matches!(
            matched.route.view,
            Some(RouteView::Alerts | RouteView::Subscribe)
        )
    {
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
    // normalized directional alert loads own no query, ad, or unrelated parameter state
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
    Ok(AdmittedDirectionalAlert {
        fixed_clock_millis,
        plan: PublicDocumentPlan {
            ad_placement_binding: None,
            host: selected.host,
            matched: normalized_match,
        },
        route_date: dates.route,
    })
}

/// Validate and run pair conversion work before the sole notice read.
fn load_selected_direction<S: DirectionalAlertSnapshotServices>(
    admitted: &AdmittedDirectionalAlert,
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
    let notices = services.read_notices().map_err(source_unavailable)?;
    validate_final_implicit_mate_slug(admitted, selected.mate.identity().id)?;
    let mate = require_complete_terminal(mate)?;
    let terminal = require_complete_terminal(terminal)?;
    notices.with_notices(|notices| {
        produce_directional_alert_document(DirectionalAlertDocumentInput {
            mate: &mate,
            notices,
            observed_at_millis: admitted.fixed_clock_millis,
            plan: &admitted.plan,
            terminal: &terminal,
        })
        .map(|document| document.into_loaded_snapshot())
        .map_err(|_| SnapshotLoadFailure::Integrity)
    })
}

/// Bind the selected held direction and distinguish canonical redirects from corruption.
fn validate_selected_direction(
    admitted: &AdmittedDirectionalAlert,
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
    let member = terminal_identity.id != mate_identity.id
        && mates.iter().any(|identity| identity.id == mate_identity.id);
    // detached terminal directories are integrity failures before conversion or notices
    if !terminal_matches || !member {
        return Err(SnapshotLoadFailure::Integrity);
    }
    let terminal_family = matches!(matched.route.id, "terminal-alerts" | "terminal-subscribe");
    if terminal_family {
        let selected_first = selection.mate_slug.is_none()
            && mates
                .first()
                .is_some_and(|identity| identity.id == mate_identity.id);
        if !selected_first {
            return Err(SnapshotLoadFailure::Integrity);
        }
        return Ok(());
    }
    let Some(mate_slug) = selection.mate_slug else {
        return Err(SnapshotLoadFailure::Integrity);
    };
    // the explicit path must name the exact selected catalog mate
    if !matches!(matched.route.id, "mate-alerts" | "mate-subscribe")
        || catalog_id_for_slug(mate_slug) != Some(mate_identity.id)
        || catalog_slug_for_id(mate_identity.id) != Some(mate_slug)
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    Ok(())
}

/// reject stale cardinality after both projections
fn validate_current_cardinality(
    admitted: &AdmittedDirectionalAlert,
    selected: DirectionalScheduleSelectionView<'_>,
) -> Result<(), SnapshotLoadFailure> {
    let mate_count = selected.terminal.mates().unwrap_or(&[]).len();
    // a late redirect is not a snapshot and becomes document integrity failure
    match admitted.plan.matched.route.id {
        "terminal-alerts" | "terminal-subscribe" if mate_count == 1 => Ok(()),
        "mate-alerts" | "mate-subscribe" if mate_count > 1 => Ok(()),
        _ => Err(SnapshotLoadFailure::Integrity),
    }
}

/// require the final implicit SEO mate after all owned sources settle
fn validate_final_implicit_mate_slug(
    admitted: &AdmittedDirectionalAlert,
    mate_id: &str,
) -> Result<(), SnapshotLoadFailure> {
    // the TypeScript metadata owner requires a catalog slug only at final SEO assembly
    if admitted.plan.matched.params.mate_slug.is_none() && catalog_slug_for_id(mate_id).is_none() {
        return Err(SnapshotLoadFailure::Unavailable);
    }
    Ok(())
}

/// Materialize only a complete terminal after notices and final SEO settle.
fn require_complete_terminal(
    outcome: TerminalProjectionOutcome<'_>,
) -> Result<ProjectedTerminal<'_>, SnapshotLoadFailure> {
    outcome
        .into_projected()
        .ok_or(SnapshotLoadFailure::Integrity)
}

/// Map Pacific calendar failures to immutable request integrity.
fn calendar_failure(_: DirectionalScheduleCalendarError) -> SnapshotLoadFailure {
    SnapshotLoadFailure::Integrity
}

/// Hide detached source-adapter diagnostics without fabricating public absence.
fn source_unavailable(_: DirectionalAlertSourceUnavailable) -> SnapshotLoadFailure {
    SnapshotLoadFailure::Unavailable
}

/// Retain the terminal adapter's unavailable versus integrity classification.
fn terminal_read_failure(failure: DirectionalScheduleTerminalReadFailure) -> SnapshotLoadFailure {
    match failure {
        DirectionalScheduleTerminalReadFailure::SourceUnavailable => {
            SnapshotLoadFailure::Unavailable
        }
        DirectionalScheduleTerminalReadFailure::Integrity => SnapshotLoadFailure::Integrity,
    }
}

/// Distinguish converter loss from malformed held terminal structure.
fn terminal_failure(
    error: TerminalProjectionError<DirectionalAlertSourceUnavailable>,
) -> SnapshotLoadFailure {
    match error {
        TerminalProjectionError::HtmlToPlainText(_) => SnapshotLoadFailure::Unavailable,
        TerminalProjectionError::DuplicateInfoKey
        | TerminalProjectionError::DuplicateRouteKey
        | TerminalProjectionError::NumberFormatting => SnapshotLoadFailure::Integrity,
    }
}
