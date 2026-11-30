//! Keep generated forecast inputs and exact live completion authority separate.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use crate::{
    contract::Schedule,
    jobs::{
        forecast_estimate_async_custody::{
            ForecastAsyncAdmissionError, ForecastAsyncGeneration, ForecastEstimateAsyncClock,
            ForecastEstimateAsyncState, ForecastEstimateAsyncTerminal,
            ForecastEstimateComputeFailure,
        },
        forecast_estimate_refresh::ForecastEstimateSkipReason,
        forecast_exact_cache_identity::{
            ExactForecastScheduleSnapshot, ExactForecastSnapshotIndex, same_source_revision,
        },
        forecast_worker_input::{
            ForecastWorkSchedule, ForecastWorkerCrossingIdentity, ForecastWorkerData,
            ForecastWorkerPrivateCrossingObservation, ForecastWorkerPrivateCrossingPort,
            ForecastWorkerRouteIdMismatch, normalize_forecast_work_input,
        },
    },
};

/// Keep the model-only freshness stamp outside the generated schedule contract.
pub struct ExactForecastLiveSchedule {
    pub schedule: Schedule,
    pub forecast_source_updated_at: Option<Option<f64>>,
}

/// Retain the original main-owner schedule object while detached work is pending.
#[derive(Clone)]
pub struct ExactForecastLiveScheduleHandle(Rc<RefCell<ExactForecastLiveSchedule>>);

impl ExactForecastLiveScheduleHandle {
    /// Bind one generated schedule and its externally observed forecast stamp.
    pub fn new(schedule: ExactForecastLiveSchedule) -> Self {
        Self(Rc::new(RefCell::new(schedule)))
    }

    /// Read the same original schedule object without exposing its storage.
    pub fn read<R>(&self, inspect: impl FnOnce(&ExactForecastLiveSchedule) -> R) -> R {
        inspect(&self.0.borrow())
    }

    /// Mutate that same original schedule while preserving its identity.
    pub fn mutate_same_object<R>(
        &self,
        mutate: impl FnOnce(&mut ExactForecastLiveSchedule) -> R,
    ) -> R {
        mutate(&mut self.0.borrow_mut())
    }
}

/// Bind a detached input to the original source object that may receive its result.
pub trait ExactForecastLiveSource {
    /// Freeze the worker fields and retain the original source identity separately.
    fn capture_forecast_work(&self) -> ExactForecastSourceCapture;
}

/// Keep owner-only authority out of the Send worker data.
pub struct ExactForecastSourceCapture {
    work: ForecastWorkSchedule,
    target: Rc<dyn ExactForecastCompletionOwner>,
    owned_private: HashMap<usize, ForecastWorkerPrivateCrossingObservation>,
}

impl ExactForecastSourceCapture {
    /// Pair an exact source snapshot with its existing owner allocation.
    pub(crate) fn new(
        work: ForecastWorkSchedule,
        target: Rc<dyn ExactForecastCompletionOwner>,
    ) -> Self {
        Self::with_owned_private(work, target, HashMap::new())
    }

    /// Capture private values from the same live slot revision as the copied public fields.
    pub(crate) fn with_owned_private(
        work: ForecastWorkSchedule,
        target: Rc<dyn ExactForecastCompletionOwner>,
        owned_private: HashMap<usize, ForecastWorkerPrivateCrossingObservation>,
    ) -> Self {
        Self {
            work,
            target,
            owned_private,
        }
    }
}

/// Reconcile only the actual source object captured before dispatch.
pub(crate) trait ExactForecastCompletionOwner {
    /// Merge only snapshot fields that match the object's current key and revision.
    fn apply_forecast_patch(&self, snapshots: &ExactForecastSnapshotIndex<'_>);

    /// Stamp only if the raw original source revision still matches.
    fn stamp_forecast_if_current(&self, captured_revision: Option<Option<f64>>) -> bool;
}

impl ExactForecastLiveSource for ExactForecastLiveScheduleHandle {
    /// Freeze the canonical fields and retain the same RefCell as the completion owner.
    fn capture_forecast_work(&self) -> ExactForecastSourceCapture {
        ExactForecastSourceCapture::new(self.0.borrow().schedule.clone().into(), self.0.clone())
    }
}

impl ExactForecastCompletionOwner for RefCell<ExactForecastLiveSchedule> {
    /// Apply only the indexed worker fields to the original canonical schedule.
    fn apply_forecast_patch(&self, snapshots: &ExactForecastSnapshotIndex<'_>) {
        snapshots.apply_to(&mut self.borrow_mut().schedule);
    }

