//! owner-development capture lifecycle composition for the camera debugger.
//!
//! Native request validation precedes recorder ownership. Physical saved-document reads,
//! recorder operations and repository mutation remain behind held service ports.

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::future::Future;

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser,
        application_owner::{
            OwnerAuthorizer, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
        },
        camera_diagnostic_rate::{
            CameraDiagnosticRateAdmission, CameraDiagnosticRateLimits, CameraDiagnosticRatePath,
        },
        rate_limit::{Draft8Headers, IpPartition},
    },
};

use super::{
    camera_capture_validation::{
        CameraCaptureValidationEffects, CameraCaptureValidationError,
        validate_camera_capture_request,
    },
    camera_diagnostic_document_mutation::CameraDiagnosticJsonValue,
    camera_diagnostic_reads::{CameraCaptureRunSummary, DevelopmentCameraDiagnostics},
};

/// one validated capture request produced by the existing annotation-aware service boundary.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraCaptureRunRequest {
    pub camera_ids: Vec<String>,
    pub duration_seconds: f64,
    pub image_limit: f64,
    pub interval_seconds: f64,
    pub session_id: String,
}

/// select exactly one existing capture controller route.
#[derive(Clone, Debug, PartialEq)]
pub enum CameraCaptureMutation<'request> {
    Start { body: CameraDiagnosticJsonValue },
    Stop { session_id: &'request str },
    Import { session_id: &'request str },
    Delete { session_id: &'request str },
}

/// classify JavaScript `Error` messages separately from non-error throws.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CameraCaptureFailure {
    Error(String),
    NonError,
}

impl CameraCaptureFailure {
    /// preserve a normal caught error message or use the route's fixed non-error fallback.
    fn message(self, fallback: &'static str) -> String {
        match self {
            Self::Error(message) => message,
            Self::NonError => fallback.into(),
        }
    }
}

/// held capture service ports; their concrete owner retains all filesystem and process effects.
pub trait CameraCaptureMutationEffects:
    OwnerIdentityEffects + CameraCaptureValidationEffects<Error = CameraCaptureFailure>
{
    /// create and acknowledge one bounded recorder run through the retained service.
    fn start_capture(
        &self,
        request: CameraCaptureRunRequest,
    ) -> impl Future<Output = Result<CameraCaptureRunSummary, CameraCaptureFailure>> + Send;

    /// write the graceful stop marker for one service-validated capture identity.
    fn stop_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<(), CameraCaptureFailure>> + Send + 'effect;

    /// promote unique terminal-run frames through the retained containment boundary.
    fn import_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<f64, CameraCaptureFailure>> + Send + 'effect;

    /// remove one terminal run through the retained containment and status guards.
    fn delete_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<(), CameraCaptureFailure>> + Send + 'effect;
}

/// trusted ingress values used by the two independently installed owner limiters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraCaptureRateInput {
    pub now_ms: u64,
    pub partition: IpPartition,
    pub partition_digest: [u8; 6],
}

/// bind the development proof, owner identity and trusted limiter inputs for one request.
pub struct CameraCaptureAdmission<'route, 'request> {
    pub environment: DevelopmentCameraDiagnostics,
    pub authorizer: &'route OwnerAuthorizer,
    pub user: &'route AuthorizedUser<'request>,
    pub limits: &'route CameraDiagnosticRateLimits,
    pub rate: CameraCaptureRateInput,
}

/// exact raw debugger body or ordinary owner-middleware rejection.
#[derive(Clone, Debug, PartialEq)]
pub enum CameraCaptureMutationBody {
    CaptureRun(CameraCaptureRunSummary),
    Ok,
    ImportedFrames(f64),
    Error(String),
    RateLimitError,
    OwnerError {
        error: &'static str,
        wsf_status: WsfStatus,
    },
}

/// complete response metadata before the transport writes the raw representation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraCaptureMutationMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub rate_headers: Vec<Draft8Headers>,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one terminal capture controller result.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraCaptureMutationResponse {
    pub body: CameraCaptureMutationBody,
    pub metadata: CameraCaptureMutationMetadata,
}

