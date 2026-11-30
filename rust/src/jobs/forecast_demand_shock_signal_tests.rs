use super::*;

const ORACLE_BEGIN: &str = "forecast demand shock signal oracle begin";
const ORACLE_END: &str = "forecast demand shock signal oracle end";

/// Use Rust's native primitive only for the explicitly compared supported vectors.
struct NativePow2;

impl ForecastDemandShockPow2Port for NativePow2 {
    /// Evaluate one test-only native `powf` observation.
    fn pow2(&mut self, exponent: f64) -> f64 {
        2.0_f64.powf(exponent)
    }
}

/// Fail if invalid source inputs reach the injected primitive boundary.
struct RejectPow2;

impl ForecastDemandShockPow2Port for RejectPow2 {
    /// Reject every call because invalid inputs must return before this boundary.
    fn pow2(&mut self, _exponent: f64) -> f64 {
        panic!("invalid decay input reached pow2 port")
    }
}

/// Encode exact binary64 output while normalizing NaN payloads.
fn number_token(value: f64) -> String {
    if value.is_nan() {
        "nan".to_owned()
    } else {
        format!("x{:016x}", value.to_bits())
    }
}

/// Encode one nullable numeric field.
fn optional_number_token(value: Option<f64>) -> String {
    value.map_or_else(|| "null".to_owned(), number_token)
}

/// Encode one complete signal in source field order.
fn signal_token(signal: Option<ForecastDemandShockSignal>) -> String {
    let Some(signal) = signal else {
        return "null".to_owned();
    };
    format!(
        "base={};effective={};delta={};observed={};raw={};reference={};size={};target={}",
        optional_number_token(signal.base_occupied_share),
        number_token(signal.effective_sample_size),
        number_token(signal.occupied_share_delta),
        number_token(signal.observed_occupied_share),
        number_token(signal.raw_residual),
        number_token(signal.reference_occupied_share),
        signal.sample_size,
        optional_number_token(signal.target_occupied_share),
    )
}

/// Build one same-day held residual occurrence.
const fn same_day(
    age_minutes: f64,
    observed_occupied_share: f64,
    reference_occupied_share: f64,
) -> DemandShockSameDaySample {
    DemandShockSameDaySample {
        age_minutes,
        observed_occupied_share,
        reference_occupied_share,
    }
}

/// Preserve finite validation and exact supported half-life primitives.
#[test]
fn half_life_rejects_invalid_inputs_and_preserves_supported_values() {
    let mut rejected = RejectPow2;
    assert_eq!(get_half_life_weight(f64::NAN, 1.0, &mut rejected), 0.0);
    assert_eq!(get_half_life_weight(1.0, f64::INFINITY, &mut rejected), 0.0);
    assert_eq!(get_half_life_weight(-1.0, 1.0, &mut rejected), 0.0);
    assert_eq!(get_half_life_weight(1.0, 0.0, &mut rejected), 0.0);
    let mut native = NativePow2;
    assert_eq!(get_half_life_weight(90.0, 90.0, &mut native), 0.5);
    assert_eq!(
        get_half_life_weight(1_234.0, 5_678.0, &mut native).to_bits(),
        0x3feb_8665_84e8_1b1f
    );
}

/// Exclude every nonfinite or nonpositive effective-sample weight.
#[test]
fn effective_sample_size_filters_unusable_weights() {
    let value = get_effective_sample_size(&[1.0, f64::NAN, -1.0, 0.0, f64::INFINITY, 2.0]);
    assert_eq!(value, 1.8);
    assert_eq!(get_effective_sample_size(&[0.0, -1.0, f64::NAN]), 0.0);
}

/// Normalize occupied counts while retaining nullable and NaN source domains.
#[test]
fn occupied_share_normalization_matches_source_capacity_guards() {
    let source = DemandShockCapacityObservation {
        drive_up_capacity: 50.0,
        reservable_capacity: Some(25.0),
        total_capacity: 100.0,
    };
    assert_eq!(normalize_occupied_share(source, 200.0), Some(0.125));
    assert_eq!(normalize_occupied_share(source, 0.0), None);
    let nan_source = DemandShockCapacityObservation {
        total_capacity: f64::NAN,
        ..source
    };
    assert!(
        normalize_occupied_share(nan_source, 100.0)
            .expect("NaN is numeric rather than nullable")
            .is_nan()
    );
}

/// Cap incremental regime pressure while preserving all held cohort fields.
#[test]
fn incremental_regime_signal_applies_shrink_and_pressure_cap() {
    let signal = get_incremental_regime_signal(0.4, 4.0, 0.7, 0.5, 8);
    assert_eq!(signal.raw_residual.to_bits(), (0.7_f64 - 0.5).to_bits());
    assert_eq!(signal.target_occupied_share, Some(0.5666666666666667));
    assert_eq!(signal.occupied_share_delta, 0.12);
    assert_eq!(signal.sample_size, 8);
}

