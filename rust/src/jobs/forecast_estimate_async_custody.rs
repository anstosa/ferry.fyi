//! move-only custody for detached production forecast compute requests

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::forecast_estimate_refresh::{
    FORECAST_ESTIMATE_REFRESH_INTERVAL_MS, ForecastEstimateRuntime, ForecastEstimateSkipReason,
    ForecastSchedule, ForecastScheduleSnapshot, ForecastWorkerResult,
};

/// Supply the source wall clock only after empty and overlap checks pass.
pub trait ForecastEstimateAsyncClock {
    /// Read one admission clock sample in epoch milliseconds.
    fn now_epoch_milliseconds(&mut self) -> i64;
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct ForecastAsyncGeneration {
    sequence: u64,
    state_id: u64,
}

/// Distinguish empty input from source-compatible guarded admission skips.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ForecastAsyncAdmissionError {
    Empty,
    Skipped(ForecastEstimateSkipReason),
}

static NEXT_FORECAST_ASYNC_STATE_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_FORECAST_LIVE_ID: AtomicU64 = AtomicU64::new(1);

/// Track exactly one detached task and the last admitted start time.
pub struct ForecastEstimateAsyncState {
    active: Option<ForecastAsyncGeneration>,
    last_started_at_ms: i64,
    next_generation: u64,
    state_id: u64,
}

impl ForecastEstimateAsyncState {
    /// Construct the source's empty promise guard and zero start time.
    pub fn new() -> Self {
        Self {
            active: None,
            last_started_at_ms: 0,
            next_generation: 1,
            state_id: next_forecast_async_state_id(),
        }
    }

    /// Report whether one detached task still owns completion custody.
    pub const fn is_in_flight(&self) -> bool {
        self.active.is_some()
    }

    /// Expose the last admitted start without granting finish authority.
    pub const fn last_started_at_ms(&self) -> i64 {
        self.last_started_at_ms
    }

    /// Apply source-ordered admission and reserve one opaque generation.
    pub(super) fn try_admit(
        &mut self,
        is_empty: bool,
        clock: &mut impl ForecastEstimateAsyncClock,
    ) -> Result<ForecastAsyncGeneration, ForecastAsyncAdmissionError> {
        // empty output returns before overlap inspection or wall-clock work
        if is_empty {
            return Err(ForecastAsyncAdmissionError::Empty);
        }
        // one active detached promise blocks every later admission before the clock
        if self.active.is_some() {
            return Err(ForecastAsyncAdmissionError::Skipped(
                ForecastEstimateSkipReason::InFlight,
            ));
        }
        let now_ms = clock.now_epoch_milliseconds();
        // clock rollback and every strictly sub-five-minute start remain recent
        if i128::from(now_ms) - i128::from(self.last_started_at_ms)
            < i128::from(FORECAST_ESTIMATE_REFRESH_INTERVAL_MS)
        {
            return Err(ForecastAsyncAdmissionError::Skipped(
                ForecastEstimateSkipReason::Recent,
            ));
        }
        let generation = self.reserve();
        self.last_started_at_ms = now_ms;
        Ok(generation)
    }

    /// Reserve one externally cadence-checked request without reading another clock.
    pub(super) fn try_admit_prechecked(
        &mut self,
        is_empty: bool,
    ) -> Result<ForecastAsyncGeneration, ForecastAsyncAdmissionError> {
        // an empty external result cannot acquire completion authority
        if is_empty {
            return Err(ForecastAsyncAdmissionError::Empty);
        }
        // the external owner performed cadence checks before reaching this state
        if self.active.is_some() {
            return Err(ForecastAsyncAdmissionError::Skipped(
                ForecastEstimateSkipReason::InFlight,
            ));
        }
        Ok(self.reserve())
    }

    /// Preserve focused single-key unit coverage over the shared prechecked guard.
    #[cfg(test)]
    pub(super) fn try_admit_public(
        &mut self,
    ) -> Result<ForecastAsyncGeneration, ForecastEstimateSkipReason> {
        match self.try_admit_prechecked(false) {
            Ok(generation) => Ok(generation),
            Err(ForecastAsyncAdmissionError::Skipped(reason)) => Err(reason),
            Err(ForecastAsyncAdmissionError::Empty) => {
                unreachable!("a single public schedule cannot be empty")
            }
        }
    }

    /// Confirm capture, completion and active state share exact generation custody.
    pub(super) fn owns_completion(
        &self,
        capture: ForecastAsyncGeneration,
        completion: ForecastAsyncGeneration,
    ) -> bool {
        capture == completion
            && completion.state_id == self.state_id
            && self.active == Some(completion)
    }

