//! Pure ordinary camera image and detector transport contracts.

use crate::{
    api::admin_operations_route::AdminOperationName,
    contract::{
        CAMERA_LINE_DETECTION_CAMERA_IDS, CameraDetectionCameraConfig, VehicleDetection,
        camera_detection_areas_config, camera_line_detection_mask,
    },
};

use super::{
    camera_detection_projection::{
        DetectorJsonValue, DetectorResponseError, parse_detector_response,
    },
    camera_line_detection_refresh::{
        CAMERA_LINE_DETECTION_REQUEST_TIMEOUT_MS, CameraLineDetectionFailurePhase,
    },
};

pub const CAMERA_LINE_DETECTION_IMAGE_DEFAULT_CONTENT_TYPE: &str = "image/jpeg";
pub const CAMERA_LINE_DETECTION_DETECTOR_DEFAULT_CONTENT_TYPE: &str = "application/octet-stream";

/// preserve the source's implicit image GET and explicit detector POST.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraLineDetectionHttpMethod {
    DefaultGet,
    Post,
}

/// keep fixed timeout and retry behavior visible without executing transport.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraLineDetectionTransportPolicy {
    pub detector_header_timeout_ms: i64,
    pub image_header_timeout_ms: i64,
    pub retries: u8,
}

pub const CAMERA_LINE_DETECTION_TRANSPORT_POLICY: CameraLineDetectionTransportPolicy =
    CameraLineDetectionTransportPolicy {
        detector_header_timeout_ms: CAMERA_LINE_DETECTION_REQUEST_TIMEOUT_MS,
        image_header_timeout_ms: CAMERA_LINE_DETECTION_REQUEST_TIMEOUT_MS,
        retries: 0,
    };

/// reject an unrelated operation, inactive camera, or internally inconsistent catalog.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraLineDetectionTransportSelectionError {
    CatalogMismatch,
    UnknownCamera,
    UnsupportedOperation,
}

/// identify the two exact HTTP status failures emitted by the source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraLineDetectionHttpError {
    Detector { status: u16 },
    Image { status: u16 },
}

impl CameraLineDetectionHttpError {
    /// return the exact current source error string.
    pub fn source_message(self) -> String {
        match self {
            Self::Detector { status } => format!("Detector HTTP {status}"),
            Self::Image { status } => format!("Image HTTP {status}"),
        }
    }
}

/// identify endpoint absence only after image completion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DetectorEndpointMissing;

impl DetectorEndpointMissing {
    /// return the exact current source error string.
    pub const fn source_message(self) -> &'static str {
        "CAR_DETECTION_ENDPOINT is not configured"
    }
}

/// hold one exact generated camera and provider mask without fallback lookup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraLineDetectionTransportTarget {
    camera_id: &'static str,
    config: &'static CameraDetectionCameraConfig,
    detector_mask: &'static str,
}

impl CameraLineDetectionTransportTarget {
    /// return the canonical camera identifier.
    pub const fn camera_id(self) -> &'static str {
        self.camera_id
    }

    /// return the canonical source image URL.
    pub fn image_url(self) -> &'static str {
        self.config.image_url.as_str()
    }

    /// return the exact pre-serialized detector mask bytes.
    pub const fn detector_mask(self) -> &'static str {
        self.detector_mask
    }

    /// construct the source's implicit GET request without starting it.
    pub const fn image_request(self) -> CameraLineDetectionImageRequest {
        CameraLineDetectionImageRequest { target: self }
    }
}

/// select only the ordinary operation and current generated active roster.
pub fn select_camera_line_detection_transport(
    operation: AdminOperationName,
    camera_id: &str,
) -> Result<CameraLineDetectionTransportTarget, CameraLineDetectionTransportSelectionError> {
    // openai and unrelated operations cannot reuse this provider port
    if operation != AdminOperationName::CameraLineDetectionRefresh {
        return Err(CameraLineDetectionTransportSelectionError::UnsupportedOperation);
    }
    let Some(camera_id) = CAMERA_LINE_DETECTION_CAMERA_IDS
        .iter()
        .copied()
        .find(|candidate| *candidate == camera_id)
    else {
        return Err(CameraLineDetectionTransportSelectionError::UnknownCamera);
    };
    let catalog = camera_detection_areas_config();
    let Some(config) = catalog.cameras.get(camera_id) else {
        return Err(CameraLineDetectionTransportSelectionError::CatalogMismatch);
    };
    let Some(detector_mask) = camera_line_detection_mask(camera_id) else {
        return Err(CameraLineDetectionTransportSelectionError::CatalogMismatch);
    };
    Ok(CameraLineDetectionTransportTarget {
        camera_id,
        config,
        detector_mask,
    })
}

/// describe one image-header request before any provider call.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use = "the image request must be handed to transport or intentionally discarded"]
pub struct CameraLineDetectionImageRequest {
    target: CameraLineDetectionTransportTarget,
}

