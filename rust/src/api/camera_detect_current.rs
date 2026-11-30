//! Owner-development composition for the camera debugger's one-shot detector route.
//!
//! URL parsing, repository reads, image fetches and detector transport remain behind held ports.
//! This module owns only the installed owner/rate ordering and fixed public response policy.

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
        camera_diagnostic_rate::{CameraDiagnosticRateLimits, CameraDiagnosticRatePath},
        rate_limit::{Draft8Headers, IpPartition},
    },
};

use super::{
    camera_diagnostic_document_mutation::CameraDiagnosticJsonValue,
    camera_diagnostic_reads::DevelopmentCameraDiagnostics,
};

/// Exact image bytes and media type selected by a contained source owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraDetectorImage {
    pub bytes: Vec<u8>,
    pub content_type: String,
}

/// The two JSON mask properties sent to the detector, before source-equivalent serialization.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraDetectorMask<'request> {
    pub allowed_areas: Option<&'request CameraDiagnosticJsonValue>,
    pub excluded_areas: Option<&'request CameraDiagnosticJsonValue>,
}

/// One fixed route failure or one held physical-effect failure retained for private logging.
#[derive(Debug)]
pub enum CameraDetectCurrentFailure<E> {
    Expected(&'static str),
    Effect(E),
}

/// Typed URL, repository image and detector operations retained by the physical adapter.
pub trait CameraDetectCurrentEffects: OwnerIdentityEffects {
    type ValidatedImageUrl: Send;

    /// Apply `String(value ?? "")`, WHATWG URL parsing, HTTPS and the exact WSDOT host guard.
    fn validate_wsdot_image_url(
        &self,
        value: Option<&CameraDiagnosticJsonValue>,
    ) -> Result<Self::ValidatedImageUrl, <Self as OwnerIdentityEffects>::Error>;

    /// Resolve one manifest-known frame and read it through the benchmark containment boundary.
    fn read_benchmark_frame<'effect>(
        &'effect self,
        frame_id: &'effect str,
    ) -> impl Future<
        Output = Result<Option<CameraDetectorImage>, <Self as OwnerIdentityEffects>::Error>,
    > + Send
    + 'effect;

    /// Fetch one already-validated WSDOT image with the source twenty-second bound.
    fn fetch_wsdot_image<'effect>(
        &'effect self,
        url: &'effect Self::ValidatedImageUrl,
    ) -> impl Future<Output = Result<CameraDetectorImage, <Self as OwnerIdentityEffects>::Error>>
    + Send
    + 'effect;

    /// POST the image and exact mask JSON with the source sixty-second bound.
    /// Reject non-success or non-JSON replies and return the decoded JSON in property order.
    fn detect<'effect>(
        &'effect self,
        image: CameraDetectorImage,
        mask: CameraDetectorMask<'effect>,
    ) -> impl Future<
        Output = Result<CameraDiagnosticJsonValue, <Self as OwnerIdentityEffects>::Error>,
    > + Send
    + 'effect;

    /// Record the private cause once before the route emits its fixed public failure.
    fn log_failure(
        &self,
        failure: &CameraDetectCurrentFailure<<Self as OwnerIdentityEffects>::Error>,
    );
}

/// Trusted ingress values used by the two owner-mounted camera limiters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraDetectCurrentRateInput {
    pub now_ms: u64,
    pub partition: IpPartition,
    pub partition_digest: [u8; 6],
}

/// Bind the development proof, owner request and process-owned limiter.
pub struct CameraDetectCurrentAdmission<'route, 'request> {
    pub environment: DevelopmentCameraDiagnostics,
    pub authorizer: &'route OwnerAuthorizer,
    pub user: &'route AuthorizedUser<'request>,
    pub limits: &'route CameraDiagnosticRateLimits,
    pub rate: CameraDetectCurrentRateInput,
}

/// Exact raw result or the ordinary parent-owner error envelope.
#[derive(Clone, Debug, PartialEq)]
pub enum CameraDetectCurrentBody {
    Detector(CameraDiagnosticJsonValue),
    Error(&'static str),
    OwnerError {
        error: &'static str,
        wsf_status: WsfStatus,
    },
}

/// Headers fixed before the transport writes the response.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraDetectCurrentMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub rate_headers: Vec<Draft8Headers>,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// Complete transport-neutral result for one detector request.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraDetectCurrentResponse {
    pub body: CameraDetectCurrentBody,
    pub metadata: CameraDetectCurrentMetadata,
}

