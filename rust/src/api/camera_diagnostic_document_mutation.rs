//! owner-development mutation boundary for the two editable camera JSON documents

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::future::Future;

use crate::{
    contract::{CameraAreaOccupancyState, WsfStatus},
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

use super::camera_diagnostic_reads::DevelopmentCameraDiagnostics;

/// one already-decoded JSON value in ECMAScript own-key order
#[derive(Clone, Debug, PartialEq)]
pub enum CameraDiagnosticJsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<CameraDiagnosticJsonValue>),
    Object(Vec<(String, CameraDiagnosticJsonValue)>),
}

/// the two repository documents writable through this narrow owner route
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraDiagnosticWritableDocument {
    Annotations,
    BenchmarkLabels,
}

/// one immutable benchmark identity read before label validation
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraDiagnosticBenchmarkFrame {
    pub camera_id: String,
    pub frame_id: String,
}

/// exact annotation and manifest facts required by benchmark-label validation
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraDiagnosticBenchmarkInputs {
    pub camera_area_ids: Vec<(String, Vec<String>)>,
    pub frames: Vec<CameraDiagnosticBenchmarkFrame>,
}

/// owner identity plus held document-read, clock, and atomic-write ports
pub trait CameraDiagnosticDocumentMutationEffects: OwnerIdentityEffects {
    type MutationError: Send;

    /// read both current validation documents without exposing their physical paths
    fn benchmark_inputs(
        &self,
    ) -> impl Future<Output = Result<CameraDiagnosticBenchmarkInputs, Self::MutationError>> + Send;

    /// return the source-equivalent ISO timestamp after successful validation
    fn now_iso8601(&self) -> String;

    /// atomically replace one selected document and return its configured source file
    fn write_document(
        &self,
        document: CameraDiagnosticWritableDocument,
        payload: CameraDiagnosticJsonValue,
    ) -> impl Future<Output = Result<String, Self::MutationError>> + Send;
}

/// one unwrapped debugger success or validation response, or wrapped owner rejection
#[derive(Clone, Debug, PartialEq)]
pub enum CameraDiagnosticDocumentMutationBody {
    Saved {
        file: String,
    },
    ValidationError {
        error: String,
    },
    RateLimitError,
    OwnerError {
        error: &'static str,
        wsf_status: WsfStatus,
    },
}

/// exact route metadata before the transport writes raw JSON bytes
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraDiagnosticDocumentMutationMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub rate_headers: Vec<Draft8Headers>,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// trusted request-local inputs required by the shared camera diagnostic limiters
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraDiagnosticRateInput {
    pub now_ms: u64,
    pub partition: IpPartition,
    pub partition_digest: [u8; 6],
}

/// sealed owner, development, and trusted limiter context selected before a mutation handler
pub struct CameraDiagnosticMutationAdmission<'context, 'request> {
    pub environment: DevelopmentCameraDiagnostics,
    pub authorizer: &'context OwnerAuthorizer,
    pub user: &'context AuthorizedUser<'request>,
    pub limits: &'context CameraDiagnosticRateLimits,
    pub rate: CameraDiagnosticRateInput,
}

/// complete transport-neutral result of one admitted document mutation
#[derive(Clone, Debug, PartialEq)]
pub struct CameraDiagnosticDocumentMutationResponse {
    pub body: CameraDiagnosticDocumentMutationBody,
    pub metadata: CameraDiagnosticDocumentMutationMetadata,
}

