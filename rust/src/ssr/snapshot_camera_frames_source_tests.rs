use crate::{
    contract::{CameraFrameStatus, CameraFrameStatusEnvelope},
    snapshot_camera_frames_projection::{CameraFramesProjectionError, CameraFramesProjectionInput},
    snapshot_camera_frames_source::*,
    snapshot_json::{SnapshotJsonError, validate_render_input_json},
    snapshot_scalars::MAX_JAVASCRIPT_DATE_MILLIS,
};

const OBSERVED_MILLIS: i64 = 1_775_000_000_000;
const OBSERVED_ISO: &str = "2026-03-31T23:33:20.000Z";
const CAMERA_RENDER_INPUT: &str = include_str!("camera_frames_snapshot_json_fixture.json");

/// Construct one generated private camera row.
fn frame(id: &str, error: Option<&str>) -> CameraFrameStatus {
    CameraFrameStatus {
        camera_id: id.to_owned(),
        checked_at: 1_775_000_000.0,
        error: error.map(str::to_owned),
        frame_token: None,
        frame_updated_at: None,
        image_url: format!("https://ferry.fyi/{id}.jpg"),
        is_stale: false,
    }
}

/// Construct one canonical generated source envelope.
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

/// Project one source with explicit insertion-order custody.
fn source(
    envelope: &CameraFrameStatusEnvelope,
    order: &[&str],
) -> Result<ProjectedCameraFramesSource, CameraFramesSourceError> {
    project_camera_frames_source(
        CameraFramesProjectionInput {
            envelope,
            ordered_frame_ids: order,
        },
        OBSERVED_MILLIS,
    )
}

