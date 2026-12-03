use super::*;

use crate::{
    contract::ForecastFactorImpact,
    jobs::{
        forecast_historical_candidate_composition::ForecastHistoricalCandidateEstimate,
        forecast_historical_numeric_pipeline::ForecastHistoricalNumericEstimate,
        forecast_peak_calibration::{
            ForecastCapacityPair as PeakCapacityPair, ForecastPeakCalibration,
        },
    },
};

const ORACLE_BEGIN: &str = "forecast slot estimate contract oracle begin";
const ORACLE_END: &str = "forecast slot estimate contract oracle end";

/// Construct one precomputed capacity stage without repeating upstream arithmetic.
const fn capacity(
    drive_up_capacity: f64,
    reservable_capacity: Option<f64>,
    constrained_drive: f64,
    constrained_reservable: Option<f64>,
    next_rollover_demand: f64,
) -> ForecastSlotCapacityStage {
    let selected = crate::jobs::forecast_capacity_blend::ForecastCapacityPair {
        drive_up_capacity,
        reservable_capacity,
    };
    ForecastSlotCapacityStage {
        adjusted: selected,
        blended: selected,
        constrained: crate::jobs::forecast_capacity_blend::ForecastCapacityPair {
            drive_up_capacity: constrained_drive,
            reservable_capacity: constrained_reservable,
        },
        next_rollover_demand,
        rollover_adjusted: selected,
    }
}

/// Construct one complete accepted historical estimate.
fn historical(
    full_probability: f64,
    full_risk: ForecastFullRisk,
    route_class: ForecastRouteClass,
    sample_size: usize,
) -> ForecastHistoricalCandidateEstimate {
    ForecastHistoricalCandidateEstimate {
        demand_shock_adjustment: None,
        factors: Vec::new(),
        numeric: ForecastHistoricalNumericEstimate {
            calibration: ForecastPeakCalibration {
                demand_pressure: 0.0,
                full_probability,
                full_risk,
                route_class,
                should_use_peak_capacity: false,
                weighted_full_share: 0.0,
                weighted_fullish_share: 0.0,
                weighted_quantile: 0.5,
            },
            capacity: PeakCapacityPair {
                drive_up_capacity: 30.0,
                reservable_capacity: Some(10.0),
            },
            full_probability,
            full_risk,
            route_class,
            sample_size,
            weight: 4.5,
        },
    }
}

/// Construct one owned operational factor passed across the contract boundary.
fn factor(label: &str) -> ForecastFactor {
    ForecastFactor {
        detail: "held detail".to_owned(),
        impact: ForecastFactorImpact::Neutral,
        label: label.to_owned(),
    }
}

/// Construct one canonical shared crossing used by the estimate tail.
fn crossing(
    departure_delta: Option<f64>,
    drive_up_capacity: f64,
    is_cancelled: bool,
    reservable_capacity: f64,
) -> ForecastLiveCrossing {
    crate::contract::Crossing {
        arrival_id: "14".to_owned(),
        departure_delta,
        departure_id: "5".to_owned(),
        departure_time: 1_782_158_400.0,
        drive_up_capacity,
        capacity_report_updated_at: None,
        has_drive_up: true,
        has_reservations: true,
        is_cancelled,
        reservable_capacity,
        total_capacity: 100.0,
        vessel_id: None,
        vessel_name: None,
    }
    .into()
}

/// Encode an optional binary64 field while preserving signed zero.
fn number_token(value: Option<f64>) -> String {
    match value {
        Some(number) if number.is_nan() => "nan".to_owned(),
        Some(number) => format!("x{:016x}", number.to_bits()),
        None => "n".to_owned(),
    }
}

/// Encode every generated estimate field in stable wire order.
fn result_token(value: &FinalizedForecastSlot<CrossingEstimate>) -> String {
    let estimate = &value.estimate;
    let factors = estimate
        .factors
        .as_ref()
        .map(|factors| {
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
        })
        .unwrap_or_else(|| "u".to_owned());
    format!(
        "rewritten={};next={};pre={};confidence={};drive={};factors={factors};prob={};risk={};reserve={};route={};sample={};source={}",
        u8::from(value.coherence_rewritten),
        number_token(Some(value.next_rollover_demand)),
        number_token(Some(value.pre_coherence_probability)),
        estimate.confidence.map_or("u", ForecastConfidence::as_str),
        number_token(Some(estimate.drive_up_capacity)),
        number_token(estimate.full_probability),
        estimate.full_risk.map_or("u", ForecastFullRisk::as_str),
        number_token(estimate.reservable_capacity),
        estimate.route_class.map_or("u", ForecastRouteClass::as_str),
        number_token(estimate.sample_size),
        estimate.source.map_or("u", ForecastSource::as_str),
    )
}

