use std::fmt::Write as _;

use crate::http::{buffered_response::ContentLengthPlan, freshness::Freshness};

use super::*;

/// Build the stable source metadata observed after ordinary API policy.
fn metadata(status: u16, x_robots_tag: Option<&'static str>) -> CameraDetectCurrentMetadata {
    CameraDetectCurrentMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        rate_headers: Vec::new(),
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}

/// Construct the inert detector object in its actual response order.
fn detector_body() -> CameraDiagnosticJsonValue {
    CameraDiagnosticJsonValue::Object(vec![
        (
            "detections".into(),
            CameraDiagnosticJsonValue::Array(Vec::new()),
        ),
        (
            "meta".into(),
            CameraDiagnosticJsonValue::Object(vec![(
                "source".into(),
                CameraDiagnosticJsonValue::String("fixture".into()),
            )]),
        ),
    ])
}

/// Encode one exact raw route observation.
fn response(success: bool) -> CameraDetectCurrentWireResponse {
    encode_camera_detect_current(CameraDetectCurrentResponse {
        body: if success {
            CameraDetectCurrentBody::Detector(detector_body())
        } else {
            CameraDetectCurrentBody::Error("Detector unavailable")
        },
        metadata: metadata(if success { 200 } else { 502 }, None),
    })
    .unwrap()
}

/// Print one source-compatible metadata and byte row.
fn row(name: &str, response: &CameraDetectCurrentWireResponse) {
    let mut body = String::new();
    // Include every raw response byte, including the terminal newline.
    for byte in response.representation() {
        write!(&mut body, "{byte:02x}").unwrap();
    }
    println!(
        "{name}\t{}\t-\t-\t{}\t{}\t{}\t{}\t{}\t{body}",
        response.metadata.status,
        response.metadata.cache_control,
        response.metadata.cdn_cache_control,
        response.metadata.surrogate_control,
        response.metadata.content_type,
        response.metadata.x_robots_tag.unwrap_or("-"),
    );
}

// Compare both source branches and both fixed local failures with actual TypeScript.
#[test]
fn emits_camera_detect_current_wire() {
    println!("camera detect current wire begin");
    row("url", &response(true));
    row("frame", &response(true));
    row("invalid-url", &response(false));
    row("unknown-frame", &response(false));
    println!("camera detect current wire end");
}

// Outer owner errors alone retain buffered ETag, length and API error metadata.
#[test]
fn owner_error_uses_the_buffered_sender() {
    let response = encode_camera_detect_current(CameraDetectCurrentResponse {
        body: CameraDetectCurrentBody::OwnerError {
            error: "Administrator access required",
            wsf_status: WsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: Some(false),
            },
        },
        metadata: metadata(403, Some("noindex, noarchive")),
    })
    .unwrap();
    let plan = response.buffered_plan(Freshness::default()).unwrap();
    assert!(plan.etag.is_some());
    assert_eq!(
        plan.content_length,
        ContentLengthPlan::Set(response.representation().len())
    );
    assert_eq!(plan.body, Some(response.representation()));
    assert!(!response.representation().ends_with(b"\n"));
}

// Raw successes and controller failures never invent buffered entity metadata.
#[test]
fn raw_results_bypass_the_buffered_sender() {
    assert!(response(true).buffered_plan(Freshness::default()).is_none());
    assert!(
        response(false)
            .buffered_plan(Freshness::default())
            .is_none()
    );
}
