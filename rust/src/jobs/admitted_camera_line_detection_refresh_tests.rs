//! verify admitted serial camera line-detection lifecycle boundaries

use super::*;
use crate::{
    admin_operation_acquisition::{AdminOperationAcquisition, acquire_admin_operation_lease},
    admin_operation_run::{AdminOperationRenewalOutcome, AdminOperationRun},
    admitted_camera_line_detection_refresh::{
        AdmittedCameraDetectorObservation, AdmittedCameraImageObservation,
        AdmittedCameraJoinObservation, AdmittedCameraLineDetectionEffects,
        AdmittedCameraLineDetectionIntentionSubmission, AdmittedCameraLineDetectionManualSelection,
        AdmittedCameraLineDetectionProvenance, AdmittedCameraLineDetectionRefresh,
        AdmittedCameraLineDetectionSchedulerSelection, AdmittedCameraLineDetectionStep,
        AdmittedCameraLineDetectionTerminalTransition, AdmittedCameraOwnerObservation,
        AdmittedCameraPublishObservation, CameraLineDetectorMode, CameraLineDetectorToken,
        CameraLineImageToken,
    },
    camera_line_detection_refresh::{
        CAMERA_LINE_DETECTION_REQUEST_TIMEOUT_MS, CameraLineDetectionCacheState,
        CameraLineDetectionFailurePhase,
    },
    contract::{
        CameraAreaOccupancy, CameraAreaOccupancyState, CameraAreaOccupancyType,
        CameraLineDetectionStatus,
    },
    current_scheduler_job_sink::{CurrentSchedulerJobSource, CurrentSchedulerTrackedWork},
    current_scheduler_startup::CurrentSchedulerStartupExecution,
    public_camera_line_detection_cache::{
        PublicCameraLineDetectionCacheObservation, PublicCameraLineDetectionCachePort,
        PublicCameraLineDetectionCacheReadStart, begin_public_camera_line_detection_cache_read,
    },
};
use std::{
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
};

#[derive(Clone, Debug, Eq, PartialEq)]
struct Status {
    camera_id: String,
    error: Option<&'static str>,
    qa_details: bool,
}

struct Effects {
    allowed: Vec<String>,
    cameras: Vec<String>,
    detector_mode: CameraLineDetectorMode,
    detectors: Vec<(String, Vec<String>, Option<i64>, CameraLineDetectorToken)>,
    images: Vec<(String, i64, CameraLineImageToken)>,
    now: VecDeque<i64>,
    stripped: usize,
}

impl Effects {
    /// construct one deterministic camera, clock and transport fixture
    fn new(cameras: &[&str], now: &[i64]) -> Self {
        Self {
            allowed: vec!["holding".to_owned()],
            cameras: cameras.iter().map(|camera| (*camera).to_owned()).collect(),
            detector_mode: CameraLineDetectorMode::Endpoint,
            detectors: Vec::new(),
            images: Vec::new(),
            now: now.iter().copied().collect(),
            stripped: 0,
        }
    }
}

impl AdmittedCameraLineDetectionEffects for Effects {
    type Error = &'static str;
    type Image = &'static str;
    type Status = Status;

    /// return the curated active-reviewed camera order
    fn camera_ids(&mut self) -> Vec<String> {
        self.cameras.clone()
    }

    /// return one serial camera clock sample
    fn now_ms(&mut self) -> i64 {
        self.now
            .pop_front()
            .expect("camera clock fixture exhausted")
    }

    /// return one nonempty reviewed detector area allowlist
    fn detector_area_allowlist(&mut self, _: &str) -> Option<Vec<String>> {
        Some(self.allowed.clone())
    }

    /// return an uncached unknown-camera result
    fn unconfigured_status(&mut self, camera_id: &str, _: i64) -> Self::Status {
        Status {
            camera_id: camera_id.to_owned(),
            error: Some("unconfigured"),
            qa_details: false,
        }
    }

    /// retain image header transport admission without a live camera
    fn start_image(
        &mut self,
        camera_id: &str,
        header_timeout_ms: i64,
        token: CameraLineImageToken,
    ) {
        self.images
            .push((camera_id.to_owned(), header_timeout_ms, token));
    }

    /// select endpoint or injected detector execution
    fn detector_mode(&mut self) -> CameraLineDetectorMode {
        self.detector_mode
    }

    /// retain detector admission after the image-body callback
    fn start_detector(
        &mut self,
        camera_id: &str,
        _: Self::Image,
        _: i64,
        allowed_area_ids: &[String],
        header_timeout_ms: Option<i64>,
        token: CameraLineDetectorToken,
    ) {
        self.detectors.push((
            camera_id.to_owned(),
            allowed_area_ids.to_vec(),
            header_timeout_ms,
            token,
        ));
    }

