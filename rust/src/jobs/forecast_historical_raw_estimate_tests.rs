use super::*;
use std::{cell::RefCell, convert::Infallible, rc::Rc};

use crate::jobs::{
    forecast_demand_shock_adjustment::DemandShockAdjustmentHistory,
    forecast_demand_shock_cohorts::DemandShockCohortCalendarObservation,
    forecast_demand_shock_history::{
        DemandShockCrossing, DemandShockPacificProjection, DemandShockPacificServiceCalendar,
    },
    forecast_historical_factors::{ForecastHistoricalCount, ForecastHistoricalRecordSummary},
    forecast_historical_raw_estimator_input::ForecastHistoricalRawTargetProfileRequest,
    forecast_historical_sample_preparation::{
        ForecastHistoricalAuditId, ForecastHistoricalAuditRef,
        ForecastHistoricalComparableObservation, ForecastHistoricalComparableOccurrence,
        ForecastHistoricalCrossing, ForecastHistoricalRawCapacities,
    },
    forecast_worker_input::ForecastWorkerRawRouteId,
};

const TARGET: f64 = 500.0;
const NOW: f64 = 1_000.0;
const ORACLE_BEGIN: &str = "forecast historical raw estimate oracle begin";
const ORACLE_END: &str = "forecast historical raw estimate oracle end";

type TestEstimateResult = Result<
    Option<ForecastHistoricalCandidateEstimate>,
    ForecastHistoricalRawEstimateError<
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        ForecastHistoricalDeferredFactorError<ForecastHistoricalRecordSummaryError>,
    >,
>;

/// Build one canonical raw history row.
fn crossing(label: &str, departure_time: i64, cancelled: bool) -> crate::contract::Crossing {
    crate::contract::Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: None,
        departure_id: "5".to_owned(),
        departure_time: departure_time as f64,
        drive_up_capacity: 80.0,
        capacity_report_updated_at: None,
        has_drive_up: true,
        has_reservations: false,
        is_cancelled: cancelled,
        reservable_capacity: 20.0,
        total_capacity: 100.0,
        vessel_id: None,
        vessel_name: Some(Some(label.to_owned())),
    }
}

/// Borrow the visible row label from its canonical field.
fn label(crossing: &crate::contract::Crossing) -> &str {
    crossing
        .vessel_name
        .as_ref()
        .and_then(Option::as_deref)
        .unwrap_or("")
}

/// Borrow the fixture-only label from a schedule-backed historical projection.
fn historical_label<'a>(crossing: &'a ForecastHistoricalCrossing<'a>) -> &'a str {
    crossing.schedule_source().map_or("", label)
}

/// Bind canonical and raw fields into one validated raw estimator occurrence.
fn raw_occurrence<'a>(
    crossing: &'a crate::contract::Crossing,
    int4_route: bool,
) -> ForecastHistoricalRawOccurrence<'a> {
    let route = |value: i32| {
        // keep actual int4 and text route shapes distinct
        if int4_route {
            ForecastWorkerRawRouteId::Int4(value)
        } else {
            ForecastWorkerRawRouteId::Text(value.to_string())
        }
    };
    let comparable = ForecastHistoricalComparableOccurrence::new(
        crossing,
        ForecastHistoricalComparableObservation {
            arrival_id: route(14),
            audit_id: ForecastHistoricalAuditId::Text(label(crossing).to_owned()),
            capacities: ForecastHistoricalRawCapacities {
                drive_up_capacity: Some(80.0),
                reservable_capacity: Some(20.0),
                total_capacity: Some(100.0),
            },
            departure_id: route(5),
        },
    )
    .unwrap();
    ForecastHistoricalRawOccurrence::new(
        comparable,
        crate::jobs::forecast_historical_factors::ForecastHistoricalDepartureTime::new(
            crossing.departure_time as i64,
        )
        .unwrap(),
    )
    .unwrap()
}

/// Encode one raw route value without collapsing numeric-looking text.
fn route_id_token(route_id: ForecastWorkerRouteIdRef<'_>) -> String {
    match route_id {
        ForecastWorkerRouteIdRef::Int4(value) => format!("i{value}"),
        ForecastWorkerRouteIdRef::Text(value) => format!("s{value}"),
    }
}