/// Select the youngest five valid rows stably and enforce three-row minimum.
#[test]
fn same_day_signal_filters_sorts_caps_and_honors_horizon() {
    let samples = [
        same_day(30.0, 0.8, 0.4),
        same_day(10.0, 0.7, 0.5),
        same_day(20.0, 0.6, 0.5),
        same_day(40.0, 0.9, 0.5),
        same_day(5.0, 0.4, 0.5),
        same_day(50.0, 1.0, 0.0),
        same_day(f64::NAN, 1.0, 0.0),
        same_day(-1.0, 1.0, 0.0),
        same_day(1.0, f64::INFINITY, 0.0),
        same_day(1.0, 0.0, f64::NEG_INFINITY),
    ];
    let mut native = NativePow2;
    let signal =
        get_same_day_signal(2.0, &samples, &mut native).expect("five valid rows form a signal");
    assert_eq!(signal.sample_size, 5);
    assert!(signal.occupied_share_delta > 0.0);
    let after_horizon = get_same_day_signal(6.000000000000001, &samples, &mut native)
        .expect("row strength is independent of target horizon");
    assert_eq!(after_horizon.occupied_share_delta, 0.0);
    let at_horizon = get_same_day_signal(6.0, &samples, &mut native)
        .expect("six hours remains inside the source horizon");
    assert!(at_horizon.occupied_share_delta > 0.0);
    assert_eq!(get_same_day_signal(2.0, &samples[..2], &mut native), None);

    let tied = [
        same_day(10.0, 0.0, 0.0),
        same_day(10.0, 0.0, 0.0),
        same_day(10.0, 0.0, 0.0),
        same_day(10.0, 0.0, 0.0),
        same_day(10.0, 0.0, 0.0),
        same_day(10.0, 1.0, 0.0),
    ];
    let stable = get_same_day_signal(2.0, &tied, &mut native)
        .expect("the first five tied occurrences form the signal");
    assert_eq!(stable.raw_residual, 0.0);

    let negative = [same_day(0.0, 0.0, 1.0); 3];
    let zero_horizon = get_same_day_signal(0.0, &negative, &mut native)
        .expect("zero horizon suppresses rather than removes the signal");
    assert_eq!(
        zero_horizon.occupied_share_delta.to_bits(),
        (-0.0_f64).to_bits()
    );

    let capped = [same_day(0.0, 1.0, 0.0); 5];
    let capped_signal = get_same_day_signal(2.0, &capped, &mut native)
        .expect("five complete rows form the capped signal");
    assert_eq!(capped_signal.occupied_share_delta, 0.09);

    let underflow = [same_day(f64::MAX, 1.0, 0.0); 3];
    let zero_weight = get_same_day_signal(2.0, &underflow, &mut native)
        .expect("zero-weight rows retain the nullable signal shape");
    assert_eq!(zero_weight.effective_sample_size, 0.0);
    assert_eq!(zero_weight.observed_occupied_share, 0.0);
    assert_eq!(zero_weight.raw_residual, 0.0);
}

/// Preserve asymmetric shrink, bounded sums and strict material threshold.
#[test]
fn regularization_and_combination_match_source_boundaries() {
    assert_eq!(regularize_demand_shock_delta(0.4), 0.25);
    assert_eq!(regularize_demand_shock_delta(-0.1), -0.04000000000000001);
    let small = ForecastDemandShockSignal {
        base_occupied_share: None,
        effective_sample_size: 1.0,
        occupied_share_delta: 0.009999999999999998,
        observed_occupied_share: 0.0,
        raw_residual: 0.0,
        reference_occupied_share: 0.0,
        sample_size: 3,
        target_occupied_share: None,
    };
    assert_eq!(
        combine_demand_shock_signals(Some(small), None).occupied_share_delta,
        0.0
    );
    let exact = ForecastDemandShockSignal {
        occupied_share_delta: 0.01,
        ..small
    };
    assert_eq!(
        combine_demand_shock_signals(Some(exact), None).occupied_share_delta,
        0.01
    );
    let negative_material = ForecastDemandShockSignal {
        occupied_share_delta: -0.05,
        ..small
    };
    assert_ne!(
        combine_demand_shock_signals(Some(negative_material), None).occupied_share_delta,
        0.0
    );
    let negative_immaterial = ForecastDemandShockSignal {
        occupied_share_delta: -0.049,
        ..small
    };
    assert_eq!(
        combine_demand_shock_signals(Some(negative_immaterial), None).occupied_share_delta,
        0.0
    );
    let nan = ForecastDemandShockSignal {
        occupied_share_delta: f64::NAN,
        ..small
    };
    assert!(
        combine_demand_shock_signals(Some(nan), None)
            .occupied_share_delta
            .is_nan()
    );
}

