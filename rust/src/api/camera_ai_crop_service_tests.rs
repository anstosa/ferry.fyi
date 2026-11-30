use std::{
    collections::BTreeMap,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use crate::contract::{
    CameraAreaOccupancyType, CameraDetectionArea, CameraDetectionAreasConfig,
    CameraDetectionAreasConfigCoordinateSpace, CameraDetectionAreasConfigOrigin,
    CameraDetectionAreasConfigPointFormat, CameraDetectionAreasConfigSchemaVersion,
    CameraDetectionCameraConfig, CameraDetectionCameraConfigFrameSize,
};

use super::*;

const RAW: &str =
    "{\"reviewed\":false,\"detectionEnabled\":false,\"allowedAreas\":[{\"id\":\"lane-a\"}]}";
const DIGEST: &str = "f9753c2c39fc8d6d5eb73ad9da7e0b26185e5598ed1f8a619b89f76a00218e69";

/// Poll only deliberately ready inert fixture futures.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // fixture effects never yield to an executor
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Success,
    ReadFailure,
    PreparationFailure,
    MissingSource,
}

struct Effects {
    mode: Mode,
    saved: CameraAiSavedCropConfig,
    events: Vec<String>,
}

impl Effects {
    /// Construct one inert saved-config, preprocessor, and digest fixture.
    fn new(mode: Mode, saved: CameraAiSavedCropConfig) -> Self {
        Self {
            mode,
            saved,
            events: Vec::new(),
        }
    }
}

impl CameraAiCropServiceEffects for Effects {
    type ReadError = &'static str;
    type PreparationError = &'static str;

    /// Return one typed in-memory saved document and its exact raw camera projection.
    fn read_saved_config(
        &mut self,
        camera_id: &str,
    ) -> impl Future<Output = Result<CameraAiSavedCropConfig, Self::ReadError>> + Send {
        self.events.push(format!("READ {camera_id}"));
        ready(match self.mode {
            Mode::ReadFailure => Err("read failed"),
            _ => Ok(self.saved.clone()),
        })
    }

    /// Return deterministic prepared evidence without network, media, or filesystem access.
    fn prepare(
        &mut self,
        request: &CameraAiCropPreparationRequest,
        timeout_ms: u64,
    ) -> impl Future<Output = Result<CameraAiPreparedCrop, Self::PreparationError>> + Send {
        self.events.push(format!(
            "PREP {} {} {} {timeout_ms}",
            request.camera_id,
            request.config.reviewed,
            request.config.detection_enabled == Some(true)
        ));
        ready(match self.mode {
            Mode::PreparationFailure => Err("prepare failed"),
            Mode::MissingSource => Ok(prepared(None)),
            _ => Ok(prepared(Some(CameraAiCropSourceEvidence {
                bytes: vec![0, 1, 2, 253, 254, 255],
                content_type: "image/png".into(),
            }))),
        })
    }

    /// Record digest custody and return the actual fixture SHA-256 observation.
    fn sha256_hex(&mut self, value: &str) -> String {
        self.events.push(format!("DIGEST {value}"));
        DIGEST.into()
    }
}

/// Build one prepared object with the source processor's observable extra fields.
fn prepared(source: Option<CameraAiCropSourceEvidence>) -> CameraAiPreparedCrop {
    CameraAiPreparedCrop {
        source,
        image: vec![
            (
                "fingerprint".into(),
                CameraDiagnosticJsonValue::String("fixture-fingerprint".into()),
            ),
            (
                "imageBase64".into(),
                CameraDiagnosticJsonValue::String("iVBORw0KGgo=".into()),
            ),
            ("width".into(), CameraDiagnosticJsonValue::Number(10.0)),
            (
                "cameraId".into(),
                CameraDiagnosticJsonValue::String("camera-a".into()),
            ),
        ],
    }
}

/// Build one schema-proven saved document with configurable identity membership.
fn saved_config() -> CameraAiSavedCropConfig {
    let mut cameras = BTreeMap::new();
    cameras.insert("camera-a".into(), camera());
    CameraAiSavedCropConfig {
        config: CameraDetectionAreasConfig {
            camera_ids: vec!["camera-a".into()],
            cameras,
            coordinate_space: CameraDetectionAreasConfigCoordinateSpace::NormalizedImage,
            origin: CameraDetectionAreasConfigOrigin::TopLeft,
            point_format: CameraDetectionAreasConfigPointFormat,
            reviewed_camera_ids: Vec::new(),
            schema_version: CameraDetectionAreasConfigSchemaVersion,
            status: "draft".into(),
        },
        saved_config_json: Some(RAW.into()),
    }
}

