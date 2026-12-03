//! Detector response validation and camera occupancy/status projection.

use std::cmp::Ordering;

pub use crate::contract::{
    CameraAreaOccupancy, CameraAreaOccupancyState, CameraAreaOccupancyType, CameraDetectionArea,
    CameraDetectionCameraConfig as CameraDetectionConfig, CameraDetectionPoint,
    CameraLineDetectionDisposition, CameraLineDetectionResult, CameraLineDetectionStatus,
    CameraLineVehicleDetection, VehicleDetection, VehicleDetectionBox,
};

pub const CAMERA_MAJORITY_OCCUPANCY_THRESHOLD: f64 = 0.5;
pub const CAMERA_FULL_OCCUPANCY_THRESHOLD: f64 = 0.85;

/// Represent decoded detector JSON without admitting malformed shapes into typed records.
#[derive(Clone, Debug, PartialEq)]
pub enum DetectorJsonValue {
    Array(Vec<DetectorJsonValue>),
    Bool(bool),
    Null,
    Number(f64),
    Object(Vec<(String, DetectorJsonValue)>),
    String(String),
}

/// Identify the source's three detector response validation failures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DetectorResponseError {
    MalformedDetection { index: usize },
    MissingDetections,
    DetectionsNotArray,
}

/// Validate a decoded endpoint body before occupancy evaluation.
pub fn parse_detector_response(
    body: &DetectorJsonValue,
) -> Result<Vec<VehicleDetection>, DetectorResponseError> {
    let DetectorJsonValue::Object(fields) = body else {
        return Err(DetectorResponseError::MissingDetections);
    };
    let Some(detections) = object_field(fields, "detections") else {
        return Err(DetectorResponseError::MissingDetections);
    };
    let DetectorJsonValue::Array(detections) = detections else {
        return Err(DetectorResponseError::DetectionsNotArray);
    };
    let mut parsed = Vec::with_capacity(detections.len());
    // reject the entire response at the first malformed detection
    for (index, detection) in detections.iter().enumerate() {
        let Some(detection) = parse_vehicle_detection(detection) else {
            return Err(DetectorResponseError::MalformedDetection { index });
        };
        parsed.push(detection);
    }
    Ok(parsed)
}

/// Resolve the last decoded object property like JSON.parse object construction.
fn object_field<'a>(
    fields: &'a [(String, DetectorJsonValue)],
    name: &str,
) -> Option<&'a DetectorJsonValue> {
    fields
        .iter()
        .rev()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

/// Validate one detector object and its finite numeric fields.
fn parse_vehicle_detection(value: &DetectorJsonValue) -> Option<VehicleDetection> {
    let DetectorJsonValue::Object(fields) = value else {
        return None;
    };
    let DetectorJsonValue::String(label) = object_field(fields, "label")? else {
        return None;
    };
    let confidence = finite_number(object_field(fields, "confidence")?)?;
    let detection_box = parse_vehicle_box(object_field(fields, "box")?)?;
    Some(VehicleDetection {
        r#box: detection_box,
        confidence,
        label: label.clone(),
    })
}

/// Validate one detector box object and all four finite coordinates.
fn parse_vehicle_box(value: &DetectorJsonValue) -> Option<VehicleDetectionBox> {
    let DetectorJsonValue::Object(fields) = value else {
        return None;
    };
    Some(VehicleDetectionBox {
        height: finite_number(object_field(fields, "height")?)?,
        width: finite_number(object_field(fields, "width")?)?,
        x: finite_number(object_field(fields, "x")?)?,
        y: finite_number(object_field(fields, "y")?)?,
    })
}

/// Accept only decoded JSON numbers that satisfy Number.isFinite.
fn finite_number(value: &DetectorJsonValue) -> Option<f64> {
    let DetectorJsonValue::Number(number) = value else {
        return None;
    };
    // nonfinite decoded fixtures are malformed even though JSON cannot encode them
    if !number.is_finite() {
        return None;
    }
    Some(*number)
}

/// Clamp with JavaScript Math.min/Math.max NaN propagation.
fn clamp(value: f64, minimum: f64, maximum: f64) -> f64 {
    // Math.min and Math.max return NaN when any operand is NaN
    if value.is_nan() || minimum.is_nan() || maximum.is_nan() {
        return f64::NAN;
    }
    value.max(minimum).min(maximum)
}

