//! Produce one complete canonical terminal-details snapshot from held values.

use super::{
    admission::{AdmissionError, validate_snapshot_for_match},
    canonical_resolver::{catalog_id_for_slug, catalog_slug_for_id, is_exact_terminal_ad_binding},
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_render::LoadedPublicSnapshot,
    protocol::SSR_RENDERER_MAX_FRAME_BYTES,
    route_match::{
        CanonicalResolution, ParsedPublicUrl, PublicRouteMatch, PublicSsrSourceKey, RouteView,
        StaticTerminalResolver, classify_public_route_pure,
    },
    snapshot_camera_route_sources::{CameraRouteSourcesError, push_ad_source, push_route_source},
    snapshot_home::{HomeNotices, HomeSelectedAd, push_notice_source},
    snapshot_json::{OwnedValidatedSnapshot, PUBLIC_SSR_SNAPSHOT_VERSION, SnapshotJsonError},
    snapshot_scalars::{ecmascript_iso, push_json_string},
    snapshot_terminal_projection::ProjectedTerminal,
};

const TERMINAL_DETAILS_SOURCES: &[PublicSsrSourceKey] = &[
    PublicSsrSourceKey::Ad,
    PublicSsrSourceKey::Route,
    PublicSsrSourceKey::Notices,
];

/// Complete held inputs for one canonical terminal-details document.
pub struct TerminalDetailsDocumentInput<'a> {
    pub ad: HomeSelectedAd<'a>,
    pub mate: &'a ProjectedTerminal<'a>,
    pub notices: HomeNotices<'a>,
    pub observed_at_millis: i64,
    pub plan: &'a PublicDocumentPlan,
    pub terminal: &'a ProjectedTerminal<'a>,
}

/// Keep one validated allocation attached to its exact admitted match.
#[derive(Debug, PartialEq)]
pub struct TerminalDetailsDocument {
    matched: PublicRouteMatch,
    snapshot: OwnedValidatedSnapshot,
}

impl TerminalDetailsDocument {
    /// Borrow the exact validated snapshot bytes.
    pub fn json(&self) -> &[u8] {
        self.snapshot.json()
    }

    /// Transfer validated bytes and identity into the unmounted loader seam.
    pub fn into_loaded_snapshot(self) -> LoadedPublicSnapshot {
        LoadedPublicSnapshot::from_validated(self.matched, self.snapshot)
    }
}

/// Fail closed on route, ad, source, scalar, size, or snapshot drift.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalDetailsDocumentError {
    Admission(AdmissionError),
    InvalidAdBinding,
    InvalidIdentity,
    InvalidObservedAt,
    InvalidRoute(CameraRouteSourcesError),
    InvalidSnapshot(SnapshotJsonError),
    TooLarge,
}

impl From<CameraRouteSourcesError> for TerminalDetailsDocumentError {
    /// Preserve the accepted route writer's typed rejection.
    fn from(value: CameraRouteSourcesError) -> Self {
        Self::InvalidRoute(value)
    }
}