    /// Retain strict source equality including missing, null, fractions and NaN.
    fn stamp_forecast_if_current(&self, captured_revision: Option<Option<f64>>) -> bool {
        let mut original = self.borrow_mut();
        // a changed revision cannot inherit this worker's freshness
        if !same_source_revision(original.schedule.source_updated_at, captured_revision) {
            return false;
        }
        original.forecast_source_updated_at = captured_revision;
        true
    }
}

/// Pair the original live object and its unnormalized source revision.
struct ExactForecastLiveCapture {
    target: Rc<dyn ExactForecastCompletionOwner>,
    source_updated_at: Option<Option<f64>>,
}

/// Hold exact production compute input without live schedule access.
#[must_use = "the exact forecast request carries its single completion receipt"]
pub struct ExactForecastComputeRequest {
    generation: ForecastAsyncGeneration,
    input: ForecastWorkerData,
}

impl ExactForecastComputeRequest {
    /// Move generated and private worker fields separately from the completion receipt.
    pub fn into_parts(self) -> (ForecastWorkerData, ExactForecastCompletionReceipt) {
        (
            self.input,
            ExactForecastCompletionReceipt {
                generation: self.generation,
            },
        )
    }
}

/// Name one move-only completion receipt without exposing generation identity.
#[must_use = "the exact completion receipt must close or hand off the observed request"]
pub struct ExactForecastCompletionReceipt {
    generation: ForecastAsyncGeneration,
}

impl ExactForecastCompletionReceipt {
    /// Bind a settled or unknown observation to the one request that produced it.
    pub fn observe(self, outcome: ExactForecastComputeOutcome) -> ExactForecastComputeCompletion {
        ExactForecastComputeCompletion {
            generation: self.generation,
            outcome,
        }
    }
}

/// Retain the live half on the main owner until the same request is settled.
#[must_use = "the exact live custody must be paired with its compute completion"]
pub struct ExactForecastCompletionCustody {
    captures: Vec<ExactForecastLiveCapture>,
    generation: ForecastAsyncGeneration,
}

impl ExactForecastCompletionCustody {
    /// Check a dispatch's two retained halves without consuming either one.
    pub fn owns_receipt(
        &self,
        state: &ForecastEstimateAsyncState,
        receipt: &ExactForecastCompletionReceipt,
    ) -> bool {
        state.owns_completion(self.generation, receipt.generation)
    }
}

/// Hold both request halves until the caller transfers inert input.
pub struct ExactHeldForecastTask {
    custody: ExactForecastCompletionCustody,
    request: ExactForecastComputeRequest,
}

impl ExactHeldForecastTask {
    /// Separate the input and live halves exactly once.
    pub fn split(self) -> (ExactForecastComputeRequest, ExactForecastCompletionCustody) {
        (self.request, self.custody)
    }
}

/// Report admission, exact input rejection, or one detached request.
pub enum ExactForecastAsyncStart {
    SkippedEmpty,
    Skipped(ForecastEstimateSkipReason),
    RejectedInput(ForecastWorkerRouteIdMismatch),
    Held(ExactHeldForecastTask),
}

/// Preserve terminal outcomes separately from a nonterminal observation.
pub enum ExactForecastComputeOutcome {
    Success(Vec<ExactForecastScheduleSnapshot>),
    Failed(ForecastEstimateComputeFailure),
    Unknown(String),
}

/// Carry a proven terminal result after an unknown observation.
pub enum ExactForecastAuthoritativeOutcome {
    Success(Vec<ExactForecastScheduleSnapshot>),
    Failed(ForecastEstimateComputeFailure),
}

/// Carry an outcome tied to its opaque request generation.
pub struct ExactForecastComputeCompletion {
    generation: ForecastAsyncGeneration,
    outcome: ExactForecastComputeOutcome,
}

/// Preserve both move-only halves on mismatch or unknown status.
pub enum ExactForecastAsyncObservation {
    Terminal(ForecastEstimateAsyncTerminal),
    Quarantined(ExactForecastUnknownCustody),
    Rejected {
        completion: ExactForecastComputeCompletion,
        custody: ExactForecastCompletionCustody,
    },
}

/// Retain active live custody until authoritative output or terminal failure arrives.
#[must_use = "an unknown exact forecast result does not release the active guard"]
pub struct ExactForecastUnknownCustody {
    custody: ExactForecastCompletionCustody,
    generation: ForecastAsyncGeneration,
    reason: String,
}

impl ExactForecastUnknownCustody {
    /// Keep a repeated unknown observation bound to the same active state.
    pub fn belongs_to(&self, state: &ForecastEstimateAsyncState) -> bool {
        state.owns_completion(self.custody.generation, self.generation)
    }