/// Authorize, account, select one trusted image source and invoke the detector once.
pub async fn detect_current_image<E, S>(
    admission: CameraDetectCurrentAdmission<'_, '_>,
    body: CameraDiagnosticJsonValue,
    effects: &E,
    status: S,
) -> CameraDetectCurrentResponse
where
    E: CameraDetectCurrentEffects,
    S: FnOnce() -> WsfStatus,
{
    let CameraDetectCurrentAdmission {
        environment: _environment,
        authorizer,
        user,
        limits,
        rate,
    } = admission;
    // the parent owner middleware runs before either child-router limiter
    if let OwnerRouteDecision::Respond(error) = authorize_owner(authorizer, user, effects).await {
        let message = match error.status {
            403 => "Administrator access required",
            503 => "Administrator identity verification unavailable",
            _ => "internal_error",
        };
        return owner_error(error.status, message, status());
    }
    let rate_admission = limits.admit(
        CameraDiagnosticRatePath::OwnerDebugger,
        rate.partition,
        rate.now_ms,
        rate.partition_digest,
    );
    // both mounted limiters precede request inspection and every held effect
    if !rate_admission.admitted {
        return raw_error(429, "Rate limit exceeded", rate_admission.headers);
    }
    let headers = rate_admission.headers;
    match execute_detect(&body, effects).await {
        Ok(detector) => response(200, CameraDetectCurrentBody::Detector(detector), headers),
        Err(failure) => {
            effects.log_failure(&failure);
            raw_error(502, "Detector unavailable", headers)
        }
    }
}

/// Reproduce the request-shape branch and invoke one contained image owner.
async fn execute_detect<E: CameraDetectCurrentEffects>(
    body: &CameraDiagnosticJsonValue,
    effects: &E,
) -> Result<CameraDiagnosticJsonValue, CameraDetectCurrentFailure<<E as OwnerIdentityEffects>::Error>>
{
    // JavaScript's `isObject` admits arrays but rejects scalar and null bodies
    if !matches!(
        body,
        CameraDiagnosticJsonValue::Object(_) | CameraDiagnosticJsonValue::Array(_)
    ) {
        return Err(CameraDetectCurrentFailure::Expected(
            "Expected a detector request object",
        ));
    }
    let frame_id = object_value(body, "frameId").and_then(json_string);
    let image = if let Some(frame_id) = frame_id {
        effects
            .read_benchmark_frame(frame_id)
            .await
            .map_err(CameraDetectCurrentFailure::Effect)?
            .ok_or(CameraDetectCurrentFailure::Expected(
                "Unknown benchmark frameId",
            ))?
    } else {
        let url = effects
            .validate_wsdot_image_url(object_value(body, "imageUrl"))
            .map_err(CameraDetectCurrentFailure::Effect)?;
        effects
            .fetch_wsdot_image(&url)
            .await
            .map_err(CameraDetectCurrentFailure::Effect)?
    };
    let mask = CameraDetectorMask {
        allowed_areas: non_null(object_value(body, "allowedAreas")),
        excluded_areas: non_null(object_value(body, "excludedAreas")),
    };
    effects
        .detect(image, mask)
        .await
        .map_err(CameraDetectCurrentFailure::Effect)
}

/// Look up one effective decoded object property; arrays have no JSON-named properties.
fn object_value<'value>(
    value: &'value CameraDiagnosticJsonValue,
    key: &str,
) -> Option<&'value CameraDiagnosticJsonValue> {
    let CameraDiagnosticJsonValue::Object(entries) = value else {
        return None;
    };
    entries
        .iter()
        .rev()
        .find_map(|(candidate, value)| (candidate == key).then_some(value))
}

/// Match the strict string frame identifier branch.
fn json_string(value: &CameraDiagnosticJsonValue) -> Option<&str> {
    match value {
        CameraDiagnosticJsonValue::String(value) => Some(value),
        _ => None,
    }
}

/// Nullish mask values become fresh empty arrays in the source controller.
fn non_null(value: Option<&CameraDiagnosticJsonValue>) -> Option<&CameraDiagnosticJsonValue> {
    value.filter(|value| !matches!(value, CameraDiagnosticJsonValue::Null))
}

/// Create one raw response, retaining both limiter header values.
fn response(
    status: u16,
    body: CameraDetectCurrentBody,
    rate_headers: Vec<Draft8Headers>,
) -> CameraDetectCurrentResponse {
    CameraDetectCurrentResponse {
        body,
        metadata: metadata(status, rate_headers, None),
    }
}

/// Emit the route's fixed public error without an ordinary success envelope.
fn raw_error(
    status: u16,
    error: &'static str,
    rate_headers: Vec<Draft8Headers>,
) -> CameraDetectCurrentResponse {
    response(status, CameraDetectCurrentBody::Error(error), rate_headers)
}

/// Preserve the outer owner middleware's ordinary WSF envelope.
fn owner_error(
    status: u16,
    error: &'static str,
    wsf_status: WsfStatus,
) -> CameraDetectCurrentResponse {
    CameraDetectCurrentResponse {
        body: CameraDetectCurrentBody::OwnerError { error, wsf_status },
        metadata: metadata(status, Vec::new(), Some("noindex, noarchive")),
    }
}

/// Retain live API no-store policy for every route outcome.
fn metadata(
    status: u16,
    rate_headers: Vec<Draft8Headers>,
    x_robots_tag: Option<&'static str>,
) -> CameraDetectCurrentMetadata {
    CameraDetectCurrentMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        rate_headers,
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}

#[cfg(test)]
#[path = "camera_detect_current_tests.rs"]
mod tests;
