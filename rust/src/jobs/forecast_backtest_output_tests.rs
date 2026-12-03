//! Verify direct-backtest output against an inert canonical TypeScript oracle.

use super::*;
use crate::{
    contract::ForecastRouteClass, jobs::forecast_schedule_read_prepare::ForecastCalibrationDaypart,
};

const TYPESCRIPT_BACKTEST_SCRIPT: &str =
    include_str!("../../../server/scripts/backtestForecasts.ts");
const EXPECTED_PAIRED_JSON: &str = r###"{
  "adjustmentMode": "paired-demand-shock",
  "comparison": {
    "baseline": {
      "dayparts": [],
      "overall": {
        "actualFull": 1,
        "cappedSignals": 2,
        "coherenceViolationRate": 0.125,
        "count": 8,
        "daypart": "all",
        "forecastFull": 3,
        "fullBias": 1.2,
        "highMisses": 4,
        "highMissRate": 0.5,
        "highFull": 5,
        "likelyFull": 6,
        "lowMisses": 7,
        "lowMissRate": 0.875,
        "mae": 9.5,
        "meanBaseOccupiedShare": 0.625,
        "unlikelyFull": 10,
        "p90": 11.5,
        "pair": "5-14",
        "practicalFull": {
          "brier": 0.1,
          "falseFullRate": 0.2,
          "precision": 0.3,
          "recall": 0.4
        },
        "positiveSignals": 12,
        "regimeApplied": 13,
        "routeClass": "reservation",
        "negativeSignals": 14,
        "skipped": 15,
        "sameDayApplied": 16,
        "signalTargets": 17,
        "strictFull": {
          "brier": 0.5,
          "falseFullRate": 0.6,
          "precision": 0.7,
          "recall": 0.8
        },
        "year": 2026
      },
      "routes": []
    },
    "candidate": {
      "dayparts": [],
      "overall": {
        "actualFull": 1,
        "cappedSignals": 2,
        "coherenceViolationRate": 0.125,
        "count": 18,
        "daypart": "all",
        "forecastFull": 3,
        "fullBias": 1.2,
        "highMisses": 4,
        "highMissRate": 0.5,
        "highFull": 5,
        "likelyFull": 6,
        "lowMisses": 7,
        "lowMissRate": 0.875,
        "mae": 9.5,
        "meanBaseOccupiedShare": 0.625,
        "unlikelyFull": 10,
        "p90": 11.5,
        "pair": "5-14",
        "practicalFull": {
          "brier": 0.1,
          "falseFullRate": 0.2,
          "precision": 0.3,
          "recall": 0.4
        },
        "positiveSignals": 12,
        "regimeApplied": 13,
        "routeClass": "reservation",
        "negativeSignals": 14,
        "skipped": 15,
        "sameDayApplied": 16,
        "signalTargets": 17,
        "strictFull": {
          "brier": 0.5,
          "falseFullRate": 0.6,
          "precision": 0.7,
          "recall": 0.8
        },
        "year": 2026
      },
      "routes": []
    },
    "failures": [
      "bad \"quote\"",
      "line\nbreak"
    ],
    "invariants": {
      "asOfMatch": true,
      "baseComparableDigest": "ab\"cd",
      "baseComparableDigestMatch": false,
      "targetCapacityMatch": true,
      "targetCountMatch": false
    }
  },
  "dayparts": [],
  "from": "2026-08-17",
  "overall": {
    "actualFull": 1,
    "cappedSignals": 2,
    "coherenceViolationRate": 0.125,
    "count": 8,
    "daypart": "all",
    "forecastFull": 3,
    "fullBias": 1.2,
    "highMisses": 4,
    "highMissRate": 0.5,
    "highFull": 5,
    "likelyFull": 6,
    "lowMisses": 7,
    "lowMissRate": 0.875,
    "mae": 9.5,
    "meanBaseOccupiedShare": 0.625,
    "unlikelyFull": 10,
    "p90": 11.5,
    "pair": "5-14",
    "practicalFull": {
      "brier": 0.1,
      "falseFullRate": 0.2,
      "precision": 0.3,
      "recall": 0.4
    },
    "positiveSignals": 12,
    "regimeApplied": 13,
    "routeClass": "reservation",
    "negativeSignals": 14,
    "skipped": 15,
    "sameDayApplied": 16,
    "signalTargets": 17,
    "strictFull": {
      "brier": 0.5,
      "falseFullRate": 0.6,
      "precision": 0.7,
      "recall": 0.8
    },
    "year": 2026
  },
  "routes": [],
  "to": "2026-08-31"
}
"###;
const EXPECTED_PAIRED_TEXT: &str = r###"Forecast backtest 2026-08-17 through 2026-08-31
pair,daypart,count,mae,p90,actualFull,forecastFull,unlikelyFull,likelyFull,highFull,lowMisses,highMisses,lowMissRate,highMissRate,fullBias,routeClass,skipped
baseline,count=8,mae=9.5,p90=11.5,strictBrier=0.5,strictRecall=0.8,strictPrecision=0.7,strictFalseFullRate=0.6,practicalBrier=0.1,practicalRecall=0.4,practicalPrecision=0.3,practicalFalseFullRate=0.2,coherenceViolationRate=0.125,lowMissRate=0.875,highMissRate=0.5,skipped=15
candidate,count=18,mae=9.5,p90=11.5,strictBrier=0.5,strictRecall=0.8,strictPrecision=0.7,strictFalseFullRate=0.6,practicalBrier=0.1,practicalRecall=0.4,practicalPrecision=0.3,practicalFalseFullRate=0.2,coherenceViolationRate=0.125,lowMissRate=0.875,highMissRate=0.5,signalTargets=17,positiveSignals=12,negativeSignals=14,cappedSignals=2
paired,invariants={"asOfMatch":true,"baseComparableDigest":"ab\"cd","baseComparableDigestMatch":false,"targetCapacityMatch":true,"targetCountMatch":false},failures=["bad \"quote\"","line\nbreak"]
"###;

