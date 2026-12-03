//! verify pure admitted camera command custody through real canonical projections

use crate::{
    admin_operation_acquisition::{AdminOperationAcquisition, acquire_admin_operation_lease},
    admin_operation_run::{AdminOperationEffectAdmissionError, AdminOperationRun},
    admitted_camera_line_detection_refresh::{
        AdmittedCameraDetectorObservation, AdmittedCameraImageObservation,
        AdmittedCameraLineDetectionEffects, AdmittedCameraLineDetectionManualSelection,
        AdmittedCameraLineDetectionPhase, AdmittedCameraLineDetectionRefresh,
        AdmittedCameraLineDetectionStep, AdmittedCameraPublishObservation, CameraLineImageToken,
    },
    api::admin_operations_route::AdminOperationName,
    camera_detection_projection::{DetectorJsonValue, empty_detection_status},
    camera_line_detection_command_adapter::{
        CameraLineDetectionCommandAdapter, CameraLineDetectionCommandError,
        CameraLineDetectionCommandRejection, CameraLineDetectionCommandSubmission,
        CameraLineDetectionSubmissionView, CameraLineDetectionSubmittedObservation,
    },
    camera_line_detection_refresh::CameraLineDetectionCacheState,
    camera_line_detection_transport::{
        CAMERA_LINE_DETECTION_TRANSPORT_POLICY, CameraLineDetectionHttpMethod,
    },
    contract::{
        CAMERA_LINE_DETECTION_CAMERA_IDS, CameraAreaOccupancyState, CameraLineDetectionStatus,
        VehicleDetection, VehicleDetectionBox, camera_detection_areas_config,
        camera_line_detection_mask,
    },
    ownership::OwnerEpoch,
    public_camera_line_detection_cache::{
        PublicCameraLineDetectionCacheObservation, PublicCameraLineDetectionCachePort,
        PublicCameraLineDetectionCacheReadStart, begin_public_camera_line_detection_cache_read,
    },
};
use std::sync::Arc;

use super::*;

const DETECTOR_ENDPOINT: &str = "https://detector.fixture.invalid/v1/detect";

struct StartedEndpointCamera {
    actor: Box<AdmittedCameraLineDetectionRefresh<CameraLineDetectionStatus>>,
    adapter: CameraLineDetectionCommandAdapter<'static, fn() -> i64>,
    cache: CameraLineDetectionCacheState<CameraLineDetectionStatus>,
    image_token: CameraLineImageToken,
    ownership: crate::ownership::SchedulerOwnership,
}

struct CanonicalPublicPort;

impl PublicCameraLineDetectionCachePort for CanonicalPublicPort {
    /// return one deterministic public waiter clock.
    fn now_ms(&mut self) -> i64 {
        1_700_000_000_100
    }

    /// build the real configured cache-miss status if no actor owns the camera.
    fn configured_empty_status(
        &mut self,
        camera_id: &str,
        checked_at: i64,
    ) -> CameraLineDetectionStatus {
        empty_detection_status(
            camera_id,
            checked_at as f64,
            "No cached line detection status".to_owned(),
            camera_detection_areas_config().cameras.get(camera_id),
        )
    }
}

/// construct one valid endpoint response with a vehicle inside camera 9174.
fn endpoint_body() -> DetectorJsonValue {
    DetectorJsonValue::Object(vec![(
        "detections".to_owned(),
        DetectorJsonValue::Array(vec![DetectorJsonValue::Object(vec![
            (
                "label".to_owned(),
                DetectorJsonValue::String("car".to_owned()),
            ),
            ("confidence".to_owned(), DetectorJsonValue::Number(0.97)),
            (
                "box".to_owned(),
                DetectorJsonValue::Object(vec![
                    ("x".to_owned(), DetectorJsonValue::Number(0.46)),
                    ("y".to_owned(), DetectorJsonValue::Number(0.38)),
                    ("width".to_owned(), DetectorJsonValue::Number(0.04)),
                    ("height".to_owned(), DetectorJsonValue::Number(0.04)),
                ]),
            ),
        ])]),
    )])
}

