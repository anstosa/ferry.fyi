//! Deterministic OpenAI camera round planning and paid-submission custody.

use std::collections::{HashMap, HashSet};

use super::openai_camera_lane::OpenaiCameraPhysicalLaneResult;
use super::openai_camera_refresh::{
    OPENAI_CAMERA_PIPELINE_START_WINDOW_MS, OPENAI_CAMERA_SLOT_MS, openai_camera_slot,
};

pub const OPENAI_CAMERA_ROUND_DEADLINE_EARLY_MS: i64 = 30_000;
pub const OPENAI_CAMERA_VALIDATION_MS: i64 = 15 * 60 * 1_000;
pub const OPENAI_CAMERA_ACTIVE_DEPARTURE_WINDOW_MS: i64 = 60 * 60 * 1_000;

/// Carry only reviewed identity and physical ordering needed by the round planner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraRoundDefinition {
    pub camera_id: String,
    pub marker_id: String,
    pub order: i64,
    pub reviewed: bool,
    pub terminal_id: String,
}

/// Carry the exact service predicates used by scheduled terminal admission.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraRoundDeparture {
    pub allows_vehicles: bool,
    pub is_cancelled: bool,
    pub predicted_departure_at_ms: Option<i64>,
    pub terminal_id: String,
}

/// Preserve only durable camera fields owned by submission and result publication.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraRoundObservation<R> {
    pub checked_at_ms: i64,
    pub error: Option<OpenaiCameraObservationError>,
    pub fingerprint: Option<String>,
    pub frame_unchanged_since_ms: i64,
    pub frame_updated_at_ms: Option<i64>,
    pub frame_token: String,
    pub freshness: OpenaiCameraFreshness,
    pub inference_key: Option<String>,
    pub inferred_at_ms: Option<i64>,
    pub last_submitted_slot_ms: Option<i64>,
    pub lanes: Vec<OpenaiCameraPhysicalLaneResult>,
    pub result: Option<R>,
    pub reused: bool,
}

impl<R> Default for OpenaiCameraRoundObservation<R> {
    /// Construct one observation without claiming source freshness or inference.
    fn default() -> Self {
        Self {
            checked_at_ms: 0,
            error: Some(OpenaiCameraObservationError::NoClassificationAvailable),
            fingerprint: None,
            frame_unchanged_since_ms: 0,
            frame_updated_at_ms: None,
            frame_token: String::new(),
            freshness: OpenaiCameraFreshness::Unknown,
            inference_key: None,
            inferred_at_ms: None,
            last_submitted_slot_ms: None,
            lanes: vec![],
            result: None,
            reused: false,
        }
    }
}

/// Preserve source freshness without treating unknown visibility as current.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraFreshness {
    Fresh,
    Stale,
    Unknown,
}

/// Keep the persisted attempt and failure vocabulary sanitized and finite.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraObservationError {
    NoClassificationAvailable,
    CameraSourceStale,
    ImagePreparationFailed,
    ClassificationPending,
    ClassificationFailed,
    RoundExpired,
}

impl OpenaiCameraObservationError {
    /// Preserve the exact fixed observation error strings stored by the source.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoClassificationAvailable => "No classification available",
            Self::CameraSourceStale => "Camera source is stale",
            Self::ImagePreparationFailed => "Camera image preparation failed",
            Self::ClassificationPending => "Classification pending",
            Self::ClassificationFailed => "OpenAI camera classification failed",
            Self::RoundExpired => "Camera round expired",
        }
    }
}

/// Retain only terminal fields that affect deterministic initial-batch planning.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraRoundTerminalState {
    pub coverage: OpenaiCameraCoverage,
    pub covered_camera_ids: Vec<String>,
    pub errors: Vec<String>,
    pub last_checked_at_ms: i64,
    pub last_full_scan_at_ms: Option<i64>,
    pub next_check_at_ms: i64,
    pub stable_rounds: u64,
    pub tail_camera_id: Option<String>,
    pub uncertain: bool,
}

impl Default for OpenaiCameraRoundTerminalState {
    /// Construct an uncertain terminal without claiming any completed coverage.
    fn default() -> Self {
        Self {
            coverage: OpenaiCameraCoverage::Full,
            covered_camera_ids: vec![],
            errors: vec![],
            last_checked_at_ms: 0,
            last_full_scan_at_ms: None,
            next_check_at_ms: 0,
            stable_rounds: 0,
            tail_camera_id: None,
            uncertain: true,
        }
    }
}

/// Distinguish complete configured coverage from adaptive tail search.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraCoverage {
    Full,
    TailSearch,
}

/// Model the durable round claim and camera custody fields without image bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraRoundState<R> {
    pub cameras: HashMap<String, OpenaiCameraRoundObservation<R>>,
    pub last_completed_at_ms: Option<i64>,
    pub last_started_slot_ms: Option<i64>,
    pub terminals: HashMap<String, OpenaiCameraRoundTerminalState>,
}

impl<R> Default for OpenaiCameraRoundState<R> {
    /// Match the empty version-one pipeline state relevant to this slice.
    fn default() -> Self {
        Self {
            cameras: HashMap::new(),
            last_completed_at_ms: None,
            last_started_slot_ms: None,
            terminals: HashMap::new(),
        }
    }
}

/// Reject invalid identities or timestamps before any camera/provider effect.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OpenaiCameraRoundPlanError {
    DuplicateCameraId(String),
    TimestampOverflow,
}

/// Carry one due terminal's complete ordered scan and retained anchor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraRoundPlan {
    pub anchor_camera_id: String,
    pub definitions: Vec<OpenaiCameraRoundDefinition>,
    pub full: bool,
    pub terminal_id: String,
}

