//! Build one manual AI crop preview from the current saved camera annotations.
//!
//! Physical config reads, image preparation, and SHA-256 stay behind held ports.
//! The service never reaches a provider or diagnostic-history owner.

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::future::Future;
use std::collections::HashSet;

use crate::contract::{CameraDetectionAreasConfig, CameraDetectionCameraConfig};

use super::camera_diagnostic_document_mutation::CameraDiagnosticJsonValue;

/// Match the source default timeout when the caller supplies no cancellation signal.
pub const CAMERA_AI_CROP_PREPARATION_TIMEOUT_MS: u64 = 15_000;

/// Retain the typed current document and exact `JSON.stringify(saved)` projection together.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraAiSavedCropConfig {
    pub config: CameraDetectionAreasConfig,
    pub saved_config_json: Option<String>,
}

/// Carry only definition fields consumed by the existing image preprocessor owner.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraAiCropPreparationRequest {
    pub camera_id: String,
    pub config: CameraDetectionCameraConfig,
}

/// Preserve source bytes until the application service constructs the public base64 evidence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraAiCropSourceEvidence {
    pub bytes: Vec<u8>,
    pub content_type: String,
}

/// Preserve the validated preprocessor object in ECMAScript own-key order.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraAiPreparedCrop {
    pub source: Option<CameraAiCropSourceEvidence>,
    pub image: Vec<(String, CameraDiagnosticJsonValue)>,
}

/// Return browser-safe source evidence without retaining the fetched byte buffer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraAiCropPreviewSource {
    pub image_base64: String,
    pub content_type: String,
}

/// Preserve the exact manual-preview result, including extra validated prepared-image fields.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraAiCropServicePreview {
    pub camera_id: String,
    pub annotation_digest: String,
    pub saved_config_json: String,
    pub source: CameraAiCropPreviewSource,
    pub prepared: Vec<(String, CameraDiagnosticJsonValue)>,
}

/// Hold every physical or implementation-specific operation outside the application service.
pub trait CameraAiCropServiceEffects {
    type ReadError: Send;
    type PreparationError: Send;

    /// Read and validate the current saved document while retaining its selected raw projection.
    fn read_saved_config(
        &mut self,
        camera_id: &str,
    ) -> impl Future<Output = Result<CameraAiSavedCropConfig, Self::ReadError>> + Send;

    /// Fetch and preprocess one proven definition without calling the model provider.
    fn prepare(
        &mut self,
        request: &CameraAiCropPreparationRequest,
        timeout_ms: u64,
    ) -> impl Future<Output = Result<CameraAiPreparedCrop, Self::PreparationError>> + Send;

    /// Hash the exact UTF-8 saved camera JSON with the retained SHA-256 implementation.
    fn sha256_hex(&mut self, value: &str) -> String;
}

/// Separate source-fixed diagnostic failures from an injected preprocessor failure.
#[derive(Debug, PartialEq)]
pub enum CameraAiCropServiceError<E> {
    SavedAnnotationsUnavailable,
    SavedAnnotationsInvalid,
    NoSavedTargetPolygons,
    Preparation(E),
    SourcePreviewUnavailable,
}

impl<E> CameraAiCropServiceError<E> {
    /// Return the fixed diagnostic-store status where the source owns one.
    pub const fn status(&self) -> Option<u16> {
        match self {
            Self::SavedAnnotationsUnavailable
            | Self::SavedAnnotationsInvalid
            | Self::NoSavedTargetPolygons => Some(422),
            Self::SourcePreviewUnavailable => Some(503),
            Self::Preparation(_) => None,
        }
    }

    /// Return the exact fixed diagnostic-store message where the source owns one.
    pub const fn message(&self) -> Option<&'static str> {
        match self {
            Self::SavedAnnotationsUnavailable => Some("Saved camera annotations are unavailable"),
            Self::SavedAnnotationsInvalid => Some("Saved camera annotations are invalid"),
            Self::NoSavedTargetPolygons => Some("This camera has no saved target polygons"),
            Self::SourcePreviewUnavailable => Some("Source preview evidence is unavailable"),
            Self::Preparation(_) => None,
        }
    }
}