/// Preserve historical fields, supplied factors and blended live source.
#[test]
fn regular_live_and_historical_assembly_uses_generated_fields() {
    let history = historical(
        0.3,
        ForecastFullRisk::Unlikely,
        ForecastRouteClass::HighVariance,
        5,
    );
    let live = crossing(None, 60.0, false, 20.0);
    let result = build_forecast_slot_estimate(ForecastSlotEstimateContractInput {
        capacity: capacity(30.0, Some(10.0), 30.0, Some(10.0), 2.0),
        factors: vec![factor("operational")],
        historical: Some(&history),
        live: ForecastSlotEstimateLive::Reported(&live),
        reconcile: false,
        total_capacity: 100.0,
    });

    assert_eq!(result.estimate.confidence, Some(ForecastConfidence::High));
    assert_eq!(result.estimate.source, Some(ForecastSource::Blended));
    assert_eq!(result.estimate.full_probability, Some(0.3));
    assert_eq!(result.estimate.full_risk, Some(ForecastFullRisk::Unlikely));
    assert_eq!(
        result.estimate.route_class,
        Some(ForecastRouteClass::HighVariance)
    );
    assert_eq!(result.estimate.sample_size, Some(5.0));
    assert_eq!(result.estimate.factors, Some(vec![factor("operational")]));
}

/// Use exact published defaults without inventing a timetable estimate.
#[test]
fn live_only_assembly_uses_defaults_and_preserves_nullable_reserve() {
    let live = crossing(None, 60.0, false, 20.0);
    let result = build_forecast_slot_estimate(ForecastSlotEstimateContractInput {
        capacity: capacity(40.0, None, 40.0, None, 0.0),
        factors: Vec::new(),
        historical: None,
        live: ForecastSlotEstimateLive::Reported(&live),
        reconcile: false,
        total_capacity: 100.0,
    });

    assert_eq!(result.estimate.confidence, Some(ForecastConfidence::Medium));
    assert_eq!(result.estimate.source, Some(ForecastSource::Live));
    assert_eq!(result.estimate.full_probability, Some(0.0));
    assert_eq!(result.estimate.full_risk, Some(ForecastFullRisk::Low));
    assert_eq!(
        result.estimate.route_class,
        Some(ForecastRouteClass::Standard)
    );
    assert_eq!(result.estimate.sample_size, Some(0.0));
    assert_eq!(result.estimate.reservable_capacity, None);
    assert_eq!(result.estimate.factors, Some(Vec::new()));
}

/// Historical-only input retains source and sample-based confidence.
#[test]
fn historical_only_assembly_has_no_synthetic_live_identity() {
    let history = historical(
        0.1,
        ForecastFullRisk::Low,
        ForecastRouteClass::Reservation,
        3,
    );
    let result = build_forecast_slot_estimate(ForecastSlotEstimateContractInput {
        capacity: capacity(50.0, Some(15.0), 50.0, Some(15.0), 0.0),
        factors: vec![factor("history")],
        historical: Some(&history),
        live: ForecastSlotEstimateLive::Absent,
        reconcile: false,
        total_capacity: 100.0,
    });

    assert_eq!(result.estimate.confidence, Some(ForecastConfidence::Medium));
    assert_eq!(result.estimate.source, Some(ForecastSource::Historical));
    assert_eq!(
        result.estimate.route_class,
        Some(ForecastRouteClass::Reservation)
    );
}

/// Reconcile a selected candidate through the generated estimate trait bridge.
#[test]
fn candidate_reconciliation_updates_generated_probability_and_risk() {
    let history = historical(0.9, ForecastFullRisk::High, ForecastRouteClass::Standard, 8);
    let live = crossing(None, 70.0, false, 20.0);
    let result = build_forecast_slot_estimate(ForecastSlotEstimateContractInput {
        capacity: capacity(50.0, Some(0.0), 50.0, Some(0.0), 0.0),
        factors: vec![factor("candidate")],
        historical: Some(&history),
        live: ForecastSlotEstimateLive::Reported(&live),
        reconcile: true,
        total_capacity: 100.0,
    });

    assert_eq!(result.pre_coherence_probability, 0.9);
    assert!(result.coherence_rewritten);
    assert_eq!(result.estimate.full_probability, Some(0.19));
    assert_eq!(result.estimate.full_risk, Some(ForecastFullRisk::Low));
}

