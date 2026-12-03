use super::*;

use crate::{
    contract::{CrossingEstimate, ForecastFullRisk, ForecastRouteClass},
    jobs::{
        forecast_demand_shock_signal::{ForecastDemandShockAdjustment, ForecastDemandShockSignal},
        forecast_historical_numeric_pipeline::ForecastHistoricalNumericEstimate,
        forecast_peak_calibration::{
            ForecastCapacityPair as PeakCapacityPair, ForecastPeakCalibration,
        },
    },
};

const ORACLE_BEGIN: &str = "forecast candidate telemetry oracle begin";
const ORACLE_END: &str = "forecast candidate telemetry oracle end";

/// Create one component whose unobserved fields cannot affect telemetry.
fn signal(occupied_share_delta: f64) -> ForecastDemandShockSignal {
    ForecastDemandShockSignal {
        base_occupied_share: None,
        effective_sample_size: 0.0,
        occupied_share_delta,
        observed_occupied_share: 0.0,
        raw_residual: 0.0,
        reference_occupied_share: 0.0,
        sample_size: 0,
        target_occupied_share: None,
    }
}

/// Create one complete held estimate with the requested telemetry adjustment.
fn historical(
    occupied_share_delta: f64,
    recent_regime: Option<ForecastDemandShockSignal>,
    same_day: Option<ForecastDemandShockSignal>,
) -> ForecastHistoricalCandidateEstimate {
    ForecastHistoricalCandidateEstimate {
        demand_shock_adjustment: Some(ForecastDemandShockAdjustment {
            occupied_share_delta,
            recent_regime,
            same_day,
        }),
        factors: Vec::new(),
        numeric: ForecastHistoricalNumericEstimate {
            calibration: ForecastPeakCalibration {
                demand_pressure: 0.0,
                full_probability: 0.0,
                full_risk: ForecastFullRisk::Low,
                route_class: ForecastRouteClass::Standard,
                should_use_peak_capacity: false,
                weighted_full_share: 0.0,
                weighted_fullish_share: 0.0,
                weighted_quantile: 0.0,
            },
            capacity: PeakCapacityPair {
                drive_up_capacity: 0.0,
                reservable_capacity: None,
            },
            full_probability: 0.0,
            full_risk: ForecastFullRisk::Low,
            route_class: ForecastRouteClass::Standard,
            sample_size: 0,
            weight: 0.0,
        },
    }
}

/// Create the exact result fields observed by aggregate telemetry.
fn result(
    coherence_rewritten: bool,
    pre_coherence_probability: f64,
    full_probability: Option<f64>,
) -> FinalizedForecastSlot<CrossingEstimate> {
    FinalizedForecastSlot {
        coherence_rewritten,
        estimate: CrossingEstimate {
            confidence: None,
            drive_up_capacity: 0.0,
            factors: None,
            full_probability,
            full_risk: None,
            reservable_capacity: None,
            route_class: None,
            sample_size: None,
            source: None,
        },
        next_rollover_demand: 0.0,
        pre_coherence_probability,
    }
}

/// Encode a JavaScript-number field with its exact binary64 representation.
fn number(value: f64) -> String {
    format!("{:016x}", value.to_bits())
}

/// Encode every aggregate field in its original declaration order.
fn encode(value: &ForecastCandidateTelemetry) -> String {
    [
        value.accepted_all_open_rows,
        value.applied_recent_regime_signals,
        value.applied_same_day_signals,
        value.applied_signals,
        value.capped_signals,
        value.coherence_rewrites,
        value.eligible_recent_regime_signals,
        value.eligible_same_day_signals,
        value.max_absolute_spaces,
        value.probability_after[0],
        value.probability_after[1],
        value.probability_after[2],
        value.probability_after[3],
        value.probability_before[0],
        value.probability_before[1],
        value.probability_before[2],
        value.probability_before[3],
        value.stale_all_open_rows,
        value.suppressed_all_open_rows,
        value.total_absolute_spaces,
    ]
    .map(number)
    .join(";")
}

