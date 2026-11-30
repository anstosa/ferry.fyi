//! public camera-frame request, selection, and freshness decisions

extern crate alloc;

use alloc::{string::String, vec::Vec};

use crate::contract::{
    CameraFrameStatusEnvelope, CameraFrameStatusResponse, HttpMethod, WsfStatus,
};

/// parse the controller's comma-separated camera id query without deduplication
pub fn parse_camera_ids(value: Option<&str>) -> Vec<String> {
    let Some(value) = value else {
        return Vec::new();
    };
    value
        .split(',')
        .map(str::trim)
        .filter(|camera_id| !camera_id.is_empty())
        .map(String::from)
        .collect()
}

/// preserve requested order and duplicates while dropping unknown model indexes
pub fn select_known_camera_ids(requested: &[String], known: &[&str]) -> Vec<String> {
    requested
        .iter()
        .filter(|camera_id| known.contains(&camera_id.as_str()))
        .cloned()
        .collect()
}

/// injected camera-frame tracker result
#[derive(Clone, Debug, PartialEq)]
pub enum CameraFrameReadOutcome {
    Completed(CameraFrameStatusResponse),
    Failed,
}

/// compute the public envelope and its ECMAScript numeric minimum timestamp
pub fn assemble_public_camera_frames(
    frames: CameraFrameStatusResponse,
) -> CameraFrameStatusEnvelope {
    let mut source_updated_at: Option<f64> = None;
    // retain every typed numeric timestamp and apply ECMAScript Math.min semantics
    for frame in frames.values() {
        if let Some(frame_updated_at) = frame.frame_updated_at {
            source_updated_at = Some(match source_updated_at {
                Some(current) => javascript_min(current, frame_updated_at),
                None => frame_updated_at,
            });
        }
    }
    CameraFrameStatusEnvelope {
        frames,
        source_updated_at,
    }
}

/// Apply two-argument ECMAScript Math.min including persistent NaN and negative zero.
fn javascript_min(current: f64, candidate: f64) -> f64 {
    // one NaN poisons the complete Math.min reduction
    if current.is_nan() || candidate.is_nan() {
        return f64::NAN;
    }
    // a smaller ordinary or infinite value becomes the new minimum
    if candidate < current {
        return candidate;
    }
    // equal zero prefers the negative representation independent of input order
    if candidate == 0.0
        && current == 0.0
        && (candidate.is_sign_negative() || current.is_sign_negative())
    {
        return -0.0;
    }
    current
}

/// canonical public frame response body
#[derive(Clone, Debug, PartialEq)]
pub enum CameraFrameResponseBody {
    Frames(CameraFrameStatusEnvelope),
    InternalError,
}

/// preserve current route and shared error-handler envelope ordering
#[derive(Clone, Debug, PartialEq)]
pub enum CameraFrameApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: CameraFrameResponseBody,
    },
    ErrorHandler {
        body: CameraFrameResponseBody,
        wsf_status: WsfStatus,
    },
}

/// handler-adjacent metadata for the public camera-frame route
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraFrameResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral public camera-frame response
#[derive(Clone, Debug, PartialEq)]
pub struct CameraFrameResponse {
    pub envelope: CameraFrameApiEnvelope,
    pub metadata: CameraFrameResponseMetadata,
}

impl CameraFrameResponse {
    /// preserve express implicit head while retaining semantic headers
    pub const fn emits_body(&self, method: HttpMethod) -> bool {
        !matches!(method, HttpMethod::Head)
    }
}

/// map the injected tracker result through the current API wrapper boundary
pub fn handle_get_camera_frames(
    outcome: CameraFrameReadOutcome,
    wsf_status: WsfStatus,
) -> CameraFrameResponse {
    match outcome {
        CameraFrameReadOutcome::Completed(frames) => handle_completed_camera_frame_envelope(
            assemble_public_camera_frames(frames),
            wsf_status,
        ),
        CameraFrameReadOutcome::Failed => CameraFrameResponse {
            envelope: CameraFrameApiEnvelope::ErrorHandler {
                body: CameraFrameResponseBody::InternalError,
                wsf_status,
            },
            metadata: metadata(500, Some("noindex, noarchive")),
        },
    }
}

/// Wrap one already assembled canonical success envelope without recomputing service logic.
pub fn handle_completed_camera_frame_envelope(
    frames: CameraFrameStatusEnvelope,
    wsf_status: WsfStatus,
) -> CameraFrameResponse {
    CameraFrameResponse {
        envelope: CameraFrameApiEnvelope::Route {
            wsf_status,
            body: CameraFrameResponseBody::Frames(frames),
        },
        metadata: metadata(200, None),
    }
}

/// bind no-store metadata for both success and shared error responses
const fn metadata(status: u16, x_robots_tag: Option<&'static str>) -> CameraFrameResponseMetadata {
    CameraFrameResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
