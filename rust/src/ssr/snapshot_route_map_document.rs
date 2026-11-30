//! Produce complete validated route-map snapshots from already-held typed sources.

use std::convert::Infallible;

use super::{
    admission::{AdmissionError, validate_snapshot_for_match},
    canonical_resolver::{catalog_id_for_slug, catalog_slug_for_id},
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_render::LoadedPublicSnapshot,
    protocol::SSR_RENDERER_MAX_FRAME_BYTES,
    route_match::{
        CanonicalResolution, ParsedPublicUrl, PublicRouteMatch, PublicSsrSourceKey, RouteView,
        StaticTerminalResolver, classify_public_route_pure,
    },
    snapshot_home::{HomeNotices, push_notice_source},
    snapshot_json::{OwnedValidatedSnapshot, PUBLIC_SSR_SNAPSHOT_VERSION, SnapshotJsonError},
    snapshot_route_map_vessels::{
        ProjectedRouteMapVesselsSource, RouteMapVesselsEncodingError, route_map_vessels_source_json,
    },
    snapshot_scalars::{ecmascript_iso, push_json_string},
    snapshot_terminal_projection::{
        ProjectedTerminal, TerminalProjectionError, push_projected_terminal,
    },
};

const MAP_SOURCES: &[PublicSsrSourceKey] = &[
    PublicSsrSourceKey::Route,
    PublicSsrSourceKey::Vessels,
    PublicSsrSourceKey::Notices,
];

/// Complete already-held inputs for one canonical map document.
pub struct RouteMapDocumentInput<'a> {
    pub mate: &'a ProjectedTerminal<'a>,
    pub notices: HomeNotices<'a>,
    pub observed_at_millis: i64,
    pub plan: &'a PublicDocumentPlan,
    pub terminal: &'a ProjectedTerminal<'a>,
    pub vessels: &'a ProjectedRouteMapVesselsSource<'a>,
}

/// Keep one validated allocation attached to its exact admitted match.
#[derive(Debug, PartialEq)]
pub struct RouteMapDocument {
    matched: PublicRouteMatch,
    snapshot: OwnedValidatedSnapshot,
}

impl RouteMapDocument {
    /// Borrow the exact validated snapshot bytes.
    pub fn json(&self) -> &[u8] {
        self.snapshot.json()
    }

    /// Transfer validated bytes and identity into the unmounted loader seam.
    pub fn into_loaded_snapshot(self) -> LoadedPublicSnapshot {
        LoadedPublicSnapshot::from_validated(self.matched, self.snapshot)
    }
}

/// Fail closed on route, source, scalar, size or snapshot drift.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RouteMapDocumentError {
    Admission(AdmissionError),
    InvalidIdentity,
    InvalidObservedAt,
    InvalidSnapshot(SnapshotJsonError),
    InvalidTerminal(TerminalProjectionError<Infallible>),
    InvalidVessels(RouteMapVesselsEncodingError),
    TooLarge,
}

impl From<TerminalProjectionError<Infallible>> for RouteMapDocumentError {
    /// Preserve the accepted terminal writer's typed rejection.
    fn from(value: TerminalProjectionError<Infallible>) -> Self {
        Self::InvalidTerminal(value)
    }
}

impl From<RouteMapVesselsEncodingError> for RouteMapDocumentError {
    /// Preserve the accepted vessel source writer's typed rejection.
    fn from(value: RouteMapVesselsEncodingError) -> Self {
        Self::InvalidVessels(value)
    }
}

