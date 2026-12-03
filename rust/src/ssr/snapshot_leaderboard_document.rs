//! Produce complete validated leaderboard snapshots from already-held typed sources.

use super::{
    admission::{AdmissionError, validate_snapshot_for_match},
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_render::LoadedPublicSnapshot,
    protocol::SSR_RENDERER_MAX_FRAME_BYTES,
    route_match::{FixedMetadata, PublicRouteMatch, ROUTES},
    snapshot_json::{OwnedValidatedSnapshot, PUBLIC_SSR_SNAPSHOT_VERSION, SnapshotJsonError},
    snapshot_leaderboard_sources::{
        HeldLeaderboardSources, LeaderboardEntityKind, LeaderboardSourcesError,
        LeaderboardSourcesInput, project_leaderboard_sources,
    },
    snapshot_scalars::{ecmascript_iso, push_json_string},
};

/// Complete pure input from one admitted plan and its settled source branch.
#[derive(Clone, Copy, Debug)]
pub struct LeaderboardDocumentInput<'a> {
    pub held: HeldLeaderboardSources<'a>,
    pub plan: &'a PublicDocumentPlan,
    pub rendered_at_millis: i64,
}

/// Keep validated bytes attached to the exact admitted leaderboard match.
#[derive(Debug, PartialEq)]
pub struct LeaderboardDocument {
    matched: PublicRouteMatch,
    snapshot: OwnedValidatedSnapshot,
}

impl LeaderboardDocument {
    /// Borrow the complete exact snapshot bytes.
    pub fn json(&self) -> &[u8] {
        self.snapshot.json()
    }

    /// Transfer the already-validated snapshot into the unmounted loader seam.
    pub fn into_loaded_snapshot(self) -> LoadedPublicSnapshot {
        LoadedPublicSnapshot::from_validated(self.matched, self.snapshot)
    }
}

/// Fail closed on plan, source, metadata, schema or route-admission drift.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LeaderboardDocumentError {
    Admission(AdmissionError),
    InvalidIdentity,
    InvalidObservedAt,
    InvalidSnapshot(SnapshotJsonError),
    Sources(LeaderboardSourcesError),
    TooLarge,
}

impl From<LeaderboardSourcesError> for LeaderboardDocumentError {
    /// Preserve the exact held-source rejection.
    fn from(value: LeaderboardSourcesError) -> Self {
        Self::Sources(value)
    }
}

