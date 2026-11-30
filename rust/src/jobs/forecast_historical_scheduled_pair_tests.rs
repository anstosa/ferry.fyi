use super::*;

use crate::jobs::{
    forecast_demand_shock_cohorts::DemandShockCohortCalendarObservation,
    forecast_demand_shock_history::{
        DemandShockPacificProjection, DemandShockPacificServiceCalendar,
    },
    forecast_historical_factors::{ForecastHistoricalCount, ForecastHistoricalRecordSummary},
    forecast_historical_sample_preparation::{
        ForecastHistoricalAuditId, ForecastHistoricalComparableObservation,
        ForecastHistoricalRawCapacities, ForecastHistoricalWeightOccurrence,
    },
    forecast_historical_sample_weight::{
        ForecastHistoricalSampleWeightCrossing, ForecastWeightDemandProfile,
        ForecastWeightHolidayFlags,
    },
    forecast_worker_input::ForecastWorkerRawRouteId,
};

const NOW: f64 = 1_782_154_800.0;
const TARGET_TIME: f64 = 1_782_158_400.0;
const ORACLE_BEGIN: &str = "forecast historical scheduled pair oracle begin";
const ORACLE_END: &str = "forecast historical scheduled pair oracle end";

/// Construct one canonical already-comparable source row.
fn crossing(departure_time: f64) -> crate::contract::Crossing {
    crate::contract::Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: None,
        departure_id: "5".to_owned(),
        departure_time,
        drive_up_capacity: 80.0,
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

/// Bind one canonical row to its exact raw production shapes.
fn occurrence(crossing: &crate::contract::Crossing) -> ForecastHistoricalComparableOccurrence<'_> {
    ForecastHistoricalComparableOccurrence::new(
        crossing,
        ForecastHistoricalComparableObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            audit_id: ForecastHistoricalAuditId::Null,
            capacities: ForecastHistoricalRawCapacities {
                drive_up_capacity: Some(80.0),
                reservable_capacity: Some(20.0),
                total_capacity: Some(100.0),
            },
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        },
    )
    .unwrap()
}

/// Construct the one profile shared by every scheduled phase.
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

/// Construct one exact already-held route history summary.
const fn record_summary() -> ForecastHistoricalRecordSummary {
    ForecastHistoricalRecordSummary {
        history_years: ForecastHistoricalCount::new(2).unwrap(),
        total_sailings: ForecastHistoricalCount::new(400).unwrap(),
    }
}

/// Build the scheduled input while retaining caller-owned crossing storage.
fn input<'a>(
    crossings: &'a [crate::contract::Crossing],
) -> ForecastHistoricalScheduledPairInput<'a, 'static, 'static> {
    ForecastHistoricalScheduledPairInput {
        comparable: crossings.iter().map(occurrence).collect(),
        now_epoch_seconds: NOW,
        persisted_full_bias: None,
        profile: profile(),
        record_summary: record_summary(),
        route_arrival_id: "14",
        route_departure_id: "5",
        target_departure_time: TARGET_TIME,
        target_total_capacity: 100.0,
    }
}

/// Record only the cache misses that require held crossing projection.
#[derive(Default)]
struct RecordingProjection {
    calls: Vec<usize>,
}

impl ForecastHistoricalWeightProjection for RecordingProjection {
    type Error = Infallible;

    /// Return the exact neutral crossing projection for one cache miss.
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

struct RejectProjection;

impl ForecastHistoricalWeightProjection for RejectProjection {
    type Error = &'static str;

    /// Reject one lazy cache miss without returning a substitute weight.
    fn project_weight_crossing(
        &mut self,
        target_departure_time: f64,
        _: ForecastHistoricalWeightOccurrence<'_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
        assert_eq!(target_departure_time, TARGET_TIME);
        Err("weight calendar")
    }
}

/// Preserve the exact failing occurrence before numeric baseline work starts.
#[test]
fn weight_projection_failure_remains_typed() {
    let crossings = [crossing(123.0)];
    let mut calendar = FixtureCalendar::default();
    let result = prepare_historical_scheduled_pair(
        input(&crossings),
        &mut RejectProjection,
        &mut calendar,
        &mut NoDecay::default(),
    );

    assert!(matches!(
        result,
        Err(ForecastHistoricalScheduledPairError::WeightProjection(
            ForecastHistoricalSamplePreparationError::WeightProjection {
                occurrence_index: 0,
                source: "weight calendar",
            }
        ))
    ));
    assert_eq!(calendar.bounds_calls, 0);
}

/// Provide one stable Pacific authority for an empty candidate history.
#[derive(Default)]
struct FixtureCalendar {
    bounds_calls: usize,
    fail_bounds: bool,
    projection_calls: usize,
}

impl DemandShockPacificProjection for FixtureCalendar {
    type Error = &'static str;
    type Identity = u8;

    /// Identify the one held calendar implementation.
    fn identity(&self) -> Self::Identity {
        7
    }