/// Return reviewed, due, service-eligible terminal plans in deterministic order.
pub fn plan_openai_camera_rounds<R>(
    state: &OpenaiCameraRoundState<R>,
    definitions: &[OpenaiCameraRoundDefinition],
    departures: &[OpenaiCameraRoundDeparture],
    inference_key: &str,
    slot_ms: i64,
) -> Result<Vec<OpenaiCameraRoundPlan>, OpenaiCameraRoundPlanError> {
    plan_openai_camera_rounds_with_mode(
        state,
        definitions,
        departures,
        inference_key,
        slot_ms,
        false,
    )
}

/// Share the scheduler's planner while letting manual runs bypass service and backoff only.
pub(super) fn plan_openai_camera_rounds_with_mode<R>(
    state: &OpenaiCameraRoundState<R>,
    definitions: &[OpenaiCameraRoundDefinition],
    departures: &[OpenaiCameraRoundDeparture],
    inference_key: &str,
    slot_ms: i64,
    diagnostic: bool,
) -> Result<Vec<OpenaiCameraRoundPlan>, OpenaiCameraRoundPlanError> {
    let mut camera_ids = HashSet::new();
    // validate all supplied identities before the reviewed filter
    for definition in definitions {
        if !camera_ids.insert(definition.camera_id.as_str()) {
            return Err(OpenaiCameraRoundPlanError::DuplicateCameraId(
                definition.camera_id.clone(),
            ));
        }
    }
    let earliest_departure_ms = slot_ms
        .checked_sub(OPENAI_CAMERA_VALIDATION_MS)
        .ok_or(OpenaiCameraRoundPlanError::TimestampOverflow)?;
    let latest_departure_ms = slot_ms
        .checked_add(OPENAI_CAMERA_ACTIVE_DEPARTURE_WINDOW_MS)
        .ok_or(OpenaiCameraRoundPlanError::TimestampOverflow)?;
    let mut terminal_groups: Vec<(String, Vec<OpenaiCameraRoundDefinition>)> = vec![];
    // preserve first terminal appearance while filtering to explicitly reviewed cameras
    for definition in definitions.iter().filter(|definition| definition.reviewed) {
        if let Some((_, cameras)) = terminal_groups
            .iter_mut()
            .find(|(terminal_id, _)| terminal_id == &definition.terminal_id)
        {
            cameras.push(definition.clone());
        } else {
            terminal_groups.push((definition.terminal_id.clone(), vec![definition.clone()]));
        }
    }
    let mut plans = vec![];
    // produce one complete due plan per eligible terminal
    for (terminal_id, mut cameras) in terminal_groups {
        cameras.sort_by_key(|definition| definition.order);
        let active_departures = departures
            .iter()
            .filter(|departure| {
                departure.terminal_id == terminal_id
                    && departure.allows_vehicles
                    && !departure.is_cancelled
                    && departure
                        .predicted_departure_at_ms
                        .is_some_and(|departure_at_ms| {
                            departure_at_ms >= earliest_departure_ms
                                && departure_at_ms <= latest_departure_ms
                        })
            })
            .collect::<Vec<_>>();
        // scheduled rounds skip terminals outside the active vehicle-service window
        if !diagnostic && active_departures.is_empty() {
            continue;
        }
        let previous = state.terminals.get(&terminal_id);
        let before_departure = active_departures.iter().any(|departure| {
            departure
                .predicted_departure_at_ms
                .and_then(openai_camera_predeparture_slot)
                == Some(slot_ms)
        });
        let invalidated = cameras.iter().any(|definition| {
            state
                .cameras
                .get(&definition.camera_id)
                .and_then(|observation| observation.inference_key.as_deref())
                != Some(inference_key)
        });
        let last_full_scan_at_ms = previous.and_then(|terminal| terminal.last_full_scan_at_ms);
        // force validation when the retained full scan reaches fifteen minutes
        let validation_due = match last_full_scan_at_ms {
            Some(last_full_scan_at_ms) => {
                slot_ms
                    .checked_sub(last_full_scan_at_ms)
                    .ok_or(OpenaiCameraRoundPlanError::TimestampOverflow)?
                    >= OPENAI_CAMERA_VALIDATION_MS
            }
            None => true,
        };
        let full = last_full_scan_at_ms.unwrap_or(0) == 0
            || invalidated
            || before_departure
            || validation_due;
        let due = full
            || previous.is_none()
            || previous.is_some_and(|terminal| terminal.next_check_at_ms <= slot_ms);
        // adaptive backoff applies only when no full-scan reason overrides it
        if !diagnostic && !due {
            continue;
        }
        let anchor = previous
            .and_then(|terminal| terminal.tail_camera_id.as_deref())
            .and_then(|tail_camera_id| {
                cameras
                    .iter()
                    .find(|definition| definition.camera_id == tail_camera_id)
            })
            .unwrap_or(&cameras[0]);
        let anchor_camera_id = anchor.camera_id.clone();
        plans.push(OpenaiCameraRoundPlan {
            anchor_camera_id,
            definitions: cameras,
            full,
            terminal_id,
        });
    }
    Ok(plans)
}

/// Return the durable-fenced initial prompt retained by existing callers.
pub fn plan_openai_camera_initial_batch<R>(
    state: &OpenaiCameraRoundState<R>,
    definitions: &[OpenaiCameraRoundDefinition],
    departures: &[OpenaiCameraRoundDeparture],
    inference_key: &str,
    slot_ms: i64,
) -> Result<Vec<OpenaiCameraRoundDefinition>, OpenaiCameraRoundPlanError> {
    let plans = plan_openai_camera_rounds(state, definitions, departures, inference_key, slot_ms)?;
    let mut initial_batch = vec![];
    // flatten complete scans or one retained anchor in terminal order
    for plan in plans {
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
        // durable per-camera markers fence another submission in the same slot
        for definition in candidates {
            if state
                .cameras
                .get(&definition.camera_id)
                .and_then(|observation| observation.last_submitted_slot_ms)
                != Some(slot_ms)
            {
                initial_batch.push(definition.clone());
            }
        }
    }
    Ok(initial_batch)
}

