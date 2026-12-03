//! Grouped OpenAI camera preparation and single-prompt submission.

use std::collections::HashSet;

use super::openai_camera_frame::{
    OpenaiCameraFrameDecision, OpenaiCameraPreparedFrame, project_openai_camera_frame,
};
use super::openai_camera_lane::{
    OpenaiCameraLaneDefinition, OpenaiCameraLaneImageResult, OpenaiCameraPhysicalLane,
    aggregate_openai_camera_lanes,
};
use super::openai_camera_round::{
    OpenaiCameraRoundEffects, OpenaiCameraRoundState, OpenaiCameraSubmissionError,
    OpenaiCameraSubmissionOutcome, openai_camera_round_is_current,
    submit_openai_camera_prepared_batch_with_projection,
};

/// Bind one selected camera identity to its physical-lane projection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraBatchDefinition {
    pub camera_id: String,
    pub physical_lanes: Vec<OpenaiCameraPhysicalLane>,
}

impl OpenaiCameraBatchDefinition {
    /// Project this batch definition through the lane aggregator's exact shape.
    fn lane_definition(&self) -> OpenaiCameraLaneDefinition {
        OpenaiCameraLaneDefinition {
            camera_id: self.camera_id.clone(),
            physical_lanes: self.physical_lanes.clone(),
        }
    }
}

/// Preserve one concurrent preparation's own completion clock and failure state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OpenaiCameraPreparationCompletion<I> {
    Prepared {
        checked_at_ms: i64,
        frame: OpenaiCameraPreparedFrame<I>,
    },
    Failed {
        checked_at_ms: i64,
        expired: bool,
    },
}

/// Return Promise-all-equivalent preparation output in selected input order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraOrderedPreparation<I> {
    pub camera_id: String,
    pub completion: OpenaiCameraPreparationCompletion<I>,
}

/// Keep concurrent preprocessing inert while reusing the round's store/provider ports.
pub trait OpenaiCameraBatchEffects:
    OpenaiCameraRoundEffects<Result = OpenaiCameraLaneImageResult>
{
    /// Start every supplied preparation together and return one result per input in input order.
    fn prepare_concurrently(
        &mut self,
        definitions: &[OpenaiCameraBatchDefinition],
    ) -> Vec<OpenaiCameraOrderedPreparation<Self::Image>>;
}

/// Report the source's effect-free skip, saved checks, or grouped submission result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraBatchOutcome {
    SkippedInactive,
    SavedWithoutSubmission,
    Submission(OpenaiCameraSubmissionOutcome),
}

/// Separate impossible injected preparation order from exact store failures.
#[derive(Debug, Eq, PartialEq)]
pub enum OpenaiCameraBatchError<E> {
    InvalidPreparationOrder,
    PersistPreparation(E),
    Submission(OpenaiCameraSubmissionError<E>),
}