    /// reproduce one cached empty-area failure status
    fn fallback_status(
        &mut self,
        camera_id: &str,
        _: i64,
        phase: CameraLineDetectionFailurePhase,
        _: &Self::Error,
    ) -> Self::Status {
        Status {
            camera_id: camera_id.to_owned(),
            error: Some(match phase {
                CameraLineDetectionFailurePhase::Image => "image",
                CameraLineDetectionFailurePhase::Detector => "detector",
            }),
            qa_details: false,
        }
    }

    /// remove QA-only detector details before cache publication
    fn strip_detection_details(&mut self, status: &Self::Status) -> Self::Status {
        self.stripped += 1;
        Status {
            camera_id: status.camera_id.clone(),
            error: status.error,
            qa_details: false,
        }
    }
}

struct CanonicalEffects {
    images: Vec<CameraLineImageToken>,
}

impl AdmittedCameraLineDetectionEffects for CanonicalEffects {
    type Error = &'static str;
    type Image = ();
    type Status = CameraLineDetectionStatus;

    /// return one curated camera
    fn camera_ids(&mut self) -> Vec<String> {
        vec!["A".to_owned()]
    }

    /// return one exact cache-start clock
    fn now_ms(&mut self) -> i64 {
        100_000
    }

    /// return one nonempty reviewed area allowlist
    fn detector_area_allowlist(&mut self, _: &str) -> Option<Vec<String>> {
        Some(vec!["A-queue".to_owned()])
    }

    /// build one configured empty status
    fn unconfigured_status(&mut self, camera_id: &str, checked_at: i64) -> Self::Status {
        canonical_status(camera_id, checked_at as f64, Some("unconfigured"))
    }

    /// retain exact image admission
    fn start_image(&mut self, _: &str, _: i64, token: CameraLineImageToken) {
        self.images.push(token);
    }

    /// choose endpoint transport for this unused detector path
    fn detector_mode(&mut self) -> CameraLineDetectorMode {
        CameraLineDetectorMode::Endpoint
    }

    /// reject unexpected detector initiation in the fallback fixture
    fn start_detector(
        &mut self,
        _: &str,
        _: Self::Image,
        _: i64,
        _: &[String],
        _: Option<i64>,
        _: CameraLineDetectorToken,
    ) {
        panic!("fallback publication must not start detector");
    }

    /// build the canonical cached empty-area failure
    fn fallback_status(
        &mut self,
        camera_id: &str,
        checked_at: i64,
        _: CameraLineDetectionFailurePhase,
        _: &Self::Error,
    ) -> Self::Status {
        canonical_status(camera_id, checked_at as f64, Some("original"))
    }

    /// retain the already-sanitized canonical status
    fn strip_detection_details(&mut self, status: &Self::Status) -> Self::Status {
        status.clone()
    }
}

struct CanonicalPublicPort;

impl PublicCameraLineDetectionCachePort for CanonicalPublicPort {
    /// return one facade request clock
    fn now_ms(&mut self) -> i64 {
        100_100
    }

    /// build one unused configured empty status
    fn configured_empty_status(
        &mut self,
        camera_id: &str,
        checked_at: i64,
    ) -> CameraLineDetectionStatus {
        canonical_status(camera_id, checked_at as f64, Some("never cached"))
    }
}