/// produce one injected typed vehicle inside camera 9174.
fn injected_detection() -> VehicleDetection {
    VehicleDetection {
        r#box: VehicleDetectionBox {
            height: 0.04,
            width: 0.04,
            x: 0.46,
            y: 0.38,
        },
        confidence: 0.97,
        label: "car".to_owned(),
    }
}

/// return the deterministic admitted actor clock.
fn actor_now_ms() -> i64 {
    1_700_000_000_000
}

/// acquire a real admitted actor and return its first exact image command.
fn start_first_endpoint_camera() -> StartedEndpointCamera {
    let ownership = active_scheduler(1_201);
    let run = manual_camera_run(&ownership, 1_700_000_000_000, 0xc1);
    let AdmittedCameraLineDetectionManualSelection::Accepted(mut actor) =
        AdmittedCameraLineDetectionRefresh::<CameraLineDetectionStatus>::select_manual(run)
    else {
        panic!("dedicated manual camera run must select");
    };
    let mut adapter = CameraLineDetectionCommandAdapter::endpoint(
        actor_now_ms as fn() -> i64,
        Some(DETECTOR_ENDPOINT),
    );
    let mut cache = CameraLineDetectionCacheState::new();
    assert_eq!(
        actor.start(&ownership, &mut adapter),
        AdmittedCameraLineDetectionStep::Scanning
    );
    let AdmittedCameraLineDetectionStep::ImageStarted(token) =
        actor.advance(&ownership, &mut cache, &mut adapter)
    else {
        panic!("first canonical image must start");
    };
    StartedEndpointCamera {
        actor,
        adapter,
        cache,
        image_token: token,
        ownership,
    }
}

/// hand one queued intention through the exact actor owner gate into a fake executor queue.
fn submit_next_command<'a, C: FnMut() -> i64>(
    actor: &mut AdmittedCameraLineDetectionRefresh<CameraLineDetectionStatus>,
    ownership: &crate::ownership::SchedulerOwnership,
    cache: &mut CameraLineDetectionCacheState<CameraLineDetectionStatus>,
    adapter: &mut CameraLineDetectionCommandAdapter<'a, C>,
    submit: impl for<'request> FnOnce(CameraLineDetectionSubmissionView<'request, 'a>),
) -> CameraLineDetectionSubmittedObservation<'a> {
    let outcome = adapter.submit_command(actor, ownership, cache, submit);
    let CameraLineDetectionCommandSubmission::Submitted {
        observation,
        result: (),
    } = outcome
    else {
        panic!("fresh actor gate must hand one intention to the fake executor");
    };
    observation
}

