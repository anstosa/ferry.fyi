//! Dependency-free producers for canonical public snapshots with no service reads.

use super::{
    document_cache::HostProfile,
    protocol::SSR_RENDERER_MAX_FRAME_BYTES,
    route_match::{FixedMetadata, IndexabilityPolicy, PublicSsrSourceKey, RouteDefinition},
    snapshot_identity::RouteKind,
    snapshot_json::{
        OwnedValidatedSnapshot,
        scalars::{ecmascript_iso, push_json_string},
    },
};

/// borrow release-owned editorial fields without reading process state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FixedEditorial<'a> {
    pub content_revision: &'a str,
    pub published_at: Option<&'a str>,
    pub version: &'a str,
}

/// identify complete no-I/O snapshot families.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FixedSnapshotRoute {
    Editorial,
    NotFound,
    Tickets,
}

/// retain validated canonical bytes with their fixed route family.
#[derive(Debug, PartialEq)]
pub struct FixedRouteSnapshot {
    route: FixedSnapshotRoute,
    validated_snapshot: OwnedValidatedSnapshot,
}

impl FixedRouteSnapshot {
    /// return the fixed route family represented by these bytes.
    pub const fn route(&self) -> FixedSnapshotRoute {
        self.route
    }

    /// borrow the complete validated snapshot JSON object.
    pub fn snapshot_json(&self) -> &[u8] {
        self.validated_snapshot.json()
    }

    /// transfer the complete validated snapshot JSON object to its caller.
    pub fn into_snapshot_json(self) -> Vec<u8> {
        self.validated_snapshot.into_json()
    }

    /// transfer the inseparable validation proof and snapshot bytes.
    pub fn into_validated_snapshot(self) -> OwnedValidatedSnapshot {
        self.validated_snapshot
    }
}

/// fail closed before unsupported policy or invalid bytes reach a renderer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FixedRouteSnapshotError {
    ClockOutOfRange,
    GeneratedSnapshotInvalid,
    InputTooLarge,
    InvalidRoutePolicy,
    MissingEditorial,
    UnexpectedEditorial,
    UnsupportedHost,
    UnsupportedRoute,
    UnsupportedSources,
}

