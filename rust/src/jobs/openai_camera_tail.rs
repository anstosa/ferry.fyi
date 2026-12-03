//! Serial OpenAI camera tail search and adaptive terminal finalization.

use std::collections::HashSet;

use super::openai_camera_refresh::OPENAI_CAMERA_SLOT_MS;
use super::openai_camera_round::{
    OPENAI_CAMERA_VALIDATION_MS, OpenaiCameraCoverage, OpenaiCameraFreshness,
    OpenaiCameraObservationError, OpenaiCameraRoundDefinition, OpenaiCameraRoundState,
    OpenaiCameraRoundTerminalState,
};

/// Preserve positive, negative, and unusable queue-boundary evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraQueueEvidence {
    Queued,
    Clear,
    Unknown,
}

/// Adapt the existing lane-result evidence and stable JSON identity without images.
pub trait OpenaiCameraTailResult {
    /// Return stopped-queue evidence after visibility handling.
    fn queue_evidence(&self) -> OpenaiCameraQueueEvidence;

    /// Return an exact stable signature for source-equivalent equality checks.
    fn stable_signature(&self) -> String;
}

/// Capture only observation fields included by `terminalSignature`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraTerminalSignatureEntry {
    pub camera_id: String,
    pub error: Option<OpenaiCameraObservationError>,
    pub result_signature: Option<String>,
    pub stale: bool,
}

/// Carry one terminal's plan and its pre-round stable signature.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraTailPlan {
    pub anchor_camera_id: String,
    pub definitions: Vec<OpenaiCameraRoundDefinition>,
    pub full: bool,
    pub previous_signature: Vec<OpenaiCameraTerminalSignatureEntry>,
    pub terminal_id: String,
}

/// Reject a caller-supplied plan that cannot come from the reviewed planner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OpenaiCameraTailPlanError {
    MissingAnchor(String),
}

/// Build one tail plan while snapshotting derived evidence before round mutation.
pub fn build_openai_camera_tail_plan<R: OpenaiCameraTailResult>(
    state: &OpenaiCameraRoundState<R>,
    terminal_id: &str,
    definitions: Vec<OpenaiCameraRoundDefinition>,
    full: bool,
    anchor_camera_id: &str,
) -> Result<OpenaiCameraTailPlan, OpenaiCameraTailPlanError> {
    // a tail plan must anchor inside its reviewed terminal definition set
    if !definitions
        .iter()
        .any(|definition| definition.camera_id == anchor_camera_id)
    {
        return Err(OpenaiCameraTailPlanError::MissingAnchor(
            anchor_camera_id.to_owned(),
        ));
    }
    let previous_signature = openai_camera_terminal_signature(state, &definitions);
    Ok(OpenaiCameraTailPlan {
        anchor_camera_id: anchor_camera_id.to_owned(),
        definitions,
        full,
        previous_signature,
        terminal_id: terminal_id.to_owned(),
    })
}

/// Derive source-equivalent stable terminal signature entries in camera order.
pub fn openai_camera_terminal_signature<R: OpenaiCameraTailResult>(
    state: &OpenaiCameraRoundState<R>,
    definitions: &[OpenaiCameraRoundDefinition],
) -> Vec<OpenaiCameraTerminalSignatureEntry> {
    definitions
        .iter()
        .map(|definition| {
            let observation = state.cameras.get(&definition.camera_id);
            OpenaiCameraTerminalSignatureEntry {
                camera_id: definition.camera_id.clone(),
                error: observation.and_then(|observation| observation.error),
                result_signature: observation
                    .and_then(|observation| observation.result.as_ref())
                    .map(OpenaiCameraTailResult::stable_signature),
                stale: observation.is_some_and(|observation| {
                    observation.freshness == OpenaiCameraFreshness::Stale
                }),
            }
        })
        .collect()
}

/// Keep clock, active-fence, and one-camera prompt effects inert.
pub trait OpenaiCameraTailEffects<R> {
    type Error;

    /// Read the evidence clock at each source-owned observation check.
    fn now_epoch_milliseconds(&mut self) -> i64;

    /// Recheck abort, deadline, and claimed-slot ownership.
    fn is_current(&mut self) -> bool;