/// Reproduce Math.min including NaN propagation for projected values.
fn math_min(values: impl IntoIterator<Item = f64>) -> f64 {
    let mut minimum = f64::INFINITY;
    // scan every argument because any NaN makes the complete result NaN
    for value in values {
        // return immediately on the first NaN argument
        if value.is_nan() {
            return f64::NAN;
        }
        minimum = minimum.min(value);
    }
    minimum
}

/// Reproduce Math.max including NaN propagation for projected values.
fn math_max(values: impl IntoIterator<Item = f64>) -> f64 {
    let mut maximum = f64::NEG_INFINITY;
    // scan every argument because any NaN makes the complete result NaN
    for value in values {
        // return immediately on the first NaN argument
        if value.is_nan() {
            return f64::NAN;
        }
        maximum = maximum.max(value);
    }
    maximum
}

/// Return the normalized detection center used for polygon classification.
pub fn detection_center(detection_box: &VehicleDetectionBox) -> CameraDetectionPoint {
    [
        clamp(detection_box.x + detection_box.width / 2.0, 0.0, 1.0),
        clamp(detection_box.y + detection_box.height / 2.0, 0.0, 1.0),
    ]
}

/// Apply the source ray-crossing point-in-polygon test.
pub fn point_in_polygon(point: CameraDetectionPoint, polygon: &[CameraDetectionPoint]) -> bool {
    let mut is_inside = false;
    let mut previous = polygon.len() - 1;
    // scan every polygon edge in configured order
    for index in 0..polygon.len() {
        let current_point = polygon[index];
        let previous_point = polygon[previous];
        let crosses_y = (current_point[1] > point[1]) != (previous_point[1] > point[1]);
        // horizontal or same-side edges do not cross the test ray
        if !crosses_y {
            previous = index;
            continue;
        }
        let difference = previous_point[1] - current_point[1];
        // JavaScript's falsey zero divisor falls back to Number.EPSILON
        let denominator = if difference == 0.0 {
            f64::EPSILON
        } else {
            difference
        };
        let crossing_x = (previous_point[0] - current_point[0]) * (point[1] - current_point[1])
            / denominator
            + current_point[0];
        // each crossing to the right toggles inclusion
        if point[0] < crossing_x {
            is_inside = !is_inside;
        }
        previous = index;
    }
    is_inside
}

/// Return whether the label belongs to the exact vehicle label set.
pub fn is_vehicle_detection(detection: &VehicleDetection) -> bool {
    matches!(
        detection.label.to_lowercase().as_str(),
        "bus" | "car" | "motorcycle" | "truck" | "van"
    )
}

