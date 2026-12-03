//! compose indexed historical preparation with one asynchronous scheduled slot mode

use std::{cell::Cell, future::Future, marker::PhantomData, pin::Pin};

use crate::jobs::{
    forecast_demand_shock_adjustment::DemandShockAdjustmentHistory,
    forecast_demand_shock_cohorts::DemandShockCohortCalendarPort,
    forecast_demand_shock_signal::ForecastDemandShockPow2Port,
    forecast_historical_candidate_composition::ForecastHistoricalCandidateEstimate,
    forecast_historical_sample_preparation::{
        ForecastHistoricalSamplePreparationError, ForecastHistoricalWeightProjection,
    },
    forecast_historical_scheduled_pair::{
        ForecastHistoricalScheduledCandidate, ForecastHistoricalScheduledPairError,
        ForecastHistoricalScheduledPairInput, prepare_historical_scheduled_pair,
    },
    forecast_schedule_slot_mode::{
        ForecastScheduleCandidateTelemetry, ForecastScheduleDemandShockMode,
        ForecastScheduleSlotBuild, ForecastScheduleSlotBuildCapture, ForecastScheduleSlotBuildPort,
        ForecastScheduleSlotModeError, ForecastScheduleSlotModeOutcome,
        ForecastScheduleSlotModeState, run_forecast_schedule_slot_mode,
    },
};

/// Borrow one held slot build with its exact optional historical estimate.
pub struct ForecastScheduleHistoricalBuildCapture<'a, Slot, Label, Rollover> {
    cancelled_run_labels: &'a [Label],
    historical: Option<&'a ForecastHistoricalCandidateEstimate>,
    rollover_demand: &'a Rollover,
    slot: &'a Slot,
}

impl<'a, Slot, Label, Rollover> ForecastScheduleHistoricalBuildCapture<'a, Slot, Label, Rollover> {
    /// Borrow labels settled by earlier successfully published slots.
    pub const fn cancelled_run_labels(&self) -> &'a [Label] {
        self.cancelled_run_labels
    }

    /// Borrow the prepared baseline or explicit candidate historical estimate.
    pub const fn historical(&self) -> Option<&'a ForecastHistoricalCandidateEstimate> {
        self.historical
    }

    /// Borrow this phase's independent prior rollover.
    pub const fn rollover_demand(&self) -> &'a Rollover {
        self.rollover_demand
    }

    /// Borrow the original held slot without copying its crossing fields.
    pub const fn slot(&self) -> &'a Slot {
        self.slot
    }
}

/// Build a held slot from the exact optional history prepared for that phase.
pub trait ForecastScheduleHistoricalBuildPort<Slot, Label, Rollover, Estimate> {
    type Error;
    type BuildFuture<'a>: Future<
        Output = Result<Option<ForecastScheduleSlotBuild<Estimate, Rollover>>, Self::Error>,
    >
    where
        Self: 'a,
        Slot: 'a,
        Label: 'a,
        Rollover: 'a;

    /// Start one build and await its complete held result.
    fn build<'a>(
        &'a mut self,
        capture: ForecastScheduleHistoricalBuildCapture<'a, Slot, Label, Rollover>,
    ) -> Self::BuildFuture<'a>
    where
        Slot: 'a,
        Label: 'a,
        Rollover: 'a;
}

/// Record the candidate build with the exact historical evidence passed into it.
pub trait ForecastScheduleHistoricalCandidateTelemetry<Estimate, Rollover> {
    type Error;

    /// Observe candidate history, estimate and next carry before publication.
    fn record_candidate(
        &mut self,
        historical: Option<&ForecastHistoricalCandidateEstimate>,
        candidate: &ForecastScheduleSlotBuild<Estimate, Rollover>,
    ) -> Result<(), Self::Error>;
}

/// Identify an impossible repeated or missing internal phase transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastScheduleHistoricalSlotStateError {
    CandidateAlreadyStarted,
    CandidateBuildMissing,
    CandidateTelemetryMissing,
}

