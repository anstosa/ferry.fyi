//! Complete admitted OpenAI camera round composition.

use std::collections::HashSet;

use super::openai_camera_batch::{
    OpenaiCameraBatchDefinition, OpenaiCameraBatchEffects, OpenaiCameraBatchError,
    process_openai_camera_batch,
};
use super::openai_camera_lane::{OpenaiCameraLaneImageResult, OpenaiCameraPhysicalLane};
use super::openai_camera_round::{
    OpenaiCameraRoundDeparture, OpenaiCameraRoundEffects, OpenaiCameraRoundPlanError,
    OpenaiCameraRoundState, RunningOpenaiCameraRound, finish_openai_camera_round,
    openai_camera_round_is_current, plan_openai_camera_rounds_with_mode, start_diagnostic_round,
};
use super::openai_camera_tail::{
    OpenaiCameraTailEffects, OpenaiCameraTailFinalizeError, OpenaiCameraTailPlanError,
    OpenaiCameraTailSearchError, build_openai_camera_tail_plan, finalize_openai_camera_terminal,
    search_openai_camera_tail,
};

/// Carry planner identity plus exact physical-lane publication metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraRunDefinition {
    pub camera_id: String,
    pub marker_id: String,
    pub order: i64,
    pub physical_lanes: Vec<OpenaiCameraPhysicalLane>,
    pub reviewed: bool,
    pub terminal_id: String,
}

impl OpenaiCameraRunDefinition {
    /// Project one complete definition into the round planner's owned fields.
    fn round_definition(&self) -> super::openai_camera_round::OpenaiCameraRoundDefinition {
        super::openai_camera_round::OpenaiCameraRoundDefinition {
            camera_id: self.camera_id.clone(),
            marker_id: self.marker_id.clone(),
            order: self.order,
            reviewed: self.reviewed,
            terminal_id: self.terminal_id.clone(),
        }
    }

    /// Project one complete definition into the grouped preparation lane seam.
    fn batch_definition(&self) -> OpenaiCameraBatchDefinition {
        OpenaiCameraBatchDefinition {
            camera_id: self.camera_id.clone(),
            physical_lanes: self.physical_lanes.clone(),
        }
    }
}

/// Preserve the exact failing orchestration boundary without retrying it.
#[derive(Debug, Eq, PartialEq)]
pub enum OpenaiCameraRunError<E> {
    Plan(OpenaiCameraRoundPlanError),
    TailPlan(OpenaiCameraTailPlanError),
    InitialBatch(OpenaiCameraBatchError<E>),
    TailSearch(OpenaiCameraTailSearchError<OpenaiCameraBatchError<E>>),
    Finalize(OpenaiCameraTailFinalizeError),
    FinalSave(E),
}

/// Adapt one-camera tail prompts to the grouped batch engine and shared fence.
struct OpenaiCameraRunTailEffects<'a, E> {
    deadline_ms: i64,
    definitions: &'a [OpenaiCameraRunDefinition],
    effects: &'a mut E,
    inference_key: &'a str,
    slot_ms: i64,
}

