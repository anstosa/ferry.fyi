//! Assemble the already-held public sources for one admitted camera route.

use super::{
    document_admission::PublicDocumentPlan,
    protocol::SSR_RENDERER_MAX_FRAME_BYTES,
    route_match::{PublicSsrSourceKey, RouteView},
    snapshot_camera_frames_source::{
        CameraFramesSourceError, ProjectedCameraFramesSource, push_camera_frames_source,
    },
    snapshot_home::{HomeNotices, HomeSelectedAd, push_notice_source},
    snapshot_scalars::{ecmascript_iso, push_json_string},
    snapshot_terminal_projection::{
        ProjectedTerminal, TerminalProjectionError, push_projected_terminal,
    },
};
use std::convert::Infallible;

const CAMERA_SOURCES: &[PublicSsrSourceKey] = &[
    PublicSsrSourceKey::Ad,
    PublicSsrSourceKey::Route,
    PublicSsrSourceKey::CameraFrames,
    PublicSsrSourceKey::Notices,
];

/// Every already-held input needed by the side-effect-free camera source builder.
#[derive(Clone, Copy, Debug)]
pub struct CameraRouteSourcesInput<'a> {
    pub ad: HomeSelectedAd<'a>,
    pub camera_frames: &'a ProjectedCameraFramesSource,
    pub mate: &'a ProjectedTerminal<'a>,
    pub notices: HomeNotices<'a>,
    pub observed_at_millis: i64,
    pub plan: &'a PublicDocumentPlan,
    pub terminal: &'a ProjectedTerminal<'a>,
}

/// Retain only the complete admitted source-set bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraRouteSources {
    json: Vec<u8>,
}

impl CameraRouteSources {
    /// Borrow the exact source object for enclosing snapshot assembly.
    pub fn json(&self) -> &[u8] {
        &self.json
    }

    /// Release the exact source object after its enclosing snapshot takes custody.
    pub fn into_json(self) -> Vec<u8> {
        self.json
    }
}

/// Fail closed on identity, canonical source, scalar or size drift.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CameraRouteSourcesError {
    InvalidAdBinding,
    InvalidCameraFrames(CameraFramesSourceError),
    InvalidIdentity,
    InvalidObservedAt,
    InvalidTerminal(TerminalProjectionError<Infallible>),
    TooLarge,
}

impl From<CameraFramesSourceError> for CameraRouteSourcesError {
    /// Preserve the accepted camera source's typed rejection.
    fn from(value: CameraFramesSourceError) -> Self {
        Self::InvalidCameraFrames(value)
    }
}

impl From<TerminalProjectionError<Infallible>> for CameraRouteSourcesError {
    /// Preserve the accepted terminal serializer's typed rejection.
    fn from(value: TerminalProjectionError<Infallible>) -> Self {
        Self::InvalidTerminal(value)
    }
}