/// Preserve historical, baseline, candidate, state and telemetry failures separately.
#[derive(Debug, PartialEq)]
pub enum ForecastScheduleHistoricalSlotError<Historical, Baseline, Candidate, Telemetry> {
    HistoricalPreparation(Historical),
    Baseline(Baseline),
    CandidateHistorical(Historical),
    Candidate(Candidate),
    State(ForecastScheduleHistoricalSlotStateError),
    CandidateTelemetry(Telemetry),
}

/// Distinguish candidate history, build and adapter-state failures.
enum CandidateAdapterError<H, E> {
    Historical(H),
    Build(E),
    AlreadyStarted,
}

/// Distinguish telemetry rejection from missing candidate evidence.
enum TelemetryAdapterError<E> {
    Record(E),
    EvidenceMissing,
}

/// Own the optional baseline history until its one held build settles.
struct BaselineAdapter<'a, B> {
    builder: &'a mut B,
    historical: Option<ForecastHistoricalCandidateEstimate>,
}

impl<Slot, Label, Rollover, Estimate, B>
    ForecastScheduleSlotBuildPort<Slot, Label, Rollover, Estimate> for BaselineAdapter<'_, B>
where
    B: ForecastScheduleHistoricalBuildPort<Slot, Label, Rollover, Estimate>,
{
    type Error = B::Error;
    type BuildFuture<'a>
        = B::BuildFuture<'a>
    where
        Self: 'a,
        Slot: 'a,
        Label: 'a,
        Rollover: 'a;

    /// Pass baseline history into exactly one inner held build.
    fn build<'a>(
        &'a mut self,
        capture: ForecastScheduleSlotBuildCapture<'a, Slot, Label, Rollover>,
    ) -> Self::BuildFuture<'a>
    where
        Slot: 'a,
        Label: 'a,
        Rollover: 'a,
    {
        self.builder.build(ForecastScheduleHistoricalBuildCapture {
            cancelled_run_labels: capture.cancelled_run_labels(),
            historical: self.historical.as_ref(),
            rollover_demand: capture.rollover_demand(),
            slot: capture.slot(),
        })
    }
}

/// Retain one lazy candidate request until enabled mode asks for its build.
struct CandidateRequest<'r, 'p, 'h, 'i, I> {
    continuation: Option<ForecastHistoricalScheduledCandidate<'r, 'p>>,
    history: DemandShockAdjustmentHistory<'h, 'i, I>,
}

/// Evaluate candidate history lazily and pass it into one held candidate build.
struct CandidateAdapter<'a, 'r, 'p, 'h, 'i, I, B, C, W, Q> {
    builder: &'a mut B,
    calendar: &'a mut C,
    evidence: &'a Cell<Option<Option<ForecastHistoricalCandidateEstimate>>>,
    pow2: &'a mut W,
    request: Option<CandidateRequest<'r, 'p, 'h, 'i, I>>,
    weight_error: PhantomData<fn() -> Q>,
}

/// Widen the candidate's impossible weight error into the baseline error domain.
fn widen_candidate_error<C, Q>(
    error: ForecastHistoricalScheduledPairError<C>,
) -> ForecastHistoricalScheduledPairError<C, Q> {
    // candidate composition cannot contain a baseline weight projection
    match error {
        ForecastHistoricalScheduledPairError::WeightProjection(
            ForecastHistoricalSamplePreparationError::WeightProjection { source, .. },
        ) => match source {},
        ForecastHistoricalScheduledPairError::Composition(error) => {
            ForecastHistoricalScheduledPairError::Composition(error)
        }
        ForecastHistoricalScheduledPairError::PreparedEstimateMissing => {
            ForecastHistoricalScheduledPairError::PreparedEstimateMissing
        }
    }
}

impl<Slot, Label, Rollover, Estimate, I, B, C, W, Q>
    ForecastScheduleSlotBuildPort<Slot, Label, Rollover, Estimate>
    for CandidateAdapter<'_, '_, '_, '_, '_, I, B, C, W, Q>