impl<E> OpenaiCameraTailEffects<OpenaiCameraLaneImageResult> for OpenaiCameraRunTailEffects<'_, E>
where
    E: OpenaiCameraBatchEffects,
{
    type Error = OpenaiCameraBatchError<E::Error>;

    /// Delegate evidence clocks to the one admitted round effect owner.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        OpenaiCameraRoundEffects::now_epoch_milliseconds(self.effects)
    }

    /// Reuse abort, exclusive deadline, and claimed-slot ownership checks.
    fn is_current(&mut self) -> bool {
        openai_camera_round_is_current(self.slot_ms, self.deadline_ms, self.effects)
    }

    /// Exclude durable same-slot attempts before local visited custody.
    fn camera_eligible(
        &mut self,
        state: &OpenaiCameraRoundState<OpenaiCameraLaneImageResult>,
        camera_id: &str,
    ) -> bool {
        self.effects.diagnostic()
            || state
                .cameras
                .get(camera_id)
                .and_then(|observation| observation.last_submitted_slot_ms)
                != Some(self.slot_ms)
    }

    /// Run one follow-up camera through the same preparation and submission path.
    fn process_one(
        &mut self,
        state: &mut OpenaiCameraRoundState<OpenaiCameraLaneImageResult>,
        definition: &super::openai_camera_round::OpenaiCameraRoundDefinition,
    ) -> Result<(), Self::Error> {
        let definition = self
            .definitions
            .iter()
            .find(|candidate| candidate.camera_id == definition.camera_id)
            .expect("planned camera retains its complete run definition")
            .batch_definition();
        let mut batch_visited = HashSet::new();
        process_openai_camera_batch(
            state,
            &[definition],
            &mut batch_visited,
            self.slot_ms,
            self.deadline_ms,
            self.inference_key,
            self.effects,
        )?;
        Ok(())
    }
}

/// Run one previously admitted camera round through grouped then serial work.
pub fn run_openai_camera_round<E>(
    running: &mut RunningOpenaiCameraRound<OpenaiCameraLaneImageResult>,
    definitions: &[OpenaiCameraRunDefinition],
    departures: &[OpenaiCameraRoundDeparture],
    inference_key: &str,
    effects: &mut E,
) -> Result<(), OpenaiCameraRunError<E::Error>>
where
    E: OpenaiCameraBatchEffects,
{
    let slot_ms = running.slot_ms();
    let deadline_ms = running.deadline_ms();
    let round_definitions = definitions
        .iter()
        .map(OpenaiCameraRunDefinition::round_definition)
        .collect::<Vec<_>>();
    let plans = plan_openai_camera_rounds_with_mode(
        running.state(),
        &round_definitions,
        departures,
        inference_key,
        slot_ms,
        effects.diagnostic(),
    )
    .map_err(OpenaiCameraRunError::Plan)?;
    let mut tail_plans = Vec::with_capacity(plans.len());
    // snapshot every terminal signature before any initial batch mutation
    for plan in &plans {
        tail_plans.push(
            build_openai_camera_tail_plan(
                running.state(),
                &plan.terminal_id,
                plan.definitions.clone(),
                plan.full,
                &plan.anchor_camera_id,
            )
            .map_err(OpenaiCameraRunError::TailPlan)?,
        );
    }
    let mut initial_definitions = Vec::new();
    // flatten every full scan or retained anchor into one initial grouped prompt
    for plan in &plans {
        let candidates = if plan.full {
            plan.definitions.iter().collect::<Vec<_>>()
        } else {
            vec![
                plan.definitions
                    .iter()
                    .find(|definition| definition.camera_id == plan.anchor_camera_id)
                    .expect("planned anchor belongs to its terminal"),
            ]
        };
        // restore physical-lane metadata without changing planner order
        for candidate in candidates {
            initial_definitions.push(
                definitions
                    .iter()
                    .find(|definition| definition.camera_id == candidate.camera_id)
                    .expect("planned camera retains its complete run definition")
                    .batch_definition(),
            );
        }
    }
    let mut visited = HashSet::new();
    process_openai_camera_batch(
        running.state_mut(),
        &initial_definitions,
        &mut visited,
        slot_ms,
        deadline_ms,
        inference_key,
        effects,
    )
    .map_err(OpenaiCameraRunError::InitialBatch)?;
    let mut tail_effects = OpenaiCameraRunTailEffects {
        deadline_ms,
        definitions,
        effects,
        inference_key,
        slot_ms,
    };
    // complete each terminal's search and finalization serially in plan order
    for plan in &tail_plans {
        search_openai_camera_tail(running.state_mut(), plan, &mut visited, &mut tail_effects)
            .map_err(OpenaiCameraRunError::TailSearch)?;
        finalize_openai_camera_terminal(
            running.state_mut(),
            plan,
            slot_ms,
            &visited,
            &mut tail_effects,
        )
        .map_err(OpenaiCameraRunError::Finalize)?;
    }
    finish_openai_camera_round(running.state_mut(), tail_effects.effects)
        .map_err(OpenaiCameraRunError::FinalSave)
}

