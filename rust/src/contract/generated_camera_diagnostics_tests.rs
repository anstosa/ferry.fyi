//! Direct Rust checks for generated private camera diagnostics models.

#![forbid(unsafe_code)]

#[path = "generated_camera_diagnostics.rs"]
pub mod camera_diagnostics;

use camera_diagnostics::{
    OpenaiCameraCropPreviewPrepared, OpenaiCameraPixelBounds, OpenaiCameraPreparedSection,
    OpenaiDiagnosticAttempt, OpenaiDiagnosticAttemptKind, OpenaiDiagnosticAttemptStatus,
    OpenaiDiagnosticRun, OpenaiDiagnosticRunSummaryStatus,
};

/// Keep coordinates and original lane order in packed and source sections.
#[test]
fn prepared_sections_keep_four_ordered_number_slots() {
    let bounds: OpenaiCameraPixelBounds = [21.5, 17.0, 120.0, 106.0];
    let prepared = OpenaiCameraCropPreviewPrepared {
        image_base64: "fixture".into(),
        width: 101.0,
        height: 91.0,
        source_width: 1920.0,
        source_height: 1080.0,
        rotation_degrees: -2.5,
        lane_ids: vec!["second".into(), "first".into()],
        sections: Some(vec![OpenaiCameraPreparedSection {
            source_bounds: bounds,
            packed_bounds: [0.0, 1.0, 99.0, 90.0],
            rotation_degrees: 87.5,
            lane_ids: vec!["second".into(), "first".into()],
        }]),
    };
    let section = &prepared.sections.unwrap()[0];
    assert_eq!(section.source_bounds, [21.5, 17.0, 120.0, 106.0]);
    assert_eq!(section.packed_bounds, [0.0, 1.0, 99.0, 90.0]);
    assert_eq!(section.lane_ids, ["second", "first"]);
}

/// Keep outcomes and opaque generations even when receipts are absent.
#[test]
fn run_preserves_nullable_metadata_and_exact_literals() {
    let run = OpenaiDiagnosticRun {
        run_id: "fixture-run".into(),
        generation: "18446744073709551615".into(),
        started_at: 1_800_000_000_000.0,
        completed_at: None,
        status: OpenaiDiagnosticRunSummaryStatus::OutcomeUnknown,
        image_count: 0.0,
        attempt_count: 1.0,
        error: None,
        images: Vec::new(),
        attempts: vec![OpenaiDiagnosticAttempt {
            attempt_id: "local-fixture".into(),
            kind: OpenaiDiagnosticAttemptKind::FollowUp,
            camera_ids: Vec::new(),
            status: OpenaiDiagnosticAttemptStatus::OutcomeUnknown,
            request: None,
            response: None,
            http_status: None,
            results_json: None,
            error: None,
        }],
        state_json: None,
    };
    assert_eq!(run.status.as_str(), "outcome_unknown");
    assert_eq!(run.attempts[0].kind.as_str(), "follow-up");
    assert!(run.completed_at.is_none() && run.attempts[0].response.is_none());
    assert_eq!(
        OpenaiDiagnosticAttemptStatus::parse("outcome-unknown"),
        None
    );
}
