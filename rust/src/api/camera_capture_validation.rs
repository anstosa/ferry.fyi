//! Validate one camera capture request before its recorder service receives ownership.
//!
//! JSON shape and numeric bounds are resolved before the single held saved-config read.

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::future::Future;

use crate::{
    contract::CameraDetectionAreasConfig, http::js_safe_integer::trim_js,
    ssr::snapshot_scalars::js_number_text,
};

use super::{
    camera_capture_mutation::CameraCaptureRunRequest,
    camera_diagnostic_document_mutation::CameraDiagnosticJsonValue,
};

/// The retained saved-annotation reader; its adapter owns file parsing and validation.
pub trait CameraCaptureValidationEffects {
    type Error: Send;

    /// Read the current typed saved annotation document after request-only validation.
    fn read_saved_config(
        &self,
    ) -> impl Future<Output = Result<CameraDetectionAreasConfig, Self::Error>> + Send;
}

/// Preserve exact validation messages separately from a saved-config read failure.
#[derive(Debug, PartialEq)]
pub enum CameraCaptureValidationError<E> {
    Validation(String),
    SavedConfig(E),
    ScalarProjection,
}

/// Request facts proven without reading the saved camera configuration.
struct CameraCaptureCandidate {
    camera_ids: Vec<String>,
    duration_seconds: f64,
    image_limit: f64,
    interval_seconds: f64,
    session_id: String,
}

/// Validate request-only fields, then bind every camera to current saved eligibility.
pub async fn validate_camera_capture_request<E: CameraCaptureValidationEffects>(
    payload: &CameraDiagnosticJsonValue,
    effects: &E,
) -> Result<CameraCaptureRunRequest, CameraCaptureValidationError<E::Error>> {
    let candidate = validate_candidate(payload).map_err(|error| match error {
        CandidateError::Validation(message) => CameraCaptureValidationError::Validation(message),
        CandidateError::ScalarProjection => CameraCaptureValidationError::ScalarProjection,
    })?;
    let config = effects
        .read_saved_config()
        .await
        .map_err(CameraCaptureValidationError::SavedConfig)?;
    // preserve source camera order while checking every deduplicated request identity
    for camera_id in &candidate.camera_ids {
        let eligible = config.cameras.get(camera_id).is_some_and(|camera| {
            camera.reviewed
                && camera.detection_enabled != Some(false)
                && !camera.allowed_areas.is_empty()
        });
        // one unavailable camera rejects the entire request in request order
        if !eligible {
            return Err(validation(format!(
                "Camera is not enabled for detection: {camera_id}"
            )));
        }
    }
    Ok(CameraCaptureRunRequest {
        camera_ids: candidate.camera_ids,
        duration_seconds: candidate.duration_seconds,
        image_limit: candidate.image_limit,
        interval_seconds: candidate.interval_seconds,
        session_id: candidate.session_id,
    })
}

/// Fail all request-only checks before acquiring the current saved document.
fn validate_candidate(
    payload: &CameraDiagnosticJsonValue,
) -> Result<CameraCaptureCandidate, CandidateError> {
    // JavaScript isObject accepts arrays but rejects null and scalar primitives
    if !matches!(
        payload,
        CameraDiagnosticJsonValue::Object(_) | CameraDiagnosticJsonValue::Array(_)
    ) {
        return Err(candidate_validation("Expected a capture run request"));
    }
    let object = match payload {
        CameraDiagnosticJsonValue::Object(entries) => Some(entries.as_slice()),
        _ => None,
    };
    let session_value = js_string(object_field(object, "sessionId"))?;
    let session_id = trim_js(&session_value).to_lowercase();
    // the source pattern admits only three-to-sixty-four canonical ASCII characters
    if !valid_session_id(&session_id) {
        return Err(candidate_validation(
            "Session id must use 3-64 lowercase letters, numbers, or hyphens",
        ));
    }
    let Some(CameraDiagnosticJsonValue::Array(camera_values)) = object_field(object, "cameraIds")
    else {
        return Err(candidate_validation("Select at least one camera"));
    };
    // the source requires a nonempty all-string list before deduplication
    if camera_values.is_empty()
        || camera_values
            .iter()
            .any(|value| !matches!(value, CameraDiagnosticJsonValue::String(_)))
    {
        return Err(candidate_validation("Select at least one camera"));
    }
    let mut camera_ids = Vec::with_capacity(camera_values.len());
    // Set retains the first occurrence of each exact string identity
    for value in camera_values {
        let CameraDiagnosticJsonValue::String(camera_id) = value else {
            unreachable!("all camera identities were checked above");
        };
        // preserve insertion order rather than sorting the requested cameras
        if !camera_ids.contains(camera_id) {
            camera_ids.push(camera_id.clone());
        }
    }
    let image_limit = bounded_integer(
        object_field(object, "imageLimit"),
        "Image limit",
        1.0,
        10_000.0,
    )?;
    let duration_seconds = bounded_integer(
        object_field(object, "durationSeconds"),
        "Time limit",
        0.0,
        31.0 * 24.0 * 60.0 * 60.0,
    )?;
    let interval_seconds = bounded_integer(
        object_field(object, "intervalSeconds"),
        "Interval",
        1.0,
        24.0 * 60.0 * 60.0,
    )?;
    // more than one requested image requires a positive run duration
    if image_limit > 1.0 && duration_seconds < 1.0 {
        return Err(candidate_validation(
            "Time limit must be positive for multiple images",
        ));
    }
    // reject a request that can exceed the source's total file ceiling
    if camera_ids.len() as f64 * image_limit > 100_000.0 {
        return Err(candidate_validation(
            "Capture run exceeds the 100,000-image safety limit",
        ));
    }
    Ok(CameraCaptureCandidate {
        camera_ids,
        duration_seconds,
        image_limit,
        interval_seconds,
        session_id,
    })
}