impl CameraLineDetectionImageRequest {
    /// preserve the default fetch method rather than synthesizing a header map.
    pub const fn method(&self) -> CameraLineDetectionHttpMethod {
        CameraLineDetectionHttpMethod::DefaultGet
    }

    /// return the exact source URL.
    pub fn url(&self) -> &'static str {
        self.target.config.image_url.as_str()
    }

    /// bound only the image response-header wait.
    pub const fn header_timeout_ms(&self) -> i64 {
        CAMERA_LINE_DETECTION_TRANSPORT_POLICY.image_header_timeout_ms
    }

    /// classify already-observed headers before permitting a body read.
    pub fn observe_headers(
        self,
        status: u16,
        content_type: Option<String>,
    ) -> Result<CameraLineDetectionImageBodyRead, CameraLineDetectionHttpError> {
        // fetch Response.ok admits only the inclusive 200 through 299 range
        if !(200..300).contains(&status) {
            return Err(CameraLineDetectionHttpError::Image { status });
        }
        Ok(CameraLineDetectionImageBodyRead {
            content_type: content_type
                .unwrap_or_else(|| CAMERA_LINE_DETECTION_IMAGE_DEFAULT_CONTENT_TYPE.to_owned()),
            target: self.target,
        })
    }
}

/// retain header-derived context while the untimed image body is read.
#[derive(Debug, PartialEq)]
#[must_use = "the image body read must settle before detector selection"]
pub struct CameraLineDetectionImageBodyRead {
    content_type: String,
    target: CameraLineDetectionTransportTarget,
}

impl CameraLineDetectionImageBodyRead {
    /// expose the source header or absent-header default.
    pub fn content_type(&self) -> &str {
        &self.content_type
    }

    /// complete only from already-read image bytes.
    pub fn complete(self, image: Vec<u8>) -> CameraLineDetectorContext {
        CameraLineDetectorContext {
            content_type: self.content_type,
            image,
            target: self.target,
        }
    }

    /// preserve one image-body read failure without advancing to detection.
    pub fn fail<E>(self, error: E) -> CameraLineDetectionBodyReadFailure<E> {
        let _ = self;
        CameraLineDetectionBodyReadFailure {
            error,
            phase: CameraLineDetectionFailurePhase::Image,
        }
    }
}

/// retain exact image bytes and metadata after the image-body boundary.
#[derive(Debug, PartialEq)]
#[must_use = "completed image context must select injected or endpoint detection"]
pub struct CameraLineDetectorContext {
    content_type: String,
    image: Vec<u8>,
    target: CameraLineDetectionTransportTarget,
}

impl CameraLineDetectorContext {
    /// return the exact camera identifier.
    pub const fn camera_id(&self) -> &'static str {
        self.target.camera_id
    }

    /// return the response content type before detector defaulting.
    pub fn content_type(&self) -> &str {
        &self.content_type
    }

    /// return the already-read image bytes.
    pub fn image(&self) -> &[u8] {
        &self.image
    }

    /// return the canonical image URL.
    pub fn image_url(&self) -> &'static str {
        self.target.config.image_url.as_str()
    }

    /// choose injected detection first, otherwise require one truthy endpoint.
    pub fn prepare_detector<'a>(
        self,
        configuration: CameraLineDetectorConfiguration<'a>,
    ) -> Result<CameraLineDetectorDispatch<'a>, DetectorEndpointMissing> {
        // injected detectors are untimed and do not require endpoint configuration
        if configuration.injected {
            return Ok(CameraLineDetectorDispatch::Injected(
                CameraLineInjectedDetectorInput { context: self },
            ));
        }
        let Some(endpoint) = configuration.endpoint.filter(|value| !value.is_empty()) else {
            return Err(DetectorEndpointMissing);
        };
        let content_type = if self.content_type.is_empty() {
            CAMERA_LINE_DETECTION_DETECTOR_DEFAULT_CONTENT_TYPE.to_owned()
        } else {
            self.content_type
        };
        Ok(CameraLineDetectorDispatch::Endpoint(
            CameraLineDetectionDetectorRequest {
                body: self.image,
                content_type,
                endpoint,
                target: self.target,
            },
        ))
    }
}

/// preserve injected-first selection without reading environment variables here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraLineDetectorConfiguration<'a> {
    endpoint: Option<&'a str>,
    injected: bool,
}

impl<'a> CameraLineDetectorConfiguration<'a> {
    /// select an injected detector and ignore endpoint absence.
    pub const fn injected(endpoint: Option<&'a str>) -> Self {
        Self {
            endpoint,
            injected: true,
        }
    }

    /// select endpoint detection from already-read configuration.
    pub const fn endpoint(endpoint: Option<&'a str>) -> Self {
        Self {
            endpoint,
            injected: false,
        }
    }
}

