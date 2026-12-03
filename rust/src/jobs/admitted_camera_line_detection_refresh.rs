//! execute one admitted serial camera line-detection cache refresh

use core::mem;

use super::{
    admin_operation::LeaseOutcome,
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationFinish, AdminOperationFinishError,
        AdminOperationRenewal, AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
        AdminOperationRunDatabase, AdminOperationRunInputs,
    },
    camera_line_detection_refresh::{
        CAMERA_LINE_DETECTION_REQUEST_TIMEOUT_MS, CAMERA_LINE_DETECTION_SCHEDULE_SECOND,
        CAMERA_LINE_DETECTION_STARTUP_DELAY_MS, CameraLineDetectionCacheState,
        CameraLineDetectionCompletionReceipt, CameraLineDetectionFailurePhase,
        CameraLineDetectionJoin, CameraLineDetectionJoinOutcome, CameraLineDetectionPublication,
        CameraLineDetectionRefreshReport, CameraLineDetectionToken,
    },
    current_scheduler_job_sink::{
        CurrentSchedulerAdmittedOwnerOperation, CurrentSchedulerJobMetadata,
        CurrentSchedulerJobSource,
    },
    current_scheduler_registrations::{RegistrationTiming, SchedulerMinute, SchedulerTask},
    current_scheduler_startup::CurrentSchedulerStartupExecution,
    ownership::SchedulerOwnership,
    schedule::TimeZone,
};
use crate::api::admin_operations_route::AdminOperationName;

/// Preserve exact scheduler metadata or explicit metadata-free manual provenance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedCameraLineDetectionProvenance {
    Scheduler(CurrentSchedulerJobMetadata),
    ManualAdmin,
}

/// Start image and detector requests while keeping configuration shaping injectable.
pub trait AdmittedCameraLineDetectionEffects {
    type Error;
    type Image;
    type Status;

    /// Snapshot reviewed camera IDs in source order.
    fn camera_ids(&mut self) -> Vec<String>;

    /// Read the wall clock once for each serial camera.
    fn now_ms(&mut self) -> i64;

    /// Return configured detector area IDs or no reviewed configuration.
    fn detector_area_allowlist(&mut self, camera_id: &str) -> Option<Vec<String>>;

    /// Build the source unknown-camera status without caching it.
    fn unconfigured_status(&mut self, camera_id: &str, checked_at: i64) -> Self::Status;

    /// Start image header transport with its exact five-second budget.
    ///
    /// The port clears this budget after headers; body decoding remains outside it.
    fn start_image(&mut self, camera_id: &str, header_timeout_ms: i64, token: CameraLineImageToken);

    /// Select injected execution or the endpoint header transport.
    fn detector_mode(&mut self) -> CameraLineDetectorMode;

    /// Start one detector only after image-body completion.
    ///
    /// Endpoint JSON decoding remains outside the optional header budget.
    fn start_detector(
        &mut self,
        camera_id: &str,
        image: Self::Image,
        checked_at: i64,
        allowed_area_ids: &[String],
        header_timeout_ms: Option<i64>,
        token: CameraLineDetectorToken,
    );

    /// Build the actual source empty-area fallback for one failed request stage.
    fn fallback_status(
        &mut self,
        camera_id: &str,
        checked_at: i64,
        phase: CameraLineDetectionFailurePhase,
        error: &Self::Error,
    ) -> Self::Status;

    /// Remove optional QA detections before public-cache publication.
    fn strip_detection_details(&mut self, status: &Self::Status) -> Self::Status;
}

/// Fence one image callback to an exact cache reservation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraLineImageToken {
    reservation: CameraLineDetectionToken,
}

impl CameraLineImageToken {
    /// expose exact cache custody only to inert fixtures
    #[cfg(test)]
    #[allow(
        dead_code,
        reason = "the standalone admitted camera fixtures inspect the exact reservation"
    )]
    pub(crate) const fn reservation(self) -> CameraLineDetectionToken {
        self.reservation
    }
}

/// Fence one detector callback to the later stage of that reservation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraLineDetectorToken {
    reservation: CameraLineDetectionToken,
}

/// Select whether the detector has an HTTP header timer at all.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraLineDetectorMode {
    Injected,
    Endpoint,
}

/// Name the actor phase without exposing callbacks or mutable lease custody.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedCameraLineDetectionPhase {
    Ready,
    Scanning,
    AwaitingImage,
    AwaitingDetector,
    AwaitingJoin,
    PendingPublish,
    Terminal,
}

/// return submission custody without exposing an unchecked provider-start capability.
pub(super) enum AdmittedCameraLineDetectionIntentionSubmission<T, R> {
    Submitted(R),
    AuthorityLost {
        intention: T,
        source: AdminOperationEffectAdmissionError,
    },
    Displaced(T),
    Rejected(T),
}

struct SerialScan {
    camera_ids: Vec<String>,
    index: usize,
    report: CameraLineDetectionRefreshReport,
}

struct CameraReservation {
    allowed_area_ids: Vec<String>,
    camera_id: String,
    camera_ids: Vec<String>,
    checked_at: i64,
    checked_at_ms: i64,
    index: usize,
    intention_submitted: bool,
    report: CameraLineDetectionRefreshReport,
    token: CameraLineDetectionToken,
}