    /// Release only the exact active generation owned by this state.
    pub(super) fn finish(&mut self, generation: ForecastAsyncGeneration) {
        // a stale or foreign generation cannot clear current completion custody
        if generation.state_id == self.state_id && self.active == Some(generation) {
            self.active = None;
        }
    }

    /// Reserve one state-bound generation after all admission checks pass.
    fn reserve(&mut self) -> ForecastAsyncGeneration {
        let generation = ForecastAsyncGeneration {
            sequence: self.next_generation,
            state_id: self.state_id,
        };
        self.next_generation = self
            .next_generation
            .checked_add(1)
            .expect("forecast async generation space exhausted");
        self.active = Some(generation);
        generation
    }
}

impl Default for ForecastEstimateAsyncState {
    /// Preserve explicit fresh-state construction.
    fn default() -> Self {
        Self::new()
    }
}

/// Carry stable same-object identity and shared main-process live custody.
pub struct ForecastLiveScheduleHandle<Estimate, Tide, Weather> {
    identity: u64,
    schedule: Rc<RefCell<ForecastSchedule<Estimate, Tide, Weather>>>,
}

impl<Estimate, Tide, Weather> Clone for ForecastLiveScheduleHandle<Estimate, Tide, Weather> {
    /// Clone only the same live object reference and stable identity.
    fn clone(&self) -> Self {
        Self {
            identity: self.identity,
            schedule: self.schedule.clone(),
        }
    }
}

impl<Estimate, Tide, Weather> ForecastLiveScheduleHandle<Estimate, Tide, Weather> {
    /// Bind one live schedule object to a process-unique stable identity.
    pub fn new(schedule: ForecastSchedule<Estimate, Tide, Weather>) -> Self {
        Self {
            identity: next_forecast_live_id(),
            schedule: Rc::new(RefCell::new(schedule)),
        }
    }

    /// Read the same live object without exposing its identity token.
    pub fn read<R>(
        &self,
        inspect: impl FnOnce(&ForecastSchedule<Estimate, Tide, Weather>) -> R,
    ) -> R {
        inspect(&self.schedule.borrow())
    }

    /// Mutate the same live object while retaining its stable identity.
    pub fn mutate_same_object<R>(
        &self,
        mutate: impl FnOnce(&mut ForecastSchedule<Estimate, Tide, Weather>) -> R,
    ) -> R {
        mutate(&mut self.schedule.borrow_mut())
    }
}

struct ForecastLiveCapture<Estimate, Tide, Weather> {
    handle: ForecastLiveScheduleHandle<Estimate, Tide, Weather>,
    source_updated_at: Option<i64>,
}

/// Hold an inert production-worker input projection and its opaque generation.
#[must_use = "a held forecast compute request must mint one matching completion"]
pub struct ForecastEstimateComputeRequest<Estimate, Tide, Weather> {
    generation: ForecastAsyncGeneration,
    schedules: Vec<ForecastSchedule<Estimate, Tide, Weather>>,
}

impl<Estimate, Tide, Weather> ForecastEstimateComputeRequest<Estimate, Tide, Weather> {
    /// Identify the only runtime represented by this held asynchronous request.
    pub const fn runtime(&self) -> ForecastEstimateRuntime {
        ForecastEstimateRuntime::ProductionWorker
    }

    /// Borrow the captured compute projection without live-cache mutation authority.
    pub fn schedules(&self) -> &[ForecastSchedule<Estimate, Tide, Weather>] {
        &self.schedules
    }

    /// Consume this exact request into one state-bound observed completion.
    pub fn observe(
        self,
        outcome: ForecastEstimateComputeOutcome<Estimate, Tide, Weather>,
    ) -> ForecastEstimateComputeCompletion<Estimate, Tide, Weather> {
        ForecastEstimateComputeCompletion {
            generation: self.generation,
            outcome,
        }
    }
}

/// Retain original live object references separately from worker-bound input.
#[must_use = "live completion custody must be paired with its exact compute completion"]
pub struct ForecastEstimateCompletionCustody<Estimate, Tide, Weather> {
    captures: Vec<ForecastLiveCapture<Estimate, Tide, Weather>>,
    generation: ForecastAsyncGeneration,
}

/// Hold both sides until an adapter deliberately separates worker input from live custody.
pub struct HeldForecastEstimateAsyncTask<Estimate, Tide, Weather> {
    custody: ForecastEstimateCompletionCustody<Estimate, Tide, Weather>,
    request: ForecastEstimateComputeRequest<Estimate, Tide, Weather>,
}

