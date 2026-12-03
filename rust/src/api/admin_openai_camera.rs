//! owner-only cached OpenAI camera status without refresh or provider effects

extern crate alloc;

use alloc::{boxed::Box, string::String, vec::Vec};
use core::future::Future;

use crate::contract::WsfStatus;
use crate::http::application_auth::AuthorizedUser;
use crate::http::application_owner::{
    OwnerAuthorizer, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
};

/// retained model occupancy vocabulary
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraOccupancy {
    Empty,
    Low,
    High,
    Full,
}

impl OpenaiCameraOccupancy {
    /// return the exact TypeScript wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Low => "low",
            Self::High => "high",
            Self::Full => "full",
        }
    }
}

/// cached camera observation freshness
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraFreshness {
    Fresh,
    Stale,
    Unknown,
}

impl OpenaiCameraFreshness {
    /// return the exact TypeScript wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fresh => "fresh",
            Self::Stale => "stale",
            Self::Unknown => "unknown",
        }
    }
}

/// cached terminal scan coverage
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraCoverage {
    Full,
    TailSearch,
}

impl OpenaiCameraCoverage {
    /// return the exact TypeScript wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::TailSearch => "tail-search",
        }
    }
}

/// one model classification for an annotated section
#[derive(Clone, Debug, PartialEq)]
pub struct OpenaiCameraSectionResult {
    pub camera_id: String,
    pub lane_id: String,
    pub skipped_due_to_visibility: bool,
    pub occupancy_state: Option<OpenaiCameraOccupancy>,
    pub passing: Option<bool>,
}

/// whole-image visibility plus exact section results
#[derive(Clone, Debug, PartialEq)]
pub struct OpenaiCameraImageResult {
    pub camera_id: String,
    pub visibility_problems: bool,
    pub lanes: Vec<OpenaiCameraSectionResult>,
}

/// reviewed physical-lane grouping safe for owner inspection
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiPhysicalLane {
    pub lane_id: String,
    pub section_ids: Vec<String>,
}

/// cached occupancy projected for one physical lane
#[derive(Clone, Debug, PartialEq)]
pub struct OpenaiPhysicalLaneResult {
    pub lane_id: String,
    pub section_ids: Vec<String>,
    pub camera_id: String,
    pub occupancy_state: Option<OpenaiCameraOccupancy>,
    pub skipped_due_to_visibility: bool,
}

/// one cached camera observation with no raw image bytes
#[derive(Clone, Debug, PartialEq)]
pub struct OpenaiCameraObservation {
    pub camera_id: String,
    pub checked_at: f64,
    pub inferred_at: Option<f64>,
    pub frame_updated_at: Option<f64>,
    pub frame_unchanged_since: f64,
    pub frame_token: String,
    pub fingerprint: Option<String>,
    pub inference_key: Option<String>,
    pub last_submitted_slot: Option<f64>,
    pub result: Option<OpenaiCameraImageResult>,
    pub lanes: Vec<OpenaiPhysicalLaneResult>,
    pub error: Option<String>,
    pub freshness: OpenaiCameraFreshness,
    pub reused: bool,
}

/// one cached terminal search cursor
#[derive(Clone, Debug, PartialEq)]
pub struct OpenaiCameraTerminalState {
    pub last_checked_at: f64,
    pub last_full_scan_at: Option<f64>,
    pub next_check_at: f64,
    pub tail_camera_id: Option<String>,
    pub stable_rounds: f64,
    pub uncertain: bool,
    pub coverage: OpenaiCameraCoverage,
    pub covered_camera_ids: Vec<String>,
    pub errors: Vec<String>,
}

/// fixed cache schema version from the TypeScript state contract
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraPipelineVersion {
    V1,
}

impl OpenaiCameraPipelineVersion {
    /// return the exact TypeScript numeric literal
    pub const fn as_number(self) -> u8 {
        match self {
            Self::V1 => 1,
        }
    }
}

