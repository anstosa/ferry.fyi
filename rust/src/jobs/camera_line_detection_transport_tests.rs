use super::*;

const SERVICE_SOURCE: &str = include_str!("../../../server/lib/cameraLineDetection.ts");

/// select one exact active camera for focused transitions.
fn target(camera_id: &str) -> CameraLineDetectionTransportTarget {
    select_camera_line_detection_transport(
        AdminOperationName::CameraLineDetectionRefresh,
        camera_id,
    )
    .expect("active camera transport")
}

/// observe successful image headers and complete their body.
fn image_context(
    camera_id: &str,
    content_type: Option<&str>,
    bytes: &[u8],
) -> CameraLineDetectorContext {
    target(camera_id)
        .image_request()
        .observe_headers(200, content_type.map(str::to_owned))
        .expect("successful image headers")
        .complete(bytes.to_vec())
}

/// construct one decoded detector object.
fn detector_body() -> DetectorJsonValue {
    DetectorJsonValue::Object(vec![(
        "detections".to_owned(),
        DetectorJsonValue::Array(vec![DetectorJsonValue::Object(vec![
            (
                "label".to_owned(),
                DetectorJsonValue::String("car".to_owned()),
            ),
            ("confidence".to_owned(), DetectorJsonValue::Number(0.95)),
            (
                "box".to_owned(),
                DetectorJsonValue::Object(vec![
                    ("x".to_owned(), DetectorJsonValue::Number(0.1)),
                    ("y".to_owned(), DetectorJsonValue::Number(0.2)),
                    ("width".to_owned(), DetectorJsonValue::Number(0.3)),
                    ("height".to_owned(), DetectorJsonValue::Number(0.4)),
                ]),
            ),
        ])]),
    )])
}

/// prove only the ordinary operation and exact generated roster select.
#[test]
fn selection_is_closed_over_operation_and_active_catalog() {
    assert_eq!(CAMERA_LINE_DETECTION_CAMERA_IDS.len(), 8);
    // inspect every generated active camera
    for camera_id in CAMERA_LINE_DETECTION_CAMERA_IDS {
        let selected = target(camera_id);
        assert_eq!(selected.camera_id(), *camera_id);
        assert!(!selected.image_url().is_empty());
        assert_eq!(
            Some(selected.detector_mask()),
            camera_line_detection_mask(camera_id)
        );
    }
    assert_eq!(
        select_camera_line_detection_transport(
            AdminOperationName::OpenaiCameraLineDetectionRefresh,
            "9174",
        ),
        Err(CameraLineDetectionTransportSelectionError::UnsupportedOperation)
    );
    assert_eq!(
        select_camera_line_detection_transport(
            AdminOperationName::CameraLineDetectionRefresh,
            "9048",
        ),
        Err(CameraLineDetectionTransportSelectionError::UnknownCamera)
    );
    assert_eq!(
        select_camera_line_detection_transport(
            AdminOperationName::CameraLineDetectionRefresh,
            "unknown",
        ),
        Err(CameraLineDetectionTransportSelectionError::UnknownCamera)
    );
}

/// prove image requests preserve implicit GET and the header-only timer.
#[test]
fn image_request_preserves_default_get_and_header_boundaries() {
    let request = target("9174").image_request();
    assert_eq!(request.method(), CameraLineDetectionHttpMethod::DefaultGet);
    assert_eq!(request.url(), target("9174").image_url());
    assert_eq!(request.header_timeout_ms(), 5_000);
    assert_eq!(CAMERA_LINE_DETECTION_TRANSPORT_POLICY.retries, 0);

    let absent = target("9174")
        .image_request()
        .observe_headers(200, None)
        .unwrap();
    assert_eq!(
        absent.content_type(),
        CAMERA_LINE_DETECTION_IMAGE_DEFAULT_CONTENT_TYPE
    );
    let empty = target("9174")
        .image_request()
        .observe_headers(299, Some(String::new()))
        .unwrap();
    assert_eq!(empty.content_type(), "");
    assert_eq!(
        target("9174")
            .image_request()
            .observe_headers(199, None)
            .unwrap_err()
            .source_message(),
        "Image HTTP 199"
    );
    assert_eq!(
        target("9174")
            .image_request()
            .observe_headers(300, None)
            .unwrap_err()
            .source_message(),
        "Image HTTP 300"
    );
}

