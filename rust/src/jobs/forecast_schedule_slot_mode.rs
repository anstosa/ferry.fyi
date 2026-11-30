//! Preserve per-slot baseline, demand-candidate, carry, and publication ordering.

use std::future::Future;

/// Exact production demand-shock controls after configuration has been resolved.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastScheduleDemandShockMode {
    Off,
    Shadow,
    On,
}

/// Identify which already-built estimate was published for one completed slot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastScheduleSlotSelection {
    Baseline,
    Candidate,
}

/// Return one move-only selected estimate for caller-owned per-slot publication.
#[derive(Debug, PartialEq)]
pub enum ForecastScheduleSlotModeOutcome<Estimate> {
    SkippedMissingBaseline,
    Published {
        estimate: Estimate,
        selection: ForecastScheduleSlotSelection,
    },
}

/// Preserve phase-specific failures without inventing a candidate fallback.
#[derive(Debug, PartialEq)]
pub enum ForecastScheduleSlotModeError<Baseline, Candidate, Telemetry> {
    Baseline(Baseline),
    Candidate(Candidate),
    CandidateMissing,
    CandidateTelemetry(Telemetry),
}

/// Own one move-only estimate and the next rollover produced by the same build.
pub struct ForecastScheduleSlotBuild<Estimate, Rollover> {
    estimate: Estimate,
    next_rollover_demand: Rollover,
}

impl<Estimate, Rollover> ForecastScheduleSlotBuild<Estimate, Rollover> {
    /// Construct one exact nonempty slot build.
    pub const fn new(estimate: Estimate, next_rollover_demand: Rollover) -> Self {
        Self {
            estimate,
            next_rollover_demand,
        }
    }

    /// Borrow the candidate estimate only for pre-publication telemetry.
    pub const fn estimate(&self) -> &Estimate {
        &self.estimate
    }

    /// Borrow the candidate rollover only for pre-publication telemetry.
    pub const fn next_rollover_demand(&self) -> &Rollover {
        &self.next_rollover_demand
    }

    /// Consume both move-only values when their phase is ready to publish.
    fn into_parts(self) -> (Estimate, Rollover) {
        (self.estimate, self.next_rollover_demand)
    }
}

/// Borrow immutable slot, prior labels, and one phase-private rollover.
pub struct ForecastScheduleSlotBuildCapture<'a, Slot, Label, Rollover> {
    cancelled_run_labels: &'a [Label],
    rollover_demand: &'a Rollover,
    slot: &'a Slot,
}

impl<'a, Slot, Label, Rollover> ForecastScheduleSlotBuildCapture<'a, Slot, Label, Rollover> {
    /// Borrow only labels settled by earlier slots.
    pub const fn cancelled_run_labels(&self) -> &'a [Label] {
        self.cancelled_run_labels
    }

    /// Borrow this phase's independent prior rollover.
    pub const fn rollover_demand(&self) -> &'a Rollover {
        self.rollover_demand
    }

    /// Borrow the original held slot without cloning its crossing fields.
    pub const fn slot(&self) -> &'a Slot {
        self.slot
    }
}

/// Start and settle one asynchronous held slot build exactly once.
pub trait ForecastScheduleSlotBuildPort<Slot, Label, Rollover, Estimate> {
    type Error;
    type BuildFuture<'a>: Future<
        Output = Result<Option<ForecastScheduleSlotBuild<Estimate, Rollover>>, Self::Error>,
    >
    where
        Self: 'a,
        Slot: 'a,
        Label: 'a,
        Rollover: 'a;

    /// Start one build from immutable captured slot state and await its result.
    fn build<'a>(
        &'a mut self,
        capture: ForecastScheduleSlotBuildCapture<'a, Slot, Label, Rollover>,
    ) -> Self::BuildFuture<'a>
    where
        Slot: 'a,
        Label: 'a,
        Rollover: 'a;
}

/// Record candidate telemetry before any private carry or public slot mutation.
pub trait ForecastScheduleCandidateTelemetry<Estimate, Rollover> {
    type Error;

    /// Inspect the complete candidate while it is still privately held.
    fn record_candidate(
        &mut self,
        candidate: &ForecastScheduleSlotBuild<Estimate, Rollover>,
    ) -> Result<(), Self::Error>;
}

/// Retain baseline and candidate carry independently across an ordered slot stream.
pub struct ForecastScheduleSlotModeState<Rollover, Label> {
    baseline_rollover_demand: Rollover,
    candidate_rollover_demand: Rollover,
    cancelled_run_labels: Vec<Label>,
}

impl<Rollover, Label> ForecastScheduleSlotModeState<Rollover, Label> {
    /// Construct one exact pre-slot carry state without copying slot fields.
    pub const fn new(
        baseline_rollover_demand: Rollover,
        candidate_rollover_demand: Rollover,
        cancelled_run_labels: Vec<Label>,
    ) -> Self {
        Self {
            baseline_rollover_demand,
            candidate_rollover_demand,
            cancelled_run_labels,
        }
    }

