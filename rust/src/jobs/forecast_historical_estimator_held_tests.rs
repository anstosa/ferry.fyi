use super::*;
use crate::{
    contract::{Crossing, ForecastFactor, ForecastFullRisk, ForecastRouteClass},
    jobs::{
        forecast_demand_shock_adjustment::DemandShockAdjustmentHistory,
        forecast_demand_shock_cohorts::DemandShockCohortCalendarObservation,
        forecast_demand_shock_history::{
            DemandShockPacificProjection, DemandShockPacificServiceCalendar,
        },
        forecast_historical_factors::ForecastHistoricalCount,
        forecast_historical_sample_preparation::{
            ForecastHistoricalAuditId, ForecastHistoricalAuditIdRef,
            ForecastHistoricalComparableObservation, ForecastHistoricalRawCapacities,
            ForecastHistoricalWeightOccurrence,
        },
        forecast_historical_sample_weight::{
            ForecastHistoricalSampleWeightCache, ForecastHistoricalSampleWeightCrossing,
            ForecastHistoricalSampleWeightTarget, ForecastWeightDemandProfile,
            ForecastWeightHolidayFlags, ForecastWeightLocalTime,
        },
        forecast_peak_calibration::ForecastPeakDemandProfile,
        forecast_worker_input::{ForecastWorkerRawRouteId, ForecastWorkerRouteIdRef},
    },
};
use std::{cell::Cell, convert::Infallible};

const ORACLE_BEGIN: &str = "forecast historical held estimator oracle begin";
const ORACLE_END: &str = "forecast historical held estimator oracle end";

/// Construct one canonical already-comparable source crossing.
fn crossing() -> Crossing {
    Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: None,
        departure_id: "5".to_owned(),
        departure_time: 123.0,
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

/// Bind canonical and raw audit fields to one exact occurrence.
fn occurrence(crossing: &Crossing) -> ForecastHistoricalComparableOccurrence<'_> {
    ForecastHistoricalComparableOccurrence::new(
        crossing,
        ForecastHistoricalComparableObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            audit_id: ForecastHistoricalAuditId::Number(7.0),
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

/// Construct one accepted per-slot weight target.
const fn weight_target() -> ForecastHistoricalSampleWeightTarget {
    ForecastHistoricalSampleWeightTarget {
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
            minute: 30.0,
            month: 7.0,
            ordinal: 185.0,
            utc_offset_minutes: -420.0,
        },
        terminal: None,
    }
}

/// Construct one accepted crossing-local weight projection.
const fn weight_crossing() -> ForecastHistoricalSampleWeightCrossing {
    ForecastHistoricalSampleWeightCrossing {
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
    }
}

/// Construct neutral factor-only inputs.
const fn factor_extras() -> ForecastHistoricalEstimatorFactorExtras<'static> {
    ForecastHistoricalEstimatorFactorExtras {
        holiday_name: None,
        school_break_name: None,
        school_break_pressure: 0.0,
        sports_event_pressure: 0.0,
        sports_team_name: None,
        summer_weekend_pressure: 0.0,
    }
}

/// Construct neutral numeric estimator inputs.
const fn numeric_input() -> ForecastHistoricalCandidateNumericInput {
    ForecastHistoricalCandidateNumericInput {
        persisted_full_bias: None,
        profile: ForecastPeakDemandProfile {
            calendar_total_pressure: 0.0,
            days_until_holiday: None,
            is_holiday_date: false,
            is_holiday_window: false,
        },
        target_total_capacity: 100.0,
    }
}

/// Construct one exact held history summary.
const fn record_summary() -> ForecastHistoricalRecordSummary {
    ForecastHistoricalRecordSummary {
        history_years: ForecastHistoricalCount::new(1).unwrap(),
        total_sailings: ForecastHistoricalCount::new(1).unwrap(),
    }
}

/// Construct one shared route and target-slot identity.
const fn estimator_target() -> ForecastHistoricalEstimatorTarget<'static> {
    ForecastHistoricalEstimatorTarget {
        arrival_id: "14",
        departure_id: "5",
        departure_time: 1_782_158_400.0,
    }
}

/// Record only true accepted weight cache misses.
#[derive(Default)]
struct RecordingProjection {
    calls: usize,
}

impl ForecastHistoricalWeightProjection for RecordingProjection {
    type Error = Infallible;