/// drive one real admitted endpoint actor through the exact public publication waiter.
#[test]
fn admitted_endpoint_command_projects_and_publishes_canonical_snapshot() {
    let StartedEndpointCamera {
        ownership,
        mut actor,
        mut cache,
        mut adapter,
        image_token: expected_image_token,
    } = start_first_endpoint_camera();
    let CameraLineDetectionSubmittedObservation::Image(image) = submit_next_command(
        &mut actor,
        &ownership,
        &mut cache,
        &mut adapter,
        |submission| {
            let CameraLineDetectionSubmissionView::Image(image) = submission else {
                panic!("first admitted intention must be an image GET");
            };
            assert_eq!(image.method(), CameraLineDetectionHttpMethod::DefaultGet);
            assert_eq!(
                image.header_timeout_ms(),
                CAMERA_LINE_DETECTION_TRANSPORT_POLICY.image_header_timeout_ms
            );
            assert_eq!(
                image.url(),
                camera_detection_areas_config().cameras["9174"].image_url
            );
        },
    ) else {
        panic!("actor must publish one image GET intention");
    };
    assert_eq!(image.token(), expected_image_token);

    let configured_camera_ids: Vec<String> = CAMERA_LINE_DETECTION_CAMERA_IDS
        .iter()
        .map(|camera_id| (*camera_id).to_owned())
        .collect();
    let exact_join = cache
        .join_snapshot("9174")
        .expect("actor reservation must expose one typed snapshot waiter");
    let mut public_port = CanonicalPublicPort;
    let PublicCameraLineDetectionCacheReadStart::Pending(mut waiter) =
        begin_public_camera_line_detection_cache_read(
            &["9174".to_owned()],
            &configured_camera_ids,
            &cache,
            &mut public_port,
        )
    else {
        panic!("public read must join the admitted actor reservation");
    };

    let observed_image = image
        .observe_headers(200, Some("image/png".to_owned()))
        .expect("successful image headers");
    let (image_token, pending_image) = observed_image.into_parts();
    let image_context = pending_image.complete(vec![0x89, b'P', b'N', b'G']);
    let AdmittedCameraImageObservation::DetectorStarted(expected_detector_token) = actor
        .complete_image(
            &ownership,
            image_token,
            Ok(image_context),
            &mut cache,
            &mut adapter,
        )
    else {
        panic!("image completion must publish one detector command");
    };
    let CameraLineDetectionSubmittedObservation::DetectorEndpoint(detector) = submit_next_command(
        &mut actor,
        &ownership,
        &mut cache,
        &mut adapter,
        |submission| {
            let CameraLineDetectionSubmissionView::DetectorEndpoint(detector) = submission else {
                panic!("image completion must submit one detector POST");
            };
            assert_eq!(detector.method(), CameraLineDetectionHttpMethod::Post);
            assert_eq!(detector.url(), DETECTOR_ENDPOINT);
            assert_eq!(detector.body(), [0x89, b'P', b'N', b'G']);
            assert_eq!(
                detector.header_timeout_ms(),
                CAMERA_LINE_DETECTION_TRANSPORT_POLICY.detector_header_timeout_ms
            );
            assert_eq!(
                detector.headers(),
                [
                    ("Content-Type", "image/png"),
                    ("X-Camera-Id", "9174"),
                    (
                        "X-Detection-Areas",
                        camera_line_detection_mask("9174").expect("canonical detector mask"),
                    ),
                    (
                        "X-Image-Url",
                        camera_detection_areas_config().cameras["9174"]
                            .image_url
                            .as_str(),
                    ),
                ]
            );
        },
    ) else {
        panic!("endpoint mode must publish one POST intention");
    };
    assert_eq!(detector.token(), expected_detector_token);

    let observed_detector = detector
        .observe_headers(200)
        .expect("successful detector headers");
    let (detector_token, pending_detector) = observed_detector.into_parts();
    let status = pending_detector
        .complete(&endpoint_body())
        .expect("canonical detector projection");
    assert_eq!(status.camera_id, "9174");
    assert_eq!(status.checked_at, 1_700_000_000.0);
    assert_eq!(status.error, None);
    assert_eq!(status.detections, None);
    assert_eq!(
        status.image_url,
        camera_detection_areas_config().cameras["9174"].image_url
    );
    assert!(status.reviewed);
    assert_eq!(
        status.area_states.len(),
        camera_detection_areas_config().cameras["9174"]
            .allowed_areas
            .len()
    );
    assert_eq!(
        status.area_states[0].area_id,
        "clinton_clinton_e_sr_525_queue_lane"
    );
    assert_eq!(
        status.area_states[0].state,
        CameraAreaOccupancyState::MinorityFull
    );
    assert!(matches!(
        actor.complete_detector(
            &ownership,
            detector_token,
            Ok(status),
            &mut cache,
            &mut adapter,
        ),
        AdmittedCameraDetectorObservation::PublishPending
    ));
    let AdmittedCameraPublishObservation::Published(publication) =
        actor.publish(&ownership, &mut cache)
    else {
        panic!("canonical detector status must publish");
    };
    let cached = cache.status_snapshot("9174").expect("published snapshot");
    let joined_snapshot = exact_join
        .observe(&publication)
        .expect("exact typed join must observe actor publication");
    assert!(Arc::ptr_eq(&cached, &joined_snapshot));
    let PublicCameraLineDetectionCacheObservation::Completed(
        crate::api::camera_line_detection::CameraLineDetectionReadOutcome::Completed {
            detections: response,
            ..
        },
    ) = waiter.observe_publication(&publication)
    else {
        panic!("exact public waiter must settle from the actor publication");
    };
    assert_eq!(response["9174"], *cached);
    assert!(matches!(
        adapter.submit_command(&mut actor, &ownership, &mut cache, |_| {
            panic!("consumed command cannot be submitted twice")
        }),
        CameraLineDetectionCommandSubmission::NotPending
    ));
    assert!(adapter.take_rejection().is_none());
}

