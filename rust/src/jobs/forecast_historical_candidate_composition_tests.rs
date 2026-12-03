use super::*;
use crate::jobs::{
    forecast_demand_shock_cohorts::DemandShockCohortCalendarObservation,
    forecast_demand_shock_history::{
        DemandShockCrossing, DemandShockPacificProjection, DemandShockPacificServiceCalendar,
        DemandShockRouteId,
    },
    forecast_demand_shock_signal::ForecastDemandShockSignal,
};

const ORACLE_BEGIN: &str = "forecast historical candidate factor oracle begin";
const ORACLE_END: &str = "forecast historical candidate factor oracle end";

/// Construct one normalized post-filter estimator sample.
const fn sample() -> NormalizedHistoricalCapacitySample {
    NormalizedHistoricalCapacitySample {
        drive_up_capacity: 80.0,
        has_reservations: false,
        reservable_capacity: 20.0,
        weight: 1.0,
    }
}

/// Construct one neutral held demand profile.
const fn profile() -> ForecastPeakDemandProfile {
    ForecastPeakDemandProfile {
        calendar_total_pressure: 0.0,
        days_until_holiday: None,
        is_holiday_date: false,
        is_holiday_window: false,
    }
}

/// Construct one neutral numeric composition input.
const fn numeric_input() -> ForecastHistoricalCandidateNumericInput {
    ForecastHistoricalCandidateNumericInput {
        persisted_full_bias: None,
        profile: profile(),
        target_total_capacity: 100.0,
    }
}

/// Construct one baseline factor whose position must remain first.
fn baseline_factor() -> ForecastFactor {
    ForecastFactor {
        detail: "held baseline".to_owned(),
        impact: ForecastFactorImpact::Neutral,
        label: "Historical pattern".to_owned(),
    }
}

/// Construct one complete signal while varying only the factor-visible fields.
const fn signal(occupied_share_delta: f64, sample_size: usize) -> ForecastDemandShockSignal {
    ForecastDemandShockSignal {
        base_occupied_share: None,
        effective_sample_size: 1.0,
        occupied_share_delta,
        observed_occupied_share: 0.0,
        raw_residual: occupied_share_delta,
        reference_occupied_share: 0.0,
        sample_size,
        target_occupied_share: None,
    }
}

/// Construct one adjustment with explicit component deltas.
const fn adjustment(
    occupied_share_delta: f64,
    recent_regime: Option<ForecastDemandShockSignal>,
    same_day: Option<ForecastDemandShockSignal>,
) -> ForecastDemandShockAdjustment {
    ForecastDemandShockAdjustment {
        occupied_share_delta,
        recent_regime,
        same_day,
    }
}

/// Reject every port call made before an authorized composition stage.
struct RejectPorts;

impl DemandShockPacificProjection for RejectPorts {
    type Error = &'static str;
    type Identity = u8;

    /// Fail if an empty or baseline path asks for calendar identity.
    fn identity(&self) -> Self::Identity {
        panic!("unexpected calendar identity")
    }

    /// Fail if an empty or baseline path projects a Pacific instant.
    fn project_pacific_service_calendar(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error> {
        panic!("unexpected calendar projection")
    }
}

impl DemandShockCohortCalendarPort for RejectPorts {
    /// Fail if an empty or baseline path asks for cohort bounds.
    fn observe_cohort_calendar(
        &mut self,
        _as_of: f64,
    ) -> Result<DemandShockCohortCalendarObservation, Self::Error> {
        panic!("unexpected cohort calendar")
    }
}

impl ForecastDemandShockPow2Port for RejectPorts {
    /// Fail if an empty or baseline path asks for decay.
    fn pow2(&mut self, _exponent: f64) -> f64 {
        panic!("unexpected decay")
    }
}

/// Provide one stable Pacific authority for an empty accepted history.
#[derive(Default)]
struct EmptyHistoryPorts {
    bounds_calls: usize,
    pow2_calls: usize,
    projection_calls: usize,
}

impl DemandShockPacificProjection for EmptyHistoryPorts {
    type Error = &'static str;
    type Identity = u8;

    /// Identify one stable held calendar authority.
    fn identity(&self) -> Self::Identity {
        7
    }