/// Return one neutral internally consistent target profile.
const fn profile() -> ForecastHistoricalRawEstimateProfile<'static> {
    ForecastHistoricalRawEstimateProfile {
        calendar_total_pressure: 0.0,
        days_until_holiday: None,
        holiday_name: None,
        is_holiday_date: false,
        is_holiday_window: false,
        local: ForecastWeightLocalTime {
            hour: 12.0,
            minute: 0.0,
            month: 1.0,
            ordinal: 5.0,
            utc_offset_minutes: -480.0,
        },
        school_break_name: None,
        school_break_pressure: 0.0,
        sports_event_pressure: 0.0,
        sports_team_name: None,
        summer_weekend_pressure: 0.0,
        terminal: None,
    }
}

/// Record target and per-row held requests in exact execution order.
struct RecordingHeld {
    events: Rc<RefCell<Vec<String>>>,
    profile: ForecastHistoricalRawEstimateProfile<'static>,
}

impl ForecastHistoricalRawTargetProfilePort for RecordingHeld {
    type Error = &'static str;
    type Profile = ForecastHistoricalRawEstimateProfile<'static>;

    /// Record one effective route before raw selection.
    fn prepare_target_profile(
        &mut self,
        request: ForecastHistoricalRawTargetProfileRequest<'_>,
    ) -> Result<Self::Profile, Self::Error> {
        self.events.borrow_mut().push(format!(
            "profile:{}>{}@{}",
            route_id_token(request.arrival_id),
            route_id_token(request.departure_id),
            request.target_departure_time
        ));
        Ok(self.profile)
    }
}

impl ForecastHistoricalRawWeightProjection for RecordingHeld {
    type Error = Infallible;

    /// Record one uncached row and return its held crossing-local inputs.
    fn project_raw_weight_crossing(
        &mut self,
        request: ForecastHistoricalRawWeightRequest<'_, '_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
        assert_eq!(request.target_departure_time, TARGET);
        self.events.borrow_mut().push(format!(
            "weight:{}>{}:{}",
            route_id_token(request.effective_arrival_id),
            route_id_token(request.effective_departure_id),
            historical_label(request.occurrence.crossing)
        ));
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
                hour: 12.0,
                minute: 0.0,
                month: 1.0,
                ordinal: 5.0,
                utc_offset_minutes: -480.0,
            },
            target_minus_crossing_weeks: 2.0,
        })
    }
}

/// Provide one closed local and demand calendar authority.
#[derive(Default)]
struct FixtureCalendar {
    local_effects: usize,
}

impl ForecastLocalCalendarProjection for FixtureCalendar {
    type Error = &'static str;
    type Identity = u8;

    /// Identify one stable fixture calendar.
    fn identity(&self) -> Self::Identity {
        7
    }

    /// Project every finite fixture into one ordinary Monday hour.
    fn project_local_millis(
        &mut self,
        _epoch_millis: f64,
    ) -> Result<
        Option<crate::jobs::forecast_historical_candidates::ForecastLocalCalendar>,
        Self::Error,
    > {
        self.local_effects += 1;
        Ok(crate::jobs::forecast_historical_candidates::ForecastLocalCalendar::new(2026, 1, 5, 12))
    }

    /// Keep every local-day shift outside an empty holiday set.
    fn shift_local_days(
        &mut self,
        _epoch_millis: f64,
        _days: i8,
    ) -> Result<
        Option<crate::jobs::forecast_historical_candidates::ForecastLocalCalendar>,
        Self::Error,
    > {
        self.local_effects += 1;
        Ok(crate::jobs::forecast_historical_candidates::ForecastLocalCalendar::new(2026, 1, 5, 12))
    }
}

impl DemandShockPacificProjection for FixtureCalendar {
    type Error = &'static str;
    type Identity = u8;

    /// Identify the same stable demand calendar authority.
    fn identity(&self) -> Self::Identity {
        7
    }

    /// Return one valid Pacific service-calendar projection.
    fn project_pacific_service_calendar(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error> {
        Ok(DemandShockPacificServiceCalendar::new(
            12,
            1,
            "2026-01-05".to_owned(),
            0,
        ))
    }
}

impl DemandShockCohortCalendarPort for FixtureCalendar {
    /// Return exact held windows for the empty demand history.
    fn observe_cohort_calendar(
        &mut self,
        _as_of: f64,
    ) -> Result<DemandShockCohortCalendarObservation, Self::Error> {
        Ok(DemandShockCohortCalendarObservation {
            recent_start: -1_000.0,
            reference_start: -10_000.0,
        })
    }
}

/// Reject decay because the candidate fixtures use empty demand history.
struct NoDecay;

impl ForecastDemandShockPow2Port for NoDecay {
    /// Empty demand history cannot request a decay calculation.
    fn pow2(&mut self, _exponent: f64) -> f64 {
        panic!("empty demand history requested decay")
    }
}

/// Record exact audit placement and retained selected-row count.
struct RecordingAudit {
    events: Rc<RefCell<Vec<String>>>,
    reject: bool,
}

impl ForecastHistoricalAuditSink for RecordingAudit {
    type Error = &'static str;

