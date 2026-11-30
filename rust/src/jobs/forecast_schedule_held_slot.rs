//! Run the real held slot builder through indexed history and the schedule mode.

use std::{
    cell::{Cell, RefCell},
    convert::Infallible,
    future::{Ready, ready},
};

use crate::{
    contract::CrossingEstimate,
    jobs::{
        forecast_candidate_telemetry::{ForecastCandidateTelemetry, record_candidate_telemetry},
        forecast_demand_shock_adjustment::DemandShockAdjustmentHistory,
        forecast_demand_shock_cohorts::DemandShockCohortCalendarPort,
        forecast_demand_shock_signal::ForecastDemandShockPow2Port,
        forecast_historical_candidate_composition::ForecastHistoricalCandidateEstimate,
        forecast_historical_factors::ForecastHistoricalRecordSummary,
        forecast_historical_sample_preparation::{
            ForecastHistoricalComparableOccurrence, ForecastHistoricalWeightProjection,
        },
        forecast_historical_scheduled_pair::{
            ForecastHistoricalScheduledPairError, ForecastHistoricalScheduledPairInput,
            ForecastHistoricalScheduledProfile,
        },
        forecast_operational_factors::OperationalForecastFactorError,
        forecast_schedule_historical_slot::{
            ForecastScheduleHistoricalBuildCapture, ForecastScheduleHistoricalBuildPort,
            ForecastScheduleHistoricalCandidateTelemetry, ForecastScheduleHistoricalSlotError,
            run_forecast_schedule_historical_slot,
        },
        forecast_schedule_report_selection::{
            ForecastScheduleReportSelection, ForecastScheduleReportSelectionInput,
            ForecastScheduleReportSelectionResult, select_forecast_schedule_report,
        },
        forecast_schedule_slot_mode::{
            ForecastScheduleDemandShockMode, ForecastScheduleSlotBuild,
            ForecastScheduleSlotModeOutcome, ForecastScheduleSlotModeState,
        },
        forecast_slot_finalization::FinalizedForecastSlot,
        forecast_slot_pipeline::{
            ForecastSlotPipelineInput, ForecastSlotReportSelection, HeldForecastSlot,
            build_held_forecast_slot,
        },
    },
};

/// Borrow indexed historical inputs not already supplied by the same held slot.
pub struct HeldForecastScheduleHistoricalInput<'a, 'r, 'p> {
    pub comparable: Vec<ForecastHistoricalComparableOccurrence<'a>>,
    pub persisted_full_bias: Option<f64>,
    pub profile: ForecastHistoricalScheduledProfile<'p>,
    pub record_summary: ForecastHistoricalRecordSummary,
    pub route_arrival_id: &'r str,
}

/// Borrow one schedule slot, the source mode and the candidate's optional effect history.
pub struct HeldForecastScheduleSlotInput<'a, 's, 'r, 'p, 'h, 'i, I> {
    pub mode: ForecastScheduleDemandShockMode,
    pub held: HeldForecastSlot<'s>,
    pub historical: HeldForecastScheduleHistoricalInput<'a, 'r, 'p>,
    pub candidate_history: DemandShockAdjustmentHistory<'h, 'i, I>,
}

/// Borrow the immutable validation authorities used by indexed history.
pub struct HeldForecastScheduleAuthorities<'a, C, W, Q> {
    pub calendar: &'a mut C,
    pub pow2: &'a mut W,
    pub weight_projection: &'a mut Q,
}

/// Expose a typed build failure instead of retrying with another report.
#[derive(Debug, Eq, PartialEq)]
pub enum HeldForecastScheduleBuildError {
    Factors(OperationalForecastFactorError),
    MissingBaselineReportSelection,
}

type HeldEstimate = FinalizedForecastSlot<CrossingEstimate>;
type HeldSlotBuild = ForecastScheduleSlotBuild<HeldEstimate, f64>;
type HeldSlotBuildResult = Result<Option<HeldSlotBuild>, HeldForecastScheduleBuildError>;

/// Preserve the established controller's phase-specific error shape.
pub type HeldForecastScheduleSlotError<C, Q = Infallible> = ForecastScheduleHistoricalSlotError<
    ForecastHistoricalScheduledPairError<C, Q>,
    HeldForecastScheduleBuildError,
    HeldForecastScheduleBuildError,
    Infallible,
>;

/// Distinguish the phase that chooses the report from the one that reuses it.
enum BuildPhase<'a, 't> {
    Baseline(&'a RefCell<&'t mut ForecastCandidateTelemetry>),
    Candidate,
}

/// Carry the shared decision without allocating or cloning crossing or history.
struct HeldSlotBuilder<'a, 't> {
    phase: BuildPhase<'a, 't>,
    selection: &'a Cell<Option<ForecastSlotReportSelection>>,
}

/// Convert the exact outer decision into the established held slot selection.
fn pipeline_selection(
    result: ForecastScheduleReportSelectionResult,
) -> ForecastSlotReportSelection {
    match (result.live_is_uninformative, result.selection) {
        (_, ForecastScheduleReportSelection::Suppressed) => {
            ForecastSlotReportSelection::UninformativeSuppressed
        }
        (true, _) => ForecastSlotReportSelection::UninformativeAccepted,
        (false, _) => ForecastSlotReportSelection::Informative,
    }
}