    /// Construct quarantine only from custody validated by the exact owner.
    fn new(custody: ExactForecastCompletionCustody, reason: String) -> Self {
        Self {
            generation: custody.generation,
            custody,
            reason,
        }
    }

    /// Report the original observation without pretending it was a terminal exit.
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// Recover the exact same generation using only authoritative terminal evidence.
    pub fn observe_authoritative(
        self,
        outcome: ExactForecastAuthoritativeOutcome,
    ) -> (
        ExactForecastCompletionCustody,
        ExactForecastComputeCompletion,
    ) {
        let outcome = match outcome {
            ExactForecastAuthoritativeOutcome::Success(snapshots) => {
                ExactForecastComputeOutcome::Success(snapshots)
            }
            ExactForecastAuthoritativeOutcome::Failed(failure) => {
                ExactForecastComputeOutcome::Failed(failure)
            }
        };
        (
            self.custody,
            ExactForecastComputeCompletion {
                generation: self.generation,
                outcome,
            },
        )
    }
}

/// Quarantine a dispatch without manufacturing a terminal result or losing a foreign receipt.
pub fn quarantine_exact_forecast_dispatch(
    state: &ForecastEstimateAsyncState,
    custody: ExactForecastCompletionCustody,
    receipt: ExactForecastCompletionReceipt,
    reason: String,
) -> Result<
    ExactForecastUnknownCustody,
    (
        ExactForecastCompletionCustody,
        ExactForecastCompletionReceipt,
    ),
> {
    // both halves must still match the only active source generation
    if !custody.owns_receipt(state, &receipt) {
        return Err((custody, receipt));
    }
    Ok(ExactForecastUnknownCustody::new(custody, reason))
}

/// Admit one exact detached request and capture source revisions before normalization.
pub fn start_exact_forecast_async(
    state: &mut ForecastEstimateAsyncState,
    live: &[ExactForecastLiveScheduleHandle],
    clock: &mut impl ForecastEstimateAsyncClock,
    private: &mut impl ForecastWorkerPrivateCrossingPort,
) -> ExactForecastAsyncStart {
    start_exact_forecast_for_sources(state, live, clock, private)
}

/// Admit scheduled forecast work for exact producer-owned source handles.
pub fn start_exact_forecast_for_sources(
    state: &mut ForecastEstimateAsyncState,
    live: &[impl ExactForecastLiveSource],
    clock: &mut impl ForecastEstimateAsyncClock,
    private: &mut impl ForecastWorkerPrivateCrossingPort,
) -> ExactForecastAsyncStart {
    let generation = match state.try_admit(live.is_empty(), clock) {
        Ok(generation) => generation,
        Err(ForecastAsyncAdmissionError::Empty) => return ExactForecastAsyncStart::SkippedEmpty,
        Err(ForecastAsyncAdmissionError::Skipped(reason)) => {
            return ExactForecastAsyncStart::Skipped(reason);
        }
    };
    prepare_exact_forecast_request(state, generation, live, private)
}

/// Admit a single public schedule without borrowing the WSF rate guard.
pub fn start_exact_public_forecast_async(
    state: &mut ForecastEstimateAsyncState,
    live: &impl ExactForecastLiveSource,
    private: &mut impl ForecastWorkerPrivateCrossingPort,
) -> ExactForecastAsyncStart {
    start_exact_prechecked_forecast_async(state, std::slice::from_ref(live), private)
}

/// Capture one nonempty batch after its caller has already applied the source cadence.
pub(super) fn start_exact_prechecked_forecast_async(
    state: &mut ForecastEstimateAsyncState,
    live: &[impl ExactForecastLiveSource],
    private: &mut impl ForecastWorkerPrivateCrossingPort,
) -> ExactForecastAsyncStart {
    let generation = match state.try_admit_prechecked(live.is_empty()) {
        Ok(generation) => generation,
        Err(ForecastAsyncAdmissionError::Empty) => return ExactForecastAsyncStart::SkippedEmpty,
        Err(ForecastAsyncAdmissionError::Skipped(reason)) => {
            return ExactForecastAsyncStart::Skipped(reason);
        }
    };
    prepare_exact_forecast_request(state, generation, live, private)
}

/// Freeze original objects and private inputs only after either source owner admits.
fn prepare_exact_forecast_request(
    state: &mut ForecastEstimateAsyncState,
    generation: ForecastAsyncGeneration,
    live: &[impl ExactForecastLiveSource],
    private: &mut impl ForecastWorkerPrivateCrossingPort,
) -> ExactForecastAsyncStart {
    let mut captures = Vec::with_capacity(live.len());
    let mut compute = Vec::with_capacity(live.len());
    let mut private = BoundForecastPrivateCrossings {
        owned: HashMap::new(),
        external: private,
    };
    // retain original objects and read private data only after the start-rate guard
    for (schedule_index, handle) in live.iter().enumerate() {
        let ExactForecastSourceCapture {
            work,
            target,
            owned_private,
        } = handle.capture_forecast_work();
        // do not allocate an overlay for sources that still use external model custody
        if !owned_private.is_empty() {
            private.owned.insert(schedule_index, owned_private);
        }
        captures.push(ExactForecastLiveCapture {
            target,
            source_updated_at: work.source_updated_at,
        });
        compute.push(work);
    }
    let input = match normalize_forecast_work_input(compute, &mut private) {
        Ok(input) => input,
        Err(error) => {
            // a known input rejection ends this admission without undoing its start time
            state.finish(generation);
            return ExactForecastAsyncStart::RejectedInput(error);
        }
    };
    ExactForecastAsyncStart::Held(ExactHeldForecastTask {
        custody: ExactForecastCompletionCustody {
            captures,
            generation,
        },
        request: ExactForecastComputeRequest { generation, input },
    })
}

/// Prefer committed slot-local custody to external model lookup for that occurrence.
struct BoundForecastPrivateCrossings<'a, P> {
    owned: HashMap<usize, HashMap<usize, ForecastWorkerPrivateCrossingObservation>>,
    external: &'a mut P,
}