/// one already-ordered JSON value decoded from the persisted cache document
#[derive(Clone, Debug, PartialEq)]
pub enum OpenaiCameraCachedJsonValue {
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
    Array(Vec<OpenaiCameraCachedJsonValue>),
    Object(Vec<(String, OpenaiCameraCachedJsonValue)>),
}

/// exact cached pipeline object in its source decoder property order
#[derive(Clone, Debug, PartialEq)]
pub struct OpenaiCameraPipelineState {
    pub fields: Vec<(String, OpenaiCameraCachedJsonValue)>,
}

/// credential-free configuration projection
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraConfiguration {
    pub enabled: bool,
    pub configured: bool,
    pub active: bool,
    pub missing_configuration: Vec<String>,
    pub model: Option<String>,
    pub detail: String,
}

/// reviewed camera metadata returned without preprocessing geometry
#[derive(Clone, Debug, PartialEq)]
pub struct AdminOpenaiCameraDefinition {
    pub camera_id: String,
    pub terminal_id: String,
    pub order: f64,
    pub marker_id: String,
    pub physical_lanes: Vec<OpenaiPhysicalLane>,
}

/// safe static inputs assembled after owner authorization
#[derive(Clone, Debug, PartialEq)]
pub struct AdminOpenaiCameraStatusInputs {
    pub configuration: OpenaiCameraConfiguration,
    pub prompt: String,
    pub prompt_version: String,
    pub cameras: Vec<AdminOpenaiCameraDefinition>,
}

/// complete status-only owner payload
#[derive(Clone, Debug, PartialEq)]
pub struct AdminOpenaiCameraStatus {
    pub enabled: bool,
    pub configured: bool,
    pub active: bool,
    pub missing_configuration: Vec<String>,
    pub model: Option<String>,
    pub detail: String,
    pub prompt: String,
    pub prompt_version: String,
    pub storage_available: bool,
    pub state: Option<OpenaiCameraPipelineState>,
    pub cameras: Vec<AdminOpenaiCameraDefinition>,
}

/// owner identity plus static and cached status reads
pub trait AdminOpenaiCameraEffects: OwnerIdentityEffects {
    type CacheError: Send;

    /// assemble only credential-free prompt, configuration, and camera metadata
    fn status_inputs(&self) -> AdminOpenaiCameraStatusInputs;

    /// read cached pipeline state without triggering camera or provider work
    fn read_cached_state(
        &self,
    ) -> impl Future<Output = Result<OpenaiCameraPipelineState, Self::CacheError>> + Send;
}

/// fixed owner-route errors
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminOpenaiCameraErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InternalError,
}

impl AdminOpenaiCameraErrorBody {
    /// return the exact public error field
    pub const fn value(self) -> &'static str {
        match self {
            Self::AdministratorAccessRequired => "Administrator access required",
            Self::AdministratorIdentityVerificationUnavailable => {
                "Administrator identity verification unavailable"
            }
            Self::InternalError => "internal_error",
        }
    }
}

/// canonical status body or owner middleware error
#[derive(Clone, Debug, PartialEq)]
pub enum AdminOpenaiCameraResponseBody {
    Error(AdminOpenaiCameraErrorBody),
    Status(Box<AdminOpenaiCameraStatus>),
}

