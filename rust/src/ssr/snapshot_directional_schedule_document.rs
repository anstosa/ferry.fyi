//! Produce complete validated directional schedule snapshots from held sources.

use super::{
    admission::{AdmissionError, validate_snapshot_for_match},
    document_cache::HostProfile,
    document_render::LoadedPublicSnapshot,
    protocol::SSR_RENDERER_MAX_FRAME_BYTES,
    query_policy::PublicQueryName,
    route_match::{PublicRouteMatch, RouteView},
    snapshot_directional_schedule_sources::{
        DirectionalScheduleSourcesError, DirectionalScheduleSourcesInput,
        project_directional_schedule_sources,
    },
    snapshot_json::{OwnedValidatedSnapshot, PUBLIC_SSR_SNAPSHOT_VERSION, SnapshotJsonError},
    snapshot_scalars::{ecmascript_iso, push_json_string},
    snapshot_today_document::TodayDocumentError,
};

/// Keep validated bytes attached to the exact admitted schedule match.
#[derive(Debug, PartialEq)]
pub struct DirectionalScheduleDocument {
    matched: PublicRouteMatch,
    snapshot: OwnedValidatedSnapshot,
}

impl DirectionalScheduleDocument {
    /// Borrow the exact validated snapshot bytes.
    pub fn json(&self) -> &[u8] {
        self.snapshot.json()
    }

    /// Transfer the validated allocation into the unmounted loader seam.
    pub fn into_loaded_snapshot(self) -> LoadedPublicSnapshot {
        LoadedPublicSnapshot::from_validated(self.matched, self.snapshot)
    }
}

/// Fail closed on held identity, metadata, scalar or snapshot drift.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectionalScheduleDocumentError {
    Admission(AdmissionError),
    InvalidIdentity,
    InvalidObservedAt,
    InvalidSnapshot(SnapshotJsonError),
    Sources(DirectionalScheduleSourcesError),
    TooLarge,
}

impl From<DirectionalScheduleSourcesError> for DirectionalScheduleDocumentError {
    /// Preserve the exact held-source rejection.
    fn from(value: DirectionalScheduleSourcesError) -> Self {
        Self::Sources(value)
    }
}

/// Build and validate one complete directional schedule snapshot without I/O.
///
/// The caller supplies a plan replayed from the normalized canonical load URL.
/// A later loader binds both returned schedule dates to retained requests.
pub fn produce_directional_schedule_document(
    input: DirectionalScheduleSourcesInput<'_>,
    source_offset_minutes: impl FnMut(i64) -> Result<i32, TodayDocumentError>,
) -> Result<DirectionalScheduleDocument, DirectionalScheduleDocumentError> {
    let observed_at = ecmascript_iso(input.observed_at_millis)
        .ok_or(DirectionalScheduleDocumentError::InvalidObservedAt)?;
    let metadata = schedule_metadata(&input)?;
    let matched = input.plan.matched.clone();
    let sources = project_directional_schedule_sources(input, source_offset_minutes)?;
    let date = matched.query.value(PublicQueryName::Date);
    let indexable = date.is_none();
    let mut output = Vec::with_capacity(16_384);
    output.extend_from_slice(br#"{"canonicalHost":"ferry.fyi","canonicalPath":"#);
    push_json_string(&mut output, &metadata.canonical_path);
    output.extend_from_slice(br#","hostProfile":"ferry.fyi","indexability":"#);
    // explicit schedule dates are temporary planning views and remain noindex
    push_json_string(&mut output, if indexable { "indexable" } else { "noindex" });
    output.extend_from_slice(br#","metadata":{"canonicalPath":"#);
    push_json_string(&mut output, &metadata.canonical_path);
    output.extend_from_slice(br#","description":"#);
    push_json_string(&mut output, &metadata.description);
    output.extend_from_slice(br#","robots":"#);
    // metadata robots must agree with the top-level route policy
    push_json_string(
        &mut output,
        if indexable {
            "index,follow"
        } else {
            "noindex,follow"
        },
    );
    output.extend_from_slice(br#","title":"#);
    push_json_string(&mut output, &metadata.title);
    output.extend_from_slice(br#"},"normalizedUrl":{"path":"#);
    push_json_string(&mut output, &metadata.canonical_path);
    output.extend_from_slice(br#","query":{"#);
    // date is the only normalized public query admitted by schedule routes
    if let Some(value) = date {
        output.extend_from_slice(br#""date":"#);
        push_json_string(&mut output, value);
    }
    output.extend_from_slice(br#"}},"renderedAt":"#);
    push_json_string(&mut output, &observed_at);
    output.extend_from_slice(br#","routeId":"#);
    push_json_string(&mut output, matched.route.id);
    output.extend_from_slice(br#","routeParams":{"terminalSlug":"#);
    let terminal_slug = matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(DirectionalScheduleDocumentError::InvalidIdentity)?;
    push_json_string(&mut output, terminal_slug);
    // multi-mate routes retain their second canonical parameter after terminalSlug
    if let Some(mate_slug) = matched.params.mate_slug.as_deref() {
        output.extend_from_slice(br#","mateSlug":"#);
        push_json_string(&mut output, mate_slug);
    }
    output.extend_from_slice(br#"},"sources":"#);
    output.extend_from_slice(sources.json());
    output.extend_from_slice(br#","version":"#);
    output.extend_from_slice(PUBLIC_SSR_SNAPSHOT_VERSION.to_string().as_bytes());
    output.push(b'}');
    // a complete snapshot must remain inside the established renderer frame
    if output.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(DirectionalScheduleDocumentError::TooLarge);
    }
    let snapshot = OwnedValidatedSnapshot::from_json(output)
        .map_err(DirectionalScheduleDocumentError::InvalidSnapshot)?;
    validate_snapshot_for_match(HostProfile::FerryFyi, &matched, snapshot.identity())
        .map_err(DirectionalScheduleDocumentError::Admission)?;
    Ok(DirectionalScheduleDocument { matched, snapshot })
}

/// Exact dynamic schedule metadata derived from the selected terminal pair.
struct DirectionalScheduleMetadata {
    canonical_path: String,
    description: String,
    title: String,
}

/// Bind dynamic SEO to the same exact terminal pair and admitted query.
fn schedule_metadata(
    input: &DirectionalScheduleSourcesInput<'_>,
) -> Result<DirectionalScheduleMetadata, DirectionalScheduleDocumentError> {
    let matched = &input.plan.matched;
    // source projection owns deeper route replay while this boundary owns document fields
    if input.plan.host != HostProfile::FerryFyi
        || matched.route.view != Some(RouteView::Schedule)
        || !matches!(matched.route.id, "terminal-schedule" | "mate-schedule")
        || !matched.query.rejected.is_empty()
        || matched.params.terminal_id.is_some()
        || matched.params.vessel_id.is_some()
    {
        return Err(DirectionalScheduleDocumentError::InvalidIdentity);
    }
    let route_name = format!(
        "{} to {}",
        input.terminal.identity.name, input.mate.identity.name
    );
    Ok(DirectionalScheduleMetadata {
        canonical_path: matched.canonical_path.clone(),
        description: format!(
            "{route_name} ferry schedule, departures, WSF wait reports, capacity forecasts, cameras and alerts. Source times vary; no boarding guarantee."
        ),
        title: format!("{route_name} Ferry Wait Times & Schedule - Ferry FYI"),
    })
}