    /// Return one exact valid Pacific service-calendar bucket.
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

impl DemandShockCohortCalendarPort for EmptyHistoryPorts {
    /// Return held Luxon-derived windows without synthesizing history.
    fn observe_cohort_calendar(
        &mut self,
        _as_of: f64,
    ) -> Result<DemandShockCohortCalendarObservation, Self::Error> {
        self.bounds_calls += 1;
        Ok(DemandShockCohortCalendarObservation {
            recent_start: 1_780_340_400.0,
            reference_start: 1_719_082_800.0,
        })
    }
}

impl ForecastDemandShockPow2Port for EmptyHistoryPorts {
    /// Count any unexpected decay over empty history.
    fn pow2(&mut self, _exponent: f64) -> f64 {
        self.pow2_calls += 1;
        1.0
    }
}

/// Construct one route target used by empty-history candidate composition.
fn target() -> DemandShockTarget {
    DemandShockTarget {
        arrival_id: "14".to_owned(),
        departure_id: "5".to_owned(),
        departure_time: 1_782_234_000.0,
    }
}

/// Construct one invalid raw row that would fail if empty samples did not stop first.
fn invalid_history_row() -> DemandShockCrossing {
    DemandShockCrossing {
        arrival_id: DemandShockRouteId::Text("14".to_owned()),
        departure_id: DemandShockRouteId::Text("5".to_owned()),
        departure_delta: None,
        departure_time: f64::NAN,
        drive_up_capacity: 0.0,
        is_cancelled: false,
        reservable_capacity: Some(0.0),
        total_capacity: 100.0,
    }
}

/// Return no estimate and touch no candidate authority for empty normalized samples.
#[test]
fn empty_samples_stop_before_candidate_and_every_port() {
    let rows = [invalid_history_row()];
    let target = target();
    let context = ForecastHistoricalDemandShockContext {
        as_of: 1_782_154_800.0,
        baseline_full_probability: 0.42,
        history: DemandShockAdjustmentHistory::Raw(&rows),
        target: &target,
    };
    let mut ports = RejectPorts;
    let result = compose_historical_candidate(
        &[],
        numeric_input(),
        Some(context),
        &mut ports,
        &mut RejectPorts,
        |_| -> Result<Vec<ForecastFactor>, &'static str> {
            panic!("empty samples reached historical factors")
        },
    )
    .unwrap();

    assert_eq!(result, None);
}

/// Preserve baseline numeric output and factors without candidate input or effects.
#[test]
fn baseline_has_no_candidate_input_and_preserves_factor_order() {
    let mut calendar = RejectPorts;
    let mut pow2 = RejectPorts;
    let result = compose_historical_candidate(
        &[sample()],
        numeric_input(),
        None,
        &mut calendar,
        &mut pow2,
        |numeric| {
            assert_eq!(numeric.capacity.drive_up_capacity, 80.0);
            assert_eq!(numeric.capacity.reservable_capacity, Some(20.0));
            Ok::<_, &'static str>(vec![baseline_factor()])
        },
    )
    .unwrap()
    .unwrap();

    assert_eq!(result.demand_shock_adjustment, None);
    assert_eq!(result.factors, vec![baseline_factor()]);
    assert_eq!(result.numeric.capacity.drive_up_capacity, 80.0);
    assert_eq!(result.numeric.capacity.reservable_capacity, Some(20.0));
}

/// Retain an explicit zero adjustment and candidate probability semantics.
#[test]
fn candidate_keeps_zero_adjustment_present_and_appends_no_factors() {
    let rows = [];
    let target = target();
    let context = ForecastHistoricalDemandShockContext {
        as_of: 1_782_154_800.0,
        baseline_full_probability: 0.42,
        history: DemandShockAdjustmentHistory::Raw(&rows),
        target: &target,
    };
    let mut calendar = EmptyHistoryPorts::default();
    let mut pow2 = EmptyHistoryPorts::default();
    let result = compose_historical_candidate(
        &[sample()],
        numeric_input(),
        Some(context),
        &mut calendar,
        &mut pow2,
        |numeric| {
            assert_eq!(numeric.full_probability, 0.42);
            Ok::<_, &'static str>(vec![baseline_factor()])
        },
    )
    .unwrap()
    .unwrap();

    let adjustment = result
        .demand_shock_adjustment
        .expect("candidate retains an explicit full adjustment");
    assert_eq!(adjustment.occupied_share_delta, 0.0);
    assert_eq!(adjustment.recent_regime, None);
    assert_eq!(adjustment.same_day, None);
    assert_eq!(result.numeric.full_probability, 0.42);
    assert_eq!(result.factors, vec![baseline_factor()]);
    assert_eq!(pow2.pow2_calls, 0);
}

/// Stop before historical-factor derivation when accepted numeric estimation fails.
#[test]
fn numeric_error_prevents_historical_factor_boundary() {
    let mut invalid = sample();
    invalid.drive_up_capacity = f64::NAN;
    let mut peak_profile = profile();
    peak_profile.calendar_total_pressure = 0.1;
    let mut input = numeric_input();
    input.profile = peak_profile;
    let mut calendar = RejectPorts;
    let mut pow2 = RejectPorts;
    let result = compose_historical_candidate(
        &[invalid],
        input,
        None,
        &mut calendar,
        &mut pow2,
        |_| -> Result<Vec<ForecastFactor>, &'static str> {
            panic!("numeric error reached historical factors")
        },
    );