    /// Validate occurrence identity before returning held crossing fields.
    fn project_weight_crossing(
        &mut self,
        target_departure_time: f64,
        occurrence: ForecastHistoricalWeightOccurrence<'_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
        assert_eq!(target_departure_time, 1_782_158_400.0);
        self.calls += 1;
        assert_eq!(occurrence.occurrence_index, 0);
        assert_eq!(occurrence.arrival_id, ForecastWorkerRouteIdRef::Int4(14));
        assert_eq!(occurrence.departure_id, ForecastWorkerRouteIdRef::Int4(5));
        Ok(weight_crossing())
    }
}

/// Record exact audit rows during their borrowed custody.
#[derive(Default)]
struct RecordingAudit {
    rows: Vec<String>,
}

impl ForecastHistoricalAuditSink for RecordingAudit {
    type Error = &'static str;

    /// Encode one complete audit emission without retaining borrowed views.
    fn emit_historical_audit(
        &mut self,
        audit: ForecastHistoricalAuditRef<'_>,
    ) -> Result<(), Self::Error> {
        let sample = audit.samples().next().ok_or("missing audit sample")?;
        assert_eq!(audit.arrival_id(), "14");
        assert_eq!(audit.departure_id(), "5");
        assert_eq!(audit.target_capacity(), 100.0);
        assert_eq!(sample.id(), ForecastHistoricalAuditIdRef::Number(7.0));
        self.rows.push(format!(
            "drive={};reserve={};weight={}",
            number_token(sample.normalized_drive_up_capacity()),
            number_token(sample.normalized_reservable_capacity()),
            number_token(sample.weight()),
        ));
        Ok(())
    }
}

/// Fail the first requested audit before any candidate work.
struct RejectAudit {
    calls: usize,
}

impl ForecastHistoricalAuditSink for RejectAudit {
    type Error = &'static str;

    /// Return one exact audit error.
    fn emit_historical_audit(
        &mut self,
        _audit: ForecastHistoricalAuditRef<'_>,
    ) -> Result<(), Self::Error> {
        self.calls += 1;
        Err("audit rejected")
    }
}

/// Provide one stable Pacific authority for an empty demand-shock history.
#[derive(Default)]
struct EmptyDemandCalendar {
    bounds_calls: usize,
    fail_bounds: bool,
    projection_calls: usize,
}

impl DemandShockPacificProjection for EmptyDemandCalendar {
    type Error = &'static str;
    type Identity = u8;

    /// Identify one stable held calendar authority.
    fn identity(&self) -> Self::Identity {
        9
    }

    /// Return one valid held Pacific service-calendar projection.
    fn project_pacific_service_calendar(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error> {
        self.projection_calls += 1;
        Ok(DemandShockPacificServiceCalendar::new(
            10,
            6,
            "2026-06-23".to_owned(),
            2,
        ))
    }
}

impl DemandShockCohortCalendarPort for EmptyDemandCalendar {
    /// Return exact held reference and recent window boundaries.
    fn observe_cohort_calendar(
        &mut self,
        _as_of: f64,
    ) -> Result<DemandShockCohortCalendarObservation, Self::Error> {
        self.bounds_calls += 1;
        // force the candidate failure before final factors
        if self.fail_bounds {
            return Err("calendar rejected");
        }
        Ok(DemandShockCohortCalendarObservation {
            recent_start: 1_780_340_400.0,
            reference_start: 1_719_082_800.0,
        })
    }
}

impl ForecastDemandShockPow2Port for EmptyDemandCalendar {
    /// Reject decay because empty demand history cannot request it.
    fn pow2(&mut self, _exponent: f64) -> f64 {
        panic!("empty demand history requested decay")
    }
}

/// Construct one baseline held estimator input.
fn baseline_input(crossing: &Crossing) -> ForecastHistoricalEstimatorHeldInput<'_, '_, '_, u8> {
    ForecastHistoricalEstimatorHeldInput {
        audit_as_of: Some(1_782_154_800.0),
        comparable: vec![occurrence(crossing)],
        demand_shock: None,
        factor_extras: factor_extras(),
        numeric: numeric_input(),
        record_summary: record_summary(),
        target: estimator_target(),
    }
}

/// Replace only the record summary authority for a deferred estimate.
fn with_summary_resolver<'a, 'h, 'i, I, R>(
    input: ForecastHistoricalEstimatorHeldInput<'a, 'h, 'i, I>,
    record_summary: R,
) -> ForecastHistoricalEstimatorHeldInput<'a, 'h, 'i, I, R> {
    let ForecastHistoricalEstimatorHeldInput {
        audit_as_of,
        comparable,
        demand_shock,
        factor_extras,
        numeric,
        record_summary: _,
        target,
    } = input;
    ForecastHistoricalEstimatorHeldInput {
        audit_as_of,
        comparable,
        demand_shock,
        factor_extras,
        numeric,
        record_summary,
        target,
    }
}