/// prove a displaced image token cannot start detection or change replacement custody.
#[test]
fn stale_image_completion_has_no_successor_command_or_cache_effect() {
    let StartedEndpointCamera {
        ownership,
        mut actor,
        mut cache,
        mut adapter,
        image_token: expected_image_token,
    } = start_first_endpoint_camera();
    assert_eq!(
        AdmittedCameraLineDetectionEffects::camera_ids(&mut adapter),
        CAMERA_LINE_DETECTION_CAMERA_IDS
            .iter()
            .map(|camera_id| (*camera_id).to_owned())
            .collect::<Vec<_>>()
    );
    let CameraLineDetectionSubmittedObservation::Image(image) = submit_next_command(
        &mut actor,
        &ownership,
        &mut cache,
        &mut adapter,
        |submission| {
            assert!(matches!(
                submission,
                CameraLineDetectionSubmissionView::Image(_)
            ));
        },
    ) else {
        panic!("actor must publish one image command");
    };
    assert_eq!(image.token(), expected_image_token);
    let retired = cache
        .abandon_in_progress("9174", expected_image_token.reservation())
        .expect("original reservation must retire");
    let _retired = retired;
    let replacement = cache.begin_in_progress("9174", 1_700_000_000_500);
    let observed_image = image
        .observe_headers(200, None)
        .expect("successful stale image headers");
    let (image_token, pending_image) = observed_image.into_parts();
    let stale_context = pending_image.complete(vec![1, 2, 3]);
    assert!(matches!(
        actor.complete_image(
            &ownership,
            image_token,
            Ok(stale_context),
            &mut cache,
            &mut adapter,
        ),
        AdmittedCameraImageObservation::ObservedStale { .. }
    ));
    assert_eq!(cache.in_progress("9174"), Some(replacement));
    assert!(cache.status("9174").is_none());
    assert!(matches!(
        adapter.submit_command(&mut actor, &ownership, &mut cache, |_| {
            panic!("stale callback cannot create a successor command")
        }),
        CameraLineDetectionCommandSubmission::NotPending
    ));
    assert!(adapter.take_rejection().is_none());
}