/// Choose the clock tick strictly before one positive predicted departure.
fn openai_camera_predeparture_slot(departure_at_ms: i64) -> Option<i64> {
    openai_camera_slot(departure_at_ms.checked_sub(1)?)
}

/// Fence one local in-progress promise without creating a durable lock.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct OpenaiCameraLocalRoundToken(u64);

/// Track process-local coalescing independently from the durable slot claim.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OpenaiCameraLocalRoundState {
    active: Option<OpenaiCameraLocalRoundToken>,
    next_token: u64,
}

impl OpenaiCameraLocalRoundState {
    /// Construct the source's initial null in-progress promise.
    pub const fn idle() -> Self {
        Self {
            active: None,
            next_token: 1,
        }
    }

    /// Reserve one local owner or report that callers must share the active promise.
    fn reserve(&mut self) -> Option<OpenaiCameraLocalRoundToken> {
        // a live promise coalesces every later local caller
        if self.active.is_some() {
            return None;
        }
        let token = OpenaiCameraLocalRoundToken(self.next_token);
        self.next_token = self
            .next_token
            .checked_add(1)
            .expect("OpenAI camera local round token space exhausted");
        self.active = Some(token);
        Some(token)
    }

    /// Clear only the exact promise owner whose round settled.
    fn release(&mut self, token: OpenaiCameraLocalRoundToken) {
        if self.active == Some(token) {
            self.active = None;
        }
    }
}

impl Default for OpenaiCameraLocalRoundState {
    /// Preserve the same nonzero first token as explicit construction.
    fn default() -> Self {
        Self::idle()
    }
}

/// Keep claim, clock, abort, persistence, and provider boundaries inert.
pub trait OpenaiCameraRoundEffects {
    type Error;
    type Image;
    type Result;

    /// Read the pipeline clock at each source-owned time fence.
    fn now_epoch_milliseconds(&mut self) -> i64;

    /// Atomically claim only a newer durable slot and return its detached state.
    fn begin_round(
        &mut self,
        slot_ms: i64,
    ) -> Result<Option<OpenaiCameraRoundState<Self::Result>>, Self::Error>;

    /// Diagnostic effects have their own generation fence and never claim scheduler slots.
    fn diagnostic(&self) -> bool {
        false
    }

    /// Report the round's timeout or external cancellation signal.
    fn is_aborted(&self) -> bool;

    /// Persist the current claimed state through the exact slot fence.
    fn save_state(
        &mut self,
        state: &OpenaiCameraRoundState<Self::Result>,
    ) -> Result<(), Self::Error>;

    /// Submit one prepared batch exactly once without retrying inline.
    fn classify(
        &mut self,
        images: &[Self::Image],
    ) -> Result<Vec<OpenaiCameraClassification<Self::Result>>, Self::Error>;
}

/// Return local coalescing, start-window, durable-claim, or exact round custody.
pub enum OpenaiCameraScheduledRoundStart<R> {
    Coalesced,
    OffTick,
    ClaimedSlot,
    Running(RunningOpenaiCameraRound<R>),
}

/// Separate invalid clocks from durable claim/store failures.
#[derive(Debug, Eq, PartialEq)]
pub enum OpenaiCameraRoundStartError<E> {
    InvalidClock,
    DeadlineOverflow,
    Store(E),
}

/// Own the local promise token and durable state for one admitted clock slot.
#[must_use = "a running camera round must release its process-local promise owner"]
pub struct RunningOpenaiCameraRound<R> {
    deadline_ms: i64,
    local_token: OpenaiCameraLocalRoundToken,
    slot_ms: i64,
    state: OpenaiCameraRoundState<R>,
    timeout_ms: i64,
}

impl<R> RunningOpenaiCameraRound<R> {
    /// Expose the exclusive provider/publication deadline.
    pub const fn deadline_ms(&self) -> i64 {
        self.deadline_ms
    }

    /// Expose the claimed clock slot.
    pub const fn slot_ms(&self) -> i64 {
        self.slot_ms
    }

    /// Expose the positive abort timeout selected after durable claim.
    pub const fn timeout_ms(&self) -> i64 {
        self.timeout_ms
    }

    /// Borrow the detached claimed state for planning and submission.
    pub const fn state(&self) -> &OpenaiCameraRoundState<R> {
        &self.state
    }

    /// Borrow the detached claimed state for exact round mutations.
    pub fn state_mut(&mut self) -> &mut OpenaiCameraRoundState<R> {
        &mut self.state
    }

    /// Clear local coalescing only when this exact round settles.
    pub fn release(self, local: &mut OpenaiCameraLocalRoundState) -> OpenaiCameraRoundState<R> {
        local.release(self.local_token);
        self.state
    }
}

/// Construct one immediate run over diagnostic custody without touching production claims.
pub(super) fn start_diagnostic_round<R>(
    mut state: OpenaiCameraRoundState<R>,
    now_ms: i64,
) -> Option<RunningOpenaiCameraRound<R>> {
    let slot_ms = openai_camera_slot(now_ms)?;
    let timeout_ms = OPENAI_CAMERA_SLOT_MS - OPENAI_CAMERA_ROUND_DEADLINE_EARLY_MS;
    state.last_started_slot_ms = Some(slot_ms);
    Some(RunningOpenaiCameraRound {
        deadline_ms: now_ms.checked_add(timeout_ms)?,
        local_token: OpenaiCameraLocalRoundToken(0),
        slot_ms,
        state,
        timeout_ms,
    })
}