    /// Admit one camera before local visited custody.
    fn camera_eligible(&mut self, _state: &OpenaiCameraRoundState<R>, _camera_id: &str) -> bool {
        true
    }

    /// Run exactly one camera through preprocessing, custody, provider, and save seams.
    fn process_one(
        &mut self,
        state: &mut OpenaiCameraRoundState<R>,
        definition: &OpenaiCameraRoundDefinition,
    ) -> Result<(), Self::Error>;
}

/// Report why serial search stopped without exposing provider data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraTailSearchOutcome {
    Completed,
    SkippedFull,
    SkippedInactive,
}

/// Preserve provider/store failure without retrying or skipping its visited identity.
#[derive(Debug, Eq, PartialEq)]
pub struct OpenaiCameraTailSearchError<E> {
    pub camera_id: String,
    pub source: E,
}

/// Search physical markers serially from the retained anchor.
pub fn search_openai_camera_tail<R, E>(
    state: &mut OpenaiCameraRoundState<R>,
    plan: &OpenaiCameraTailPlan,
    visited: &mut HashSet<String>,
    effects: &mut E,
) -> Result<OpenaiCameraTailSearchOutcome, OpenaiCameraTailSearchError<E::Error>>
where
    R: OpenaiCameraTailResult,
    E: OpenaiCameraTailEffects<R>,
{
    // full scans already covered every reviewed definition
    if plan.full {
        return Ok(OpenaiCameraTailSearchOutcome::SkippedFull);
    }
    // an expired round starts no follow-up prompt
    if !effects.is_current() {
        return Ok(OpenaiCameraTailSearchOutcome::SkippedInactive);
    }
    let markers = unique_marker_ids(&plan.definitions);
    let anchor = plan
        .definitions
        .iter()
        .find(|definition| definition.camera_id == plan.anchor_camera_id)
        .expect("validated tail plan retains its anchor");
    let anchor_cameras = plan
        .definitions
        .iter()
        .filter(|definition| definition.marker_id == anchor.marker_id)
        .collect::<Vec<_>>();
    // resolve every paired anchor view before selecting a search direction
    for definition in &anchor_cameras {
        process_one_if_unvisited(state, definition, visited, effects)?;
    }
    let anchor_evidence = openai_camera_marker_evidence(state, &anchor_cameras, effects);
    // unknown anchor visibility forces complete serial coverage
    if anchor_evidence == OpenaiCameraQueueEvidence::Unknown {
        for definition in &plan.definitions {
            process_one_if_unvisited(state, definition, visited, effects)?;
        }
        return Ok(OpenaiCameraTailSearchOutcome::Completed);
    }
    // clear anchors search inward while queued anchors search outward
    let direction: isize = if anchor_evidence == OpenaiCameraQueueEvidence::Clear {
        -1
    } else {
        1
    };
    let anchor_marker_index = markers
        .iter()
        .position(|marker_id| marker_id == &anchor.marker_id)
        .expect("anchor marker belongs to the plan");
    let mut cursor = anchor_marker_index as isize + direction;
    // stop at the configured bounds, active fence, or first reliable boundary
    while cursor >= 0 && (cursor as usize) < markers.len() && effects.is_current() {
        let marker_id = &markers[cursor as usize];
        let cameras = plan
            .definitions
            .iter()
            .filter(|definition| &definition.marker_id == marker_id)
            .collect::<Vec<_>>();
        // paired views still use one serial prompt per camera
        for definition in &cameras {
            process_one_if_unvisited(state, definition, visited, effects)?;
        }
        let evidence = openai_camera_marker_evidence(state, &cameras, effects);
        let reached_boundary = (direction == 1 && evidence == OpenaiCameraQueueEvidence::Clear)
            || (direction == -1 && evidence == OpenaiCameraQueueEvidence::Queued);
        // only confirmed evidence establishes the new line end
        if reached_boundary {
            break;
        }
        cursor += direction;
    }
    Ok(OpenaiCameraTailSearchOutcome::Completed)
}