/// prove injected mode publishes only untimed typed work and uses canonical projection.
#[test]
fn injected_mode_emits_untimed_input_and_projects_typed_detections() {
    let ownership = active_scheduler(1_202);
    let run = manual_camera_run(&ownership, 1_700_000_001_000, 0xc2);
    let AdmittedCameraLineDetectionManualSelection::Accepted(mut actor) =
        AdmittedCameraLineDetectionRefresh::<CameraLineDetectionStatus>::select_manual(run)
    else {
        panic!("dedicated manual camera run must select");
    };
    let mut adapter = CameraLineDetectionCommandAdapter::injected(|| 1_700_000_001_000);
    let mut cache = CameraLineDetectionCacheState::new();
    assert_eq!(
        actor.start(&ownership, &mut adapter),
        AdmittedCameraLineDetectionStep::Scanning
    );
    let AdmittedCameraLineDetectionStep::ImageStarted(image_token) =
        actor.advance(&ownership, &mut cache, &mut adapter)
    else {
        panic!("first injected camera image must start");
    };
    let CameraLineDetectionSubmittedObservation::Image(image) = submit_next_command(
        &mut actor,
        &ownership,
        &mut cache,
        &mut adapter,
        |submission| {
            assert!(matches!(
                submission,
                CameraLineDetectionSubmissionView::Image(_)
            ));
        },
    ) else {
        panic!("injected mode still requires the exact image GET");
    };
    assert_eq!(image.token(), image_token);
    let image = image
        .observe_headers(200, Some(String::new()))
        .expect("successful injected image headers");
    let (image_token, image) = image.into_parts();
    let AdmittedCameraImageObservation::DetectorStarted(detector_token) = actor.complete_image(
        &ownership,
        image_token,
        Ok(image.complete(vec![9, 8, 7])),
        &mut cache,
        &mut adapter,
    ) else {
        panic!("image completion must publish injected work");
    };
    let CameraLineDetectionSubmittedObservation::DetectorInjected(injected) = submit_next_command(
        &mut actor,
        &ownership,
        &mut cache,
        &mut adapter,
        |submission| {
            let CameraLineDetectionSubmissionView::DetectorInjected(injected) = submission else {
                panic!("injected mode must submit borrowed injected input");
            };
            assert_eq!(injected.camera_id(), "9174");
            assert_eq!(injected.content_type(), "");
            assert_eq!(injected.image(), [9, 8, 7]);
            assert_eq!(
                injected.image_url(),
                camera_detection_areas_config().cameras["9174"].image_url
            );
        },
    ) else {
        panic!("injected mode must not synthesize a POST request");
    };
    assert_eq!(injected.token(), detector_token);
    let completed = injected
        .complete(vec![injected_detection()])
        .expect("typed injected output must project");
    let (completed_token, status) = completed.into_parts();
    assert_eq!(completed_token, detector_token);
    assert_eq!(status.camera_id, "9174");
    assert_eq!(status.checked_at, 1_700_000_001.0);
    assert_eq!(status.error, None);
    assert!(matches!(
        adapter.submit_command(&mut actor, &ownership, &mut cache, |_| {
            panic!("consumed injected command cannot be submitted twice")
        }),
        CameraLineDetectionCommandSubmission::NotPending
    ));
    assert!(adapter.take_rejection().is_none());
}

/// prove the infallible effect port never overwrites an unconsumed command.
#[test]
fn occupied_outbox_preserves_first_command_and_reports_typed_rejection() {
    let StartedEndpointCamera {
        ownership,
        mut actor,
        mut cache,
        mut adapter,
        image_token,
    } = start_first_endpoint_camera();
    AdmittedCameraLineDetectionEffects::start_image(
        &mut adapter,
        "9166",
        CAMERA_LINE_DETECTION_TRANSPORT_POLICY.image_header_timeout_ms,
        image_token,
    );
    let CameraLineDetectionSubmittedObservation::Image(first) = submit_next_command(
        &mut actor,
        &ownership,
        &mut cache,
        &mut adapter,
        |submission| {
            let CameraLineDetectionSubmissionView::Image(image) = submission else {
                panic!("preserved first command must remain an image GET");
            };
            assert_eq!(
                image.url(),
                camera_detection_areas_config().cameras["9174"].image_url
            );
        },
    ) else {
        panic!("original image command must retain custody");
    };
    assert_eq!(first.token(), image_token);
    let Some(CameraLineDetectionCommandRejection::Image(rejection)) = adapter.take_rejection()
    else {
        panic!("second image effect must return a typed rejection");
    };
    assert_eq!(rejection.token(), image_token);
    assert_eq!(
        rejection.value(),
        &CameraLineDetectionCommandError::CommandSlotOccupied
    );
    assert!(matches!(
        adapter.submit_command(&mut actor, &ownership, &mut cache, |_| {
            panic!("consumed first command cannot replay")
        }),
        CameraLineDetectionCommandSubmission::NotPending
    ));
    assert!(adapter.take_rejection().is_none());
}