/// recurring execution stays serial through body and detector completion before the next camera
#[test]
fn recurring_refresh_is_serial_sanitized_and_fallback_safe() {
    let ownership = active_scheduler(801);
    let work = recurring_owner_operation(&ownership, "camera line detection refresh");
    let mut inputs = lifecycle_inputs(801_000, 0x81);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let AdmittedCameraLineDetectionSchedulerSelection::Accepted(mut body) =
        AdmittedCameraLineDetectionRefresh::<Status>::select_scheduler(admitted)
    else {
        panic!("canonical recurring camera work must select");
    };
    assert!(matches!(
        body.provenance(),
        AdmittedCameraLineDetectionProvenance::Scheduler(_)
    ));
    let mut cache = CameraLineDetectionCacheState::new();
    let mut effects = Effects::new(&["A", "B"], &[1_000, 2_000]);
    assert_eq!(
        body.start(&ownership, &mut effects),
        AdmittedCameraLineDetectionStep::Scanning
    );
    let AdmittedCameraLineDetectionStep::ImageStarted(image_a) =
        body.advance(&ownership, &mut cache, &mut effects)
    else {
        panic!("camera A image must start first");
    };
    assert_eq!(
        effects.images[0].1,
        CAMERA_LINE_DETECTION_REQUEST_TIMEOUT_MS
    );
    assert!(effects.detectors.is_empty());
    let AdmittedCameraImageObservation::DetectorStarted(detector_a) = body.complete_image(
        &ownership,
        image_a,
        Ok("A image body"),
        &mut cache,
        &mut effects,
    ) else {
        panic!("image-body completion must start detector A");
    };
    assert_eq!(effects.images.len(), 1);
    assert_eq!(effects.detectors[0].1, vec!["holding"]);
    assert_eq!(
        effects.detectors[0].2,
        Some(CAMERA_LINE_DETECTION_REQUEST_TIMEOUT_MS)
    );
    assert!(matches!(
        body.complete_detector(
            &ownership,
            detector_a,
            Ok(Status {
                camera_id: "A".to_owned(),
                error: None,
                qa_details: true,
            }),
            &mut cache,
            &mut effects,
        ),
        AdmittedCameraDetectorObservation::PublishPending
    ));
    assert!(matches!(
        body.publish(&ownership, &mut cache),
        AdmittedCameraPublishObservation::Published(_)
    ));
    assert!(!cache.status("A").unwrap().qa_details);
    assert_eq!(effects.images.len(), 1);
    let AdmittedCameraLineDetectionStep::ImageStarted(image_b) =
        body.advance(&ownership, &mut cache, &mut effects)
    else {
        panic!("camera B starts only after A cache publication");
    };
    assert!(matches!(
        body.complete_image(
            &ownership,
            image_b,
            Err("image timed out"),
            &mut cache,
            &mut effects,
        ),
        AdmittedCameraImageObservation::PublishPending
    ));
    assert!(matches!(
        body.publish(&ownership, &mut cache),
        AdmittedCameraPublishObservation::Published(_)
    ));
    assert_eq!(cache.status("B").unwrap().error, Some("image"));
    assert_eq!(
        body.advance(&ownership, &mut cache, &mut effects),
        AdmittedCameraLineDetectionStep::Completed(
            crate::camera_line_detection_refresh::CameraLineDetectionRefreshReport {
                cameras: 2,
                failed: 1,
                joined: 0,
                refreshed: 1,
                reused: 0,
                unconfigured: 0,
            }
        )
    );
    let AdmittedCameraLineDetectionTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("serial barrier must become terminal");
    };
    assert!(completed.finish(&mut inputs, &mut database).is_ok());
}

/// public waiter consumes the exact actor publication after a newer cache generation publishes
#[test]
fn admitted_publish_flows_to_public_waiter_without_latest_cache_lookup() {
    let ownership = active_scheduler(811);
    let (run, _, database) = manual_lifecycle(&ownership, 811_000, 0x91);
    let AdmittedCameraLineDetectionManualSelection::Accepted(mut body) =
        AdmittedCameraLineDetectionRefresh::<CameraLineDetectionStatus>::select_manual(run)
    else {
        panic!("dedicated canonical camera run must select");
    };
    let mut cache = CameraLineDetectionCacheState::new();
    let mut effects = CanonicalEffects { images: Vec::new() };
    body.start(&ownership, &mut effects);
    let AdmittedCameraLineDetectionStep::ImageStarted(image) =
        body.advance(&ownership, &mut cache, &mut effects)
    else {
        panic!("canonical image reservation must start");
    };
    assert!(matches!(
        body.complete_image(
            &ownership,
            image,
            Err("image timeout"),
            &mut cache,
            &mut effects,
        ),
        AdmittedCameraImageObservation::PublishPending
    ));
    let acquisition_calls = database.begin_calls;
    let mut public_port = CanonicalPublicPort;
    let PublicCameraLineDetectionCacheReadStart::Pending(mut public_waiter) =
        begin_public_camera_line_detection_cache_read(
            &["A".to_owned()],
            &["A".to_owned()],
            &cache,
            &mut public_port,
        )
    else {
        panic!("public facade must await actor-owned reservation");
    };
    assert_eq!(database.begin_calls, acquisition_calls);
    let AdmittedCameraPublishObservation::Published(original_publication) =
        body.publish(&ownership, &mut cache)
    else {
        panic!("actor must return the exact shared publication snapshot");
    };
    let replacement = cache.begin_in_progress("A", 102_000);
    let replacement_publication = cache
        .complete_with_publication(
            "A",
            replacement,
            102_000,
            canonical_status("A", 102.0, Some("replacement")),
        )
        .unwrap();
    let _replacement_publication = replacement_publication;
    assert_eq!(cache.status("A").unwrap().checked_at, 102.0);
    let PublicCameraLineDetectionCacheObservation::Completed(
        crate::api::camera_line_detection::CameraLineDetectionReadOutcome::Completed {
            detections: response,
            ..
        },
    ) = public_waiter.observe_publication(&original_publication)
    else {
        panic!("public waiter must consume actor's original publication");
    };
    assert_eq!(response["A"].checked_at, 100.0);
    assert_eq!(response["A"].error.as_deref(), Some("original"));
}

