use super::*;

const BACKTEST_SOURCE: &str = include_str!("../../../server/lib/forecastBacktest.ts");
const THRESHOLD_SOURCE: &str = include_str!("../../../server/lib/forecastRegressionThresholds.ts");

/// build one complete report
fn report(value: f64) -> BinaryForecastReport {
    BinaryForecastReport {
        brier: value,
        false_full_rate: value,
        precision: value,
        recall: value,
    }
}

/// build the typescript baseline
fn baseline() -> BacktestMetricSnapshot {
    BacktestMetricSnapshot {
        coherence_violation_rate: 0.0,
        high_miss_rate: 0.1,
        low_miss_rate: 0.1,
        mae: 10.0,
        p90: 20.0,
        practical_full: BinaryForecastReport {
            brier: 0.1,
            false_full_rate: 0.1,
            precision: 0.8,
            recall: 0.8,
        },
        strict_full: BinaryForecastReport {
            brier: 0.1,
            false_full_rate: 0.1,
            precision: 0.8,
            recall: 0.8,
        },
    }
}

/// pin canonical threshold literals
#[test]
fn pins_canonical_threshold_sources() {
    assert!(BACKTEST_SOURCE.contains("STRICT_FULL_AVAILABLE_THRESHOLD = 0.02"));
    assert!(BACKTEST_SOURCE.contains("PRACTICAL_FULL_AVAILABLE_THRESHOLD = 0.1"));
    assert!(THRESHOLD_SOURCE.contains("brierDelta: 0.01"));
    assert!(THRESHOLD_SOURCE.contains("falseFullRateDelta: 0.02"));
    assert!(THRESHOLD_SOURCE.contains("maeDelta: 2"));
    assert!(THRESHOLD_SOURCE.contains("p90Delta: 5"));
    assert!(THRESHOLD_SOURCE.contains("precisionDelta: -0.02"));
    assert!(THRESHOLD_SOURCE.contains("recallDelta: -0.01"));
}

/// match event boundaries
#[test]
fn classifies_full_event_boundaries() {
    assert!(is_strict_full_event(2.0, 100.0));
    assert!(!is_strict_full_event(3.0, 100.0));
    assert!(is_practical_full_event(9.0, 100.0));
    assert!(!is_practical_full_event(10.0, 100.0));
    assert!(is_practical_full_event(0.0, 100.0));
    assert!(!is_strict_full_event(0.0, 0.0));
    assert!(!is_practical_full_event(0.0, 0.0));
}

/// match binary metric math
#[test]
fn accumulates_binary_forecast_metrics() {
    let mut stats = create_binary_forecast_stats();
    add_binary_forecast_sample(&mut stats, false, 0.0);
    add_binary_forecast_sample(&mut stats, true, 1.0);
    add_binary_forecast_sample(&mut stats, true, 0.5);
    assert_eq!(
        to_binary_forecast_report(stats),
        BinaryForecastReport {
            brier: 1.0 / 12.0,
            false_full_rate: 0.0,
            precision: 1.0,
            recall: 1.0,
        }
    );
    assert_eq!(
        to_binary_forecast_report(create_binary_forecast_stats()),
        BinaryForecastReport::default()
    );

    let mut bounded = create_binary_forecast_stats();
    add_binary_forecast_sample(&mut bounded, false, -1.0);
    add_binary_forecast_sample(&mut bounded, true, 2.0);
    assert_eq!(to_binary_forecast_report(bounded).brier, 0.0);

    let mut nan = create_binary_forecast_stats();
    add_binary_forecast_sample(&mut nan, true, f64::NAN);
    assert!(to_binary_forecast_report(nan).brier.is_nan());
    assert_eq!(nan.predicted_positive, 0.0);

    let falsey_denominators = BinaryForecastStats {
        actual_negative: f64::NAN,
        actual_positive: f64::NAN,
        brier_total: 1.0,
        count: f64::NAN,
        false_positive: 1.0,
        predicted_positive: f64::NAN,
        true_positive: 1.0,
    };
    assert_eq!(
        to_binary_forecast_report(falsey_denominators),
        BinaryForecastReport::default()
    );
}