/// Track the exact audit-to-summary phase boundary.
struct OrderedAudit<'a>(&'a Cell<u8>);

impl ForecastHistoricalAuditSink for OrderedAudit<'_> {
    type Error = &'static str;

    /// Record that the already-normalized sample reached its audit.
    fn emit_historical_audit(
        &mut self,
        audit: ForecastHistoricalAuditRef<'_>,
    ) -> Result<(), Self::Error> {
        assert_eq!(audit.samples().count(), 1);
        assert_eq!(self.0.replace(1), 0);
        Ok(())
    }
}

/// Construct one explicit zero-adjustment candidate over empty held history.
fn candidate_input<'a>(
    crossing: &'a Crossing,
    history: &'a [crate::jobs::forecast_demand_shock_history::DemandShockCrossing],
) -> ForecastHistoricalEstimatorHeldInput<'a, 'a, 'a, u8> {
    ForecastHistoricalEstimatorHeldInput {
        audit_as_of: Some(1_782_154_800.0),
        comparable: vec![occurrence(crossing)],
        demand_shock: Some(ForecastHistoricalEstimatorDemandShock {
            as_of: 1_782_154_800.0,
            baseline_full_probability: 0.42,
            history: DemandShockAdjustmentHistory::Raw(history),
        }),
        factor_extras: factor_extras(),
        numeric: numeric_input(),
        record_summary: record_summary(),
        target: estimator_target(),
    }
}

/// Encode exact binary64 output while normalizing NaN payloads.
fn number_token(value: f64) -> String {
    // normalize only the unspecified NaN payload
    if value.is_nan() {
        "nan".to_owned()
    } else {
        format!("x{:016x}", value.to_bits())
    }
}

/// Encode ordered factors without losing spaces or empty details.
fn factor_token(factors: &[ForecastFactor]) -> String {
    factors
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
        .join(";;")
}

/// Encode one complete held estimate in source result order.
fn estimate_token(estimate: &ForecastHistoricalCandidateEstimate) -> String {
    let reservable = estimate
        .numeric
        .capacity
        .reservable_capacity
        .map_or_else(|| "null".to_owned(), number_token);
    let adjustment = estimate.demand_shock_adjustment.map_or_else(
        || "absent".to_owned(),
        |adjustment| number_token(adjustment.occupied_share_delta),
    );
    format!(
        "drive={};reserve={reservable};prob={};risk={};route={};size={};weight={};adjustment={adjustment};factors={}",
        number_token(estimate.numeric.capacity.drive_up_capacity),
        number_token(estimate.numeric.full_probability),
        estimate.numeric.full_risk.as_str(),
        estimate.numeric.route_class.as_str(),
        estimate.numeric.sample_size,
        number_token(estimate.numeric.weight),
        factor_token(&estimate.factors),
    )
}

/// Execute baseline and candidate through one cache and the same accepted normalizer.
fn run_pair() -> (String, String, Vec<String>, usize, usize) {
    let crossing = crossing();
    let history = [];
    let mut cache = ForecastHistoricalSampleWeightCache::new(weight_target());
    let mut weight_projection = RecordingProjection::default();
    let mut calendar = EmptyDemandCalendar::default();
    let mut audit = RecordingAudit::default();
    let baseline = estimate_historical_held(
        baseline_input(&crossing),
        ForecastHistoricalWeightScope::Cached(&mut cache),
        &mut weight_projection,
        &mut calendar,
        &mut EmptyDemandCalendar::default(),
        &mut audit,
    )
    .unwrap()
    .unwrap();
    let candidate = estimate_historical_held(
        candidate_input(&crossing, &history),
        ForecastHistoricalWeightScope::Cached(&mut cache),
        &mut weight_projection,
        &mut calendar,
        &mut EmptyDemandCalendar::default(),
        &mut audit,
    )
    .unwrap()
    .unwrap();
    (
        estimate_token(&baseline),
        estimate_token(&candidate),
        audit.rows,
        weight_projection.calls,
        cache.len(),
    )
}