/// fresh submission admits one exact image intention and rejects token replay.
#[test]
fn image_intention_submission_is_owner_gated_and_one_shot() {
    let ownership = active_scheduler(812);
    let run = manual_run(&ownership, 812_000, 0x92);
    let AdmittedCameraLineDetectionManualSelection::Accepted(mut body) =
        AdmittedCameraLineDetectionRefresh::<Status>::select_manual(run)
    else {
        panic!("dedicated canonical camera run must select");
    };
    let mut cache = CameraLineDetectionCacheState::new();
    let mut effects = Effects::new(&["A"], &[100_000]);
    body.start(&ownership, &mut effects);
    let AdmittedCameraLineDetectionStep::ImageStarted(image) =
        body.advance(&ownership, &mut cache, &mut effects)
    else {
        panic!("canonical image reservation must start");
    };
    let mut submissions = 0;
    let submitted = body.submit_image_intention(
        &ownership,
        &mut cache,
        image,
        "first image intention",
        |intention| {
            submissions += 1;
            intention.len()
        },
    );
    assert!(matches!(
        submitted,
        AdmittedCameraLineDetectionIntentionSubmission::Submitted(21)
    ));
    let replayed = body.submit_image_intention(
        &ownership,
        &mut cache,
        image,
        "replayed image intention",
        |_| {
            submissions += 1;
        },
    );
    let AdmittedCameraLineDetectionIntentionSubmission::Rejected(intention) = replayed else {
        panic!("same-stage token replay must retain its unsubmitted intention");
    };
    assert_eq!(intention, "replayed image intention");
    assert_eq!(submissions, 1);
    assert_eq!(cache.in_progress("A"), Some(image.reservation()));
    let AdmittedCameraImageObservation::DetectorStarted(detector) = body.complete_image(
        &ownership,
        image,
        Ok("submitted image body"),
        &mut cache,
        &mut effects,
    ) else {
        panic!("submitted image callback must advance to the detector stage");
    };
    let submitted_detector = body.submit_detector_intention(
        &ownership,
        &mut cache,
        detector,
        "first detector intention",
        |intention| {
            submissions += 1;
            intention.len()
        },
    );
    assert!(matches!(
        submitted_detector,
        AdmittedCameraLineDetectionIntentionSubmission::Submitted(24)
    ));
    let replayed_detector = body.submit_detector_intention(
        &ownership,
        &mut cache,
        detector,
        "replayed detector intention",
        |_| submissions += 1,
    );
    let AdmittedCameraLineDetectionIntentionSubmission::Rejected(intention) = replayed_detector
    else {
        panic!("detector token replay must retain its unsubmitted intention");
    };
    assert_eq!(intention, "replayed detector intention");
    assert_eq!(submissions, 2);
}

/// a panicking submitter cannot reopen an unknown image handoff for replay.
#[test]
fn panicking_image_submission_closes_the_one_shot_guard_before_handoff() {
    let ownership = active_scheduler(814);
    let run = manual_run(&ownership, 814_000, 0x94);
    let AdmittedCameraLineDetectionManualSelection::Accepted(mut body) =
        AdmittedCameraLineDetectionRefresh::<Status>::select_manual(run)
    else {
        panic!("dedicated canonical camera run must select");
    };
    let mut cache = CameraLineDetectionCacheState::new();
    let mut effects = Effects::new(&["A"], &[100_000]);
    body.start(&ownership, &mut effects);
    let AdmittedCameraLineDetectionStep::ImageStarted(image) =
        body.advance(&ownership, &mut cache, &mut effects)
    else {
        panic!("canonical image reservation must start");
    };
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        let _ = body.submit_image_intention(
            &ownership,
            &mut cache,
            image,
            "possibly handed image intention",
            |_| -> () { panic!("fixture submitter panic after possible handoff") },
        );
    }));
    assert!(panicked.is_err());
    let mut replay_called = false;
    let replayed =
        body.submit_image_intention(&ownership, &mut cache, image, "unsafe replay", |_| {
            replay_called = true
        });
    let AdmittedCameraLineDetectionIntentionSubmission::Rejected(intention) = replayed else {
        panic!("unknown handoff must remain closed to replay");
    };
    assert_eq!(intention, "unsafe replay");
    assert!(!replay_called);
    assert_eq!(cache.in_progress("A"), Some(image.reservation()));
}

