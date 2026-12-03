use super::*;
use crate::jobs::forecast_live_crossing::ForecastLiveCrossing;

use std::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

use crate::{
    contract::{Crossing, ForecastSource},
    jobs::{
        forecast_candidate_telemetry::create_forecast_candidate_telemetry,
        forecast_capacity_reporting::CapacityReportingGate,
        forecast_demand_shock_cohorts::DemandShockCohortCalendarObservation,
        forecast_demand_shock_history::{
            DemandShockPacificProjection, DemandShockPacificServiceCalendar,
        },
        forecast_historical_factors::ForecastHistoricalCount,
        forecast_historical_sample_preparation::{
            ForecastHistoricalAuditId, ForecastHistoricalComparableObservation,
            ForecastHistoricalRawCapacities, ForecastHistoricalSamplePreparationError,
            ForecastHistoricalWeightOccurrence,
        },
        forecast_historical_sample_weight::{
            ForecastHistoricalSampleWeightCrossing, ForecastWeightDemandProfile,
            ForecastWeightHolidayFlags, ForecastWeightLocalTime,
        },
        forecast_operational_factors::OperationalForecastSlot,
        forecast_schedule_slot_mode::ForecastScheduleSlotSelection::{Baseline, Candidate},
        forecast_worker_input::ForecastWorkerRawRouteId,
    },
};

const NOW: f64 = 1_782_154_800.0;
const DEPARTURE: f64 = NOW + 3600.0;
const LOCAL: ForecastWeightLocalTime = ForecastWeightLocalTime {
    hour: 8.0,
    minute: 0.0,
    month: 7.0,
    ordinal: 185.0,
    utc_offset_minutes: -420.0,
};

/// Settle the bounded fixture without an external executor or background task.
fn settle<F: Future>(future: F) -> F::Output {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("held schedule fixture unexpectedly suspended"),
    }
}

/// Build a canonical crossing at the held report boundary.
fn crossing(drive: f64, reserve: f64, cancelled: bool) -> Crossing {
    Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: None,
        departure_id: "5".to_owned(),
        departure_time: DEPARTURE,
        drive_up_capacity: drive,
        capacity_report_updated_at: Some(Some(NOW - 1801.0)),
        has_drive_up: true,
        has_reservations: true,
        is_cancelled: cancelled,
        reservable_capacity: reserve,
        total_capacity: 100.0,
        vessel_id: None,
        vessel_name: None,
    }
}

/// Join the exact held crossing to its raw route and capacity fields.
fn comparable(crossing: &Crossing) -> ForecastHistoricalComparableOccurrence<'_> {
    ForecastHistoricalComparableOccurrence::new(
        crossing,
        ForecastHistoricalComparableObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            audit_id: ForecastHistoricalAuditId::Null,
            capacities: ForecastHistoricalRawCapacities {
                drive_up_capacity: Some(crossing.drive_up_capacity),
                reservable_capacity: Some(crossing.reservable_capacity),
                total_capacity: Some(crossing.total_capacity),
            },
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        },
    )
    .expect("held comparable input")
}

/// Hold neutral weight, Pacific calendar and zero-row decay fixtures.
#[derive(Default)]
struct Projection {
    calls: u32,
}

impl ForecastHistoricalWeightProjection for Projection {
    type Error = Infallible;

    /// Supply one held positive history-weight projection for each cache miss.
    fn project_weight_crossing(
        &mut self,
        _target_departure_time: f64,
        _occurrence: ForecastHistoricalWeightOccurrence<'_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
        self.calls += 1;
        Ok(ForecastHistoricalSampleWeightCrossing {
            demand: ForecastWeightDemandProfile {
                sports_event_pressure: 0.0,
                total_pressure: 0.0,
            },
            holiday: ForecastWeightHolidayFlags {
                is_date: false,
                is_window: false,
            },
            local: LOCAL,
            target_minus_crossing_weeks: 2.0,
        })
    }
}

struct RejectProjection;

impl ForecastHistoricalWeightProjection for RejectProjection {
    type Error = &'static str;

    /// Reject a cache miss without fabricating local weight fields.
    fn project_weight_crossing(
        &mut self,
        _: f64,
        _: ForecastHistoricalWeightOccurrence<'_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
        Err("weight calendar")
    }
}

