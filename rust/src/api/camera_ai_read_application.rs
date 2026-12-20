//! owner-only development reads for retained camera AI diagnostic evidence

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::future::Future;

use crate::{
    contract::{
        WsfStatus,
        generated_camera_diagnostics::{
            OpenaiDiagnosticArtifact, OpenaiDiagnosticRun, OpenaiDiagnosticStatus,
        },
    },
    http::{
        application_auth::AuthorizedUser,
        application_owner::{
            OwnerAuthorizer, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
        },
        camera_diagnostic_rate::{CameraDiagnosticRateAdmission, CameraDiagnosticRatePath},
        rate_limit::Draft8Headers,
    },
};

use super::camera_diagnostic_reads::{CameraDiagnosticReadRate, DevelopmentCameraDiagnostics};

/// retain whether Express supplied a scalar query value or an array/object
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraAiQueryValue<'request> {
    Scalar(&'request str),
    NonScalar,
}

/// one source query entry before route-local pagination validation
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraAiQueryEntry<'request> {
    pub key: &'request str,
    pub value: CameraAiQueryValue<'request>,
}

/// one owner read selected after the development-only mount
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraAiReadRequest<'request> {
    Status {
        query: &'request [CameraAiQueryEntry<'request>],
    },
    Run {
        run_id: &'request str,
    },
    Artifact {
        run_id: &'request str,
        artifact_id: &'request str,
    },
}

/// bounded pagination forwarded to the retained diagnostic service
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraAiHistoryPage<'request> {
    pub cursor: Option<&'request str>,
    pub limit: Option<u8>,
}

/// exact safe service failure exposed by the TypeScript handled wrapper
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraAiExpectedFailure<'error> {
    pub status: u16,
    pub message: &'error str,
}

/// manifest-selected bytes with the reviewed public artifact descriptor
#[derive(Clone, Debug, PartialEq)]
pub struct CameraAiArtifactReply {
    pub bytes: Vec<u8>,
    pub artifact: OpenaiDiagnosticArtifact,
}

/// held diagnostic reads plus the existing owner identity boundary
pub trait CameraAiReadEffects: OwnerIdentityEffects {
    /// classify only the retained diagnostic-store/preparation error family
    fn expected_failure(error: &Self::Error) -> Option<CameraAiExpectedFailure<'_>>;

    /// read status and a newest-first history page
    fn status<'effect>(
        &'effect self,
        cursor: Option<&'effect str>,
        limit: Option<u8>,
    ) -> impl Future<Output = Result<OpenaiDiagnosticStatus, Self::Error>> + Send + 'effect;

    /// read one committed run selected by its opaque identifier
    fn get_run<'effect>(
        &'effect self,
        run_id: &'effect str,
    ) -> impl Future<Output = Result<OpenaiDiagnosticRun, Self::Error>> + Send + 'effect;

    /// read one manifest-selected artifact without exposing a storage path
    fn read_artifact<'effect>(
        &'effect self,
        run_id: &'effect str,
        artifact_id: &'effect str,
    ) -> impl Future<Output = Result<CameraAiArtifactReply, Self::Error>> + Send + 'effect;
}

/// exact raw JSON value or evidence bytes returned after owner authorization
#[derive(Clone, Debug, PartialEq)]
pub enum CameraAiReadBody {
    Status(OpenaiDiagnosticStatus),
    Run(OpenaiDiagnosticRun),
    Artifact(Vec<u8>),
    /// Already encoded human review metadata contains no provider result.
    TrialReview(Vec<u8>),
    Error(String),
    OwnerError {
        error: &'static str,
        wsf_status: WsfStatus,
    },
}

/// headers fixed before the transport writes one raw diagnostic response
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraAiReadMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_disposition: Option<&'static str>,
    pub content_length: Option<usize>,
    pub content_type: String,
    pub rate_headers: Vec<Draft8Headers>,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_content_type_options: Option<&'static str>,
    pub x_robots_tag: Option<&'static str>,
}