where
    B: ForecastScheduleHistoricalBuildPort<Slot, Label, Rollover, Estimate>,
    C: DemandShockCohortCalendarPort<Identity = I>,
    W: ForecastDemandShockPow2Port,
    I: Eq,
{
    type Error = CandidateAdapterError<ForecastHistoricalScheduledPairError<C::Error, Q>, B::Error>;
    type BuildFuture<'a>
        = Pin<
        Box<
            dyn Future<
                    Output = Result<
                        Option<ForecastScheduleSlotBuild<Estimate, Rollover>>,
                        Self::Error,
                    >,
                > + 'a,
        >,
    >
    where
        Self: 'a,
        Slot: 'a,
        Label: 'a,
        Rollover: 'a;

    /// Evaluate and build the candidate only after enabled mode requests it.
    fn build<'a>(
        &'a mut self,
        capture: ForecastScheduleSlotBuildCapture<'a, Slot, Label, Rollover>,
    ) -> Self::BuildFuture<'a>
    where
        Slot: 'a,
        Label: 'a,
        Rollover: 'a,
    {
        let Some(request) = self.request.take() else {
            return Box::pin(async { Err(CandidateAdapterError::AlreadyStarted) });
        };
        Box::pin(async move {
            let historical = match request.continuation {
                Some(continuation) => Some(
                    continuation
                        .estimate(request.history, self.calendar, self.pow2)
                        .map_err(widen_candidate_error)
                        .map_err(CandidateAdapterError::Historical)?,
                ),
                None => None,
            };
            let built = self
                .builder
                .build(ForecastScheduleHistoricalBuildCapture {
                    cancelled_run_labels: capture.cancelled_run_labels(),
                    historical: historical.as_ref(),
                    rollover_demand: capture.rollover_demand(),
                    slot: capture.slot(),
                })
                .await
                .map_err(CandidateAdapterError::Build)?;
            // only a complete candidate build can supply telemetry evidence
            if built.is_some() {
                self.evidence.set(Some(historical));
            }
            Ok(built)
        })
    }
}

/// Bridge exact candidate history into the accepted telemetry phase.
struct TelemetryAdapter<'a, T> {
    evidence: &'a Cell<Option<Option<ForecastHistoricalCandidateEstimate>>>,
    telemetry: &'a mut T,
}

impl<Estimate, Rollover, T> ForecastScheduleCandidateTelemetry<Estimate, Rollover>
    for TelemetryAdapter<'_, T>
where
    T: ForecastScheduleHistoricalCandidateTelemetry<Estimate, Rollover>,
{
    type Error = TelemetryAdapterError<T::Error>;

    /// Record one candidate only with evidence from the same completed build.
    fn record_candidate(
        &mut self,
        candidate: &ForecastScheduleSlotBuild<Estimate, Rollover>,
    ) -> Result<(), Self::Error> {
        let Some(historical) = self.evidence.take() else {
            return Err(TelemetryAdapterError::EvidenceMissing);
        };
        self.telemetry
            .record_candidate(historical.as_ref(), candidate)
            .map_err(TelemetryAdapterError::Record)
    }
}

/// Map private adapter failures into stable public phase classes.
fn map_slot_error<H, B, C, T>(
    error: ForecastScheduleSlotModeError<B, CandidateAdapterError<H, C>, TelemetryAdapterError<T>>,
) -> ForecastScheduleHistoricalSlotError<H, B, C, T> {
    match error {
        ForecastScheduleSlotModeError::Baseline(error) => {
            ForecastScheduleHistoricalSlotError::Baseline(error)
        }
        ForecastScheduleSlotModeError::Candidate(CandidateAdapterError::Historical(error)) => {
            ForecastScheduleHistoricalSlotError::CandidateHistorical(error)
        }
        ForecastScheduleSlotModeError::Candidate(CandidateAdapterError::Build(error)) => {
            ForecastScheduleHistoricalSlotError::Candidate(error)
        }
        ForecastScheduleSlotModeError::Candidate(CandidateAdapterError::AlreadyStarted) => {
            ForecastScheduleHistoricalSlotError::State(
                ForecastScheduleHistoricalSlotStateError::CandidateAlreadyStarted,
            )
        }
        ForecastScheduleSlotModeError::CandidateMissing => {
            ForecastScheduleHistoricalSlotError::State(
                ForecastScheduleHistoricalSlotStateError::CandidateBuildMissing,
            )
        }
        ForecastScheduleSlotModeError::CandidateTelemetry(TelemetryAdapterError::Record(error)) => {
            ForecastScheduleHistoricalSlotError::CandidateTelemetry(error)
        }
        ForecastScheduleSlotModeError::CandidateTelemetry(
            TelemetryAdapterError::EvidenceMissing,
        ) => ForecastScheduleHistoricalSlotError::State(
            ForecastScheduleHistoricalSlotStateError::CandidateTelemetryMissing,
        ),
    }
}