/// Return a weight projection error before any slot build or telemetry mutation.
#[test]
fn held_slot_preserves_weight_projection_failure() {
    let historical = crossing(50.0, 10.0, false);
    let mut telemetry = create_forecast_candidate_telemetry();
    let mut state = ForecastScheduleSlotModeState::new(0.0, 0.0, Vec::new());
    let result = settle(run_held_forecast_schedule_slot(
        &mut state,
        &mut telemetry,
        request(
            None,
            &[historical],
            CapacityReportingGate::On,
            ForecastScheduleDemandShockMode::Off,
        ),
        HeldForecastScheduleAuthorities {
            calendar: &mut Calendar,
            pow2: &mut NoDecay,
            weight_projection: &mut RejectProjection,
        },
        || panic!("not cancelled"),
    ));

    assert!(matches!(
        result,
        Err(ForecastScheduleHistoricalSlotError::HistoricalPreparation(
            ForecastHistoricalScheduledPairError::WeightProjection(
                ForecastHistoricalSamplePreparationError::WeightProjection {
                    occurrence_index: 0,
                    source: "weight calendar",
                }
            )
        ))
    ));
    assert_eq!(state.baseline_rollover_demand(), &0.0);
    assert_eq!(telemetry.probability_before, [0.0; 4]);
    assert_eq!(telemetry.probability_after, [0.0; 4]);
}

struct Calendar;

impl DemandShockPacificProjection for Calendar {
    type Error = Infallible;
    type Identity = u8;

    /// Identify the same held Pacific authority for this fixture.
    fn identity(&self) -> u8 {
        1
    }