/// distinguish untimed injected work from one timed endpoint request.
#[derive(Debug, PartialEq)]
#[must_use = "the selected detector path must settle exactly once"]
pub enum CameraLineDetectorDispatch<'a> {
    Endpoint(CameraLineDetectionDetectorRequest<'a>),
    Injected(CameraLineInjectedDetectorInput),
}

/// pass exact image context to an injected detector without endpoint timing.
#[derive(Debug, PartialEq)]
#[must_use = "injected detector input must be handed off or intentionally discarded"]
pub struct CameraLineInjectedDetectorInput {
    context: CameraLineDetectorContext,
}

impl CameraLineInjectedDetectorInput {
    /// return the exact camera identifier.
    pub const fn camera_id(&self) -> &'static str {
        self.context.camera_id()
    }

    /// return the original content type without endpoint defaulting.
    pub fn content_type(&self) -> &str {
        self.context.content_type()
    }

    /// return the exact image bytes.
    pub fn image(&self) -> &[u8] {
        self.context.image()
    }

    /// return the canonical image URL.
    pub fn image_url(&self) -> &'static str {
        self.context.image_url()
    }
}

/// describe the exact detector POST after image completion.
#[derive(Debug, PartialEq)]
#[must_use = "the detector request must be handed to transport or intentionally discarded"]
pub struct CameraLineDetectionDetectorRequest<'a> {
    body: Vec<u8>,
    content_type: String,
    endpoint: &'a str,
    target: CameraLineDetectionTransportTarget,
}

impl CameraLineDetectionDetectorRequest<'_> {
    /// preserve the source's explicit POST method.
    pub const fn method(&self) -> CameraLineDetectionHttpMethod {
        CameraLineDetectionHttpMethod::Post
    }

    /// bound only the detector response-header wait.
    pub const fn header_timeout_ms(&self) -> i64 {
        CAMERA_LINE_DETECTION_TRANSPORT_POLICY.detector_header_timeout_ms
    }

    /// return the already-read image bytes as the exact request body.
    pub fn body(&self) -> &[u8] {
        &self.body
    }

    /// return the exact configured endpoint.
    pub const fn url(&self) -> &str {
        self.endpoint
    }

    /// return headers in current source construction order.
    pub fn headers(&self) -> [(&'static str, &str); 4] {
        [
            ("Content-Type", &self.content_type),
            ("X-Camera-Id", self.target.camera_id),
            ("X-Detection-Areas", self.target.detector_mask),
            ("X-Image-Url", self.target.config.image_url.as_str()),
        ]
    }

    /// classify already-observed headers before permitting a json body read.
    pub fn observe_headers(
        self,
        status: u16,
    ) -> Result<CameraLineDetectionJsonBodyRead, CameraLineDetectionHttpError> {
        // fetch Response.ok admits only the inclusive 200 through 299 range
        if !(200..300).contains(&status) {
            return Err(CameraLineDetectionHttpError::Detector { status });
        }
        Ok(CameraLineDetectionJsonBodyRead {
            camera_id: self.target.camera_id,
        })
    }
}

/// retain only the identity needed while untimed json decoding completes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[must_use = "the detector json body must settle before completion"]
pub struct CameraLineDetectionJsonBodyRead {
    camera_id: &'static str,
}

impl CameraLineDetectionJsonBodyRead {
    /// return the exact camera identifier.
    pub const fn camera_id(self) -> &'static str {
        self.camera_id
    }

    /// validate one already-decoded detector body through the accepted projection.
    pub fn complete(
        self,
        body: &DetectorJsonValue,
    ) -> Result<Vec<VehicleDetection>, DetectorResponseError> {
        let _ = self;
        parse_detector_response(body)
    }

    /// preserve one detector-json read failure without parsing a partial body.
    pub fn fail<E>(self, error: E) -> CameraLineDetectionBodyReadFailure<E> {
        let _ = self;
        CameraLineDetectionBodyReadFailure {
            error,
            phase: CameraLineDetectionFailurePhase::Detector,
        }
    }
}

/// retain caller error custody at the exact untimed body-read phase.
#[derive(Debug, Eq, PartialEq)]
pub struct CameraLineDetectionBodyReadFailure<E> {
    pub error: E,
    pub phase: CameraLineDetectionFailurePhase,
}

/// return the exact source text for one decoded detector body failure.
pub const fn detector_response_error_message(error: DetectorResponseError) -> &'static str {
    match error {
        DetectorResponseError::MalformedDetection { .. } => {
            "Detector response contains malformed detection"
        }
        DetectorResponseError::MissingDetections => "Detector response missing detections array",
        DetectorResponseError::DetectionsNotArray => {
            "Detector response detections must be an array"
        }
    }
}

#[cfg(test)]
#[path = "camera_line_detection_transport_tests.rs"]
mod tests;
