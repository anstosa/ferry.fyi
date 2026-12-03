use super::*;

use crate::jobs::{
    forecast_historical_capacity_statistics::WeightedQuantileError,
    forecast_peak_calibration::ForecastPeakCapacityError,
};

const ORACLE_BEGIN: &str = "forecast historical numeric oracle begin";
const ORACLE_END: &str = "forecast historical numeric oracle end";

/// Build one normalized ordered sample.
const fn sample(
    drive_up_capacity: f64,
    reservable_capacity: f64,
    has_reservations: bool,
    weight: f64,
) -> NormalizedHistoricalCapacitySample {
    NormalizedHistoricalCapacitySample {
        drive_up_capacity,
        has_reservations,
        reservable_capacity,
        weight,
    }
}

/// Build one neutral target profile.
const fn profile() -> ForecastPeakDemandProfile {
    ForecastPeakDemandProfile {
        calendar_total_pressure: 0.0,
        days_until_holiday: None,
        is_holiday_date: false,
        is_holiday_window: false,
    }
}

/// Encode exact binary64 outputs while normalizing NaN payloads.
fn number_token(value: f64) -> String {
    if value.is_nan() {
        "nan".to_owned()
    } else {
        format!("x{:016x}", value.to_bits())
    }
}

/// Encode one complete numeric estimate in output order.
fn estimate_token(estimate: ForecastHistoricalNumericEstimate) -> String {
    let reservable = estimate
        .capacity
        .reservable_capacity
        .map_or_else(|| "null".to_owned(), number_token);
    format!(
        "drive={};reserve={reservable};prob={};risk={};route={};size={};weight={};pressure={};quantile={}",
        number_token(estimate.capacity.drive_up_capacity),
        number_token(estimate.full_probability),
        estimate.full_risk.as_str(),
        estimate.route_class.as_str(),
        estimate.sample_size,
        number_token(estimate.weight),
        number_token(estimate.calibration.demand_pressure),
        number_token(estimate.calibration.weighted_quantile),
    )
}

#[test]
/// Preserve ordered weighted means and the original left-to-right weight reduction.
fn baseline_uses_ordered_weighted_means_and_original_weight_sum() {
    let samples = [
        sample(80.0, 20.0, false, 1.005),
        sample(80.0, 20.0, false, 2.005),
    ];
    let estimate = get_historical_numeric_estimate(
        &samples,
        profile(),
        100.0,
        None,
        ForecastHistoricalNumericContext::Baseline,
    )
    .unwrap()
    .unwrap();

    assert_eq!(estimate.capacity.drive_up_capacity, 80.0);
    assert_eq!(estimate.capacity.reservable_capacity, Some(20.0));
    assert_eq!(estimate.full_probability, 0.0);
    assert_eq!(estimate.full_risk, ForecastFullRisk::Low);
    assert_eq!(estimate.route_class, ForecastRouteClass::Standard);
    assert_eq!(estimate.sample_size, 2);
    assert_eq!(estimate.weight, 3.01);

    let cancellation_samples = [
        sample(80.0, 20.0, false, 1.0e16),
        sample(80.0, 20.0, false, 1.0),
        sample(80.0, 20.0, false, -1.0e16),
    ];
    let cancellation = get_historical_numeric_estimate(
        &cancellation_samples,
        profile(),
        100.0,
        None,
        ForecastHistoricalNumericContext::Baseline,
    )
    .unwrap()
    .unwrap();
    assert_eq!(cancellation.weight, 0.0);
}

#[test]
/// Treat an explicit candidate context as active even without an adjustment.
fn candidate_context_without_adjustment_regularizes_to_explicit_baseline() {
    let samples = [sample(80.0, 20.0, false, 1.0)];
    let estimate = get_historical_numeric_estimate(
        &samples,
        profile(),
        100.0,
        None,
        ForecastHistoricalNumericContext::Candidate {
            adjustment: None,
            baseline_full_probability: 0.6,
        },
    )
    .unwrap()
    .unwrap();

    assert_eq!(estimate.full_probability, 0.6);
    assert_eq!(estimate.full_risk, ForecastFullRisk::Likely);
    assert_eq!(estimate.capacity.drive_up_capacity, 80.0);
    assert_eq!(estimate.capacity.reservable_capacity, Some(20.0));
}