/// one complete transport-neutral owner diagnostic response
#[derive(Clone, Debug, PartialEq)]
pub struct CameraAiReadResponse {
    pub body: CameraAiReadBody,
    pub metadata: CameraAiReadMetadata,
}

/// authorize first, then validate and execute exactly one read-only service effect
pub async fn handle_owner_camera_ai_read<E: CameraAiReadEffects>(
    _environment: DevelopmentCameraDiagnostics,
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    request: CameraAiReadRequest<'_>,
    wsf_status: impl FnMut() -> WsfStatus,
    effects: &E,
    rate: CameraDiagnosticReadRate<'_>,
) -> CameraAiReadResponse {
    // refuse or limit requests before parsing the route or touching evidence
    let admission = match admit_owner_ai(authorizer, user, wsf_status, effects, rate).await {
        Ok(admission) => admission,
        Err(response) => return response,
    };
    let mut response = match request {
        CameraAiReadRequest::Status { query } => {
            // validation errors still retain the already-emitted limiter headers
            if let Some(page) = parse_history_page(query) {
                match effects.status(page.cursor, page.limit).await {
                    Ok(status) => json_success(CameraAiReadBody::Status(status)),
                    Err(error) => service_error::<E>(&error),
                }
            } else {
                json_error(400, "Invalid diagnostic history pagination")
            }
        }
        CameraAiReadRequest::Run { run_id } => match effects.get_run(run_id).await {
            Ok(run) => json_success(CameraAiReadBody::Run(run)),
            Err(error) => service_error::<E>(&error),
        },
        CameraAiReadRequest::Artifact {
            run_id,
            artifact_id,
        } => match effects.read_artifact(run_id, artifact_id).await {
            Ok(reply) => artifact_success(reply),
            Err(error) => service_error::<E>(&error),
        },
    };
    response.metadata.rate_headers = admission.headers;
    response
}

/// Admit a private review operation before opening immutable evidence or saved labels.
pub async fn handle_owner_camera_trial_review<E, F>(
    _environment: DevelopmentCameraDiagnostics,
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    wsf_status: impl FnMut() -> WsfStatus,
    effects: &E,
    rate: CameraDiagnosticReadRate<'_>,
    operation: impl FnOnce() -> F,
) -> CameraAiReadResponse
where
    E: OwnerIdentityEffects,
    F: Future<Output = Result<Vec<u8>, CameraAiExpectedFailure<'static>>>,
{
    // rejected owners and exhausted partitions never reach the storage effect
    let admission = match admit_owner_ai(authorizer, user, wsf_status, effects, rate).await {
        Ok(admission) => admission,
        Err(response) => return response,
    };
    let mut response = match operation().await {
        Ok(bytes) => json_success(CameraAiReadBody::TrialReview(bytes)),
        Err(error) => json_error(error.status, error.message),
    };
    response.metadata.rate_headers = admission.headers;
    response
}

/// Preserve the common owner gate and AI limiter for every private evidence operation.
async fn admit_owner_ai<E: OwnerIdentityEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    mut wsf_status: impl FnMut() -> WsfStatus,
    effects: &E,
    rate: CameraDiagnosticReadRate<'_>,
) -> Result<CameraDiagnosticRateAdmission, CameraAiReadResponse> {
    // the parent owner middleware precedes each child route service
    if let OwnerRouteDecision::Respond(error) = authorize_owner(authorizer, user, effects).await {
        let message = match error.status {
            403 => "Administrator access required",
            503 => "Administrator identity verification unavailable",
            _ => "internal_error",
        };
        return Err(owner_error(error.status, message, wsf_status()));
    }
    let admission = rate.limits.admit(
        CameraDiagnosticRatePath::OwnerAi,
        rate.partition,
        rate.now_ms,
        rate.partition_digest,
    );
    // a refused first router never parses or reaches diagnostic storage
    if !admission.admitted {
        let mut response = json_error(429, "Rate limit exceeded");
        response.metadata.rate_headers = admission.headers;
        return Err(response);
    }
    Ok(admission)
}