/// Preserve the two clock reads, durable claim, and post-claim timeout calculation.
pub fn start_openai_camera_scheduled_round<E: OpenaiCameraRoundEffects>(
    local: &mut OpenaiCameraLocalRoundState,
    effects: &mut E,
) -> Result<OpenaiCameraScheduledRoundStart<E::Result>, OpenaiCameraRoundStartError<E::Error>> {
    let Some(local_token) = local.reserve() else {
        return Ok(OpenaiCameraScheduledRoundStart::Coalesced);
    };
    let slot_clock_ms = effects.now_epoch_milliseconds();
    let Some(slot_ms) = openai_camera_slot(slot_clock_ms) else {
        local.release(local_token);
        return Err(OpenaiCameraRoundStartError::InvalidClock);
    };
    let admission_clock_ms = effects.now_epoch_milliseconds();
    // scheduled invocations may claim only the first thirty seconds of a slot
    if admission_clock_ms - slot_ms > OPENAI_CAMERA_PIPELINE_START_WINDOW_MS {
        local.release(local_token);
        return Ok(OpenaiCameraScheduledRoundStart::OffTick);
    }
    // durable claim failure releases only this local promise owner
    let state = match effects.begin_round(slot_ms) {
        Ok(state) => state,
        Err(error) => {
            local.release(local_token);
            return Err(OpenaiCameraRoundStartError::Store(error));
        }
    };
    let Some(state) = state else {
        local.release(local_token);
        return Ok(OpenaiCameraScheduledRoundStart::ClaimedSlot);
    };
    // reserve the final thirty seconds for persistence and terminal finalization
    let deadline_ms =
        match slot_ms.checked_add(OPENAI_CAMERA_SLOT_MS - OPENAI_CAMERA_ROUND_DEADLINE_EARLY_MS) {
            Some(deadline_ms) => deadline_ms,
            None => {
                local.release(local_token);
                return Err(OpenaiCameraRoundStartError::DeadlineOverflow);
            }
        };
    let timeout_ms = deadline_ms
        .saturating_sub(effects.now_epoch_milliseconds())
        .max(1);
    Ok(OpenaiCameraScheduledRoundStart::Running(
        RunningOpenaiCameraRound {
            deadline_ms,
            local_token,
            slot_ms,
            state,
            timeout_ms,
        },
    ))
}

/// Carry one transient prepared image and its persisted fingerprint.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraPreparedSubmission<I> {
    pub camera_id: String,
    pub fingerprint: String,
    pub image: I,
}

/// Bind one provider result to its exact submitted camera identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraClassification<R> {
    pub camera_id: String,
    pub result: R,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingSubmission {
    camera_id: String,
    fingerprint: String,
}

/// Report sanitized batch completion without treating acceptance as persistence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraSubmissionOutcome {
    NoPending,
    ExpiredBeforeAttempt,
    ExpiredAfterAttempt,
    ClassificationFailed { submitted: usize },
    InvalidResponse { submitted: usize },
    Stored { submitted: usize },
}

/// Preserve only state-store failures because provider failures are recorded and swallowed.
#[derive(Debug, Eq, PartialEq)]
pub enum OpenaiCameraSubmissionError<E> {
    PersistAttempt(E),
    PersistResult(E),
}

/// Persist once-per-slot custody before one provider call, then publish only current output.
pub fn submit_openai_camera_prepared_batch<E: OpenaiCameraRoundEffects>(
    state: &mut OpenaiCameraRoundState<E::Result>,
    slot_ms: i64,
    deadline_ms: i64,
    prepared: Vec<OpenaiCameraPreparedSubmission<E::Image>>,
    inference_key: &str,
    effects: &mut E,
) -> Result<OpenaiCameraSubmissionOutcome, OpenaiCameraSubmissionError<E::Error>> {
    submit_openai_camera_prepared_batch_inner(
        state,
        slot_ms,
        deadline_ms,
        prepared,
        inference_key,
        effects,
        |_, _| None,
    )
}

/// Publish validated provider results and derived physical lanes in one final save.
pub fn submit_openai_camera_prepared_batch_with_projection<E, P>(
    state: &mut OpenaiCameraRoundState<E::Result>,
    slot_ms: i64,
    deadline_ms: i64,
    prepared: Vec<OpenaiCameraPreparedSubmission<E::Image>>,
    inference_key: &str,
    effects: &mut E,
    mut project_lanes: P,
) -> Result<OpenaiCameraSubmissionOutcome, OpenaiCameraSubmissionError<E::Error>>
where
    E: OpenaiCameraRoundEffects,
    P: FnMut(&str, &E::Result) -> Vec<OpenaiCameraPhysicalLaneResult>,
{
    submit_openai_camera_prepared_batch_inner(
        state,
        slot_ms,
        deadline_ms,
        prepared,
        inference_key,
        effects,
        |camera_id, result| Some(project_lanes(camera_id, result)),
    )
}

