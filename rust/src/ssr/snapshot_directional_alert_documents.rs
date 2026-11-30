//! Produce complete directional alerts and subscription snapshots from held values.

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
    snapshot_scalars::{ecmascript_iso, push_json_string},
    snapshot_terminal_projection::{
        ProjectedTerminal, TerminalProjectionError, push_bulletins, push_projected_terminal,
    },
};

const ALERT_SOURCES: &[PublicSsrSourceKey] = &[
    PublicSsrSourceKey::Route,
    PublicSsrSourceKey::Bulletins,
    PublicSsrSourceKey::Notices,
];
const SUBSCRIBE_SOURCES: &[PublicSsrSourceKey] = &[
    PublicSsrSourceKey::Route,
    PublicSsrSourceKey::AlertGuidance,
    PublicSsrSourceKey::Notices,
];
const ALERT_GUIDANCE_BODY: &str =
    "Sign in after the page loads to manage personal ferry alert rules.";
const ALERT_GUIDANCE_TITLE: &str = "Ferry alerts";

/// Complete held inputs for one canonical directional alerts document.
pub struct DirectionalAlertDocumentInput<'a> {
    pub mate: &'a ProjectedTerminal<'a>,
    pub notices: HomeNotices<'a>,
    pub observed_at_millis: i64,
    pub plan: &'a PublicDocumentPlan,
    pub terminal: &'a ProjectedTerminal<'a>,
}

/// Keep one validated allocation attached to its exact admitted match.
#[derive(Debug, PartialEq)]
pub struct DirectionalAlertDocument {
    matched: PublicRouteMatch,
    snapshot: OwnedValidatedSnapshot,
}

impl DirectionalAlertDocument {
    /// Borrow the exact validated snapshot bytes.
    pub fn json(&self) -> &[u8] {
        self.snapshot.json()
    }

    /// Transfer validated bytes and identity into the unmounted loader seam.
    pub fn into_loaded_snapshot(self) -> LoadedPublicSnapshot {
        LoadedPublicSnapshot::from_validated(self.matched, self.snapshot)
    }
}

/// Fail closed on route, source, scalar, size, or snapshot drift.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectionalAlertDocumentError {
    Admission(AdmissionError),
    InvalidIdentity,
    InvalidObservedAt,
    InvalidSnapshot(SnapshotJsonError),
    InvalidTerminal(TerminalProjectionError<Infallible>),
    TooLarge,
}

impl From<TerminalProjectionError<Infallible>> for DirectionalAlertDocumentError {
    /// Preserve the accepted terminal and bulletin writer's typed rejection.
    fn from(value: TerminalProjectionError<Infallible>) -> Self {
        Self::InvalidTerminal(value)
    }
}