/// authorize, account for both mounted limiters, and invoke one retained capture service call.
pub async fn mutate_camera_capture<E, S>(
    admission: CameraCaptureAdmission<'_, '_>,
    request: CameraCaptureMutation<'_>,
    effects: &E,
    status: S,
) -> CameraCaptureMutationResponse
where
    E: CameraCaptureMutationEffects,
    S: FnOnce() -> WsfStatus,
{
    let CameraCaptureAdmission {
        environment: _environment,
        authorizer,
        user,
        limits,
        rate,
    } = admission;
    // preserve parent owner authorization before either limiter or capture service work
    if let Some(response) = owner_rejection(authorizer, user, effects, status).await {
        return response;
    }
    let admission = limits.admit(
        CameraDiagnosticRatePath::OwnerDebugger,
        rate.partition,
        rate.now_ms,
        rate.partition_digest,
    );
    // stop at the first exhausted mounted limiter before request validation or service work
    if !admission.admitted {
        return rate_limited(admission);
    }
    let headers = admission.headers;
    match request {
        CameraCaptureMutation::Start { body } => {
            // validation reads current saved annotations before the start service owns effects
            let request = match validate_camera_capture_request(&body, effects).await {
                Ok(request) => request,
                Err(CameraCaptureValidationError::Validation(message)) => {
                    return error_response(400, message, headers);
                }
                Err(CameraCaptureValidationError::SavedConfig(error)) => {
                    return error_response(400, error.message("Capture start failed"), headers);
                }
                Err(CameraCaptureValidationError::ScalarProjection) => {
                    // the internal formatter failure has no source-facing error text
                    return error_response(400, "Capture start failed".into(), headers);
                }
            };
            match effects.start_capture(request).await {
                Ok(run) => response(202, CameraCaptureMutationBody::CaptureRun(run), headers),
                Err(error) => error_response(400, error.message("Capture start failed"), headers),
            }
        }
        CameraCaptureMutation::Stop { session_id } => {
            match effects.stop_capture(session_id).await {
                Ok(()) => response(202, CameraCaptureMutationBody::Ok, headers),
                Err(error) => error_response(400, error.message("Capture stop failed"), headers),
            }
        }
        CameraCaptureMutation::Import { session_id } => {
            match effects.import_capture(session_id).await {
                Ok(imported) => response(
                    200,
                    CameraCaptureMutationBody::ImportedFrames(imported),
                    headers,
                ),
                Err(error) => error_response(400, error.message("Capture import failed"), headers),
            }
        }
        CameraCaptureMutation::Delete { session_id } => {
            match effects.delete_capture(session_id).await {
                Ok(()) => response(200, CameraCaptureMutationBody::Ok, headers),
                Err(error) => error_response(400, error.message("Capture delete failed"), headers),
            }
        }
    }
}

/// return only a terminal owner rejection and sample ferry status lazily on that path.
async fn owner_rejection<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: S,
) -> Option<CameraCaptureMutationResponse>
where
    E: CameraCaptureMutationEffects,
    S: FnOnce() -> WsfStatus,
{
    let OwnerRouteDecision::Respond(error) = authorize_owner(authorizer, user, effects).await
    else {
        return None;
    };
    let message = match error.status {
        403 => "Administrator access required",
        503 => "Administrator identity verification unavailable",
        _ => "internal_error",
    };
    Some(CameraCaptureMutationResponse {
        body: CameraCaptureMutationBody::OwnerError {
            error: message,
            wsf_status: status(),
        },
        metadata: metadata(error.status, Vec::new(), Some("noindex, noarchive")),
    })
}

/// convert one admitted result into the raw debugger response metadata.
fn response(
    status: u16,
    body: CameraCaptureMutationBody,
    rate_headers: Vec<Draft8Headers>,
) -> CameraCaptureMutationResponse {
    CameraCaptureMutationResponse {
        body,
        metadata: metadata(status, rate_headers, None),
    }
}

/// retain one caught service message without exposing a different failure class.
fn error_response(
    status: u16,
    error: String,
    rate_headers: Vec<Draft8Headers>,
) -> CameraCaptureMutationResponse {
    response(
        status,
        CameraCaptureMutationBody::Error(error),
        rate_headers,
    )
}

/// preserve the installed raw 429 response after either mounted limiter refuses admission.
fn rate_limited(admission: CameraDiagnosticRateAdmission) -> CameraCaptureMutationResponse {
    debug_assert!(admission.refusal().is_some());
    response(
        429,
        CameraCaptureMutationBody::RateLimitError,
        admission.headers,
    )
}

/// apply live API cache policy to every raw route result.
fn metadata(
    status: u16,
    rate_headers: Vec<Draft8Headers>,
    x_robots_tag: Option<&'static str>,
) -> CameraCaptureMutationMetadata {
    CameraCaptureMutationMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        rate_headers,
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
