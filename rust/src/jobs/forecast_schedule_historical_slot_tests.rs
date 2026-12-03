use super::*;

use std::{
    cell::RefCell,
    collections::VecDeque,
    convert::Infallible,
    future::{Future, Ready, ready},
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use crate::jobs::{
    forecast_demand_shock_cohorts::DemandShockCohortCalendarObservation,
    forecast_demand_shock_history::{
        DemandShockPacificProjection, DemandShockPacificServiceCalendar,
    },
    forecast_historical_factors::{ForecastHistoricalCount, ForecastHistoricalRecordSummary},
    forecast_historical_sample_preparation::{
        ForecastHistoricalAuditId, ForecastHistoricalComparableObservation,
        ForecastHistoricalComparableOccurrence, ForecastHistoricalRawCapacities,
        ForecastHistoricalWeightOccurrence,
    },
    forecast_historical_sample_weight::{
        ForecastHistoricalSampleWeightCrossing, ForecastWeightDemandProfile,
        ForecastWeightHolidayFlags, ForecastWeightLocalTime,
    },
    forecast_historical_scheduled_pair::ForecastHistoricalScheduledProfile,
    forecast_worker_input::ForecastWorkerRawRouteId,
};

const NOW: f64 = 1_782_154_800.0;
const TARGET_TIME: f64 = 1_782_158_400.0;

#[derive(Debug, Eq, PartialEq)]
struct Token(&'static str);

struct Slot(&'static str);

/// Poll one dependency-free future to completion.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut context = Context::from_waker(Waker::noop());
    let mut future = pin!(future);
    // ready fixtures complete immediately while preserving a correct poll loop
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// Construct one canonical already-comparable history row.
fn crossing(departure_time: f64, invalid_capacity: bool) -> crate::contract::Crossing {
    let drive_up_capacity = if invalid_capacity { f64::NAN } else { 80.0 };
    crate::contract::Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: None,
        departure_id: "5".to_owned(),
        departure_time,
        drive_up_capacity,
        capacity_report_updated_at: None,
        has_drive_up: true,
        has_reservations: false,
        is_cancelled: false,
        reservable_capacity: 20.0,
        total_capacity: 100.0,
        vessel_id: None,
        vessel_name: None,
    }
}

/// Bind raw route and capacity shapes to one canonical row.
fn occurrence(crossing: &crate::contract::Crossing) -> ForecastHistoricalComparableOccurrence<'_> {
    ForecastHistoricalComparableOccurrence::new(
        crossing,
        ForecastHistoricalComparableObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            audit_id: ForecastHistoricalAuditId::Null,
            capacities: ForecastHistoricalRawCapacities {
                drive_up_capacity: Some(crossing.drive_up_capacity),
                reservable_capacity: Some(20.0),
                total_capacity: Some(100.0),
            },
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        },
    )
    .unwrap()
}

/// Construct the one immutable profile shared by the scheduled pair.
const fn profile() -> ForecastHistoricalScheduledProfile<'static> {
    ForecastHistoricalScheduledProfile {
        calendar_total_pressure: 0.0,
        days_until_holiday: None,
        holiday_name: None,
        is_holiday_date: false,
        is_holiday_window: false,
        local: ForecastWeightLocalTime {
            hour: 8.0,
            minute: 0.0,
            month: 7.0,
            ordinal: 185.0,
            utc_offset_minutes: -420.0,
        },
        school_break_name: None,
        school_break_pressure: 0.0,
        sports_event_pressure: 0.0,
        sports_team_name: None,
        summer_weekend_pressure: 0.0,
        terminal: None,
    }
}

/// Build one production-shaped indexed historical request.
fn historical_input<'a>(
    crossings: &'a [crate::contract::Crossing],
) -> ForecastHistoricalScheduledPairInput<'a, 'static, 'static> {
    ForecastHistoricalScheduledPairInput {
        comparable: crossings.iter().map(occurrence).collect(),
        now_epoch_seconds: NOW,
        persisted_full_bias: None,
        profile: profile(),
        record_summary: ForecastHistoricalRecordSummary {
            history_years: ForecastHistoricalCount::new(2).unwrap(),
            total_sailings: ForecastHistoricalCount::new(400).unwrap(),
        },
        route_arrival_id: "14",
        route_departure_id: "5",
        target_departure_time: TARGET_TIME,
        target_total_capacity: 100.0,
    }
}

/// Record exact SameValueZero cache misses during historical preparation.
#[derive(Default)]
struct Projection {
    calls: Vec<usize>,
}

impl ForecastHistoricalWeightProjection for Projection {
    type Error = Infallible;