/// Preserve exact baseline/candidate output, audit order and per-slot cache reuse.
#[test]
fn baseline_and_candidate_execute_complete_held_pipeline() {
    let (baseline, candidate, audits, projections, cache_entries) = run_pair();

    assert!(baseline.contains("prob=x0000000000000000;risk=low;route=standard"));
    assert!(baseline.contains("adjustment=absent"));
    assert!(candidate.contains("prob=x3fdae147ae147ae1;risk=unlikely;route=standard"));
    assert!(candidate.contains("adjustment=x0000000000000000"));
    assert!(candidate.contains("Full-boat spikes on this route"));
    assert_eq!(audits.len(), 2);
    assert_eq!(audits[0], audits[1]);
    assert_eq!(projections, 1);
    assert_eq!(cache_entries, 1);
}

/// Stop immediately after one rejected audit and before candidate calendar work.
#[test]
fn audit_error_stops_before_candidate_work() {
    let crossing = crossing();
    let history = [];
    let mut projection = RecordingProjection::default();
    let mut calendar = EmptyDemandCalendar::default();
    let mut pow2 = EmptyDemandCalendar::default();
    let mut audit = RejectAudit { calls: 0 };
    let result = estimate_historical_held(
        candidate_input(&crossing, &history),
        ForecastHistoricalWeightScope::Uncached(weight_target()),
        &mut projection,
        &mut calendar,
        &mut pow2,
        &mut audit,
    );

    assert_eq!(
        result,
        Err(ForecastHistoricalEstimatorHeldError::Audit(
            "audit rejected"
        ))
    );
    assert_eq!(audit.calls, 1);
    assert_eq!(calendar.bounds_calls, 0);
    assert_eq!(calendar.projection_calls, 0);
}

/// Return no estimate without audit or estimator work for no comparable occurrences.
#[test]
fn empty_input_stops_before_every_phase() {
    let crossing = crossing();
    let mut input = baseline_input(&crossing);
    input.comparable.clear();
    let mut projection = RecordingProjection::default();
    let mut calendar = EmptyDemandCalendar::default();
    let mut audit = RejectAudit { calls: 0 };
    let result = estimate_historical_held(
        input,
        ForecastHistoricalWeightScope::Uncached(weight_target()),
        &mut projection,
        &mut calendar,
        &mut EmptyDemandCalendar::default(),
        &mut audit,
    )
    .unwrap();

    assert_eq!(result, None);
    assert_eq!(projection.calls, 0);
    assert_eq!(audit.calls, 0);
    assert_eq!(calendar.bounds_calls, 0);
}

/// Omit the audit callback while retaining the complete nominal baseline result.
#[test]
fn audit_is_optional_for_nonempty_baseline() {
    let crossing = crossing();
    let mut input = baseline_input(&crossing);
    input.audit_as_of = None;
    let mut projection = RecordingProjection::default();
    let mut calendar = EmptyDemandCalendar::default();
    let mut audit = RejectAudit { calls: 0 };
    let result = estimate_historical_held(
        input,
        ForecastHistoricalWeightScope::Uncached(weight_target()),
        &mut projection,
        &mut calendar,
        &mut EmptyDemandCalendar::default(),
        &mut audit,
    )
    .unwrap()
    .unwrap();

    assert_eq!(result.numeric.full_risk, ForecastFullRisk::Low);
    assert_eq!(result.numeric.route_class, ForecastRouteClass::Standard);
    assert_eq!(audit.calls, 0);
}

/// Defer the fallback until after audit without changing factor formatting.
#[test]
fn deferred_summary_follows_the_audit_and_drives_factors() {
    let crossing = crossing();
    let history = [];
    let stage = Cell::new(0);
    // run after the exact normalized audit and only once
    let resolve = || {
        assert_eq!(stage.replace(2), 1);
        Ok::<_, &'static str>(ForecastHistoricalRecordSummary {
            history_years: ForecastHistoricalCount::new(3).unwrap(),
            total_sailings: ForecastHistoricalCount::new(19).unwrap(),
        })
    };
    let mut calendar = EmptyDemandCalendar::default();
    let result = estimate_historical_held_with_deferred_summary(
        with_summary_resolver(candidate_input(&crossing, &history), resolve),
        ForecastHistoricalWeightScope::Uncached(weight_target()),
        &mut RecordingProjection::default(),
        &mut calendar,
        &mut EmptyDemandCalendar::default(),
        &mut OrderedAudit(&stage),
    )
    .unwrap()
    .unwrap();

    assert!(result.demand_shock_adjustment.is_some());
    assert_eq!(stage.get(), 2);
    assert!(
        result.factors[0]
            .detail
            .contains("19 total sailings over 3 years")
    );
}