/// owner loss before image handoff retires the local reservation without provider work.
#[test]
fn denied_image_intention_retires_without_stranding_cache_custody() {
    let mut ownership = active_scheduler(813);
    let run = manual_run(&ownership, 813_000, 0x93);
    let AdmittedCameraLineDetectionManualSelection::Accepted(mut body) =
        AdmittedCameraLineDetectionRefresh::<Status>::select_manual(run)
    else {
        panic!("dedicated canonical camera run must select");
    };
    let mut cache = CameraLineDetectionCacheState::new();
    let mut effects = Effects::new(&["A"], &[100_000]);
    body.start(&ownership, &mut effects);
    let AdmittedCameraLineDetectionStep::ImageStarted(image) =
        body.advance(&ownership, &mut cache, &mut effects)
    else {
        panic!("canonical image reservation must start");
    };
    ownership
        .lose_owner(crate::ownership::OwnerEpoch::new(813))
        .unwrap();
    let mut provider_called = false;
    let denied = body.submit_image_intention(
        &ownership,
        &mut cache,
        image,
        "unsubmitted image intention",
        |_| provider_called = true,
    );
    let AdmittedCameraLineDetectionIntentionSubmission::AuthorityLost { intention, source } =
        denied
    else {
        panic!("lost owner must retain and retire the denied intention");
    };
    assert_eq!(intention, "unsubmitted image intention");
    assert!(matches!(
        source,
        crate::admin_operation_run::AdminOperationEffectAdmissionError::Admission(_)
    ));
    assert!(!provider_called);
    assert!(cache.in_progress("A").is_none());
    assert!(cache.status("A").is_none());
    assert!(matches!(
        body.into_terminal(),
        AdmittedCameraLineDetectionTerminalTransition::Ready(_)
    ));
}

/// deferred startup accepts only its exact tracked sixty-second occurrence
#[test]
fn deferred_startup_camera_source_selects_exact_metadata() {
    let ownership = active_scheduler(802);
    let work = deferred_camera_operation(&ownership);
    let mut inputs = lifecycle_inputs(802_000, 0x82);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let AdmittedCameraLineDetectionSchedulerSelection::Accepted(body) =
        AdmittedCameraLineDetectionRefresh::<Status>::select_scheduler(admitted)
    else {
        panic!("canonical deferred camera work must select");
    };
    let metadata = body.scheduler_metadata().unwrap();
    assert!(matches!(
        metadata.source(),
        CurrentSchedulerJobSource::Startup {
            execution: CurrentSchedulerStartupExecution::TrackedBackground
        }
    ));
    assert_eq!(metadata.registration().name, "camera line detection");
}

/// an opaque cache receipt settles a true join without another camera request
#[test]
fn manual_refresh_awaits_exact_existing_cache_publication() {
    let ownership = active_scheduler(803);
    let run = manual_run(&ownership, 803_000, 0x83);
    let AdmittedCameraLineDetectionManualSelection::Accepted(mut body) =
        AdmittedCameraLineDetectionRefresh::<Status>::select_manual(run)
    else {
        panic!("dedicated manual camera run must select");
    };
    assert!(body.scheduler_metadata().is_none());
    let mut cache = CameraLineDetectionCacheState::new();
    let owner = cache.begin_in_progress("A", 1_000);
    let mut effects = Effects::new(&["A"], &[1_100]);
    assert_eq!(
        body.start(&ownership, &mut effects),
        AdmittedCameraLineDetectionStep::Scanning
    );
    assert_eq!(
        body.advance(&ownership, &mut cache, &mut effects),
        AdmittedCameraLineDetectionStep::Joined
    );
    assert!(effects.images.is_empty());
    let publication = cache
        .complete_with_publication(
            "A",
            owner,
            1_000,
            Status {
                camera_id: "A".to_owned(),
                error: None,
                qa_details: false,
            },
        )
        .unwrap();
    assert!(matches!(
        body.observe_publication(&ownership, &publication),
        AdmittedCameraJoinObservation::Completed
    ));
    assert!(matches!(
        body.advance(&ownership, &mut cache, &mut effects),
        AdmittedCameraLineDetectionStep::Completed(_)
    ));
}