impl<Estimate, Tide, Weather> HeldForecastEstimateAsyncTask<Estimate, Tide, Weather> {
    /// Separate inert compute input from main-process original-object custody exactly once.
    pub fn split(
        self,
    ) -> (
        ForecastEstimateComputeRequest<Estimate, Tide, Weather>,
        ForecastEstimateCompletionCustody<Estimate, Tide, Weather>,
    ) {
        (self.request, self.custody)
    }
}

/// Return source admission skips or one held detached production task.
pub enum ForecastEstimateAsyncStart<Estimate, Tide, Weather> {
    SkippedEmpty,
    Skipped(ForecastEstimateSkipReason),
    Held(HeldForecastEstimateAsyncTask<Estimate, Tide, Weather>),
}

/// Keep worker failure classes visible without retrying or inventing fallback compute.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ForecastEstimateComputeFailure {
    Worker(String),
    MissingResponse { exit_code: i32 },
}

/// Supply one already-observed worker outcome without spawning a process.
pub enum ForecastEstimateComputeOutcome<Estimate, Tide, Weather> {
    Success(ForecastWorkerResult<Estimate, Tide, Weather>),
    Failed(ForecastEstimateComputeFailure),
    Unknown(String),
}

/// Supply only a later authoritative worker response or proven terminal exit.
pub enum ForecastEstimateAuthoritativeOutcome<Estimate, Tide, Weather> {
    Success(ForecastWorkerResult<Estimate, Tide, Weather>),
    Failed(ForecastEstimateComputeFailure),
}

/// Bind one worker result to the exact request that produced it.
pub struct ForecastEstimateComputeCompletion<Estimate, Tide, Weather> {
    generation: ForecastAsyncGeneration,
    outcome: ForecastEstimateComputeOutcome<Estimate, Tide, Weather>,
}

/// Return a terminal best-effort result with no future effect authority.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ForecastEstimateAsyncTerminal {
    Completed { stamped_schedules: usize },
    Failed(ForecastEstimateComputeFailure),
}

/// Preserve both move-only halves when state or generation identity does not match.
pub enum ForecastEstimateAsyncObservation<Estimate, Tide, Weather> {
    Terminal(ForecastEstimateAsyncTerminal),
    Quarantined(ForecastEstimateUnknownCustody<Estimate, Tide, Weather>),
    Rejected {
        completion: ForecastEstimateComputeCompletion<Estimate, Tide, Weather>,
        custody: ForecastEstimateCompletionCustody<Estimate, Tide, Weather>,
    },
}

/// Retain exact live custody and generation after a nonterminal unknown observation.
#[must_use = "unknown forecast completion remains active until authoritative terminal proof"]
pub struct ForecastEstimateUnknownCustody<Estimate, Tide, Weather> {
    custody: ForecastEstimateCompletionCustody<Estimate, Tide, Weather>,
    generation: ForecastAsyncGeneration,
    reason: String,
}

impl<Estimate, Tide, Weather> ForecastEstimateUnknownCustody<Estimate, Tide, Weather> {
    /// Borrow the raw nonterminal observation without relabeling it as worker exit.
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// Bind later authoritative terminal proof to the same exact generation and custody.
    pub fn observe_authoritative(
        self,
        outcome: ForecastEstimateAuthoritativeOutcome<Estimate, Tide, Weather>,
    ) -> (
        ForecastEstimateCompletionCustody<Estimate, Tide, Weather>,
        ForecastEstimateComputeCompletion<Estimate, Tide, Weather>,
    ) {
        let outcome = match outcome {
            ForecastEstimateAuthoritativeOutcome::Success(worker) => {
                ForecastEstimateComputeOutcome::Success(worker)
            }
            ForecastEstimateAuthoritativeOutcome::Failed(failure) => {
                ForecastEstimateComputeOutcome::Failed(failure)
            }
        };
        (
            self.custody,
            ForecastEstimateComputeCompletion {
                generation: self.generation,
                outcome,
            },
        )
    }
}

/// Apply empty, overlap and exact five-minute start-rate admission before capture.
pub fn start_forecast_estimate_async<Estimate: Clone, Tide: Clone, Weather: Clone>(
    state: &mut ForecastEstimateAsyncState,
    schedules: &[ForecastLiveScheduleHandle<Estimate, Tide, Weather>],
    clock: &mut impl ForecastEstimateAsyncClock,
) -> ForecastEstimateAsyncStart<Estimate, Tide, Weather> {
    // map shared admission back to the original public start result
    let generation = match state.try_admit(schedules.is_empty(), clock) {
        Ok(generation) => generation,
        Err(ForecastAsyncAdmissionError::Empty) => {
            return ForecastEstimateAsyncStart::SkippedEmpty;
        }
        Err(ForecastAsyncAdmissionError::Skipped(reason)) => {
            return ForecastEstimateAsyncStart::Skipped(reason);
        }
    };
    let mut captures = Vec::with_capacity(schedules.len());
    let mut compute_schedules = Vec::with_capacity(schedules.len());
    // capture each same live object, revision and inert worker projection at admission
    for handle in schedules {
        let schedule = handle.schedule.borrow();
        captures.push(ForecastLiveCapture {
            handle: handle.clone(),
            source_updated_at: schedule.source_updated_at,
        });
        compute_schedules.push(schedule.clone());
    }
    ForecastEstimateAsyncStart::Held(HeldForecastEstimateAsyncTask {
        custody: ForecastEstimateCompletionCustody {
            captures,
            generation,
        },
        request: ForecastEstimateComputeRequest {
            generation,
            schedules: compute_schedules,
        },
    })
}