/// Process a newly visited camera only while the round fence remains current.
fn process_one_if_unvisited<R, E>(
    state: &mut OpenaiCameraRoundState<R>,
    definition: &OpenaiCameraRoundDefinition,
    visited: &mut HashSet<String>,
    effects: &mut E,
) -> Result<(), OpenaiCameraTailSearchError<E::Error>>
where
    E: OpenaiCameraTailEffects<R>,
{
    // local visited custody suppresses repeated paired/full/anchor work
    if visited.contains(&definition.camera_id)
        || !effects.is_current()
        || !effects.camera_eligible(state, &definition.camera_id)
    {
        return Ok(());
    }
    visited.insert(definition.camera_id.clone());
    effects
        .process_one(state, definition)
        .map_err(|source| OpenaiCameraTailSearchError {
            camera_id: definition.camera_id.clone(),
            source,
        })
}

/// Preserve first marker appearance while coalescing paired views.
fn unique_marker_ids(definitions: &[OpenaiCameraRoundDefinition]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut markers = vec![];
    // insertion order is physical terminal distance order from the planner
    for definition in definitions {
        if seen.insert(definition.marker_id.as_str()) {
            markers.push(definition.marker_id.clone());
        }
    }
    markers
}

/// Combine paired views with queued strength over unknown and clear.
pub fn openai_camera_marker_evidence<R, E>(
    state: &OpenaiCameraRoundState<R>,
    definitions: &[&OpenaiCameraRoundDefinition],
    effects: &mut E,
) -> OpenaiCameraQueueEvidence
where
    R: OpenaiCameraTailResult,
    E: OpenaiCameraTailEffects<R>,
{
    let evidence = definitions
        .iter()
        .map(|definition| openai_camera_observation_evidence(state, &definition.camera_id, effects))
        .collect::<Vec<_>>();
    // any reliable stopped queue dominates other paired views
    if evidence.contains(&OpenaiCameraQueueEvidence::Queued) {
        return OpenaiCameraQueueEvidence::Queued;
    }
    // every paired view must be reliable before a clear boundary is safe
    if evidence.contains(&OpenaiCameraQueueEvidence::Unknown) {
        return OpenaiCameraQueueEvidence::Unknown;
    }
    OpenaiCameraQueueEvidence::Clear
}

/// Reject failed, stale, unknown, and elapsed observations as reliable evidence.
pub fn openai_camera_observation_evidence<R, E>(
    state: &OpenaiCameraRoundState<R>,
    camera_id: &str,
    effects: &mut E,
) -> OpenaiCameraQueueEvidence
where
    R: OpenaiCameraTailResult,
    E: OpenaiCameraTailEffects<R>,
{
    let Some(observation) = state.cameras.get(camera_id) else {
        return OpenaiCameraQueueEvidence::Unknown;
    };
    // failed and nonfresh observations reject without consulting elapsed time
    if observation.error.is_some() || observation.freshness != OpenaiCameraFreshness::Fresh {
        return OpenaiCameraQueueEvidence::Unknown;
    }
    let elapsed_ms =
        i128::from(effects.now_epoch_milliseconds()) - i128::from(observation.checked_at_ms);
    // the fifteen-minute age boundary remains reliable until strictly exceeded
    if elapsed_ms > i128::from(OPENAI_CAMERA_VALIDATION_MS) {
        return OpenaiCameraQueueEvidence::Unknown;
    }
    observation
        .result
        .as_ref()
        .map_or(OpenaiCameraQueueEvidence::Unknown, |result| {
            result.queue_evidence()
        })
}

/// Reject arithmetic states that cannot project the source's adaptive schedule.
#[derive(Debug, Eq, PartialEq)]
pub enum OpenaiCameraTailFinalizeError {
    StableRoundsOverflow,
    TimestampOverflow,
}

