use std::fmt::Write as _;

use super::*;
use crate::{
    api::camera_ai_read_application::{CameraAiReadBody, CameraAiReadResponse},
    contract::generated_camera_diagnostics::{
        OpenaiCameraPreparedSection, OpenaiDiagnosticArtifact, OpenaiDiagnosticArtifactKind,
        OpenaiDiagnosticAttempt, OpenaiDiagnosticAttemptKind, OpenaiDiagnosticAttemptStatus,
        OpenaiDiagnosticImage, OpenaiDiagnosticImageDisposition, OpenaiDiagnosticRun,
        OpenaiDiagnosticRunSummary, OpenaiDiagnosticRunSummaryStatus, OpenaiDiagnosticStatus,
    },
};

/// construct one reviewed artifact descriptor
fn artifact(
    artifact_id: &str,
    kind: OpenaiDiagnosticArtifactKind,
    content_type: &str,
    size: f64,
    sha256: &str,
) -> OpenaiDiagnosticArtifact {
    OpenaiDiagnosticArtifact {
        artifact_id: artifact_id.into(),
        kind,
        content_type: content_type.into(),
        size,
        sha256: sha256.into(),
    }
}

/// construct the list row shared with the run detail
fn summary() -> OpenaiDiagnosticRunSummary {
    OpenaiDiagnosticRunSummary {
        run_id: "run-fixture".into(),
        generation: "generation-fixture".into(),
        started_at: 1_800_000_000_000.0,
        completed_at: Some(1_800_000_001_000.0),
        status: OpenaiDiagnosticRunSummaryStatus::Completed,
        image_count: 1.0,
        attempt_count: 1.0,
        error: None,
    }
}

/// construct the exact status object returned by the inert TypeScript service
fn status() -> OpenaiDiagnosticStatus {
    OpenaiDiagnosticStatus {
        configured: true,
        automatic_enabled: false,
        model: Some("fixture-model".into()),
        detail: "manual diagnostics ready".into(),
        missing_configuration: vec![],
        storage_available: true,
        storage_bytes: 4.0,
        storage_limit_bytes: 4_096.0,
        active_run_id: None,
        generation: Some("generation-fixture".into()),
        runs: vec![summary()],
        next_cursor: Some("cursor-fixture".into()),
        error: None,
    }
}

/// construct one complete run with every optional evidence field present
fn run() -> OpenaiDiagnosticRun {
    OpenaiDiagnosticRun {
        run_id: "run-fixture".into(),
        generation: "generation-fixture".into(),
        started_at: 1_800_000_000_000.0,
        completed_at: Some(1_800_000_001_000.0),
        status: OpenaiDiagnosticRunSummaryStatus::Completed,
        image_count: 1.0,
        attempt_count: 1.0,
        error: None,
        images: vec![OpenaiDiagnosticImage {
            camera_id: "9166".into(),
            disposition: OpenaiDiagnosticImageDisposition::Submitted,
            error: None,
            source: Some(artifact(
                "artifact-source",
                OpenaiDiagnosticArtifactKind::Source,
                "image/jpeg",
                4.0,
                "fixture-digest",
            )),
            prepared: Some(artifact(
                "artifact-prepared",
                OpenaiDiagnosticArtifactKind::Prepared,
                "image/png",
                8.0,
                "prepared-digest",
            )),
            width: Some(100.0),
            height: Some(50.0),
            source_width: Some(200.0),
            source_height: Some(100.0),
            rotation_degrees: Some(90.0),
            lane_ids: Some(vec!["lane-a".into()]),
            sections: Some(vec![OpenaiCameraPreparedSection {
                source_bounds: [1.0, 2.0, 3.0, 4.0],
                packed_bounds: [5.0, 6.0, 7.0, 8.0],
                rotation_degrees: 90.0,
                lane_ids: vec!["lane-a".into()],
            }]),
            source_lane_polygons: Some(vec![
                crate::contract::generated_camera_diagnostics::OpenaiCameraLanePolygon {
                    lane_id: "lane-a".into(),
                    points: vec![[2.5, 4.0], [20.0, 10.0], [3.0, 50.0]],
                },
            ]),
            source_excluded_polygons: Some(vec![vec![[5.0, 8.0], [7.0, 9.0], [9.0, 8.0]]]),
            prepared_display: Some(OpenaiCameraPreparedDisplay {
                source_sha256: "fixture-digest".into(),
                prepared_sha256: "prepared-digest".into(),
                image_base64: "AA==".into(),
                width: 100.0,
                height: 50.0,
                lane_contours: vec![
                    crate::contract::generated_camera_diagnostics::OpenaiCameraLaneContours {
                        lane_id: "lane-a".into(),
                        contours: vec![vec![[0.0, 0.0], [20.0, 0.0], [20.0, 10.0]]],
                    },
                ],
            }),
        }],
        attempts: vec![OpenaiDiagnosticAttempt {
            attempt_id: "attempt-fixture".into(),
            kind: OpenaiDiagnosticAttemptKind::Initial,
            camera_ids: vec!["9166".into()],
            status: OpenaiDiagnosticAttemptStatus::Completed,
            request: Some(artifact(
                "artifact-request",
                OpenaiDiagnosticArtifactKind::Request,
                "application/json; charset=utf-8",
                12.0,
                "request-digest",
            )),
            response: Some(artifact(
                "artifact-response",
                OpenaiDiagnosticArtifactKind::Response,
                "text/plain; charset=utf-8",
                13.0,
                "response-digest",
            )),
            http_status: Some(200.0),
            results_json: Some("{\"safe\":true}".into()),
            error: None,
        }],
        state_json: Some("{\"version\":1}".into()),
    }
}