/// prove owner replacement retires queued work before its submission closure can run.
#[test]
fn owner_replacement_retires_unsubmitted_intention_without_provider_call() {
    let StartedEndpointCamera {
        mut ownership,
        mut actor,
        mut cache,
        mut adapter,
        image_token: _,
    } = start_first_endpoint_camera();
    ownership
        .lose_owner(OwnerEpoch::new(1_201))
        .expect("fixture owner loss");
    ownership
        .finish_takeover_quarantine(OwnerEpoch::new(1_201))
        .expect("fixture quarantine");
    ownership
        .activate(OwnerEpoch::new(1_202))
        .expect("fixture replacement owner");
    let mut provider_calls = 0;
    let outcome = adapter.submit_command(&mut actor, &ownership, &mut cache, |_| {
        provider_calls += 1;
    });
    let CameraLineDetectionCommandSubmission::AuthorityLost(source) = outcome else {
        panic!("replacement owner must deny the original queued intention");
    };
    assert!(matches!(
        source,
        AdminOperationEffectAdmissionError::Admission(_)
    ));
    assert_eq!(provider_calls, 0);
    assert_eq!(actor.phase(), AdmittedCameraLineDetectionPhase::Terminal);
    assert!(cache.in_progress("9174").is_none());
    assert!(cache.status("9174").is_none());
    assert!(matches!(
        adapter.submit_command(&mut actor, &ownership, &mut cache, |_| {
            panic!("retired intention cannot reach a replacement owner")
        }),
        CameraLineDetectionCommandSubmission::NotPending
    ));
}

/// prove a same-stage foreign actor cannot consume another actor's opaque token.
#[test]
fn wrong_actor_token_preserves_intention_for_one_exact_submission() {
    let StartedEndpointCamera {
        ownership,
        mut actor,
        mut cache,
        mut adapter,
        image_token: _,
    } = start_first_endpoint_camera();
    let StartedEndpointCamera {
        ownership: foreign_ownership,
        actor: mut foreign_actor,
        cache: mut foreign_cache,
        adapter: _foreign_adapter,
        image_token: _,
    } = start_first_endpoint_camera();
    let mut provider_calls = 0;
    let rejected = adapter.submit_command(
        &mut foreign_actor,
        &foreign_ownership,
        &mut foreign_cache,
        |_| {
            provider_calls += 1;
        },
    );
    assert!(matches!(
        rejected,
        CameraLineDetectionCommandSubmission::Rejected
    ));
    assert_eq!(provider_calls, 0);
    let command = submit_next_command(
        &mut actor,
        &ownership,
        &mut cache,
        &mut adapter,
        |submission| {
            provider_calls += 1;
            assert!(matches!(
                submission,
                CameraLineDetectionSubmissionView::Image(_)
            ));
        },
    );
    assert!(matches!(
        command,
        CameraLineDetectionSubmittedObservation::Image(_)
    ));
    assert_eq!(provider_calls, 1);
    assert!(matches!(
        adapter.submit_command(&mut actor, &ownership, &mut cache, |_| {
            panic!("one exact submission consumes the preserved intention")
        }),
        CameraLineDetectionCommandSubmission::NotPending
    ));
}