enum AdmittedCameraLineDetectionState<S> {
    Ready,
    Scanning(SerialScan),
    AwaitingImage(CameraReservation),
    AwaitingDetector(CameraReservation),
    AwaitingJoin {
        camera_ids: Vec<String>,
        index: usize,
        join: CameraLineDetectionJoin,
        report: CameraLineDetectionRefreshReport,
    },
    PendingPublish {
        reservation: CameraReservation,
        status: S,
    },
    Attempting,
    Terminal {
        outcome: LeaseOutcome,
        receipt: Option<CameraLineDetectionCompletionReceipt>,
        report: CameraLineDetectionRefreshReport,
    },
}

#[derive(Clone, Copy)]
enum CameraLineDetectionIntentionStage {
    Detector,
    Image,
}

/// Retain the original run across every serial callback and cache boundary.
#[must_use = "admitted camera refresh retains callback or terminal custody"]
pub struct AdmittedCameraLineDetectionRefresh<S> {
    provenance: AdmittedCameraLineDetectionProvenance,
    run: AdminOperationRun,
    state: AdmittedCameraLineDetectionState<S>,
}

impl<S> AdmittedCameraLineDetectionRefresh<S> {
    /// Select only canonical deferred-startup or recurring scheduler occurrences.
    pub fn select_scheduler(
        admitted: CurrentSchedulerAdmittedOwnerOperation,
    ) -> AdmittedCameraLineDetectionSchedulerSelection<S> {
        let run = admitted.run();
        // adjacent OpenAI work and invented scheduler metadata are rejected unchanged
        if run.requested_operation() != AdminOperationName::CameraLineDetectionRefresh
            || run.lease_operation() != AdminOperationName::CameraLineDetectionRefresh
            || !is_allowed_scheduler_source(admitted.metadata())
        {
            return AdmittedCameraLineDetectionSchedulerSelection::Rejected(admitted);
        }
        let (run, metadata) = admitted.into_parts();
        AdmittedCameraLineDetectionSchedulerSelection::Accepted(Self::new(
            run,
            AdmittedCameraLineDetectionProvenance::Scheduler(metadata),
        ))
    }

    /// Select one explicitly authorized dedicated manual run without fake metadata.
    pub fn select_manual(run: AdminOperationRun) -> AdmittedCameraLineDetectionManualSelection<S> {
        // logical and physical identity must both remain the dedicated operation
        if run.requested_operation() != AdminOperationName::CameraLineDetectionRefresh
            || run.lease_operation() != AdminOperationName::CameraLineDetectionRefresh
        {
            return AdmittedCameraLineDetectionManualSelection::Rejected(run);
        }
        AdmittedCameraLineDetectionManualSelection::Accepted(Box::new(Self::new(
            run,
            AdmittedCameraLineDetectionProvenance::ManualAdmin,
        )))
    }

    /// Construct one ready actor from an already-committed run.
    fn new(run: AdminOperationRun, provenance: AdmittedCameraLineDetectionProvenance) -> Self {
        Self {
            provenance,
            run,
            state: AdmittedCameraLineDetectionState::Ready,
        }
    }

    /// Return explicit source provenance.
    pub const fn provenance(&self) -> AdmittedCameraLineDetectionProvenance {
        self.provenance
    }