/// Build one disabled unreviewed saved camera with an explicit polygon.
fn camera() -> CameraDetectionCameraConfig {
    CameraDetectionCameraConfig {
        allowed_areas: vec![area("lane-a")],
        detection_enabled: Some(false),
        display_name: "Fixture Camera".into(),
        excluded_area_notes: Vec::new(),
        excluded_areas: Vec::new(),
        frame_size: CameraDetectionCameraConfigFrameSize {
            height: 100.0,
            width: 200.0,
        },
        image_url: "https://images.wsdot.wa.gov/fixture.jpg".into(),
        requires_daylight_review: false,
        reviewed: false,
        terminal: "Fixture".into(),
        terminal_id: "1".into(),
        title: "Fixture Camera".into(),
    }
}

/// Build one minimal valid allowed area.
fn area(id: &str) -> CameraDetectionArea {
    CameraDetectionArea {
        id: id.into(),
        label: "Lane A".into(),
        polygon: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
        r#type: CameraAreaOccupancyType::QueueLane,
    }
}

/// Preserve raw saved JSON while forcing only the cloned preparation flags.
#[test]
fn prepares_disabled_saved_camera_without_mutating_raw_configuration() {
    let mut effects = Effects::new(Mode::Success, saved_config());
    let result = settle(create_camera_ai_crop_preview("camera-a", &mut effects)).unwrap();
    assert_eq!(result.camera_id, "camera-a");
    assert_eq!(result.annotation_digest, DIGEST);
    assert_eq!(result.saved_config_json, RAW);
    assert_eq!(result.source.image_base64, "AAEC/f7/");
    assert_eq!(result.source.content_type, "image/png");
    assert_eq!(
        result
            .prepared
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        ["fingerprint", "imageBase64", "width", "cameraId"]
    );
    assert_eq!(
        effects.events,
        [
            "READ camera-a",
            "PREP camera-a true true 15000",
            &format!("DIGEST {RAW}"),
        ]
    );
}

/// Reject duplicate configured camera and allowed-area identities before preprocessing.
#[test]
fn validates_saved_identity_uniqueness_before_preparation() {
    let mut duplicate_camera = saved_config();
    duplicate_camera.config.camera_ids.push("camera-a".into());
    let mut effects = Effects::new(Mode::Success, duplicate_camera);
    assert_eq!(
        settle(create_camera_ai_crop_preview("camera-a", &mut effects)),
        Err(CameraAiCropServiceError::SavedAnnotationsInvalid)
    );
    assert_eq!(effects.events, ["READ camera-a"]);

    let mut duplicate_area = saved_config();
    duplicate_area
        .config
        .cameras
        .get_mut("camera-a")
        .unwrap()
        .allowed_areas
        .push(area("lane-a"));
    let mut effects = Effects::new(Mode::Success, duplicate_area);
    assert_eq!(
        settle(create_camera_ai_crop_preview("camera-a", &mut effects)),
        Err(CameraAiCropServiceError::SavedAnnotationsInvalid)
    );
    assert_eq!(effects.events, ["READ camera-a"]);
}

/// Match target membership and nonempty-polygon failures after one saved read.
#[test]
fn requires_one_explicit_saved_target_polygon() {
    let mut absent = saved_config();
    absent.config.camera_ids.clear();
    let mut effects = Effects::new(Mode::Success, absent);
    assert_eq!(
        settle(create_camera_ai_crop_preview("camera-a", &mut effects)),
        Err(CameraAiCropServiceError::NoSavedTargetPolygons)
    );
    assert_eq!(effects.events, ["READ camera-a"]);

    let mut empty = saved_config();
    empty
        .config
        .cameras
        .get_mut("camera-a")
        .unwrap()
        .allowed_areas
        .clear();
    let mut effects = Effects::new(Mode::Success, empty);
    assert_eq!(
        settle(create_camera_ai_crop_preview("camera-a", &mut effects)),
        Err(CameraAiCropServiceError::NoSavedTargetPolygons)
    );
    assert_eq!(effects.events, ["READ camera-a"]);
}