#[test]
/// Apply positive demand to drive-up capacity before reservable capacity.
fn positive_adjustment_shifts_drive_up_first_and_regularizes_asymmetrically() {
    let samples = [sample(60.0, 20.0, false, 1.0)];
    let estimate = get_historical_numeric_estimate(
        &samples,
        profile(),
        100.0,
        None,
        ForecastHistoricalNumericContext::Candidate {
            adjustment: Some(ForecastHeldDemandShockAdjustment {
                occupied_share_delta: 0.1,
            }),
            baseline_full_probability: 0.1,
        },
    )
    .unwrap()
    .unwrap();

    assert_eq!(estimate.capacity.drive_up_capacity, 50.0);
    assert_eq!(estimate.capacity.reservable_capacity, Some(20.0));
    assert_eq!(estimate.full_probability.to_bits(), 0x3fa2_6e97_8d4f_df3a);
    assert_eq!(estimate.full_risk, ForecastFullRisk::Low);
}

#[test]
/// Retain occurrence order and non-capacity evidence while shifting samples.
fn shift_capacity_preserves_order_weights_and_reservation_evidence() {
    let samples = [sample(10.0, 20.0, true, 2.0), sample(40.0, 0.0, false, 3.0)];
    let increased = shift_capacity_samples_for_demand(&samples, 0.25, 100.0);
    let decreased = shift_capacity_samples_for_demand(&samples, -0.25, 100.0);

    assert_eq!(increased[0], sample(0.0, 5.0, true, 2.0));
    assert_eq!(increased[1], sample(15.0, 0.0, false, 3.0));
    assert_eq!(decreased[0], sample(35.0, 20.0, true, 2.0));
    assert_eq!(decreased[1], sample(65.0, 0.0, false, 3.0));
}

#[test]
/// Match regularization and point-alignment threshold boundaries.
fn probability_regularization_and_point_alignment_match_source_boundaries() {
    assert_eq!(
        regularize_demand_shock_probability(0.1, 0.0, 0.1).to_bits(),
        0x3fa2_6e97_8d4f_df3a
    );
    assert_eq!(regularize_demand_shock_probability(0.2, 0.0, -0.1), 0.168);
    let full = ForecastCapacityPair {
        drive_up_capacity: 0.0,
        reservable_capacity: Some(0.0),
    };
    let aligned = align_demand_shock_point_estimate(full, 0.49, 0.1, 100.0);
    assert_eq!(aligned.drive_up_capacity, 3.0);
    assert_eq!(
        align_demand_shock_point_estimate(full, 0.5, 0.1, 100.0),
        full
    );
    assert_eq!(
        align_demand_shock_point_estimate(full, 0.49, 0.0, 100.0),
        full
    );
}

#[test]
/// Keep empty history normal while refusing the accepted NaN quantile domain.
fn empty_input_returns_no_estimate_while_nan_peak_quantile_holds() {
    let empty = get_historical_numeric_estimate(
        &[],
        profile(),
        100.0,
        None,
        ForecastHistoricalNumericContext::Baseline,
    );
    assert_eq!(empty, Ok(None));

    let mut peak = profile();
    peak.is_holiday_date = true;
    let nan = get_historical_numeric_estimate(
        &[sample(f64::NAN, 0.0, false, 1.0)],
        peak,
        100.0,
        None,
        ForecastHistoricalNumericContext::Baseline,
    );
    assert_eq!(
        nan,
        Err(ForecastHistoricalNumericError::PeakCapacity(
            ForecastPeakCapacityError::UnclassifiedQuantileDomain(
                WeightedQuantileError::NaNValue { index: 0 }
            )
        ))
    );
}

#[test]
/// Preserve JavaScript zero-weight NaN propagation for candidate regularization.
fn candidate_without_adjustment_preserves_nan_shifted_probability() {
    let mut nan_profile = profile();
    nan_profile.calendar_total_pressure = f64::NAN;
    let estimate = get_historical_numeric_estimate(
        &[sample(80.0, 20.0, false, 1.0)],
        nan_profile,
        100.0,
        None,
        ForecastHistoricalNumericContext::Candidate {
            adjustment: None,
            baseline_full_probability: 0.6,
        },
    )
    .unwrap()
    .unwrap();

    assert!(estimate.full_probability.is_nan());
    assert_eq!(estimate.full_risk, ForecastFullRisk::Low);
}