/// owner loss keeps an unresolved image reservation until its exact callback is observed
#[test]
fn owner_loss_does_not_release_unresolved_image_transport_early() {
    let mut ownership = active_scheduler(804);
    let run = manual_run(&ownership, 804_000, 0x84);
    let AdmittedCameraLineDetectionManualSelection::Accepted(mut body) =
        AdmittedCameraLineDetectionRefresh::<Status>::select_manual(run)
    else {
        panic!("dedicated manual camera run must select");
    };
    let mut cache = CameraLineDetectionCacheState::new();
    let mut effects = Effects::new(&["A"], &[1_000]);
    assert_eq!(
        body.start(&ownership, &mut effects),
        AdmittedCameraLineDetectionStep::Scanning
    );
    let AdmittedCameraLineDetectionStep::ImageStarted(image) =
        body.advance(&ownership, &mut cache, &mut effects)
    else {
        panic!("image transport must start");
    };
    ownership
        .lose_owner(crate::ownership::OwnerEpoch::new(804))
        .unwrap();
    assert!(matches!(
        body.observe_owner(&ownership, &mut cache),
        AdmittedCameraOwnerObservation::Lost(_)
    ));
    assert_eq!(cache.in_progress("A"), Some(image.reservation()));
    let AdmittedCameraImageObservation::AuthorityLost { outcome, .. } = body.complete_image(
        &ownership,
        image,
        Ok("late image body"),
        &mut cache,
        &mut effects,
    ) else {
        panic!("late image callback must remain observation-only");
    };
    assert_eq!(outcome, Ok("late image body"));
    assert!(cache.in_progress("A").is_none());
    assert!(effects.detectors.is_empty());
    assert!(matches!(
        body.into_terminal(),
        AdmittedCameraLineDetectionTerminalTransition::Ready(_)
    ));
}

/// injected detectors have no transport timer and remain reserved until late observation
#[test]
fn injected_detector_loss_keeps_exact_unresolved_reservation() {
    let mut ownership = active_scheduler(806);
    let run = manual_run(&ownership, 806_000, 0x86);
    let AdmittedCameraLineDetectionManualSelection::Accepted(mut body) =
        AdmittedCameraLineDetectionRefresh::<Status>::select_manual(run)
    else {
        panic!("dedicated manual camera run must select");
    };
    let mut cache = CameraLineDetectionCacheState::new();
    let mut effects = Effects::new(&["A"], &[1_000]);
    effects.detector_mode = CameraLineDetectorMode::Injected;
    body.start(&ownership, &mut effects);
    let AdmittedCameraLineDetectionStep::ImageStarted(image) =
        body.advance(&ownership, &mut cache, &mut effects)
    else {
        panic!("image transport must start");
    };
    let AdmittedCameraImageObservation::DetectorStarted(detector) = body.complete_image(
        &ownership,
        image,
        Ok("image body after cleared timer"),
        &mut cache,
        &mut effects,
    ) else {
        panic!("image body must advance to injected detector");
    };
    assert_eq!(effects.detectors[0].2, None);
    ownership
        .lose_owner(crate::ownership::OwnerEpoch::new(806))
        .unwrap();
    assert!(matches!(
        body.observe_owner(&ownership, &mut cache),
        AdmittedCameraOwnerObservation::Lost(_)
    ));
    assert_eq!(cache.in_progress("A"), Some(image.reservation()));
    let late_status = Status {
        camera_id: "A".to_owned(),
        error: None,
        qa_details: true,
    };
    let AdmittedCameraDetectorObservation::AuthorityLost { outcome, .. } = body.complete_detector(
        &ownership,
        detector,
        Ok(late_status.clone()),
        &mut cache,
        &mut effects,
    ) else {
        panic!("late injected detector must remain observation-only");
    };
    assert_eq!(outcome, Ok(late_status));
    assert!(cache.in_progress("A").is_none());
    assert!(cache.status("A").is_none());
}