/// reproduce the route's strict scalar cursor and one-through-fifty limit checks
pub fn parse_history_page<'request>(
    query: &[CameraAiQueryEntry<'request>],
) -> Option<CameraAiHistoryPage<'request>> {
    let mut cursor = None;
    let mut limit = None;
    // reject unknown, duplicate, or non-scalar query entries
    for entry in query {
        match (entry.key, entry.value) {
            ("cursor", CameraAiQueryValue::Scalar(value))
                if cursor.is_none() && value.encode_utf16().take(257).count() <= 256 =>
            {
                cursor = Some(value);
            }
            ("limit", CameraAiQueryValue::Scalar(value)) if limit.is_none() => {
                limit = Some(parse_limit(value)?);
            }
            _ => return None,
        }
    }
    Some(CameraAiHistoryPage { cursor, limit })
}

/// parse JavaScript's accepted decimal digit spelling while bounding its value
fn parse_limit(value: &str) -> Option<u8> {
    let mut limit = 0_u8;
    // the source regular expression requires at least one ASCII digit
    if value.is_empty() {
        return None;
    }
    for byte in value.bytes() {
        let digit = byte.checked_sub(b'0').filter(|digit| *digit <= 9)?;
        limit = limit.checked_mul(10)?.checked_add(digit)?;
        // values over fifty cannot become valid after later digits
        if limit > 50 {
            return None;
        }
    }
    (limit >= 1).then_some(limit)
}

/// retain safe expected errors and replace every other cause with one fixed message
fn service_error<E: CameraAiReadEffects>(error: &E::Error) -> CameraAiReadResponse {
    match E::expected_failure(error) {
        Some(failure) => json_error(failure.status, failure.message),
        None => json_error(503, "Camera diagnostic operation failed"),
    }
}

/// create one successful raw JSON reply
fn json_success(body: CameraAiReadBody) -> CameraAiReadResponse {
    CameraAiReadResponse {
        body,
        metadata: metadata(200, "application/json; charset=utf-8"),
    }
}

/// create one route-local raw JSON error without the ordinary success envelope
fn json_error(status: u16, message: &str) -> CameraAiReadResponse {
    CameraAiReadResponse {
        body: CameraAiReadBody::Error(message.into()),
        metadata: metadata(status, "application/json; charset=utf-8"),
    }
}

/// preserve the exact artifact header branch and byte length
fn artifact_success(reply: CameraAiArtifactReply) -> CameraAiReadResponse {
    let image = matches!(
        reply.artifact.content_type.as_str(),
        "image/png" | "image/jpeg"
    );
    // only the source image allowlist may remain browser-renderable
    let mut response = CameraAiReadResponse {
        metadata: metadata(
            200,
            if image {
                &reply.artifact.content_type
            } else {
                "text/plain; charset=utf-8"
            },
        ),
        body: CameraAiReadBody::Artifact(reply.bytes),
    };
    response.metadata.content_disposition = Some(if image {
        "inline"
    } else {
        "attachment; filename=\"camera-evidence.txt\""
    });
    response.metadata.content_length = match &response.body {
        CameraAiReadBody::Artifact(bytes) => Some(bytes.len()),
        _ => None,
    };
    response.metadata.x_content_type_options = Some("nosniff");
    response
}

/// project one parent-owner rejection through the ordinary API wrapper
fn owner_error(status: u16, error: &'static str, wsf_status: WsfStatus) -> CameraAiReadResponse {
    let mut response = CameraAiReadResponse {
        body: CameraAiReadBody::OwnerError { error, wsf_status },
        metadata: metadata(status, "application/json; charset=utf-8"),
    };
    response.metadata.x_robots_tag = Some("noindex, noarchive");
    response
}

/// retain live API cache policy for every owner diagnostic result
fn metadata(status: u16, content_type: &str) -> CameraAiReadMetadata {
    CameraAiReadMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_disposition: None,
        content_length: None,
        content_type: content_type.into(),
        rate_headers: Vec::new(),
        status,
        surrogate_control: "no-store",
        x_content_type_options: None,
        x_robots_tag: None,
    }
}

#[cfg(test)]
#[path = "camera_ai_read_application_tests.rs"]
mod tests;