    /// Return scheduler metadata only for a selected scheduler occurrence.
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        // manual operations never synthesize a registration or scheduled fire
        match self.provenance {
            AdmittedCameraLineDetectionProvenance::Scheduler(metadata) => Some(metadata),
            AdmittedCameraLineDetectionProvenance::ManualAdmin => None,
        }
    }

    /// Project private serial state onto one public phase.
    pub const fn phase(&self) -> AdmittedCameraLineDetectionPhase {
        match self.state {
            AdmittedCameraLineDetectionState::Ready => AdmittedCameraLineDetectionPhase::Ready,
            AdmittedCameraLineDetectionState::Scanning(_) => {
                AdmittedCameraLineDetectionPhase::Scanning
            }
            AdmittedCameraLineDetectionState::AwaitingImage(_) => {
                AdmittedCameraLineDetectionPhase::AwaitingImage
            }
            AdmittedCameraLineDetectionState::AwaitingDetector(_) => {
                AdmittedCameraLineDetectionPhase::AwaitingDetector
            }
            AdmittedCameraLineDetectionState::AwaitingJoin { .. } => {
                AdmittedCameraLineDetectionPhase::AwaitingJoin
            }
            AdmittedCameraLineDetectionState::PendingPublish { .. } => {
                AdmittedCameraLineDetectionPhase::PendingPublish
            }
            AdmittedCameraLineDetectionState::Attempting => {
                AdmittedCameraLineDetectionPhase::Scanning
            }
            AdmittedCameraLineDetectionState::Terminal { .. } => {
                AdmittedCameraLineDetectionPhase::Terminal
            }
        }
    }

    /// Snapshot cameras once inside the original run and owner gate.
    pub fn start<E: AdmittedCameraLineDetectionEffects<Status = S>>(
        &mut self,
        scheduler: &SchedulerOwnership,
        effects: &mut E,
    ) -> AdmittedCameraLineDetectionStep {
        // a started or terminal actor cannot replay the source snapshot
        if !matches!(self.state, AdmittedCameraLineDetectionState::Ready) {
            return AdmittedCameraLineDetectionStep::NotReady(self.phase());
        }
        match self
            .run
            .start_new_effect(scheduler, || effects.camera_ids())
        {
            Ok(camera_ids) => {
                let report = CameraLineDetectionRefreshReport {
                    cameras: camera_ids.len(),
                    ..CameraLineDetectionRefreshReport::default()
                };
                self.state = AdmittedCameraLineDetectionState::Scanning(SerialScan {
                    camera_ids,
                    index: 0,
                    report,
                });
                AdmittedCameraLineDetectionStep::Scanning
            }
            Err(source) => {
                self.terminal(
                    LeaseOutcome::Failed,
                    CameraLineDetectionRefreshReport::default(),
                    None,
                );
                AdmittedCameraLineDetectionStep::AuthorityLost(source)
            }
        }
    }

    /// Advance local guards until exactly one image, join, or terminal boundary.
    pub fn advance<E: AdmittedCameraLineDetectionEffects<Status = S>>(
        &mut self,
        scheduler: &SchedulerOwnership,
        cache: &mut CameraLineDetectionCacheState<S>,
        effects: &mut E,
    ) -> AdmittedCameraLineDetectionStep {
        let prior = mem::replace(
            &mut self.state,
            AdmittedCameraLineDetectionState::Attempting,
        );
        let AdmittedCameraLineDetectionState::Scanning(mut scan) = prior else {
            self.state = prior;
            return AdmittedCameraLineDetectionStep::NotReady(self.phase());
        };
        let advanced = self.run.start_new_effect(scheduler, || {
            // local cache guards may skip several cameras but start at most one external request
            loop {
                let Some(camera_id) = scan.camera_ids.get(scan.index).cloned() else {
                    return AdvanceResult::Completed(scan.report);
                };
                let now_ms = effects.now_ms();
                let checked_at = now_ms.div_euclid(1_000);
                let Some(allowed_area_ids) = effects
                    .detector_area_allowlist(&camera_id)
                    .filter(|area_ids| !area_ids.is_empty())
                else {
                    let _ = effects.unconfigured_status(&camera_id, checked_at);
                    scan.report.unconfigured += 1;
                    scan.index += 1;
                    continue;
                };
                // true in-flight joins precede strict recent-cache reuse
                if let Some(join) = cache.join_in_progress(&camera_id) {
                    return AdvanceResult::Joined {
                        camera_ids: scan.camera_ids,
                        index: scan.index,
                        join,
                        report: scan.report,
                    };
                }
                // statuses exactly sixty seconds old refresh rather than reuse
                if cache.is_recent(&camera_id, now_ms) {
                    scan.report.reused += 1;
                    scan.index += 1;
                    continue;
                }
                let token = cache.begin_in_progress(&camera_id, now_ms);
                effects.start_image(
                    &camera_id,
                    CAMERA_LINE_DETECTION_REQUEST_TIMEOUT_MS,
                    CameraLineImageToken { reservation: token },
                );
                return AdvanceResult::ImageStarted(CameraReservation {
                    allowed_area_ids,
                    camera_id,
                    camera_ids: scan.camera_ids,
                    checked_at,
                    checked_at_ms: now_ms,
                    index: scan.index,
                    intention_submitted: false,
                    report: scan.report,
                    token,
                });
            }
        });
        match advanced {
            Err(source) => {
                self.terminal(LeaseOutcome::Failed, scan.report, None);
                AdmittedCameraLineDetectionStep::AuthorityLost(source)
            }
            Ok(AdvanceResult::Completed(report)) => {
                self.terminal(LeaseOutcome::Succeeded, report, None);
                AdmittedCameraLineDetectionStep::Completed(report)
            }
            Ok(AdvanceResult::Joined {
                camera_ids,
                index,
                join,
                report,
            }) => {
                self.state = AdmittedCameraLineDetectionState::AwaitingJoin {
                    camera_ids,
                    index,
                    join,
                    report,
                };
                AdmittedCameraLineDetectionStep::Joined
            }
            Ok(AdvanceResult::ImageStarted(reservation)) => {
                let token = CameraLineImageToken {
                    reservation: reservation.token,
                };
                self.state = AdmittedCameraLineDetectionState::AwaitingImage(reservation);
                AdmittedCameraLineDetectionStep::ImageStarted(token)
            }
        }
    }

    /// Observe one exact image callback and start only its detector successor.
    pub fn complete_image<E: AdmittedCameraLineDetectionEffects<Status = S>>(
        &mut self,
        scheduler: &SchedulerOwnership,
        token: CameraLineImageToken,
        outcome: Result<E::Image, E::Error>,
        cache: &mut CameraLineDetectionCacheState<S>,
        effects: &mut E,
    ) -> AdmittedCameraImageObservation<E::Image, E::Error> {
        let prior = mem::replace(
            &mut self.state,
            AdmittedCameraLineDetectionState::Attempting,
        );
        let AdmittedCameraLineDetectionState::AwaitingImage(mut reservation) = prior else {
            self.state = prior;
            return AdmittedCameraImageObservation::Rejected { outcome, token };
        };
        // detector stage cannot consume a foreign or replayed image token
        if token.reservation != reservation.token {
            self.state = AdmittedCameraLineDetectionState::AwaitingImage(reservation);
            return AdmittedCameraImageObservation::Rejected { outcome, token };
        }
        // retired, replaced or foreign cache reservations cannot start a detector
        if !cache.owns_in_progress(&reservation.camera_id, reservation.token) {
            // same-cache displacement observes this exact provider without touching replacement
            if cache.is_reservation_scope(reservation.token) {
                self.terminal(LeaseOutcome::Failed, reservation.report, None);
                return AdmittedCameraImageObservation::ObservedStale { outcome, token };
            }
            self.state = AdmittedCameraLineDetectionState::AwaitingImage(reservation);
            return AdmittedCameraImageObservation::Rejected { outcome, token };
        }
        let mut retained = Some(outcome);
        let observed = self.run.start_new_effect(scheduler, || {
            match retained
                .take()
                .expect("admitted image callback must remain available")
            {
                Ok(image) => {
                    let detector_token = CameraLineDetectorToken {
                        reservation: reservation.token,
                    };
                    let header_timeout_ms = match effects.detector_mode() {
                        CameraLineDetectorMode::Injected => None,
                        CameraLineDetectorMode::Endpoint => {
                            Some(CAMERA_LINE_DETECTION_REQUEST_TIMEOUT_MS)
                        }
                    };
                    effects.start_detector(
                        &reservation.camera_id,
                        image,
                        reservation.checked_at,
                        &reservation.allowed_area_ids,
                        header_timeout_ms,
                        detector_token,
                    );
                    ImageResult::DetectorStarted(detector_token)
                }
                Err(error) => {
                    let status = effects.fallback_status(
                        &reservation.camera_id,
                        reservation.checked_at,
                        CameraLineDetectionFailurePhase::Image,
                        &error,
                    );
                    let status = effects.strip_detection_details(&status);
                    ImageResult::PublishFallback(status)
                }
            }
        });
        match observed {
            Err(source) => {
                let report = reservation.report;
                let receipt = cache.abandon_in_progress(&reservation.camera_id, reservation.token);
                // foreign state retains the exact closed image stage for matching retirement
                if receipt.is_none() {
                    self.run.stop_heartbeat();
                    self.state = AdmittedCameraLineDetectionState::AwaitingImage(reservation);
                } else {
                    self.terminal(LeaseOutcome::Failed, report, receipt);
                }
                AdmittedCameraImageObservation::AuthorityLost {
                    outcome: retained
                        .take()
                        .expect("denied image callback must remain unconsumed"),
                    source,
                    token,
                }
            }
            Ok(ImageResult::DetectorStarted(detector_token)) => {
                reservation.intention_submitted = false;
                self.state = AdmittedCameraLineDetectionState::AwaitingDetector(reservation);
                AdmittedCameraImageObservation::DetectorStarted(detector_token)
            }
            Ok(ImageResult::PublishFallback(status)) => {
                let mut reservation = reservation;
                reservation.report.failed += 1;
                self.state = AdmittedCameraLineDetectionState::PendingPublish {
                    reservation,
                    status,
                };
                AdmittedCameraImageObservation::PublishPending
            }
        }
    }

    /// submit one queued image intention only through its current owner and reservation.
    pub(super) fn submit_image_intention<T, R>(
        &mut self,
        scheduler: &SchedulerOwnership,
        cache: &mut CameraLineDetectionCacheState<S>,
        token: CameraLineImageToken,
        intention: T,
        submit: impl FnOnce(T) -> R,
    ) -> AdmittedCameraLineDetectionIntentionSubmission<T, R> {
        self.submit_intention(
            scheduler,
            cache,
            token.reservation,
            CameraLineDetectionIntentionStage::Image,
            intention,
            submit,
        )
    }

    /// submit one queued detector intention only through its current owner and reservation.
    pub(super) fn submit_detector_intention<T, R>(
        &mut self,
        scheduler: &SchedulerOwnership,
        cache: &mut CameraLineDetectionCacheState<S>,
        token: CameraLineDetectorToken,
        intention: T,
        submit: impl FnOnce(T) -> R,
    ) -> AdmittedCameraLineDetectionIntentionSubmission<T, R> {
        self.submit_intention(
            scheduler,
            cache,
            token.reservation,
            CameraLineDetectionIntentionStage::Detector,
            intention,
            submit,
        )
    }

    /// revalidate one exact stage before its external submission closure can run.
    fn submit_intention<T, R>(
        &mut self,
        scheduler: &SchedulerOwnership,
        cache: &mut CameraLineDetectionCacheState<S>,
        token: CameraLineDetectionToken,
        stage: CameraLineDetectionIntentionStage,
        intention: T,
        submit: impl FnOnce(T) -> R,
    ) -> AdmittedCameraLineDetectionIntentionSubmission<T, R> {
        let Some((camera_id, report, already_submitted)) = self.intention_reservation(stage, token)
        else {
            return AdmittedCameraLineDetectionIntentionSubmission::Rejected(intention);
        };
        // a foreign cache cannot consume or retire this actor's queued intention
        if !cache.owns_in_progress(&camera_id, token) {
            // same-cache displacement retires only the old actor and never its replacement
            if cache.is_reservation_scope(token) {
                self.terminal(LeaseOutcome::Failed, report, None);
                return AdmittedCameraLineDetectionIntentionSubmission::Displaced(intention);
            }
            return AdmittedCameraLineDetectionIntentionSubmission::Rejected(intention);
        }
        // one stage cannot hand the same opaque callback generation to a provider twice
        if already_submitted {
            return AdmittedCameraLineDetectionIntentionSubmission::Rejected(intention);
        }
        let mut retained = Some((intention, submit));
        let state = &mut self.state;
        let admitted = self.run.start_new_effect(scheduler, || {
            Self::mark_intention_submitted(state, stage, token);
            let (intention, submit) = retained
                .take()
                .expect("admitted camera intention must remain available");
            submit(intention)
        });
        match admitted {
            Ok(result) => AdmittedCameraLineDetectionIntentionSubmission::Submitted(result),
            Err(source) => {
                let (intention, _) = retained
                    .take()
                    .expect("denied camera intention must remain unconsumed");
                let receipt = cache.abandon_in_progress(&camera_id, token);
                self.terminal(LeaseOutcome::Failed, report, receipt);
                AdmittedCameraLineDetectionIntentionSubmission::AuthorityLost { intention, source }
            }
        }
    }

    /// inspect only the exact queued stage and callback generation.
    fn intention_reservation(
        &self,
        stage: CameraLineDetectionIntentionStage,
        token: CameraLineDetectionToken,
    ) -> Option<(String, CameraLineDetectionRefreshReport, bool)> {
        // image and detector tokens cannot cross stages even with one reservation value
        match (&self.state, stage) {
            (
                AdmittedCameraLineDetectionState::AwaitingImage(reservation),
                CameraLineDetectionIntentionStage::Image,
            ) if reservation.token == token => Some((
                reservation.camera_id.clone(),
                reservation.report,
                reservation.intention_submitted,
            )),
            (
                AdmittedCameraLineDetectionState::AwaitingDetector(reservation),
                CameraLineDetectionIntentionStage::Detector,
            ) if reservation.token == token => Some((
                reservation.camera_id.clone(),
                reservation.report,
                reservation.intention_submitted,
            )),
            _ => None,
        }
    }

    /// close the one-shot guard immediately before the external submission call.
    fn mark_intention_submitted(
        state: &mut AdmittedCameraLineDetectionState<S>,
        stage: CameraLineDetectionIntentionStage,
        token: CameraLineDetectionToken,
    ) {
        // exclusive actor custody keeps the validated stage stable before handoff
        match (state, stage) {
            (
                AdmittedCameraLineDetectionState::AwaitingImage(reservation),
                CameraLineDetectionIntentionStage::Image,
            ) if reservation.token == token => reservation.intention_submitted = true,
            (
                AdmittedCameraLineDetectionState::AwaitingDetector(reservation),
                CameraLineDetectionIntentionStage::Detector,
            ) if reservation.token == token => reservation.intention_submitted = true,
            _ => unreachable!("validated camera intention stage changed during submission"),
        }
    }

    /// Observe one exact detector callback without publishing in the same step.
    pub fn complete_detector<E: AdmittedCameraLineDetectionEffects<Status = S>>(
        &mut self,
        scheduler: &SchedulerOwnership,
        token: CameraLineDetectorToken,
        outcome: Result<S, E::Error>,
        cache: &mut CameraLineDetectionCacheState<S>,
        effects: &mut E,
    ) -> AdmittedCameraDetectorObservation<S, E::Error> {
        let prior = mem::replace(
            &mut self.state,
            AdmittedCameraLineDetectionState::Attempting,
        );
        let AdmittedCameraLineDetectionState::AwaitingDetector(mut reservation) = prior else {
            self.state = prior;
            return AdmittedCameraDetectorObservation::Rejected { outcome, token };
        };
        // image-stage tokens cannot cross into detector completion
        if token.reservation != reservation.token {
            self.state = AdmittedCameraLineDetectionState::AwaitingDetector(reservation);
            return AdmittedCameraDetectorObservation::Rejected { outcome, token };
        }
        // retired, replaced or foreign cache reservations cannot consume detector output
        if !cache.owns_in_progress(&reservation.camera_id, reservation.token) {
            // same-cache displacement observes this exact detector without touching replacement
            if cache.is_reservation_scope(reservation.token) {
                self.terminal(LeaseOutcome::Failed, reservation.report, None);
                return AdmittedCameraDetectorObservation::ObservedStale { outcome, token };
            }
            self.state = AdmittedCameraLineDetectionState::AwaitingDetector(reservation);
            return AdmittedCameraDetectorObservation::Rejected { outcome, token };
        }
        let mut retained = Some(outcome);
        let observed = self.run.start_new_effect(scheduler, || {
            match retained
                .take()
                .expect("admitted detector callback must remain available")
            {
                Ok(status) => {
                    reservation.report.refreshed += 1;
                    effects.strip_detection_details(&status)
                }
                Err(error) => {
                    reservation.report.failed += 1;
                    let status = effects.fallback_status(
                        &reservation.camera_id,
                        reservation.checked_at,
                        CameraLineDetectionFailurePhase::Detector,
                        &error,
                    );
                    effects.strip_detection_details(&status)
                }
            }
        });
        match observed {
            Err(source) => {
                let report = reservation.report;
                let receipt = cache.abandon_in_progress(&reservation.camera_id, reservation.token);
                // foreign state retains the exact closed detector stage for matching retirement
                if receipt.is_none() {
                    self.run.stop_heartbeat();
                    self.state = AdmittedCameraLineDetectionState::AwaitingDetector(reservation);
                } else {
                    self.terminal(LeaseOutcome::Failed, report, receipt);
                }
                AdmittedCameraDetectorObservation::AuthorityLost {
                    outcome: retained
                        .take()
                        .expect("denied detector callback must remain unconsumed"),
                    source,
                    token,
                }
            }
            Ok(status) => {
                self.state = AdmittedCameraLineDetectionState::PendingPublish {
                    reservation,
                    status,
                };
                AdmittedCameraDetectorObservation::PublishPending
            }
        }
    }

    /// Publish one sanitized status under a distinct original-run gate.
    pub fn publish(
        &mut self,
        scheduler: &SchedulerOwnership,
        cache: &mut CameraLineDetectionCacheState<S>,
    ) -> AdmittedCameraPublishObservation<S> {
        let prior = mem::replace(
            &mut self.state,
            AdmittedCameraLineDetectionState::Attempting,
        );
        let AdmittedCameraLineDetectionState::PendingPublish {
            reservation,
            status,
        } = prior
        else {
            self.state = prior;
            return AdmittedCameraPublishObservation::NotPending(self.phase());
        };
        // separate cache instances cannot consume the pending sanitized status
        if !cache.owns_in_progress(&reservation.camera_id, reservation.token) {
            // same-cache displacement is irreversible and cannot publish over replacement
            if cache.is_reservation_scope(reservation.token) {
                self.terminal(LeaseOutcome::Failed, reservation.report, None);
                return AdmittedCameraPublishObservation::Displaced;
            }
            self.state = AdmittedCameraLineDetectionState::PendingPublish {
                reservation,
                status,
            };
            return AdmittedCameraPublishObservation::CacheMismatch;
        }
        let mut retained_status = Some(status);
        let published = self.run.start_new_effect(scheduler, || {
            cache.complete_with_publication(
                &reservation.camera_id,
                reservation.token,
                reservation.checked_at_ms,
                retained_status
                    .take()
                    .expect("validated cache status must remain available"),
            )
        });
        match published {
            Err(source) => {
                let report = reservation.report;
                let receipt = cache.abandon_in_progress(&reservation.camera_id, reservation.token);
                self.terminal(LeaseOutcome::Failed, report, receipt);
                AdmittedCameraPublishObservation::AuthorityLost(source)
            }
            // exclusive mutable cache custody cannot invalidate the prevalidated token here
            Ok(None) => unreachable!("exclusive exact reservation disappeared during publish"),
            Ok(Some(receipt)) => {
                self.state = AdmittedCameraLineDetectionState::Scanning(SerialScan {
                    camera_ids: reservation.camera_ids,
                    index: reservation.index + 1,
                    report: reservation.report,
                });
                AdmittedCameraPublishObservation::Published(receipt)
            }
        }
    }

    /// Settle one true join only from opaque exact core proof.
    pub fn observe_join(
        &mut self,
        scheduler: &SchedulerOwnership,
        receipt: CameraLineDetectionCompletionReceipt,
    ) -> AdmittedCameraJoinObservation {
        let prior = mem::replace(
            &mut self.state,
            AdmittedCameraLineDetectionState::Attempting,
        );
        let AdmittedCameraLineDetectionState::AwaitingJoin {
            camera_ids,
            index,
            join,
            mut report,
        } = prior
        else {
            self.state = prior;
            return AdmittedCameraJoinObservation::Rejected(receipt);
        };
        let joined = match join.observe(receipt.clone()) {
            Ok(joined) => joined,
            Err(join) => {
                self.state = AdmittedCameraLineDetectionState::AwaitingJoin {
                    camera_ids,
                    index,
                    join,
                    report,
                };
                return AdmittedCameraJoinObservation::Rejected(receipt);
            }
        };
        // an exact receipt still cannot settle after original owner loss
        if let Err(source) = self.run.start_new_effect(scheduler, || ()) {
            self.terminal(LeaseOutcome::Failed, report, None);
            return AdmittedCameraJoinObservation::AuthorityLost { receipt, source };
        }
        match joined {
            CameraLineDetectionJoinOutcome::Completed => {
                report.joined += 1;
                self.state = AdmittedCameraLineDetectionState::Scanning(SerialScan {
                    camera_ids,
                    index: index + 1,
                    report,
                });
                AdmittedCameraJoinObservation::Completed
            }
            CameraLineDetectionJoinOutcome::Abandoned => {
                self.terminal(LeaseOutcome::Failed, report, Some(receipt));
                AdmittedCameraJoinObservation::Abandoned
            }
        }
    }

    /// Settle one actor join from typed exact-publication identity.
    pub fn observe_publication(
        &mut self,
        scheduler: &SchedulerOwnership,
        publication: &CameraLineDetectionPublication<S>,
    ) -> AdmittedCameraJoinObservation {
        self.observe_join(scheduler, publication.receipt())
    }

    /// Issue one join-tracked renewal on the original run.
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// Revalidate pending custody and retire only an exact local reservation on loss.
    pub fn observe_owner(
        &mut self,
        scheduler: &SchedulerOwnership,
        cache: &mut CameraLineDetectionCacheState<S>,
    ) -> AdmittedCameraOwnerObservation {
        // terminal actors have no image, detector, join or publish boundary to retire
        if matches!(
            self.state,
            AdmittedCameraLineDetectionState::Terminal { .. }
        ) {
            return AdmittedCameraOwnerObservation::NotPending(self.phase());
        }
        match self.run.start_new_effect(scheduler, || ()) {
            Ok(()) => AdmittedCameraOwnerObservation::Current,
            Err(source) => {
                self.fail_pending(cache);
                AdmittedCameraOwnerObservation::Lost(source)
            }
        }
    }

    /// Observe renewal loss and retire only a locally owned reservation.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
        cache: &mut CameraLineDetectionCacheState<S>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // confirmed loss closes all later image, detector and publish admission
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.fail_pending(cache);
        }
        observed
    }

    /// Transfer only stopped terminal custody to fenced finish.
    pub fn into_terminal(self) -> AdmittedCameraLineDetectionTerminalTransition<S> {
        match self.state {
            AdmittedCameraLineDetectionState::Terminal {
                outcome,
                receipt,
                report,
            } => AdmittedCameraLineDetectionTerminalTransition::Ready(
                CompletedAdmittedCameraLineDetectionRefresh {
                    outcome,
                    receipt,
                    report,
                    run: self.run,
                },
            ),
            _ => AdmittedCameraLineDetectionTerminalTransition::Pending(self),
        }
    }

    /// Close any pending stage after observed heartbeat loss.
    fn fail_pending(&mut self, cache: &mut CameraLineDetectionCacheState<S>) {
        let prior = mem::replace(
            &mut self.state,
            AdmittedCameraLineDetectionState::Attempting,
        );
        match prior {
            AdmittedCameraLineDetectionState::AwaitingImage(reservation) => {
                // unresolved transport remains the shared join owner until exact observation
                self.run.stop_heartbeat();
                self.state = AdmittedCameraLineDetectionState::AwaitingImage(reservation);
            }
            AdmittedCameraLineDetectionState::AwaitingDetector(reservation) => {
                // unresolved detector remains the shared join owner until exact observation
                self.run.stop_heartbeat();
                self.state = AdmittedCameraLineDetectionState::AwaitingDetector(reservation);
            }
            AdmittedCameraLineDetectionState::PendingPublish {
                reservation,
                status,
            } => {
                let report = reservation.report;
                let receipt = cache.abandon_in_progress(&reservation.camera_id, reservation.token);
                // same-scope displacement is terminal because no callback remains to observe
                if receipt.is_none() && cache.is_reservation_scope(reservation.token) {
                    self.terminal(LeaseOutcome::Failed, report, None);
                } else if receipt.is_none() {
                    // foreign cache keeps sanitized publish custody for matching retirement
                    self.run.stop_heartbeat();
                    self.state = AdmittedCameraLineDetectionState::PendingPublish {
                        reservation,
                        status,
                    };
                } else {
                    self.terminal(LeaseOutcome::Failed, report, receipt);
                }
            }
            AdmittedCameraLineDetectionState::Scanning(scan) => {
                self.terminal(LeaseOutcome::Failed, scan.report, None);
            }
            AdmittedCameraLineDetectionState::AwaitingJoin { report, .. } => {
                self.terminal(LeaseOutcome::Failed, report, None);
            }
            AdmittedCameraLineDetectionState::Terminal {
                receipt, report, ..
            } => self.terminal(LeaseOutcome::Failed, report, receipt),
            AdmittedCameraLineDetectionState::Ready
            | AdmittedCameraLineDetectionState::Attempting => self.terminal(
                LeaseOutcome::Failed,
                CameraLineDetectionRefreshReport::default(),
                None,
            ),
        }
    }

    /// Stop heartbeat and new-effect admission with one final report.
    fn terminal(
        &mut self,
        outcome: LeaseOutcome,
        report: CameraLineDetectionRefreshReport,
        receipt: Option<CameraLineDetectionCompletionReceipt>,
    ) {
        self.run.stop_heartbeat();
        self.state = AdmittedCameraLineDetectionState::Terminal {
            outcome,
            receipt,
            report,
        };
    }
}