/// match serving-coherence boundaries
#[test]
fn detects_serving_coherence_violations() {
    assert!(has_forecast_coherence_violation(0.0, 120.0, 0.49));
    assert!(has_forecast_coherence_violation(12.0, 120.0, 0.5));
    assert!(has_forecast_coherence_violation(43.0, 120.0, 0.2));
    assert!(!has_forecast_coherence_violation(0.0, 120.0, 0.5));
    assert!(!has_forecast_coherence_violation(11.0, 120.0, 0.8));
    assert!(!has_forecast_coherence_violation(43.0, 120.0, 0.19));
    assert!(has_forecast_coherence_violation(1.0, 120.0, -0.01));
    assert!(has_forecast_coherence_violation(1.0, 120.0, 1.01));
    assert!(!has_forecast_coherence_violation(1.0, 120.0, f64::NAN));
}

/// match paired gate boundaries
#[test]
fn applies_paired_regression_boundaries() {
    let baseline = baseline();
    let boundary = BacktestMetricSnapshot {
        mae: 12.0,
        p90: 25.0,
        practical_full: BinaryForecastReport {
            brier: 0.11,
            false_full_rate: 0.12,
            precision: 0.78,
            recall: 0.79,
        },
        strict_full: BinaryForecastReport {
            brier: 0.11,
            false_full_rate: 0.12,
            precision: 0.78,
            recall: 0.79,
        },
        ..baseline
    };
    assert!(
        get_backtest_comparison_failures(
            baseline,
            boundary,
            BacktestComparisonGateOptions::default()
        )
        .is_empty()
    );

    let worse = BacktestMetricSnapshot {
        coherence_violation_rate: 0.01,
        high_miss_rate: 0.11,
        low_miss_rate: 0.11,
        mae: 12.01,
        p90: 25.01,
        practical_full: report(0.121),
        strict_full: report(0.121),
    };
    let failures = get_backtest_comparison_failures(
        baseline,
        worse,
        BacktestComparisonGateOptions {
            require_no_worse_miss_rates: true,
        },
    );
    assert_eq!(failures.len(), 13);
    assert!(matches!(
        failures[0],
        BacktestComparisonFailure::MaeDelta { .. }
    ));
    assert!(matches!(
        failures[1],
        BacktestComparisonFailure::P90Delta { .. }
    ));
    assert!(matches!(
        failures[10],
        BacktestComparisonFailure::CoherenceViolation { .. }
    ));
    assert_eq!(failures[11], BacktestComparisonFailure::LowMissRateWorse);
    assert_eq!(failures[12], BacktestComparisonFailure::HighMissRateWorse);
    // retain exact canonical diagnostics including binary64 subtraction spelling
    assert_eq!(
        get_backtest_comparison_failure_messages(
            baseline,
            worse,
            BacktestComparisonGateOptions {
                require_no_worse_miss_rates: true
            },
        )
        .unwrap(),
        [
            "mae delta 2.01 > 2",
            "p90 delta 5.010000000000002 > 5",
            "strict brier delta > 0.01",
            "strict recall delta < -0.01",
            "strict precision delta < -0.02",
            "strict false-full delta > 0.02",
            "practical brier delta > 0.01",
            "practical recall delta < -0.01",
            "practical precision delta < -0.02",
            "practical false-full delta > 0.02",
            "candidate coherence violation rate 0.01 != 0",
            "candidate low miss rate is worse",
            "candidate high miss rate is worse",
        ]
    );
}

/// preserve javascript nan comparisons
#[test]
fn preserves_javascript_nan_gate_comparisons() {
    let baseline = baseline();
    let candidate = BacktestMetricSnapshot {
        coherence_violation_rate: f64::NAN,
        high_miss_rate: f64::NAN,
        low_miss_rate: f64::NAN,
        mae: f64::NAN,
        p90: f64::NAN,
        practical_full: report(f64::NAN),
        strict_full: report(f64::NAN),
    };
    let failures = get_backtest_comparison_failures(
        baseline,
        candidate,
        BacktestComparisonGateOptions {
            require_no_worse_miss_rates: true,
        },
    );
    assert_eq!(failures.len(), 1);
    assert!(matches!(
        failures[0],
        BacktestComparisonFailure::CoherenceViolation { rate } if rate.is_nan()
    ));
    assert_eq!(
        failures[0].message().unwrap(),
        "candidate coherence violation rate NaN != 0"
    );
}
