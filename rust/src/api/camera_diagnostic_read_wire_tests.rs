use std::fmt::Write as _;

use super::*;
use crate::api::camera_diagnostic_reads::{
    CameraCaptureRunSummary, CameraDiagnosticResponseBody, CameraDiagnosticResponseMetadata,
};

/// construct one ordinary capture summary
fn capture_run() -> CameraCaptureRunSummary {
    CameraCaptureRunSummary {
        camera_ids: vec!["9166".into()],
        created_at: Some("2026-11-25T20:00:00.000Z".into()),
        duplicate_frames: 1.0,
        failed_frames: 0.0,
        image_limit: 10.0,
        imported_frames: 2.0,
        interval_seconds: 30.0,
        log_tail: "complete\n".into(),
        rounds_completed: 3.0,
        session_id: "fixture-run".into(),
        status: "completed".into(),
        stored_bytes: 4_096.0,
        stored_frames: 8.0,
    }
}

/// return the exact source fixture body and content type for one case
fn response(name: &str) -> CameraDiagnosticResponse {
    let (content_type, body) = match name {
        "public-annotations" => (
            "application/json; charset=utf-8",
            CameraDiagnosticResponseBody::Exact(b"{ \"schemaVersion\": 2 }\n".to_vec()),
        ),
        "public-overrides" => (
            "application/json; charset=utf-8",
            CameraDiagnosticResponseBody::Exact(
                b"{\n  \"9166\": {\"orderFromTerminal\": 2}\n}\n".to_vec(),
            ),
        ),
        "public-benchmark" | "admin-benchmark" => (
            "application/json; charset=utf-8",
            CameraDiagnosticResponseBody::Exact(
                b"{\n  \"frames\": [{\"cameraId\":\"9166\",\"contentType\":\"image/jpeg\",\"file\":\"frames/frame-1.jpg\",\"frameId\":\"frame-1\"}]\n}\n"
                    .to_vec(),
            ),
        ),
        "public-labels" => (
            "application/json; charset=utf-8",
            CameraDiagnosticResponseBody::Exact(
                b"{\"frames\":{\"frame-1\":{\"notes\":\"ordinary\"}}}\n".to_vec(),
            ),
        ),
        "public-captures" => (
            "application/json; charset=utf-8",
            CameraDiagnosticResponseBody::CaptureRuns(vec![capture_run()]),
        ),
        "public-frame" | "admin-frame-head" => (
            "image/jpeg",
            CameraDiagnosticResponseBody::Exact(vec![0xff, 0xd8, 0xff, 0xd9]),
        ),
        _ => unreachable!(),
    };
    CameraDiagnosticResponse {
        body,
        metadata: CameraDiagnosticResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: content_type.into(),
            rate_headers: Vec::new(),
            status: 200,
            surrogate_control: "no-store",
            x_robots_tag: None,
        },
    }
}

/// print exact raw metadata and transmitted bytes for source comparison
fn row(name: &str, method: CameraDiagnosticWireMethod, response: &CameraDiagnosticWireResponse) {
    let mut bytes = String::new();
    // include native-transmitted bytes only
    for byte in response.transmitted_body(method).unwrap_or_default() {
        write!(&mut bytes, "{byte:02x}").unwrap();
    }
    println!(
        "{name}\t{}\t-\t-\t{}\t{}\t{}\t{}\t{}\t{bytes}",
        response.metadata.status,
        response.metadata.cache_control,
        response.metadata.cdn_cache_control,
        response.metadata.surrogate_control,
        response.metadata.content_type,
        response.metadata.x_robots_tag.unwrap_or("-"),
    );
}

/// compare every read type plus owner success and implicit HEAD
#[test]
fn emits_camera_diagnostic_read_wire() {
    println!("camera diagnostic read wire begin");
    // preserve fixture order for deterministic source comparison
    for name in [
        "public-annotations",
        "public-overrides",
        "public-benchmark",
        "public-labels",
        "public-captures",
        "public-frame",
        "admin-benchmark",
        "admin-frame-head",
    ] {
        let response = encode_camera_diagnostic_response(response(name)).unwrap();
        let method = if name == "admin-frame-head" {
            CameraDiagnosticWireMethod::Head
        } else {
            CameraDiagnosticWireMethod::Get
        };
        row(name, method, &response);
    }
    println!("camera diagnostic read wire end");
}

// Owner middleware errors retain the ordinary buffered sender, not the raw file path.
#[test]
fn owner_error_uses_buffered_metadata_and_head() {
    let response = encode_camera_diagnostic_response(CameraDiagnosticResponse {
        body: CameraDiagnosticResponseBody::OwnerError {
            error: "Administrator access required",
            wsf_status: WsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: Some(false),
            },
        },
        metadata: CameraDiagnosticResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8".into(),
            rate_headers: Vec::new(),
            status: 403,
            surrogate_control: "no-store",
            x_robots_tag: Some("noindex, noarchive"),
        },
    })
    .unwrap();
    let plan = response
        .buffered_plan(CameraDiagnosticWireMethod::Head, Freshness::default())
        .unwrap();
    assert!(plan.etag.is_some());
    assert_eq!(
        plan.content_length,
        crate::http::buffered_response::ContentLengthPlan::Set(response.representation().len())
    );
    assert!(plan.body.is_none());
}