enum AdvanceResult {
    Completed(CameraLineDetectionRefreshReport),
    ImageStarted(CameraReservation),
    Joined {
        camera_ids: Vec<String>,
        index: usize,
        join: CameraLineDetectionJoin,
        report: CameraLineDetectionRefreshReport,
    },
}

enum ImageResult<S> {
    DetectorStarted(CameraLineDetectorToken),
    PublishFallback(S),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedCameraLineDetectionStep {
    Scanning,
    ImageStarted(CameraLineImageToken),
    Joined,
    Completed(CameraLineDetectionRefreshReport),
    AuthorityLost(AdminOperationEffectAdmissionError),
    NotReady(AdmittedCameraLineDetectionPhase),
}

pub enum AdmittedCameraImageObservation<I, E> {
    DetectorStarted(CameraLineDetectorToken),
    PublishPending,
    AuthorityLost {
        outcome: Result<I, E>,
        source: AdminOperationEffectAdmissionError,
        token: CameraLineImageToken,
    },
    ObservedStale {
        outcome: Result<I, E>,
        token: CameraLineImageToken,
    },
    Rejected {
        outcome: Result<I, E>,
        token: CameraLineImageToken,
    },
}

pub enum AdmittedCameraDetectorObservation<S, E> {
    PublishPending,
    AuthorityLost {
        outcome: Result<S, E>,
        source: AdminOperationEffectAdmissionError,
        token: CameraLineDetectorToken,
    },
    ObservedStale {
        outcome: Result<S, E>,
        token: CameraLineDetectorToken,
    },
    Rejected {
        outcome: Result<S, E>,
        token: CameraLineDetectorToken,
    },
}

pub enum AdmittedCameraPublishObservation<S> {
    Published(CameraLineDetectionPublication<S>),
    AuthorityLost(AdminOperationEffectAdmissionError),
    CacheMismatch,
    Displaced,
    NotPending(AdmittedCameraLineDetectionPhase),
}

pub enum AdmittedCameraJoinObservation {
    Completed,
    Abandoned,
    AuthorityLost {
        receipt: CameraLineDetectionCompletionReceipt,
        source: AdminOperationEffectAdmissionError,
    },
    Rejected(CameraLineDetectionCompletionReceipt),
}

pub enum AdmittedCameraOwnerObservation {
    Current,
    Lost(AdminOperationEffectAdmissionError),
    NotPending(AdmittedCameraLineDetectionPhase),
}

#[must_use = "rejected scheduler custody remains intact"]
pub enum AdmittedCameraLineDetectionSchedulerSelection<S> {
    Accepted(AdmittedCameraLineDetectionRefresh<S>),
    Rejected(CurrentSchedulerAdmittedOwnerOperation),
}

#[must_use = "rejected manual custody retains its original run"]
pub enum AdmittedCameraLineDetectionManualSelection<S> {
    Accepted(Box<AdmittedCameraLineDetectionRefresh<S>>),
    Rejected(AdminOperationRun),
}

#[must_use = "pending camera refresh retains callback custody"]
pub enum AdmittedCameraLineDetectionTerminalTransition<S> {
    Ready(CompletedAdmittedCameraLineDetectionRefresh),
    Pending(AdmittedCameraLineDetectionRefresh<S>),
}

#[must_use = "completed camera refresh still requires fenced finish"]
pub struct CompletedAdmittedCameraLineDetectionRefresh {
    outcome: LeaseOutcome,
    receipt: Option<CameraLineDetectionCompletionReceipt>,
    report: CameraLineDetectionRefreshReport,
    run: AdminOperationRun,
}

impl CompletedAdmittedCameraLineDetectionRefresh {
    /// Return the final sanitized report.
    pub const fn report(&self) -> CameraLineDetectionRefreshReport {
        self.report
    }