/// Derive terminal coverage, tail, uncertainty, and bounded adaptive backoff.
pub fn finalize_openai_camera_terminal<R, E>(
    state: &mut OpenaiCameraRoundState<R>,
    plan: &OpenaiCameraTailPlan,
    slot_ms: i64,
    visited: &HashSet<String>,
    effects: &mut E,
) -> Result<OpenaiCameraRoundTerminalState, OpenaiCameraTailFinalizeError>
where
    R: OpenaiCameraTailResult,
    E: OpenaiCameraTailEffects<R>,
{
    let covered = plan
        .definitions
        .iter()
        .filter(|definition| visited.contains(&definition.camera_id))
        .collect::<Vec<_>>();
    let unknown = covered.is_empty()
        || covered.iter().any(|definition| {
            openai_camera_observation_evidence(state, &definition.camera_id, effects)
                == OpenaiCameraQueueEvidence::Unknown
        });
    let queued = covered
        .iter()
        .filter(|definition| {
            openai_camera_observation_evidence(state, &definition.camera_id, effects)
                == OpenaiCameraQueueEvidence::Queued
        })
        .collect::<Vec<_>>();
    let tail_camera_id = queued.last().map(|definition| definition.camera_id.clone());
    let previous = state.terminals.get(&plan.terminal_id).cloned();
    let previous_tail = previous
        .as_ref()
        .and_then(|terminal| terminal.tail_camera_id.as_deref())
        .and_then(|tail_camera_id| {
            plan.definitions
                .iter()
                .find(|definition| definition.camera_id == tail_camera_id)
        })
        .map(|definition| definition.camera_id.clone());
    let stable = !unknown
        && previous.is_some()
        && plan.previous_signature == openai_camera_terminal_signature(state, &plan.definitions);
    // stable derived evidence increments only after a reliable matching round
    let stable_rounds = if stable {
        previous
            .as_ref()
            .expect("stable terminal has previous state")
            .stable_rounds
            .checked_add(1)
            .ok_or(OpenaiCameraTailFinalizeError::StableRoundsOverflow)?
    } else {
        0
    };
    // uncertainty retries next slot while stable evidence backs off to fifteen minutes
    let interval_ms = if unknown {
        OPENAI_CAMERA_SLOT_MS
    } else {
        let adaptive_ms = stable_rounds
            .checked_add(1)
            .and_then(|rounds| rounds.checked_mul(OPENAI_CAMERA_SLOT_MS as u64))
            .ok_or(OpenaiCameraTailFinalizeError::TimestampOverflow)?;
        i64::try_from(adaptive_ms)
            .map_err(|_| OpenaiCameraTailFinalizeError::TimestampOverflow)?
            .min(OPENAI_CAMERA_VALIDATION_MS)
    };
    let complete = covered.len() == plan.definitions.len()
        && covered.iter().all(|definition| {
            let observation = &state.cameras[&definition.camera_id];
            observation.error.is_none() && observation.freshness == OpenaiCameraFreshness::Fresh
        });
    let next_check_at_ms = slot_ms
        .checked_add(interval_ms)
        .ok_or(OpenaiCameraTailFinalizeError::TimestampOverflow)?;
    let last_checked_at_ms = effects.now_epoch_milliseconds();
    // uncertainty checks the active fence after capturing the terminal check clock
    let active = effects.is_current();
    // retain whether this round intended full or adaptive coverage
    let coverage = if plan.full {
        OpenaiCameraCoverage::Full
    } else {
        OpenaiCameraCoverage::TailSearch
    };
    // only complete fresh full coverage advances the validation clock
    let last_full_scan_at_ms = if plan.full && complete {
        Some(slot_ms)
    } else {
        previous
            .as_ref()
            .and_then(|terminal| terminal.last_full_scan_at_ms)
    };
    // unknown evidence without a new tail retains a reviewed historical tail
    let tail_camera_id = if unknown && tail_camera_id.is_none() {
        previous_tail
    } else {
        tail_camera_id
    };
    let terminal = OpenaiCameraRoundTerminalState {
        coverage,
        covered_camera_ids: covered
            .iter()
            .map(|definition| definition.camera_id.clone())
            .collect(),
        errors: covered
            .iter()
            .filter_map(|definition| {
                state.cameras[&definition.camera_id]
                    .error
                    .map(|error| format!("{}: {}", definition.camera_id, error.as_str()))
            })
            .collect(),
        last_checked_at_ms,
        last_full_scan_at_ms,
        next_check_at_ms,
        stable_rounds,
        tail_camera_id,
        uncertain: unknown || !active,
    };
    state
        .terminals
        .insert(plan.terminal_id.clone(), terminal.clone());
    Ok(terminal)
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, VecDeque};

    use super::super::openai_camera_round::OpenaiCameraRoundObservation;
    use super::*;

    const ROUND_SOURCE: &str = include_str!("../../../server/lib/openaiCameraRoundEngine.ts");
    const PIPELINE_TEST_SOURCE: &str =
        include_str!("../../../tests/server/openai-camera-pipeline.test.ts");
    const BASE: i64 = 1_798_192_800_000;

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct ResultFixture {
        evidence: OpenaiCameraQueueEvidence,
        signature: &'static str,
    }

    impl OpenaiCameraTailResult for ResultFixture {
        /// Return the configured queue-boundary evidence.
        fn queue_evidence(&self) -> OpenaiCameraQueueEvidence {
            self.evidence
        }

        /// Return the configured stable serialized identity.
        fn stable_signature(&self) -> String {
            self.signature.to_owned()
        }
    }

    struct Effects {
        calls: Vec<String>,
        current: bool,
        fail_camera: Option<String>,
        now_ms: i64,
        updates: HashMap<String, OpenaiCameraRoundObservation<ResultFixture>>,
        current_sequence: VecDeque<bool>,
    }

    impl Effects {
        /// Construct an active fixed-clock tail-search fixture.
        fn new() -> Self {
            Self {
                calls: vec![],
                current: true,
                fail_camera: None,
                now_ms: BASE,
                updates: HashMap::new(),
                current_sequence: VecDeque::new(),
            }
        }
    }

    impl OpenaiCameraTailEffects<ResultFixture> for Effects {
        type Error = &'static str;

        /// Return the configured evidence/finalization clock.
        fn now_epoch_milliseconds(&mut self) -> i64 {
            self.now_ms
        }

        /// Return sequenced ownership evidence before the default active flag.
        fn is_current(&mut self) -> bool {
            self.current_sequence.pop_front().unwrap_or(self.current)
        }

        /// Capture one serial prompt and apply its configured observation result.
        fn process_one(
            &mut self,
            state: &mut OpenaiCameraRoundState<ResultFixture>,
            definition: &OpenaiCameraRoundDefinition,
        ) -> Result<(), Self::Error> {
            self.calls.push(definition.camera_id.clone());
            // one configured failure stops serial search after visited custody is recorded
            if self.fail_camera.as_deref() == Some(definition.camera_id.as_str()) {
                return Err("process failed");
            }
            // apply only the configured inert observation update
            if let Some(observation) = self.updates.get(&definition.camera_id).cloned() {
                state
                    .cameras
                    .insert(definition.camera_id.clone(), observation);
            }
            Ok(())
        }
    }

    /// Construct one camera definition at a physical marker.
    fn definition(camera_id: &str, marker_id: &str, order: i64) -> OpenaiCameraRoundDefinition {
        OpenaiCameraRoundDefinition {
            camera_id: camera_id.to_owned(),
            marker_id: marker_id.to_owned(),
            order,
            reviewed: true,
            terminal_id: "terminal".to_owned(),
        }
    }

    /// Construct one reliable or intentionally failed observation.
    fn observation(
        evidence: OpenaiCameraQueueEvidence,
        signature: &'static str,
    ) -> OpenaiCameraRoundObservation<ResultFixture> {
        OpenaiCameraRoundObservation {
            checked_at_ms: BASE,
            error: None,
            freshness: OpenaiCameraFreshness::Fresh,
            result: Some(ResultFixture {
                evidence,
                signature,
            }),
            ..OpenaiCameraRoundObservation::default()
        }
    }

    /// Insert one observation by camera identity.
    fn insert(
        state: &mut OpenaiCameraRoundState<ResultFixture>,
        camera_id: &str,
        value: OpenaiCameraRoundObservation<ResultFixture>,
    ) {
        state.cameras.insert(camera_id.to_owned(), value);
    }

    /// Bind marker search and finalization behavior to current audited sources.
    #[test]
    fn source_contract_matches_serial_search_and_adaptive_finalization() {
        assert!(ROUND_SOURCE.contains("for (const definition of cameras)"));
        assert!(ROUND_SOURCE.contains("await this.processBatch(round, [definition]);"));
        assert!(ROUND_SOURCE.contains("if (evidence.includes(\"queued\"))"));
        assert!(ROUND_SOURCE.contains("if (evidence.includes(\"unknown\"))"));
        assert!(ROUND_SOURCE.contains("(stableRounds + 1) * OPENAI_CAMERA_SLOT_MS"));
        assert!(
            PIPELINE_TEST_SOURCE
                .contains("backs stable terminals off from five to ten to fifteen minutes")
        );
    }

    /// Give queued evidence strength over unknown while enforcing strict elapsed expiry.
    #[test]
    fn paired_marker_evidence_preserves_strength_and_age_boundary() {
        let definitions = [definition("a", "m", 1), definition("b", "m", 2)];
        let refs = definitions.iter().collect::<Vec<_>>();
        let mut state = OpenaiCameraRoundState::default();
        insert(
            &mut state,
            "a",
            observation(OpenaiCameraQueueEvidence::Queued, "queued"),
        );
        let mut unknown = observation(OpenaiCameraQueueEvidence::Clear, "clear");
        unknown.error = Some(OpenaiCameraObservationError::ImagePreparationFailed);
        insert(&mut state, "b", unknown);
        let mut effects = Effects::new();
        effects.now_ms = BASE + OPENAI_CAMERA_VALIDATION_MS;
        assert_eq!(
            openai_camera_marker_evidence(&state, &refs, &mut effects),
            OpenaiCameraQueueEvidence::Queued
        );
        state.cameras.get_mut("a").unwrap().error =
            Some(OpenaiCameraObservationError::ImagePreparationFailed);
        assert_eq!(
            openai_camera_marker_evidence(&state, &refs, &mut effects),
            OpenaiCameraQueueEvidence::Unknown
        );
        state.cameras.get_mut("a").unwrap().error = None;
        state.cameras.get_mut("b").unwrap().error = None;
        effects.now_ms = BASE + OPENAI_CAMERA_VALIDATION_MS + 1;
        assert_eq!(
            openai_camera_marker_evidence(&state, &refs, &mut effects),
            OpenaiCameraQueueEvidence::Unknown
        );
    }

    /// Walk outward through paired views until the first reliable clear marker.
    #[test]
    fn outward_tail_search_processes_one_camera_per_prompt_in_order() {
        let definitions = vec![
            definition("anchor", "m0", 0),
            definition("pair-a", "m1", 1),
            definition("pair-b", "m1", 2),
            definition("clear", "m2", 3),
            definition("beyond", "m3", 4),
        ];
        let mut state = OpenaiCameraRoundState::default();
        insert(
            &mut state,
            "anchor",
            observation(OpenaiCameraQueueEvidence::Queued, "anchor"),
        );
        let plan = build_openai_camera_tail_plan(&state, "terminal", definitions, false, "anchor")
            .unwrap();
        let mut effects = Effects::new();
        effects.updates.insert(
            "pair-a".to_owned(),
            observation(OpenaiCameraQueueEvidence::Clear, "pair-a"),
        );
        effects.updates.insert(
            "pair-b".to_owned(),
            observation(OpenaiCameraQueueEvidence::Queued, "pair-b"),
        );
        effects.updates.insert(
            "clear".to_owned(),
            observation(OpenaiCameraQueueEvidence::Clear, "clear"),
        );
        let mut visited = HashSet::from(["anchor".to_owned()]);
        assert_eq!(
            search_openai_camera_tail(&mut state, &plan, &mut visited, &mut effects),
            Ok(OpenaiCameraTailSearchOutcome::Completed)
        );
        assert_eq!(effects.calls, vec!["pair-a", "pair-b", "clear"]);
        assert!(!visited.contains("beyond"));
    }

    /// Walk inward from a clear anchor and stop at the first queued paired marker.
    #[test]
    fn inward_tail_search_stops_on_queued_paired_marker() {
        let definitions = vec![
            definition("inside", "m0", 0),
            definition("pair-a", "m1", 1),
            definition("pair-b", "m1", 2),
            definition("anchor", "m2", 3),
        ];
        let mut state = OpenaiCameraRoundState::default();
        insert(
            &mut state,
            "anchor",
            observation(OpenaiCameraQueueEvidence::Clear, "anchor"),
        );
        let plan = build_openai_camera_tail_plan(&state, "terminal", definitions, false, "anchor")
            .unwrap();
        let mut effects = Effects::new();
        effects.updates.insert(
            "pair-a".to_owned(),
            observation(OpenaiCameraQueueEvidence::Clear, "pair-a"),
        );
        effects.updates.insert(
            "pair-b".to_owned(),
            observation(OpenaiCameraQueueEvidence::Queued, "pair-b"),
        );
        let mut visited = HashSet::from(["anchor".to_owned()]);
        search_openai_camera_tail(&mut state, &plan, &mut visited, &mut effects).unwrap();
        assert_eq!(effects.calls, vec!["pair-a", "pair-b"]);
        assert!(!visited.contains("inside"));
    }

    /// Unknown anchor evidence forces full serial coverage without duplicate prompts.
    #[test]
    fn unknown_anchor_completes_every_unvisited_camera() {
        let definitions = vec![
            definition("inside", "m0", 0),
            definition("anchor-a", "m1", 1),
            definition("anchor-b", "m1", 2),
            definition("outside", "m2", 3),
        ];
        let mut state = OpenaiCameraRoundState::default();
        let mut failed = observation(OpenaiCameraQueueEvidence::Clear, "unknown");
        failed.error = Some(OpenaiCameraObservationError::ImagePreparationFailed);
        insert(&mut state, "anchor-a", failed);
        let plan =
            build_openai_camera_tail_plan(&state, "terminal", definitions, false, "anchor-a")
                .unwrap();
        let mut effects = Effects::new();
        effects.updates.insert(
            "anchor-b".to_owned(),
            observation(OpenaiCameraQueueEvidence::Clear, "anchor-b"),
        );
        effects.updates.insert(
            "inside".to_owned(),
            observation(OpenaiCameraQueueEvidence::Clear, "inside"),
        );
        effects.updates.insert(
            "outside".to_owned(),
            observation(OpenaiCameraQueueEvidence::Clear, "outside"),
        );
        let mut visited = HashSet::from(["anchor-a".to_owned()]);
        search_openai_camera_tail(&mut state, &plan, &mut visited, &mut effects).unwrap();
        assert_eq!(effects.calls, vec!["anchor-b", "inside", "outside"]);
        assert_eq!(visited.len(), 4);
    }

    /// Record visited custody before propagating one serial processing failure.
    #[test]
    fn processing_failure_stops_search_without_retrying_camera() {
        let definitions = vec![
            definition("anchor", "m0", 0),
            definition("failed", "m1", 1),
            definition("later", "m2", 2),
        ];
        let mut state = OpenaiCameraRoundState::default();
        insert(
            &mut state,
            "anchor",
            observation(OpenaiCameraQueueEvidence::Queued, "anchor"),
        );
        let plan = build_openai_camera_tail_plan(&state, "terminal", definitions, false, "anchor")
            .unwrap();
        let mut effects = Effects::new();
        effects.fail_camera = Some("failed".to_owned());
        let mut visited = HashSet::from(["anchor".to_owned()]);
        assert_eq!(
            search_openai_camera_tail(&mut state, &plan, &mut visited, &mut effects),
            Err(OpenaiCameraTailSearchError {
                camera_id: "failed".to_owned(),
                source: "process failed",
            })
        );
        assert_eq!(effects.calls, vec!["failed"]);
        assert!(visited.contains("failed"));
        assert!(!visited.contains("later"));
    }

    /// An inactive round begins no anchor or follow-up prompt.
    #[test]
    fn inactive_fence_stops_before_serial_search_effects() {
        let definitions = vec![definition("anchor", "m0", 0), definition("later", "m1", 1)];
        let state = OpenaiCameraRoundState::<ResultFixture>::default();
        let plan = build_openai_camera_tail_plan(&state, "terminal", definitions, false, "anchor")
            .unwrap();
        let mut effects = Effects::new();
        effects.current = false;
        let mut state = state;
        let mut visited = HashSet::new();
        assert_eq!(
            search_openai_camera_tail(&mut state, &plan, &mut visited, &mut effects),
            Ok(OpenaiCameraTailSearchOutcome::SkippedInactive)
        );
        assert!(effects.calls.is_empty());
        assert!(visited.is_empty());
    }

    /// Unknown coverage retains a reviewed prior tail and schedules five minutes.
    #[test]
    fn uncertain_finalization_retains_prior_tail_and_exact_errors() {
        let definitions = vec![definition("a", "m0", 0), definition("b", "m1", 1)];
        let mut state = OpenaiCameraRoundState::default();
        let mut failed = observation(OpenaiCameraQueueEvidence::Clear, "failed");
        failed.error = Some(OpenaiCameraObservationError::ImagePreparationFailed);
        insert(&mut state, "a", failed);
        state.terminals.insert(
            "terminal".to_owned(),
            OpenaiCameraRoundTerminalState {
                last_full_scan_at_ms: Some(BASE - OPENAI_CAMERA_SLOT_MS),
                tail_camera_id: Some("b".to_owned()),
                ..OpenaiCameraRoundTerminalState::default()
            },
        );
        let plan =
            build_openai_camera_tail_plan(&state, "terminal", definitions, true, "a").unwrap();
        let visited = HashSet::from(["a".to_owned()]);
        let mut effects = Effects::new();
        let terminal =
            finalize_openai_camera_terminal(&mut state, &plan, BASE, &visited, &mut effects)
                .unwrap();
        assert!(terminal.uncertain);
        assert_eq!(terminal.next_check_at_ms, BASE + OPENAI_CAMERA_SLOT_MS);
        assert_eq!(terminal.tail_camera_id.as_deref(), Some("b"));
        assert_eq!(
            terminal.last_full_scan_at_ms,
            Some(BASE - OPENAI_CAMERA_SLOT_MS)
        );
        assert_eq!(terminal.errors, vec!["a: Camera image preparation failed"]);
        assert_eq!(terminal.covered_camera_ids, vec!["a"]);
    }

    /// Stable complete full scans back off ten then fifteen minutes and cap there.
    #[test]
    fn stable_finalization_uses_bounded_adaptive_backoff() {
        let definitions = vec![definition("a", "m0", 0)];
        let mut state = OpenaiCameraRoundState::default();
        insert(
            &mut state,
            "a",
            observation(OpenaiCameraQueueEvidence::Clear, "same"),
        );
        state.terminals.insert(
            "terminal".to_owned(),
            OpenaiCameraRoundTerminalState {
                last_full_scan_at_ms: Some(BASE - OPENAI_CAMERA_SLOT_MS),
                stable_rounds: 0,
                ..OpenaiCameraRoundTerminalState::default()
            },
        );
        let plan =
            build_openai_camera_tail_plan(&state, "terminal", definitions.clone(), true, "a")
                .unwrap();
        let visited = HashSet::from(["a".to_owned()]);
        let mut effects = Effects::new();
        let first =
            finalize_openai_camera_terminal(&mut state, &plan, BASE, &visited, &mut effects)
                .unwrap();
        assert_eq!(first.stable_rounds, 1);
        assert_eq!(first.next_check_at_ms, BASE + 2 * OPENAI_CAMERA_SLOT_MS);
        assert_eq!(first.last_full_scan_at_ms, Some(BASE));
        assert!(!first.uncertain);

        let next_slot = BASE + OPENAI_CAMERA_SLOT_MS;
        let second_plan =
            build_openai_camera_tail_plan(&state, "terminal", definitions, true, "a").unwrap();
        effects.now_ms = next_slot;
        state.cameras.get_mut("a").unwrap().checked_at_ms = next_slot;
        let second = finalize_openai_camera_terminal(
            &mut state,
            &second_plan,
            next_slot,
            &visited,
            &mut effects,
        )
        .unwrap();
        assert_eq!(second.stable_rounds, 2);
        assert_eq!(
            second.next_check_at_ms,
            next_slot + OPENAI_CAMERA_VALIDATION_MS
        );
    }
}