/// authorize, validate, decorate, and atomically replace the saved annotations
pub async fn save_camera_annotations<E, S>(
    admission: CameraDiagnosticMutationAdmission<'_, '_>,
    body: CameraDiagnosticJsonValue,
    effects: &E,
    status: S,
) -> Result<CameraDiagnosticDocumentMutationResponse, E::MutationError>
where
    E: CameraDiagnosticDocumentMutationEffects,
    S: FnOnce() -> WsfStatus,
{
    // preserve the parent owner middleware before validation or repository effects
    if let Some(response) =
        owner_rejection(admission.authorizer, admission.user, effects, status).await
    {
        return Ok(response);
    }
    let rate_admission = admit_owner_debugger(admission.limits, admission.rate);
    // the AI-router limiter and then debugger limiter run before this handler
    if !rate_admission.admitted {
        return Ok(rate_limited(rate_admission.headers));
    }
    let rate_headers = rate_admission.headers;
    // reject the exact current source predicate before attempting a write
    if !is_camera_detection_areas_config(&body) {
        return Ok(validation_error(
            "Invalid camera detection config",
            rate_headers,
        ));
    }
    let payload = with_annotation_source(body);
    let file = effects
        .write_document(CameraDiagnosticWritableDocument::Annotations, payload)
        .await?;
    Ok(saved(file, rate_headers))
}

/// authorize, validate against current documents, stamp, and atomically replace labels
pub async fn save_camera_benchmark_labels<E, S>(
    admission: CameraDiagnosticMutationAdmission<'_, '_>,
    body: CameraDiagnosticJsonValue,
    effects: &E,
    status: S,
) -> Result<CameraDiagnosticDocumentMutationResponse, E::MutationError>
where
    E: CameraDiagnosticDocumentMutationEffects,
    S: FnOnce() -> WsfStatus,
{
    // preserve the parent owner middleware before validation-document reads
    if let Some(response) =
        owner_rejection(admission.authorizer, admission.user, effects, status).await
    {
        return Ok(response);
    }
    let rate_admission = admit_owner_debugger(admission.limits, admission.rate);
    // both independently instantiated owner limiters precede the debugger handler
    if !rate_admission.admitted {
        return Ok(rate_limited(rate_admission.headers));
    }
    let rate_headers = rate_admission.headers;
    // the source checks the outer labels shape before reading either validation document
    if object_field(body.as_object(), "frames")
        .and_then(CameraDiagnosticJsonValue::as_object)
        .is_none()
    {
        return Ok(validation_error(
            "Expected benchmark labels with a frames object",
            rate_headers,
        ));
    }
    let inputs = effects.benchmark_inputs().await?;
    // retain the source's first ordered validation failure
    if let Err(error) = validate_benchmark_labels(&body, &inputs) {
        return Ok(validation_error(error, rate_headers));
    }
    let timestamp = effects.now_iso8601();
    let payload = with_benchmark_metadata(body, timestamp);
    let file = effects
        .write_document(CameraDiagnosticWritableDocument::BenchmarkLabels, payload)
        .await?;
    Ok(saved(file, rate_headers))
}

/// authorize with the existing owner cache and construct only a terminal rejection
async fn owner_rejection<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: S,
) -> Option<CameraDiagnosticDocumentMutationResponse>
where
    E: CameraDiagnosticDocumentMutationEffects,
    S: FnOnce() -> WsfStatus,
{
    // successful authorization must not sample final WSF status
    let OwnerRouteDecision::Respond(error) = authorize_owner(authorizer, user, effects).await
    else {
        return None;
    };
    let message = match error.status {
        403 => "Administrator access required",
        503 => "Administrator identity verification unavailable",
        _ => "internal_error",
    };
    Some(CameraDiagnosticDocumentMutationResponse {
        body: CameraDiagnosticDocumentMutationBody::OwnerError {
            error: message,
            wsf_status: status(),
        },
        metadata: metadata(error.status, Some("noindex, noarchive"), Vec::new()),
    })
}

/// account for the actual owner AI router followed by its debugger router
fn admit_owner_debugger(
    limits: &CameraDiagnosticRateLimits,
    input: CameraDiagnosticRateInput,
) -> CameraDiagnosticRateAdmission {
    limits.admit(
        CameraDiagnosticRatePath::OwnerDebugger,
        input.partition,
        input.now_ms,
        input.partition_digest,
    )
}

