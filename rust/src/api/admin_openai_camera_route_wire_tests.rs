use std::fmt::Write as _;

use crate::http::buffered_response::ContentLengthPlan;

use super::*;
use crate::api::admin_openai_camera::{
    AdminOpenaiCameraApiEnvelope, AdminOpenaiCameraResponseBody, AdminOpenaiCameraStatus,
    OpenaiCameraCachedJsonValue as Json, OpenaiCameraPipelineState, OpenaiPhysicalLane,
};

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// construct one complete ordinary cached terminal value
fn terminal(checked_at: f64, tail_camera_id: Option<&str>, covered_camera_id: &str) -> Json {
    Json::Object(vec![
        ("lastCheckedAt".into(), Json::Number(checked_at)),
        ("lastFullScanAt".into(), Json::Null),
        ("nextCheckAt".into(), Json::Number(checked_at + 300_000.0)),
        (
            "tailCameraId".into(),
            tail_camera_id
                .map(|value| Json::String(value.into()))
                .unwrap_or(Json::Null),
        ),
        ("stableRounds".into(), Json::Number(2.0)),
        ("uncertain".into(), Json::Boolean(false)),
        ("coverage".into(), Json::String("full".into())),
        (
            "coveredCameraIds".into(),
            Json::Array(vec![Json::String(covered_camera_id.into())]),
        ),
        ("errors".into(), Json::Array(Vec::new())),
    ])
}

/// retain the JavaScript numeric-property order rather than lexical map order
fn cached_state() -> OpenaiCameraPipelineState {
    OpenaiCameraPipelineState {
        fields: vec![
            ("version".into(), Json::Number(1.0)),
            ("lastStartedSlot".into(), Json::Number(1_800_000_000_000.0)),
            ("lastCompletedAt".into(), Json::Number(1_800_000_001_000.0)),
            ("cameras".into(), Json::Object(Vec::new())),
            (
                "terminals".into(),
                Json::Object(vec![
                    ("7".into(), terminal(1_800_000_002_000.0, None, "4581")),
                    (
                        "14".into(),
                        terminal(1_800_000_003_000.0, Some("9166"), "9166"),
                    ),
                ]),
            ),
        ],
    }
}

/// construct the exact runtime status projection used by the source fixture
fn response() -> AdminOpenaiCameraResponse {
    AdminOpenaiCameraResponse {
        envelope: AdminOpenaiCameraApiEnvelope::Route {
            body: AdminOpenaiCameraResponseBody::Status(Box::new(AdminOpenaiCameraStatus {
                enabled: true,
                configured: true,
                active: true,
                missing_configuration: Vec::new(),
                model: Some("fixture-model".into()),
                detail: "auto".into(),
                prompt: "private reviewed classification prompt".into(),
                prompt_version: "2026-10-23.4".into(),
                storage_available: true,
                state: Some(cached_state()),
                cameras: vec![AdminOpenaiCameraDefinition {
                    camera_id: "9166".into(),
                    terminal_id: "14".into(),
                    order: 2.0,
                    marker_id: "9166".into(),
                    physical_lanes: vec![OpenaiPhysicalLane {
                        lane_id: "lane-1".into(),
                        section_ids: vec!["section-b".into(), "section-a".into()],
                    }],
                }],
            })),
            wsf_status: STATUS,
        },
        metadata: AdminOpenaiCameraResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status: 200,
            surrogate_control: "no-store",
            x_robots_tag: None,
        },
    }
}

/// print exact metadata and transmitted bytes for TypeScript comparison
fn row(name: &str, method: AdminOpenaiCameraReadMethod, response: &AdminOpenaiCameraWireResponse) {
    let plan = response.plan(method, Freshness::default());
    let ContentLengthPlan::Set(length) = plan.content_length else {
        panic!("missing complete representation length");
    };
    let mut bytes = String::new();
    // include transmitted bytes only
    for byte in plan.body.unwrap_or_default() {
        write!(&mut bytes, "{byte:02x}").unwrap();
    }
    println!(
        "{name}\t{}\t{length}\t{}\t{}\t{}\t{}\t{}\t{}\t{bytes}",
        plan.status,
        plan.etag.as_deref().unwrap_or("-"),
        response.metadata.cache_control,
        response.metadata.cdn_cache_control,
        response.metadata.surrogate_control,
        response.metadata.content_type,
        response.metadata.x_robots_tag.unwrap_or("-"),
    );
}

/// compare one source representation through GET and implicit HEAD
#[test]
fn emits_admin_openai_camera_wire() {
    let response = encode_admin_openai_camera_response(response()).unwrap();
    println!("admin openai camera wire begin");
    row("camera-get", AdminOpenaiCameraReadMethod::Get, &response);
    row("camera-head", AdminOpenaiCameraReadMethod::Head, &response);
    println!("admin openai camera wire end");
}