/// Replace only the camera source in the admitted existing renderer fixture.
fn admit_source(source_json: &[u8]) -> Result<(), SnapshotJsonError> {
    const START: &str = r#""cameraFrames":"#;
    let start = CAMERA_RENDER_INPUT.find(START).expect("camera source") + START.len();
    let tail = &CAMERA_RENDER_INPUT[start..];
    let end = start + tail.find(r#","notices":"#).expect("notices source");
    let mut input = Vec::with_capacity(CAMERA_RENDER_INPUT.len() + source_json.len());
    input.extend_from_slice(&CAMERA_RENDER_INPUT.as_bytes()[..start]);
    input.extend_from_slice(source_json);
    input.extend_from_slice(&CAMERA_RENDER_INPUT.as_bytes()[end..]);
    validate_render_input_json("camera-source:fixture", &input).map(|_| ())
}

/// Null oldest time and no frames selects the exact canonical empty outcome.
#[test]
fn emits_canonical_empty_source() {
    let frames = envelope([], None);
    let projected = source(&frames, &[]).expect("empty source");
    assert_eq!(projected.outcome(), CameraFramesSourceOutcome::Empty);
    assert_eq!(projected.observed_at(), OBSERVED_ISO);
    assert_eq!(projected.source_updated_at(), None);
    assert_eq!(
        camera_frames_source_json(&projected).expect("source JSON"),
        format!(
            r#"{{"outcome":"empty","observedAt":"{OBSERVED_ISO}","sourceUpdatedAt":null,"value":{{"frames":{{}},"sourceUpdatedAt":null}}}}"#
        )
        .as_bytes()
    );
    assert_eq!(
        admit_source(&camera_frames_source_json(&projected).unwrap()),
        Ok(())
    );
}

/// A finite oldest time keeps an empty frame map in the value outcome.
#[test]
fn empty_frames_with_oldest_time_remain_value() {
    let frames = envelope([], Some(1.2345));
    let projected = source(&frames, &[]).expect("value source");
    assert_eq!(projected.outcome(), CameraFramesSourceOutcome::Value);
    assert_eq!(
        projected.source_updated_at(),
        Some("1970-01-01T00:00:01.234Z")
    );
    let json = String::from_utf8(camera_frames_source_json(&projected).unwrap()).unwrap();
    assert!(json.contains(r#""value":{"frames":{},"sourceUpdatedAt":1.2345}"#));
    assert_eq!(admit_source(json.as_bytes()), Ok(()));
}

/// Fractional seconds follow JavaScript TimeClip truncation toward zero.
#[test]
fn converts_fractional_seconds_like_luxon() {
    for (seconds, expected) in [
        (-0.0009, "1970-01-01T00:00:00.000Z"),
        (-0.0019, "1969-12-31T23:59:59.999Z"),
        (0.0019, "1970-01-01T00:00:00.001Z"),
        (0.99999, "1970-01-01T00:00:00.999Z"),
    ] {
        let frames = envelope([], Some(seconds));
        let projected = source(&frames, &[]).expect("fractional source");
        assert_eq!(projected.source_updated_at(), Some(expected));
    }
}

/// TimeClip endpoints serialize while finite values beyond them normalize to null.
#[test]
fn preserves_payload_number_across_source_date_range() {
    let limit_seconds = MAX_JAVASCRIPT_DATE_MILLIS as f64 / 1_000.0;
    for (seconds, expected) in [
        (limit_seconds, Some("+275760-09-13T00:00:00.000Z")),
        (-limit_seconds, Some("-271821-04-20T00:00:00.000Z")),
        (limit_seconds + 1.0, None),
        (-limit_seconds - 1.0, None),
    ] {
        let frames = envelope([], Some(seconds));
        let projected = source(&frames, &[]).expect("range source");
        assert_eq!(projected.outcome(), CameraFramesSourceOutcome::Value);
        assert_eq!(projected.source_updated_at(), expected);
        assert_eq!(
            projected.value().envelope().source_updated_at,
            Some(seconds)
        );
    }
}

/// Invalid request clocks and public payload numbers fail with typed errors.
#[test]
fn rejects_invalid_observation_and_projection_numbers() {
    let frames = envelope([], None);
    assert_eq!(
        project_camera_frames_source(
            CameraFramesProjectionInput {
                envelope: &frames,
                ordered_frame_ids: &[],
            },
            MAX_JAVASCRIPT_DATE_MILLIS + 1,
        ),
        Err(CameraFramesSourceError::InvalidObservedAt)
    );
    let nonfinite = envelope([], Some(f64::NAN));
    assert_eq!(
        source(&nonfinite, &[]),
        Err(CameraFramesSourceError::InvalidProjection(
            CameraFramesProjectionError::NonFiniteNumber
        ))
    );
}

/// Source serialization retains the projection's ECMAScript key order.
#[test]
fn retains_projected_frame_order_inside_value() {
    let order = ["tail", "10", "2"];
    let frames = envelope(order.map(|id| (id, frame(id, None))), None);
    let projected = source(&frames, &order).expect("ordered source");
    assert_eq!(projected.value().frame_order(), ["2", "10", "tail"]);
    assert_eq!(
        admit_source(&camera_frames_source_json(&projected).unwrap()),
        Ok(())
    );
}

/// The existing full snapshot admission owns forbidden dynamic map keys.
#[test]
fn existing_admission_rejects_forbidden_frame_key() {
    let frames = envelope([("error", frame("public-id", None))], None);
    let projected = source(&frames, &["error"]).expect("projected source");
    assert_eq!(
        admit_source(&camera_frames_source_json(&projected).unwrap()),
        Err(SnapshotJsonError::ForbiddenField)
    );
}

/// Keep a direct generated payload type witness at the source boundary.
#[test]
fn releases_generated_public_payload_without_conversion() {
    let frames = envelope([("camera", frame("camera", None))], None);
    let projected = source(&frames, &["camera"]).expect("projected source");
    let value: crate::contract::PublicSsrCameraFrameStatusEnvelope =
        projected.into_value().into_envelope();
    assert_eq!(value.frames.len(), 1);
}