/// produce one fully validated no-I/O public snapshot from canonical route policy.
pub fn produce_fixed_route_snapshot(
    route: &RouteDefinition,
    host: HostProfile,
    fixed_clock_millis: i64,
    editorial: Option<FixedEditorial<'_>>,
) -> Result<FixedRouteSnapshot, FixedRouteSnapshotError> {
    let (fixed_route, metadata) = fixed_route_profile(route)?;
    // the status host redirects every concrete non-root route before loading
    if fixed_route != FixedSnapshotRoute::NotFound && host != HostProfile::FerryFyi {
        return Err(FixedRouteSnapshotError::UnsupportedHost);
    }
    let editorial = match (fixed_route, editorial) {
        (FixedSnapshotRoute::NotFound, None) => None,
        (FixedSnapshotRoute::NotFound, Some(_)) => {
            return Err(FixedRouteSnapshotError::UnexpectedEditorial);
        }
        (FixedSnapshotRoute::Editorial | FixedSnapshotRoute::Tickets, Some(editorial)) => {
            Some(editorial)
        }
        (FixedSnapshotRoute::Editorial | FixedSnapshotRoute::Tickets, None) => {
            return Err(FixedRouteSnapshotError::MissingEditorial);
        }
    };
    let rendered_at =
        ecmascript_iso(fixed_clock_millis).ok_or(FixedRouteSnapshotError::ClockOutOfRange)?;
    let capacity = snapshot_capacity(editorial)?;
    let mut output = Vec::with_capacity(capacity);
    push_snapshot_prefix(&mut output, host, metadata, &rendered_at);
    match fixed_route {
        FixedSnapshotRoute::NotFound => output.extend_from_slice(
            br#""unknown-public-path","routeParams":{},"sources":{},"version":6}"#,
        ),
        FixedSnapshotRoute::Editorial => {
            let editorial = editorial.ok_or(FixedRouteSnapshotError::MissingEditorial)?;
            push_editorial_sources_open(&mut output, route.id, &rendered_at, editorial);
            output.extend_from_slice(br#"},"version":6}"#);
        }
        FixedSnapshotRoute::Tickets => {
            let editorial = editorial.ok_or(FixedRouteSnapshotError::MissingEditorial)?;
            push_editorial_sources_open(&mut output, route.id, &rendered_at, editorial);
            output.extend_from_slice(br#","ticketGuidance":{"outcome":"value","observedAt":"#);
            push_json_string(&mut output, &rendered_at);
            output.extend_from_slice(br#","sourceUpdatedAt":null,"value":{"capabilities":{"barcodeScanner":"available","savedTickets":"after-hydration","ticketLookup":"after-hydration"},"guidance":{"body":"Sign in after the page loads to look up and save eligible tickets.","title":"Ferry tickets"}}}},"version":6}"#);
        }
    }
    // rescan the produced bytes through the existing complete snapshot boundary
    let validated_snapshot = OwnedValidatedSnapshot::from_json(output)
        .map_err(|_| FixedRouteSnapshotError::GeneratedSnapshotInvalid)?;
    Ok(FixedRouteSnapshot {
        route: fixed_route,
        validated_snapshot,
    })
}

/// select exact generated policy for one supported no-I/O route.
fn fixed_route_profile(
    route: &RouteDefinition,
) -> Result<(FixedSnapshotRoute, FixedMetadata), FixedRouteSnapshotError> {
    let fixed_route = match route.id {
        "unknown-public-path" => {
            // the request-neutral wildcard owns no public source groups
            if !route.required_sources.is_empty() {
                return Err(FixedRouteSnapshotError::UnsupportedSources);
            }
            FixedSnapshotRoute::NotFound
        }
        "tickets" => {
            const SOURCES: &[PublicSsrSourceKey] = &[
                PublicSsrSourceKey::Editorial,
                PublicSsrSourceKey::TicketGuidance,
            ];
            // source order is part of the canonical JSON insertion order
            if route.required_sources != SOURCES {
                return Err(FixedRouteSnapshotError::UnsupportedSources);
            }
            FixedSnapshotRoute::Tickets
        }
        "about" | "data-sources" | "forecasting" | "install" | "privacy" | "support"
        | "supporter" | "terms" => {
            const SOURCES: &[PublicSsrSourceKey] = &[PublicSsrSourceKey::Editorial];
            // editorial-only routes reject any added operational source
            if route.required_sources != SOURCES {
                return Err(FixedRouteSnapshotError::UnsupportedSources);
            }
            FixedSnapshotRoute::Editorial
        }
        _ => return Err(FixedRouteSnapshotError::UnsupportedRoute),
    };
    let metadata = route
        .ferry_metadata
        .ok_or(FixedRouteSnapshotError::InvalidRoutePolicy)?;
    let valid_policy = match fixed_route {
        FixedSnapshotRoute::NotFound => {
            route.kind == RouteKind::NotFound
                && route.indexability_policy == IndexabilityPolicy::Noindex
                && route.path == "*"
                && metadata.canonical_path == "/404"
                && !metadata.indexable
                && route.status_metadata == Some(metadata)
        }
        FixedSnapshotRoute::Editorial | FixedSnapshotRoute::Tickets => {
            route.kind == RouteKind::Static
                && route.indexability_policy == IndexabilityPolicy::Seo
                && route.path == metadata.canonical_path
                && metadata.indexable
                && route.status_metadata.is_none()
        }
    };
    // reject counterfeit route definitions even when their id and sources match
    if !valid_policy
        || !route.allowed_query.is_empty()
        || route.redirect_to.is_some()
        || route.view.is_some()
    {
        return Err(FixedRouteSnapshotError::InvalidRoutePolicy);
    }
    Ok((fixed_route, metadata))
}

/// append one shared editorial source and leave its sources object open.
fn push_editorial_sources_open(
    output: &mut Vec<u8>,
    route_id: &str,
    rendered_at: &str,
    editorial: FixedEditorial<'_>,
) {
    push_json_string(output, route_id);
    output.extend_from_slice(
        br#","routeParams":{},"sources":{"editorial":{"outcome":"value","observedAt":"#,
    );
    push_json_string(output, rendered_at);
    output.extend_from_slice(br#","sourceUpdatedAt":null,"value":{"contentRevision":"#);
    push_json_string(output, editorial.content_revision);
    output.extend_from_slice(br#","release":{"publishedAt":"#);
    match editorial.published_at {
        Some(published_at) => push_json_string(output, published_at),
        None => output.extend_from_slice(b"null"),
    }
    output.extend_from_slice(br#","version":"#);
    push_json_string(output, editorial.version);
    output.extend_from_slice(br#"}}}"#);
}

/// reserve a bounded buffer before copying release-owned strings.
fn snapshot_capacity(
    editorial: Option<FixedEditorial<'_>>,
) -> Result<usize, FixedRouteSnapshotError> {
    let mut capacity = 2_048usize;
    // ticket snapshots add only three caller-owned JSON strings
    if let Some(editorial) = editorial {
        // count each present release-owned string
        for value in [
            Some(editorial.content_revision),
            editorial.published_at,
            Some(editorial.version),
        ]
        .into_iter()
        .flatten()
        {
            capacity = capacity
                .checked_add(json_string_length(value)?)
                .ok_or(FixedRouteSnapshotError::InputTooLarge)?;
        }
    }
    // the renderer contract owns the maximum accepted snapshot frame
    if capacity > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(FixedRouteSnapshotError::InputTooLarge);
    }
    Ok(capacity)
}

/// count one JSON string using the same escaping emitted below.
fn json_string_length(value: &str) -> Result<usize, FixedRouteSnapshotError> {
    value.bytes().try_fold(2usize, |count, byte| {
        let width = match byte {
            b'"' | b'\\' | b'\x08' | b'\x0c' | b'\n' | b'\r' | b'\t' => 2,
            0..=31 => 6,
            _ => 1,
        };
        count
            .checked_add(width)
            .ok_or(FixedRouteSnapshotError::InputTooLarge)
    })
}

/// append the shared canonical snapshot fields in TypeScript insertion order.
fn push_snapshot_prefix(
    output: &mut Vec<u8>,
    host: HostProfile,
    metadata: FixedMetadata,
    rendered_at: &str,
) {
    let host = match host {
        HostProfile::FerryFyi => "ferry.fyi",
        HostProfile::HowManyBoatsToday => "howmanyboats.today",
    };
    let (indexability, robots) = match metadata.indexable {
        true => ("indexable", "index,follow"),
        false => ("noindex", "noindex,follow"),
    };
    output.extend_from_slice(br#"{"canonicalHost":"#);
    push_json_string(output, host);
    output.extend_from_slice(br#","canonicalPath":"#);
    push_json_string(output, metadata.canonical_path);
    output.extend_from_slice(br#","hostProfile":"#);
    push_json_string(output, host);
    output.extend_from_slice(br#","indexability":"#);
    push_json_string(output, indexability);
    output.extend_from_slice(br#","metadata":{"canonicalPath":"#);
    push_json_string(output, metadata.canonical_path);
    output.extend_from_slice(br#","description":"#);
    push_json_string(output, metadata.description);
    output.extend_from_slice(br#","robots":"#);
    push_json_string(output, robots);
    output.extend_from_slice(br#","title":"#);
    push_json_string(output, metadata.title);
    output.extend_from_slice(br#"},"normalizedUrl":{"path":"#);
    push_json_string(output, metadata.canonical_path);
    output.extend_from_slice(br#","query":{}},"renderedAt":"#);
    push_json_string(output, rendered_at);
    output.extend_from_slice(br#","routeId":"#);
}