/// reproduce the existing editable-camera shape predicate without normalizing the payload
pub fn is_camera_detection_areas_config(value: &CameraDiagnosticJsonValue) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    // preserve the source's exact required document literals and arrays
    if !matches!(object_field(Some(object), "schemaVersion"), Some(CameraDiagnosticJsonValue::Number(value)) if *value == 2.0)
        || !matches!(object_field(Some(object), "coordinateSpace"), Some(CameraDiagnosticJsonValue::String(value)) if value == "normalized-image")
        || !matches!(object_field(Some(object), "origin"), Some(CameraDiagnosticJsonValue::String(value)) if value == "top-left")
        || !string_array(object_field(Some(object), "cameraIds"))
        || !string_array(object_field(Some(object), "reviewedCameraIds"))
    {
        return false;
    }
    let Some(cameras) =
        object_field(Some(object), "cameras").and_then(CameraDiagnosticJsonValue::as_object)
    else {
        return false;
    };
    let Some(camera_ids) =
        object_field(Some(object), "cameraIds").and_then(CameraDiagnosticJsonValue::as_array)
    else {
        return false;
    };
    // validate only camera IDs selected by the source document inventory
    camera_ids.iter().all(|camera_id| {
        let CameraDiagnosticJsonValue::String(camera_id) = camera_id else {
            return false;
        };
        object_field(Some(cameras), camera_id).is_some_and(is_detection_camera)
    })
}

/// reproduce the current camera-entry predicate while preserving extra fields
fn is_detection_camera(value: &CameraDiagnosticJsonValue) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let required_strings = ["terminal", "terminalId", "displayName", "title", "imageUrl"];
    // each current identity/display field is required to be a string
    if !required_strings.iter().all(|key| {
        matches!(
            object_field(Some(object), key),
            Some(CameraDiagnosticJsonValue::String(_))
        )
    }) || !required_bool(object, "reviewed")
        || !required_bool(object, "requiresDaylightReview")
    {
        return false;
    }
    let Some(frame_size) =
        object_field(Some(object), "frameSize").and_then(CameraDiagnosticJsonValue::as_object)
    else {
        return false;
    };
    // source accepts positive numeric dimensions and finite JSON decoding owns number syntax
    if !positive_number(frame_size, "width") || !positive_number(frame_size, "height") {
        return false;
    }
    if !area_array(object_field(Some(object), "allowedAreas"))
        || !area_array(object_field(Some(object), "excludedAreas"))
        || !string_array(object_field(Some(object), "excludedAreaNotes"))
    {
        return false;
    }
    // detectionEnabled is optional but must be boolean when present
    object_field(Some(object), "detectionEnabled")
        .is_none_or(|value| matches!(value, CameraDiagnosticJsonValue::Bool(_)))
}

/// reproduce one configured polygon predicate
fn is_detection_area(value: &CameraDiagnosticJsonValue) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    // IDs and labels must remain nonblank after the source's JavaScript trim
    if !nonblank_string(object, "id")
        || !nonblank_string(object, "label")
        || !matches!(
            object_field(Some(object), "type"),
            Some(CameraDiagnosticJsonValue::String(_))
        )
    {
        return false;
    }
    let Some(points) =
        object_field(Some(object), "polygon").and_then(CameraDiagnosticJsonValue::as_array)
    else {
        return false;
    };
    // every normalized polygon contains at least three two-number points
    points.len() >= 3 && points.iter().all(is_detection_point)
}

/// reproduce one finite normalized point predicate
fn is_detection_point(value: &CameraDiagnosticJsonValue) -> bool {
    let Some(point) = value.as_array() else {
        return false;
    };
    // the source requires exactly two finite coordinates in the inclusive unit interval
    point.len() == 2
        && point.iter().all(|coordinate| {
            matches!(coordinate, CameraDiagnosticJsonValue::Number(value) if value.is_finite() && (0.0..=1.0).contains(value))
        })
}

