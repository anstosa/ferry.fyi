use super::*;

use crate::jobs::forecast_historical_capacity_statistics::WeightedQuantileError;

const ORACLE_BEGIN: &str = "forecast peak calibration oracle begin";
const ORACLE_END: &str = "forecast peak calibration oracle end";

/// Build one normalized sample with explicit availability and weight.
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

/// Build a neutral target profile.
const fn profile() -> ForecastPeakDemandProfile {
    ForecastPeakDemandProfile {
        calendar_total_pressure: 0.0,
        days_until_holiday: None,
        is_holiday_date: false,
        is_holiday_window: false,
    }
}

/// Encode one JavaScript number as exact binary64 or a payload-independent NaN.
fn number_token(value: f64) -> String {
    if value.is_nan() {
        "nan".to_owned()
    } else {
        format!("x{:016x}", value.to_bits())
    }
}

/// Encode one nullable capacity pair in source field order.
fn capacity_token(capacity: ForecastCapacityPair) -> String {
    let reservable = capacity
        .reservable_capacity
        .map_or_else(|| "null".to_owned(), number_token);
    format!(
        "drive={};reserve={reservable}",
        number_token(capacity.drive_up_capacity)
    )
}

/// Encode every peak-calibration output in source field order.
fn calibration_token(calibration: ForecastPeakCalibration) -> String {
    format!(
        "pressure={};prob={};risk={};route={};peak={};full={};fullish={};quantile={}",
        number_token(calibration.demand_pressure),
        number_token(calibration.full_probability),
        calibration.full_risk.as_str(),
        calibration.route_class.as_str(),
        u8::from(calibration.should_use_peak_capacity),
        number_token(calibration.weighted_full_share),
        number_token(calibration.weighted_fullish_share),
        number_token(calibration.weighted_quantile),
    )
}

#[test]
fn non_peak_preserves_nullable_mean_capacity() {
    let samples = [sample(100.0, 0.0, false, 1.0)];
    let mean = ForecastCapacityPair {
        drive_up_capacity: 60.0,
        reservable_capacity: None,
    };
    let result = get_peak_demand_capacity(&samples, mean, profile(), 100.0, None).unwrap();

    assert!(!result.calibration.should_use_peak_capacity);
    assert_eq!(result.capacity, mean);
    assert_eq!(result.capacity.reservable_capacity, None);
}

#[test]
fn half_full_high_variance_history_forces_strict_zero_capacity() {
    let samples = [sample(0.0, 0.0, false, 1.0), sample(100.0, 0.0, false, 1.0)];
    let mean = ForecastCapacityPair {
        drive_up_capacity: 50.0,
        reservable_capacity: Some(0.0),
    };
    let result = get_peak_demand_capacity(&samples, mean, profile(), 100.0, None).unwrap();

    assert_eq!(
        result.calibration.route_class,
        ForecastRouteClass::HighVariance
    );
    assert_eq!(result.calibration.full_probability, 0.76);
    assert_eq!(result.calibration.full_risk, ForecastFullRisk::Likely);
    assert_eq!(result.calibration.weighted_full_share, 0.5);
    assert_eq!(result.calibration.weighted_fullish_share, 0.5);
    assert_eq!(result.capacity.drive_up_capacity, 0.0);
    assert_eq!(result.capacity.reservable_capacity, Some(0.0));
}

#[test]
fn risk_thresholds_preserve_strict_high_boundary() {
    assert_eq!(full_risk(0.199_999_999), ForecastFullRisk::Low);
    assert_eq!(full_risk(0.2), ForecastFullRisk::Unlikely);
    assert_eq!(full_risk(0.5), ForecastFullRisk::Likely);
    assert_eq!(full_risk(0.8), ForecastFullRisk::Likely);
    assert_eq!(full_risk(0.800_000_001), ForecastFullRisk::High);
    assert_eq!(full_risk(f64::NAN), ForecastFullRisk::Low);
}

#[test]
fn capacity_thresholds_preserve_minimums_and_half_rounding() {
    let minimum_samples = [
        sample(1.0, 0.0, false, 1.0),
        sample(4.0, 0.0, false, 1.0),
        sample(8.0, 0.0, false, 1.0),
        sample(12.0, 0.0, false, 1.0),
        sample(13.0, 0.0, false, 1.0),
    ];
    let minimum = get_peak_calibration(&minimum_samples, profile(), 0.0, None);
    assert_eq!(minimum.weighted_full_share, 0.2);
    assert_eq!(minimum.weighted_fullish_share, 0.4);

    let rounded_samples = [sample(3.0, 0.0, false, 1.0), sample(4.0, 0.0, false, 1.0)];
    let rounded = get_peak_calibration(&rounded_samples, profile(), 125.0, None);
    assert_eq!(rounded.weighted_full_share, 0.5);
    assert_eq!(rounded.weighted_fullish_share, 1.0);
}

