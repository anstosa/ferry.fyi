use super::*;
use crate::jobs::forecast_demand_shock_signal::ForecastDemandShockSignal;

const TYPESCRIPT_BACKTEST_SCRIPT: &str =
    include_str!("../../../server/scripts/backtestForecasts.ts");

/// build one demand signal with only report-consumed fields varied
fn signal(
    base_occupied_share: Option<f64>,
    occupied_share_delta: f64,
) -> ForecastDemandShockSignal {
    ForecastDemandShockSignal {
        base_occupied_share,
        effective_sample_size: 1.0,
        occupied_share_delta,
        observed_occupied_share: 0.5,
        raw_residual: occupied_share_delta,
        reference_occupied_share: 0.5,
        sample_size: 1,
        target_occupied_share: Some(0.5),
    }
}

/// build one ordinary report sample for ordering and merge tests
fn ordinary_sample(route_class: ForecastRouteClass) -> BacktestReportSample<'static> {
    BacktestReportSample {
        actual_available: 60.0,
        adjustment: None,
        forecast_available: 60.0,
        full_probability: 0.1,
        full_risk: ForecastFullRisk::Low,
        route_class,
        total_capacity: 100.0,
    }
}

/// add a fixed number of valid samples to one accumulator
fn add_count(stats: &mut RouteStats, count: usize, route_class: ForecastRouteClass) {
    // retain deterministic insertion order while growing the count
    for _ in 0..count {
        add_sample(stats, ordinary_sample(route_class)).expect("ordinary sample");
    }
}

/// pin this port to the exact inert source reporting helpers
#[test]
fn source_fixture_contains_the_reporting_contract() {
    assert!(TYPESCRIPT_BACKTEST_SCRIPT.contains("const createRouteStats = (): RouteStats"));
    assert!(TYPESCRIPT_BACKTEST_SCRIPT.contains("const addSample = ("));
    assert!(
        TYPESCRIPT_BACKTEST_SCRIPT.contains("const index = Math.floor(sortedErrors.length * 0.9)")
    );
    assert!(TYPESCRIPT_BACKTEST_SCRIPT.contains("if (count > selectedCount)"));
    assert!(TYPESCRIPT_BACKTEST_SCRIPT.contains("const createBacktestReportSet = ("));
    assert!(TYPESCRIPT_BACKTEST_SCRIPT.contains("const toMetricSnapshot = ("));
}

/// verify empty reports retain every source fallback
#[test]
fn empty_route_report_uses_canonical_defaults() {
    let report = to_route_report(
        "5-14",
        &create_route_stats(),
        2025,
        ForecastCalibrationDaypart::All,
    )
    .expect("empty report");

    assert_eq!(report.count, 0.0);
    assert_eq!(report.full_bias, 1.0);
    assert_eq!(report.mae, 0.0);
    assert_eq!(report.p90, 0.0);
    assert_eq!(report.mean_base_occupied_share, 0.0);
    assert_eq!(report.route_class, ForecastRouteClass::Standard);
    assert_eq!(report.practical_full, BinaryForecastReport::default());
    assert_eq!(report.strict_full, BinaryForecastReport::default());
}

/// verify counters, thresholds, risks and binary owners on exact samples
#[test]
fn sample_accumulation_matches_direct_script_metrics() {
    let first_adjustment = ForecastDemandShockAdjustment {
        occupied_share_delta: 0.1,
        recent_regime: Some(signal(Some(0.6), 0.12)),
        same_day: Some(signal(None, 0.14)),
    };
    let second_adjustment = ForecastDemandShockAdjustment {
        occupied_share_delta: -0.02,
        recent_regime: Some(signal(None, -0.009)),
        same_day: None,
    };
    let mut stats = create_route_stats();
    add_sample(
        &mut stats,
        BacktestReportSample {
            actual_available: 0.0,
            adjustment: Some(&first_adjustment),
            forecast_available: 30.0,
            full_probability: 0.8,
            full_risk: ForecastFullRisk::High,
            route_class: ForecastRouteClass::Standard,
            total_capacity: 100.0,
        },
    )
    .expect("first sample");
    add_sample(
        &mut stats,
        BacktestReportSample {
            actual_available: 60.0,
            adjustment: Some(&second_adjustment),
            forecast_available: 0.0,
            full_probability: 0.1,
            full_risk: ForecastFullRisk::Unlikely,
            route_class: ForecastRouteClass::Reservation,
            total_capacity: 100.0,
        },
    )
    .expect("second sample");
    let report = to_route_report("5-14", &stats, 2025, ForecastCalibrationDaypart::Morning)
        .expect("sample report");

    assert_eq!(report.actual_full, 1.0);
    assert_eq!(report.forecast_full, 1.0);
    assert_eq!(report.capped_signals, 1.0);
    assert_eq!(report.coherence_violation_rate, 1.0);
    assert_eq!(report.low_misses, 1.0);
    assert_eq!(report.low_miss_rate, 0.5);
    assert_eq!(report.high_misses, 0.0);
    assert_eq!(report.full_bias, 1.28);
    assert_eq!(report.mae, 45.0);
    assert_eq!(report.p90, 60.0);
    assert_eq!(report.mean_base_occupied_share, 0.6);
    assert_eq!(report.positive_signals, 1.0);
    assert_eq!(report.negative_signals, 1.0);
    assert_eq!(report.signal_targets, 2.0);
    assert_eq!(report.regime_applied, 1.0);
    assert_eq!(report.same_day_applied, 1.0);
    assert_eq!(report.high_full, 1.0);
    assert_eq!(report.unlikely_full, 1.0);
    assert_eq!(report.route_class, ForecastRouteClass::Standard);
    assert!((report.strict_full.brier - 0.025).abs() < 1e-15);
    assert_eq!(report.strict_full.precision, 1.0);
    assert_eq!(report.strict_full.recall, 1.0);
    assert_eq!(report.practical_full, report.strict_full);
}

