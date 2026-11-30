//! Compose one complete held slot forecast without mounting a schedule or provider.

use crate::{
    contract::CrossingEstimate,
    jobs::{
        forecast_capacity_blend::{ForecastCapacityPair, ForecastHistoricalCapacity},
        forecast_capacity_reporting::{CapacityReportingCrossing, CapacityReportingGate},
        forecast_historical_candidate_composition::ForecastHistoricalCandidateEstimate,
        forecast_operational_factors::{
            OperationalForecastCapacityPair, OperationalForecastFactorError,
            OperationalForecastFactorsInput, OperationalForecastSlot,
            get_operational_forecast_factors,
        },
        forecast_slot_capacity_stage::{
            ForecastSlotCapacityInput, ForecastSlotLive, ForecastSlotWeatherAdjustment,
            prepare_held_forecast_slot_capacity,
        },
        forecast_slot_context::{ForecastCrossingSignal, is_disrupted},
        forecast_slot_estimate_contract::{
            ForecastSlotEstimateContractInput, ForecastSlotEstimateLive,
            build_forecast_slot_estimate,
        },
        forecast_slot_finalization::FinalizedForecastSlot,
        forecast_weather_capacity_adjustment::{
            ForecastWeatherAdjustmentIndex, ForecastWeatherAdjustmentInput,
            adjust_forecast_capacity_for_weather,
        },
    },
};

/// Carry the source-selected report state for this baseline or candidate build.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastSlotReportSelection {
    Informative,
    UninformativeAccepted,
    UninformativeSuppressed,
}

/// Borrow immutable slot observations shared across baseline and candidate.
#[derive(Clone, Copy)]
pub struct HeldForecastSlot<'a> {
    pub capacity_reporting_started_at_seconds: Option<f64>,
    pub departure_terminal_id: &'a str,
    pub gate: CapacityReportingGate,
    pub now_milliseconds: f64,
    pub slot: OperationalForecastSlot<'a>,
    pub slot_hour_seconds: f64,
    pub slot_time_milliseconds: f64,
    pub terminal_present: bool,
    pub total_capacity: f64,
    pub weather_context: Option<&'a ForecastWeatherAdjustmentIndex>,
}

/// Carry one phase's optional history, rollover and reconciliation decision.
pub struct ForecastSlotPipelineInput<'a> {
    pub cancelled_run_labels: &'a [String],
    pub historical: Option<&'a ForecastHistoricalCandidateEstimate>,
    pub reconcile: bool,
    pub report_selection: ForecastSlotReportSelection,
    pub rollover_demand: f64,
    pub held: HeldForecastSlot<'a>,
}

impl ForecastHistoricalCapacity for ForecastHistoricalCandidateEstimate {
    /// Borrow historical drive-up capacity from the accepted estimate.
    fn drive_up_capacity(&self) -> f64 {
        self.numeric.capacity.drive_up_capacity
    }

    /// Borrow historical reservable capacity from the accepted estimate.
    fn reservable_capacity(&self) -> Option<f64> {
        self.numeric.capacity.reservable_capacity
    }
}

impl HeldForecastSlot<'_> {
    /// Adjust the blend against the original slot ceilings without allocation or I/O.
    fn adjust_weather(&self, request: ForecastSlotWeatherAdjustment) -> ForecastCapacityPair {
        let live = ForecastCapacityPair {
            drive_up_capacity: request.live_drive_up_capacity,
            reservable_capacity: Some(request.live_reservable_capacity),
        };
        let adjusted = adjust_forecast_capacity_for_weather(ForecastWeatherAdjustmentInput {
            capacity: &request.blended,
            context: self.weather_context,
            live_capacity: &live,
            slot_hour_seconds: self.slot_hour_seconds,
            terminal_present: self.terminal_present,
        });
        *adjusted.pair()
    }
}

