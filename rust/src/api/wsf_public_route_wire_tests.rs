use super::*;
use crate::{
    contract::{
        CameraAreaOccupancyState, CameraAreaOccupancyType, CameraFrameStatus,
        CameraLineDetectionStatus,
    },
    http::buffered_response::ContentLengthPlan,
};

const READY: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// Build one representative cached-only status.
fn detection_status() -> CameraLineDetectionStatus {
    CameraLineDetectionStatus {
        area_states: vec![CameraAreaOccupancy {
            area_id: "queue".into(),
            label: "Holding lane".into(),
            state: CameraAreaOccupancyState::Full,
            r#type: CameraAreaOccupancyType::QueueLane,
        }],
        camera_id: "9164".into(),
        detections: None,
        image_url: "https://example.invalid/9164.jpg".into(),
        reviewed: true,
        checked_at: 120.0,
        error: None,
    }
}

#[test]
fn route_and_error_envelopes_preserve_opposite_field_order() {
    let route = route_bytes(200, br#"{"id":"7"}"#.to_vec(), READY, None);
    assert_eq!(
        route.representation(),
        br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"id":"7"}}"#
    );
    let error = internal_error(READY);
    assert_eq!(
        error.representation(),
        br#"{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#
    );
}

#[test]
fn buffered_head_preserves_representation_length_without_body() {
    let response = route_bytes(200, b"{}".to_vec(), READY, None);
    let get = response.plan_read(WsfPublicReadMethod::Get, Freshness::default());
    let head = response.plan_read(WsfPublicReadMethod::Head, Freshness::default());
    assert_eq!(
        get.content_length,
        ContentLengthPlan::Set(response.representation().len())
    );
    assert_eq!(head.content_length, get.content_length);
    assert_eq!(get.body, Some(response.representation()));
    assert_eq!(head.body, None);
}

#[test]
fn camera_frame_writer_matches_actual_typescript_property_order() {
    let frame = CameraFrameStatus {
        camera_id: "9172".into(),
        checked_at: 110.0,
        error: None,
        frame_token: Some("token-9172".into()),
        frame_updated_at: Some(100.0),
        image_url: "https://example.invalid/9172.jpg".into(),
        is_stale: false,
    };
    let mut frames = CameraFrameStatusResponse::new();
    frames.insert("9172".into(), frame);
    assert_eq!(
        encode_camera_frame_body(&frames, &["9172".into()], Some(100.0)).unwrap(),
        br#"{"frames":{"9172":{"cameraId":"9172","checkedAt":110,"error":null,"frameToken":"token-9172","frameUpdatedAt":100,"imageUrl":"https://example.invalid/9172.jpg","isStale":false}},"sourceUpdatedAt":100}"#
    );
}

#[test]
fn cached_line_detection_writer_omits_qa_details() {
    let mut detections = CameraLineDetectionResponse::new();
    detections.insert("9164".into(), detection_status());
    let status_wire_orders = [(
        "9164".into(),
        CameraLineDetectionStatusWireOrder::CachedSuccess,
    )]
    .into_iter()
    .collect();
    assert_eq!(
        encode_camera_line_detection_body(
            &detections,
            &["9164".into()],
            &status_wire_orders,
        )
        .unwrap(),
        br#"{"9164":{"areaStates":[{"areaId":"queue","label":"Holding lane","state":"full","type":"queue_lane"}],"cameraId":"9164","imageUrl":"https://example.invalid/9164.jpg","reviewed":true,"checkedAt":120,"error":null}}"#
    );
}

#[test]
fn mixed_width_camera_ids_follow_ecmascript_own_key_order() {
    let mut detections = CameraLineDetectionResponse::new();
    // map storage is deliberately lexical and cannot define public JSON order
    for camera_id in ["10", "2", "01", "C"] {
        let mut status = detection_status();
        status.camera_id = camera_id.into();
        detections.insert(camera_id.into(), status);
    }
    let status_wire_orders = ["10", "2", "01", "C"]
        .into_iter()
        .map(|camera_id| {
            (
                camera_id.into(),
                CameraLineDetectionStatusWireOrder::CachedSuccess,
            )
        })
        .collect();
    let encoded = encode_camera_line_detection_body(
        &detections,
        &["2".into(), "10".into(), "01".into(), "C".into()],
        &status_wire_orders,
    )
    .unwrap();
    let json = String::from_utf8(encoded).unwrap();
    assert!(json.starts_with(r#"{"2":{"areaStates"#));
    assert!(json.contains(r#"},"10":{"areaStates"#));
    assert!(json.contains(r#"},"01":{"areaStates"#));
    assert!(json.contains(r#"},"C":{"areaStates"#));
}

#[test]
fn no_cache_status_retains_get_empty_status_field_order() {
    let mut status = detection_status();
    status.camera_id = "1233".into();
    status.error = Some("No cached line detection status".into());
    status.image_url = "https://example.invalid/1233.jpg".into();
    let mut detections = CameraLineDetectionResponse::new();
    detections.insert("1233".into(), status);
    let status_wire_orders = [(
        "1233".into(),
        CameraLineDetectionStatusWireOrder::EmptyOrFailed,
    )]
    .into_iter()
    .collect();
    assert_eq!(
        encode_camera_line_detection_body(
            &detections,
            &["1233".into()],
            &status_wire_orders,
        )
        .unwrap(),
        br#"{"1233":{"areaStates":[{"areaId":"queue","label":"Holding lane","state":"full","type":"queue_lane"}],"cameraId":"1233","checkedAt":120,"error":"No cached line detection status","imageUrl":"https://example.invalid/1233.jpg","reviewed":true}}"#
    );
}

#[test]
fn invalid_camera_ids_preserve_request_order() {
    let response = route_bytes(
        400,
        invalid_camera_ids_body("Invalid camera ids", &["bad".into(), "9162".into()]),
        READY,
        None,
    );
    assert_eq!(response.status, 400);
    assert_eq!(response.x_robots_tag, None);
    assert_eq!(
        response.representation(),
        br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"Invalid camera ids","invalidCameraIds":["bad","9162"]}}"#
    );
}

#[test]
fn missing_optional_status_fields_remain_absent() {
    let status = WsfStatus {
        core_ready: None,
        offline: true,
        warming: None,
    };
    let response = route_bytes(200, b"{}".to_vec(), status, None);
    assert_eq!(
        response.representation(),
        br#"{"wsfStatus":{"offline":true},"body":{}}"#
    );
}