    /// Record the source now clock and selected normalized row count.
    fn emit_historical_audit(
        &mut self,
        audit: ForecastHistoricalAuditRef<'_>,
    ) -> Result<(), Self::Error> {
        self.events
            .borrow_mut()
            .push(format!("audit:{}@{}", audit.samples().len(), audit.as_of()));
        // configured rejection stops before deferred summary and numeric factors
        if self.reject {
            return Err("audit failed");
        }
        Ok(())
    }
}

/// Build two raw rows where only the second survives selection.
fn rows() -> Vec<crate::contract::Crossing> {
    vec![
        crossing("cancelled", 100, true),
        crossing("selected", 200, false),
    ]
}

/// Bind row zero as int4 and row one as numeric-looking text.
fn occurrences(rows: &[crate::contract::Crossing]) -> Vec<ForecastHistoricalRawOccurrence<'_>> {
    rows.iter()
        .enumerate()
        .map(|(index, crossing)| raw_occurrence(crossing, index == 0))
        .collect()
}

/// Return one explicit held-history summary fixture.
fn explicit_summary() -> ForecastHistoricalRecordSummary {
    ForecastHistoricalRecordSummary {
        history_years: ForecastHistoricalCount::new(3).unwrap(),
        total_sailings: ForecastHistoricalCount::new(99).unwrap(),
    }
}

/// Execute one explicit baseline or candidate diagnostic request.
fn run_explicit(
    rows: &[crate::contract::Crossing],
    audit_enabled: bool,
    summary: Option<ForecastHistoricalRecordSummary>,
    candidate: bool,
    reject_audit: bool,
) -> (TestEstimateResult, Vec<String>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut held = RecordingHeld {
        events: Rc::clone(&events),
        profile: profile(),
    };
    let mut calendar = FixtureCalendar::default();
    let mut audit = RecordingAudit {
        events: Rc::clone(&events),
        reject: reject_audit,
    };
    let history: &[DemandShockCrossing] = &[];
    let demand_shock = candidate.then_some(ForecastHistoricalEstimatorDemandShock {
        as_of: 900.0,
        baseline_full_probability: 0.42,
        history: DemandShockAdjustmentHistory::Raw(history),
    });
    let result = estimate_historical_raw(
        ForecastHistoricalRawEstimateInput {
            mode: ForecastHistoricalRawEstimateMode::Explicit(
                ForecastHistoricalRawEstimateExplicit {
                    arrival_id: "explicit-a",
                    audit: audit_enabled,
                    demand_shock,
                    departure_id: "explicit-d",
                    persisted_full_bias: None,
                    record_summary: summary,
                },
            ),
            now_epoch_seconds: NOW,
            occurrences: occurrences(rows),
            target_departure_time: TARGET,
            target_total_capacity: 100.0,
        },
        &BTreeSet::new(),
        &mut held,
        &mut calendar,
        &mut NoDecay,
        &mut audit,
    );
    let recorded = events.borrow().clone();
    (result, recorded)
}

/// Encode only source-visible result fields for the actual differential.
fn result_token(estimate: &ForecastHistoricalCandidateEstimate) -> String {
    format!(
        "adjustment={};prob=x{:016x};sample={};factor={}",
        estimate.demand_shock_adjustment.is_some(),
        estimate.numeric.full_probability.to_bits(),
        estimate.numeric.sample_size,
        estimate.factors[0].detail
    )
}