/// retired old image callbacks cannot cross into a replacement detector stage
#[test]
fn replaced_reservation_rejects_old_image_without_detector_start() {
    let ownership = active_scheduler(805);
    let run = manual_run(&ownership, 805_000, 0x85);
    let AdmittedCameraLineDetectionManualSelection::Accepted(mut body) =
        AdmittedCameraLineDetectionRefresh::<Status>::select_manual(run)
    else {
        panic!("dedicated manual camera run must select");
    };
    let mut cache = CameraLineDetectionCacheState::new();
    let mut effects = Effects::new(&["A"], &[1_000]);
    body.start(&ownership, &mut effects);
    let AdmittedCameraLineDetectionStep::ImageStarted(old_image) =
        body.advance(&ownership, &mut cache, &mut effects)
    else {
        panic!("old image reservation must start");
    };
    let mut foreign_cache = CameraLineDetectionCacheState::new();
    assert!(matches!(
        body.complete_image(
            &ownership,
            old_image,
            Ok("foreign cache attempt"),
            &mut foreign_cache,
            &mut effects,
        ),
        AdmittedCameraImageObservation::Rejected {
            outcome: Ok("foreign cache attempt"),
            token
        } if token == old_image
    ));
    assert_eq!(
        body.phase(),
        crate::admitted_camera_line_detection_refresh::AdmittedCameraLineDetectionPhase::AwaitingImage
    );
    assert!(
        cache
            .abandon_in_progress("A", old_image.reservation())
            .is_some()
    );
    let replacement = cache.begin_in_progress("A", 2_000);
    let AdmittedCameraImageObservation::ObservedStale { outcome, token } = body.complete_image(
        &ownership,
        old_image,
        Ok("old image body"),
        &mut cache,
        &mut effects,
    ) else {
        panic!("retired old image must settle observationally");
    };
    assert_eq!(token, old_image);
    assert_eq!(outcome, Ok("old image body"));
    assert_eq!(cache.in_progress("A"), Some(replacement));
    assert!(effects.detectors.is_empty());
    assert!(matches!(
        body.into_terminal(),
        AdmittedCameraLineDetectionTerminalTransition::Ready(_)
    ));
}

/// displaced pending publication fails terminally without overwriting its replacement
#[test]
fn displaced_pending_publish_leaves_replacement_untouched() {
    let ownership = active_scheduler(807);
    let run = manual_run(&ownership, 807_000, 0x87);
    let AdmittedCameraLineDetectionManualSelection::Accepted(mut body) =
        AdmittedCameraLineDetectionRefresh::<Status>::select_manual(run)
    else {
        panic!("dedicated manual camera run must select");
    };
    let mut cache = CameraLineDetectionCacheState::new();
    let mut effects = Effects::new(&["A"], &[1_000]);
    body.start(&ownership, &mut effects);
    let AdmittedCameraLineDetectionStep::ImageStarted(image) =
        body.advance(&ownership, &mut cache, &mut effects)
    else {
        panic!("image reservation must start");
    };
    assert!(matches!(
        body.complete_image(
            &ownership,
            image,
            Err("image failure"),
            &mut cache,
            &mut effects,
        ),
        AdmittedCameraImageObservation::PublishPending
    ));
    assert!(
        cache
            .abandon_in_progress("A", image.reservation())
            .is_some()
    );
    let replacement = cache.begin_in_progress("A", 2_000);
    assert!(matches!(
        body.publish(&ownership, &mut cache),
        AdmittedCameraPublishObservation::Displaced
    ));
    assert_eq!(cache.in_progress("A"), Some(replacement));
    assert!(cache.status("A").is_none());
    assert!(matches!(
        body.into_terminal(),
        AdmittedCameraLineDetectionTerminalTransition::Ready(_)
    ));
}

/// owner loss terminalizes same-scope displaced publication without a driver retry
#[test]
fn owner_loss_on_displaced_publish_preserves_replacement_and_finishes() {
    let mut ownership = active_scheduler(808);
    let (run, mut inputs, mut database) = manual_lifecycle(&ownership, 808_000, 0x88);
    let AdmittedCameraLineDetectionManualSelection::Accepted(mut body) =
        AdmittedCameraLineDetectionRefresh::<Status>::select_manual(run)
    else {
        panic!("dedicated manual camera run must select");
    };
    let mut cache = CameraLineDetectionCacheState::new();
    let mut effects = Effects::new(&["A"], &[1_000]);
    body.start(&ownership, &mut effects);
    let AdmittedCameraLineDetectionStep::ImageStarted(image) =
        body.advance(&ownership, &mut cache, &mut effects)
    else {
        panic!("image reservation must start");
    };
    assert!(matches!(
        body.complete_image(
            &ownership,
            image,
            Err("image failure"),
            &mut cache,
            &mut effects,
        ),
        AdmittedCameraImageObservation::PublishPending
    ));
    assert!(
        cache
            .abandon_in_progress("A", image.reservation())
            .is_some()
    );
    let replacement = cache.begin_in_progress("A", 2_000);
    ownership
        .lose_owner(crate::ownership::OwnerEpoch::new(808))
        .unwrap();
    assert!(matches!(
        body.observe_owner(&ownership, &mut cache),
        AdmittedCameraOwnerObservation::Lost(_)
    ));
    assert_eq!(cache.in_progress("A"), Some(replacement));
    let AdmittedCameraLineDetectionTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("same-scope displacement has no callback left to await");
    };
    assert!(completed.finish(&mut inputs, &mut database).is_ok());
    assert_eq!(database.finish_calls, 1);
}

