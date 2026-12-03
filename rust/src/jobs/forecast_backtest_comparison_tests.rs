use super::*;
use crate::jobs::forecast_backtest_report::{create_route_stats, to_route_report};

const SOURCE: &str = include_str!("../../../server/lib/forecastRegressionThresholds.ts");

/// create one zeroed source-equivalent report for gate tests
fn report() -> RouteReport {
    to_route_report(
        "overall",
        &create_route_stats(),
        2026,
        crate::jobs::forecast_schedule_read_prepare::ForecastCalibrationDaypart::All,
    )
    .unwrap()
}

/// construct one complete matching invocation digest fixture
fn digests() -> BacktestInvocationDigests {
    BacktestInvocationDigests {
        comparable: [0x1a; 32],
        as_of: [0x2b; 32],
        capacity: [0x3c; 32],
    }
}

/// preserve exact inclusive directional date matching
fn clinton() -> BacktestComparisonSlice<'static> {
    BacktestComparisonSlice {
        pair: Some("5-14"),
        from_iso_date: "2026-08-17",
        to_inclusive_iso_date: "2026-08-31",
    }
}

/// preserve the standalone absolute threshold policy and its exact diagnostic order
#[test]
fn absolute_thresholds_preserve_canonical_boundary_and_messages() {
    assert!(SOURCE.contains("mae: 45"));
    assert!(SOURCE.contains("p90: 110"));
    assert!(SOURCE.contains("lowMissRate: 0.45"));
    assert!(SOURCE.contains("highMissRate: 0.35"));
    let mut report = report();
    report.mae = 45.0;
    report.p90 = 110.0;
    report.low_miss_rate = 0.45;
    report.high_miss_rate = 0.35;
    assert!(
        forecast_regression_threshold_failures(&report)
            .unwrap()
            .is_empty()
    );
    report.mae = 45.1;
    report.p90 = 110.5;
    report.low_miss_rate = 0.46;
    report.high_miss_rate = 0.36;
    assert_eq!(
        forecast_regression_threshold_failures(&report).unwrap(),
        [
            "mae 45.1 > 45",
            "p90 110.5 > 110",
            "lowMissRate 0.46 > 0.45",
            "highMissRate 0.36 > 0.35"
        ]
    );
}

/// report every mismatched invocation stream separately in source order
#[test]
fn paired_invariants_preserve_all_actual_stream_mismatches() {
    let baseline = report();
    let mut candidate = report();
    candidate.count = 1.0;
    let invariants = backtest_comparison_invariants(
        digests(),
        BacktestInvocationDigests {
            comparable: [0; 32],
            as_of: [0; 32],
            capacity: [0; 32],
        },
        &baseline,
        &candidate,
    );
    assert_eq!(invariants.base_comparable_digest, "1a".repeat(32));
    assert_eq!(
        get_paired_failures(
            BacktestComparisonSlice {
                pair: None,
                ..clinton()
            },
            &baseline,
            &candidate,
            &invariants
        )
        .unwrap(),
        [
            "asOfMatch is not true",
            "baseComparableDigestMatch is not true",
            "targetCapacityMatch is not true",
            "targetCountMatch is not true"
        ]
    );
    let baseline_set = BacktestReportSet {
        dayparts: Vec::new(),
        overall: baseline,
        routes: Vec::new(),
    };
    let candidate_set = BacktestReportSet {
        dayparts: Vec::new(),
        overall: candidate,
        routes: Vec::new(),
    };
    let comparison = build_backtest_comparison(
        BacktestComparisonSlice {
            pair: None,
            ..clinton()
        },
        baseline_set,
        candidate_set,
        digests(),
        BacktestInvocationDigests {
            comparable: [0; 32],
            as_of: [0; 32],
            capacity: [0; 32],
        },
    )
    .unwrap();
    assert_eq!(comparison.invariants, invariants);
    assert_eq!(comparison.failures.len(), 4);
    assert_eq!(comparison.candidate.overall.count, 1.0);
}

/// directional gates are activated by the exact source slice only
#[test]
fn clinton_gate_requires_signal_and_no_worse_recall() {
    let mut baseline = report();
    let mut candidate = report();
    baseline.strict_full.recall = 0.8;
    baseline.practical_full.recall = 0.8;
    candidate.strict_full.recall = 0.795;
    candidate.practical_full.recall = 0.795;
    let invariants = backtest_comparison_invariants(digests(), digests(), &baseline, &candidate);
    assert_eq!(
        get_paired_failures(clinton(), &baseline, &candidate, &invariants).unwrap(),
        [
            "Clinton slice did not activate a demand signal",
            "Clinton strict recall is worse",
            "Clinton practical recall is worse"
        ]
    );
    assert!(
        get_paired_failures(
            BacktestComparisonSlice {
                to_inclusive_iso_date: "2026-09-01",
                ..clinton()
            },
            &baseline,
            &candidate,
            &invariants
        )
        .unwrap()
        .is_empty()
    );
    candidate.strict_full.recall = baseline.strict_full.recall;
    candidate.practical_full.recall = baseline.practical_full.recall + 0.01;
    candidate.signal_targets = 5.0;
    assert_eq!(
        get_paired_failures(clinton(), &baseline, &candidate, &invariants).unwrap(),
        ["Clinton practical recall improvement is below 0.02"]
    );
    candidate.practical_full.recall = baseline.practical_full.recall + 0.02;
    assert!(
        get_paired_failures(clinton(), &baseline, &candidate, &invariants)
            .unwrap()
            .is_empty()
    );
}
