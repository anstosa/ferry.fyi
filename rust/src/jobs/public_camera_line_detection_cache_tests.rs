//! verify read-only public cached camera detection joins and snapshots

use super::*;
use crate::contract::{
    CameraAreaOccupancy, CameraAreaOccupancyState, CameraAreaOccupancyType,
    CameraLineDetectionDisposition, CameraLineVehicleDetection, VehicleDetectionBox,
};

#[derive(Default)]
struct Port {
    clock_calls: usize,
    now_ms: Vec<i64>,
}

impl PublicCameraLineDetectionCachePort for Port {
    /// return one selected-camera clock sample
    fn now_ms(&mut self) -> i64 {
        let value = self.now_ms[self.clock_calls];
        self.clock_calls += 1;
        value
    }

    /// build a real configured empty-area public status
    fn configured_empty_status(
        &mut self,
        camera_id: &str,
        checked_at: i64,
    ) -> CameraLineDetectionStatus {
        status(
            camera_id,
            checked_at as f64,
            Some("No cached line detection status"),
            false,
        )
    }
}

/// invalid ids return before clock, cache or provider-like work
#[test]
fn invalid_ids_fail_before_any_cached_read_effect() {
    let cache = CameraLineDetectionCacheState::new();
    let mut port = Port {
        now_ms: vec![100_000],
        ..Port::default()
    };
    let PublicCameraLineDetectionCacheReadStart::Ready(
        CameraLineDetectionReadOutcome::InvalidCameraIds(invalid),
    ) = begin_public_camera_line_detection_cache_read(
        &["missing".to_owned()],
        &["A".to_owned()],
        &cache,
        &mut port,
    )
    else {
        panic!("unknown public id must reject before cache read");
    };
    assert_eq!(invalid, ["missing"]);
    assert_eq!(port.clock_calls, 0);
}

/// cached and never-cached configured statuses resolve without starting work and strip QA
#[test]
fn immediate_cached_only_response_uses_configured_empty_status_and_no_qa() {
    let mut cache = CameraLineDetectionCacheState::new();
    let token = cache.begin_in_progress("A", 90_000);
    cache
        .complete_in_progress("A", token, 90_000, status("A", 90.0, None, true))
        .unwrap();
    let mut port = Port {
        now_ms: vec![100_000, 120_000],
        ..Port::default()
    };
    let PublicCameraLineDetectionCacheReadStart::Ready(CameraLineDetectionReadOutcome::Completed {
        detections: response,
        ordered_camera_ids,
        status_wire_orders,
    }) = begin_public_camera_line_detection_cache_read(
        &["A".to_owned(), "B".to_owned()],
        &["A".to_owned(), "B".to_owned()],
        &cache,
        &mut port,
    )
    else {
        panic!("cached-only statuses must resolve immediately");
    };
    assert_eq!(port.clock_calls, 2);
    assert_eq!(ordered_camera_ids, ["A", "B"]);
    assert_eq!(
        status_wire_orders["A"],
        CameraLineDetectionStatusWireOrder::CachedSuccess
    );
    assert_eq!(
        status_wire_orders["B"],
        CameraLineDetectionStatusWireOrder::EmptyOrFailed
    );
    assert_eq!(response["A"].checked_at, 90.0);
    assert!(response["A"].detections.is_none());
    assert_eq!(response["B"].checked_at, 120.0);
    assert_eq!(
        response["B"].error.as_deref(),
        Some("No cached line detection status")
    );
    assert_eq!(response["B"].area_states[0].area_id, "B-queue");
}

/// mixed-width numeric keys enumerate numerically before ordinary insertion keys
#[test]
fn completed_cache_read_retains_ecmascript_own_key_order() {
    let cache = CameraLineDetectionCacheState::new();
    let selected = ["10266", "1233", "01", "C"].map(str::to_owned);
    let mut port = Port {
        now_ms: vec![100_000, 100_001, 100_002, 100_003],
        ..Port::default()
    };
    let PublicCameraLineDetectionCacheReadStart::Ready(CameraLineDetectionReadOutcome::Completed {
        detections,
        ordered_camera_ids,
        status_wire_orders,
    }) = begin_public_camera_line_detection_cache_read(&selected, &selected, &cache, &mut port)
    else {
        panic!("configured misses must resolve without provider work");
    };
    assert_eq!(ordered_camera_ids, ["1233", "10266", "01", "C"]);
    assert_eq!(detections.len(), 4);
    // every never-cached configured row comes from getEmptyStatus
    for camera_id in selected {
        assert_eq!(
            status_wire_orders[&camera_id],
            CameraLineDetectionStatusWireOrder::EmptyOrFailed
        );
    }
}