/// Never request deferred history after empty input or rejected audit.
#[test]
fn empty_or_failed_audit_does_not_resolve_summary() {
    let crossing = crossing();
    let calls = Cell::new(0);
    // exercise both stop conditions with the same observable resolver
    for empty in [false, true] {
        let mut input = baseline_input(&crossing);
        // with no comparable rows the audit also stays untouched
        if empty {
            input.comparable.clear();
        }
        // record any attempted access without inventing a failure
        let resolve = || {
            calls.set(calls.get() + 1);
            Ok::<_, &'static str>(record_summary())
        };
        let mut audit = RejectAudit { calls: 0 };
        let result = estimate_historical_held_with_deferred_summary(
            with_summary_resolver(input, resolve),
            ForecastHistoricalWeightScope::Uncached(weight_target()),
            &mut RecordingProjection::default(),
            &mut EmptyDemandCalendar::default(),
            &mut EmptyDemandCalendar::default(),
            &mut audit,
        );
        // distinguish empty completion from a real audit failure
        if empty {
            assert_eq!(result, Ok(None));
            assert_eq!(audit.calls, 0);
        } else {
            assert_eq!(
                result,
                Err(ForecastHistoricalEstimatorHeldError::Audit(
                    "audit rejected"
                ))
            );
            assert_eq!(audit.calls, 1);
        }
    }
    assert_eq!(calls.get(), 0);
}

/// Keep summary failure separate from audit and numerical failures.
#[test]
fn deferred_summary_failure_retains_its_phase() {
    let crossing = crossing();
    let stage = Cell::new(0);
    // reject the summary only after the audit completed
    let resolve = || {
        assert_eq!(stage.replace(2), 1);
        Err("summary rejected")
    };
    let result = estimate_historical_held_with_deferred_summary(
        with_summary_resolver(baseline_input(&crossing), resolve),
        ForecastHistoricalWeightScope::Uncached(weight_target()),
        &mut RecordingProjection::default(),
        &mut EmptyDemandCalendar::default(),
        &mut EmptyDemandCalendar::default(),
        &mut OrderedAudit(&stage),
    );
    assert_eq!(
        result,
        Err(ForecastHistoricalEstimatorHeldError::Composition(
            ForecastHistoricalCandidateCompositionError::HistoricalFactors(
                ForecastHistoricalDeferredFactorError::RecordSummary("summary rejected")
            )
        ))
    );
    assert_eq!(stage.get(), 2);
}

/// Skip the summary when candidate estimation fails after a valid audit.
#[test]
fn candidate_failure_does_not_resolve_summary() {
    let crossing = crossing();
    let history = [];
    let stage = Cell::new(0);
    // record any invalid prefetch before the candidate failure
    let resolve = || {
        stage.set(2);
        Ok::<_, &'static str>(record_summary())
    };
    let mut calendar = EmptyDemandCalendar {
        fail_bounds: true,
        ..EmptyDemandCalendar::default()
    };
    let result = estimate_historical_held_with_deferred_summary(
        with_summary_resolver(candidate_input(&crossing, &history), resolve),
        ForecastHistoricalWeightScope::Uncached(weight_target()),
        &mut RecordingProjection::default(),
        &mut calendar,
        &mut EmptyDemandCalendar::default(),
        &mut OrderedAudit(&stage),
    );
    assert!(matches!(
        result,
        Err(ForecastHistoricalEstimatorHeldError::Composition(
            ForecastHistoricalCandidateCompositionError::Adjustment(_)
        ))
    ));
    assert_eq!(calendar.bounds_calls, 1);
    assert_eq!(stage.get(), 1);
}

/// Emit complete actual-source baseline/candidate vectors for the checker.
#[test]
fn closed_oracle_vectors() {
    let (baseline, candidate, audits, projections, cache_entries) = run_pair();
    let lines = [
        format!("baseline={baseline}"),
        format!("candidate={candidate}"),
        format!("audit/first={}", audits[0]),
        format!("audit/second={}", audits[1]),
        format!("cache=entries={cache_entries};projections={projections}"),
    ];

    assert_eq!(lines.len(), 5);
    // checker-only output keeps ordinary tests quiet
    if std::env::var_os("FORECAST_HISTORICAL_HELD_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}");
        // preserve exact protocol order across baseline, candidate, audit and cache
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}