    /// Return exact completion or abandonment proof when the actor minted one.
    pub fn receipt(&self) -> Option<&CameraLineDetectionCompletionReceipt> {
        self.receipt.as_ref()
    }

    /// Observe one late heartbeat receipt before terminal mutation.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // matched late loss overrides optimistic success
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.outcome = LeaseOutcome::Failed;
        }
        observed
    }

    /// Finish the original dedicated row through its token fence.
    pub fn finish<I: AdminOperationRunInputs, D: AdminOperationRunDatabase>(
        &mut self,
        inputs: &mut I,
        database: &mut D,
    ) -> Result<AdminOperationFinish, AdminOperationFinishError<I::Error, D::Error>> {
        self.run.finish(inputs, database, self.outcome)
    }
}

/// Pin the two exact source registrations and reject adjacent source classes.
fn is_allowed_scheduler_source(metadata: CurrentSchedulerJobMetadata) -> bool {
    let registration = metadata.registration();
    // registration must name the dedicated non-OpenAI operation
    if registration.task
        != SchedulerTask::OwnerOperation(AdminOperationName::CameraLineDetectionRefresh)
    {
        return false;
    }
    match (registration.timing, metadata.source()) {
        (
            RegistrationTiming::Deferred {
                delay_ms,
                tracked,
                unref,
            },
            CurrentSchedulerJobSource::Startup {
                execution: CurrentSchedulerStartupExecution::TrackedBackground,
            },
        ) => {
            registration.name == "camera line detection"
                && delay_ms == CAMERA_LINE_DETECTION_STARTUP_DELAY_MS as u64
                && tracked
                && unref
        }
        (RegistrationTiming::Scheduled(calendar), CurrentSchedulerJobSource::Recurring { .. }) => {
            registration.name == "camera line detection refresh"
                && calendar.hour.is_none()
                && calendar.minute == SchedulerMinute::Any
                && calendar.second == CAMERA_LINE_DETECTION_SCHEDULE_SECOND
                && calendar.time_zone == TimeZone::ServerLocal
        }
        (RegistrationTiming::Immediate | RegistrationTiming::Deferred { .. }, _)
        | (RegistrationTiming::Scheduled(_), CurrentSchedulerJobSource::Startup { .. }) => false,
    }
}
