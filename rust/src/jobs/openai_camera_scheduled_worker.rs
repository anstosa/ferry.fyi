//! Owned scheduled camera context acquired only by the local singleflight leader.

use std::sync::{Arc, Mutex};

use super::openai_camera_batch::OpenaiCameraBatchEffects;
use super::openai_camera_round::{OpenaiCameraLocalRoundState, OpenaiCameraRoundDeparture};
use super::openai_camera_run::OpenaiCameraRunDefinition;
use super::openai_camera_scheduled_driver::{
    OpenaiCameraScheduledDriverError, OpenaiCameraScheduledDriverOutcome,
    drive_openai_camera_scheduled_round,
};
use super::openai_camera_scheduled_join::{
    OpenaiCameraScheduledJoin, OpenaiCameraScheduledJoinError,
};

/// Keep context poisoning distinct from exact scheduled driver failures.
#[derive(Debug, Eq, PartialEq)]
pub enum OpenaiCameraScheduledWorkerError<E> {
    ContextPoisoned,
    Driver(OpenaiCameraScheduledDriverError<E>),
}

/// Preserve join custody outside the exact shared worker lifecycle result.
pub type OpenaiCameraScheduledWorkerResult<E> = Result<
    Arc<Result<OpenaiCameraScheduledDriverOutcome, OpenaiCameraScheduledWorkerError<E>>>,
    OpenaiCameraScheduledJoinError,
>;

/// Own the mutable lifecycle inputs behind one fail-closed local custody lock.
struct OpenaiCameraScheduledWorkerContext<E> {
    effects: E,
    local: OpenaiCameraLocalRoundState,
}

/// Share one in-flight completion before acquiring its mutable lifecycle context.
pub struct OpenaiCameraScheduledWorker<E>
where
    E: OpenaiCameraBatchEffects,
{
    context: Mutex<OpenaiCameraScheduledWorkerContext<E>>,
    join: OpenaiCameraScheduledJoin<
        OpenaiCameraScheduledDriverOutcome,
        OpenaiCameraScheduledWorkerError<E::Error>,
    >,
}