/// Return configured area IDs containing one detection center.
fn containing_area_ids(detection: &VehicleDetection, areas: &[CameraDetectionArea]) -> Vec<String> {
    let center = detection_center(&detection.r#box);
    let mut area_ids = Vec::new();
    // preserve configured area order in every classification
    for area in areas {
        // append only polygons that contain the normalized center
        if point_in_polygon(center, &area.polygon) {
            area_ids.push(area.id.clone());
        }
    }
    area_ids
}

/// Filter nonvehicles and classify exclusions before allowed areas.
pub fn classify_camera_detections(
    config: &CameraDetectionConfig,
    detections: &[VehicleDetection],
) -> Vec<CameraLineVehicleDetection> {
    let mut classified = Vec::new();
    // source filtering preserves provider order for QA overlays
    for detection in detections {
        // labels outside the exact vehicle set never reach classification
        if !is_vehicle_detection(detection) {
            continue;
        }
        let allowed_area_ids = containing_area_ids(detection, &config.allowed_areas);
        let excluded_area_ids = containing_area_ids(detection, &config.excluded_areas);
        // excluded polygons override allowed polygons before outside fallback
        let disposition = if !excluded_area_ids.is_empty() {
            CameraLineDetectionDisposition::Excluded
        } else if !allowed_area_ids.is_empty() {
            CameraLineDetectionDisposition::Included
        } else {
            CameraLineDetectionDisposition::Outside
        };
        classified.push(CameraLineVehicleDetection {
            allowed_area_ids,
            r#box: detection.r#box.clone(),
            center: detection_center(&detection.r#box),
            confidence: detection.confidence,
            disposition,
            excluded_area_ids,
            label: detection.label.clone(),
        });
    }
    classified
}

/// Derive the polygon principal axis used for longitudinal coverage.
fn polygon_axis(polygon: &[CameraDetectionPoint]) -> CameraDetectionPoint {
    let mut center = [0.0, 0.0];
    // sum configured points before dividing by polygon length
    for point in polygon {
        center[0] += point[0];
        center[1] += point[1];
    }
    center[0] /= polygon.len() as f64;
    center[1] /= polygon.len() as f64;
    let mut xx = 0.0;
    let mut xy = 0.0;
    let mut yy = 0.0;
    // accumulate the same unnormalized covariance components as the source
    for point in polygon {
        let x = point[0] - center[0];
        let y = point[1] - center[1];
        xx += x * x;
        xy += x * y;
        yy += y * y;
    }
    let angle = (2.0 * xy).atan2(xx - yy) / 2.0;
    [angle.cos(), angle.sin()]
}

/// Project one normalized point onto the polygon axis.
fn project_point(point: CameraDetectionPoint, axis: CameraDetectionPoint) -> f64 {
    point[0] * axis[0] + point[1] * axis[1]
}

/// Project all four detector box corners onto one axis.
fn project_detection_box(
    detection_box: &VehicleDetectionBox,
    axis: CameraDetectionPoint,
) -> (f64, f64) {
    let projections = [
        project_point([detection_box.x, detection_box.y], axis),
        project_point(
            [detection_box.x + detection_box.width, detection_box.y],
            axis,
        ),
        project_point(
            [
                detection_box.x + detection_box.width,
                detection_box.y + detection_box.height,
            ],
            axis,
        ),
        project_point(
            [detection_box.x, detection_box.y + detection_box.height],
            axis,
        ),
    ];
    let start = math_min(projections);
    let end = math_max(projections);
    (start, end)
}

/// Merge sorted vehicle intervals without double-counting overlap.
fn covered_length(intervals: &[(f64, f64)]) -> f64 {
    let mut sorted = intervals.to_vec();
    sorted.sort_by(|left, right| left.0.partial_cmp(&right.0).unwrap_or(Ordering::Equal));
    let mut covered = 0.0;
    let mut current: Option<(f64, f64)> = None;
    // merge every projected interval in ascending start order
    for interval in sorted {
        let Some(active) = current.as_mut() else {
            current = Some(interval);
            continue;
        };
        // overlapping and touching intervals extend the active coverage
        if interval.0 <= active.1 {
            active.1 = active.1.max(interval.1);
            continue;
        }
        covered += active.1 - active.0;
        current = Some(interval);
    }
    // add the final interval after the merge pass
    if let Some(active) = current {
        covered += active.1 - active.0;
    }
    covered
}

/// Measure longitudinal polygon coverage from included vehicle boxes.
pub fn area_spatial_occupancy(area: &CameraDetectionArea, detections: &[VehicleDetection]) -> f64 {
    area_spatial_occupancy_boxes(area, detections.iter().map(|detection| &detection.r#box))
}

/// Measure longitudinal polygon coverage without cloning classified detections.
fn area_spatial_occupancy_boxes<'a>(
    area: &CameraDetectionArea,
    boxes: impl IntoIterator<Item = &'a VehicleDetectionBox>,
) -> f64 {
    let mut boxes = boxes.into_iter().peekable();
    // an empty detection signal has zero occupancy
    if boxes.peek().is_none() {
        return 0.0;
    }
    let axis = polygon_axis(&area.polygon);
    let polygon_projections: Vec<f64> = area
        .polygon
        .iter()
        .map(|point| project_point(*point, axis))
        .collect();
    let polygon_start = math_min(polygon_projections.iter().copied());
    let polygon_end = math_max(polygon_projections.iter().copied());
    let polygon_length = polygon_end - polygon_start;
    // degenerate polygons cannot produce occupancy
    if polygon_length <= f64::EPSILON {
        return 0.0;
    }
    let mut intervals = Vec::new();
    // project, clamp, and retain every positive vehicle interval
    for detection_box in boxes {
        let (start, end) = project_detection_box(detection_box, axis);
        let interval = (
            clamp(start, polygon_start, polygon_end),
            clamp(end, polygon_start, polygon_end),
        );
        // zero-width or reversed intervals do not contribute
        if interval.1 > interval.0 {
            intervals.push(interval);
        }
    }
    clamp(covered_length(&intervals) / polygon_length, 0.0, 1.0)
}

/// Bucket spatial occupancy at the exact source thresholds.
pub fn camera_area_occupancy_state(occupancy: f64) -> CameraAreaOccupancyState {
    // nonpositive occupancy is empty
    if occupancy <= 0.0 {
        return CameraAreaOccupancyState::Empty;
    }
    // values below one half are minority full
    if occupancy < CAMERA_MAJORITY_OCCUPANCY_THRESHOLD {
        return CameraAreaOccupancyState::MinorityFull;
    }
    // values below eighty-five percent are majority full
    if occupancy < CAMERA_FULL_OCCUPANCY_THRESHOLD {
        return CameraAreaOccupancyState::MajorityFull;
    }
    CameraAreaOccupancyState::Full
}

/// Evaluate allowed-area occupancy and optional QA detections.
pub fn evaluate_camera_occupancy(
    camera_id: &str,
    config: &CameraDetectionConfig,
    detections: &[VehicleDetection],
    include_detections: bool,
) -> CameraLineDetectionResult {
    let classified = classify_camera_detections(config, detections);
    let included: Vec<&CameraLineVehicleDetection> = classified
        .iter()
        .filter(|detection| detection.disposition == CameraLineDetectionDisposition::Included)
        .collect();
    let mut area_states = Vec::with_capacity(config.allowed_areas.len());
    // produce exactly one state per allowed area in configured order
    for area in &config.allowed_areas {
        let area_boxes = included
            .iter()
            .filter(|detection| {
                detection
                    .allowed_area_ids
                    .iter()
                    .any(|area_id| area_id == &area.id)
            })
            .map(|detection| &detection.r#box);
        area_states.push(CameraAreaOccupancy {
            area_id: area.id.clone(),
            label: area.label.clone(),
            state: camera_area_occupancy_state(area_spatial_occupancy_boxes(area, area_boxes)),
            r#type: area.r#type,
        });
    }
    CameraLineDetectionResult {
        area_states,
        camera_id: camera_id.to_owned(),
        detections: include_detections.then_some(classified),
        image_url: config.image_url.clone(),
        reviewed: config.reviewed,
    }
}

/// Add service clock and success fields to one occupancy evaluation.
pub fn successful_detection_status(
    camera_id: &str,
    checked_at: f64,
    config: &CameraDetectionConfig,
    detections: &[VehicleDetection],
    include_detections: bool,
) -> CameraLineDetectionStatus {
    let result = evaluate_camera_occupancy(camera_id, config, detections, include_detections);
    CameraLineDetectionStatus {
        area_states: result.area_states,
        camera_id: result.camera_id,
        checked_at,
        detections: result.detections,
        error: None,
        image_url: result.image_url,
        reviewed: result.reviewed,
    }
}

/// Build the exact empty-area fallback for configured or unknown cameras.
pub fn empty_detection_status(
    camera_id: &str,
    checked_at: f64,
    error: String,
    config: Option<&CameraDetectionConfig>,
) -> CameraLineDetectionStatus {
    let area_states = config
        .map(|config| {
            config
                .allowed_areas
                .iter()
                .map(|area| CameraAreaOccupancy {
                    area_id: area.id.clone(),
                    label: area.label.clone(),
                    state: CameraAreaOccupancyState::Empty,
                    r#type: area.r#type,
                })
                .collect()
        })
        .unwrap_or_default();
    CameraLineDetectionStatus {
        area_states,
        camera_id: camera_id.to_owned(),
        checked_at,
        detections: None,
        error: Some(error),
        image_url: config.map_or_else(String::new, |config| config.image_url.clone()),
        reviewed: config.is_some_and(|config| config.reviewed),
    }
}

/// Remove QA-only detections before a status enters the shared cache.
pub fn strip_detection_details(status: &CameraLineDetectionStatus) -> CameraLineDetectionStatus {
    let mut stripped = status.clone();
    stripped.detections = None;
    stripped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::CameraDetectionCameraConfigFrameSize;

    const DETECTION_SOURCE: &str = include_str!("../../../shared/lib/cameraDetection.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/lib/cameraLineDetection.ts");
    const SHARED_TEST_SOURCE: &str =
        include_str!("../../../tests/shared/camera-detection-occupancy.test.ts");

    /// Prove finite numeric detector objects normalize and retain extra-field tolerance.
    #[test]
    fn detector_response_accepts_exact_finite_shape() {
        let parsed = parse_detector_response(&object(vec![
            ("ignored", DetectorJsonValue::Bool(true)),
            (
                "detections",
                DetectorJsonValue::Array(vec![detection_json("CAR", 0.9, 0.1, 0.2)]),
            ),
        ]))
        .expect("valid detector response");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].label, "CAR");
        assert_eq!(parsed[0].confidence, 0.9);
        assert_eq!(parsed[0].r#box.width, 0.2);
    }

    /// Prove the three source response errors and nonfinite number rejection.
    #[test]
    fn detector_response_rejects_missing_array_and_malformed_entries() {
        assert_eq!(
            parse_detector_response(&DetectorJsonValue::Null),
            Err(DetectorResponseError::MissingDetections)
        );
        assert_eq!(
            parse_detector_response(&object(vec![(
                "detections",
                DetectorJsonValue::String("bad".to_owned()),
            )])),
            Err(DetectorResponseError::DetectionsNotArray)
        );
        let malformed = object(vec![(
            "detections",
            DetectorJsonValue::Array(vec![detection_json("car", f64::INFINITY, 0.1, 0.2)]),
        )]);
        assert_eq!(
            parse_detector_response(&malformed),
            Err(DetectorResponseError::MalformedDetection { index: 0 })
        );
    }

    /// Prove vehicle classification preserves provider order and exclusion precedence.
    #[test]
    fn classification_matches_included_excluded_outside_fixture() {
        let config = config();
        let detections = vec![
            vehicle(0.1, 0.1, "car"),
            vehicle(0.46, 0.08, "truck"),
            vehicle(1.1, 0.1, "van"),
            vehicle(0.1, 0.1, "person"),
        ];
        let classified = classify_camera_detections(&config, &detections);
        assert_eq!(classified.len(), 3);
        assert_eq!(
            classified
                .iter()
                .map(|detection| detection.disposition)
                .collect::<Vec<_>>(),
            vec![
                CameraLineDetectionDisposition::Included,
                CameraLineDetectionDisposition::Excluded,
                CameraLineDetectionDisposition::Outside,
            ]
        );
        assert_eq!(classified[0].allowed_area_ids, ["lane_a"]);
        assert_eq!(classified[1].excluded_area_ids, ["intersection"]);
    }

    /// Prove merged longitudinal coverage and exact bucket boundaries.
    #[test]
    fn occupancy_matches_current_geometry_fixture_and_thresholds() {
        let area = lane_area();
        assert_eq!(area_spatial_occupancy(&area, &[]), 0.0);
        assert!((area_spatial_occupancy(&area, &[vehicle(0.1, 0.2, "car")]) - 0.2).abs() < 1e-12);
        assert!(
            (area_spatial_occupancy(&area, &[vehicle(0.1, 0.3, "car"), vehicle(0.4, 0.3, "car")],)
                - 0.6)
                .abs()
                < 1e-12
        );
        assert_eq!(
            camera_area_occupancy_state(0.0),
            CameraAreaOccupancyState::Empty
        );
        assert_eq!(
            camera_area_occupancy_state(0.49),
            CameraAreaOccupancyState::MinorityFull
        );
        assert_eq!(
            camera_area_occupancy_state(0.5),
            CameraAreaOccupancyState::MajorityFull
        );
        assert_eq!(
            camera_area_occupancy_state(0.85),
            CameraAreaOccupancyState::Full
        );
    }

    /// Prove occupancy excludes intersection signals and QA details are opt-in only.
    #[test]
    fn result_and_cache_projection_enforce_qa_privacy() {
        let mut config = config();
        let mut second_lane = lane_area();
        second_lane.id = "lane_b".to_owned();
        second_lane.label = "Lane B".to_owned();
        config.allowed_areas.push(second_lane);
        let detections = vec![
            vehicle(0.05, 0.2, "car"),
            vehicle(0.46, 0.08, "car"),
            vehicle(0.7, 0.2, "car"),
        ];
        let public = successful_detection_status("test-camera", 1.0, &config, &detections, false);
        assert_eq!(
            public.area_states[0].state,
            CameraAreaOccupancyState::MinorityFull
        );
        assert_eq!(public.detections, None);
        assert_eq!(public.error, None);
        assert_eq!(public.checked_at, 1.0);
        assert_eq!(public.area_states[0].r#type.as_str(), "queue_lane");
        assert_eq!(public.area_states.len(), 2);
        assert_eq!(
            public.area_states[1].state,
            CameraAreaOccupancyState::MinorityFull
        );

        let qa = successful_detection_status("test-camera", 1.0, &config, &detections, true);
        assert_eq!(qa.detections.as_ref().map(Vec::len), Some(3));
        let cached = strip_detection_details(&qa);
        assert_eq!(cached.detections, None);
        assert_eq!(qa.detections.as_ref().map(Vec::len), Some(3));
    }

    /// Prove configured and unknown failures use exact empty status defaults.
    #[test]
    fn empty_status_preserves_configured_area_metadata_without_qa_details() {
        let config = config();
        let configured = empty_detection_status(
            "test-camera",
            2.0,
            "Detector request timed out".to_owned(),
            Some(&config),
        );
        assert_eq!(configured.area_states.len(), 1);
        assert_eq!(
            configured.area_states[0].state,
            CameraAreaOccupancyState::Empty
        );
        assert_eq!(configured.image_url, "https://example.com/camera.jpg");
        assert!(configured.reviewed);
        assert_eq!(configured.detections, None);

        let unknown =
            empty_detection_status("unknown", 3.0, "Camera is not configured".to_owned(), None);
        assert_eq!(unknown.area_states, []);
        assert_eq!(unknown.image_url, "");
        assert!(!unknown.reviewed);
    }

    /// Prove implementation constants and privacy branches remain source-bound.
    #[test]
    fn metadata_matches_current_typescript_sources() {
        assert_eq!(CAMERA_MAJORITY_OCCUPANCY_THRESHOLD, 0.5);
        assert_eq!(CAMERA_FULL_OCCUPANCY_THRESHOLD, 0.85);
        assert!(SERVER_SOURCE.contains("Detector response missing detections array"));
        assert!(SERVER_SOURCE.contains("Detector response detections must be an array"));
        assert!(SERVER_SOURCE.contains("Detector response contains malformed detection"));
        assert!(SERVER_SOURCE.contains("delete nextStatus.detections"));
        assert!(
            DETECTION_SOURCE
                .contains("new Set([\"bus\", \"car\", \"motorcycle\", \"truck\", \"van\"])")
        );
        assert!(DETECTION_SOURCE.contains("const MAJORITY_OCCUPANCY_THRESHOLD = 0.5"));
        assert!(DETECTION_SOURCE.contains("const FULL_OCCUPANCY_THRESHOLD = 0.85"));
        assert!(SHARED_TEST_SOURCE.contains("optionally returns classified detections"));
    }

    /// Construct one JSON object fixture.
    fn object(fields: Vec<(&str, DetectorJsonValue)>) -> DetectorJsonValue {
        DetectorJsonValue::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        )
    }

    /// Construct one decoded detector object fixture.
    fn detection_json(label: &str, confidence: f64, x: f64, width: f64) -> DetectorJsonValue {
        object(vec![
            ("label", DetectorJsonValue::String(label.to_owned())),
            ("confidence", DetectorJsonValue::Number(confidence)),
            (
                "box",
                object(vec![
                    ("x", DetectorJsonValue::Number(x)),
                    ("y", DetectorJsonValue::Number(0.05)),
                    ("width", DetectorJsonValue::Number(width)),
                    ("height", DetectorJsonValue::Number(0.1)),
                ]),
            ),
        ])
    }

    /// Construct the canonical lane-area fixture.
    fn lane_area() -> CameraDetectionArea {
        CameraDetectionArea {
            id: "lane_a".to_owned(),
            label: "Lane A".to_owned(),
            polygon: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 0.2], [0.0, 0.2]],
            r#type: CameraAreaOccupancyType::QueueLane,
        }
    }

    /// Construct the current shared-test camera configuration.
    fn config() -> CameraDetectionConfig {
        CameraDetectionConfig {
            allowed_areas: vec![lane_area()],
            detection_enabled: None,
            display_name: "Test camera".to_owned(),
            excluded_area_notes: Vec::new(),
            excluded_areas: vec![CameraDetectionArea {
                id: "intersection".to_owned(),
                label: "Intersection break".to_owned(),
                polygon: vec![[0.45, 0.0], [0.55, 0.0], [0.55, 0.2], [0.45, 0.2]],
                r#type: CameraAreaOccupancyType::IntersectionBreak,
            }],
            frame_size: CameraDetectionCameraConfigFrameSize {
                height: 100.0,
                width: 100.0,
            },
            image_url: "https://example.com/camera.jpg".to_owned(),
            requires_daylight_review: false,
            reviewed: true,
            terminal: "Test".to_owned(),
            terminal_id: "1".to_owned(),
            title: "Test camera".to_owned(),
        }
    }

    /// Construct one detector vehicle fixture.
    fn vehicle(x: f64, width: f64, label: &str) -> VehicleDetection {
        VehicleDetection {
            r#box: VehicleDetectionBox {
                height: 0.1,
                width,
                x,
                y: 0.05,
            },
            confidence: 0.9,
            label: label.to_owned(),
        }
    }
}