    /// Borrow the carry advanced by every successful baseline build.
    pub const fn baseline_rollover_demand(&self) -> &Rollover {
        &self.baseline_rollover_demand
    }

    /// Borrow the private carry advanced only by successful enabled candidates.
    pub const fn candidate_rollover_demand(&self) -> &Rollover {
        &self.candidate_rollover_demand
    }

    /// Borrow labels published by earlier completed cancelled slots.
    pub fn cancelled_run_labels(&self) -> &[Label] {
        &self.cancelled_run_labels
    }
}

/// Run one held slot through baseline, optional lazy candidate, and final publication.
pub async fn run_forecast_schedule_slot_mode<
    Slot,
    Label,
    Rollover,
    Estimate,
    Baseline,
    Candidate,
    Telemetry,
    Cancellation,
>(
    state: &mut ForecastScheduleSlotModeState<Rollover, Label>,
    mode: ForecastScheduleDemandShockMode,
    slot: &Slot,
    cancelled_label: Cancellation,
    baseline: &mut Baseline,
    candidate: &mut Candidate,
    telemetry: &mut Telemetry,
) -> Result<
    ForecastScheduleSlotModeOutcome<Estimate>,
    ForecastScheduleSlotModeError<Baseline::Error, Candidate::Error, Telemetry::Error>,
>
where
    Baseline: ForecastScheduleSlotBuildPort<Slot, Label, Rollover, Estimate>,
    Candidate: ForecastScheduleSlotBuildPort<Slot, Label, Rollover, Estimate>,
    Telemetry: ForecastScheduleCandidateTelemetry<Estimate, Rollover>,
    Cancellation: FnOnce() -> Option<Label>,
{
    let baseline_result = baseline
        .build(ForecastScheduleSlotBuildCapture {
            cancelled_run_labels: &state.cancelled_run_labels,
            rollover_demand: &state.baseline_rollover_demand,
            slot,
        })
        .await
        .map_err(ForecastScheduleSlotModeError::Baseline)?;
    // an absent baseline advances no carry and starts no candidate work
    let Some(baseline_result) = baseline_result else {
        return Ok(ForecastScheduleSlotModeOutcome::SkippedMissingBaseline);
    };
    let (baseline_estimate, next_baseline_rollover) = baseline_result.into_parts();
    state.baseline_rollover_demand = next_baseline_rollover;
    // match mode once so off returns before candidate construction
    let enabled_selection = match mode {
        ForecastScheduleDemandShockMode::Off => {
            return Ok(publish_slot(
                state,
                cancelled_label,
                baseline_estimate,
                ForecastScheduleSlotSelection::Baseline,
            ));
        }
        ForecastScheduleDemandShockMode::Shadow => ForecastScheduleSlotSelection::Baseline,
        ForecastScheduleDemandShockMode::On => ForecastScheduleSlotSelection::Candidate,
    };
    let candidate_result = candidate
        .build(ForecastScheduleSlotBuildCapture {
            cancelled_run_labels: &state.cancelled_run_labels,
            rollover_demand: &state.candidate_rollover_demand,
            slot,
        })
        .await
        .map_err(ForecastScheduleSlotModeError::Candidate)?
        .ok_or(ForecastScheduleSlotModeError::CandidateMissing)?;
    telemetry
        .record_candidate(&candidate_result)
        .map_err(ForecastScheduleSlotModeError::CandidateTelemetry)?;
    let (candidate_estimate, next_candidate_rollover) = candidate_result.into_parts();
    state.candidate_rollover_demand = next_candidate_rollover;
    // shadow retains baseline publication while on selects the held candidate
    let selected = match enabled_selection {
        ForecastScheduleSlotSelection::Baseline => baseline_estimate,
        ForecastScheduleSlotSelection::Candidate => candidate_estimate,
    };
    Ok(publish_slot(
        state,
        cancelled_label,
        selected,
        enabled_selection,
    ))
}

/// Append one lazily formatted cancellation and return one move-only estimate.
fn publish_slot<Rollover, Label, Estimate, Cancellation>(
    state: &mut ForecastScheduleSlotModeState<Rollover, Label>,
    cancelled_label: Cancellation,
    estimate: Estimate,
    selection: ForecastScheduleSlotSelection,
) -> ForecastScheduleSlotModeOutcome<Estimate>
where
    Cancellation: FnOnce() -> Option<Label>,
{
    // only successfully completed slots expose their current cancellation to later slots
    if let Some(label) = cancelled_label() {
        state.cancelled_run_labels.push(label);
    }
    ForecastScheduleSlotModeOutcome::Published {
        estimate,
        selection,
    }
}