/// Build route, ad, camera and notice sources in the live loader's insertion order.
pub fn project_camera_route_sources(
    input: CameraRouteSourcesInput<'_>,
) -> Result<CameraRouteSources, CameraRouteSourcesError> {
    let observed_at = ecmascript_iso(input.observed_at_millis)
        .ok_or(CameraRouteSourcesError::InvalidObservedAt)?;
    validate_identity(&input, &observed_at)?;
    let mut json = Vec::with_capacity(4096);
    push_route_source(&mut json, &observed_at, input.mate, input.terminal)?;
    push_ad_source(&mut json, &observed_at, input.ad);
    json.extend_from_slice(br#","cameraFrames":"#);
    push_camera_frames_source(&mut json, input.camera_frames)?;
    json.extend_from_slice(br#","notices":{"outcome":"#);
    push_notice_source(&mut json, &observed_at, input.notices);
    json.push(b'}');
    // one source subset cannot already exceed the complete renderer frame limit
    if json.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(CameraRouteSourcesError::TooLarge);
    }
    Ok(CameraRouteSources { json })
}

/// Validate the admitted route, canonical direction, ad binding and shared clock.
fn validate_identity(
    input: &CameraRouteSourcesInput<'_>,
    observed_at: &str,
) -> Result<(), CameraRouteSourcesError> {
    let matched = &input.plan.matched;
    let expected_mate_parameter = match matched.route.id {
        "terminal-cameras" => false,
        "mate-cameras" => true,
        _ => return Err(CameraRouteSourcesError::InvalidIdentity),
    };
    // camera sources require the exact generated dynamic manifest entry and parameter family
    if matched.route.view != Some(RouteView::Cameras)
        || matched.route.required_sources != CAMERA_SOURCES
        || matched.params.terminal_slug.is_none()
        || matched.params.mate_slug.is_some() != expected_mate_parameter
        || !input
            .terminal
            .mates
            .iter()
            .any(|identity| identity.id == input.mate.identity.id)
    {
        return Err(CameraRouteSourcesError::InvalidIdentity);
    }
    let Some(binding) = input.plan.ad_placement_binding.as_ref() else {
        return Err(CameraRouteSourcesError::InvalidAdBinding);
    };
    // the ad source must remain attached to the exact canonical route direction
    if binding.route_identity.arrival_terminal_id.as_deref() != Some(input.mate.identity.id)
        || binding.route_identity.canonical_path != matched.canonical_path
        || binding.route_identity.departure_terminal_id.as_deref()
            != Some(input.terminal.identity.id)
        || binding.route_identity.route_id != matched.route.id
        || input.ad.placement_key != binding.placement_key
        || input
            .ad
            .creative
            .is_some_and(|creative| creative.placement_key != binding.placement_key)
    {
        return Err(CameraRouteSourcesError::InvalidAdBinding);
    }
    // every source in one loader result observes the same fixed request clock
    if input.camera_frames.observed_at() != observed_at {
        return Err(CameraRouteSourcesError::InvalidIdentity);
    }
    Ok(())
}

/// Append the selected terminal pair as one fresh route source.
pub(super) fn push_route_source(
    output: &mut Vec<u8>,
    observed_at: &str,
    mate: &ProjectedTerminal<'_>,
    terminal: &ProjectedTerminal<'_>,
) -> Result<(), CameraRouteSourcesError> {
    output.extend_from_slice(br#"{"route":{"outcome":"value","observedAt":"#);
    push_json_string(output, observed_at);
    output.extend_from_slice(br#","sourceUpdatedAt":null,"value":{"mate":"#);
    push_projected_terminal(output, mate)?;
    output.extend_from_slice(br#","terminal":"#);
    push_projected_terminal(output, terminal)?;
    output.extend_from_slice(br#"}},"ad":{"outcome":"value","observedAt":"#);
    Ok(())
}

/// Append only anonymous creative content for the canonical placement.
pub(super) fn push_ad_source(output: &mut Vec<u8>, observed_at: &str, ad: HomeSelectedAd<'_>) {
    push_json_string(output, observed_at);
    output.extend_from_slice(br#","sourceUpdatedAt":null,"value":{"creative":"#);
    match ad.creative {
        Some(creative) => {
            output.extend_from_slice(br#"{"advertiserName":"#);
            push_json_string(output, &creative.advertiser_name);
            output.extend_from_slice(br#","body":"#);
            push_json_string(output, &creative.body);
            output.extend_from_slice(br#","campaignId":"#);
            push_json_string(output, &creative.campaign_id);
            output.extend_from_slice(br#","headline":"#);
            push_json_string(output, &creative.headline);
            output.extend_from_slice(br#","placementKey":"#);
            push_json_string(output, &creative.placement_key);
            output.extend_from_slice(br#","targetUrl":"#);
            push_json_string(output, &creative.target_url);
            output.push(b'}');
        }
        None => output.extend_from_slice(b"null"),
    }
    output.extend_from_slice(br#","placementKey":"#);
    push_json_string(output, ad.placement_key);
    output.extend_from_slice(b"}}");
}