    /// Return a valid Pacific bucket if candidate history requests one.
    fn project_pacific_service_calendar(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error> {
        self.projection_calls += 1;
        Ok(DemandShockPacificServiceCalendar::new(
            8,
            7,
            "2026-07-05".to_owned(),
            7,
        ))
    }
}

impl DemandShockCohortCalendarPort for FixtureCalendar {
    /// Return the held two-year and twenty-one-day window boundaries.
    fn observe_cohort_calendar(
        &mut self,
        _as_of: f64,
    ) -> Result<DemandShockCohortCalendarObservation, Self::Error> {
        self.bounds_calls += 1;
        // a configured failure proves candidate errors remain phase-specific
        if self.fail_bounds {
            return Err("calendar rejected");
        }
        Ok(DemandShockCohortCalendarObservation {
            recent_start: NOW - 21.0 * 86_400.0,
            reference_start: NOW - 2.0 * 365.0 * 86_400.0,
        })
    }
}

/// Reject any decay request over an empty demand history.
#[derive(Default)]
struct NoDecay {
    calls: usize,
}

impl ForecastDemandShockPow2Port for NoDecay {
    /// Count an unexpected decay request without hiding it.
    fn pow2(&mut self, _exponent: f64) -> f64 {
        self.calls += 1;
        panic!("empty demand history requested decay")
    }
}

/// Encode exact binary64 output while normalizing only NaN payloads.
fn number_token(value: f64) -> String {
    // NaN payload bits are not part of the cross-runtime contract
    if value.is_nan() {
        "nan".to_owned()
    } else {
        format!("x{:016x}", value.to_bits())
    }
}

/// Encode one estimate in exact source field and factor order.
fn estimate_token(estimate: &ForecastHistoricalCandidateEstimate) -> String {
    let factors = estimate
        .factors
        .iter()
        .map(|factor| {
            format!(
                "{}|{}|{}",
                factor.label,
                factor.impact.as_str(),
                factor.detail
            )
        })
        .collect::<Vec<_>>()
        .join(";;");
    format!(
        "drive={};reserve={};prob={};risk={};route={};size={};weight={};adjustment={};factors={factors}",
        number_token(estimate.numeric.capacity.drive_up_capacity),
        estimate
            .numeric
            .capacity
            .reservable_capacity
            .map_or_else(|| "null".to_owned(), number_token),
        number_token(estimate.numeric.full_probability),
        estimate.numeric.full_risk.as_str(),
        estimate.numeric.route_class.as_str(),
        estimate.numeric.sample_size,
        number_token(estimate.numeric.weight),
        estimate.demand_shock_adjustment.map_or_else(
            || "absent".to_owned(),
            |adjustment| number_token(adjustment.occupied_share_delta),
        ),
    )
}

/// Reuse one private cache during preparation and no projection during candidate evaluation.
#[test]
fn baseline_prepares_once_and_candidate_reuses_normalized_samples() {
    let crossings = [
        crossing(123.0),
        crossing(123.0),
        crossing(456.0),
        crossing(789.0),
    ];
    let mut projection = RecordingProjection::default();
    let mut calendar = FixtureCalendar::default();
    let mut pow2 = NoDecay::default();
    let pair = prepare_historical_scheduled_pair(
        input(&crossings),
        &mut projection,
        &mut calendar,
        &mut pow2,
    )
    .unwrap()
    .unwrap();

    assert_eq!(projection.calls, vec![0, 2, 3]);
    assert_eq!(pair.baseline().numeric.sample_size, 4);
    assert_eq!(pair.baseline().numeric.weight, 4.95);
    assert_eq!(calendar.bounds_calls, 0);
    assert_eq!(calendar.projection_calls, 0);
    assert_eq!(pow2.calls, 0);

    let (baseline, candidate) = pair.into_parts();
    assert_eq!(
        candidate.baseline_full_probability(),
        baseline.numeric.full_probability
    );
    assert_eq!(candidate.now_epoch_seconds(), NOW);
    assert_eq!(candidate.route_arrival_id(), "14");
    assert_eq!(candidate.route_departure_id(), "5");
    let history = [];
    let candidate = candidate
        .estimate(
            DemandShockAdjustmentHistory::Raw(&history),
            &mut calendar,
            &mut pow2,
        )
        .unwrap();

    assert_eq!(projection.calls, vec![0, 2, 3]);
    assert_eq!(candidate.numeric.sample_size, baseline.numeric.sample_size);
    assert_eq!(candidate.numeric.weight, baseline.numeric.weight);
    assert_eq!(
        candidate.numeric.full_probability,
        baseline.numeric.full_probability
    );
    assert_eq!(
        candidate
            .demand_shock_adjustment
            .expect("explicit candidate retains zero adjustment")
            .occupied_share_delta,
        0.0
    );
    assert_eq!(pow2.calls, 0);
}

/// Keep candidate execution wholly caller-controlled after baseline preparation.
#[test]
fn candidate_continuation_starts_no_demand_work_until_consumed() {
    let crossings = [crossing(123.0)];
    let mut projection = RecordingProjection::default();
    let mut calendar = FixtureCalendar::default();
    let mut pow2 = NoDecay::default();
    let pair = prepare_historical_scheduled_pair(
        input(&crossings),
        &mut projection,
        &mut calendar,
        &mut pow2,
    )
    .unwrap()
    .unwrap();

    assert_eq!(pair.baseline().demand_shock_adjustment, None);
    assert_eq!(calendar.bounds_calls, 0);
    assert_eq!(calendar.projection_calls, 0);
    assert_eq!(pow2.calls, 0);
}

/// Stop empty scheduled history before eager daylight, projection or numeric work.
#[test]
fn empty_input_stops_before_cache_and_every_effect_boundary() {
    let mut projection = RecordingProjection::default();
    let mut calendar = FixtureCalendar::default();
    let mut pow2 = NoDecay::default();
    let result = prepare_historical_scheduled_pair(
        ForecastHistoricalScheduledPairInput {
            comparable: Vec::new(),
            now_epoch_seconds: NOW,
            persisted_full_bias: None,
            profile: profile(),
            record_summary: record_summary(),
            route_arrival_id: "14",
            route_departure_id: "5",
            target_departure_time: TARGET_TIME,
            target_total_capacity: 100.0,
        },
        &mut projection,
        &mut calendar,
        &mut pow2,
    )
    .unwrap();

    assert!(result.is_none());
    assert!(projection.calls.is_empty());
    assert_eq!(calendar.bounds_calls, 0);
    assert_eq!(calendar.projection_calls, 0);
    assert_eq!(pow2.calls, 0);
}

/// Derive weight, peak and explanation inputs from one immutable profile.
#[test]
fn one_profile_drives_weight_numeric_and_factor_phases() {
    let crossings = [crossing(123.0)];
    let mut input = input(&crossings);
    input.profile.calendar_total_pressure = 0.2;
    input.profile.days_until_holiday = Some(0.0);
    input.profile.holiday_name = Some("Founders Day");
    input.profile.is_holiday_date = true;
    input.profile.is_holiday_window = true;
    input.profile.school_break_name = Some("Midwinter break");
    input.profile.school_break_pressure = 0.1;
    input.profile.sports_event_pressure = 0.2;
    input.profile.sports_team_name = Some("Reign");
    input.profile.summer_weekend_pressure = 0.1;
    let mut projection = RecordingProjection::default();
    let mut calendar = FixtureCalendar::default();
    let mut pow2 = NoDecay::default();
    let pair = prepare_historical_scheduled_pair(input, &mut projection, &mut calendar, &mut pow2)
        .unwrap()
        .unwrap();
    let labels = pair
        .baseline()
        .factors
        .iter()
        .map(|factor| factor.label.as_str())
        .collect::<Vec<_>>();

    assert_eq!(pair.baseline().numeric.weight, 0.17);
    assert!(pair.baseline().numeric.calibration.should_use_peak_capacity);
    assert!(labels.contains(&"Washington school break"));
    assert!(labels.contains(&"Summer weekend"));
    assert!(labels.contains(&"Major Seattle home game"));
    assert!(labels.contains(&"Washington holiday"));
}

/// Preserve candidate calendar failures without retry or a fallback estimate.
#[test]
fn candidate_calendar_failure_remains_phase_specific() {
    let crossings = [crossing(123.0)];
    let mut projection = RecordingProjection::default();
    let mut calendar = FixtureCalendar::default();
    let mut pow2 = NoDecay::default();
    let pair = prepare_historical_scheduled_pair(
        input(&crossings),
        &mut projection,
        &mut calendar,
        &mut pow2,
    )
    .unwrap()
    .unwrap();
    calendar.fail_bounds = true;
    let history = [];
    let result = pair.into_parts().1.estimate(
        DemandShockAdjustmentHistory::Raw(&history),
        &mut calendar,
        &mut pow2,
    );

    assert!(matches!(
        result,
        Err(ForecastHistoricalScheduledPairError::Composition(
            ForecastHistoricalCandidateCompositionError::Adjustment(_)
        ))
    ));
    assert_eq!(calendar.bounds_calls, 1);
}

/// Emit an exact scheduled baseline/candidate protocol for actual-source comparison.
#[test]
fn scheduled_pair_oracle() {
    let crossings = [
        crossing(123.0),
        crossing(123.0),
        crossing(456.0),
        crossing(789.0),
    ];
    let mut projection = RecordingProjection::default();
    let mut calendar = FixtureCalendar::default();
    let mut pow2 = NoDecay::default();
    let pair = prepare_historical_scheduled_pair(
        input(&crossings),
        &mut projection,
        &mut calendar,
        &mut pow2,
    )
    .unwrap()
    .unwrap();
    let (baseline, candidate) = pair.into_parts();
    let first_cache = projection.calls.len();
    let history = [];
    let candidate = candidate
        .estimate(
            DemandShockAdjustmentHistory::Raw(&history),
            &mut calendar,
            &mut pow2,
        )
        .unwrap();

    println!("{ORACLE_BEGIN}");
    println!("baseline={}", estimate_token(&baseline));
    println!("after-baseline=cache=entries=3;projections={first_cache}");
    println!("candidate={}", estimate_token(&candidate));
    println!(
        "after-candidate=cache=entries=3;projections={}",
        projection.calls.len()
    );
    println!("{ORACLE_END}");
}