impl<P: ForecastWorkerPrivateCrossingPort> ForecastWorkerPrivateCrossingPort
    for BoundForecastPrivateCrossings<'_, P>
{
    /// Consume original slot-private data once, retaining the model port for other sources.
    fn observe_private_crossing(
        &mut self,
        identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        self.owned
            .get_mut(&identity.schedule_index)
            .and_then(|slots| slots.remove(&identity.slot_index))
            .unwrap_or_else(|| self.external.observe_private_crossing(identity))
    }
}

/// Settle exactly one original live batch and retain unknown or foreign completion custody.
pub fn complete_exact_forecast_async(
    state: &mut ForecastEstimateAsyncState,
    custody: ExactForecastCompletionCustody,
    completion: ExactForecastComputeCompletion,
) -> ExactForecastAsyncObservation {
    // crossed or foreign halves must not affect cache, cleanup, or either token
    if !state.owns_completion(custody.generation, completion.generation) {
        return ExactForecastAsyncObservation::Rejected {
            completion,
            custody,
        };
    }
    let terminal = match completion.outcome {
        ExactForecastComputeOutcome::Success(snapshots) => {
            ForecastEstimateAsyncTerminal::Completed {
                stamped_schedules: apply_exact_success(&custody.captures, &snapshots),
            }
        }
        ExactForecastComputeOutcome::Failed(failure) => {
            ForecastEstimateAsyncTerminal::Failed(failure)
        }
        ExactForecastComputeOutcome::Unknown(reason) => {
            return ExactForecastAsyncObservation::Quarantined(ExactForecastUnknownCustody::new(
                custody, reason,
            ));
        }
    };
    state.finish(completion.generation);
    ExactForecastAsyncObservation::Terminal(terminal)
}

/// Apply all result fences before evaluating any original-object freshness stamps.
fn apply_exact_success(
    captures: &[ExactForecastLiveCapture],
    snapshots: &[ExactForecastScheduleSnapshot],
) -> usize {
    let snapshots = ExactForecastSnapshotIndex::new(snapshots);
    // merge uses current versus worker revision, not the captured stamp revision
    for capture in captures {
        capture.target.apply_forecast_patch(&snapshots);
    }
    let mut stamped_schedules = 0;
    // stamp uses current versus original capture even if no snapshot matched
    for capture in captures {
        stamped_schedules += usize::from(
            capture
                .target
                .stamp_forecast_if_current(capture.source_updated_at),
        );
    }
    stamped_schedules
}

#[cfg(test)]
#[path = "forecast_exact_async_custody_tests.rs"]
mod tests;