/// Cancelled originals override published capacities and re-add constrained occupancy.
#[test]
fn cancelled_original_preserves_live_capacity_and_rollover() {
    let history = historical(0.9, ForecastFullRisk::High, ForecastRouteClass::Standard, 8);
    let cancelled = crossing(Some(f64::NAN), 77.0, true, 11.0);
    let result = build_forecast_slot_estimate(ForecastSlotEstimateContractInput {
        capacity: capacity(30.0, Some(10.0), 20.0, Some(10.0), 5.0),
        factors: vec![factor("cancelled")],
        historical: Some(&history),
        live: ForecastSlotEstimateLive::Reported(&cancelled),
        reconcile: true,
        total_capacity: 100.0,
    });

    assert_eq!(result.estimate.confidence, Some(ForecastConfidence::Low));
    assert_eq!(result.estimate.source, Some(ForecastSource::Disruption));
    assert_eq!(result.estimate.drive_up_capacity, 77.0);
    assert_eq!(result.estimate.reservable_capacity, Some(11.0));
    assert_eq!(result.next_rollover_demand, 47.0);
    assert_eq!(result.estimate.full_probability, Some(0.9));
}

/// Suppressed live identity remains original for disruption without becoming live source.
#[test]
fn suppressed_delayed_original_is_disruption_without_live_source() {
    let history = historical(
        0.3,
        ForecastFullRisk::Unlikely,
        ForecastRouteClass::HighVariance,
        5,
    );
    let delayed = crossing(Some(900.0), 60.0, false, 20.0);
    let result = build_forecast_slot_estimate(ForecastSlotEstimateContractInput {
        capacity: capacity(30.0, Some(10.0), 30.0, Some(10.0), 0.0),
        factors: vec![factor("suppressed")],
        historical: Some(&history),
        live: ForecastSlotEstimateLive::Suppressed(&delayed),
        reconcile: false,
        total_capacity: 100.0,
    });

    assert_eq!(result.estimate.confidence, Some(ForecastConfidence::Low));
    assert_eq!(result.estimate.source, Some(ForecastSource::Disruption));
}

/// Emit actual-source comparison vectors across ordinary and finalization branches.
#[test]
fn closed_oracle_vectors() {
    let history = historical(
        0.3,
        ForecastFullRisk::Unlikely,
        ForecastRouteClass::HighVariance,
        5,
    );
    let candidate = historical(0.9, ForecastFullRisk::High, ForecastRouteClass::Standard, 8);
    let open = crossing(None, 60.0, false, 20.0);
    let cancelled = crossing(None, 77.0, true, 11.0);
    let delayed = crossing(Some(900.0), 60.0, false, 20.0);
    let cases = [
        (
            "live-history",
            build_forecast_slot_estimate(ForecastSlotEstimateContractInput {
                capacity: capacity(30.0, Some(10.0), 30.0, Some(10.0), 2.0),
                factors: vec![factor("operational")],
                historical: Some(&history),
                live: ForecastSlotEstimateLive::Reported(&open),
                reconcile: false,
                total_capacity: 100.0,
            }),
        ),
        (
            "live-only",
            build_forecast_slot_estimate(ForecastSlotEstimateContractInput {
                capacity: capacity(40.0, None, 40.0, None, 0.0),
                factors: Vec::new(),
                historical: None,
                live: ForecastSlotEstimateLive::Reported(&open),
                reconcile: false,
                total_capacity: 100.0,
            }),
        ),
        (
            "candidate",
            build_forecast_slot_estimate(ForecastSlotEstimateContractInput {
                capacity: capacity(50.0, Some(0.0), 50.0, Some(0.0), 0.0),
                factors: vec![factor("candidate")],
                historical: Some(&candidate),
                live: ForecastSlotEstimateLive::Reported(&open),
                reconcile: true,
                total_capacity: 100.0,
            }),
        ),
        (
            "cancelled",
            build_forecast_slot_estimate(ForecastSlotEstimateContractInput {
                capacity: capacity(30.0, Some(10.0), 20.0, Some(10.0), 5.0),
                factors: vec![factor("cancelled")],
                historical: Some(&candidate),
                live: ForecastSlotEstimateLive::Reported(&cancelled),
                reconcile: true,
                total_capacity: 100.0,
            }),
        ),
        (
            "suppressed",
            build_forecast_slot_estimate(ForecastSlotEstimateContractInput {
                capacity: capacity(30.0, Some(10.0), 30.0, Some(10.0), 0.0),
                factors: vec![factor("suppressed")],
                historical: Some(&history),
                live: ForecastSlotEstimateLive::Suppressed(&delayed),
                reconcile: false,
                total_capacity: 100.0,
            }),
        ),
    ];

    println!("{ORACLE_BEGIN}");
    // preserve the exact fixed case order for byte comparison
    for (name, result) in cases {
        println!("{name}={}", result_token(&result));
    }
    println!("{ORACLE_END}");
}
