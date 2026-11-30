//! Load one canonical terminal-details snapshot through held typed service ports.

use super::{
    canonical_resolver::{catalog_id_for_slug, is_exact_terminal_ad_binding},
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_cache_fill::EffectiveAdServingBinding,
    document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
    render_request::RenderOrigin,
    route_match::{
        CanonicalResolution, ParsedPublicUrl, RouteView, StaticTerminalResolver,
        classify_public_route_pure,
    },
    snapshot_directional_schedule_loader::{
        DirectionalScheduleCalendarError, DirectionalScheduleSelectionRequest,
        DirectionalScheduleSelectionView, DirectionalScheduleTerminalRead,
        DirectionalScheduleTerminalReadFailure, plan_directional_schedule_dates,
    },
    snapshot_home::HomeSelectedAd,
    snapshot_json::AdCampaignCreative,
    snapshot_notice_reads::SnapshotNoticesRead,
    snapshot_terminal_details_document::{
        TerminalDetailsDocumentInput, produce_terminal_details_document,
    },
    snapshot_terminal_projection::{
        HtmlToPlainTextOptions, TerminalProjectionError, project_terminal_source,
    },
};

/// Hide terminal, notice, and converter diagnostics at the public loader boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalDetailsSourceUnavailable;

/// Typed ports expose one detached directory, one notice read, and reviewed conversion.
pub trait TerminalDetailsSnapshotServices {
    type Terminals: DirectionalScheduleTerminalRead;
    type Notices: SnapshotNoticesRead;

    /// Read the complete raw terminal directory into one detached handle.
    fn read_terminals(&self) -> Result<Self::Terminals, TerminalDetailsSourceUnavailable>;

    /// Read public notices exactly once after both terminal projections succeed.
    fn read_notices(&self) -> Result<Self::Notices, TerminalDetailsSourceUnavailable>;

    /// Convert only terminal fields already admitted by the shared projector.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, TerminalDetailsSourceUnavailable>;
}

/// Retain normalized admission, held ad, and the fixed Pacific route day.
struct AdmittedTerminalDetails<'creative> {
    creative: Option<&'creative AdCampaignCreative>,
    fixed_clock_millis: i64,
    plan: PublicDocumentPlan,
    route_date: String,
    terminal_id: &'static str,
}

/// Load one terminal-details snapshot without rereading ads or invoking other sources.
pub fn load_terminal_details_snapshot<S: TerminalDetailsSnapshotServices>(
    request: SnapshotLoad<'_>,
    selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let admitted = admit_terminal_details(request, selected_ad)?;
    let terminal_slug = admitted
        .plan
        .matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(SnapshotLoadFailure::Integrity)?;
    let terminals = services.read_terminals().map_err(source_unavailable)?;
    // terminal details always uses the actual implicit first mate under shared selection custody
    terminals
        .with_selected(
            DirectionalScheduleSelectionRequest {
                terminal_slug,
                mate_slug: None,
            },
            |selected| load_selected_terminal(&admitted, selected, services),
        )
        .map_err(terminal_read_failure)?
        .ok_or(SnapshotLoadFailure::Unavailable)?
}

/// Replay terminal-only admission and reject incoherent held ad state before reads.
fn admit_terminal_details<'creative>(
    request: SnapshotLoad<'_>,
    selected_ad: Option<EffectiveAdServingBinding<'creative, AdCampaignCreative>>,
) -> Result<AdmittedTerminalDetails<'creative>, SnapshotLoadFailure> {
    // adjacent and not-found routes never receive terminal or notice effects here
    let DocumentLoad::Public(selected) = request.selected else {
        return Err(SnapshotLoadFailure::Unavailable);
    };
    let matched = &selected.matched;
    // explicit mate terminal routes redirect outside this operational loader
    if selected.host != HostProfile::FerryFyi
        || matched.route.id != "terminal-details"
        || matched.route.view != Some(RouteView::Terminal)
        || matched.params.mate_slug.is_some()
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
        CanonicalResolution::Eligible(expected) if &expected == matched => expected,
        CanonicalResolution::Eligible(_)
        | CanonicalResolution::Private(_)
        | CanonicalResolution::Redirect { .. }
        | CanonicalResolution::Unknown => return Err(SnapshotLoadFailure::Integrity),
    };
    // normalized terminal loads own no public query or unrelated parameter state
    if origin.map(RenderOrigin::host_profile) != Some(selected.host)
        || !matched.query.query_key().0.is_empty()
        || !matched.query.rejected.is_empty()
        || matched.params.terminal_id.is_some()
        || matched.params.vessel_id.is_some()
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    let Some(canonical_ad) = selected.ad_placement_binding.as_ref() else {
        return Err(SnapshotLoadFailure::Integrity);
    };
    let terminal_slug = normalized_match
        .params
        .terminal_slug
        .as_deref()
        .ok_or(SnapshotLoadFailure::Integrity)?;
    let terminal_id = catalog_id_for_slug(terminal_slug).ok_or(SnapshotLoadFailure::Integrity)?;
    // both canonical and already-selected serving state must be coherent before I/O
    let Some(selected_ad) = selected_ad else {
        return Err(SnapshotLoadFailure::Integrity);
    };
    if !is_exact_terminal_ad_binding(&normalized_match, canonical_ad)
        || canonical_ad.route_identity.departure_terminal_id.as_deref() != Some(terminal_id)
        || selected_ad.canonical != canonical_ad
        || selected_ad
            .creative
            .is_some_and(|creative| creative.placement_key != canonical_ad.placement_key)
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    let fixed_clock_millis =
        i64::try_from(request.rendered_at_ms).map_err(|_| SnapshotLoadFailure::Integrity)?;
    let dates =
        plan_directional_schedule_dates(fixed_clock_millis, None).map_err(calendar_failure)?;
    Ok(AdmittedTerminalDetails {
        creative: selected_ad.creative,
        fixed_clock_millis,
        plan: PublicDocumentPlan {
            ad_placement_binding: Some(canonical_ad.clone()),
            host: selected.host,
            matched: normalized_match,
        },
        route_date: dates.route,
        terminal_id,
    })
}

