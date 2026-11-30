use crate::contract::{CameraFrameStatus, CameraFrameStatusEnvelope};
use crate::snapshot_camera_frames_projection::*;

const SNAPSHOT_JSON_SOURCE: &str = include_str!("snapshot_json.rs");
const SNAPSHOT_SCHEMA_SOURCE: &str = include_str!("snapshot_schema_projection.rs");

/// Construct one generated private frame row.
fn frame(
    camera_id: &str,
    error: Option<&str>,
    frame_token: Option<&str>,
    frame_updated_at: Option<f64>,
) -> CameraFrameStatus {
    CameraFrameStatus {
        camera_id: camera_id.to_owned(),
        checked_at: 1_775_000_000.0,
        error: error.map(str::to_owned),
        frame_token: frame_token.map(str::to_owned),
        frame_updated_at,
        image_url: format!("https://ferry.fyi/{camera_id}.jpg"),
        is_stale: false,
    }
}

/// Construct one canonical generated envelope.
fn envelope(
    frames: impl IntoIterator<Item = (&'static str, CameraFrameStatus)>,
    source_updated_at: Option<f64>,
) -> CameraFrameStatusEnvelope {
    CameraFrameStatusEnvelope {
        frames: frames
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
        source_updated_at,
    }
}

/// Project one envelope through an explicit adapter order.
fn project(
    envelope: &CameraFrameStatusEnvelope,
    order: &[&str],
) -> Result<ProjectedCameraFrames, CameraFramesProjectionError> {
    project_camera_frames(CameraFramesProjectionInput {
        envelope,
        ordered_frame_ids: order,
    })
}

/// Empty and null errors remain available while nonempty text is fully redacted.
#[test]
fn projects_truthy_error_status_without_error_text() {
    let source = envelope(
        [
            ("null-error", frame("null-error", None, None, None)),
            (
                "empty-error",
                frame("empty-error", Some(""), Some(""), Some(0.0)),
            ),
            (
                "failed",
                frame("failed", Some("private failure text"), None, None),
            ),
        ],
        None,
    );
    let projected =
        project(&source, &["null-error", "empty-error", "failed"]).expect("camera projection");
    assert_eq!(
        projected.envelope().frames["null-error"].status.as_str(),
        "available"
    );
    assert_eq!(
        projected.envelope().frames["empty-error"].status.as_str(),
        "available"
    );
    assert_eq!(
        projected.envelope().frames["failed"].status.as_str(),
        "unavailable"
    );
    let json = projected_camera_frames_json(&projected).expect("camera JSON");
    assert!(
        !String::from_utf8(json)
            .expect("UTF-8")
            .contains("private failure text")
    );
}

/// Nullable values, empty strings and quoted Unicode retain canonical bytes.
#[test]
fn serializes_nullable_empty_and_unicode_values_exactly() {
    let mut unicode = frame("cam-雪", Some(""), Some(""), None);
    unicode.image_url = "https://ferry.fyi/雪\"camera.jpg".to_owned();
    unicode.is_stale = true;
    let source = envelope([("cam-雪", unicode)], None);
    let projected = project(&source, &["cam-雪"]).expect("camera projection");
    let json = String::from_utf8(projected_camera_frames_json(&projected).expect("camera JSON"))
        .expect("UTF-8");
    assert_eq!(
        json,
        r#"{"frames":{"cam-雪":{"cameraId":"cam-雪","checkedAt":1775000000,"frameToken":"","frameUpdatedAt":null,"imageUrl":"https://ferry.fyi/雪\"camera.jpg","isStale":true,"status":"available"}},"sourceUpdatedAt":null}"#
    );
}

/// Canonical uint32 index keys precede non-index keys without sorting the rest.
#[test]
fn serializes_ecmascript_property_order() {
    let insertion = [
        "tail",
        "10",
        "2",
        "01",
        "4294967294",
        "0",
        "4294967295",
        "雪",
    ];
    let source = envelope(
        insertion.map(|key| (key, frame(key, None, None, None))),
        Some(1.0),
    );
    let projected = project(&source, &insertion).expect("camera projection");
    assert_eq!(
        projected.frame_order(),
        [
            "0",
            "2",
            "10",
            "4294967294",
            "tail",
            "01",
            "4294967295",
            "雪"
        ]
    );
    let json = String::from_utf8(projected_camera_frames_json(&projected).expect("camera JSON"))
        .expect("UTF-8");
    let positions = projected
        .frame_order()
        .iter()
        .map(|key| json.find(&format!("\"{key}\":")).expect("serialized key"))
        .collect::<Vec<_>>();
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
}

/// The canonical empty payload keeps both required fields and explicit null.
#[test]
fn serializes_canonical_empty_payload() {
    let source = envelope([], None);
    let projected = project(&source, &[]).expect("camera projection");
    let expected = br#"{"frames":{},"sourceUpdatedAt":null}"#;
    assert_eq!(
        projected_camera_frames_json(&projected).expect("camera JSON"),
        expected
    );
    let mut parent = b"prefix:".to_vec();
    push_projected_camera_frames(&mut parent, &projected).expect("append camera JSON");
    assert_eq!(
        parent,
        [b"prefix:".as_slice(), expected.as_slice()].concat()
    );
}

/// Nonfinite numbers fail before they can roundtrip through JSON null.
#[test]
fn rejects_nonfinite_public_numbers() {
    let mut invalid_checked = frame("invalid", None, None, None);
    invalid_checked.checked_at = f64::NAN;
    let checked = envelope([("invalid", invalid_checked)], None);
    assert_eq!(
        project(&checked, &["invalid"]),
        Err(CameraFramesProjectionError::NonFiniteNumber)
    );

    let updated = envelope(
        [("invalid", frame("invalid", None, None, Some(f64::INFINITY)))],
        None,
    );
    assert_eq!(
        project(&updated, &["invalid"]),
        Err(CameraFramesProjectionError::NonFiniteNumber)
    );

    let source = envelope(
        [("invalid", frame("invalid", None, None, None))],
        Some(f64::NEG_INFINITY),
    );
    assert_eq!(
        project(&source, &["invalid"]),
        Err(CameraFramesProjectionError::NonFiniteNumber)
    );
    assert!(SNAPSHOT_JSON_SOURCE.contains("self.parse_number_value()?"));
}

/// Adapter order must enumerate every canonical row exactly once and without substitution.
#[test]
fn rejects_ordering_custody_drift() {
    let source = envelope(
        [
            ("first", frame("first", None, None, None)),
            ("second", frame("second", None, None, None)),
        ],
        None,
    );
    let duplicate = ["first", "first"];
    assert_eq!(
        project_camera_frames(CameraFramesProjectionInput {
            envelope: &source,
            ordered_frame_ids: &duplicate,
        }),
        Err(CameraFramesProjectionError::DuplicateFrameKey)
    );
    assert_eq!(
        project(&source, &["first"]),
        Err(CameraFramesProjectionError::FrameCountMismatch)
    );
    let missing = ["missing"];
    assert_eq!(
        project_camera_frames(CameraFramesProjectionInput {
            envelope: &source,
            ordered_frame_ids: &missing,
        }),
        Err(CameraFramesProjectionError::MissingFrame)
    );
}

/// Arbitrary keys serialize safely while the existing outer boundary owns its denylist.
#[test]
fn preserves_unknown_keys_for_existing_snapshot_boundary() {
    let source = envelope(
        [
            ("__proto__", frame("proto", None, None, None)),
            ("error", frame("error-key", None, None, None)),
            ("custom-雪", frame("custom", None, None, None)),
        ],
        None,
    );
    let projected =
        project(&source, &["__proto__", "error", "custom-雪"]).expect("camera projection");
    let json = String::from_utf8(projected_camera_frames_json(&projected).expect("camera JSON"))
        .expect("UTF-8");
    assert!(json.contains(r#""__proto__":{"cameraId":"proto""#));
    assert!(json.contains(r#""error":{"cameraId":"error-key""#));
    assert!(json.contains(r#""custom-雪":{"cameraId":"custom""#));
    assert!(SNAPSHOT_SCHEMA_SOURCE.contains(r#""error","#));
    assert!(
        SNAPSHOT_JSON_SOURCE
            .contains("frame map keys cannot smuggle a forbidden private field name")
    );
}

/// Keep a local type witness that the generated output graph remains canonical.
#[test]
fn returns_generated_public_envelope() {
    let source = envelope([("camera", frame("camera", None, None, None))], Some(0.0));
    let projected = project(&source, &["camera"]).expect("camera projection");
    let envelope: crate::contract::PublicSsrCameraFrameStatusEnvelope = projected.into_envelope();
    assert_eq!(envelope.frames.len(), 1);
    assert_eq!(envelope.source_updated_at, Some(0.0));
}