/// retain the source response metadata for one normal representation
fn metadata(content_type: &str) -> CameraAiReadMetadata {
    CameraAiReadMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_disposition: None,
        content_length: None,
        content_type: content_type.into(),
        rate_headers: vec![],
        status: 200,
        surrogate_control: "no-store",
        x_content_type_options: None,
        x_robots_tag: None,
    }
}

/// construct one source case before exact wire encoding
fn response(name: &str) -> (CameraAiReadResponse, &'static str) {
    match name {
        "status" => (
            CameraAiReadResponse {
                body: CameraAiReadBody::Status(status()),
                metadata: metadata("application/json; charset=utf-8"),
            },
            "status:cursor-input:5",
        ),
        "run" => (
            CameraAiReadResponse {
                body: CameraAiReadBody::Run(run()),
                metadata: metadata("application/json; charset=utf-8"),
            },
            "run:run-fixture",
        ),
        "image" => {
            let mut metadata = metadata("image/jpeg");
            metadata.content_disposition = Some("inline");
            metadata.content_length = Some(4);
            metadata.x_content_type_options = Some("nosniff");
            (
                CameraAiReadResponse {
                    body: CameraAiReadBody::Artifact(vec![0xff, 0xd8, 0xff, 0xd9]),
                    metadata,
                },
                "artifact:run-fixture:image",
            )
        }
        "text" => {
            let bytes = b"<script>inert evidence</script>".to_vec();
            let mut metadata = metadata("text/plain; charset=utf-8");
            metadata.content_disposition = Some("attachment; filename=\"camera-evidence.txt\"");
            metadata.content_length = Some(bytes.len());
            metadata.x_content_type_options = Some("nosniff");
            (
                CameraAiReadResponse {
                    body: CameraAiReadBody::Artifact(bytes),
                    metadata,
                },
                "artifact:run-fixture:text",
            )
        }
        _ => unreachable!(),
    }
}

/// write the exact observation row used by the TypeScript differential
fn row(name: &str, method: CameraAiReadMethod, response: &CameraAiWireResponse, trace: &str) {
    let mut representation = String::new();
    // preserve every source byte before native HEAD suppression
    for byte in response.representation() {
        write!(&mut representation, "{byte:02x}").unwrap();
    }
    let mut wire = String::new();
    // include only bytes transmitted by the selected method
    for byte in response.transmitted_body(method).unwrap_or_default() {
        write!(&mut wire, "{byte:02x}").unwrap();
    }
    println!(
        "{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{representation}\t{wire}\t{trace}",
        response.metadata.status,
        response
            .metadata
            .content_length
            .map_or_else(|| "-".into(), |value| value.to_string()),
        response.metadata.cache_control,
        response.metadata.cdn_cache_control,
        response.metadata.surrogate_control,
        response.metadata.content_type,
        response.metadata.content_disposition.unwrap_or("-"),
        response.metadata.x_content_type_options.unwrap_or("-"),
        response.metadata.x_robots_tag.unwrap_or("-"),
    );
}

// compare all three read routes and both artifact header branches
#[test]
fn emits_camera_ai_read_wire() {
    println!("camera ai read wire begin");
    // retain the TypeScript fixture's method-major case order
    for (suffix, method) in [
        ("get", CameraAiReadMethod::Get),
        ("head", CameraAiReadMethod::Head),
    ] {
        // retain each route's order within the selected method
        for name in ["status", "run", "image", "text"] {
            let (response, trace) = response(name);
            let wire = encode_camera_ai_read_response(response).unwrap();
            row(&format!("{name}-{suffix}"), method, &wire, trace);
        }
    }
    println!("camera ai read wire end");
}