    /// Return one neutral crossing-local weight input.
    fn project_weight_crossing(
        &mut self,
        target_departure_time: f64,
        occurrence: ForecastHistoricalWeightOccurrence<'_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
        assert_eq!(target_departure_time, 1_782_158_400.0);
        self.calls.push(occurrence.occurrence_index);
        Ok(ForecastHistoricalSampleWeightCrossing {
            demand: ForecastWeightDemandProfile {
                sports_event_pressure: 0.0,
                total_pressure: 0.0,
            },
            holiday: ForecastWeightHolidayFlags {
                is_date: false,
                is_window: false,
            },
            local: ForecastWeightLocalTime {
                hour: 8.0,
                minute: 0.0,
                month: 7.0,
                ordinal: 185.0,
                utc_offset_minutes: -420.0,
            },
            target_minus_crossing_weeks: 2.0,
        })
    }
}

/// Provide one held Pacific authority and optional candidate failure.
#[derive(Default)]
struct Calendar {
    bounds_calls: usize,
    fail_bounds: bool,
}

impl DemandShockPacificProjection for Calendar {
    type Error = &'static str;
    type Identity = u8;

    /// Identify one stable calendar authority.
    fn identity(&self) -> Self::Identity {
        7
    }

    /// Return one valid service-calendar bucket.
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
    /// Return exact held cohort bounds or the configured rejection.
    fn observe_cohort_calendar(
        &mut self,
        _as_of: f64,
    ) -> Result<DemandShockCohortCalendarObservation, Self::Error> {
        self.bounds_calls += 1;
        // candidate history rejection must retain its own public failure class
        if self.fail_bounds {
            return Err("calendar rejected");
        }
        Ok(DemandShockCohortCalendarObservation {
            recent_start: NOW - 21.0 * 86_400.0,
            reference_start: NOW - 2.0 * 365.0 * 86_400.0,
        })
    }
}

/// Reject decay because every candidate fixture uses empty demand history.
struct NoDecay;

impl ForecastDemandShockPow2Port for NoDecay {
    /// Empty held history cannot request decay work.
    fn pow2(&mut self, _exponent: f64) -> f64 {
        panic!("empty demand history requested decay")
    }
}

enum Reply {
    Value {
        estimate: &'static str,
        rollover: &'static str,
    },
    Missing,
    Failed(&'static str),
}

/// Record optional history and carry for one held slot build.
struct Builder {
    calls: usize,
    name: &'static str,
    replies: VecDeque<Reply>,
    trace: Rc<RefCell<Vec<String>>>,
}

impl Builder {
    /// Construct one ordered build fixture.
    fn new(
        name: &'static str,
        replies: impl IntoIterator<Item = Reply>,
        trace: Rc<RefCell<Vec<String>>>,
    ) -> Self {
        Self {
            calls: 0,
            name,
            replies: replies.into_iter().collect(),
            trace,
        }
    }
}

/// Encode absence, baseline history or explicit candidate history.
fn history_token(history: Option<&ForecastHistoricalCandidateEstimate>) -> String {
    history.map_or_else(
        || "none".to_owned(),
        |estimate| {
            estimate.demand_shock_adjustment.map_or_else(
                || format!("baseline:p={}", estimate.numeric.full_probability),
                |adjustment| {
                    format!(
                        "candidate:p={}:delta={}",
                        estimate.numeric.full_probability, adjustment.occupied_share_delta
                    )
                },
            )
        },
    )
}

impl ForecastScheduleHistoricalBuildPort<Slot, Token, Token, Token> for Builder {
    type Error = &'static str;
    type BuildFuture<'a>
        = Ready<Result<Option<ForecastScheduleSlotBuild<Token, Token>>, Self::Error>>
    where
        Self: 'a,
        Slot: 'a,
        Token: 'a;

    /// Record exact history before returning one configured build result.
    fn build<'a>(
        &'a mut self,
        capture: ForecastScheduleHistoricalBuildCapture<'a, Slot, Token, Token>,
    ) -> Self::BuildFuture<'a>
    where
        Slot: 'a,
        Token: 'a,
    {
        self.calls += 1;
        self.trace.borrow_mut().push(format!(
            "{}:{}:history={}:roll={}",
            self.name,
            capture.slot().0,
            history_token(capture.historical()),
            capture.rollover_demand().0,
        ));
        ready(
            match self.replies.pop_front().expect("configured build reply") {
                Reply::Value { estimate, rollover } => Ok(Some(ForecastScheduleSlotBuild::new(
                    Token(estimate),
                    Token(rollover),
                ))),
                Reply::Missing => Ok(None),
                Reply::Failed(error) => Err(error),
            },
        )
    }
}