/// Internal validation has the same public text plus one impossible scalar formatter failure.
enum CandidateError {
    Validation(String),
    ScalarProjection,
}

/// Construct one exact public validation failure.
fn candidate_validation(message: impl Into<String>) -> CandidateError {
    CandidateError::Validation(message.into())
}

/// Construct one exact public validation failure at the final typed-config stage.
fn validation<E>(message: impl Into<String>) -> CameraCaptureValidationError<E> {
    CameraCaptureValidationError::Validation(message.into())
}

/// Read the effective decoded object property without copying its value.
fn object_field<'value>(
    object: Option<&'value [(String, CameraDiagnosticJsonValue)]>,
    key: &str,
) -> Option<&'value CameraDiagnosticJsonValue> {
    object?
        .iter()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, value)| value)
}

/// Apply the source's JSON-reachable JavaScript String conversion.
fn js_string(value: Option<&CameraDiagnosticJsonValue>) -> Result<String, CandidateError> {
    let Some(value) = value else {
        return Ok(String::new());
    };
    match value {
        CameraDiagnosticJsonValue::Null => Ok(String::new()),
        CameraDiagnosticJsonValue::Bool(value) => Ok(if *value { "true" } else { "false" }.into()),
        CameraDiagnosticJsonValue::Number(value) => js_number_text::number_to_string(*value)
            .map(|value| value.as_str().into())
            .map_err(|_| CandidateError::ScalarProjection),
        CameraDiagnosticJsonValue::String(value) => Ok(value.clone()),
        CameraDiagnosticJsonValue::Array(values) => {
            let mut output = String::new();
            // Array string conversion joins recursively converted entries with commas
            for (index, value) in values.iter().enumerate() {
                // the first entry has no preceding comma
                if index != 0 {
                    output.push(',');
                }
                output.push_str(&js_string(Some(value))?);
            }
            Ok(output)
        }
        CameraDiagnosticJsonValue::Object(_) => Ok("[object Object]".into()),
    }
}

/// Match the source capture-run identifier regular expression.
pub fn valid_session_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    (3..=64).contains(&bytes.len())
        && bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

/// Reproduce Number.isInteger plus the route's inclusive numeric bounds.
fn bounded_integer(
    value: Option<&CameraDiagnosticJsonValue>,
    label: &str,
    minimum: f64,
    maximum: f64,
) -> Result<f64, CandidateError> {
    let Some(CameraDiagnosticJsonValue::Number(value)) = value else {
        return Err(candidate_validation(format!(
            "{label} must be between {} and {}",
            minimum as u64, maximum as u64
        )));
    };
    // Number.isInteger rejects nonfinite and fractional values
    if !value.is_finite() || value.fract() != 0.0 || *value < minimum || *value > maximum {
        return Err(candidate_validation(format!(
            "{label} must be between {} and {}",
            minimum as u64, maximum as u64
        )));
    }
    Ok(*value)
}

#[cfg(test)]
#[path = "camera_capture_validation_tests.rs"]
mod tests;