/// build one report with unique values for every output family
fn report(candidate: bool) -> RouteReport {
    RouteReport {
        actual_full: 1.0,
        capped_signals: 2.0,
        coherence_violation_rate: 0.125,
        count: if candidate { 18.0 } else { 8.0 },
        daypart: ForecastCalibrationDaypart::All,
        forecast_full: 3.0,
        full_bias: 1.2,
        high_misses: 4.0,
        high_miss_rate: 0.5,
        high_full: 5.0,
        likely_full: 6.0,
        low_misses: 7.0,
        low_miss_rate: 0.875,
        mae: 9.5,
        mean_base_occupied_share: 0.625,
        unlikely_full: 10.0,
        p90: 11.5,
        pair: "5-14".into(),
        practical_full: BinaryForecastReport {
            brier: 0.1,
            false_full_rate: 0.2,
            precision: 0.3,
            recall: 0.4,
        },
        positive_signals: 12.0,
        regime_applied: 13.0,
        route_class: ForecastRouteClass::Reservation,
        negative_signals: 14.0,
        skipped: 15.0,
        same_day_applied: 16.0,
        signal_targets: 17.0,
        strict_full: BinaryForecastReport {
            brier: 0.5,
            false_full_rate: 0.6,
            precision: 0.7,
            recall: 0.8,
        },
        year: 2026,
    }
}

/// build one report set without unrelated route rows
fn report_set(candidate: bool) -> BacktestReportSet {
    BacktestReportSet {
        dayparts: Vec::new(),
        overall: report(candidate),
        routes: Vec::new(),
    }
}

/// build paired output with escaping and mixed invariant values
fn paired() -> BacktestSweepResult {
    BacktestSweepResult::Paired(Box::new(BacktestComparison {
        baseline: report_set(false),
        candidate: report_set(true),
        failures: vec!["bad \"quote\"".into(), "line\nbreak".into()],
        invariants: BacktestComparisonInvariants {
            as_of_match: true,
            base_comparable_digest: "ab\"cd".into(),
            base_comparable_digest_match: false,
            target_capacity_match: true,
            target_count_match: false,
        },
    }))
}

/// pin the serializer to the exact canonical source constructs
#[test]
fn source_contains_output_contract() {
    assert!(TYPESCRIPT_BACKTEST_SCRIPT.contains("JSON.stringify(summary, null, 2)"));
    assert!(
        TYPESCRIPT_BACKTEST_SCRIPT
            .contains("const printSummary = (summary: BacktestSummary): void")
    );
    assert!(TYPESCRIPT_BACKTEST_SCRIPT.contains("adjustmentMode: options.compareDemandShock"));
    assert!(TYPESCRIPT_BACKTEST_SCRIPT.contains(
        "paired,invariants=${JSON.stringify(invariants)},failures=${JSON.stringify(failures)}"
    ));
}

/// match pretty json and line output captured from the inert TypeScript oracle
#[test]
fn paired_output_matches_typescript_oracle_bytes() {
    let result = paired();
    assert_eq!(
        render_backtest_summary(&result, "2026-08-17", "2026-08-31", true).expect("paired json"),
        EXPECTED_PAIRED_JSON.as_bytes()
    );
    assert_eq!(
        render_backtest_summary(&result, "2026-08-17", "2026-08-31", false).expect("paired text"),
        EXPECTED_PAIRED_TEXT.as_bytes()
    );
}

/// omit undefined comparison and preserve JSON.stringify nonfinite conversion
#[test]
fn baseline_json_omits_comparison_and_nulls_nonfinite_numbers() {
    let mut reports = report_set(false);
    reports.overall.mae = f64::NAN;
    let result = BacktestSweepResult::Baseline(Box::new(reports));
    let json = String::from_utf8(
        render_backtest_summary(&result, "2026-01-01", "2026-12-31", true).expect("baseline json"),
    )
    .expect("json utf-8");
    assert!(!json.contains("\"comparison\""));
    assert!(json.contains("\"adjustmentMode\": \"historical-calendar-baseline\""));
    assert!(json.contains("\"mae\": null"));
    assert!(json.ends_with("}\n"));
    let text = String::from_utf8(
        render_backtest_summary(&result, "2026-01-01", "2026-12-31", false).expect("baseline text"),
    )
    .expect("text utf-8");
    assert!(text.contains("baseline,count=8,mae=NaN,p90=11.5"));
    assert!(text.ends_with('\n'));
}