#[test]
/// Keep an explicit signed-zero adjustment in candidate semantics without shifting.
fn candidate_zero_adjustment_still_uses_baseline_probability_and_original_sum() {
    let samples = [
        sample(80.0, 20.0, false, 1.111),
        sample(80.0, 20.0, false, 2.222),
    ];
    let estimate = get_historical_numeric_estimate(
        &samples,
        profile(),
        100.0,
        None,
        ForecastHistoricalNumericContext::Candidate {
            adjustment: Some(ForecastHeldDemandShockAdjustment {
                occupied_share_delta: -0.0,
            }),
            baseline_full_probability: 0.42,
        },
    )
    .unwrap()
    .unwrap();

    assert_eq!(estimate.full_probability, 0.42);
    assert_eq!(estimate.full_risk, ForecastFullRisk::Unlikely);
    assert_eq!(estimate.weight, 3.33);
}

#[test]
/// Emit the closed cross-language protocol only for the isolated checker.
fn closed_oracle_vectors() {
    let baseline_samples = [
        sample(80.0, 20.0, false, 1.005),
        sample(80.0, 20.0, false, 2.005),
    ];
    let baseline = get_historical_numeric_estimate(
        &baseline_samples,
        profile(),
        100.0,
        None,
        ForecastHistoricalNumericContext::Baseline,
    )
    .unwrap()
    .unwrap();
    let no_adjustment = get_historical_numeric_estimate(
        &baseline_samples,
        profile(),
        100.0,
        None,
        ForecastHistoricalNumericContext::Candidate {
            adjustment: None,
            baseline_full_probability: 0.6,
        },
    )
    .unwrap()
    .unwrap();
    let positive = get_historical_numeric_estimate(
        &[sample(60.0, 20.0, false, 1.0)],
        profile(),
        100.0,
        None,
        ForecastHistoricalNumericContext::Candidate {
            adjustment: Some(ForecastHeldDemandShockAdjustment {
                occupied_share_delta: 0.1,
            }),
            baseline_full_probability: 0.1,
        },
    )
    .unwrap()
    .unwrap();
    let negative = get_historical_numeric_estimate(
        &[sample(10.0, 0.0, false, 1.0)],
        profile(),
        100.0,
        None,
        ForecastHistoricalNumericContext::Candidate {
            adjustment: Some(ForecastHeldDemandShockAdjustment {
                occupied_share_delta: -0.1,
            }),
            baseline_full_probability: 0.2,
        },
    )
    .unwrap()
    .unwrap();
    let zero_adjustment = get_historical_numeric_estimate(
        &baseline_samples,
        profile(),
        100.0,
        None,
        ForecastHistoricalNumericContext::Candidate {
            adjustment: Some(ForecastHeldDemandShockAdjustment {
                occupied_share_delta: -0.0,
            }),
            baseline_full_probability: 0.42,
        },
    )
    .unwrap()
    .unwrap();
    let mut nan_profile = profile();
    nan_profile.calendar_total_pressure = f64::NAN;
    let nan_without_adjustment = get_historical_numeric_estimate(
        &[sample(80.0, 20.0, false, 1.0)],
        nan_profile,
        100.0,
        None,
        ForecastHistoricalNumericContext::Candidate {
            adjustment: None,
            baseline_full_probability: 0.6,
        },
    )
    .unwrap()
    .unwrap();
    let cancellation = get_historical_numeric_estimate(
        &[
            sample(80.0, 20.0, false, 1.0e16),
            sample(80.0, 20.0, false, 1.0),
            sample(80.0, 20.0, false, -1.0e16),
        ],
        profile(),
        100.0,
        None,
        ForecastHistoricalNumericContext::Baseline,
    )
    .unwrap()
    .unwrap();
    let lines = [
        format!("supported/baseline={}", estimate_token(baseline)),
        format!(
            "supported/candidate-no-adjustment={}",
            estimate_token(no_adjustment)
        ),
        format!("supported/positive={}", estimate_token(positive)),
        format!("supported/negative={}", estimate_token(negative)),
        format!(
            "supported/zero-adjustment={}",
            estimate_token(zero_adjustment)
        ),
        format!(
            "supported/candidate-nan-no-adjustment={}",
            estimate_token(nan_without_adjustment)
        ),
        format!(
            "supported/order-sensitive-weight={}",
            estimate_token(cancellation)
        ),
    ];

    assert_eq!(lines.len(), 7);
    // checker-only emission keeps normal tests quiet
    if std::env::var_os("FORECAST_HISTORICAL_NUMERIC_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}");
        // preserve protocol order for exact TypeScript comparison
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}