/// Prepare one indexed historical pair before running its held asynchronous slot mode.
#[allow(clippy::too_many_arguments)]
pub async fn run_forecast_schedule_historical_slot<
    'a,
    'r,
    'p,
    'h,
    'i,
    I,
    Slot,
    Label,
    Rollover,
    Estimate,
    Q,
    C,
    W,
    Baseline,
    Candidate,
    Telemetry,
    Cancellation,
>(
    state: &mut ForecastScheduleSlotModeState<Rollover, Label>,
    mode: ForecastScheduleDemandShockMode,
    slot: &Slot,
    cancelled_label: Cancellation,
    historical_input: ForecastHistoricalScheduledPairInput<'a, 'r, 'p>,
    candidate_history: DemandShockAdjustmentHistory<'h, 'i, I>,
    weight_projection: &mut Q,
    calendar: &mut C,
    pow2: &mut W,
    baseline: &mut Baseline,
    candidate: &mut Candidate,
    telemetry: &mut Telemetry,
) -> Result<
    ForecastScheduleSlotModeOutcome<Estimate>,
    ForecastScheduleHistoricalSlotError<
        ForecastHistoricalScheduledPairError<C::Error, Q::Error>,
        Baseline::Error,
        Candidate::Error,
        Telemetry::Error,
    >,
>
where
    C: DemandShockCohortCalendarPort<Identity = I>,
    W: ForecastDemandShockPow2Port,
    Q: ForecastHistoricalWeightProjection,
    Baseline: ForecastScheduleHistoricalBuildPort<Slot, Label, Rollover, Estimate>,
    Candidate: ForecastScheduleHistoricalBuildPort<Slot, Label, Rollover, Estimate>,
    Telemetry: ForecastScheduleHistoricalCandidateTelemetry<Estimate, Rollover>,
    Cancellation: FnOnce() -> Option<Label>,
    I: Eq,
{
    let historical =
        prepare_historical_scheduled_pair(historical_input, weight_projection, calendar, pow2)
            .map_err(ForecastScheduleHistoricalSlotError::HistoricalPreparation)?;
    let (baseline_historical, continuation) = match historical {
        Some(pair) => {
            let (baseline, continuation) = pair.into_parts();
            (Some(baseline), Some(continuation))
        }
        None => (None, None),
    };
    let evidence = Cell::new(None);
    let mut baseline_adapter = BaselineAdapter {
        builder: baseline,
        historical: baseline_historical,
    };
    let mut candidate_adapter = CandidateAdapter {
        builder: candidate,
        calendar,
        evidence: &evidence,
        pow2,
        request: Some(CandidateRequest {
            continuation,
            history: candidate_history,
        }),
        weight_error: PhantomData::<fn() -> Q::Error>,
    };
    let mut telemetry_adapter = TelemetryAdapter {
        evidence: &evidence,
        telemetry,
    };
    run_forecast_schedule_slot_mode(
        state,
        mode,
        slot,
        cancelled_label,
        &mut baseline_adapter,
        &mut candidate_adapter,
        &mut telemetry_adapter,
    )
    .await
    .map_err(map_slot_error)
}

#[cfg(test)]
#[path = "forecast_schedule_historical_slot_tests.rs"]
mod tests;