/// Observe one exact detached completion, merge safely, stamp, and release its guard.
pub fn complete_forecast_estimate_async<Estimate: Clone, Tide: Clone, Weather: Clone>(
    state: &mut ForecastEstimateAsyncState,
    custody: ForecastEstimateCompletionCustody<Estimate, Tide, Weather>,
    completion: ForecastEstimateComputeCompletion<Estimate, Tide, Weather>,
) -> ForecastEstimateAsyncObservation<Estimate, Tide, Weather> {
    let owns = state.owns_completion(custody.generation, completion.generation);
    // wrong state or crossed task halves preserve all exact completion custody
    if !owns {
        return ForecastEstimateAsyncObservation::Rejected {
            completion,
            custody,
        };
    }
    let terminal = match completion.outcome {
        ForecastEstimateComputeOutcome::Success(worker) => {
            let stamped_schedules = apply_success(&custody.captures, &worker.snapshots);
            ForecastEstimateAsyncTerminal::Completed { stamped_schedules }
        }
        ForecastEstimateComputeOutcome::Failed(failure) => {
            ForecastEstimateAsyncTerminal::Failed(failure)
        }
        ForecastEstimateComputeOutcome::Unknown(reason) => {
            return ForecastEstimateAsyncObservation::Quarantined(ForecastEstimateUnknownCustody {
                generation: completion.generation,
                custody,
                reason,
            });
        }
    };
    state.finish(completion.generation);
    ForecastEstimateAsyncObservation::Terminal(terminal)
}

/// Merge last duplicate snapshots into unchanged original objects and stamp success.
fn apply_success<Estimate: Clone, Tide: Clone, Weather: Clone>(
    captures: &[ForecastLiveCapture<Estimate, Tide, Weather>],
    snapshots: &[ForecastScheduleSnapshot<Estimate, Tide, Weather>],
) -> usize {
    let mut snapshots_by_key = HashMap::with_capacity(snapshots.len());
    // JavaScript Map construction keeps the last duplicate schedule key
    for snapshot in snapshots {
        snapshots_by_key.insert(snapshot.key.as_str(), snapshot);
    }
    let mut stamped_schedules = 0;
    // completion mutates only each originally captured same object
    for capture in captures {
        let mut schedule = capture.handle.schedule.borrow_mut();
        // a changed source revision fences both merge and successful stamp on this same object
        if schedule.source_updated_at != capture.source_updated_at {
            continue;
        }
        // an omitted worker schedule still reaches the source's successful revision stamp
        if let Some(snapshot) = snapshots_by_key.get(schedule.key.as_str())
            && snapshot.source_updated_at == schedule.source_updated_at
        {
            let mut slots_by_time = HashMap::with_capacity(snapshot.slots.len());
            // JavaScript Map construction keeps the last duplicate sailing time
            for slot in &snapshot.slots {
                slots_by_time.insert(slot.time, slot);
            }
            // only the three forecast-owned fields replace matching live sailing fields
            for slot in &mut schedule.slots {
                if let Some(snapshot_slot) = slots_by_time.get(&slot.time) {
                    slot.forecast = snapshot_slot.forecast.clone();
                }
            }
        }
        schedule.forecast_source_updated_at = capture.source_updated_at;
        stamped_schedules += 1;
    }
    stamped_schedules
}

/// Allocate a state identity without wrapping after caught exhaustion.
fn next_forecast_async_state_id() -> u64 {
    NEXT_FORECAST_ASYNC_STATE_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(1)
        })
        .expect("forecast async state id space exhausted")
}

/// Allocate one stable live object identity without wraparound reuse.
fn next_forecast_live_id() -> u64 {
    NEXT_FORECAST_LIVE_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(1)
        })
        .expect("forecast live schedule id space exhausted")
}

#[cfg(test)]
#[path = "forecast_estimate_async_custody_tests.rs"]
mod tests;