/// an original publication snapshot wins even after a newer generation updates latest cache
#[test]
fn exact_waiter_preserves_original_snapshot_after_replacement_publishes() {
    let mut cache = CameraLineDetectionCacheState::new();
    let original = cache.begin_in_progress("A", 100_000);
    let mut port = Port {
        now_ms: vec![101_000],
        ..Port::default()
    };
    let PublicCameraLineDetectionCacheReadStart::Pending(mut pending) =
        begin_public_camera_line_detection_cache_read(
            &["A".to_owned()],
            &["A".to_owned()],
            &cache,
            &mut port,
        )
    else {
        panic!("in-flight cached-only read must retain exact join");
    };
    let original_publication = cache
        .complete_with_publication(
            "A",
            original,
            100_000,
            status("A", 100.0, Some("original"), true),
        )
        .unwrap();
    let replacement = cache.begin_in_progress("A", 102_000);
    let replacement_publication = cache
        .complete_with_publication(
            "A",
            replacement,
            102_000,
            status("A", 102.0, Some("replacement"), false),
        )
        .unwrap();
    assert_eq!(cache.status("A").unwrap().checked_at, 102.0);
    let _replacement_publication = replacement_publication;
    let PublicCameraLineDetectionCacheObservation::Completed(
        CameraLineDetectionReadOutcome::Completed {
            detections: response,
            ..
        },
    ) = pending.observe_publication(&original_publication)
    else {
        panic!("exact original publication must settle its waiter");
    };
    assert_eq!(response["A"].checked_at, 100.0);
    assert_eq!(response["A"].error.as_deref(), Some("original"));
    assert!(response["A"].detections.is_none());
}

/// a foreign publication consumes neither its immutable snapshot nor the real waiter
#[test]
fn foreign_publication_is_rejected_without_consuming_exact_waiter() {
    let mut cache = CameraLineDetectionCacheState::new();
    let token = cache.begin_in_progress("A", 100_000);
    let mut port = Port {
        now_ms: vec![100_100],
        ..Port::default()
    };
    let PublicCameraLineDetectionCacheReadStart::Pending(mut pending) =
        begin_public_camera_line_detection_cache_read(
            &["A".to_owned()],
            &["A".to_owned()],
            &cache,
            &mut port,
        )
    else {
        panic!("exact waiter must remain pending");
    };
    let mut foreign_cache = CameraLineDetectionCacheState::new();
    let foreign_token = foreign_cache.begin_in_progress("A", 200_000);
    let mut foreign_port = Port {
        now_ms: vec![200_100],
        ..Port::default()
    };
    let PublicCameraLineDetectionCacheReadStart::Pending(mut foreign_waiter) =
        begin_public_camera_line_detection_cache_read(
            &["A".to_owned()],
            &["A".to_owned()],
            &foreign_cache,
            &mut foreign_port,
        )
    else {
        panic!("foreign publication must retain its own exact waiter");
    };
    let foreign = foreign_cache
        .complete_with_publication(
            "A",
            foreign_token,
            200_000,
            status("A", 200.0, Some("foreign"), false),
        )
        .unwrap();
    assert!(matches!(
        pending.observe_publication(&foreign),
        PublicCameraLineDetectionCacheObservation::Rejected
    ));
    let PublicCameraLineDetectionCacheObservation::Completed(
        CameraLineDetectionReadOutcome::Completed {
            detections: foreign_response,
            ..
        },
    ) = foreign_waiter.observe_publication(&foreign)
    else {
        panic!("wrong-recipient rejection must preserve publication custody");
    };
    assert_eq!(foreign_response["A"].checked_at, 200.0);
    let exact = cache
        .complete_with_publication(
            "A",
            token,
            100_000,
            status("A", 100.0, Some("exact"), false),
        )
        .unwrap();
    let PublicCameraLineDetectionCacheObservation::Completed(
        CameraLineDetectionReadOutcome::Completed {
            detections: response,
            ..
        },
    ) = pending.observe_publication(&exact)
    else {
        panic!("foreign attempt must preserve the exact waiter");
    };
    assert_eq!(response["A"].error.as_deref(), Some("exact"));
}