impl<E> OpenaiCameraScheduledWorker<E>
where
    E: OpenaiCameraBatchEffects,
{
    /// Construct one inactive process-local worker around inert lifecycle ports.
    pub fn new(effects: E) -> Self {
        Self {
            context: Mutex::new(OpenaiCameraScheduledWorkerContext {
                effects,
                local: OpenaiCameraLocalRoundState::idle(),
            }),
            join: OpenaiCameraScheduledJoin::new(),
        }
    }

    /// Join an active result or let the sole leader acquire and drive the context.
    pub fn run(
        &self,
        definitions: &[OpenaiCameraRunDefinition],
        departures: &[OpenaiCameraRoundDeparture],
        inference_key: &str,
    ) -> OpenaiCameraScheduledWorkerResult<E::Error> {
        self.join.run_shared(|| {
            let mut context = self
                .context
                .lock()
                .map_err(|_| OpenaiCameraScheduledWorkerError::ContextPoisoned)?;
            let OpenaiCameraScheduledWorkerContext { effects, local } = &mut *context;
            drive_openai_camera_scheduled_round(
                local,
                definitions,
                departures,
                inference_key,
                effects,
            )
            .map_err(OpenaiCameraScheduledWorkerError::Driver)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::thread;

    use super::super::openai_camera_batch::{
        OpenaiCameraBatchDefinition, OpenaiCameraOrderedPreparation,
        OpenaiCameraPreparationCompletion,
    };
    use super::super::openai_camera_frame::OpenaiCameraPreparedFrame;
    use super::super::openai_camera_lane::{
        OpenaiCameraLaneImageResult, OpenaiCameraOccupancy, OpenaiCameraPhysicalLane,
        OpenaiCameraSectionResult,
    };
    use super::super::openai_camera_round::{
        OpenaiCameraClassification, OpenaiCameraRoundEffects, OpenaiCameraRoundState,
    };
    use super::*;

    const BASE: i64 = 1_798_192_800_000;
    const PIPELINE_SOURCE: &str = include_str!("../../../server/lib/openaiCameraPipeline.ts");

    /// Count the exact durable and paid boundaries shared across worker threads.
    #[derive(Default)]
    struct Counts {
        claims: AtomicUsize,
        classifications: AtomicUsize,
        preparations: AtomicUsize,
        saves: AtomicUsize,
    }

    /// Hold the admitted leader until a real follower starts joining.
    #[derive(Default)]
    struct AdmissionGate {
        follower_started: AtomicBool,
    }

    /// Keep every worker effect deterministic, inert, and locally counted.
    struct FakeEffects {
        claim_error: Option<&'static str>,
        counts: Arc<Counts>,
        gate: Option<Arc<AdmissionGate>>,
        panic_on_claim: bool,
        state_to_claim: Option<OpenaiCameraRoundState<OpenaiCameraLaneImageResult>>,
        clocks: VecDeque<i64>,
    }

    impl FakeEffects {
        /// Construct one worker effect owner with an optional concurrent admission gate.
        fn active(counts: Arc<Counts>, gate: Option<Arc<AdmissionGate>>) -> Self {
            Self {
                claim_error: None,
                counts,
                gate,
                panic_on_claim: false,
                state_to_claim: Some(OpenaiCameraRoundState::default()),
                clocks: VecDeque::from(vec![BASE; 64]),
            }
        }

        /// Construct one effect owner that unwinds while holding worker context custody.
        fn panicking(counts: Arc<Counts>) -> Self {
            Self {
                panic_on_claim: true,
                ..Self::active(counts, None)
            }
        }

        /// Construct one effect owner that returns one ordinary durable claim error.
        fn failing(counts: Arc<Counts>) -> Self {
            Self {
                claim_error: Some("store unavailable"),
                ..Self::active(counts, None)
            }
        }
    }

    impl OpenaiCameraRoundEffects for FakeEffects {
        type Error = &'static str;
        type Image = String;
        type Result = OpenaiCameraLaneImageResult;

        /// Return the next exact source-owned clock read.
        fn now_epoch_milliseconds(&mut self) -> i64 {
            self.clocks.pop_front().unwrap_or(BASE)
        }

        /// Claim once while holding the leader for a concurrently started follower.
        fn begin_round(
            &mut self,
            _slot_ms: i64,
        ) -> Result<Option<OpenaiCameraRoundState<Self::Result>>, Self::Error> {
            self.counts.claims.fetch_add(1, Ordering::SeqCst);
            // model a provider/store panic while the owned context lock is held
            if self.panic_on_claim {
                panic!("inert durable claim panicked")
            }
            // return one typed store failure without poisoning worker custody
            if let Some(error) = self.claim_error.take() {
                return Err(error);
            }
            // keep the exact admitted leader active until the follower starts
            if let Some(gate) = &self.gate {
                // bound the test handshake without ambient timers
                for _ in 0..100_000 {
                    if gate.follower_started.load(Ordering::SeqCst) {
                        // yield repeatedly so the signalled caller enters the join
                        for _ in 0..10_000 {
                            thread::yield_now();
                        }
                        break;
                    }
                    thread::yield_now();
                }
            }
            Ok(self.state_to_claim.take())
        }

        /// Keep the inert round active through its exact final publication.
        fn is_aborted(&self) -> bool {
            false
        }

        /// Count every in-memory state publication without external persistence.
        fn save_state(
            &mut self,
            _state: &OpenaiCameraRoundState<Self::Result>,
        ) -> Result<(), Self::Error> {
            self.counts.saves.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        /// Return one exact grouped classification and count the paid boundary.
        fn classify(
            &mut self,
            images: &[Self::Image],
        ) -> Result<Vec<OpenaiCameraClassification<Self::Result>>, Self::Error> {
            self.counts.classifications.fetch_add(1, Ordering::SeqCst);
            Ok(images
                .iter()
                .map(|camera_id| OpenaiCameraClassification {
                    camera_id: camera_id.clone(),
                    result: image_result(camera_id),
                })
                .collect())
        }
    }

    impl OpenaiCameraBatchEffects for FakeEffects {
        /// Return input-ordered inert frames and count one grouped preparation boundary.
        fn prepare_concurrently(
            &mut self,
            definitions: &[OpenaiCameraBatchDefinition],
        ) -> Vec<OpenaiCameraOrderedPreparation<Self::Image>> {
            self.counts.preparations.fetch_add(1, Ordering::SeqCst);
            definitions
                .iter()
                .map(|definition| OpenaiCameraOrderedPreparation {
                    camera_id: definition.camera_id.clone(),
                    completion: OpenaiCameraPreparationCompletion::Prepared {
                        checked_at_ms: BASE,
                        frame: OpenaiCameraPreparedFrame {
                            fingerprint: format!("fingerprint-{}", definition.camera_id),
                            frame_token: format!("token-{}", definition.camera_id),
                            frame_updated_at_ms: Some(BASE),
                            image: definition.camera_id.clone(),
                        },
                    },
                })
                .collect()
        }
    }

    /// Construct one reviewed camera with one provider section.
    fn definition() -> OpenaiCameraRunDefinition {
        OpenaiCameraRunDefinition {
            camera_id: "camera".to_owned(),
            marker_id: "camera".to_owned(),
            order: 1,
            physical_lanes: vec![OpenaiCameraPhysicalLane {
                lane_id: "physical".to_owned(),
                section_ids: vec!["section".to_owned()],
            }],
            reviewed: true,
            terminal_id: "terminal".to_owned(),
        }
    }

    /// Construct one active vehicle departure for the camera terminal.
    fn departure() -> OpenaiCameraRoundDeparture {
        OpenaiCameraRoundDeparture {
            allows_vehicles: true,
            is_cancelled: false,
            predicted_departure_at_ms: Some(BASE + 30 * 60_000),
            terminal_id: "terminal".to_owned(),
        }
    }

    /// Construct one valid provider result for the inert prepared frame.
    fn image_result(camera_id: &str) -> OpenaiCameraLaneImageResult {
        OpenaiCameraLaneImageResult {
            camera_id: camera_id.to_owned(),
            lanes: vec![OpenaiCameraSectionResult {
                camera_id: camera_id.to_owned(),
                lane_id: "section".to_owned(),
                occupancy_state: Some(OpenaiCameraOccupancy::Low),
                passing: Some(false),
                skipped_due_to_visibility: false,
            }],
            visibility_problems: false,
        }
    }

    /// Wait for the leader's exact durable claim without sleeping.
    fn wait_for_claim(counts: &Counts) {
        // bound cooperative scheduling in the standalone thread fixture
        for _ in 0..100_000 {
            if counts.claims.load(Ordering::SeqCst) == 1 {
                return;
            }
            thread::yield_now();
        }
        panic!("leader did not reach durable admission")
    }

    /// Bind shared promise assignment before scheduled work to the current source.
    #[test]
    fn source_contract_joins_before_scheduled_lifecycle_effects() {
        let guard = PIPELINE_SOURCE.find("if (this.inProgress)").unwrap();
        let assignment = PIPELINE_SOURCE
            .find("this.inProgress = this.runScheduledRound().finally(() =>")
            .unwrap();
        let slot = PIPELINE_SOURCE
            .find("const slot = getOpenaiCameraSlot(this.now())")
            .unwrap();

        assert!(guard < assignment);
        assert!(assignment < slot);
    }

    /// Share one active admitted driver result with one durable claim and paid attempt.
    #[test]
    fn concurrent_follower_joins_before_context_and_paid_effects() {
        let counts = Arc::new(Counts::default());
        let gate = Arc::new(AdmissionGate::default());
        let worker = Arc::new(OpenaiCameraScheduledWorker::new(FakeEffects::active(
            Arc::clone(&counts),
            Some(Arc::clone(&gate)),
        )));

        let leader = {
            let worker = Arc::clone(&worker);
            thread::spawn(move || {
                worker
                    .run(&[definition()], &[departure()], "model:prompt")
                    .unwrap()
            })
        };
        wait_for_claim(&counts);
        let follower = {
            let gate = Arc::clone(&gate);
            let worker = Arc::clone(&worker);
            thread::spawn(move || {
                gate.follower_started.store(true, Ordering::SeqCst);
                worker
                    .run(&[definition()], &[departure()], "model:prompt")
                    .unwrap()
            })
        };

        let leader_result = leader.join().unwrap();
        let follower_result = follower.join().unwrap();
        assert!(Arc::ptr_eq(&leader_result, &follower_result));
        assert!(matches!(
            &*leader_result,
            Ok(OpenaiCameraScheduledDriverOutcome::Completed(_))
        ));
        assert_eq!(counts.claims.load(Ordering::SeqCst), 1);
        assert_eq!(counts.preparations.load(Ordering::SeqCst), 1);
        assert_eq!(counts.classifications.load(Ordering::SeqCst), 1);
    }

    /// Fail closed after a context-owning panic instead of recovering poisoned effects.
    #[test]
    fn poisoned_context_is_shared_as_typed_failure_without_recovery() {
        let counts = Arc::new(Counts::default());
        let worker = Arc::new(OpenaiCameraScheduledWorker::new(FakeEffects::panicking(
            Arc::clone(&counts),
        )));
        let panicking = {
            let worker = Arc::clone(&worker);
            thread::spawn(move || worker.run(&[], &[], "model:prompt"))
        };
        assert!(panicking.join().is_err());

        let poisoned = worker.run(&[], &[], "model:prompt").unwrap();
        assert_eq!(
            *poisoned,
            Err(OpenaiCameraScheduledWorkerError::ContextPoisoned)
        );
        assert_eq!(counts.claims.load(Ordering::SeqCst), 1);
        assert_eq!(counts.classifications.load(Ordering::SeqCst), 0);
    }

    /// Share an ordinary driver error without poisoning or preventing a later generation.
    #[test]
    fn ordinary_driver_error_remains_typed_and_releases_worker() {
        let counts = Arc::new(Counts::default());
        let worker = OpenaiCameraScheduledWorker::new(FakeEffects::failing(Arc::clone(&counts)));

        let failed = worker.run(&[], &[], "model:prompt").unwrap();
        assert_eq!(
            *failed,
            Err(OpenaiCameraScheduledWorkerError::Driver(
                OpenaiCameraScheduledDriverError::Start(
                    super::super::openai_camera_round::OpenaiCameraRoundStartError::Store(
                        "store unavailable"
                    )
                )
            ))
        );

        let recovered = worker.run(&[], &[], "model:prompt").unwrap();
        assert!(matches!(
            &*recovered,
            Ok(OpenaiCameraScheduledDriverOutcome::Completed(_))
        ));
        assert_eq!(counts.claims.load(Ordering::SeqCst), 2);
        assert_eq!(counts.classifications.load(Ordering::SeqCst), 0);
    }
}