/// Record candidate history beside the exact candidate build.
struct Telemetry {
    calls: usize,
    failure: Option<&'static str>,
    trace: Rc<RefCell<Vec<String>>>,
}

impl ForecastScheduleHistoricalCandidateTelemetry<Token, Token> for Telemetry {
    type Error = &'static str;

    /// Record candidate evidence before optionally rejecting publication.
    fn record_candidate(
        &mut self,
        historical: Option<&ForecastHistoricalCandidateEstimate>,
        candidate: &ForecastScheduleSlotBuild<Token, Token>,
    ) -> Result<(), Self::Error> {
        self.calls += 1;
        self.trace.borrow_mut().push(format!(
            "telemetry:history={}:estimate={}:roll={}",
            history_token(historical),
            candidate.estimate().0,
            candidate.next_rollover_demand().0,
        ));
        self.failure.map_or(Ok(()), Err)
    }
}

/// Construct independent baseline and candidate carry.
fn state() -> ForecastScheduleSlotModeState<Token, Token> {
    ForecastScheduleSlotModeState::new(Token("baseline-0"), Token("candidate-0"), Vec::new())
}

/// Consume one published output without cloning its estimate.
fn published(
    outcome: ForecastScheduleSlotModeOutcome<Token>,
) -> (
    crate::jobs::forecast_schedule_slot_mode::ForecastScheduleSlotSelection,
    Token,
) {
    match outcome {
        ForecastScheduleSlotModeOutcome::Published {
            estimate,
            selection,
        } => (selection, estimate),
        ForecastScheduleSlotModeOutcome::SkippedMissingBaseline => {
            panic!("expected published slot")
        }
    }
}

/// Empty historical input still builds baseline and enabled candidate slots with None.
#[test]
fn empty_history_does_not_skip_live_baseline_or_candidate_builds() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut baseline = Builder::new(
        "baseline",
        [Reply::Value {
            estimate: "baseline-estimate",
            rollover: "baseline-1",
        }],
        Rc::clone(&trace),
    );
    let mut candidate = Builder::new(
        "candidate",
        [Reply::Value {
            estimate: "candidate-estimate",
            rollover: "candidate-1",
        }],
        Rc::clone(&trace),
    );
    let mut telemetry = Telemetry {
        calls: 0,
        failure: None,
        trace: Rc::clone(&trace),
    };
    let mut state = state();
    let mut projection = Projection::default();
    let mut calendar = Calendar::default();
    let mut pow2 = NoDecay;
    let rows = [];
    let history = [];
    let result = block_on(run_forecast_schedule_historical_slot(
        &mut state,
        ForecastScheduleDemandShockMode::On,
        &Slot("empty-history"),
        || Some(Token("cancelled")),
        historical_input(&rows),
        DemandShockAdjustmentHistory::Raw(&history),
        &mut projection,
        &mut calendar,
        &mut pow2,
        &mut baseline,
        &mut candidate,
        &mut telemetry,
    ))
    .unwrap();
    let (selection, estimate) = published(result);

    assert_eq!(
        selection,
        crate::jobs::forecast_schedule_slot_mode::ForecastScheduleSlotSelection::Candidate
    );
    assert_eq!(estimate, Token("candidate-estimate"));
    assert_eq!(projection.calls, Vec::<usize>::new());
    assert_eq!(calendar.bounds_calls, 0);
    assert_eq!(telemetry.calls, 1);
    assert_eq!(
        *trace.borrow(),
        [
            "baseline:empty-history:history=none:roll=baseline-0",
            "candidate:empty-history:history=none:roll=candidate-0",
            "telemetry:history=none:estimate=candidate-estimate:roll=candidate-1",
        ]
    );
}

/// Off mode prepares and passes baseline history without evaluating candidate history.
#[test]
fn off_mode_builds_only_the_prepared_baseline() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut baseline = Builder::new(
        "baseline",
        [Reply::Value {
            estimate: "baseline-estimate",
            rollover: "baseline-1",
        }],
        Rc::clone(&trace),
    );
    let mut candidate = Builder::new("candidate", [], Rc::clone(&trace));
    let mut telemetry = Telemetry {
        calls: 0,
        failure: None,
        trace: Rc::clone(&trace),
    };
    let mut state = state();
    let mut projection = Projection::default();
    let mut calendar = Calendar {
        fail_bounds: true,
        ..Calendar::default()
    };
    let mut pow2 = NoDecay;
    let rows = [crossing(123.0, false)];
    let history = [];
    let result = block_on(run_forecast_schedule_historical_slot(
        &mut state,
        ForecastScheduleDemandShockMode::Off,
        &Slot("off"),
        || None,
        historical_input(&rows),
        DemandShockAdjustmentHistory::Raw(&history),
        &mut projection,
        &mut calendar,
        &mut pow2,
        &mut baseline,
        &mut candidate,
        &mut telemetry,
    ))
    .unwrap();
    let (selection, estimate) = published(result);

    assert_eq!(
        selection,
        crate::jobs::forecast_schedule_slot_mode::ForecastScheduleSlotSelection::Baseline
    );
    assert_eq!(estimate, Token("baseline-estimate"));
    assert_eq!(candidate.calls, 0);
    assert_eq!(telemetry.calls, 0);
    assert_eq!(calendar.bounds_calls, 0);
    assert_eq!(
        *trace.borrow(),
        ["baseline:off:history=baseline:p=0:roll=baseline-0"]
    );
}