/// Build and validate one complete leaderboard snapshot without effects.
pub fn produce_leaderboard_document(
    input: LeaderboardDocumentInput<'_>,
) -> Result<LeaderboardDocument, LeaderboardDocumentError> {
    // leaderboard documents are public only on the canonical Ferry FYI host
    if input.plan.host != HostProfile::FerryFyi || input.plan.ad_placement_binding.is_some() {
        return Err(LeaderboardDocumentError::InvalidIdentity);
    }
    let observed_at = ecmascript_iso(input.rendered_at_millis)
        .ok_or(LeaderboardDocumentError::InvalidObservedAt)?;
    // source projection first replays canonical routing and binds detail identity
    let sources = project_leaderboard_sources(LeaderboardSourcesInput {
        held: input.held,
        matched: &input.plan.matched,
        observed_at_millis: input.rendered_at_millis,
    })?;
    let metadata = metadata_for(input.plan, input.held)?;
    let enabled = !matches!(input.held, HeldLeaderboardSources::Disabled);
    let indexable = enabled && sources.leaderboard_indexing_enabled();
    let mut output = Vec::with_capacity(8_192);
    output.extend_from_slice(br#"{"canonicalHost":"ferry.fyi","canonicalPath":"#);
    push_json_string(&mut output, &metadata.canonical_path);
    output.extend_from_slice(br#","hostProfile":"ferry.fyi","indexability":"#);
    // public content consent only matters while the feature is enabled
    push_json_string(&mut output, if indexable { "indexable" } else { "noindex" });
    output.extend_from_slice(br#","metadata":{"canonicalPath":"#);
    push_json_string(&mut output, &metadata.canonical_path);
    output.extend_from_slice(br#","description":"#);
    push_json_string(&mut output, &metadata.description);
    output.extend_from_slice(br#","robots":"#);
    // robots must agree with the top-level indexability outcome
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
    output.extend_from_slice(br#","query":{}},"renderedAt":"#);
    push_json_string(&mut output, &observed_at);
    output.extend_from_slice(br#","routeId":"#);
    push_json_string(&mut output, input.plan.matched.route.id);
    output.extend_from_slice(br#","routeParams":"#);
    push_route_params(&mut output, &input.plan.matched)?;
    output.extend_from_slice(br#","sources":"#);
    output.extend_from_slice(sources.json());
    output.extend_from_slice(br#","version":"#);
    output.extend_from_slice(PUBLIC_SSR_SNAPSHOT_VERSION.to_string().as_bytes());
    output.push(b'}');
    // the complete document must fit the existing renderer frame boundary
    if output.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(LeaderboardDocumentError::TooLarge);
    }
    let snapshot = OwnedValidatedSnapshot::from_json(output)
        .map_err(LeaderboardDocumentError::InvalidSnapshot)?;
    validate_snapshot_for_match(input.plan.host, &input.plan.matched, snapshot.identity())
        .map_err(LeaderboardDocumentError::Admission)?;
    Ok(LeaderboardDocument {
        matched: input.plan.matched.clone(),
        snapshot,
    })
}

/// Metadata fields used by the complete snapshot encoder.
struct LeaderboardMetadata {
    canonical_path: String,
    description: String,
    title: String,
}

/// Derive exact fixed, fallback or entity metadata from the same held branch.
fn metadata_for(
    plan: &PublicDocumentPlan,
    held: HeldLeaderboardSources<'_>,
) -> Result<LeaderboardMetadata, LeaderboardDocumentError> {
    // route family selects fixed, generic fallback or held entity metadata
    match plan.matched.route.id {
        "leaderboards" => {
            let fixed = plan
                .matched
                .route
                .ferry_metadata
                .ok_or(LeaderboardDocumentError::InvalidIdentity)?;
            Ok(metadata_from_fixed(fixed))
        }
        "leaderboards-terminal" | "leaderboards-vessel" => match held {
            HeldLeaderboardSources::Disabled => {
                let fallback = default_ferry_metadata()?;
                Ok(LeaderboardMetadata {
                    canonical_path: plan.matched.canonical_path.clone(),
                    description: fallback.description.to_owned(),
                    title: fallback.title.to_owned(),
                })
            }
            HeldLeaderboardSources::Detail { entity, .. } => {
                // source projection already proved route kind and canonical entity id
                let (title, description) = match entity.kind {
                    LeaderboardEntityKind::Terminal => (
                        format!("{} Terminal Leaderboard - Ferry FYI", entity.label),
                        format!(
                            "View public all-time, monthly, and weekly Ferry FYI rankings from eligible foreground check-ins at the {} Washington State Ferries terminal.",
                            entity.label
                        ),
                    ),
                    LeaderboardEntityKind::Vessel => (
                        format!("{} Vessel Leaderboard - Ferry FYI", entity.label),
                        format!(
                            "See the public Ferry FYI information page for WSF vessel {}; vessel check-ins and leaderboard rankings are not currently available.",
                            entity.label
                        ),
                    ),
                };
                Ok(LeaderboardMetadata {
                    canonical_path: plan.matched.canonical_path.clone(),
                    description,
                    title,
                })
            }
            HeldLeaderboardSources::Index { .. } => Err(LeaderboardDocumentError::InvalidIdentity),
        },
        _ => Err(LeaderboardDocumentError::InvalidIdentity),
    }
}

/// Copy one generated fixed profile into the owned document metadata.
fn metadata_from_fixed(fixed: FixedMetadata) -> LeaderboardMetadata {
    LeaderboardMetadata {
        canonical_path: fixed.canonical_path.to_owned(),
        description: fixed.description.to_owned(),
        title: fixed.title.to_owned(),
    }
}

/// Reuse the generated root profile that owns generic Ferry FYI SEO defaults.
fn default_ferry_metadata() -> Result<FixedMetadata, LeaderboardDocumentError> {
    ROUTES
        .iter()
        .find(|route| route.id == "home")
        .and_then(|route| route.ferry_metadata)
        .ok_or(LeaderboardDocumentError::InvalidIdentity)
}

/// Append canonical route params without accepting arbitrary prewrapped JSON.
fn push_route_params(
    output: &mut Vec<u8>,
    matched: &PublicRouteMatch,
) -> Result<(), LeaderboardDocumentError> {
    // each canonical leaderboard route has one closed parameter shape
    match matched.route.id {
        "leaderboards" => output.extend_from_slice(b"{}"),
        "leaderboards-terminal" => {
            let id = matched
                .params
                .terminal_id
                .as_deref()
                .ok_or(LeaderboardDocumentError::InvalidIdentity)?;
            output.extend_from_slice(br#"{"terminalId":"#);
            push_json_string(output, id);
            output.push(b'}');
        }
        "leaderboards-vessel" => {
            let id = matched
                .params
                .vessel_id
                .as_deref()
                .ok_or(LeaderboardDocumentError::InvalidIdentity)?;
            output.extend_from_slice(br#"{"vesselId":"#);
            push_json_string(output, id);
            output.push(b'}');
        }
        _ => return Err(LeaderboardDocumentError::InvalidIdentity),
    }
    Ok(())
}