/// Build and validate one complete route-map snapshot without performing I/O.
pub fn produce_route_map_document(
    input: RouteMapDocumentInput<'_>,
) -> Result<RouteMapDocument, RouteMapDocumentError> {
    let observed_at =
        ecmascript_iso(input.observed_at_millis).ok_or(RouteMapDocumentError::InvalidObservedAt)?;
    let metadata = validate_identity(&input, &observed_at)?;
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
    output.extend_from_slice(br#","routeId":"#);
    push_json_string(&mut output, matched.route.id);
    output.extend_from_slice(br#","routeParams":{"terminalSlug":"#);
    let terminal_slug = matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(RouteMapDocumentError::InvalidIdentity)?;
    push_json_string(&mut output, terminal_slug);
    // multi-mate routes retain their explicit canonical mate parameter
    if let Some(mate_slug) = matched.params.mate_slug.as_deref() {
        output.extend_from_slice(br#","mateSlug":"#);
        push_json_string(&mut output, mate_slug);
    }
    output.extend_from_slice(br#"},"sources":{"route":{"outcome":"value","observedAt":"#);
    push_json_string(&mut output, &observed_at);
    output.extend_from_slice(br#","sourceUpdatedAt":null,"value":{"mate":"#);
    push_projected_terminal(&mut output, input.mate)?;
    output.extend_from_slice(br#","terminal":"#);
    push_projected_terminal(&mut output, input.terminal)?;
    output.extend_from_slice(br#"}},"vessels":"#);
    let vessels = route_map_vessels_source_json(input.vessels)?;
    output.extend_from_slice(&vessels);
    output.extend_from_slice(br#","notices":{"outcome":"#);
    push_notice_source(&mut output, &observed_at, input.notices);
    output.extend_from_slice(br#"},"version":"#);
    output.extend_from_slice(PUBLIC_SSR_SNAPSHOT_VERSION.to_string().as_bytes());
    output.push(b'}');
    // a complete document must remain inside the established renderer frame
    if output.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(RouteMapDocumentError::TooLarge);
    }
    let snapshot = OwnedValidatedSnapshot::from_json(output)
        .map_err(RouteMapDocumentError::InvalidSnapshot)?;
    validate_snapshot_for_match(HostProfile::FerryFyi, &matched, snapshot.identity())
        .map_err(RouteMapDocumentError::Admission)?;
    Ok(RouteMapDocument { matched, snapshot })
}

/// Exact dynamic metadata owned by the public route-map branch.
struct RouteMapMetadata {
    canonical_path: String,
    description: String,
    title: String,
}

/// Validate normalized admission, pair identity and shared source clock.
fn validate_identity(
    input: &RouteMapDocumentInput<'_>,
    observed_at: &str,
) -> Result<RouteMapMetadata, RouteMapDocumentError> {
    let matched = &input.plan.matched;
    // only the two dynamic map route families can own these sources
    if !matches!(matched.route.id, "terminal-map" | "mate-map") {
        return Err(RouteMapDocumentError::InvalidIdentity);
    }
    let query = matched.query.query_key().0;
    let replay = classify_public_route_pure(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: &matched.route_path,
            raw_search: query,
        },
        Some(StaticTerminalResolver),
    );
    let exact = matches!(replay, CanonicalResolution::Eligible(expected) if &expected == matched);
    let terminal_slug = matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(RouteMapDocumentError::InvalidIdentity)?;
    let mate_segment = match matched.route.id {
        "terminal-map"
            if input.terminal.mates.len() == 1
                && matched.params.mate_slug.is_none()
                && input
                    .terminal
                    .mates
                    .first()
                    .is_some_and(|identity| identity.id == input.mate.identity.id)
                && catalog_slug_for_id(input.mate.identity.id).is_some() =>
        {
            String::new()
        }
        "mate-map" if input.terminal.mates.len() > 1 => {
            let Some(mate_slug) = matched.params.mate_slug.as_deref() else {
                return Err(RouteMapDocumentError::InvalidIdentity);
            };
            // the explicit slug chooses one exact catalog terminal, not any listed mate
            if catalog_id_for_slug(mate_slug) != Some(input.mate.identity.id)
                || catalog_slug_for_id(input.mate.identity.id) != Some(mate_slug)
            {
                return Err(RouteMapDocumentError::InvalidIdentity);
            }
            format!("/{mate_slug}")
        }
        _ => return Err(RouteMapDocumentError::InvalidIdentity),
    };
    let canonical_path = format!("/{terminal_slug}{mate_segment}/map");
    // bind the normalized match, exact pair, no-ad policy and complete source clock
    if input.plan.host != HostProfile::FerryFyi
        || input.plan.ad_placement_binding.is_some()
        || !exact
        || matched.route.view != Some(RouteView::Map)
        || matched.route.required_sources != MAP_SOURCES
        || !matched.query.rejected.is_empty()
        || !matched.query.query_key().0.is_empty()
        || matched.params.terminal_id.is_some()
        || matched.params.vessel_id.is_some()
        || catalog_id_for_slug(terminal_slug) != Some(input.terminal.identity.id)
        || catalog_slug_for_id(input.terminal.identity.id) != Some(terminal_slug)
        || canonical_path != matched.canonical_path
        || canonical_path != matched.route_path
        || input.terminal.identity.id == input.mate.identity.id
        || !input
            .terminal
            .mates
            .iter()
            .any(|identity| identity.id == input.mate.identity.id)
        || input.vessels.observed_at() != observed_at
    {
        return Err(RouteMapDocumentError::InvalidIdentity);
    }
    let route_name = format!(
        "{} to {}",
        input.terminal.identity.name, input.mate.identity.name
    );
    Ok(RouteMapMetadata {
        canonical_path,
        description: format!(
            "Explore vessel locations, terminal geography, and route context for the {route_name} Washington State Ferries crossing before your trip."
        ),
        title: format!("{route_name} Ferry Map & Vessel Locations - Ferry FYI"),
    })
}