/// Share paid-attempt custody while making lane projection explicitly optional.
fn submit_openai_camera_prepared_batch_inner<E, P>(
    state: &mut OpenaiCameraRoundState<E::Result>,
    slot_ms: i64,
    deadline_ms: i64,
    prepared: Vec<OpenaiCameraPreparedSubmission<E::Image>>,
    inference_key: &str,
    effects: &mut E,
    mut project_lanes: P,
) -> Result<OpenaiCameraSubmissionOutcome, OpenaiCameraSubmissionError<E::Error>>
where
    E: OpenaiCameraRoundEffects,
    P: FnMut(&str, &E::Result) -> Option<Vec<OpenaiCameraPhysicalLaneResult>>,
{
    // an expired or aborted round owns no new durable mutation
    if !openai_camera_round_is_current(slot_ms, deadline_ms, effects) {
        return Ok(OpenaiCameraSubmissionOutcome::ExpiredBeforeAttempt);
    }
    let pending = prepared
        .into_iter()
        .filter(|submission| {
            effects.diagnostic()
                || state
                    .cameras
                    .get(&submission.camera_id)
                    .and_then(|observation| observation.last_submitted_slot_ms)
                    != Some(slot_ms)
        })
        .collect::<Vec<_>>();
    // record a current no-op state exactly like the source's empty pending batch
    if pending.is_empty() {
        effects
            .save_state(state)
            .map_err(OpenaiCameraSubmissionError::PersistAttempt)?;
        return Ok(OpenaiCameraSubmissionOutcome::NoPending);
    }
    // commit paid-attempt custody before any provider submission
    for submission in &pending {
        let observation = state
            .cameras
            .entry(submission.camera_id.clone())
            .or_default();
        observation.last_submitted_slot_ms = Some(slot_ms);
        observation.error = Some(OpenaiCameraObservationError::ClassificationPending);
    }
    effects
        .save_state(state)
        .map_err(OpenaiCameraSubmissionError::PersistAttempt)?;
    // a persistence wait may consume the remaining slot
    if !openai_camera_round_is_current(slot_ms, deadline_ms, effects) {
        return Ok(OpenaiCameraSubmissionOutcome::ExpiredAfterAttempt);
    }
    let mut pending_metadata = Vec::with_capacity(pending.len());
    let mut images = Vec::with_capacity(pending.len());
    // retain identity and fingerprint while moving image custody to the provider batch
    for submission in pending {
        pending_metadata.push(PendingSubmission {
            camera_id: submission.camera_id,
            fingerprint: submission.fingerprint,
        });
        images.push(submission.image);
    }
    let classified = effects.classify(&images);
    // provider rejection records sanitized state and never retries inline
    let classified = match classified {
        Ok(classified) => classified,
        Err(_) => {
            set_submission_errors(state, &pending_metadata, slot_ms, deadline_ms, effects);
            effects
                .save_state(state)
                .map_err(OpenaiCameraSubmissionError::PersistResult)?;
            return Ok(OpenaiCameraSubmissionOutcome::ClassificationFailed {
                submitted: pending_metadata.len(),
            });
        }
    };
    // responses completing at or beyond the fence cannot publish evidence
    if !openai_camera_round_is_current(slot_ms, deadline_ms, effects) {
        set_submission_errors(state, &pending_metadata, slot_ms, deadline_ms, effects);
        effects
            .save_state(state)
            .map_err(OpenaiCameraSubmissionError::PersistResult)?;
        return Ok(OpenaiCameraSubmissionOutcome::ExpiredAfterAttempt);
    }
    let mut results = HashMap::new();
    // exact identities and cardinality prevent partial or duplicated publication
    for classification in classified {
        if results
            .insert(classification.camera_id, classification.result)
            .is_some()
        {
            set_submission_errors(state, &pending_metadata, slot_ms, deadline_ms, effects);
            effects
                .save_state(state)
                .map_err(OpenaiCameraSubmissionError::PersistResult)?;
            return Ok(OpenaiCameraSubmissionOutcome::InvalidResponse {
                submitted: pending_metadata.len(),
            });
        }
    }
    let identities_match = results.len() == pending_metadata.len()
        && pending_metadata
            .iter()
            .all(|submission| results.contains_key(&submission.camera_id));
    // reject missing or extra provider identities as one coherent batch
    if !identities_match {
        set_submission_errors(state, &pending_metadata, slot_ms, deadline_ms, effects);
        effects
            .save_state(state)
            .map_err(OpenaiCameraSubmissionError::PersistResult)?;
        return Ok(OpenaiCameraSubmissionOutcome::InvalidResponse {
            submitted: pending_metadata.len(),
        });
    }
    // publish one fully validated response batch in submitted order
    for submission in &pending_metadata {
        let result = results
            .remove(&submission.camera_id)
            .expect("validated response retains every submitted identity");
        let observation = state
            .cameras
            .get_mut(&submission.camera_id)
            .expect("attempt custody created every pending observation");
        observation.fingerprint = Some(submission.fingerprint.clone());
        observation.inference_key = Some(inference_key.to_owned());
        observation.inferred_at_ms = Some(effects.now_epoch_milliseconds());
        let lanes = project_lanes(&submission.camera_id, &result);
        observation.result = Some(result);
        // projected callers publish derived lanes with the validated raw result
        if let Some(lanes) = lanes {
            observation.lanes = lanes;
        }
        observation.error = None;
    }
    effects
        .save_state(state)
        .map_err(OpenaiCameraSubmissionError::PersistResult)?;
    Ok(OpenaiCameraSubmissionOutcome::Stored {
        submitted: pending_metadata.len(),
    })
}

/// Apply a freshly fenced sanitized error to every attempted camera.
fn set_submission_errors<E: OpenaiCameraRoundEffects>(
    state: &mut OpenaiCameraRoundState<E::Result>,
    pending: &[PendingSubmission],
    slot_ms: i64,
    deadline_ms: i64,
    effects: &mut E,
) {
    // provider failure never clears the durable once-per-slot attempt marker
    for submission in pending {
        let error = if openai_camera_round_is_current(slot_ms, deadline_ms, effects) {
            OpenaiCameraObservationError::ClassificationFailed
        } else {
            OpenaiCameraObservationError::RoundExpired
        };
        state
            .cameras
            .get_mut(&submission.camera_id)
            .expect("attempt custody created every pending observation")
            .error = Some(error);
    }
}

/// Apply abort, exclusive deadline, and claimed-slot checks at one fence.
pub fn openai_camera_round_is_current<E: OpenaiCameraRoundEffects>(
    slot_ms: i64,
    deadline_ms: i64,
    effects: &mut E,
) -> bool {
    let now_ms = effects.now_epoch_milliseconds();
    // the engine reads time before the capability checks abort and slot ownership
    if effects.is_aborted() {
        return false;
    }
    now_ms < deadline_ms && (effects.diagnostic() || openai_camera_slot(now_ms) == Some(slot_ms))
}