/// Build and validate one complete terminal-details snapshot without performing I/O.
pub fn produce_terminal_details_document(
    input: TerminalDetailsDocumentInput<'_>,
) -> Result<TerminalDetailsDocument, TerminalDetailsDocumentError> {
    let observed_at = ecmascript_iso(input.observed_at_millis)
        .ok_or(TerminalDetailsDocumentError::InvalidObservedAt)?;
    let metadata = validate_identity(&input)?;
    let matched = input.plan.matched.clone();
    let mut output = Vec::with_capacity(8_192);
    output.extend_from_slice(br#"{"canonicalHost":"ferry.fyi","canonicalPath":"#);
    push_json_string(&mut output, &metadata.canonical_path);
    output.extend_from_slice(
        br#","hostProfile":"ferry.fyi","indexability":"indexable","metadata":{"canonicalPath":"#,
    );
    push_json_string(&mut output, &metadata.canonical_path);
    output.extend_from_slice(br#","description":"#);
    push_json_string(&mut output, &metadata.description);
    output.extend_from_slice(br#","robots":"index,follow","title":"#);
    push_json_string(&mut output, &metadata.title);
    output.extend_from_slice(br#"},"normalizedUrl":{"path":"#);
    push_json_string(&mut output, &metadata.canonical_path);
    output.extend_from_slice(br#","query":{}},"renderedAt":"#);
    push_json_string(&mut output, &observed_at);
    output.extend_from_slice(br#","routeId":"terminal-details","routeParams":{"terminalSlug":"#);
    let terminal_slug = matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(TerminalDetailsDocumentError::InvalidIdentity)?;
    push_json_string(&mut output, terminal_slug);
    output.extend_from_slice(br#"},"sources":"#);
    // the live branch inserts route before the manifest-first selected ad
    push_route_source(&mut output, &observed_at, input.mate, input.terminal)?;
    push_ad_source(&mut output, &observed_at, input.ad);
    output.extend_from_slice(br#","notices":{"outcome":"#);
    push_notice_source(&mut output, &observed_at, input.notices);
    output.extend_from_slice(br#"},"version":"#);
    output.extend_from_slice(PUBLIC_SSR_SNAPSHOT_VERSION.to_string().as_bytes());
    output.push(b'}');
    // a complete snapshot must remain inside the established renderer frame
    if output.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(TerminalDetailsDocumentError::TooLarge);
    }
    let snapshot = OwnedValidatedSnapshot::from_json(output)
        .map_err(TerminalDetailsDocumentError::InvalidSnapshot)?;
    validate_snapshot_for_match(HostProfile::FerryFyi, &matched, snapshot.identity())
        .map_err(TerminalDetailsDocumentError::Admission)?;
    Ok(TerminalDetailsDocument { matched, snapshot })
}

/// Exact terminal-only metadata owned by the public terminal page.
struct TerminalDetailsMetadata {
    canonical_path: String,
    description: String,
    title: String,
}

/// Bind the sole snapshot route to the exact held first mate and trusted ad.
fn validate_identity(
    input: &TerminalDetailsDocumentInput<'_>,
) -> Result<TerminalDetailsMetadata, TerminalDetailsDocumentError> {
    let matched = &input.plan.matched;
    let replay = classify_public_route_pure(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: &matched.route_path,
            raw_search: "",
        },
        Some(StaticTerminalResolver),
    );
    let exact = matches!(replay, CanonicalResolution::Eligible(expected) if &expected == matched);
    let terminal_slug = matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(TerminalDetailsDocumentError::InvalidIdentity)?;
    let canonical_path = format!("/{terminal_slug}/terminal");
    let first_mate = input
        .terminal
        .mates
        .first()
        .ok_or(TerminalDetailsDocumentError::InvalidIdentity)?;
    // mate-details canonicalizes before terminal-store access and never owns a document
    if input.plan.host != HostProfile::FerryFyi
        || !exact
        || matched.route.id != "terminal-details"
        || matched.route.view != Some(RouteView::Terminal)
        || matched.route.required_sources != TERMINAL_DETAILS_SOURCES
        || !matched.query.query_key().0.is_empty()
        || !matched.query.rejected.is_empty()
        || matched.params.mate_slug.is_some()
        || matched.params.terminal_id.is_some()
        || matched.params.vessel_id.is_some()
        || catalog_id_for_slug(terminal_slug) != Some(input.terminal.identity.id)
        || catalog_slug_for_id(input.terminal.identity.id) != Some(terminal_slug)
        || first_mate.id != input.mate.identity.id
        || canonical_path != matched.canonical_path
        || canonical_path != matched.route_path
    {
        return Err(TerminalDetailsDocumentError::InvalidIdentity);
    }
    let binding = input
        .plan
        .ad_placement_binding
        .as_ref()
        .ok_or(TerminalDetailsDocumentError::InvalidAdBinding)?;
    let route = &binding.route_identity;
    // the trusted creative must remain attached to the selected first-mate direction
    if !is_exact_terminal_ad_binding(matched, binding)
        || route.departure_terminal_id.as_deref() != Some(input.terminal.identity.id)
        || route.arrival_terminal_id.as_deref() != Some(input.mate.identity.id)
        || input.ad.placement_key != binding.placement_key
        || input
            .ad
            .creative
            .is_some_and(|creative| creative.placement_key != binding.placement_key)
    {
        return Err(TerminalDetailsDocumentError::InvalidAdBinding);
    }
    Ok(TerminalDetailsMetadata {
        canonical_path,
        description: format!(
            "Find {} ferry terminal directions, parking, transit, accessibility and facilities, plus routes, fares and dated WSF arrival guidance.",
            input.terminal.identity.name
        ),
        title: format!(
            "{} Ferry Terminal: Parking & Directions - Ferry FYI",
            input.terminal.identity.name
        ),
    })
}