/// Apply one held observation to fresh aggregate state and return its protocol row.
fn run(
    name: &str,
    historical: Option<&ForecastHistoricalCandidateEstimate>,
    result: &FinalizedForecastSlot<CrossingEstimate>,
    total_capacity: f64,
) -> String {
    let mut telemetry = create_forecast_candidate_telemetry();
    record_candidate_telemetry(&mut telemetry, historical, result, total_capacity);
    format!("{name};{}", encode(&telemetry))
}

/// Match every original threshold and exceptional-number branch byte for byte.
#[test]
fn candidate_telemetry_differential() {
    let negative_zero = historical(-0.0, None, None);
    let below = historical(0.018, Some(signal(0.009)), Some(signal(0.009)));
    let threshold = historical(0.01, Some(signal(0.01)), Some(signal(-0.01)));
    let cap_boundary = historical(0.25 + f64::EPSILON, Some(signal(0.25 + f64::EPSILON)), None);
    let above_cap = historical(
        0.25 + 2.0 * f64::EPSILON,
        Some(signal(0.25 + 2.0 * f64::EPSILON)),
        None,
    );
    let nan = historical(f64::NAN, Some(signal(f64::NAN)), Some(signal(f64::NAN)));
    let positive_infinity = historical(
        f64::INFINITY,
        Some(signal(f64::INFINITY)),
        Some(signal(f64::NEG_INFINITY)),
    );
    let negative_infinity = historical(f64::NEG_INFINITY, None, Some(signal(0.02)));
    let rows = [
        run("empty", None, &result(false, 0.0, Some(0.0)), 100.0),
        run(
            "coherence-null-after",
            None,
            &result(true, 0.2, None),
            100.0,
        ),
        run(
            "negative-zero",
            Some(&negative_zero),
            &result(false, 0.5, Some(0.8)),
            100.0,
        ),
        run(
            "below-material",
            Some(&below),
            &result(
                false,
                0.199_999_999_999_999_98,
                Some(0.499_999_999_999_999_94),
            ),
            100.0,
        ),
        run(
            "material-threshold",
            Some(&threshold),
            &result(
                false,
                0.200_000_000_000_000_04,
                Some(0.500_000_000_000_000_1),
            ),
            100.0,
        ),
        run(
            "cap-boundary",
            Some(&cap_boundary),
            &result(false, 0.8, Some(0.800_000_000_000_000_2)),
            40.0,
        ),
        run(
            "above-cap",
            Some(&above_cap),
            &result(false, f64::NEG_INFINITY, Some(f64::INFINITY)),
            -0.0,
        ),
        run(
            "nan",
            Some(&nan),
            &result(true, f64::NAN, Some(f64::NAN)),
            100.0,
        ),
        run(
            "positive-infinity",
            Some(&positive_infinity),
            &result(false, f64::INFINITY, Some(f64::NEG_INFINITY)),
            2.0,
        ),
        run(
            "negative-infinity-capacity",
            Some(&negative_infinity),
            &result(false, -0.0, Some(-0.0)),
            f64::NEG_INFINITY,
        ),
    ];
    assert_eq!(rows.len(), 10);
    // checker-only output keeps ordinary focused tests quiet
    if std::env::var_os("FORECAST_CANDIDATE_TELEMETRY_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}");
        // preserve the original fixture case order
        for row in rows {
            println!("{row}");
        }
        println!("{ORACLE_END}");
    }
}

/// Preserve aggregate additions across more than one candidate record.
#[test]
fn telemetry_accumulates_without_resetting_unowned_counts() {
    let history = historical(0.02, Some(signal(0.01)), None);
    let mut telemetry = create_forecast_candidate_telemetry();
    telemetry.accepted_all_open_rows = 7.0;
    let output = result(true, 0.1, Some(0.6));
    // each record increments rather than replacing aggregate fields
    for _ in 0..2 {
        record_candidate_telemetry(&mut telemetry, Some(&history), &output, 100.0);
    }
    assert_eq!(telemetry.accepted_all_open_rows, 7.0);
    assert_eq!(telemetry.applied_signals, 2.0);
    assert_eq!(telemetry.coherence_rewrites, 2.0);
    assert_eq!(telemetry.probability_before, [2.0, 0.0, 0.0, 0.0]);
    assert_eq!(telemetry.probability_after, [0.0, 0.0, 2.0, 0.0]);
    assert_eq!(telemetry.total_absolute_spaces, 4.0);
}