/// Execute a retained immediate run with a real deadline and no scheduled slot claim.
pub fn run_openai_camera_diagnostic<E>(
    state: OpenaiCameraRoundState<OpenaiCameraLaneImageResult>,
    definitions: &[OpenaiCameraRunDefinition],
    departures: &[OpenaiCameraRoundDeparture],
    inference_key: &str,
    effects: &mut E,
) -> Result<(), OpenaiCameraRunError<E::Error>>
where
    E: OpenaiCameraBatchEffects,
{
    // the diagnostic owner must attest independent cancellation and persistence
    assert!(effects.diagnostic());
    let mut running = start_diagnostic_round(state, effects.now_epoch_milliseconds()).ok_or(
        OpenaiCameraRunError::Plan(OpenaiCameraRoundPlanError::TimestampOverflow),
    )?;
    effects
        .save_state(running.state())
        .map_err(OpenaiCameraRunError::FinalSave)?;
    run_openai_camera_round(
        &mut running,
        definitions,
        departures,
        inference_key,
        effects,
    )
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::super::openai_camera_batch::{
        OpenaiCameraOrderedPreparation, OpenaiCameraPreparationCompletion,
    };
    use super::super::openai_camera_frame::OpenaiCameraPreparedFrame;
    use super::super::openai_camera_lane::{OpenaiCameraOccupancy, OpenaiCameraSectionResult};
    use super::super::openai_camera_round::{
        OpenaiCameraClassification, OpenaiCameraCoverage, OpenaiCameraFreshness,
        OpenaiCameraLocalRoundState, OpenaiCameraRoundObservation, OpenaiCameraRoundTerminalState,
        OpenaiCameraScheduledRoundStart, OpenaiCameraSubmissionError,
        start_openai_camera_scheduled_round,
    };
    use super::*;

    const ROUND_SOURCE: &str = include_str!("../../../server/lib/openaiCameraRoundEngine.ts");
    const BASE: i64 = 1_798_192_800_000;

    /// Record only ordered external boundaries and camera identities.
    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Classify(Vec<String>),
        Prepare(Vec<String>),
        Save,
    }

    /// Keep admission, preparation, provider, clock, and storage effects inert.
    struct FakeEffects {
        aborted: bool,
        calls: Vec<Call>,
        clocks: VecDeque<i64>,
        fail_save_at: Option<usize>,
        queued: HashSet<String>,
        saves: Vec<OpenaiCameraRoundState<OpenaiCameraLaneImageResult>>,
        state_to_claim: Option<OpenaiCameraRoundState<OpenaiCameraLaneImageResult>>,
    }

    impl FakeEffects {
        /// Construct one active admitted state and deterministic clock stream.
        fn with_state(state: OpenaiCameraRoundState<OpenaiCameraLaneImageResult>) -> Self {
            Self {
                aborted: false,
                calls: vec![],
                clocks: VecDeque::from(vec![BASE; 128]),
                fail_save_at: None,
                queued: HashSet::new(),
                saves: vec![],
                state_to_claim: Some(state),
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

        /// Return one preconfigured durable claim exactly once.
        fn begin_round(
            &mut self,
            _slot_ms: i64,
        ) -> Result<Option<OpenaiCameraRoundState<Self::Result>>, Self::Error> {
            Ok(self.state_to_claim.take())
        }

        /// Expose cancellation without any ambient runtime.
        fn is_aborted(&self) -> bool {
            self.aborted
        }

        /// Snapshot each save or fail at one configured boundary.
        fn save_state(
            &mut self,
            state: &OpenaiCameraRoundState<Self::Result>,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::Save);
            let save_index = self.saves.len();
            // fail only the configured save without publishing its snapshot
            if self.fail_save_at == Some(save_index) {
                return Err("store unavailable");
            }
            self.saves.push(state.clone());
            Ok(())
        }

        /// Classify one grouped prompt from its ordered opaque camera identities.
        fn classify(
            &mut self,
            images: &[Self::Image],
        ) -> Result<Vec<OpenaiCameraClassification<Self::Result>>, Self::Error> {
            self.calls.push(Call::Classify(images.to_vec()));
            Ok(images
                .iter()
                .map(|camera_id| OpenaiCameraClassification {
                    camera_id: camera_id.clone(),
                    result: image_result(camera_id, self.queued.contains(camera_id)),
                })
                .collect())
        }
    }

    impl OpenaiCameraBatchEffects for FakeEffects {
        /// Return one same-order completion per concurrently supplied definition.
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
            definitions
                .iter()
                .map(|definition| OpenaiCameraOrderedPreparation {
                    camera_id: definition.camera_id.clone(),
                    completion: OpenaiCameraPreparationCompletion::Prepared {
                        checked_at_ms: BASE,
                        frame: OpenaiCameraPreparedFrame {
                            fingerprint: format!("new-{}", definition.camera_id),
                            frame_token: format!("token-{}", definition.camera_id),
                            frame_updated_at_ms: Some(BASE),
                            image: definition.camera_id.clone(),
                        },
                    },
                })
                .collect()
        }
    }

    /// Construct one reviewed camera with one matching physical section.
    fn definition(camera_id: &str, terminal_id: &str, order: i64) -> OpenaiCameraRunDefinition {
        OpenaiCameraRunDefinition {
            camera_id: camera_id.to_owned(),
            marker_id: camera_id.to_owned(),
            order,
            physical_lanes: vec![OpenaiCameraPhysicalLane {
                lane_id: format!("physical-{camera_id}"),
                section_ids: vec![format!("section-{camera_id}")],
            }],
            reviewed: true,
            terminal_id: terminal_id.to_owned(),
        }
    }

    /// Construct one active vehicle departure for a terminal.
    fn departure(terminal_id: &str) -> OpenaiCameraRoundDeparture {
        OpenaiCameraRoundDeparture {
            allows_vehicles: true,
            is_cancelled: false,
            predicted_departure_at_ms: Some(BASE + 30 * 60_000),
            terminal_id: terminal_id.to_owned(),
        }
    }

    /// Construct one validated raw result with stopped or empty evidence.
    fn image_result(camera_id: &str, queued: bool) -> OpenaiCameraLaneImageResult {
        OpenaiCameraLaneImageResult {
            camera_id: camera_id.to_owned(),
            lanes: vec![OpenaiCameraSectionResult {
                camera_id: camera_id.to_owned(),
                lane_id: format!("section-{camera_id}"),
                occupancy_state: Some(if queued {
                    OpenaiCameraOccupancy::Low
                } else {
                    OpenaiCameraOccupancy::Empty
                }),
                passing: Some(false),
                skipped_due_to_visibility: false,
            }],
            visibility_problems: false,
        }
    }

    /// Construct one fresh prior observation under the current inference key.
    fn observation(
        camera_id: &str,
        queued: bool,
    ) -> OpenaiCameraRoundObservation<OpenaiCameraLaneImageResult> {
        OpenaiCameraRoundObservation {
            checked_at_ms: BASE - 1,
            error: None,
            fingerprint: Some(format!("old-{camera_id}")),
            frame_unchanged_since_ms: BASE - 1,
            frame_updated_at_ms: Some(BASE - 1),
            frame_token: format!("old-token-{camera_id}"),
            freshness: OpenaiCameraFreshness::Fresh,
            inference_key: Some("model:prompt".to_owned()),
            inferred_at_ms: Some(BASE - 1),
            last_submitted_slot_ms: Some(BASE - 300_000),
            lanes: vec![],
            result: Some(image_result(camera_id, queued)),
            reused: false,
        }
    }

    /// Claim one running round through the tested admission gate.
    fn admitted(
        effects: &mut FakeEffects,
        local: &mut OpenaiCameraLocalRoundState,
    ) -> RunningOpenaiCameraRound<OpenaiCameraLaneImageResult> {
        match start_openai_camera_scheduled_round(local, effects).unwrap() {
            OpenaiCameraScheduledRoundStart::Running(running) => running,
            _ => panic!("fixture must receive one admitted running round"),
        }
    }

    /// Bind the complete composition order to the current run method.
    #[test]
    fn source_contract_matches_grouped_search_finalize_and_completion_order() {
        assert!(
            ROUND_SOURCE.contains(
                "plans.flatMap((plan) => (plan.full ? plan.definitions : [plan.anchor]))"
            )
        );
        assert!(ROUND_SOURCE.contains("for (const plan of plans)"));
        assert!(ROUND_SOURCE.contains("await this.searchTerminal(round, plan)"));
        assert!(ROUND_SOURCE.contains("this.finalizeTerminal(round, plan)"));
        assert!(ROUND_SOURCE.contains("Object.assign(state, { lastCompletedAt: this.now() })"));
    }

    /// Group all cold full scans once before ordered terminal finalization.
    #[test]
    fn cold_round_uses_one_initial_prompt_then_finalizes_every_terminal() {
        let definitions = [
            definition("a", "terminal-one", 1),
            definition("b", "terminal-one", 2),
            definition("c", "terminal-two", 1),
        ];
        let mut effects = FakeEffects::with_state(OpenaiCameraRoundState::default());
        let mut local = OpenaiCameraLocalRoundState::idle();
        let mut running = admitted(&mut effects, &mut local);

        assert_eq!(
            run_openai_camera_round(
                &mut running,
                &definitions,
                &[departure("terminal-one"), departure("terminal-two")],
                "model:prompt",
                &mut effects,
            ),
            Ok(())
        );
        assert_eq!(
            effects
                .calls
                .iter()
                .filter(|call| matches!(call, Call::Prepare(_)))
                .collect::<Vec<_>>(),
            vec![&Call::Prepare(vec![
                "a".to_owned(),
                "b".to_owned(),
                "c".to_owned(),
            ])]
        );
        assert_eq!(
            effects
                .calls
                .iter()
                .filter(|call| matches!(call, Call::Classify(_)))
                .collect::<Vec<_>>(),
            vec![&Call::Classify(vec![
                "a".to_owned(),
                "b".to_owned(),
                "c".to_owned(),
            ])]
        );
        assert_eq!(
            running.state().terminals["terminal-one"].coverage,
            OpenaiCameraCoverage::Full
        );
        assert_eq!(
            running.state().terminals["terminal-two"].coverage,
            OpenaiCameraCoverage::Full
        );
        assert_eq!(running.state().last_completed_at_ms, Some(BASE));
        assert_eq!(
            effects.saves.last().unwrap().last_completed_at_ms,
            Some(BASE)
        );
        let state = running.release(&mut local);
        assert_eq!(state.cameras.len(), 3);
    }

    /// Run one retained anchor first and one-camera outward search afterward.
    #[test]
    fn adaptive_round_uses_initial_anchor_then_serial_one_camera_search() {
        let definitions = [
            definition("a", "terminal", 1),
            definition("b", "terminal", 2),
            definition("c", "terminal", 3),
        ];
        let mut state = OpenaiCameraRoundState::default();
        // retain prior evidence for exact non-full tail admission
        for camera_id in ["a", "b", "c"] {
            state.cameras.insert(
                camera_id.to_owned(),
                observation(camera_id, camera_id != "c"),
            );
        }
        state.terminals.insert(
            "terminal".to_owned(),
            OpenaiCameraRoundTerminalState {
                coverage: OpenaiCameraCoverage::TailSearch,
                covered_camera_ids: vec!["b".to_owned()],
                errors: vec![],
                last_checked_at_ms: BASE - 300_000,
                last_full_scan_at_ms: Some(BASE - 300_000),
                next_check_at_ms: BASE,
                stable_rounds: 0,
                tail_camera_id: Some("b".to_owned()),
                uncertain: false,
            },
        );
        let mut effects = FakeEffects::with_state(state);
        effects.queued.insert("b".to_owned());
        let mut local = OpenaiCameraLocalRoundState::idle();
        let mut running = admitted(&mut effects, &mut local);

        assert_eq!(
            run_openai_camera_round(
                &mut running,
                &definitions,
                &[departure("terminal")],
                "model:prompt",
                &mut effects,
            ),
            Ok(())
        );
        assert_eq!(
            effects
                .calls
                .iter()
                .filter_map(|call| match call {
                    Call::Prepare(camera_ids) => Some(camera_ids.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            vec![vec!["b".to_owned()], vec!["c".to_owned()]]
        );
        assert_eq!(
            effects
                .calls
                .iter()
                .filter_map(|call| match call {
                    Call::Classify(camera_ids) => Some(camera_ids.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            vec![vec!["b".to_owned()], vec!["c".to_owned()]]
        );
        assert_eq!(
            running.state().terminals["terminal"].coverage,
            OpenaiCameraCoverage::TailSearch
        );
        assert_eq!(
            running.state().terminals["terminal"].covered_camera_ids,
            vec!["b".to_owned(), "c".to_owned()]
        );
        assert_eq!(
            running.state().terminals["terminal"].tail_camera_id,
            Some("b".to_owned())
        );
    }

    /// Finalize cancelled plans without starting preparation or provider work.
    #[test]
    fn cancellation_before_initial_batch_still_finalizes_and_saves_completion() {
        let definitions = [definition("a", "terminal", 1)];
        let mut effects = FakeEffects::with_state(OpenaiCameraRoundState::default());
        let mut local = OpenaiCameraLocalRoundState::idle();
        let mut running = admitted(&mut effects, &mut local);
        effects.aborted = true;

        assert_eq!(
            run_openai_camera_round(
                &mut running,
                &definitions,
                &[departure("terminal")],
                "model:prompt",
                &mut effects,
            ),
            Ok(())
        );
        assert_eq!(effects.calls, vec![Call::Save]);
        assert_eq!(
            running.state().terminals["terminal"].covered_camera_ids,
            Vec::<String>::new()
        );
        assert!(running.state().terminals["terminal"].uncertain);
        assert_eq!(running.state().last_completed_at_ms, Some(BASE));
    }

    /// Stop at the initial attempt save failure before provider, tail, or completion.
    #[test]
    fn initial_store_failure_stops_the_entire_round_without_retry() {
        let definitions = [definition("a", "terminal", 1)];
        let mut effects = FakeEffects::with_state(OpenaiCameraRoundState::default());
        effects.fail_save_at = Some(0);
        let mut local = OpenaiCameraLocalRoundState::idle();
        let mut running = admitted(&mut effects, &mut local);

        assert_eq!(
            run_openai_camera_round(
                &mut running,
                &definitions,
                &[departure("terminal")],
                "model:prompt",
                &mut effects,
            ),
            Err(OpenaiCameraRunError::InitialBatch(
                OpenaiCameraBatchError::Submission(OpenaiCameraSubmissionError::PersistAttempt(
                    "store unavailable"
                ))
            ))
        );
        assert_eq!(
            effects.calls,
            vec![Call::Prepare(vec!["a".to_owned()]), Call::Save]
        );
        assert_eq!(running.state().last_completed_at_ms, None);
    }
}
