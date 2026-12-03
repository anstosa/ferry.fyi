//! public camera line-detection selection and cached response decisions

extern crate alloc;

use alloc::{
    collections::{BTreeMap, BTreeSet},
    string::String,
    vec::Vec,
};

use crate::contract::{CameraLineDetectionResponse, HttpMethod, WsfStatus};

pub const MAX_PUBLIC_LINE_DETECTION_CAMERA_IDS: usize = 25;

/// ordered public camera selection plus every unique invalid requested id
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraLineDetectionSelection {
    pub camera_ids: Vec<String>,
    pub invalid_camera_ids: Vec<String>,
}

/// select configured cameras with first-occurrence deduplication and a valid-id cap
pub fn select_public_line_detection_camera_ids(
    requested: &[String],
    configured: &[String],
) -> CameraLineDetectionSelection {
    // absent or empty ids select the configured default set
    let selected = if requested.is_empty() {
        configured
    } else {
        requested
    };
    let valid_camera_ids = configured
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let mut camera_ids = Vec::new();
    let mut invalid_camera_ids = Vec::new();
    let mut seen_camera_ids = BTreeSet::new();
    // preserve first occurrence while still reporting invalid ids beyond the valid cap
    for camera_id in selected {
        if !seen_camera_ids.insert(camera_id.as_str()) {
            continue;
        }
        // unknown and disabled ids are returned before any cache effect
        if !valid_camera_ids.contains(camera_id.as_str()) {
            invalid_camera_ids.push(camera_id.clone());
            continue;
        }
        // silently omit only configured ids beyond the public request cap
        if camera_ids.len() < MAX_PUBLIC_LINE_DETECTION_CAMERA_IDS {
            camera_ids.push(camera_id.clone());
        }
    }
    CameraLineDetectionSelection {
        camera_ids,
        invalid_camera_ids,
    }
}

/// exact source object-construction order for one cached-only public status
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraLineDetectionStatusWireOrder {
    CachedSuccess,
    EmptyOrFailed,
}

/// controller-visible result after selection and the injected cached-only read
#[derive(Clone, Debug, PartialEq)]
pub enum CameraLineDetectionReadOutcome {
    Completed {
        detections: CameraLineDetectionResponse,
        ordered_camera_ids: Vec<String>,
        status_wire_orders: BTreeMap<String, CameraLineDetectionStatusWireOrder>,
    },
    InvalidCameraIds(Vec<String>),
    Failed,
}

/// exact invalid-id response emitted by the route
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InvalidCameraIdsBody {
    pub error: &'static str,
    pub invalid_camera_ids: Vec<String>,
}

/// canonical public line-detection response body variants
#[derive(Clone, Debug, PartialEq)]
pub enum CameraLineDetectionResponseBody {
    Detections(CameraLineDetectionResponse),
    InvalidCameraIds(InvalidCameraIdsBody),
    InternalError,
}

/// preserve current route and shared error-handler envelope ordering
#[derive(Clone, Debug, PartialEq)]
pub enum CameraLineDetectionApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: CameraLineDetectionResponseBody,
    },
    ErrorHandler {
        body: CameraLineDetectionResponseBody,
        wsf_status: WsfStatus,
    },
}

/// handler-adjacent metadata for the public cached-only route
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraLineDetectionResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral public line-detection response
#[derive(Clone, Debug, PartialEq)]
pub struct CameraLineDetectionApiResponse {
    pub envelope: CameraLineDetectionApiEnvelope,
    pub metadata: CameraLineDetectionResponseMetadata,
}

impl CameraLineDetectionApiResponse {
    /// preserve express implicit head while retaining semantic headers
    pub const fn emits_body(&self, method: HttpMethod) -> bool {
        !matches!(method, HttpMethod::Head)
    }
}

/// map selection or cached-read results through the current API wrapper boundary
pub fn handle_get_camera_line_detections(
    outcome: CameraLineDetectionReadOutcome,
    wsf_status: WsfStatus,
) -> CameraLineDetectionApiResponse {
    match outcome {
        CameraLineDetectionReadOutcome::Completed { detections, .. } => route_response(
            CameraLineDetectionResponseBody::Detections(detections),
            200,
            wsf_status,
        ),
        CameraLineDetectionReadOutcome::InvalidCameraIds(invalid_camera_ids) => route_response(
            CameraLineDetectionResponseBody::InvalidCameraIds(InvalidCameraIdsBody {
                error: "Invalid camera ids",
                invalid_camera_ids,
            }),
            400,
            wsf_status,
        ),
        CameraLineDetectionReadOutcome::Failed => CameraLineDetectionApiResponse {
            envelope: CameraLineDetectionApiEnvelope::ErrorHandler {
                body: CameraLineDetectionResponseBody::InternalError,
                wsf_status,
            },
            metadata: metadata(500, Some("noindex, noarchive")),
        },
    }
}

/// build one controller-owned route response
fn route_response(
    body: CameraLineDetectionResponseBody,
    status: u16,
    wsf_status: WsfStatus,
) -> CameraLineDetectionApiResponse {
    CameraLineDetectionApiResponse {
        envelope: CameraLineDetectionApiEnvelope::Route { wsf_status, body },
        metadata: metadata(status, None),
    }
}

/// bind live no-store metadata without leaking cached detector details
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
) -> CameraLineDetectionResponseMetadata {
    CameraLineDetectionResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