#[test]
fn holiday_calendar_route_and_learned_pressure_follow_source_precedence() {
    let ample = [sample(100.0, 0.0, false, 1.0)];
    let mut target = profile();
    target.is_holiday_date = true;
    target.days_until_holiday = Some(1.0);
    target.is_holiday_window = true;
    let holiday = get_peak_calibration(&ample, target, 100.0, Some(100.0));
    assert_eq!(holiday.demand_pressure, 0.38);

    target.is_holiday_date = false;
    let pre_holiday = get_peak_calibration(&ample, target, 100.0, Some(-100.0));
    assert_eq!(pre_holiday.demand_pressure, 0.0);

    target.days_until_holiday = None;
    let window = get_peak_calibration(&ample, target, 100.0, None);
    assert_eq!(window.demand_pressure, 0.07);

    target.is_holiday_window = false;
    target.calendar_total_pressure = 0.1;
    let calendar = get_peak_calibration(&ample, target, 100.0, Some(0.0));
    assert!(calendar.should_use_peak_capacity);
}

#[test]
fn reservation_priority_and_weighted_split_match_source() {
    let route_samples = [sample(0.0, 0.0, true, 1.0), sample(100.0, 0.0, false, 3.0)];
    let calibration = get_peak_calibration(&route_samples, profile(), 100.0, None);
    assert_eq!(calibration.route_class, ForecastRouteClass::Reservation);

    let split_samples = [sample(5.0, 5.0, false, 1.0), sample(20.0, 0.0, false, 3.0)];
    let capacity = split_available_capacity(40.0, &split_samples);
    assert_eq!(capacity.drive_up_capacity, 35.0);
    assert_eq!(capacity.reservable_capacity, Some(5.0));
}

#[test]
fn nan_pressure_propagates_without_inventing_a_risk_class() {
    let samples = [sample(100.0, 0.0, false, 1.0)];
    let mut target = profile();
    target.calendar_total_pressure = f64::NAN;
    let calibration = get_peak_calibration(&samples, target, 100.0, None);

    assert!(calibration.demand_pressure.is_nan());
    assert!(calibration.full_probability.is_nan());
    assert_eq!(calibration.full_risk, ForecastFullRisk::Low);
    assert!(!calibration.should_use_peak_capacity);
}

#[test]
fn nan_sort_values_remain_behind_typed_peak_integration_gate() {
    let samples = [sample(f64::NAN, 0.0, false, 1.0)];
    let mean = ForecastCapacityPair {
        drive_up_capacity: 20.0,
        reservable_capacity: None,
    };
    let non_peak = get_peak_demand_capacity(&samples, mean, profile(), 100.0, None).unwrap();
    assert_eq!(non_peak.capacity, mean);

    let mut peak_profile = profile();
    peak_profile.is_holiday_date = true;
    let error = get_peak_demand_capacity(&samples, mean, peak_profile, 100.0, None)
        .expect_err("peak quantile must not classify a NaN sort value");
    assert_eq!(
        error,
        ForecastPeakCapacityError::UnclassifiedQuantileDomain(WeightedQuantileError::NaNValue {
            index: 0
        })
    );
}

#[test]
fn closed_oracle_vectors() {
    let ample = [sample(100.0, 0.0, false, 1.0)];
    let mean = ForecastCapacityPair {
        drive_up_capacity: 60.0,
        reservable_capacity: None,
    };
    let non_peak = get_peak_demand_capacity(&ample, mean, profile(), 100.0, None).unwrap();
    let mixed = [sample(0.0, 0.0, false, 1.0), sample(100.0, 0.0, false, 1.0)];
    let mixed_peak = get_peak_demand_capacity(&mixed, mean, profile(), 100.0, None).unwrap();
    let split = split_available_capacity(
        40.0,
        &[sample(5.0, 5.0, false, 1.0), sample(20.0, 0.0, false, 3.0)],
    );
    let mut holiday_profile = profile();
    holiday_profile.is_holiday_date = true;
    holiday_profile.days_until_holiday = Some(1.0);
    holiday_profile.is_holiday_window = true;
    let holiday = get_peak_calibration(&ample, holiday_profile, 100.0, Some(100.0));
    let mut nan_profile = profile();
    nan_profile.calendar_total_pressure = f64::NAN;
    let nan = get_peak_calibration(&ample, nan_profile, 100.0, None);
    let lines = [
        format!(
            "supported/non-peak={};{}",
            capacity_token(non_peak.capacity),
            calibration_token(non_peak.calibration)
        ),
        format!(
            "supported/mixed-peak={};{}",
            capacity_token(mixed_peak.capacity),
            calibration_token(mixed_peak.calibration)
        ),
        format!("supported/split={}", capacity_token(split)),
        format!("supported/holiday={}", calibration_token(holiday)),
        format!("supported/nan-pressure={}", calibration_token(nan)),
    ];

    assert_eq!(lines.len(), 5);
    // checker-only emission keeps normal tests quiet
    if std::env::var_os("FORECAST_PEAK_CALIBRATION_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}");
        // preserve protocol order for exact TypeScript comparison
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}