/// Prepare one saved camera without provider calls or diagnostic-history mutation.
pub async fn create_camera_ai_crop_preview<E: CameraAiCropServiceEffects>(
    camera_id: &str,
    effects: &mut E,
) -> Result<CameraAiCropServicePreview, CameraAiCropServiceError<E::PreparationError>> {
    let saved = effects
        .read_saved_config(camera_id)
        .await
        .map_err(|_| CameraAiCropServiceError::SavedAnnotationsUnavailable)?;
    // reject duplicate or internally inconsistent identities before image acquisition
    if !valid_saved_identities(&saved.config) {
        return Err(CameraAiCropServiceError::SavedAnnotationsInvalid);
    }
    let Some(camera) = saved.config.cameras.get(camera_id) else {
        return Err(CameraAiCropServiceError::NoSavedTargetPolygons);
    };
    // membership and a nonempty target are both required even when the camera is disabled
    if !saved
        .config
        .camera_ids
        .iter()
        .any(|entry| entry == camera_id)
        || camera.allowed_areas.is_empty()
    {
        return Err(CameraAiCropServiceError::NoSavedTargetPolygons);
    }
    let Some(saved_config_json) = saved.saved_config_json else {
        return Err(CameraAiCropServiceError::SavedAnnotationsInvalid);
    };
    let mut preparation_config = camera.clone();
    preparation_config.reviewed = true;
    preparation_config.detection_enabled = Some(true);
    let request = CameraAiCropPreparationRequest {
        camera_id: camera_id.into(),
        config: preparation_config,
    };
    let frame = effects
        .prepare(&request, CAMERA_AI_CROP_PREPARATION_TIMEOUT_MS)
        .await
        .map_err(CameraAiCropServiceError::Preparation)?;
    let Some(source) = frame.source else {
        return Err(CameraAiCropServiceError::SourcePreviewUnavailable);
    };
    let annotation_digest = effects.sha256_hex(&saved_config_json);
    Ok(CameraAiCropServicePreview {
        camera_id: camera_id.into(),
        annotation_digest,
        saved_config_json,
        source: CameraAiCropPreviewSource {
            image_base64: encode_base64(&source.bytes),
            content_type: source.content_type,
        },
        prepared: frame.image,
    })
}

/// Match the source duplicate checks after the typed reader proves the JSON schema.
fn valid_saved_identities(config: &CameraDetectionAreasConfig) -> bool {
    let mut camera_ids = HashSet::with_capacity(config.camera_ids.len());
    // inspect only configured camera ids in their saved order
    for camera_id in &config.camera_ids {
        // duplicate configured identities or missing typed entries invalidate the document
        if !camera_ids.insert(camera_id.as_str()) {
            return false;
        }
        let Some(camera) = config.cameras.get(camera_id) else {
            return false;
        };
        let mut area_ids = HashSet::with_capacity(camera.allowed_areas.len());
        // duplicate allowed-area identities invalidate their configured camera
        for area in &camera.allowed_areas {
            if !area_ids.insert(area.id.as_str()) {
                return false;
            }
        }
    }
    true
}

/// Encode source bytes with the exact standard padded base64 alphabet used by Buffer.
fn encode_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    // encode complete triples before the final padded group
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        encoded.push(ALPHABET[(first >> 2) as usize] as char);
        encoded.push(ALPHABET[(((first & 0x03) << 4) | (second >> 4)) as usize] as char);
        // pad the absent second and third bytes exactly like Node Buffer
        if chunk.len() > 1 {
            encoded.push(ALPHABET[(((second & 0x0f) << 2) | (third >> 6)) as usize] as char);
        } else {
            encoded.push('=');
        }
        if chunk.len() > 2 {
            encoded.push(ALPHABET[(third & 0x3f) as usize] as char);
        } else {
            encoded.push('=');
        }
    }
    encoded
}

#[cfg(test)]
#[path = "camera_ai_crop_service_tests.rs"]
mod tests;