/// two held cameras preserve Promise-all completion regardless of publication order
#[test]
fn multiple_exact_waiters_complete_only_after_both_publications() {
    let mut cache = CameraLineDetectionCacheState::new();
    let token_a = cache.begin_in_progress("A", 100_000);
    let token_b = cache.begin_in_progress("B", 100_000);
    let mut port = Port {
        now_ms: vec![100_100, 100_101],
        ..Port::default()
    };
    let PublicCameraLineDetectionCacheReadStart::Pending(mut pending) =
        begin_public_camera_line_detection_cache_read(
            &["A".to_owned(), "B".to_owned()],
            &["A".to_owned(), "B".to_owned()],
            &cache,
            &mut port,
        )
    else {
        panic!("both held cameras must retain exact join custody");
    };
    let publication_b = cache
        .complete_with_publication(
            "B",
            token_b,
            100_000,
            status("B", 100.0, Some("B exact"), false),
        )
        .unwrap();
    assert!(matches!(
        pending.observe_publication(&publication_b),
        PublicCameraLineDetectionCacheObservation::Pending
    ));
    let publication_a = cache
        .complete_with_publication(
            "A",
            token_a,
            100_000,
            status("A", 100.0, Some("A exact"), false),
        )
        .unwrap();
    let PublicCameraLineDetectionCacheObservation::Completed(
        CameraLineDetectionReadOutcome::Completed {
            detections: response,
            ..
        },
    ) = pending.observe_publication(&publication_a)
    else {
        panic!("Promise-all response must wait for both exact publications");
    };
    assert_eq!(response["A"].error.as_deref(), Some("A exact"));
    assert_eq!(response["B"].error.as_deref(), Some("B exact"));
}

/// exact abandonment fails closed without latest-cache fallback or provider start
#[test]
fn exact_abandonment_fails_without_inventing_a_status() {
    let mut cache = CameraLineDetectionCacheState::new();
    let old = cache.begin_in_progress("A", 90_000);
    cache
        .complete_in_progress(
            "A",
            old,
            90_000,
            status("A", 90.0, Some("older cached"), false),
        )
        .unwrap();
    let token = cache.begin_in_progress("A", 100_000);
    let mut port = Port {
        now_ms: vec![100_100],
        ..Port::default()
    };
    let PublicCameraLineDetectionCacheReadStart::Pending(mut pending) =
        begin_public_camera_line_detection_cache_read(
            &["A".to_owned()],
            &["A".to_owned()],
            &cache,
            &mut port,
        )
    else {
        panic!("exact waiter must remain pending");
    };
    let abandoned = cache.abandon_in_progress("A", token).unwrap();
    assert_eq!(cache.status("A").unwrap().checked_at, 90.0);
    assert!(matches!(
        pending.observe_abandoned(&abandoned),
        PublicCameraLineDetectionCacheObservation::Failed(CameraLineDetectionReadOutcome::Failed)
    ));
    assert!(matches!(
        pending.observe_abandoned(&abandoned),
        PublicCameraLineDetectionCacheObservation::NotPending
    ));
}

/// construct one canonical configured status with optional QA payload
fn status(
    camera_id: &str,
    checked_at: f64,
    error: Option<&str>,
    include_detection: bool,
) -> CameraLineDetectionStatus {
    CameraLineDetectionStatus {
        area_states: vec![CameraAreaOccupancy {
            area_id: format!("{camera_id}-queue"),
            label: "Holding lane".to_owned(),
            state: CameraAreaOccupancyState::Empty,
            r#type: CameraAreaOccupancyType::QueueLane,
        }],
        camera_id: camera_id.to_owned(),
        detections: include_detection.then(|| {
            vec![CameraLineVehicleDetection {
                r#box: VehicleDetectionBox {
                    height: 0.1,
                    width: 0.1,
                    x: 0.1,
                    y: 0.1,
                },
                confidence: 0.99,
                label: "car".to_owned(),
                allowed_area_ids: vec![format!("{camera_id}-queue")],
                center: [0.15, 0.15],
                disposition: CameraLineDetectionDisposition::Included,
                excluded_area_ids: Vec::new(),
            }]
        }),
        image_url: format!("https://example.invalid/{camera_id}.jpg"),
        reviewed: true,
        checked_at,
        error: error.map(str::to_owned),
    }
}