/// prove an image body error cannot advance into detector construction.
#[test]
fn image_body_failure_retains_exact_phase_and_error() {
    let pending = target("9174")
        .image_request()
        .observe_headers(200, None)
        .unwrap();
    assert_eq!(
        pending.fail("fixture body failure"),
        CameraLineDetectionBodyReadFailure {
            error: "fixture body failure",
            phase: CameraLineDetectionFailurePhase::Image,
        }
    );
}

/// prove endpoint absence is checked only after image body completion.
#[test]
fn endpoint_absence_occurs_after_complete_image_body() {
    let context = image_context("9174", None, &[1, 2, 3]);
    assert_eq!(context.image(), [1, 2, 3]);
    let missing = context
        .prepare_detector(CameraLineDetectorConfiguration::endpoint(None))
        .unwrap_err();
    assert_eq!(
        missing.source_message(),
        "CAR_DETECTION_ENDPOINT is not configured"
    );
    let empty = image_context("9174", None, &[1])
        .prepare_detector(CameraLineDetectorConfiguration::endpoint(Some("")))
        .unwrap_err();
    assert_eq!(empty, DetectorEndpointMissing);
}

/// prove injected detection takes precedence and carries no transport timer.
#[test]
fn injected_detector_preserves_context_without_endpoint_requirement() {
    let dispatch = image_context("9174", Some(""), &[9, 8, 7])
        .prepare_detector(CameraLineDetectorConfiguration::injected(Some(
            "fixture:ignored-endpoint",
        )))
        .unwrap();
    let CameraLineDetectorDispatch::Injected(input) = dispatch else {
        panic!("injected detector must take precedence");
    };
    assert_eq!(input.camera_id(), "9174");
    assert_eq!(input.content_type(), "");
    assert_eq!(input.image(), [9, 8, 7]);
    assert_eq!(input.image_url(), target("9174").image_url());
}

/// prove the endpoint POST body and headers are byte-exact.
#[test]
fn detector_request_preserves_exact_method_body_headers_and_defaults() {
    let dispatch = image_context("9174", Some(""), &[0, 1, 2, 255])
        .prepare_detector(CameraLineDetectorConfiguration::endpoint(Some(
            "fixture:detector",
        )))
        .unwrap();
    let CameraLineDetectorDispatch::Endpoint(request) = dispatch else {
        panic!("configured endpoint must produce POST request");
    };
    assert_eq!(request.method(), CameraLineDetectionHttpMethod::Post);
    assert_eq!(request.header_timeout_ms(), 5_000);
    assert_eq!(request.url(), "fixture:detector");
    assert_eq!(request.body(), [0, 1, 2, 255]);
    assert_eq!(
        request.headers(),
        [
            (
                "Content-Type",
                CAMERA_LINE_DETECTION_DETECTOR_DEFAULT_CONTENT_TYPE,
            ),
            ("X-Camera-Id", "9174"),
            (
                "X-Detection-Areas",
                camera_line_detection_mask("9174").unwrap(),
            ),
            ("X-Image-Url", target("9174").image_url()),
        ]
    );

    let CameraLineDetectorDispatch::Endpoint(defaulted_image) = image_context("9174", None, &[4])
        .prepare_detector(CameraLineDetectorConfiguration::endpoint(Some(
            "fixture:detector",
        )))
        .unwrap()
    else {
        panic!("configured endpoint must produce request");
    };
    assert_eq!(
        defaulted_image.headers()[0],
        (
            "Content-Type",
            CAMERA_LINE_DETECTION_IMAGE_DEFAULT_CONTENT_TYPE
        )
    );
}