/// Persist the source's final completion timestamp after terminal finalization.
pub fn finish_openai_camera_round<E: OpenaiCameraRoundEffects>(
    state: &mut OpenaiCameraRoundState<E::Result>,
    effects: &mut E,
) -> Result<(), E::Error> {
    state.last_completed_at_ms = Some(effects.now_epoch_milliseconds());
    effects.save_state(state)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    const OUTER_SOURCE: &str = include_str!("openai_camera_refresh.rs");
    const PIPELINE_SOURCE: &str = include_str!("../../../server/lib/openaiCameraPipeline.ts");
    const ROUND_SOURCE: &str = include_str!("../../../server/lib/openaiCameraRoundEngine.ts");
    const BASE: i64 = 1_798_192_800_000;

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Begin(i64),
        Classify(Vec<String>),
        Clock(i64),
        Save(Vec<(String, Option<i64>, Option<OpenaiCameraObservationError>)>),
    }

    struct Effects {
        aborted: bool,
        begin_state: Option<OpenaiCameraRoundState<&'static str>>,
        calls: Vec<Call>,
        classifications: Result<Vec<OpenaiCameraClassification<&'static str>>, &'static str>,
        clocks: VecDeque<i64>,
        fail_save_at: Option<usize>,
        save_count: usize,
    }

    impl Effects {
        /// Construct one deterministic claimed-state fixture.
        fn new(clocks: impl IntoIterator<Item = i64>) -> Self {
            Self {
                aborted: false,
                begin_state: Some(OpenaiCameraRoundState::default()),
                calls: vec![],
                classifications: Ok(vec![]),
                clocks: clocks.into_iter().collect(),
                fail_save_at: None,
                save_count: 0,
            }
        }

        /// Snapshot only durable custody and sanitized error fields.
        fn snapshot(
            state: &OpenaiCameraRoundState<&'static str>,
        ) -> Vec<(String, Option<i64>, Option<OpenaiCameraObservationError>)> {
            let mut entries = state
                .cameras
                .iter()
                .map(|(camera_id, observation)| {
                    (
                        camera_id.clone(),
                        observation.last_submitted_slot_ms,
                        observation.error,
                    )
                })
                .collect::<Vec<_>>();
            entries.sort_by(|left, right| left.0.cmp(&right.0));
            entries
        }
    }

    impl OpenaiCameraRoundEffects for Effects {
        type Error = &'static str;
        type Image = String;
        type Result = &'static str;

        /// Return and record the next exact source-owned clock read.
        fn now_epoch_milliseconds(&mut self) -> i64 {
            let now_ms = self.clocks.pop_front().expect("one clock per time fence");
            self.calls.push(Call::Clock(now_ms));
            now_ms
        }

        /// Return the configured detached durable state.
        fn begin_round(
            &mut self,
            slot_ms: i64,
        ) -> Result<Option<OpenaiCameraRoundState<Self::Result>>, Self::Error> {
            self.calls.push(Call::Begin(slot_ms));
            Ok(self.begin_state.take().map(|mut state| {
                state.last_started_slot_ms = Some(slot_ms);
                state
            }))
        }

        /// Return the injected abort state.
        fn is_aborted(&self) -> bool {
            self.aborted
        }

        /// Capture or reject one exact durable state boundary.
        fn save_state(
            &mut self,
            state: &OpenaiCameraRoundState<Self::Result>,
        ) -> Result<(), Self::Error> {
            self.save_count += 1;
            self.calls.push(Call::Save(Self::snapshot(state)));
            // reject only the configured persistence boundary
            if self.fail_save_at == Some(self.save_count) {
                return Err("save failed");
            }
            Ok(())
        }

        /// Capture one provider submission in exact prepared order.
        fn classify(
            &mut self,
            images: &[Self::Image],
        ) -> Result<Vec<OpenaiCameraClassification<Self::Result>>, Self::Error> {
            self.calls.push(Call::Classify(images.to_vec()));
            self.classifications.clone()
        }
    }

    /// Construct one reviewed camera definition.
    fn definition(camera_id: &str, terminal_id: &str, order: i64) -> OpenaiCameraRoundDefinition {
        OpenaiCameraRoundDefinition {
            camera_id: camera_id.to_owned(),
            marker_id: camera_id.to_owned(),
            order,
            reviewed: true,
            terminal_id: terminal_id.to_owned(),
        }
    }

    /// Construct one active vehicle departure in the current service window.
    fn departure(terminal_id: &str, at_ms: i64) -> OpenaiCameraRoundDeparture {
        OpenaiCameraRoundDeparture {
            allows_vehicles: true,
            is_cancelled: false,
            predicted_departure_at_ms: Some(at_ms),
            terminal_id: terminal_id.to_owned(),
        }
    }

    /// Construct one transient prepared submission.
    fn prepared(camera_id: &str) -> OpenaiCameraPreparedSubmission<String> {
        OpenaiCameraPreparedSubmission {
            camera_id: camera_id.to_owned(),
            fingerprint: format!("fingerprint-{camera_id}"),
            image: camera_id.to_owned(),
        }
    }

    /// Bind this deeper slice to source behavior absent from the minimal outer wrapper.
    #[test]
    fn source_contract_covers_nested_round_custody_not_outer_activation() {
        assert!(OUTER_SOURCE.contains("fn execute_openai_camera_runtime"));
        assert!(PIPELINE_SOURCE.contains(
            "private inProgress: Promise<OpenaiCameraPipelineState | null> | null = null"
        ));
        assert!(PIPELINE_SOURCE.contains("const deadline = slot + OPENAI_CAMERA_SLOT_MS - 30_000"));
        assert!(
            ROUND_SOURCE.contains("state.cameras[definition.cameraId].lastSubmittedSlot = slot")
        );
        assert!(ROUND_SOURCE.contains("await this.options.save(state);"));
        assert!(ROUND_SOURCE.contains("const results = await this.options.classify("));
    }

    /// Validate every identity before filtering and preserve terminal/camera order.
    #[test]
    fn planner_is_reviewed_service_gated_and_deterministic() {
        let mut definitions = vec![
            definition("b", "t1", 2),
            definition("z", "t2", 1),
            definition("a", "t1", 1),
        ];
        definitions[1].reviewed = false;
        let state = OpenaiCameraRoundState::<()>::default();
        assert_eq!(
            plan_openai_camera_initial_batch(
                &state,
                &definitions,
                &[departure("t1", BASE + 30 * 60_000)],
                "model:prompt",
                BASE,
            )
            .unwrap()
            .into_iter()
            .map(|definition| definition.camera_id)
            .collect::<Vec<_>>(),
            vec!["a", "b"]
        );
        definitions.push(definition("z", "t3", 3));
        assert_eq!(
            plan_openai_camera_initial_batch(
                &state,
                &definitions,
                &[departure("t1", BASE + 30 * 60_000)],
                "model:prompt",
                BASE,
            ),
            Err(OpenaiCameraRoundPlanError::DuplicateCameraId(
                "z".to_owned()
            ))
        );
    }

    /// Exclude same-slot cameras while permitting the next clock slot.
    #[test]
    fn planner_retains_durable_once_per_slot_camera_fence() {
        let definitions = vec![definition("a", "t1", 1)];
        let mut state = OpenaiCameraRoundState::<()>::default();
        state.cameras.insert(
            "a".to_owned(),
            OpenaiCameraRoundObservation {
                last_submitted_slot_ms: Some(BASE),
                ..OpenaiCameraRoundObservation::default()
            },
        );
        assert!(
            plan_openai_camera_initial_batch(
                &state,
                &definitions,
                &[departure("t1", BASE + 30 * 60_000)],
                "model:prompt",
                BASE,
            )
            .unwrap()
            .is_empty()
        );
        assert_eq!(
            plan_openai_camera_initial_batch(
                &state,
                &definitions,
                &[departure("t1", BASE + OPENAI_CAMERA_SLOT_MS + 30 * 60_000)],
                "model:prompt",
                BASE + OPENAI_CAMERA_SLOT_MS,
            )
            .unwrap()
            .len(),
            1
        );
    }

    /// Preserve local coalescing, narrow start window, durable claim and timeout.
    #[test]
    fn scheduled_start_owns_exact_clock_and_claim_boundaries() {
        let mut local = OpenaiCameraLocalRoundState::idle();
        let mut effects = Effects::new([BASE, BASE + 1, BASE + 2]);
        let OpenaiCameraScheduledRoundStart::Running(running) =
            start_openai_camera_scheduled_round(&mut local, &mut effects).unwrap()
        else {
            panic!("eligible slot must start");
        };
        assert_eq!(running.slot_ms(), BASE);
        assert_eq!(
            running.deadline_ms(),
            BASE + OPENAI_CAMERA_SLOT_MS - OPENAI_CAMERA_ROUND_DEADLINE_EARLY_MS
        );
        assert_eq!(
            running.timeout_ms(),
            OPENAI_CAMERA_SLOT_MS - OPENAI_CAMERA_ROUND_DEADLINE_EARLY_MS - 2
        );
        let mut coalesced_effects = Effects::new([]);
        assert!(matches!(
            start_openai_camera_scheduled_round(&mut local, &mut coalesced_effects).unwrap(),
            OpenaiCameraScheduledRoundStart::Coalesced
        ));
        running.release(&mut local);

        let mut off_tick = Effects::new([BASE, BASE + 30_001]);
        assert!(matches!(
            start_openai_camera_scheduled_round(&mut local, &mut off_tick).unwrap(),
            OpenaiCameraScheduledRoundStart::OffTick
        ));
        assert!(
            !off_tick
                .calls
                .iter()
                .any(|call| matches!(call, Call::Begin(_)))
        );
    }

    /// Persist every camera attempt before the only provider call and final result.
    #[test]
    fn submission_persists_attempt_before_provider_and_never_repeats_same_slot() {
        let mut state = OpenaiCameraRoundState::default();
        let mut effects = Effects::new([BASE, BASE + 1, BASE + 2, BASE + 3, BASE + 4]);
        effects.classifications = Ok(vec![
            OpenaiCameraClassification {
                camera_id: "a".to_owned(),
                result: "result-a",
            },
            OpenaiCameraClassification {
                camera_id: "b".to_owned(),
                result: "result-b",
            },
        ]);
        assert_eq!(
            submit_openai_camera_prepared_batch(
                &mut state,
                BASE,
                BASE + OPENAI_CAMERA_SLOT_MS - 30_000,
                vec![prepared("a"), prepared("b")],
                "model:prompt",
                &mut effects,
            ),
            Ok(OpenaiCameraSubmissionOutcome::Stored { submitted: 2 })
        );
        let attempt_save = effects
            .calls
            .iter()
            .position(|call| matches!(call, Call::Save(_)))
            .unwrap();
        let provider = effects
            .calls
            .iter()
            .position(|call| matches!(call, Call::Classify(_)))
            .unwrap();
        assert!(attempt_save < provider);
        assert_eq!(state.cameras["a"].result, Some("result-a"));
        assert_eq!(state.cameras["b"].result, Some("result-b"));

        let mut duplicate = Effects::new([BASE + 5]);
        assert_eq!(
            submit_openai_camera_prepared_batch(
                &mut state,
                BASE,
                BASE + OPENAI_CAMERA_SLOT_MS - 30_000,
                vec![prepared("a"), prepared("b")],
                "model:prompt",
                &mut duplicate,
            ),
            Ok(OpenaiCameraSubmissionOutcome::NoPending)
        );
        assert!(
            !duplicate
                .calls
                .iter()
                .any(|call| matches!(call, Call::Classify(_)))
        );
    }

    /// A failed attempt-marker save must prevent all provider spending.
    #[test]
    fn attempt_persistence_failure_stops_before_provider() {
        let mut state = OpenaiCameraRoundState::default();
        let mut effects = Effects::new([BASE]);
        effects.fail_save_at = Some(1);
        assert_eq!(
            submit_openai_camera_prepared_batch(
                &mut state,
                BASE,
                BASE + OPENAI_CAMERA_SLOT_MS - 30_000,
                vec![prepared("a")],
                "model:prompt",
                &mut effects,
            ),
            Err(OpenaiCameraSubmissionError::PersistAttempt("save failed"))
        );
        assert!(
            !effects
                .calls
                .iter()
                .any(|call| matches!(call, Call::Classify(_)))
        );
    }

    /// Provider failure is persisted once and never retried inline.
    #[test]
    fn provider_failure_retains_attempt_and_records_sanitized_error_once() {
        let mut state = OpenaiCameraRoundState::default();
        let mut effects = Effects::new([BASE, BASE + 1, BASE + 2]);
        effects.classifications = Err("private provider failure");
        assert_eq!(
            submit_openai_camera_prepared_batch(
                &mut state,
                BASE,
                BASE + OPENAI_CAMERA_SLOT_MS - 30_000,
                vec![prepared("a")],
                "model:prompt",
                &mut effects,
            ),
            Ok(OpenaiCameraSubmissionOutcome::ClassificationFailed { submitted: 1 })
        );
        assert_eq!(
            effects
                .calls
                .iter()
                .filter(|call| matches!(call, Call::Classify(_)))
                .count(),
            1
        );
        assert_eq!(state.cameras["a"].last_submitted_slot_ms, Some(BASE));
        assert_eq!(
            state.cameras["a"].error,
            Some(OpenaiCameraObservationError::ClassificationFailed)
        );
    }

    /// Late output cannot publish a result after the exclusive slot deadline.
    #[test]
    fn classification_crossing_deadline_records_expiry_without_result() {
        let deadline = BASE + OPENAI_CAMERA_SLOT_MS - 30_000;
        let mut state = OpenaiCameraRoundState::default();
        let mut effects = Effects::new([BASE, BASE + 1, deadline, deadline]);
        effects.classifications = Ok(vec![OpenaiCameraClassification {
            camera_id: "a".to_owned(),
            result: "late-result",
        }]);
        assert_eq!(
            submit_openai_camera_prepared_batch(
                &mut state,
                BASE,
                deadline,
                vec![prepared("a")],
                "model:prompt",
                &mut effects,
            ),
            Ok(OpenaiCameraSubmissionOutcome::ExpiredAfterAttempt)
        );
        assert_eq!(state.cameras["a"].result, None);
        assert_eq!(
            state.cameras["a"].error,
            Some(OpenaiCameraObservationError::RoundExpired)
        );
    }

    /// Abort and claimed-slot changes both fence work before attempt persistence.
    #[test]
    fn abort_and_slot_change_prevent_new_attempt_custody() {
        let deadline = BASE + OPENAI_CAMERA_SLOT_MS - 30_000;
        let mut aborted_state = OpenaiCameraRoundState::default();
        let mut aborted = Effects::new([BASE]);
        aborted.aborted = true;
        assert_eq!(
            submit_openai_camera_prepared_batch(
                &mut aborted_state,
                BASE,
                deadline,
                vec![prepared("a")],
                "model:prompt",
                &mut aborted,
            ),
            Ok(OpenaiCameraSubmissionOutcome::ExpiredBeforeAttempt)
        );
        assert!(
            aborted
                .calls
                .iter()
                .all(|call| matches!(call, Call::Clock(_)))
        );

        let mut next_slot_state = OpenaiCameraRoundState::default();
        let mut next_slot = Effects::new([BASE + OPENAI_CAMERA_SLOT_MS]);
        assert_eq!(
            submit_openai_camera_prepared_batch(
                &mut next_slot_state,
                BASE,
                deadline,
                vec![prepared("a")],
                "model:prompt",
                &mut next_slot,
            ),
            Ok(OpenaiCameraSubmissionOutcome::ExpiredBeforeAttempt)
        );
        assert!(next_slot_state.cameras.is_empty());
    }

    /// Reject a mismatched provider identity as one failed coherent batch.
    #[test]
    fn mismatched_provider_identity_never_publishes_partial_output() {
        let mut state = OpenaiCameraRoundState::default();
        let mut effects = Effects::new([BASE, BASE + 1, BASE + 2, BASE + 3]);
        effects.classifications = Ok(vec![OpenaiCameraClassification {
            camera_id: "other".to_owned(),
            result: "wrong-result",
        }]);
        assert_eq!(
            submit_openai_camera_prepared_batch(
                &mut state,
                BASE,
                BASE + OPENAI_CAMERA_SLOT_MS - 30_000,
                vec![prepared("a")],
                "model:prompt",
                &mut effects,
            ),
            Ok(OpenaiCameraSubmissionOutcome::InvalidResponse { submitted: 1 })
        );
        assert_eq!(state.cameras["a"].result, None);
        assert_eq!(
            state.cameras["a"].error,
            Some(OpenaiCameraObservationError::ClassificationFailed)
        );
    }

    /// Persist the final completion clock only after the caller finishes terminal work.
    #[test]
    fn round_completion_timestamp_uses_its_own_final_save() {
        let mut state = OpenaiCameraRoundState::default();
        let mut effects = Effects::new([BASE + 42]);
        assert_eq!(finish_openai_camera_round(&mut state, &mut effects), Ok(()));
        assert_eq!(state.last_completed_at_ms, Some(BASE + 42));
        assert_eq!(
            effects
                .calls
                .iter()
                .filter(|call| matches!(call, Call::Save(_)))
                .count(),
            1
        );
    }
}