/// prove submitted observations consume exact header and injected failures with their tokens.
#[test]
fn submitted_failure_observations_preserve_stage_tokens_and_source_messages() {
    let StartedEndpointCamera {
        ownership,
        mut actor,
        mut cache,
        mut adapter,
        image_token,
    } = start_first_endpoint_camera();
    let CameraLineDetectionSubmittedObservation::Image(image) = submit_next_command(
        &mut actor,
        &ownership,
        &mut cache,
        &mut adapter,
        |submission| {
            assert!(matches!(
                submission,
                CameraLineDetectionSubmissionView::Image(_)
            ));
        },
    ) else {
        panic!("fresh endpoint actor must submit its image");
    };
    let timed_out_image = image.timeout_headers();
    assert_eq!(timed_out_image.token(), image_token);
    assert_eq!(
        timed_out_image.value().source_message(),
        "Image request timed out"
    );

    let StartedEndpointCamera {
        ownership,
        mut actor,
        mut cache,
        mut adapter,
        image_token: _,
    } = start_first_endpoint_camera();
    let CameraLineDetectionSubmittedObservation::Image(image) =
        submit_next_command(&mut actor, &ownership, &mut cache, &mut adapter, |_| {})
    else {
        panic!("endpoint failure fixture must submit its image");
    };
    let image = image
        .observe_headers(200, None)
        .expect("endpoint failure fixture image headers");
    let (image_token, image) = image.into_parts();
    let AdmittedCameraImageObservation::DetectorStarted(detector_token) = actor.complete_image(
        &ownership,
        image_token,
        Ok(image.complete(vec![1, 2, 3])),
        &mut cache,
        &mut adapter,
    ) else {
        panic!("endpoint failure fixture must reach detector submission");
    };
    let CameraLineDetectionSubmittedObservation::DetectorEndpoint(detector) =
        submit_next_command(&mut actor, &ownership, &mut cache, &mut adapter, |_| {})
    else {
        panic!("endpoint failure fixture must submit its detector");
    };
    let timed_out_detector = detector.timeout_headers();
    assert_eq!(timed_out_detector.token(), detector_token);
    assert_eq!(
        timed_out_detector.value().source_message(),
        "Detector request timed out"
    );

    let ownership = active_scheduler(1_203);
    let run = manual_camera_run(&ownership, 1_700_000_002_000, 0xc3);
    let AdmittedCameraLineDetectionManualSelection::Accepted(mut actor) =
        AdmittedCameraLineDetectionRefresh::<CameraLineDetectionStatus>::select_manual(run)
    else {
        panic!("dedicated injected failure run must select");
    };
    let mut adapter = CameraLineDetectionCommandAdapter::injected(|| 1_700_000_002_000);
    let mut cache = CameraLineDetectionCacheState::new();
    actor.start(&ownership, &mut adapter);
    let AdmittedCameraLineDetectionStep::ImageStarted(_) =
        actor.advance(&ownership, &mut cache, &mut adapter)
    else {
        panic!("injected failure image must start");
    };
    let CameraLineDetectionSubmittedObservation::Image(image) =
        submit_next_command(&mut actor, &ownership, &mut cache, &mut adapter, |_| {})
    else {
        panic!("injected failure image must submit");
    };
    let image = image
        .observe_headers(200, None)
        .expect("injected failure image headers");
    let (image_token, image) = image.into_parts();
    let AdmittedCameraImageObservation::DetectorStarted(detector_token) = actor.complete_image(
        &ownership,
        image_token,
        Ok(image.complete(vec![4, 5, 6])),
        &mut cache,
        &mut adapter,
    ) else {
        panic!("injected failure fixture must reach detector submission");
    };
    let CameraLineDetectionSubmittedObservation::DetectorInjected(injected) =
        submit_next_command(&mut actor, &ownership, &mut cache, &mut adapter, |_| {})
    else {
        panic!("injected failure fixture must submit typed input");
    };
    let injected_failure = injected.fail("Injected detector failed".to_owned());
    assert_eq!(injected_failure.token(), detector_token);
    assert_eq!(
        injected_failure.value().source_message(),
        "Injected detector failed"
    );
}

/// acquire one metadata-free dedicated manual run through the real lease boundary.
fn manual_camera_run(
    ownership: &crate::ownership::SchedulerOwnership,
    at_ms: i64,
    token_byte: u8,
) -> AdminOperationRun {
    let mut inputs = lifecycle_inputs(at_ms, token_byte);
    let mut database = LeaseDatabase::default();
    let acquisition = acquire_admin_operation_lease(
        ownership,
        AdminOperationName::CameraLineDetectionRefresh,
        &mut inputs,
        &mut database,
    )
    .expect("manual camera lease acquisition");
    let AdminOperationAcquisition::Acquired(committed) = acquisition else {
        panic!("manual camera fixture must acquire");
    };
    committed
        .start(ownership, AdminOperationRun::from_permit)
        .expect("manual camera run must commit")
}