/// renewal fence loss holds detector custody until the exact late result is observed
#[test]
fn renewal_loss_keeps_detector_join_until_exact_callback() {
    let ownership = active_scheduler(809);
    let (run, mut inputs, mut database) = manual_lifecycle(&ownership, 809_000, 0x89);
    let AdmittedCameraLineDetectionManualSelection::Accepted(mut body) =
        AdmittedCameraLineDetectionRefresh::<Status>::select_manual(run)
    else {
        panic!("dedicated manual camera run must select");
    };
    let mut cache = CameraLineDetectionCacheState::new();
    let mut effects = Effects::new(&["A"], &[1_000]);
    body.start(&ownership, &mut effects);
    let AdmittedCameraLineDetectionStep::ImageStarted(image) =
        body.advance(&ownership, &mut cache, &mut effects)
    else {
        panic!("image reservation must start");
    };
    let AdmittedCameraImageObservation::DetectorStarted(detector) = body.complete_image(
        &ownership,
        image,
        Ok("image body"),
        &mut cache,
        &mut effects,
    ) else {
        panic!("detector must start after image body");
    };
    let renewal = body.begin_renewal().unwrap();
    database.row.as_mut().unwrap().lease_token = Some("replacement".to_owned());
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        body.observe_renewal(receipt, &mut cache).unwrap(),
        AdminOperationRenewalOutcome::Lost(_)
    ));
    assert_eq!(cache.in_progress("A"), Some(image.reservation()));
    let late = Status {
        camera_id: "A".to_owned(),
        error: None,
        qa_details: true,
    };
    let AdmittedCameraDetectorObservation::AuthorityLost { outcome, .. } = body.complete_detector(
        &ownership,
        detector,
        Ok(late.clone()),
        &mut cache,
        &mut effects,
    ) else {
        panic!("late detector must settle observation-only after renewal loss");
    };
    assert_eq!(outcome, Ok(late));
    assert!(cache.in_progress("A").is_none());
    assert!(cache.status("A").is_none());
    assert!(matches!(
        body.into_terminal(),
        AdmittedCameraLineDetectionTerminalTransition::Ready(_)
    ));
}

/// construct one canonical configured public status
fn canonical_status(
    camera_id: &str,
    checked_at: f64,
    error: Option<&str>,
) -> CameraLineDetectionStatus {
    CameraLineDetectionStatus {
        area_states: vec![CameraAreaOccupancy {
            area_id: format!("{camera_id}-queue"),
            label: "Holding lane".to_owned(),
            state: CameraAreaOccupancyState::Empty,
            r#type: CameraAreaOccupancyType::QueueLane,
        }],
        camera_id: camera_id.to_owned(),
        detections: None,
        image_url: format!("https://example.invalid/{camera_id}.jpg"),
        reviewed: true,
        checked_at,
        error: error.map(str::to_owned),
    }
}

/// acquire one metadata-free dedicated manual run
fn manual_run(ownership: &SchedulerOwnership, at_ms: i64, token_byte: u8) -> AdminOperationRun {
    manual_lifecycle(ownership, at_ms, token_byte).0
}

/// acquire one manual run with lifecycle ports retained for renewal or finish
fn manual_lifecycle(
    ownership: &SchedulerOwnership,
    at_ms: i64,
    token_byte: u8,
) -> (AdminOperationRun, AcquisitionInputs, LeaseDatabase) {
    let mut inputs = lifecycle_inputs(at_ms, token_byte);
    let mut database = LeaseDatabase::default();
    let acquisition = acquire_admin_operation_lease(
        ownership,
        AdminOperationName::CameraLineDetectionRefresh,
        &mut inputs,
        &mut database,
    )
    .unwrap();
    let AdminOperationAcquisition::Acquired(committed) = acquisition else {
        panic!("manual camera fixture must acquire");
    };
    let run = committed
        .start(ownership, AdminOperationRun::from_permit)
        .unwrap();
    (run, inputs, database)
}

/// return the exact deferred camera owner occurrence from the real source queue
fn deferred_camera_operation(ownership: &SchedulerOwnership) -> CurrentSchedulerOwnerOperationWork {
    let (mut dispatch, mut sink, _) = registered_sink(ownership, None);
    // every sixty-second deferred callback is dispatched without executing it
    while dispatch
        .dispatch_due_deferred(ownership, 60_000, &mut sink)
        .unwrap()
        .is_some()
    {}
    sink.into_submission()
        .tracked
        .into_iter()
        .find_map(|work| match work {
            CurrentSchedulerTrackedWork::OwnerOperation(work)
                if work.metadata().registration().name == "camera line detection" =>
            {
                Some(work)
            }
            _ => None,
        })
        .expect("deferred camera source must retain sealed owner work")
}