/// prove detector non-ok headers stop before json parsing.
#[test]
fn detector_headers_preserve_ok_range_and_exact_failure_message() {
    let request = match image_context("9174", None, &[1])
        .prepare_detector(CameraLineDetectorConfiguration::endpoint(Some(
            "fixture:detector",
        )))
        .unwrap()
    {
        CameraLineDetectorDispatch::Endpoint(request) => request,
        CameraLineDetectorDispatch::Injected(_) => panic!("expected endpoint"),
    };
    assert_eq!(
        request.observe_headers(429).unwrap_err().source_message(),
        "Detector HTTP 429"
    );
    let request = match image_context("9174", None, &[1])
        .prepare_detector(CameraLineDetectorConfiguration::endpoint(Some(
            "fixture:detector",
        )))
        .unwrap()
    {
        CameraLineDetectorDispatch::Endpoint(request) => request,
        CameraLineDetectorDispatch::Injected(_) => panic!("expected endpoint"),
    };
    assert_eq!(request.observe_headers(299).unwrap().camera_id(), "9174");
}

/// prove json body failures and decoded validation remain separate.
#[test]
fn detector_json_boundary_preserves_read_and_shape_failures() {
    let request = match image_context("9174", None, &[1])
        .prepare_detector(CameraLineDetectorConfiguration::endpoint(Some(
            "fixture:detector",
        )))
        .unwrap()
    {
        CameraLineDetectorDispatch::Endpoint(request) => request,
        CameraLineDetectorDispatch::Injected(_) => panic!("expected endpoint"),
    };
    let pending = request.observe_headers(200).unwrap();
    assert_eq!(
        pending.fail("fixture json failure"),
        CameraLineDetectionBodyReadFailure {
            error: "fixture json failure",
            phase: CameraLineDetectionFailurePhase::Detector,
        }
    );

    let missing = parse_detector_response(&DetectorJsonValue::Null).unwrap_err();
    assert_eq!(
        detector_response_error_message(missing),
        "Detector response missing detections array"
    );
    let wrong_type = parse_detector_response(&DetectorJsonValue::Object(vec![(
        "detections".to_owned(),
        DetectorJsonValue::Bool(true),
    )]))
    .unwrap_err();
    assert_eq!(
        detector_response_error_message(wrong_type),
        "Detector response detections must be an array"
    );
    let malformed = parse_detector_response(&DetectorJsonValue::Object(vec![(
        "detections".to_owned(),
        DetectorJsonValue::Array(vec![DetectorJsonValue::Object(Vec::new())]),
    )]))
    .unwrap_err();
    assert_eq!(
        detector_response_error_message(malformed),
        "Detector response contains malformed detection"
    );
}

/// prove a successful decoded body uses the accepted projection.
#[test]
fn decoded_detector_body_returns_exact_typed_values() {
    let request = match image_context("9174", Some("image/png"), &[1])
        .prepare_detector(CameraLineDetectorConfiguration::endpoint(Some(
            "fixture:detector",
        )))
        .unwrap()
    {
        CameraLineDetectorDispatch::Endpoint(request) => request,
        CameraLineDetectorDispatch::Injected(_) => panic!("expected endpoint"),
    };
    assert_eq!(request.headers()[0], ("Content-Type", "image/png"));
    let parsed = request
        .observe_headers(200)
        .unwrap()
        .complete(&detector_body())
        .unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].label, "car");
    assert_eq!(parsed[0].confidence, 0.95);
    assert_eq!(parsed[0].r#box.width, 0.3);
}

/// prove implementation remains bound to current source branches.
#[test]
fn transport_contract_tracks_current_typescript_source() {
    // check every source branch
    for source in [
        "config.imageUrl,\n      undefined,\n      \"Image request\"",
        "contentType: response.headers.get(\"content-type\") ?? \"image/jpeg\"",
        "if (this.detector) {\n      return await this.detector(context);\n    }",
        "throw new Error(\"CAR_DETECTION_ENDPOINT is not configured\")",
        "\"Content-Type\": context.contentType || \"application/octet-stream\"",
        "\"X-Camera-Id\": cameraId",
        "\"X-Detection-Areas\": JSON.stringify(getDetectorAreaMask(config))",
        "\"X-Image-Url\": config.imageUrl",
        "throw new Error(`Image HTTP ${response.status}`)",
        "throw new Error(`Detector HTTP ${response.status}`)",
    ] {
        assert!(
            SERVICE_SOURCE.contains(source),
            "missing source branch: {source}"
        );
    }
}
