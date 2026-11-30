//! Select one scheduled live report and emit its aggregate all-open telemetry delta.

use crate::jobs::{
    forecast_capacity_reporting::{
        CAPACITY_REPORT_STALE_SECONDS, CapacityReportingCrossing, CapacityReportingGate,
        select_uninformative_full_live_capacity_classifier,
    },
    forecast_live_crossing::ForecastLiveCrossing,
};

/// Identify whether the original report remains available to both forecast phases.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastScheduleReportSelection {
    Absent,
    Reported,
    Suppressed,
}

/// Carry the exact per-slot increments for aggregate all-open telemetry.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ForecastAllOpenTelemetryDelta {
    pub accepted_rows: u64,
    pub stale_rows: u64,
    pub suppressed_rows: u64,
}

/// Return classification, selection, and telemetry from one shared original report.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastScheduleReportSelectionResult {
    pub all_open: ForecastAllOpenTelemetryDelta,
    pub live_is_uninformative: bool,
    pub selection: ForecastScheduleReportSelection,
}

/// Borrow every value already held by the scheduled outer loop.
#[derive(Clone, Copy, Debug)]
pub struct ForecastScheduleReportSelectionInput<'a> {
    pub baseline_historical_present: bool,
    pub capacity_reporting_started_at_seconds: Option<f64>,
    pub crossing: Option<&'a ForecastLiveCrossing>,
    pub gate: CapacityReportingGate,
    pub now_seconds: f64,
    pub slot_time_seconds: f64,
    pub total_capacity: f64,
}

/// Preserve the source's falsey timestamp and strict report-age boundary.
fn has_stale_capacity_report(crossing: &ForecastLiveCrossing, now_seconds: f64) -> bool {
    let Some(updated_at_seconds) = crossing.capacity_report_updated_at.flatten() else {
        return true;
    };
    // zero and NaN are falsey before the source performs age arithmetic
    if updated_at_seconds == 0.0 || updated_at_seconds.is_nan() {
        return true;
    }
    now_seconds - updated_at_seconds > CAPACITY_REPORT_STALE_SECONDS
}

/// Reproduce the scheduled outer selection once for baseline and candidate reuse.
pub fn select_forecast_schedule_report(
    input: ForecastScheduleReportSelectionInput<'_>,
) -> ForecastScheduleReportSelectionResult {
    let reporting_crossing = input.crossing.map(|crossing| CapacityReportingCrossing {
        capacity_report_updated_at_seconds: crossing.capacity_report_updated_at.flatten(),
        capacity_reporting_started_at_seconds: input.capacity_reporting_started_at_seconds,
        drive_up_capacity: crossing.drive_up_capacity.as_js_number(),
        is_cancelled: crossing.is_cancelled.is_truthy(),
        reservable_capacity: crossing.reservable_capacity.non_null(),
    });
    let classifier = select_uninformative_full_live_capacity_classifier(input.gate);
    let live_is_uninformative = classifier(
        reporting_crossing.as_ref(),
        input.slot_time_seconds,
        input.now_seconds,
        input.total_capacity,
    );
    let is_classifiable_all_open = input.crossing.is_some_and(|crossing| {
        input.slot_time_seconds > input.now_seconds
            && !crossing.is_cancelled.is_truthy()
            && crossing.drive_up_capacity.as_js_number()
                + crossing.reservable_capacity.non_null().unwrap_or(0.0)
                >= input.total_capacity
    });
    let should_suppress = live_is_uninformative
        && (input.gate == CapacityReportingGate::On || input.baseline_historical_present);
    let selection = match (input.crossing.is_some(), should_suppress) {
        (false, _) => ForecastScheduleReportSelection::Absent,
        (true, true) => ForecastScheduleReportSelection::Suppressed,
        (true, false) => ForecastScheduleReportSelection::Reported,
    };
    let mut all_open = ForecastAllOpenTelemetryDelta::default();
    // only future noncancelled reports at or above capacity enter these counters
    if is_classifiable_all_open {
        // a selected placeholder increments suppression before optional stale state
        if should_suppress {
            all_open.suppressed_rows = 1;
            let established = input
                .capacity_reporting_started_at_seconds
                .is_some_and(f64::is_finite);
            // stale telemetry requires both durable reporting state and a stale update
            if established
                && input
                    .crossing
                    .is_some_and(|crossing| has_stale_capacity_report(crossing, input.now_seconds))
            {
                all_open.stale_rows = 1;
            }
        } else {
            all_open.accepted_rows = 1;
        }
    }
    ForecastScheduleReportSelectionResult {
        all_open,
        live_is_uninformative,
        selection,
    }
}

#[cfg(test)]
#[path = "forecast_schedule_report_selection_tests.rs"]
mod tests;
