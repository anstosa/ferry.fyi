//! Produce one complete validated camera-route snapshot from already-held typed sources.

use super::{
    admission::{AdmissionError, validate_snapshot_for_match},
    document_cache::HostProfile,
    document_render::LoadedPublicSnapshot,
    protocol::SSR_RENDERER_MAX_FRAME_BYTES,
    route_match::PublicRouteMatch,
    snapshot_camera_route_sources::{
        CameraRouteSourcesError, CameraRouteSourcesInput, project_camera_route_sources,
    },
    snapshot_json::{OwnedValidatedSnapshot, PUBLIC_SSR_SNAPSHOT_VERSION, SnapshotJsonError},
    snapshot_scalars::{ecmascript_iso, push_json_string},
};

/// Keep validated whole-snapshot bytes attached to the exact admitted match.
#[derive(Debug, PartialEq)]
pub struct CameraRouteSnapshot {
    matched: PublicRouteMatch,
    snapshot: OwnedValidatedSnapshot,
}

impl CameraRouteSnapshot {
    /// Borrow the exact validated snapshot bytes.
    pub fn json(&self) -> &[u8] {
        self.snapshot.json()
    }

    /// Transfer the already-validated snapshot into the unmounted loader seam.
    pub fn into_loaded_snapshot(self) -> LoadedPublicSnapshot {
        LoadedPublicSnapshot::from_validated(self.matched, self.snapshot)
    }
}

/// Fail closed on source, SEO identity, snapshot schema or route admission drift.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CameraRouteSnapshotError {
    Admission(AdmissionError),
    InvalidIdentity,
    InvalidObservedAt,
    InvalidSnapshot(SnapshotJsonError),
    Sources(CameraRouteSourcesError),
    TooLarge,
}

impl From<CameraRouteSourcesError> for CameraRouteSnapshotError {
    /// Preserve the typed source-set rejection.
    fn from(value: CameraRouteSourcesError) -> Self {
        Self::Sources(value)
    }
}

/// Build and validate the exact complete camera snapshot without performing I/O.
pub fn produce_camera_route_snapshot(
    input: CameraRouteSourcesInput<'_>,
) -> Result<CameraRouteSnapshot, CameraRouteSnapshotError> {
    let observed_at = ecmascript_iso(input.observed_at_millis)
        .ok_or(CameraRouteSnapshotError::InvalidObservedAt)?;
    let seo = camera_seo(&input)?;
    let sources = project_camera_route_sources(input)?;
    let canonical_host = match input.plan.host {
        HostProfile::FerryFyi => "ferry.fyi",
        HostProfile::HowManyBoatsToday => "howmanyboats.today",
    };
    let mut output = Vec::with_capacity(8_192);
    output.extend_from_slice(br#"{"canonicalHost":"#);
    push_json_string(&mut output, canonical_host);
    output.extend_from_slice(br#","canonicalPath":"#);
    push_json_string(&mut output, &seo.canonical_path);
    output.extend_from_slice(br#","hostProfile":"#);
    push_json_string(&mut output, canonical_host);
    output.extend_from_slice(br#","indexability":"indexable","metadata":{"canonicalPath":"#);
    push_json_string(&mut output, &seo.canonical_path);
    output.extend_from_slice(br#","description":"#);
    push_json_string(&mut output, &seo.description);
    output.extend_from_slice(br#","robots":"index,follow","title":"#);
    push_json_string(&mut output, &seo.title);
    output.extend_from_slice(br#"},"normalizedUrl":{"path":"#);
    push_json_string(&mut output, &seo.canonical_path);
    output.extend_from_slice(br#","query":{}},"renderedAt":"#);
    push_json_string(&mut output, &observed_at);
    output.extend_from_slice(br#","routeId":"#);
    push_json_string(&mut output, input.plan.matched.route.id);
    output.extend_from_slice(br#","routeParams":{"terminalSlug":"#);
    let terminal_slug = input
        .plan
        .matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(CameraRouteSnapshotError::InvalidIdentity)?;
    push_json_string(&mut output, terminal_slug);
    // explicit mate routes retain the second canonical route parameter
    if let Some(mate_slug) = input.plan.matched.params.mate_slug.as_deref() {
        output.extend_from_slice(br#","mateSlug":"#);
        push_json_string(&mut output, mate_slug);
    }
    output.extend_from_slice(br#"},"sources":"#);
    output.extend_from_slice(sources.json());
    output.extend_from_slice(br#","version":"#);
    output.extend_from_slice(PUBLIC_SSR_SNAPSHOT_VERSION.to_string().as_bytes());
    output.push(b'}');
    // a complete snapshot must remain within the existing renderer frame bound
    if output.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(CameraRouteSnapshotError::TooLarge);
    }
    let snapshot = OwnedValidatedSnapshot::from_json(output)
        .map_err(CameraRouteSnapshotError::InvalidSnapshot)?;
    validate_snapshot_for_match(input.plan.host, &input.plan.matched, snapshot.identity())
        .map_err(CameraRouteSnapshotError::Admission)?;
    Ok(CameraRouteSnapshot {
        matched: input.plan.matched.clone(),
        snapshot,
    })
}

/// Exact dynamic metadata fields owned by the current camera-route SEO branch.
struct CameraSeo {
    canonical_path: String,
    description: String,
    title: String,
}

/// Derive camera SEO from the same selected terminal pair and admitted params.
fn camera_seo(input: &CameraRouteSourcesInput<'_>) -> Result<CameraSeo, CameraRouteSnapshotError> {
    let matched = &input.plan.matched;
    // camera routes have no public query and no non-terminal route parameters
    if !matched.query.query_key().0.is_empty()
        || matched.params.terminal_id.is_some()
        || matched.params.vessel_id.is_some()
    {
        return Err(CameraRouteSnapshotError::InvalidIdentity);
    }
    let terminal_slug = matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(CameraRouteSnapshotError::InvalidIdentity)?;
    let mate_segment = match matched.route.id {
        "terminal-cameras"
            if input.terminal.mates.len() == 1 && matched.params.mate_slug.is_none() =>
        {
            String::new()
        }
        "mate-cameras" if input.terminal.mates.len() > 1 => {
            let Some(mate_slug) = matched.params.mate_slug.as_deref() else {
                return Err(CameraRouteSnapshotError::InvalidIdentity);
            };
            format!("/{mate_slug}")
        }
        _ => return Err(CameraRouteSnapshotError::InvalidIdentity),
    };
    let canonical_path = format!("/{terminal_slug}{mate_segment}/cameras");
    // the dynamic SEO owner must not change the already-admitted canonical route
    if canonical_path != matched.canonical_path || canonical_path != matched.route_path {
        return Err(CameraRouteSnapshotError::InvalidIdentity);
    }
    let route_name = format!(
        "{} to {}",
        input.terminal.identity.name, input.mate.identity.name
    );
    Ok(CameraSeo {
        canonical_path,
        description: format!(
            "View {} ferry terminal cameras before trips to {}. Images may show vehicle lines; check freshness because they do not measure wait times.",
            input.terminal.identity.name, input.mate.identity.name
        ),
        title: format!("{route_name} Ferry Traffic Cameras - Ferry FYI"),
    })
}