/// Collapse physical saved-read failures into the source's fixed unavailable response.
#[test]
fn maps_saved_read_failure_without_preparation() {
    let mut effects = Effects::new(Mode::ReadFailure, saved_config());
    assert_eq!(
        settle(create_camera_ai_crop_preview("camera-a", &mut effects)),
        Err(CameraAiCropServiceError::SavedAnnotationsUnavailable)
    );
    assert_eq!(effects.events, ["READ camera-a"]);
}

/// Propagate preparation failure without hashing or constructing preview evidence.
#[test]
fn propagates_preparation_failure_before_digest() {
    let mut effects = Effects::new(Mode::PreparationFailure, saved_config());
    assert_eq!(
        settle(create_camera_ai_crop_preview("camera-a", &mut effects)),
        Err(CameraAiCropServiceError::Preparation("prepare failed"))
    );
    assert_eq!(
        effects.events,
        ["READ camera-a", "PREP camera-a true true 15000"]
    );
}

/// Reject absent source evidence after preprocessing and before the digest call.
#[test]
fn requires_source_evidence_before_digest() {
    let mut effects = Effects::new(Mode::MissingSource, saved_config());
    assert_eq!(
        settle(create_camera_ai_crop_preview("camera-a", &mut effects)),
        Err(CameraAiCropServiceError::SourcePreviewUnavailable)
    );
    assert_eq!(
        effects.events,
        ["READ camera-a", "PREP camera-a true true 15000"]
    );
}

/// Keep the source-fixed statuses and messages explicit for route integration.
#[test]
fn exposes_fixed_diagnostic_error_contract() {
    let error = CameraAiCropServiceError::<()>::SavedAnnotationsInvalid;
    assert_eq!(error.status(), Some(422));
    assert_eq!(
        error.message(),
        Some("Saved camera annotations are invalid")
    );
    let source = CameraAiCropServiceError::<()>::SourcePreviewUnavailable;
    assert_eq!(source.status(), Some(503));
    assert_eq!(
        source.message(),
        Some("Source preview evidence is unavailable")
    );
    let effect = CameraAiCropServiceError::Preparation(());
    assert_eq!(effect.status(), None);
    assert_eq!(effect.message(), None);
}

/// Emit the compact source-comparison protocol consumed by the checker.
#[test]
fn emits_camera_ai_crop_service() {
    println!("camera ai crop service begin");
    let mut effects = Effects::new(Mode::Success, saved_config());
    let result = settle(create_camera_ai_crop_preview("camera-a", &mut effects)).unwrap();
    println!(
        "success\tOK\t{}\t{}\t{}\t{}\t{}\t{}",
        result.camera_id,
        result.annotation_digest,
        result.saved_config_json,
        result.source.image_base64,
        result.source.content_type,
        effects.events.join("|")
    );
    // emit each injected physical failure in stable source order
    for (name, mode) in [
        ("read", Mode::ReadFailure),
        ("prepare", Mode::PreparationFailure),
        ("source", Mode::MissingSource),
    ] {
        let mut effects = Effects::new(mode, saved_config());
        let result = settle(create_camera_ai_crop_preview("camera-a", &mut effects));
        let label = match result {
            Err(CameraAiCropServiceError::SavedAnnotationsUnavailable) => {
                "ERR 422 Saved camera annotations are unavailable"
            }
            Err(CameraAiCropServiceError::Preparation(message)) => message,
            Err(CameraAiCropServiceError::SourcePreviewUnavailable) => {
                "ERR 503 Source preview evidence is unavailable"
            }
            _ => panic!("unexpected fixture result"),
        };
        println!("{name}\t{label}\t{}", effects.events.join("|"));
    }
    let mut duplicate = saved_config();
    duplicate.config.camera_ids.push("camera-a".into());
    let mut effects = Effects::new(Mode::Success, duplicate);
    let result = settle(create_camera_ai_crop_preview("camera-a", &mut effects));
    assert_eq!(
        result,
        Err(CameraAiCropServiceError::SavedAnnotationsInvalid)
    );
    println!(
        "duplicate\tERR 422 Saved camera annotations are invalid\t{}",
        effects.events.join("|")
    );
    let mut missing = saved_config();
    missing.config.camera_ids.clear();
    let mut effects = Effects::new(Mode::Success, missing);
    let result = settle(create_camera_ai_crop_preview("camera-a", &mut effects));
    assert_eq!(result, Err(CameraAiCropServiceError::NoSavedTargetPolygons));
    println!(
        "target\tERR 422 This camera has no saved target polygons\t{}",
        effects.events.join("|")
    );
    println!("camera ai crop service end");
}
