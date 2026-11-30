use std::{
    collections::BTreeMap,
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use crate::contract::{
    CameraAreaOccupancyType, CameraDetectionArea, CameraDetectionAreasConfig,
    CameraDetectionAreasConfigCoordinateSpace, CameraDetectionAreasConfigOrigin,
    CameraDetectionAreasConfigPointFormat, CameraDetectionAreasConfigSchemaVersion,
    CameraDetectionCameraConfig, CameraDetectionCameraConfigFrameSize,
};

use super::*;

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
enum ConfigMode {
    Eligible,
    Missing,
    Unreviewed,
    Disabled,
    EmptyAreas,
    Failed,
}

struct Effects {
    mode: ConfigMode,
    reads: Mutex<usize>,
}

impl Effects {
    /// Construct one inert current-config reader.
    fn new(mode: ConfigMode) -> Self {
        Self {
            mode,
            reads: Mutex::new(0),
        }
    }

    /// Return the number of retained config reads.
    fn reads(&self) -> usize {
        *self.reads.lock().unwrap()
    }
}

impl CameraCaptureValidationEffects for Effects {
    type Error = &'static str;

    /// Return one typed in-memory saved configuration or one injected read failure.
    fn read_saved_config(
        &self,
    ) -> impl Future<Output = Result<CameraDetectionAreasConfig, Self::Error>> + Send {
        *self.reads.lock().unwrap() += 1;
        ready(match self.mode {
            ConfigMode::Failed => Err("config read failed"),
            mode => Ok(config(mode)),
        })
    }
}

/// Build the smallest typed saved configuration needed by eligibility checks.
fn config(mode: ConfigMode) -> CameraDetectionAreasConfig {
    let mut camera_a = camera();
    // vary only the exact source eligibility predicates
    match mode {
        ConfigMode::Unreviewed => camera_a.reviewed = false,
        ConfigMode::Disabled => camera_a.detection_enabled = Some(false),
        ConfigMode::EmptyAreas => camera_a.allowed_areas.clear(),
        _ => {}
    }
    let mut cameras = BTreeMap::new();
    // a missing entry is observably different from an ineligible present camera
    if !matches!(mode, ConfigMode::Missing) {
        cameras.insert("camera-a".into(), camera_a);
    }
    cameras.insert("camera-b".into(), camera());
    CameraDetectionAreasConfig {
        camera_ids: vec!["camera-a".into(), "camera-b".into()],
        cameras,
        coordinate_space: CameraDetectionAreasConfigCoordinateSpace::NormalizedImage,
        origin: CameraDetectionAreasConfigOrigin::TopLeft,
        point_format: CameraDetectionAreasConfigPointFormat,
        reviewed_camera_ids: vec!["camera-a".into(), "camera-b".into()],
        schema_version: CameraDetectionAreasConfigSchemaVersion,
        status: "reviewed".into(),
    }
}

/// Build one eligible typed camera with a nonempty allowed polygon list.
fn camera() -> CameraDetectionCameraConfig {
    CameraDetectionCameraConfig {
        allowed_areas: vec![CameraDetectionArea {
            id: "lane-a".into(),
            label: "Lane A".into(),
            polygon: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
            r#type: CameraAreaOccupancyType::QueueLane,
        }],
        detection_enabled: Some(true),
        display_name: "Fixture Camera".into(),
        excluded_area_notes: Vec::new(),
        excluded_areas: Vec::new(),
        frame_size: CameraDetectionCameraConfigFrameSize {
            height: 100.0,
            width: 200.0,
        },
        image_url: "https://fixture.invalid/camera.jpg".into(),
        requires_daylight_review: false,
        reviewed: true,
        terminal: "Fixture".into(),
        terminal_id: "1".into(),
        title: "Fixture Camera".into(),
    }
}

/// Construct one normal decoded request body.
fn body(
    session_id: CameraDiagnosticJsonValue,
    camera_ids: Vec<CameraDiagnosticJsonValue>,
    image_limit: f64,
    duration_seconds: f64,
    interval_seconds: f64,
) -> CameraDiagnosticJsonValue {
    CameraDiagnosticJsonValue::Object(vec![
        ("sessionId".into(), session_id),
        (
            "cameraIds".into(),
            CameraDiagnosticJsonValue::Array(camera_ids),
        ),
        (
            "imageLimit".into(),
            CameraDiagnosticJsonValue::Number(image_limit),
        ),
        (
            "durationSeconds".into(),
            CameraDiagnosticJsonValue::Number(duration_seconds),
        ),
        (
            "intervalSeconds".into(),
            CameraDiagnosticJsonValue::Number(interval_seconds),
        ),
    ])
}

/// Construct one decoded JSON string.
fn text(value: &str) -> CameraDiagnosticJsonValue {
    CameraDiagnosticJsonValue::String(value.into())
}

/// Execute one validation case and retain its stable display result.
fn outcome(payload: &CameraDiagnosticJsonValue, mode: ConfigMode) -> (String, usize) {
    let effects = Effects::new(mode);
    let result = settle(validate_camera_capture_request(payload, &effects));
    let result = match result {
        Ok(request) => format!(
            "OK\t{}\t{}\t{}\t{}\t{}",
            request.camera_ids.join(","),
            request.duration_seconds,
            request.image_limit,
            request.interval_seconds,
            request.session_id
        ),
        Err(CameraCaptureValidationError::Validation(message)) => format!("ERR\t{message}"),
        Err(CameraCaptureValidationError::SavedConfig(message)) => format!("EFFECT\t{message}"),
        Err(CameraCaptureValidationError::ScalarProjection) => "SCALAR".into(),
    };
    (result, effects.reads())
}

#[test]
fn normalizes_and_deduplicates_before_saved_config_eligibility() {
    let payload = body(
        text("  RUN-ONE  "),
        vec![text("camera-a"), text("camera-a"), text("camera-b")],
        10.0,
        30.0,
        5.0,
    );
    assert_eq!(
        outcome(&payload, ConfigMode::Eligible),
        ("OK\tcamera-a,camera-b\t30\t10\t5\trun-one".into(), 1)
    );
}

#[test]
fn request_only_rejections_never_read_saved_annotations() {
    let invalid = body(text("bad"), vec![text("camera-a")], 0.0, 30.0, 5.0);
    assert_eq!(
        outcome(&invalid, ConfigMode::Eligible),
        ("ERR\tImage limit must be between 1 and 10000".into(), 0)
    );
    let timed = body(text("bad"), vec![text("camera-a")], 2.0, 0.0, 5.0);
    assert_eq!(
        outcome(&timed, ConfigMode::Eligible),
        (
            "ERR\tTime limit must be positive for multiple images".into(),
            0
        )
    );
}

#[test]
fn supports_json_reachable_javascript_session_string_conversion() {
    let boolean = body(
        CameraDiagnosticJsonValue::Bool(true),
        vec![text("camera-a")],
        1.0,
        0.0,
        1.0,
    );
    assert_eq!(
        outcome(&boolean, ConfigMode::Eligible),
        ("OK\tcamera-a\t0\t1\t1\ttrue".into(), 1)
    );
    let array = body(
        CameraDiagnosticJsonValue::Array(vec![text("RUN-ONE")]),
        vec![text("camera-a")],
        1.0,
        0.0,
        1.0,
    );
    assert_eq!(
        outcome(&array, ConfigMode::Eligible),
        ("OK\tcamera-a\t0\t1\t1\trun-one".into(), 1)
    );
}

#[test]
fn current_config_eligibility_preserves_first_requested_failure() {
    let payload = body(text("run-one"), vec![text("camera-a")], 1.0, 0.0, 1.0);
    // every source eligibility predicate has the same camera-specific public message
    for mode in [
        ConfigMode::Missing,
        ConfigMode::Unreviewed,
        ConfigMode::Disabled,
        ConfigMode::EmptyAreas,
    ] {
        assert_eq!(
            outcome(&payload, mode),
            (
                "ERR\tCamera is not enabled for detection: camera-a".into(),
                1
            )
        );
    }
}

#[test]
fn saved_config_failure_is_forwarded_after_preflight() {
    let payload = body(text("run-one"), vec![text("camera-a")], 1.0, 0.0, 1.0);
    assert_eq!(
        outcome(&payload, ConfigMode::Failed),
        ("EFFECT\tconfig read failed".into(), 1)
    );
}

/// Emit actual-source comparison cases in one deterministic protocol.
#[test]
fn emits_camera_capture_validation() {
    let normal = body(
        text("  RUN-ONE  "),
        vec![text("camera-a"), text("camera-a"), text("camera-b")],
        10.0,
        30.0,
        5.0,
    );
    let boolean = body(
        CameraDiagnosticJsonValue::Bool(true),
        vec![text("camera-a")],
        1.0,
        0.0,
        1.0,
    );
    let array_session = body(
        CameraDiagnosticJsonValue::Array(vec![text("RUN-ONE")]),
        vec![text("camera-a")],
        1.0,
        0.0,
        1.0,
    );
    let bad_session = body(text("--"), vec![text("camera-a")], 1.0, 0.0, 1.0);
    let bad_cameras = body(text("run-one"), vec![], 1.0, 0.0, 1.0);
    let bad_limit = body(text("run-one"), vec![text("camera-a")], 0.0, 0.0, 1.0);
    let bad_time = body(text("run-one"), vec![text("camera-a")], 2.0, 0.0, 1.0);
    let ceiling = body(
        text("run-one"),
        (0..11)
            .map(|index| text(&format!("camera-{index}")))
            .collect(),
        10_000.0,
        1.0,
        1.0,
    );
    println!("camera capture validation begin");
    // keep source comparison order stable across both compiler profiles
    for (name, payload, mode) in [
        ("normal", &normal, ConfigMode::Eligible),
        ("boolean-session", &boolean, ConfigMode::Eligible),
        ("array-session", &array_session, ConfigMode::Eligible),
        (
            "null-payload",
            &CameraDiagnosticJsonValue::Null,
            ConfigMode::Eligible,
        ),
        (
            "array-payload",
            &CameraDiagnosticJsonValue::Array(vec![]),
            ConfigMode::Eligible,
        ),
        ("bad-session", &bad_session, ConfigMode::Eligible),
        ("bad-cameras", &bad_cameras, ConfigMode::Eligible),
        ("bad-limit", &bad_limit, ConfigMode::Eligible),
        ("bad-time", &bad_time, ConfigMode::Eligible),
        ("ceiling", &ceiling, ConfigMode::Eligible),
        ("missing", &boolean, ConfigMode::Missing),
        ("unreviewed", &boolean, ConfigMode::Unreviewed),
        ("disabled", &boolean, ConfigMode::Disabled),
        ("empty-areas", &boolean, ConfigMode::EmptyAreas),
        ("read-error", &boolean, ConfigMode::Failed),
    ] {
        let (result, reads) = outcome(payload, mode);
        println!("{name}\t{result}\t{reads}");
    }
    println!("camera capture validation end");
}