/// validate benchmark labels in the request's source property order
fn validate_benchmark_labels(
    body: &CameraDiagnosticJsonValue,
    inputs: &CameraDiagnosticBenchmarkInputs,
) -> Result<(), String> {
    let frames = object_field(body.as_object(), "frames")
        .and_then(CameraDiagnosticJsonValue::as_object)
        .expect("benchmark envelope checked before validation inputs");
    // retain Object.entries ordering so the first error matches the source handler
    for (frame_id, value) in frames {
        let Some(frame) = inputs
            .frames
            .iter()
            .find(|frame| frame.frame_id == *frame_id)
        else {
            return Err(format!("Invalid benchmark frame: {frame_id}"));
        };
        let Some(label) = value.as_object() else {
            return Err(format!("Invalid benchmark frame: {frame_id}"));
        };
        let camera_matches = matches!(
            object_field(Some(label), "cameraId"),
            Some(CameraDiagnosticJsonValue::String(camera_id)) if camera_id == &frame.camera_id
        );
        let Some(area_states) =
            object_field(Some(label), "areaStates").and_then(CameraDiagnosticJsonValue::as_object)
        else {
            return Err(format!("Invalid labels for benchmark frame: {frame_id}"));
        };
        // identity failure precedes polygon and notes validation
        if !camera_matches {
            return Err(format!("Invalid labels for benchmark frame: {frame_id}"));
        }
        let area_ids = inputs
            .camera_area_ids
            .iter()
            .find(|(camera_id, _)| camera_id == &frame.camera_id)
            .map_or(&[][..], |(_, area_ids)| area_ids.as_slice());
        // preserve the first invalid polygon key and canonical generated state vocabulary
        for (area_id, state) in area_states {
            if !area_ids.iter().any(|candidate| candidate == area_id)
                || !matches!(state, CameraDiagnosticJsonValue::String(value) if CameraAreaOccupancyState::parse(value).is_some())
            {
                return Err(format!("Invalid benchmark polygon label: {area_id}"));
            }
        }
        let valid_notes = matches!(
            object_field(Some(label), "notes"),
            Some(CameraDiagnosticJsonValue::String(notes)) if notes.encode_utf16().count() <= 1_000
        );
        // JavaScript string length is counted in UTF-16 code units
        if !valid_notes {
            return Err(format!("Invalid notes for benchmark frame: {frame_id}"));
        }
    }
    Ok(())
}

/// add or replace the source debugger marker with JavaScript assignment semantics
fn with_annotation_source(mut body: CameraDiagnosticJsonValue) -> CameraDiagnosticJsonValue {
    let object = body
        .as_object_mut()
        .expect("validated camera document must remain an object");
    let source = object_field_mut(object, "source");
    match source {
        Some(CameraDiagnosticJsonValue::Object(source)) => object_set(
            source,
            "savedBy",
            CameraDiagnosticJsonValue::String("ferry-fyi-camera-detection-debugger".into()),
        ),
        // arrays are objects in the source predicate, but named properties are not serialized
        Some(CameraDiagnosticJsonValue::Array(_)) => {}
        Some(source) => {
            *source = saved_by_object();
        }
        None => object.push(("source".into(), saved_by_object())),
    }
    body
}

/// stamp the fixed schema and injected clock after successful validation
fn with_benchmark_metadata(
    mut body: CameraDiagnosticJsonValue,
    timestamp: String,
) -> CameraDiagnosticJsonValue {
    let object = body
        .as_object_mut()
        .expect("validated benchmark labels must remain an object");
    object_set(
        object,
        "schemaVersion",
        CameraDiagnosticJsonValue::Number(1.0),
    );
    object_set(
        object,
        "updatedAt",
        CameraDiagnosticJsonValue::String(timestamp),
    );
    body
}

/// construct the source debugger marker object
fn saved_by_object() -> CameraDiagnosticJsonValue {
    CameraDiagnosticJsonValue::Object(vec![(
        "savedBy".into(),
        CameraDiagnosticJsonValue::String("ferry-fyi-camera-detection-debugger".into()),
    )])
}

/// replace an existing field in place or append a new ECMAScript property
fn object_set(
    object: &mut Vec<(String, CameraDiagnosticJsonValue)>,
    key: &str,
    value: CameraDiagnosticJsonValue,
) {
    // decoded objects contain unique keys and replacement preserves property position
    if let Some((_, current)) = object.iter_mut().find(|(candidate, _)| candidate == key) {
        *current = value;
    } else {
        object.push((key.into(), value));
    }
}