/// Build and validate one complete alerts or subscribe snapshot without I/O.
pub fn produce_directional_alert_document(
    input: DirectionalAlertDocumentInput<'_>,
) -> Result<DirectionalAlertDocument, DirectionalAlertDocumentError> {
    let observed_at = ecmascript_iso(input.observed_at_millis)
        .ok_or(DirectionalAlertDocumentError::InvalidObservedAt)?;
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
    output.extend_from_slice(br#","routeId":"#);
    push_json_string(&mut output, matched.route.id);
    output.extend_from_slice(br#","routeParams":{"terminalSlug":"#);
    let terminal_slug = matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(DirectionalAlertDocumentError::InvalidIdentity)?;
    push_json_string(&mut output, terminal_slug);
    // explicit route families retain the canonical mate parameter after terminalSlug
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
    output.extend_from_slice(b"}}");
    // the route view owns exactly one of the two middle public sources
    match matched.route.view {
        Some(RouteView::Alerts) => {
            output.extend_from_slice(br#","bulletins":{"outcome":"#);
            push_json_string(
                &mut output,
                if input.terminal.bulletins.is_empty() {
                    "empty"
                } else {
                    "value"
                },
            );
            output.extend_from_slice(br#","observedAt":"#);
            push_json_string(&mut output, &observed_at);
            output.extend_from_slice(br#","sourceUpdatedAt":null,"value":"#);
            push_bulletins(&mut output, input.terminal.bulletins)?;
            output.push(b'}');
        }
        Some(RouteView::Subscribe) => {
            output.extend_from_slice(br#","alertGuidance":{"outcome":"value","observedAt":"#);
            push_json_string(&mut output, &observed_at);
            output.extend_from_slice(br#","sourceUpdatedAt":null,"value":{"body":"#);
            push_json_string(&mut output, ALERT_GUIDANCE_BODY);
            output.extend_from_slice(br#","title":"#);
            push_json_string(&mut output, ALERT_GUIDANCE_TITLE);
            output.extend_from_slice(b"}}");
        }
        _ => return Err(DirectionalAlertDocumentError::InvalidIdentity),
    }
    output.extend_from_slice(br#","notices":{"outcome":"#);
    push_notice_source(&mut output, &observed_at, input.notices);
    output.extend_from_slice(br#"},"version":"#);
    output.extend_from_slice(PUBLIC_SSR_SNAPSHOT_VERSION.to_string().as_bytes());
    output.push(b'}');
    // a complete snapshot must remain inside the established renderer frame
    if output.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(DirectionalAlertDocumentError::TooLarge);
    }
    let snapshot = OwnedValidatedSnapshot::from_json(output)
        .map_err(DirectionalAlertDocumentError::InvalidSnapshot)?;
    validate_snapshot_for_match(HostProfile::FerryFyi, &matched, snapshot.identity())
        .map_err(DirectionalAlertDocumentError::Admission)?;
    Ok(DirectionalAlertDocument { matched, snapshot })
}

/// Exact dynamic metadata for one alerts or subscribe route family.
struct DirectionalAlertMetadata {
    canonical_path: String,
    description: String,
    title: String,
}

/// Bind generated route identity, exact catalog direction, and no-query/no-ad policy.
fn validate_identity(
    input: &DirectionalAlertDocumentInput<'_>,
) -> Result<DirectionalAlertMetadata, DirectionalAlertDocumentError> {
    let matched = &input.plan.matched;
    let (view, suffix, required_sources) = match matched.route.id {
        "terminal-alerts" | "mate-alerts" => (RouteView::Alerts, "alerts", ALERT_SOURCES),
        "terminal-subscribe" | "mate-subscribe" => {
            (RouteView::Subscribe, "subscribe", SUBSCRIBE_SOURCES)
        }
        _ => return Err(DirectionalAlertDocumentError::InvalidIdentity),
    };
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
        .ok_or(DirectionalAlertDocumentError::InvalidIdentity)?;
    let terminal_family = matches!(matched.route.id, "terminal-alerts" | "terminal-subscribe");
    let mate_segment = if terminal_family {
        // implicit routes require the one catalog-known held mate
        if input.terminal.mates.len() != 1
            || matched.params.mate_slug.is_some()
            || input
                .terminal
                .mates
                .first()
                .is_none_or(|identity| identity.id != input.mate.identity.id)
            || catalog_slug_for_id(input.mate.identity.id).is_none()
        {
            return Err(DirectionalAlertDocumentError::InvalidIdentity);
        }
        String::new()
    } else {
        // explicit routes require a multi-mate terminal and the exact catalog slug
        let Some(mate_slug) = matched.params.mate_slug.as_deref() else {
            return Err(DirectionalAlertDocumentError::InvalidIdentity);
        };
        if input.terminal.mates.len() <= 1
            || catalog_id_for_slug(mate_slug) != Some(input.mate.identity.id)
            || catalog_slug_for_id(input.mate.identity.id) != Some(mate_slug)
        {
            return Err(DirectionalAlertDocumentError::InvalidIdentity);
        }
        format!("/{mate_slug}")
    };
    let canonical_path = format!("/{terminal_slug}{mate_segment}/{suffix}");
    // bind the exact generated manifest, canonical path, held pair, and public policy
    if input.plan.host != HostProfile::FerryFyi
        || input.plan.ad_placement_binding.is_some()
        || !exact
        || matched.route.view != Some(view)
        || matched.route.required_sources != required_sources
        || !matched.query.query_key().0.is_empty()
        || !matched.query.rejected.is_empty()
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
    {
        return Err(DirectionalAlertDocumentError::InvalidIdentity);
    }
    let route_name = format!(
        "{} to {}",
        input.terminal.identity.name, input.mate.identity.name
    );
    let (title, description) = match view {
        RouteView::Alerts => (
            format!("{route_name} Ferry Service Alerts - Ferry FYI"),
            format!(
                "Review current Washington State Ferries service bulletins, reported cancellations, and rider alerts for the {route_name} route."
            ),
        ),
        RouteView::Subscribe => (
            format!("{route_name} Ferry Alerts & Notifications - Ferry FYI"),
            format!(
                "Learn about and configure Ferry FYI sailing, capacity, and service-alert notifications for the {route_name} Washington State Ferries route."
            ),
        ),
        _ => return Err(DirectionalAlertDocumentError::InvalidIdentity),
    };
    Ok(DirectionalAlertMetadata {
        canonical_path,
        description,
        title,
    })
}