/// Validate exact held rows, project mate then terminal, and read notices once.
fn load_selected_terminal<S: TerminalDetailsSnapshotServices>(
    admitted: &AdmittedTerminalDetails<'_>,
    selected: DirectionalScheduleSelectionView<'_>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let binding = admitted
        .plan
        .ad_placement_binding
        .as_ref()
        .ok_or(SnapshotLoadFailure::Integrity)?;
    let route = &binding.route_identity;
    let terminal_identity = selected.terminal.identity();
    let mate_identity = selected.mate.identity();
    let first_mate_id = selected
        .terminal
        .mates()
        .and_then(|mates| mates.first())
        .map(|mate| mate.id)
        .ok_or(SnapshotLoadFailure::Unavailable)?;
    // keyed rows and the held canonical ad must agree with the exact first pair
    if terminal_identity.id != admitted.terminal_id
        || mate_identity.id != first_mate_id
        || route.departure_terminal_id.as_deref() != Some(terminal_identity.id)
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    let convert = |html: &str, options| services.html_to_plain_text(html, options);
    let mate = project_terminal_source(selected.mate, &admitted.route_date, convert)
        .map_err(terminal_failure)?;
    let convert = |html: &str, options| services.html_to_plain_text(html, options);
    let terminal = project_terminal_source(selected.terminal, &admitted.route_date, convert)
        .map_err(terminal_failure)?;
    // the live loader projects both changed rows before its injected-ad pair comparison
    if route.arrival_terminal_id.as_deref() != Some(mate_identity.id) {
        return Err(SnapshotLoadFailure::Integrity);
    }
    let notices = services.read_notices().map_err(source_unavailable)?;
    // malformed actual terminal fields fail only after the source notice read settles
    let mate = mate
        .into_projected()
        .ok_or(SnapshotLoadFailure::Integrity)?;
    let terminal = terminal
        .into_projected()
        .ok_or(SnapshotLoadFailure::Integrity)?;
    notices.with_notices(|notices| {
        produce_terminal_details_document(TerminalDetailsDocumentInput {
            ad: HomeSelectedAd {
                creative: admitted.creative,
                placement_key: &binding.placement_key,
            },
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

/// Map Pacific calendar failures to immutable request integrity.
fn calendar_failure(_: DirectionalScheduleCalendarError) -> SnapshotLoadFailure {
    SnapshotLoadFailure::Integrity
}

/// Hide adapter diagnostics without fabricating authoritative absence.
fn source_unavailable(_: TerminalDetailsSourceUnavailable) -> SnapshotLoadFailure {
    SnapshotLoadFailure::Unavailable
}

/// Preserve shared terminal source failures separately from projection integrity.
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
    error: TerminalProjectionError<TerminalDetailsSourceUnavailable>,
) -> SnapshotLoadFailure {
    match error {
        TerminalProjectionError::HtmlToPlainText(_) => SnapshotLoadFailure::Unavailable,
        TerminalProjectionError::DuplicateInfoKey
        | TerminalProjectionError::DuplicateRouteKey
        | TerminalProjectionError::NumberFormatting => SnapshotLoadFailure::Integrity,
    }
}