/// borrow one exact object field
fn object_field<'value>(
    object: Option<&'value [(String, CameraDiagnosticJsonValue)]>,
    key: &str,
) -> Option<&'value CameraDiagnosticJsonValue> {
    object?
        .iter()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, value)| value)
}

/// mutably borrow one exact object field
fn object_field_mut<'value>(
    object: &'value mut [(String, CameraDiagnosticJsonValue)],
    key: &str,
) -> Option<&'value mut CameraDiagnosticJsonValue> {
    object
        .iter_mut()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, value)| value)
}

impl CameraDiagnosticJsonValue {
    /// borrow an object without accepting an array
    fn as_object(&self) -> Option<&[(String, Self)]> {
        let Self::Object(value) = self else {
            return None;
        };
        Some(value)
    }

    /// mutably borrow an object without accepting an array
    fn as_object_mut(&mut self) -> Option<&mut Vec<(String, Self)>> {
        let Self::Object(value) = self else {
            return None;
        };
        Some(value)
    }

    /// borrow an array without accepting an object
    fn as_array(&self) -> Option<&[Self]> {
        let Self::Array(value) = self else {
            return None;
        };
        Some(value)
    }
}

/// require one present boolean property
fn required_bool(object: &[(String, CameraDiagnosticJsonValue)], key: &str) -> bool {
    matches!(
        object_field(Some(object), key),
        Some(CameraDiagnosticJsonValue::Bool(_))
    )
}

/// require one positive numeric property
fn positive_number(object: &[(String, CameraDiagnosticJsonValue)], key: &str) -> bool {
    matches!(object_field(Some(object), key), Some(CameraDiagnosticJsonValue::Number(value)) if *value > 0.0)
}

/// require a present string that remains nonempty after JavaScript-compatible whitespace trimming
fn nonblank_string(object: &[(String, CameraDiagnosticJsonValue)], key: &str) -> bool {
    matches!(object_field(Some(object), key), Some(CameraDiagnosticJsonValue::String(value)) if !value.trim().is_empty())
}

/// validate a string-only array
fn string_array(value: Option<&CameraDiagnosticJsonValue>) -> bool {
    value
        .and_then(CameraDiagnosticJsonValue::as_array)
        .is_some_and(|values| {
            values
                .iter()
                .all(|value| matches!(value, CameraDiagnosticJsonValue::String(_)))
        })
}

/// validate an area-only array
fn area_array(value: Option<&CameraDiagnosticJsonValue>) -> bool {
    value
        .and_then(CameraDiagnosticJsonValue::as_array)
        .is_some_and(|values| values.iter().all(is_detection_area))
}

/// construct one raw success response
fn saved(
    file: String,
    rate_headers: Vec<Draft8Headers>,
) -> CameraDiagnosticDocumentMutationResponse {
    CameraDiagnosticDocumentMutationResponse {
        body: CameraDiagnosticDocumentMutationBody::Saved { file },
        metadata: metadata(200, None, rate_headers),
    }
}

/// construct one raw validation response
fn validation_error(
    error: impl Into<String>,
    rate_headers: Vec<Draft8Headers>,
) -> CameraDiagnosticDocumentMutationResponse {
    CameraDiagnosticDocumentMutationResponse {
        body: CameraDiagnosticDocumentMutationBody::ValidationError {
            error: error.into(),
        },
        metadata: metadata(400, None, rate_headers),
    }
}

/// construct the installed raw limiter refusal after its ordered header accounting
fn rate_limited(rate_headers: Vec<Draft8Headers>) -> CameraDiagnosticDocumentMutationResponse {
    CameraDiagnosticDocumentMutationResponse {
        body: CameraDiagnosticDocumentMutationBody::RateLimitError,
        metadata: metadata(429, None, rate_headers),
    }
}

/// retain the global API no-store policy and owner-only rejection robots metadata
fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
    rate_headers: Vec<Draft8Headers>,
) -> CameraDiagnosticDocumentMutationMetadata {
    CameraDiagnosticDocumentMutationMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        rate_headers,
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