/// Process one selected set through concurrent preparation and one grouped prompt.
pub fn process_openai_camera_batch<E>(
    state: &mut OpenaiCameraRoundState<OpenaiCameraLaneImageResult>,
    definitions: &[OpenaiCameraBatchDefinition],
    visited: &mut HashSet<String>,
    slot_ms: i64,
    deadline_ms: i64,
    inference_key: &str,
    effects: &mut E,
) -> Result<OpenaiCameraBatchOutcome, OpenaiCameraBatchError<E::Error>>
where
    E: OpenaiCameraBatchEffects,
{
    // an inactive round starts no preparation or persistence effect
    if !openai_camera_round_is_current(slot_ms, deadline_ms, effects) {
        return Ok(OpenaiCameraBatchOutcome::SkippedInactive);
    }
    let selected = definitions
        .iter()
        .filter(|definition| {
            !visited.contains(&definition.camera_id)
                && (effects.diagnostic()
                    || state
                        .cameras
                        .get(&definition.camera_id)
                        .and_then(|observation| observation.last_submitted_slot_ms)
                        != Some(slot_ms))
        })
        .cloned()
        .collect::<Vec<_>>();
    // reserve every selected fetch identity before starting concurrent preparation
    for definition in &selected {
        visited.insert(definition.camera_id.clone());
    }
    // an empty Promise-all boundary starts no injected preparation work
    let prepared = if selected.is_empty() {
        vec![]
    } else {
        effects.prepare_concurrently(&selected)
    };
    let ordered = prepared.len() == selected.len()
        && prepared
            .iter()
            .zip(&selected)
            .all(|(prepared, definition)| prepared.camera_id == definition.camera_id);
    // a real Promise.all cannot change cardinality or input order
    if !ordered {
        return Err(OpenaiCameraBatchError::InvalidPreparationOrder);
    }
    let mut pending = Vec::new();
    // project every independent completion after the ordered Promise-all barrier
    for prepared in prepared {
        let decision = match prepared.completion {
            OpenaiCameraPreparationCompletion::Prepared {
                checked_at_ms,
                frame,
            } => project_openai_camera_frame(
                state,
                &prepared.camera_id,
                Ok::<_, ()>(frame),
                checked_at_ms,
                inference_key,
                false,
            ),
            OpenaiCameraPreparationCompletion::Failed {
                checked_at_ms,
                expired,
            } => project_openai_camera_frame::<_, E::Image, _>(
                state,
                &prepared.camera_id,
                Err(()),
                checked_at_ms,
                inference_key,
                expired,
            ),
        };
        // only changed nonstale frames enter the paid grouped prompt
        if let OpenaiCameraFrameDecision::Pending(submission) = decision {
            pending.push(submission);
        }
    }
    // checks, reuse, and preparation failures still require one durable save
    if pending.is_empty() {
        effects
            .save_state(state)
            .map_err(OpenaiCameraBatchError::PersistPreparation)?;
        return Ok(OpenaiCameraBatchOutcome::SavedWithoutSubmission);
    }
    let submission = submit_openai_camera_prepared_batch_with_projection(
        state,
        slot_ms,
        deadline_ms,
        pending,
        inference_key,
        effects,
        |camera_id, result| {
            let definition = selected
                .iter()
                .find(|definition| definition.camera_id == camera_id)
                .expect("pending camera retains its selected definition");
            aggregate_openai_camera_lanes(&definition.lane_definition(), result)
        },
    )
    .map_err(OpenaiCameraBatchError::Submission)?;
    // expiry before attempt still persists completed preparation observations
    if submission == OpenaiCameraSubmissionOutcome::ExpiredBeforeAttempt {
        effects
            .save_state(state)
            .map_err(OpenaiCameraBatchError::PersistPreparation)?;
    }
    Ok(OpenaiCameraBatchOutcome::Submission(submission))
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::super::openai_camera_lane::{OpenaiCameraOccupancy, OpenaiCameraSectionResult};
    use super::super::openai_camera_round::{
        OpenaiCameraClassification, OpenaiCameraFreshness, OpenaiCameraObservationError,
        OpenaiCameraRoundObservation,
    };
    use super::*;

    const ROUND_SOURCE: &str = include_str!("../../../server/lib/openaiCameraRoundEngine.ts");
    const PIPELINE_SOURCE: &str = include_str!("../../../server/lib/openaiCameraPipeline.ts");
    const BASE: i64 = 1_798_192_800_000;
    const DEADLINE: i64 = BASE + 270_000;

    /// Record only sanitized fake boundary calls.
    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Classify(Vec<&'static str>),
        Prepare(Vec<String>),
        Save,
    }

    /// Keep every process-batch external effect in memory.
    struct FakeEffects {
        aborted: bool,
        calls: Vec<Call>,
        classifications:
            Result<Vec<OpenaiCameraClassification<OpenaiCameraLaneImageResult>>, &'static str>,
        clocks: VecDeque<i64>,
        preparations: Vec<OpenaiCameraOrderedPreparation<&'static str>>,
        saves: Vec<OpenaiCameraRoundState<OpenaiCameraLaneImageResult>>,
    }

    impl FakeEffects {
        /// Construct one active fake with no configured external output.
        fn active() -> Self {
            Self {
                aborted: false,
                calls: vec![],
                classifications: Ok(vec![]),
                clocks: VecDeque::from(vec![BASE; 32]),
                preparations: vec![],
                saves: vec![],
            }
        }
    }

    impl OpenaiCameraRoundEffects for FakeEffects {
        type Error = &'static str;
        type Image = &'static str;
        type Result = OpenaiCameraLaneImageResult;

        /// Return the next exact fake fence or completion clock.
        fn now_epoch_milliseconds(&mut self) -> i64 {
            self.clocks.pop_front().unwrap_or(BASE)
        }

        /// Reject use of the outer durable claim in this inner adapter test.
        fn begin_round(
            &mut self,
            _slot_ms: i64,
        ) -> Result<Option<OpenaiCameraRoundState<Self::Result>>, Self::Error> {
            panic!("batch adapter does not own outer round admission")
        }

        /// Expose the inert cancellation fence.
        fn is_aborted(&self) -> bool {
            self.aborted
        }

        /// Snapshot each exact durable save boundary.
        fn save_state(
            &mut self,
            state: &OpenaiCameraRoundState<Self::Result>,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::Save);
            self.saves.push(state.clone());
            Ok(())
        }

        /// Return one configured grouped provider response without retrying.
        fn classify(
            &mut self,
            images: &[Self::Image],
        ) -> Result<Vec<OpenaiCameraClassification<Self::Result>>, Self::Error> {
            self.calls.push(Call::Classify(images.to_vec()));
            self.classifications.clone()
        }
    }

    impl OpenaiCameraBatchEffects for FakeEffects {
        /// Model Promise.all as one input-ordered concurrent preparation boundary.
        fn prepare_concurrently(
            &mut self,
            definitions: &[OpenaiCameraBatchDefinition],
        ) -> Vec<OpenaiCameraOrderedPreparation<Self::Image>> {
            self.calls.push(Call::Prepare(
                definitions
                    .iter()
                    .map(|definition| definition.camera_id.clone())
                    .collect(),
            ));
            self.preparations.clone()
        }
    }

    /// Construct one physical lane and its required provider section.
    fn definition(camera_id: &str) -> OpenaiCameraBatchDefinition {
        OpenaiCameraBatchDefinition {
            camera_id: camera_id.to_owned(),
            physical_lanes: vec![OpenaiCameraPhysicalLane {
                lane_id: format!("physical-{camera_id}"),
                section_ids: vec![format!("section-{camera_id}")],
            }],
        }
    }

    /// Construct one successful source-fresh preparation completion.
    fn prepared(
        camera_id: &str,
        fingerprint: &str,
        image: &'static str,
    ) -> OpenaiCameraOrderedPreparation<&'static str> {
        OpenaiCameraOrderedPreparation {
            camera_id: camera_id.to_owned(),
            completion: OpenaiCameraPreparationCompletion::Prepared {
                checked_at_ms: BASE,
                frame: OpenaiCameraPreparedFrame {
                    fingerprint: fingerprint.to_owned(),
                    frame_token: format!("token-{camera_id}"),
                    frame_updated_at_ms: Some(BASE),
                    image,
                },
            },
        }
    }

    /// Construct one exact raw provider image classification.
    fn result(camera_id: &str, occupancy: OpenaiCameraOccupancy) -> OpenaiCameraLaneImageResult {
        OpenaiCameraLaneImageResult {
            camera_id: camera_id.to_owned(),
            lanes: vec![OpenaiCameraSectionResult {
                camera_id: camera_id.to_owned(),
                lane_id: format!("section-{camera_id}"),
                occupancy_state: Some(occupancy),
                passing: Some(false),
                skipped_due_to_visibility: false,
            }],
            visibility_problems: false,
        }
    }

    /// Bind selection, Promise-all, custody, and grouped publication to canonical source text.
    #[test]
    fn source_contract_matches_grouped_process_batch() {
        assert!(ROUND_SOURCE.contains("const prepared = await Promise.all("));
        assert!(ROUND_SOURCE.contains("for (const { cameraId } of selected)"));
        assert!(
            ROUND_SOURCE.contains("state.cameras[definition.cameraId].lastSubmittedSlot = slot")
        );
        assert!(ROUND_SOURCE.contains("pending.map(({ frame }) => frame.image)"));
        assert!(ROUND_SOURCE.contains("lanes: aggregateOpenaiCameraLanes(definition, result)"));
        assert!(PIPELINE_SOURCE.contains("observation?.lastSubmittedSlot !== currentSlot"));
    }

    /// Prepare selected cameras together and submit one ordered model prompt.
    #[test]
    fn concurrent_preparation_feeds_one_grouped_prompt_and_atomic_projection_save() {
        let mut state = OpenaiCameraRoundState::default();
        state.cameras.insert(
            "same-slot".to_owned(),
            OpenaiCameraRoundObservation {
                last_submitted_slot_ms: Some(BASE),
                ..OpenaiCameraRoundObservation::default()
            },
        );
        let definitions = [definition("a"), definition("b"), definition("same-slot")];
        let mut visited = HashSet::from(["already-visited".to_owned()]);
        let mut effects = FakeEffects::active();
        effects.preparations = vec![
            prepared("a", "fingerprint-a", "image-a"),
            prepared("b", "fingerprint-b", "image-b"),
        ];
        effects.classifications = Ok(vec![
            OpenaiCameraClassification {
                camera_id: "b".to_owned(),
                result: result("b", OpenaiCameraOccupancy::Full),
            },
            OpenaiCameraClassification {
                camera_id: "a".to_owned(),
                result: result("a", OpenaiCameraOccupancy::Low),
            },
        ]);

        assert_eq!(
            process_openai_camera_batch(
                &mut state,
                &definitions,
                &mut visited,
                BASE,
                DEADLINE,
                "model:prompt",
                &mut effects,
            ),
            Ok(OpenaiCameraBatchOutcome::Submission(
                OpenaiCameraSubmissionOutcome::Stored { submitted: 2 }
            ))
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Prepare(vec!["a".to_owned(), "b".to_owned()]),
                Call::Save,
                Call::Classify(vec!["image-a", "image-b"]),
                Call::Save,
            ]
        );
        assert!(visited.contains("a"));
        assert!(visited.contains("b"));
        assert!(!visited.contains("same-slot"));
        assert_eq!(effects.saves.len(), 2);
        assert!(effects.saves[0].cameras["a"].lanes.is_empty());
        assert_eq!(
            effects.saves[1].cameras["a"].lanes[0].occupancy_state,
            Some(OpenaiCameraOccupancy::Low)
        );
        assert_eq!(
            effects.saves[1].cameras["b"].lanes[0].occupancy_state,
            Some(OpenaiCameraOccupancy::Full)
        );
        assert_eq!(effects.saves[1].cameras["a"].error, None);
        assert_eq!(effects.saves[1].cameras["b"].error, None);
    }

    /// Save reused and failed preparations once without a paid provider call.
    #[test]
    fn no_pending_frames_save_checks_without_submission() {
        let mut state = OpenaiCameraRoundState::default();
        state.cameras.insert(
            "reuse".to_owned(),
            OpenaiCameraRoundObservation {
                checked_at_ms: BASE - 1,
                error: None,
                fingerprint: Some("same".to_owned()),
                frame_unchanged_since_ms: BASE - 1,
                frame_token: "old".to_owned(),
                freshness: OpenaiCameraFreshness::Fresh,
                inference_key: Some("model:prompt".to_owned()),
                result: Some(result("reuse", OpenaiCameraOccupancy::Low)),
                ..OpenaiCameraRoundObservation::default()
            },
        );
        let definitions = [definition("reuse"), definition("failed")];
        let mut visited = HashSet::new();
        let mut effects = FakeEffects::active();
        effects.preparations = vec![
            prepared("reuse", "same", "unused-image"),
            OpenaiCameraOrderedPreparation {
                camera_id: "failed".to_owned(),
                completion: OpenaiCameraPreparationCompletion::Failed {
                    checked_at_ms: BASE,
                    expired: false,
                },
            },
        ];

        assert_eq!(
            process_openai_camera_batch(
                &mut state,
                &definitions,
                &mut visited,
                BASE,
                DEADLINE,
                "model:prompt",
                &mut effects,
            ),
            Ok(OpenaiCameraBatchOutcome::SavedWithoutSubmission)
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Prepare(vec!["reuse".to_owned(), "failed".to_owned()]),
                Call::Save,
            ]
        );
        assert!(state.cameras["reuse"].reused);
        assert_eq!(state.cameras["reuse"].error, None);
        assert_eq!(
            state.cameras["failed"].error,
            Some(OpenaiCameraObservationError::ImagePreparationFailed)
        );
    }

    /// Preserve visited and durable same-slot fences before preprocessing.
    #[test]
    fn visited_and_same_slot_cameras_start_no_preparation_or_paid_work() {
        let mut state = OpenaiCameraRoundState::default();
        state.cameras.insert(
            "same-slot".to_owned(),
            OpenaiCameraRoundObservation {
                last_submitted_slot_ms: Some(BASE),
                ..OpenaiCameraRoundObservation::default()
            },
        );
        let definitions = [definition("visited"), definition("same-slot")];
        let mut visited = HashSet::from(["visited".to_owned()]);
        let mut effects = FakeEffects::active();

        assert_eq!(
            process_openai_camera_batch(
                &mut state,
                &definitions,
                &mut visited,
                BASE,
                DEADLINE,
                "model:prompt",
                &mut effects,
            ),
            Ok(OpenaiCameraBatchOutcome::SavedWithoutSubmission)
        );
        assert_eq!(effects.calls, vec![Call::Save]);
        assert_eq!(visited, HashSet::from(["visited".to_owned()]));
    }

    /// Record a grouped provider failure once without retry or lane replacement.
    #[test]
    fn provider_failure_retains_attempt_custody_and_never_retries() {
        let mut state = OpenaiCameraRoundState::default();
        let definitions = [definition("a"), definition("b")];
        let mut visited = HashSet::new();
        let mut effects = FakeEffects::active();
        effects.preparations = vec![
            prepared("a", "fingerprint-a", "image-a"),
            prepared("b", "fingerprint-b", "image-b"),
        ];
        effects.classifications = Err("provider unavailable");

        assert_eq!(
            process_openai_camera_batch(
                &mut state,
                &definitions,
                &mut visited,
                BASE,
                DEADLINE,
                "model:prompt",
                &mut effects,
            ),
            Ok(OpenaiCameraBatchOutcome::Submission(
                OpenaiCameraSubmissionOutcome::ClassificationFailed { submitted: 2 }
            ))
        );
        assert_eq!(
            effects
                .calls
                .iter()
                .filter(|call| matches!(call, Call::Classify(_)))
                .count(),
            1
        );
        assert_eq!(effects.saves.len(), 2);
        assert_eq!(
            state.cameras["a"].error,
            Some(OpenaiCameraObservationError::ClassificationFailed)
        );
        assert_eq!(state.cameras["a"].last_submitted_slot_ms, Some(BASE));
        assert!(state.cameras["a"].lanes.is_empty());
    }

    /// Reject a partial grouped response before publishing any raw or derived result.
    #[test]
    fn invalid_grouped_response_never_publishes_partial_lane_output() {
        let mut state = OpenaiCameraRoundState::default();
        let definitions = [definition("a"), definition("b")];
        let mut visited = HashSet::new();
        let mut effects = FakeEffects::active();
        effects.preparations = vec![
            prepared("a", "fingerprint-a", "image-a"),
            prepared("b", "fingerprint-b", "image-b"),
        ];
        effects.classifications = Ok(vec![OpenaiCameraClassification {
            camera_id: "a".to_owned(),
            result: result("a", OpenaiCameraOccupancy::Full),
        }]);

        assert_eq!(
            process_openai_camera_batch(
                &mut state,
                &definitions,
                &mut visited,
                BASE,
                DEADLINE,
                "model:prompt",
                &mut effects,
            ),
            Ok(OpenaiCameraBatchOutcome::Submission(
                OpenaiCameraSubmissionOutcome::InvalidResponse { submitted: 2 }
            ))
        );
        assert_eq!(effects.saves.len(), 2);
        assert!(state.cameras["a"].result.is_none());
        assert!(state.cameras["b"].result.is_none());
        assert!(state.cameras["a"].lanes.is_empty());
        assert!(state.cameras["b"].lanes.is_empty());
        assert_eq!(
            state.cameras["a"].error,
            Some(OpenaiCameraObservationError::ClassificationFailed)
        );
        assert_eq!(
            effects
                .calls
                .iter()
                .filter(|call| matches!(call, Call::Classify(_)))
                .count(),
            1
        );
    }

    /// Persist preparation state when the round expires before attempt custody.
    #[test]
    fn expiry_after_preparation_saves_without_provider_or_attempt_marker() {
        let mut state = OpenaiCameraRoundState::default();
        let definitions = [definition("a")];
        let mut visited = HashSet::new();
        let mut effects = FakeEffects::active();
        effects.clocks = VecDeque::from(vec![BASE, DEADLINE]);
        effects.preparations = vec![prepared("a", "fingerprint-a", "image-a")];

        assert_eq!(
            process_openai_camera_batch(
                &mut state,
                &definitions,
                &mut visited,
                BASE,
                DEADLINE,
                "model:prompt",
                &mut effects,
            ),
            Ok(OpenaiCameraBatchOutcome::Submission(
                OpenaiCameraSubmissionOutcome::ExpiredBeforeAttempt
            ))
        );
        assert_eq!(
            effects.calls,
            vec![Call::Prepare(vec!["a".to_owned()]), Call::Save]
        );
        assert_eq!(state.cameras["a"].last_submitted_slot_ms, None);
        assert_eq!(
            state.cameras["a"].error,
            Some(OpenaiCameraObservationError::ClassificationPending)
        );
    }

    /// Reject an impossible unordered preparation adapter before state publication.
    #[test]
    fn invalid_preparation_order_fails_closed_after_visited_reservation() {
        let mut state = OpenaiCameraRoundState::default();
        let definitions = [definition("a"), definition("b")];
        let mut visited = HashSet::new();
        let mut effects = FakeEffects::active();
        effects.preparations = vec![
            prepared("b", "fingerprint-b", "image-b"),
            prepared("a", "fingerprint-a", "image-a"),
        ];

        assert_eq!(
            process_openai_camera_batch(
                &mut state,
                &definitions,
                &mut visited,
                BASE,
                DEADLINE,
                "model:prompt",
                &mut effects,
            ),
            Err(OpenaiCameraBatchError::InvalidPreparationOrder)
        );
        assert_eq!(
            effects.calls,
            vec![Call::Prepare(vec!["a".to_owned(), "b".to_owned()])]
        );
        assert!(state.cameras.is_empty());
        assert_eq!(visited, HashSet::from(["a".to_owned(), "b".to_owned()]));
    }
}