/// Enabled mode reuses one normalized preparation and records exact candidate evidence.
#[test]
fn enabled_candidate_reuses_prepared_samples_and_exact_baseline_probability() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut baseline = Builder::new(
        "baseline",
        [Reply::Value {
            estimate: "baseline-estimate",
            rollover: "baseline-1",
        }],
        Rc::clone(&trace),
    );
    let mut candidate = Builder::new(
        "candidate",
        [Reply::Value {
            estimate: "candidate-estimate",
            rollover: "candidate-1",
        }],
        Rc::clone(&trace),
    );
    let mut telemetry = Telemetry {
        calls: 0,
        failure: None,
        trace: Rc::clone(&trace),
    };
    let mut state = state();
    let mut projection = Projection::default();
    let mut calendar = Calendar::default();
    let mut pow2 = NoDecay;
    let rows = [
        crossing(123.0, false),
        crossing(123.0, false),
        crossing(456.0, false),
        crossing(789.0, false),
    ];
    let history = [];
    let result = block_on(run_forecast_schedule_historical_slot(
        &mut state,
        ForecastScheduleDemandShockMode::On,
        &Slot("on"),
        || None,
        historical_input(&rows),
        DemandShockAdjustmentHistory::Raw(&history),
        &mut projection,
        &mut calendar,
        &mut pow2,
        &mut baseline,
        &mut candidate,
        &mut telemetry,
    ))
    .unwrap();
    let (selection, estimate) = published(result);

    assert_eq!(
        selection,
        crate::jobs::forecast_schedule_slot_mode::ForecastScheduleSlotSelection::Candidate
    );
    assert_eq!(estimate, Token("candidate-estimate"));
    assert_eq!(projection.calls, [0, 2, 3]);
    assert_eq!(calendar.bounds_calls, 1);
    assert_eq!(
        *trace.borrow(),
        [
            "baseline:on:history=baseline:p=0:roll=baseline-0",
            "candidate:on:history=candidate:p=0:delta=0:roll=candidate-0",
            "telemetry:history=candidate:p=0:delta=0:estimate=candidate-estimate:roll=candidate-1",
        ]
    );
}

/// Shadow mode still builds and observes candidate history while publishing baseline.
#[test]
fn shadow_mode_records_candidate_but_moves_baseline_estimate() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut baseline = Builder::new(
        "baseline",
        [Reply::Value {
            estimate: "baseline-estimate",
            rollover: "baseline-1",
        }],
        Rc::clone(&trace),
    );
    let mut candidate = Builder::new(
        "candidate",
        [Reply::Value {
            estimate: "candidate-estimate",
            rollover: "candidate-1",
        }],
        Rc::clone(&trace),
    );
    let mut telemetry = Telemetry {
        calls: 0,
        failure: None,
        trace: Rc::clone(&trace),
    };
    let mut state = state();
    let mut projection = Projection::default();
    let mut calendar = Calendar::default();
    let mut pow2 = NoDecay;
    let rows = [crossing(123.0, false)];
    let history = [];
    let result = block_on(run_forecast_schedule_historical_slot(
        &mut state,
        ForecastScheduleDemandShockMode::Shadow,
        &Slot("shadow"),
        || None,
        historical_input(&rows),
        DemandShockAdjustmentHistory::Raw(&history),
        &mut projection,
        &mut calendar,
        &mut pow2,
        &mut baseline,
        &mut candidate,
        &mut telemetry,
    ))
    .unwrap();
    let (selection, estimate) = published(result);

    assert_eq!(
        selection,
        crate::jobs::forecast_schedule_slot_mode::ForecastScheduleSlotSelection::Baseline
    );
    assert_eq!(estimate, Token("baseline-estimate"));
    assert_eq!(telemetry.calls, 1);
    assert_eq!(state.baseline_rollover_demand(), &Token("baseline-1"));
    assert_eq!(state.candidate_rollover_demand(), &Token("candidate-1"));
}