impl<'s> ForecastScheduleHistoricalBuildPort<HeldForecastSlot<'s>, String, f64, HeldEstimate>
    for HeldSlotBuilder<'_, '_>
{
    type Error = HeldForecastScheduleBuildError;
    type BuildFuture<'a>
        = Ready<HeldSlotBuildResult>
    where
        Self: 'a,
        HeldForecastSlot<'s>: 'a;

    /// Build the same held slot with its own phase's history and carry.
    fn build<'a>(
        &'a mut self,
        capture: ForecastScheduleHistoricalBuildCapture<'a, HeldForecastSlot<'s>, String, f64>,
    ) -> Self::BuildFuture<'a>
    where
        HeldForecastSlot<'s>: 'a,
    {
        let held = *capture.slot();
        let (report_selection, reconcile) = match &self.phase {
            BuildPhase::Baseline(telemetry) => {
                let classified =
                    select_forecast_schedule_report(ForecastScheduleReportSelectionInput {
                        baseline_historical_present: capture.historical().is_some(),
                        capacity_reporting_started_at_seconds: held
                            .capacity_reporting_started_at_seconds,
                        crossing: held.slot.crossing,
                        gate: held.gate,
                        now_seconds: held.now_milliseconds / 1000.0,
                        slot_time_seconds: held.slot_time_milliseconds / 1000.0,
                        total_capacity: held.total_capacity,
                    });
                let delta = classified.all_open;
                let mut telemetry = telemetry.borrow_mut();
                // only admitted row increments may change counters on this slot
                if delta.accepted_rows != 0 {
                    telemetry.accepted_all_open_rows += 1.0;
                }
                // suppression is recorded before the optional stale subset
                if delta.suppressed_rows != 0 {
                    telemetry.suppressed_all_open_rows += 1.0;
                }
                // stale is a subset only when durable reporting had started
                if delta.stale_rows != 0 {
                    telemetry.stale_all_open_rows += 1.0;
                }
                let selection = pipeline_selection(classified);
                self.selection.set(Some(selection));
                (selection, false)
            }
            BuildPhase::Candidate => {
                // candidate never chooses again based on its own history
                let Some(selection) = self.selection.get() else {
                    return ready(Err(
                        HeldForecastScheduleBuildError::MissingBaselineReportSelection,
                    ));
                };
                (selection, true)
            }
        };
        let result = build_held_forecast_slot(ForecastSlotPipelineInput {
            cancelled_run_labels: capture.cancelled_run_labels(),
            historical: capture.historical(),
            reconcile,
            report_selection,
            rollover_demand: *capture.rollover_demand(),
            held,
        })
        .map(|value| {
            value.map(|estimate| {
                let carry = estimate.next_rollover_demand;
                ForecastScheduleSlotBuild::new(estimate, carry)
            })
        })
        .map_err(HeldForecastScheduleBuildError::Factors);
        ready(result)
    }
}

/// Mutate only the original aggregate candidate fields before publication.
struct CandidateObservation<'a, 't> {
    telemetry: &'a RefCell<&'t mut ForecastCandidateTelemetry>,
    total_capacity: f64,
}

impl ForecastScheduleHistoricalCandidateTelemetry<HeldEstimate, f64>
    for CandidateObservation<'_, '_>
{
    type Error = Infallible;

    /// Observe the actual candidate and identical historical evidence together.
    fn record_candidate(
        &mut self,
        historical: Option<&ForecastHistoricalCandidateEstimate>,
        candidate: &HeldSlotBuild,
    ) -> Result<(), Self::Error> {
        record_candidate_telemetry(
            &mut self.telemetry.borrow_mut(),
            historical,
            candidate.estimate(),
            self.total_capacity,
        );
        Ok(())
    }
}

/// Compute and choose one scheduled estimate without effects or schedule publication.
pub async fn run_held_forecast_schedule_slot<I, C, W, Q>(
    state: &mut ForecastScheduleSlotModeState<f64, String>,
    telemetry: &mut ForecastCandidateTelemetry,
    input: HeldForecastScheduleSlotInput<'_, '_, '_, '_, '_, '_, I>,
    authorities: HeldForecastScheduleAuthorities<'_, C, W, Q>,
    format_cancelled_label: impl FnOnce() -> String,
) -> Result<
    ForecastScheduleSlotModeOutcome<HeldEstimate>,
    HeldForecastScheduleSlotError<C::Error, Q::Error>,
>
where
    I: Eq,
    C: DemandShockCohortCalendarPort<Identity = I>,
    W: ForecastDemandShockPow2Port,
    Q: ForecastHistoricalWeightProjection,
{
    let held = input.held;
    let telemetry = RefCell::new(telemetry);
    let selection = Cell::new(None);
    run_forecast_schedule_historical_slot(
        state,
        input.mode,
        &held,
        // only an original cancelled slot needs the clock-formatted label
        || {
            held.slot
                .crossing
                .is_some_and(|crossing| crossing.is_cancelled.is_truthy())
                .then(format_cancelled_label)
        },
        ForecastHistoricalScheduledPairInput {
            comparable: input.historical.comparable,
            now_epoch_seconds: held.now_milliseconds / 1000.0,
            persisted_full_bias: input.historical.persisted_full_bias,
            profile: input.historical.profile,
            record_summary: input.historical.record_summary,
            route_arrival_id: input.historical.route_arrival_id,
            route_departure_id: held.departure_terminal_id,
            target_departure_time: held.slot_time_milliseconds / 1000.0,
            target_total_capacity: held.total_capacity,
        },
        input.candidate_history,
        authorities.weight_projection,
        authorities.calendar,
        authorities.pow2,
        &mut HeldSlotBuilder {
            phase: BuildPhase::Baseline(&telemetry),
            selection: &selection,
        },
        &mut HeldSlotBuilder {
            phase: BuildPhase::Candidate,
            selection: &selection,
        },
        &mut CandidateObservation {
            telemetry: &telemetry,
            total_capacity: held.total_capacity,
        },
    )
    .await
}

#[cfg(test)]
#[path = "forecast_schedule_held_slot_tests.rs"]
mod tests;