/// preserve ordinary route and shared-error envelope ordering
#[derive(Clone, Debug, PartialEq)]
pub enum AdminOpenaiCameraApiEnvelope {
    Route {
        body: AdminOpenaiCameraResponseBody,
        wsf_status: WsfStatus,
    },
    ErrorHandler {
        body: AdminOpenaiCameraResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private owner response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminOpenaiCameraResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral owner status response
#[derive(Clone, Debug, PartialEq)]
pub struct AdminOpenaiCameraResponse {
    pub envelope: AdminOpenaiCameraApiEnvelope,
    pub metadata: AdminOpenaiCameraResponseMetadata,
}

/// derive the exact credential-free configuration without retaining secret values
pub fn openai_camera_configuration(
    enabled: Option<&str>,
    api_key: Option<&str>,
    model: Option<&str>,
    preprocessor_endpoint: Option<&str>,
    detail: Option<&str>,
) -> OpenaiCameraConfiguration {
    let mut missing_configuration = Vec::new();
    // preserve the source's ordered required-configuration checks
    for (name, value) in [
        ("OPENAI_CAMERA_API_KEY", api_key),
        ("OPENAI_CAMERA_MODEL", model),
        ("OPENAI_CAMERA_PREPROCESSOR_ENDPOINT", preprocessor_endpoint),
    ] {
        if value.is_none_or(|candidate| javascript_trim(candidate).is_empty()) {
            missing_configuration.push(name.into());
        }
    }
    let detail = detail.unwrap_or("auto");
    // reject unsupported detail without silently choosing a default
    if !matches!(detail, "auto" | "low" | "high" | "original") {
        missing_configuration.push("OPENAI_CAMERA_IMAGE_DETAIL".into());
    }
    let enabled = enabled == Some("true");
    let model = model.and_then(|value| {
        let trimmed = javascript_trim(value);
        (!trimmed.is_empty()).then(|| trimmed.into())
    });
    OpenaiCameraConfiguration {
        enabled,
        configured: missing_configuration.is_empty(),
        active: enabled && missing_configuration.is_empty(),
        missing_configuration,
        model,
        detail: detail.into(),
    }
}

/// authorize the owner before assembling or reading any private camera evidence
pub async fn handle_get_admin_openai_cameras<E: AdminOpenaiCameraEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    mut wsf_status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminOpenaiCameraResponse {
    match authorize_owner(authorizer, user, effects).await {
        OwnerRouteDecision::Continue => {}
        OwnerRouteDecision::Respond(error) => {
            let body = match error.status {
                403 => AdminOpenaiCameraErrorBody::AdministratorAccessRequired,
                503 => AdminOpenaiCameraErrorBody::AdministratorIdentityVerificationUnavailable,
                _ => AdminOpenaiCameraErrorBody::InternalError,
            };
            return route_error_response(error.status, body, wsf_status());
        }
    }
    // preserve the source's cache read before configuration and definitions.
    let (storage_available, state) = match effects.read_cached_state().await {
        Ok(state) => (true, Some(state)),
        Err(_) => (false, None),
    };
    let inputs = effects.status_inputs();
    let configuration = inputs.configuration;
    let status = AdminOpenaiCameraStatus {
        enabled: configuration.enabled,
        configured: configuration.configured,
        active: configuration.active,
        missing_configuration: configuration.missing_configuration,
        model: configuration.model,
        detail: configuration.detail,
        prompt: inputs.prompt,
        prompt_version: inputs.prompt_version,
        storage_available,
        state,
        cameras: inputs.cameras,
    };
    AdminOpenaiCameraResponse {
        envelope: AdminOpenaiCameraApiEnvelope::Route {
            body: AdminOpenaiCameraResponseBody::Status(Box::new(status)),
            wsf_status: wsf_status(),
        },
        metadata: metadata(200, None),
    }
}

/// trim with the exact ECMAScript whitespace set used by TypeScript
fn javascript_trim(value: &str) -> &str {
    value.trim_matches(is_javascript_space)
}

/// match the fixed ECMAScript whitespace and line-terminator set
fn is_javascript_space(value: char) -> bool {
    matches!(
        value,
        '\u{9}'..='\u{d}'
            | ' '
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

/// build one owner middleware rejection
fn route_error_response(
    status: u16,
    body: AdminOpenaiCameraErrorBody,
    wsf_status: WsfStatus,
) -> AdminOpenaiCameraResponse {
    AdminOpenaiCameraResponse {
        envelope: AdminOpenaiCameraApiEnvelope::Route {
            body: AdminOpenaiCameraResponseBody::Error(body),
            wsf_status,
        },
        metadata: metadata(status, Some("noindex, noarchive")),
    }
}

/// bind owner-admin no-store response metadata
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
) -> AdminOpenaiCameraResponseMetadata {
    AdminOpenaiCameraResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