/// Historical preparation and baseline build failures remain separate classes.
#[test]
fn preparation_and_baseline_failures_are_not_reinterpreted() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut baseline = Builder::new("baseline", [], Rc::clone(&trace));
    let mut candidate = Builder::new("candidate", [], Rc::clone(&trace));
    let mut telemetry = Telemetry {
        calls: 0,
        failure: None,
        trace: Rc::clone(&trace),
    };
    let mut state = state();
    let mut projection = Projection::default();
    let mut calendar = Calendar::default();
    let mut pow2 = NoDecay;
    let invalid = [crossing(123.0, true)];
    let history = [];
    let mut invalid_input = historical_input(&invalid);
    invalid_input.profile.calendar_total_pressure = 0.1;
    let preparation = block_on(run_forecast_schedule_historical_slot(
        &mut state,
        ForecastScheduleDemandShockMode::On,
        &Slot("invalid"),
        || None,
        invalid_input,
        DemandShockAdjustmentHistory::Raw(&history),
        &mut projection,
        &mut calendar,
        &mut pow2,
        &mut baseline,
        &mut candidate,
        &mut telemetry,
    ));
    assert!(matches!(
        preparation,
        Err(ForecastScheduleHistoricalSlotError::HistoricalPreparation(
            _
        ))
    ));
    assert_eq!(baseline.calls, 0);

    let rows = [];
    let mut baseline = Builder::new(
        "baseline",
        [Reply::Failed("baseline failed")],
        Rc::clone(&trace),
    );
    let baseline_failure = block_on(run_forecast_schedule_historical_slot(
        &mut state,
        ForecastScheduleDemandShockMode::On,
        &Slot("baseline-failure"),
        || None,
        historical_input(&rows),
        DemandShockAdjustmentHistory::Raw(&history),
        &mut projection,
        &mut calendar,
        &mut pow2,
        &mut baseline,
        &mut candidate,
        &mut telemetry,
    ));
    assert_eq!(
        baseline_failure,
        Err(ForecastScheduleHistoricalSlotError::Baseline(
            "baseline failed"
        ))
    );
}

/// Candidate historical, build, missing-state and telemetry failures stay distinct.
#[test]
fn candidate_failure_classes_preserve_the_exact_failed_phase() {
    let run = |reply: Reply, fail_calendar: bool, telemetry_failure: Option<&'static str>| {
        let trace = Rc::new(RefCell::new(Vec::new()));
        let mut baseline = Builder::new(
            "baseline",
            [Reply::Value {
                estimate: "baseline-estimate",
                rollover: "baseline-1",
            }],
            Rc::clone(&trace),
        );
        let mut candidate = Builder::new("candidate", [reply], Rc::clone(&trace));
        let mut telemetry = Telemetry {
            calls: 0,
            failure: telemetry_failure,
            trace,
        };
        let mut state = state();
        let mut projection = Projection::default();
        let mut calendar = Calendar {
            fail_bounds: fail_calendar,
            ..Calendar::default()
        };
        let mut pow2 = NoDecay;
        let rows = [crossing(123.0, false)];
        let history = [];
        block_on(run_forecast_schedule_historical_slot(
            &mut state,
            ForecastScheduleDemandShockMode::On,
            &Slot("failure"),
            || None,
            historical_input(&rows),
            DemandShockAdjustmentHistory::Raw(&history),
            &mut projection,
            &mut calendar,
            &mut pow2,
            &mut baseline,
            &mut candidate,
            &mut telemetry,
        ))
    };

    assert!(matches!(
        run(
            Reply::Value {
                estimate: "unused",
                rollover: "unused"
            },
            true,
            None
        ),
        Err(ForecastScheduleHistoricalSlotError::CandidateHistorical(_))
    ));
    assert_eq!(
        run(Reply::Failed("candidate failed"), false, None),
        Err(ForecastScheduleHistoricalSlotError::Candidate(
            "candidate failed"
        ))
    );
    assert_eq!(
        run(Reply::Missing, false, None),
        Err(ForecastScheduleHistoricalSlotError::State(
            ForecastScheduleHistoricalSlotStateError::CandidateBuildMissing
        ))
    );
    assert_eq!(
        run(
            Reply::Value {
                estimate: "candidate",
                rollover: "candidate-1"
            },
            false,
            Some("telemetry failed")
        ),
        Err(ForecastScheduleHistoricalSlotError::CandidateTelemetry(
            "telemetry failed"
        ))
    );
}