/// Execute baseline, summary, candidate, implicit and none vectors.
fn protocol_lines() -> Vec<String> {
    let rows = rows();
    let (baseline, baseline_events) = run_explicit(&rows, true, None, false, false);
    let baseline = baseline.unwrap().unwrap();
    let (summary, summary_events) =
        run_explicit(&rows, true, Some(explicit_summary()), false, false);
    let summary = summary.unwrap().unwrap();
    let (candidate, candidate_events) = run_explicit(&rows, true, None, true, false);
    let candidate = candidate.unwrap().unwrap();

    let events = Rc::new(RefCell::new(Vec::new()));
    let mut held = RecordingHeld {
        events: Rc::clone(&events),
        profile: profile(),
    };
    let mut calendar = FixtureCalendar::default();
    let mut audit = RecordingAudit {
        events: Rc::clone(&events),
        reject: false,
    };
    let implicit = estimate_historical_raw(
        ForecastHistoricalRawEstimateInput {
            mode: ForecastHistoricalRawEstimateMode::Implicit,
            now_epoch_seconds: NOW,
            occurrences: occurrences(&rows),
            target_departure_time: TARGET,
            target_total_capacity: 100.0,
        },
        &BTreeSet::new(),
        &mut held,
        &mut calendar,
        &mut NoDecay,
        &mut audit,
    )
    .unwrap()
    .unwrap();
    let implicit_events = events.borrow().clone();

    let empty_rows = [];
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut held = RecordingHeld {
        events: Rc::clone(&events),
        profile: profile(),
    };
    let mut calendar = FixtureCalendar::default();
    let mut audit = RecordingAudit {
        events: Rc::clone(&events),
        reject: false,
    };
    let empty = estimate_historical_raw(
        ForecastHistoricalRawEstimateInput {
            mode: ForecastHistoricalRawEstimateMode::Implicit,
            now_epoch_seconds: NOW,
            occurrences: occurrences(&empty_rows),
            target_departure_time: TARGET,
            target_total_capacity: 100.0,
        },
        &BTreeSet::new(),
        &mut held,
        &mut calendar,
        &mut NoDecay,
        &mut audit,
    )
    .unwrap();
    let empty_events = events.borrow().clone();

    vec![
        format!(
            "baseline={};events={}",
            result_token(&baseline),
            baseline_events.join(",")
        ),
        format!(
            "summary={};events={}",
            result_token(&summary),
            summary_events.join(",")
        ),
        format!(
            "candidate={};events={}",
            result_token(&candidate),
            candidate_events.join(",")
        ),
        format!(
            "implicit={};events={}",
            result_token(&implicit),
            implicit_events.join(",")
        ),
        format!(
            "empty={};events={}",
            empty.is_some(),
            empty_events.join(",")
        ),
    ]
}

/// Preserve complete raw-to-held output and phase ordering vectors.
#[test]
fn closed_oracle_vectors() {
    let lines = protocol_lines();
    assert_eq!(lines.len(), 5);
    // checker-only output keeps focused tests quiet
    if std::env::var_os("FORECAST_HISTORICAL_RAW_ESTIMATE_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}");
        // preserve baseline, summary, candidate, implicit and empty order
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}

/// Audit only selected rows while fallback factors summarize all raw rows.
#[test]
fn explicit_baseline_runs_uncached_and_summarizes_whole_raw_input() {
    let rows = rows();
    let (result, events) = run_explicit(&rows, true, None, false, false);
    let result = result.unwrap().unwrap();

    assert_eq!(
        events,
        [
            "profile:sexplicit-a>sexplicit-d@500",
            "weight:sexplicit-a>sexplicit-d:selected",
            "audit:1@1000",
        ]
    );
    assert!(result.demand_shock_adjustment.is_none());
    assert!(result.factors[0].detail.contains("2 total sailings"));
}

/// Explicit summary suppresses whole-raw fallback while retaining audit order.
#[test]
fn explicit_summary_reaches_final_factors() {
    let rows = rows();
    let (result, events) = run_explicit(&rows, true, Some(explicit_summary()), false, false);
    let result = result.unwrap().unwrap();

    assert_eq!(events.last().map(String::as_str), Some("audit:1@1000"));
    assert!(result.factors[0].detail.contains("99 total sailings"));
    assert!(result.factors[0].detail.contains("3 years"));
}

/// Candidate controls remain explicit and keep their independent as-of clock.
#[test]
fn explicit_candidate_runs_after_the_same_selected_audit() {
    let rows = rows();
    let (result, events) = run_explicit(&rows, true, None, true, false);
    let result = result.unwrap().unwrap();

    assert_eq!(events.last().map(String::as_str), Some("audit:1@1000"));
    assert!(result.demand_shock_adjustment.is_some());
    assert_eq!(result.numeric.full_probability, 0.42);
}