    /// Supply a valid held projection without looking up time or timezone rules.
    fn project_pacific_service_calendar(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error> {
        Ok(DemandShockPacificServiceCalendar::new(
            8,
            7,
            "2026-07-05".to_owned(),
            7,
        ))
    }
}

impl DemandShockCohortCalendarPort for Calendar {
    /// Supply the test's held cohort bounds as exact inputs.
    fn observe_cohort_calendar(
        &mut self,
        _as_of: f64,
    ) -> Result<DemandShockCohortCalendarObservation, Self::Error> {
        Ok(DemandShockCohortCalendarObservation {
            recent_start: NOW - 21.0 * 86_400.0,
            reference_start: NOW - 2.0 * 365.0 * 86_400.0,
        })
    }
}

struct NoDecay;

impl ForecastDemandShockPow2Port for NoDecay {
    /// Empty held demand history cannot request exponent observations.
    fn pow2(&mut self, _exponent: f64) -> f64 {
        panic!("empty demand history requested a decay value")
    }
}

/// Construct one held request with clocks and route authority in the shared slot.
fn request<'a, 's>(
    original: Option<&'s ForecastLiveCrossing>,
    history: &'a [Crossing],
    gate: CapacityReportingGate,
    mode: ForecastScheduleDemandShockMode,
) -> HeldForecastScheduleSlotInput<'a, 's, 'static, 'static, 'static, 'static, u8> {
    HeldForecastScheduleSlotInput {
        mode,
        held: HeldForecastSlot {
            capacity_reporting_started_at_seconds: Some(NOW - 7200.0),
            departure_terminal_id: "5",
            gate,
            now_milliseconds: NOW * 1000.0,
            slot: OperationalForecastSlot {
                cancellation_reason: None,
                crossing: original,
                has_passed: false,
                mate_id: "14",
                tide: None,
                weather: None,
            },
            slot_hour_seconds: DEPARTURE,
            slot_time_milliseconds: DEPARTURE * 1000.0,
            terminal_present: true,
            total_capacity: 100.0,
            weather_context: None,
        },
        historical: HeldForecastScheduleHistoricalInput {
            comparable: history.iter().map(comparable).collect(),
            persisted_full_bias: None,
            profile: ForecastHistoricalScheduledProfile {
                calendar_total_pressure: 0.0,
                days_until_holiday: None,
                holiday_name: None,
                is_holiday_date: false,
                is_holiday_window: false,
                local: LOCAL,
                school_break_name: None,
                school_break_pressure: 0.0,
                sports_event_pressure: 0.0,
                sports_team_name: None,
                summer_weekend_pressure: 0.0,
                terminal: None,
            },
            record_summary: ForecastHistoricalRecordSummary {
                history_years: ForecastHistoricalCount::new(2).expect("history years"),
                total_sailings: ForecastHistoricalCount::new(400).expect("history sailings"),
            },
            route_arrival_id: "14",
        },
        candidate_history: DemandShockAdjustmentHistory::Raw(&[]),
    }
}

/// Run one complete held schedule slot with the real builders and candidate sink.
fn execute(
    state: &mut ForecastScheduleSlotModeState<f64, String>,
    telemetry: &mut ForecastCandidateTelemetry,
    input: HeldForecastScheduleSlotInput<'_, '_, '_, '_, '_, '_, u8>,
    projection: &mut Projection,
    label: impl FnOnce() -> String,
) -> ForecastScheduleSlotModeOutcome<HeldEstimate> {
    settle(run_held_forecast_schedule_slot(
        state,
        telemetry,
        input,
        HeldForecastScheduleAuthorities {
            calendar: &mut Calendar,
            pow2: &mut NoDecay,
            weight_projection: projection,
        },
        label,
    ))
    .expect("full held schedule result")
}

/// Retain a legacy no-history report but skip the stateful placeholder.
#[test]
fn all_open_counts_follow_the_original_gate_even_without_an_estimate() {
    let live = crossing(60.0, 40.0, false).into();
    let mut telemetry = create_forecast_candidate_telemetry();
    let mut projection = Projection::default();
    let mut state = ForecastScheduleSlotModeState::new(3.0, 7.0, Vec::new());
    let skipped = execute(
        &mut state,
        &mut telemetry,
        request(
            Some(&live),
            &[],
            CapacityReportingGate::On,
            ForecastScheduleDemandShockMode::On,
        ),
        &mut projection,
        || panic!("not cancelled"),
    );
    assert_eq!(
        skipped,
        ForecastScheduleSlotModeOutcome::SkippedMissingBaseline
    );
    assert_eq!(telemetry.suppressed_all_open_rows, 1.0);
    assert_eq!(telemetry.stale_all_open_rows, 1.0);
    assert_eq!(telemetry.probability_after, [0.0; 4]);
    assert_eq!(*state.baseline_rollover_demand(), 3.0);
    assert_eq!(*state.candidate_rollover_demand(), 7.0);
    let published = execute(
        &mut state,
        &mut telemetry,
        request(
            Some(&live),
            &[],
            CapacityReportingGate::Off,
            ForecastScheduleDemandShockMode::Off,
        ),
        &mut projection,
        || panic!("not cancelled"),
    );
    let ForecastScheduleSlotModeOutcome::Published {
        estimate,
        selection: Baseline,
    } = published
    else {
        panic!("legacy retains the uninformative standalone live report")
    };
    assert_eq!(telemetry.accepted_all_open_rows, 1.0);
    assert_eq!(estimate.estimate.drive_up_capacity, 57.0);
    assert_eq!(*state.candidate_rollover_demand(), 7.0);
    assert_eq!(projection.calls, 0);
}

/// Share baseline history's report suppression and its one weight projection with the candidate.
#[test]
fn legacy_history_suppression_is_reused_by_the_real_candidate() {
    let live = crossing(60.0, 40.0, false).into();
    let history = [Crossing {
        departure_time: NOW - 604_800.0,
        ..crossing(29.0, 11.0, false)
    }];
    let mut telemetry = create_forecast_candidate_telemetry();
    let mut projection = Projection::default();
    let mut state = ForecastScheduleSlotModeState::new(0.0, 0.0, Vec::new());
    let selected = execute(
        &mut state,
        &mut telemetry,
        request(
            Some(&live),
            &history,
            CapacityReportingGate::Off,
            ForecastScheduleDemandShockMode::On,
        ),
        &mut projection,
        || panic!("not cancelled"),
    );
    let ForecastScheduleSlotModeOutcome::Published {
        estimate,
        selection: Candidate,
    } = selected
    else {
        panic!("on must publish the complete candidate")
    };
    assert_eq!(estimate.estimate.source, Some(ForecastSource::Historical));
    assert_eq!(projection.calls, 1);
    assert_eq!(telemetry.suppressed_all_open_rows, 1.0);
    assert_eq!(telemetry.stale_all_open_rows, 1.0);
    assert_eq!(telemetry.probability_after.iter().sum::<f64>(), 1.0);
    assert!(
        estimate
            .estimate
            .factors
            .expect("generated factors")
            .iter()
            .any(|factor| { factor.label == "No reported capacity data yet" })
    );
}

/// Advance private shadow carry while publishing and labeling only the baseline.
#[test]
fn shadow_cancellation_advances_both_carries_but_formats_one_label() {
    let live = crossing(30.0, 10.0, true).into();
    let mut telemetry = create_forecast_candidate_telemetry();
    let mut projection = Projection::default();
    let mut state = ForecastScheduleSlotModeState::new(2.0, 5.0, Vec::new());
    let mut labels = 0;
    let selected = execute(
        &mut state,
        &mut telemetry,
        request(
            Some(&live),
            &[],
            CapacityReportingGate::On,
            ForecastScheduleDemandShockMode::Shadow,
        ),
        &mut projection,
        || {
            labels += 1;
            "8:00 AM".to_owned()
        },
    );
    let ForecastScheduleSlotModeOutcome::Published {
        estimate,
        selection: Baseline,
    } = selected
    else {
        panic!("shadow must retain the baseline estimate")
    };
    assert_eq!(estimate.estimate.drive_up_capacity, 30.0);
    assert_eq!(estimate.estimate.source, Some(ForecastSource::Disruption));
    assert_eq!(*state.baseline_rollover_demand(), 38.0);
    assert_eq!(*state.candidate_rollover_demand(), 41.0);
    assert_eq!(labels, 1);
    assert_eq!(state.cancelled_run_labels(), ["8:00 AM"]);
    assert_eq!(telemetry.probability_before.iter().sum::<f64>(), 1.0);
    assert_eq!(telemetry.probability_after.iter().sum::<f64>(), 1.0);
}