/// Emit the closed exact-source comparison protocol only for the checker.
#[test]
fn closed_oracle_vectors() {
    let regime = get_incremental_regime_signal(0.4, 4.0, 0.7, 0.5, 8);
    let same_day_samples = [
        same_day(30.0, 0.8, 0.4),
        same_day(10.0, 0.7, 0.5),
        same_day(20.0, 0.6, 0.5),
        same_day(40.0, 0.9, 0.5),
        same_day(5.0, 0.4, 0.5),
        same_day(50.0, 1.0, 0.0),
        same_day(f64::NAN, 1.0, 0.0),
    ];
    let mut native = NativePow2;
    let same_day_signal = get_same_day_signal(2.0, &same_day_samples, &mut native);
    let same_day_six = get_same_day_signal(6.0, &same_day_samples, &mut native);
    let adjustment = combine_demand_shock_signals(Some(regime), same_day_signal);
    let normalized = normalize_occupied_share(
        DemandShockCapacityObservation {
            drive_up_capacity: 50.0,
            reservable_capacity: Some(25.0),
            total_capacity: 100.0,
        },
        200.0,
    );
    let tied = [
        same_day(10.0, 0.0, 0.0),
        same_day(10.0, 0.0, 0.0),
        same_day(10.0, 0.0, 0.0),
        same_day(10.0, 0.0, 0.0),
        same_day(10.0, 0.0, 0.0),
        same_day(10.0, 1.0, 0.0),
    ];
    let stable_tie = get_same_day_signal(2.0, &tied, &mut native)
        .expect("the first five tied rows form an exact signal");
    let negative = [same_day(0.0, 0.0, 1.0); 3];
    let zero_horizon = get_same_day_signal(0.0, &negative, &mut native)
        .expect("zero horizon retains the exact signed result");
    let past_horizon = get_same_day_signal(6.000000000000001, &same_day_samples, &mut native)
        .expect("past-horizon rows retain the exact signal shape");
    let capped = get_same_day_signal(2.0, &[same_day(0.0, 1.0, 0.0); 5], &mut native)
        .expect("five rows produce the capped same-day signal");
    let material_template = ForecastDemandShockSignal {
        base_occupied_share: None,
        effective_sample_size: 1.0,
        occupied_share_delta: 0.01,
        observed_occupied_share: 0.0,
        raw_residual: 0.0,
        reference_occupied_share: 0.0,
        sample_size: 3,
        target_occupied_share: None,
    };
    let exact_material = combine_demand_shock_signals(Some(material_template), None);
    let negative_material = combine_demand_shock_signals(
        Some(ForecastDemandShockSignal {
            occupied_share_delta: -0.05,
            ..material_template
        }),
        None,
    );
    let negative_immaterial = combine_demand_shock_signals(
        Some(ForecastDemandShockSignal {
            occupied_share_delta: -0.049,
            ..material_template
        }),
        None,
    );
    let invalid_normalized = normalize_occupied_share(
        DemandShockCapacityObservation {
            drive_up_capacity: 0.0,
            reservable_capacity: None,
            total_capacity: 100.0,
        },
        0.0,
    );
    let nan_normalized = normalize_occupied_share(
        DemandShockCapacityObservation {
            drive_up_capacity: 0.0,
            reservable_capacity: None,
            total_capacity: f64::NAN,
        },
        100.0,
    );
    let lines = [
        format!(
            "supported/half-life={},{}",
            number_token(get_half_life_weight(1_234.0, 5_678.0, &mut native)),
            number_token(get_half_life_weight(90.0, 90.0, &mut native))
        ),
        format!(
            "supported/effective={}",
            number_token(get_effective_sample_size(&[
                1.0,
                f64::NAN,
                -1.0,
                0.0,
                f64::INFINITY,
                2.0,
            ]))
        ),
        format!("supported/normalize={}", optional_number_token(normalized)),
        format!("supported/regime={}", signal_token(Some(regime))),
        format!("supported/same-day={}", signal_token(same_day_signal)),
        format!("supported/same-day-six={}", signal_token(same_day_six)),
        format!(
            "supported/combine=delta={};recent={};same={}",
            number_token(adjustment.occupied_share_delta),
            signal_token(adjustment.recent_regime),
            signal_token(adjustment.same_day),
        ),
        format!(
            "supported/boundaries=tie={};zero-horizon={};past-horizon={};cap={};positive-material={};negative-material={};negative-immaterial={};invalid-normalize={};nan-normalize={}",
            number_token(stable_tie.raw_residual),
            number_token(zero_horizon.occupied_share_delta),
            number_token(past_horizon.occupied_share_delta),
            number_token(capped.occupied_share_delta),
            number_token(exact_material.occupied_share_delta),
            number_token(negative_material.occupied_share_delta),
            number_token(negative_immaterial.occupied_share_delta),
            optional_number_token(invalid_normalized),
            optional_number_token(nan_normalized),
        ),
    ];

    assert_eq!(lines.len(), 8);
    // checker-only emission keeps ordinary focused tests quiet
    if std::env::var_os("FORECAST_DEMAND_SHOCK_SIGNAL_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}");
        // preserve exact protocol order for cross-language comparison
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}