/// verify exact source percentile index and explicit invalid holds
#[test]
fn p90_uses_floor_nine_tenths_index() {
    assert_eq!(get_p90(&[]), Ok(0.0));
    assert_eq!(
        get_p90(&[9.0, 0.0, 5.0, 4.0, 8.0, 1.0, 7.0, 2.0, 6.0, 3.0]),
        Ok(9.0)
    );
    assert_eq!(
        get_p90(&[10.0, 0.0, 9.0, 1.0, 8.0, 2.0, 7.0, 3.0, 6.0, 4.0, 5.0]),
        Ok(9.0)
    );
    assert_eq!(
        get_p90(&[1.0, f64::NAN]),
        Err(ForecastBacktestReportError::NonFiniteP90Error { error_index: 1 })
    );
}

/// verify nonfinite errors cannot leave partially updated stats
#[test]
fn nonfinite_capacity_difference_is_held_before_mutation() {
    let mut stats = create_route_stats();
    let result = add_sample(
        &mut stats,
        BacktestReportSample {
            forecast_available: f64::INFINITY,
            ..ordinary_sample(ForecastRouteClass::Standard)
        },
    );

    assert_eq!(
        result,
        Err(ForecastBacktestReportError::NonFiniteAbsoluteError)
    );
    assert_eq!(stats, create_route_stats());
}

/// verify merge order controls dominant-class ties exactly like object entries
#[test]
fn merge_preserves_first_seen_dominant_route_class_ties() {
    let mut target = create_route_stats();
    add_count(&mut target, 2, ForecastRouteClass::Reservation);
    let mut source = create_route_stats();
    add_count(&mut source, 2, ForecastRouteClass::HighVariance);

    merge_route_stats(&mut target, &source);

    assert_eq!(target.count(), 4.0);
    assert_eq!(
        get_dominant_route_class(&target),
        ForecastRouteClass::Reservation
    );
    assert_eq!(target.strict_full.count, 4.0);
    assert_eq!(target.p90_errors.len(), 4);
}

/// verify route and daypart reports use stable descending count order
#[test]
fn report_set_merges_overall_and_stably_sorts_equal_counts() {
    let mut a = create_route_stats();
    add_count(&mut a, 1, ForecastRouteClass::Standard);
    let mut b = create_route_stats();
    add_count(&mut b, 2, ForecastRouteClass::Reservation);
    let mut c = create_route_stats();
    add_count(&mut c, 2, ForecastRouteClass::HighVariance);
    c.record_skipped();
    let routes = [
        BacktestRouteStatsEntry {
            key: "a",
            stats: &a,
        },
        BacktestRouteStatsEntry {
            key: "b",
            stats: &b,
        },
        BacktestRouteStatsEntry {
            key: "c",
            stats: &c,
        },
    ];
    let dayparts = [
        BacktestRouteStatsEntry {
            key: "a::morning",
            stats: &a,
        },
        BacktestRouteStatsEntry {
            key: "b::evening",
            stats: &b,
        },
        BacktestRouteStatsEntry {
            key: "c::midday",
            stats: &c,
        },
    ];

    let report = create_backtest_report_set(&routes, &dayparts, 2025).expect("report set");

    // retain source entry order between the two equal largest routes
    assert_eq!(
        report
            .routes
            .iter()
            .map(|route| route.pair.as_str())
            .collect::<Vec<_>>(),
        vec!["b", "c", "a"]
    );
    // retain source entry order between equal daypart counts too
    assert_eq!(
        report
            .dayparts
            .iter()
            .map(|route| route.pair.as_str())
            .collect::<Vec<_>>(),
        vec!["b", "c", "a"]
    );
    assert_eq!(
        report.dayparts[0].daypart,
        ForecastCalibrationDaypart::Evening
    );
    assert_eq!(
        report.dayparts[1].daypart,
        ForecastCalibrationDaypart::Midday
    );
    assert_eq!(report.overall.count, 5.0);
    assert_eq!(report.overall.skipped, 1.0);
    assert_eq!(report.overall.route_class, ForecastRouteClass::Reservation);
}

/// verify invalid runtime daypart keys fail closed with their source index
#[test]
fn invalid_daypart_key_is_held() {
    let stats = create_route_stats();
    let invalid = [BacktestRouteStatsEntry {
        key: "5-14::dawn",
        stats: &stats,
    }];

    assert_eq!(
        create_backtest_report_set(&[], &invalid, 2025),
        Err(ForecastBacktestReportError::InvalidDaypartKey { entry_index: 0 })
    );
}

/// verify comparison snapshots borrow only canonical gate fields
#[test]
fn metric_snapshot_projects_route_report_fields() {
    let report = to_route_report(
        "5-14",
        &create_route_stats(),
        2025,
        ForecastCalibrationDaypart::All,
    )
    .expect("route report");

    assert_eq!(
        to_metric_snapshot(&report),
        BacktestMetricSnapshot {
            coherence_violation_rate: report.coherence_violation_rate,
            high_miss_rate: report.high_miss_rate,
            low_miss_rate: report.low_miss_rate,
            mae: report.mae,
            p90: report.p90,
            practical_full: report.practical_full,
            strict_full: report.strict_full,
        }
    );
}