    assert!(matches!(
        result,
        Err(ForecastHistoricalCandidateCompositionError::Numeric(_))
    ));
}

/// Suppress both signed-zero adjustments and strictly sub-threshold components.
#[test]
fn factor_suppression_matches_strict_source_thresholds() {
    assert_eq!(
        get_demand_shock_factors(adjustment(0.0, None, None), 100.0, 1.0, 2.0).unwrap(),
        Vec::new()
    );
    assert_eq!(
        get_demand_shock_factors(adjustment(-0.0, None, None), 100.0, 1.0, 2.0).unwrap(),
        Vec::new()
    );
    let subthreshold = adjustment(
        0.02,
        Some(signal(0.01_f64.next_down(), 2)),
        Some(signal((-0.01_f64).next_up(), 3)),
    );
    assert_eq!(
        get_demand_shock_factors(subthreshold, 100.0, 1.0, 2.0).unwrap(),
        Vec::new()
    );
}

/// Preserve inclusive component thresholds, source order, labels and signed plus-zero text.
#[test]
fn material_factors_use_exact_held_text_and_nan_horizon() {
    let factors = get_demand_shock_factors(
        adjustment(0.02, Some(signal(-0.01, 2)), Some(signal(0.01, 3))),
        1.0,
        10.0,
        f64::NAN,
    )
    .unwrap();

    assert_eq!(factors.len(), 2);
    assert_eq!(factors[0].label, "Recent route demand");
    assert_eq!(factors[0].impact, ForecastFactorImpact::Lower);
    assert_eq!(
        factors[0].detail,
        "2 sailings in the last 21 days; +0 vehicles for this sailing's assigned capacity"
    );
    assert_eq!(factors[1].label, "Sustained same-day demand");
    assert_eq!(factors[1].impact, ForecastFactorImpact::Higher);
    assert_eq!(
        factors[1].detail,
        "3 completed sailings today; +0 vehicles for this sailing's assigned capacity after NaNh horizon decay"
    );
}

/// Encode one factor vector in exact source field order.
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

/// Emit actual-source factor vectors for the isolated checker.
#[test]
fn closed_factor_oracle_vectors() {
    let threshold = get_demand_shock_factors(
        adjustment(0.02, Some(signal(-0.01, 2)), Some(signal(0.01, 3))),
        1.0,
        10.0,
        f64::NAN,
    )
    .unwrap();
    let clamped = get_demand_shock_factors(
        adjustment(0.02, None, Some(signal(0.02, 4))),
        100.0,
        10.0,
        9.0,
    )
    .unwrap();
    let lines = [
        format!("zero/positive={}", factor_token(&[])),
        format!("zero/negative={}", factor_token(&[])),
        format!("threshold/order={}", factor_token(&threshold)),
        format!("negative-horizon={}", factor_token(&clamped)),
    ];

    assert_eq!(lines.len(), 4);
    // checker-only output keeps ordinary test execution quiet
    if std::env::var_os("FORECAST_HISTORICAL_CANDIDATE_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}");
        // preserve protocol order through every factor vector
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}