/// Project the same blend pair to the operational factors' input.
const fn factor_pair(pair: ForecastCapacityPair) -> OperationalForecastCapacityPair {
    OperationalForecastCapacityPair {
        drive_up_capacity: pair.drive_up_capacity,
        reservable_capacity: pair.reservable_capacity,
    }
}

/// Produce a generated estimate or leave a slot without either source unestimated.
pub fn build_held_forecast_slot(
    input: ForecastSlotPipelineInput<'_>,
) -> Result<Option<FinalizedForecastSlot<CrossingEstimate>>, OperationalForecastFactorError> {
    let suppressed = input.report_selection == ForecastSlotReportSelection::UninformativeSuppressed;
    let held = input.held;
    let original_crossing = held.slot.crossing;
    let reporting = original_crossing.map(|crossing| CapacityReportingCrossing {
        capacity_report_updated_at_seconds: crossing.capacity_report_updated_at.flatten(),
        capacity_reporting_started_at_seconds: held.capacity_reporting_started_at_seconds,
        drive_up_capacity: crossing.drive_up_capacity.as_js_number(),
        is_cancelled: crossing.is_cancelled.is_truthy(),
        reservable_capacity: crossing.reservable_capacity.non_null(),
    });
    // suppression removes only the report offered to the blend
    let live = match (reporting.as_ref(), suppressed) {
        (Some(report), true) => ForecastSlotLive::Suppressed(report),
        (Some(report), false) => ForecastSlotLive::Reported(report),
        (None, _) => ForecastSlotLive::Absent,
    };
    // no blend means no weather, factors or synthetic estimate
    let Some(capacity) = prepare_held_forecast_slot_capacity(
        ForecastSlotCapacityInput {
            gate: held.gate,
            has_passed: held.slot.has_passed,
            historical: input.historical,
            live,
            live_drive_up_ceiling: original_crossing
                .and_then(|crossing| crossing.drive_up_capacity.non_null()),
            live_reservable_ceiling: original_crossing
                .and_then(|crossing| crossing.reservable_capacity.non_null()),
            now_milliseconds: held.now_milliseconds,
            rollover_demand: input.rollover_demand,
            slot_time_milliseconds: held.slot_time_milliseconds,
            total_capacity: held.total_capacity,
        },
        |request| held.adjust_weather(request),
    ) else {
        return Ok(None);
    };
    let original_signal = original_crossing.map(|crossing| ForecastCrossingSignal {
        departure_delta: crossing.departure_delta,
        is_cancelled: crossing.is_cancelled.is_truthy(),
    });
    let factors = get_operational_forecast_factors(OperationalForecastFactorsInput {
        adjusted: factor_pair(capacity.adjusted),
        blended: factor_pair(capacity.blended),
        cancelled_run_labels: input.cancelled_run_labels,
        departure_terminal_id: held.departure_terminal_id,
        disrupted: is_disrupted(original_signal.as_ref()),
        forecast_crossing: original_crossing.filter(|_| !suppressed),
        historical_factors: input.historical.map(|estimate| estimate.factors.as_slice()),
        live_is_uninformative: input.report_selection != ForecastSlotReportSelection::Informative,
        rollover_demand: input.rollover_demand,
        slot: held.slot,
    })?;
    // retain the original crossing for cancelled output even when a report was suppressed
    let estimate_live = match (original_crossing, suppressed) {
        (Some(crossing), true) => ForecastSlotEstimateLive::Suppressed(crossing),
        (Some(crossing), false) => ForecastSlotEstimateLive::Reported(crossing),
        (None, _) => ForecastSlotEstimateLive::Absent,
    };
    Ok(Some(build_forecast_slot_estimate(
        ForecastSlotEstimateContractInput {
            capacity,
            factors,
            historical: input.historical,
            live: estimate_live,
            reconcile: input.reconcile,
            total_capacity: held.total_capacity,
        },
    )))
}

#[cfg(test)]
#[path = "forecast_slot_pipeline_tests.rs"]
mod tests;