/// Implicit work uses first-row raw route shape and starts no explicit audit.
#[test]
fn implicit_route_stays_raw_for_profile_and_each_weight() {
    let rows = rows();
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut held = RecordingHeld {
        events: Rc::clone(&events),
        profile: profile(),
    };
    let mut calendar = FixtureCalendar::default();
    let mut audit = RecordingAudit {
        events: Rc::clone(&events),
        reject: false,
    };
    let result = estimate_historical_raw(
        ForecastHistoricalRawEstimateInput {
            mode: ForecastHistoricalRawEstimateMode::Implicit,
            now_epoch_seconds: NOW,
            occurrences: occurrences(&rows),
            target_departure_time: TARGET,
            target_total_capacity: 100.0,
        },
        &BTreeSet::new(),
        &mut held,
        &mut calendar,
        &mut NoDecay,
        &mut audit,
    )
    .unwrap()
    .unwrap();

    assert_eq!(
        events.borrow().as_slice(),
        ["profile:i14>i5@500", "weight:i14>i5:selected"]
    );
    assert!(result.demand_shock_adjustment.is_none());
}

/// Empty and fully rejected raw input never starts weight or audit work.
#[test]
fn no_selected_rows_stop_after_the_target_profile() {
    let empty_rows = [];
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut held = RecordingHeld {
        events: Rc::clone(&events),
        profile: profile(),
    };
    let mut calendar = FixtureCalendar::default();
    let mut audit = RecordingAudit {
        events: Rc::clone(&events),
        reject: false,
    };
    let empty = estimate_historical_raw(
        ForecastHistoricalRawEstimateInput {
            mode: ForecastHistoricalRawEstimateMode::Implicit,
            now_epoch_seconds: NOW,
            occurrences: occurrences(&empty_rows),
            target_departure_time: TARGET,
            target_total_capacity: 100.0,
        },
        &BTreeSet::new(),
        &mut held,
        &mut calendar,
        &mut NoDecay,
        &mut audit,
    )
    .unwrap();
    assert!(empty.is_none());
    assert_eq!(events.borrow().as_slice(), ["profile:s>s@500"]);

    let rejected_rows = [crossing("cancelled", 100, true)];
    events.borrow_mut().clear();
    let rejected = estimate_historical_raw(
        ForecastHistoricalRawEstimateInput {
            mode: ForecastHistoricalRawEstimateMode::Implicit,
            now_epoch_seconds: NOW,
            occurrences: occurrences(&rejected_rows),
            target_departure_time: TARGET,
            target_total_capacity: 100.0,
        },
        &BTreeSet::new(),
        &mut held,
        &mut calendar,
        &mut NoDecay,
        &mut audit,
    )
    .unwrap();
    assert!(rejected.is_none());
    assert_eq!(events.borrow().as_slice(), ["profile:i14>i5@500"]);
}

/// Audit rejection stops before numeric factors can resolve raw summary custody.
#[test]
fn audit_rejection_preserves_phase_error() {
    let rows = rows();
    let (result, events) = run_explicit(&rows, true, None, false, true);

    assert!(matches!(
        result,
        Err(ForecastHistoricalRawEstimateError::Estimate(
            ForecastHistoricalEstimatorHeldError::Audit("audit failed")
        ))
    ));
    assert_eq!(events.last().map(String::as_str), Some("audit:1@1000"));
}

/// Derive weight, peak and factor holiday or pressure fields from one profile.
#[test]
fn one_profile_drives_every_overlapping_consumer() {
    let profile = ForecastHistoricalRawEstimateProfile {
        calendar_total_pressure: 0.17,
        days_until_holiday: Some(1.0),
        holiday_name: Some("holiday"),
        is_holiday_date: true,
        is_holiday_window: true,
        sports_event_pressure: 0.25,
        ..profile()
    };
    let weight = profile.weight_target();
    let peak = profile.peak_profile();
    let factors = profile.factor_extras();

    assert_eq!(weight.demand.total_pressure, peak.calendar_total_pressure);
    assert_eq!(
        weight.demand.sports_event_pressure,
        factors.sports_event_pressure
    );
    assert_eq!(weight.holiday.is_date, peak.is_holiday_date);
    assert_eq!(weight.holiday.is_window, peak.is_holiday_window);
    assert_eq!(factors.holiday_name, Some("holiday"));
}
