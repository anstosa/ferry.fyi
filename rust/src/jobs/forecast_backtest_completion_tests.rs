use super::*;
use crate::jobs::{
    forecast_backtest_comparison::{BacktestComparison, BacktestComparisonInvariants},
    forecast_backtest_report::{create_route_stats, to_route_report},
};
use std::{
    future::ready,
    task::{Context, Poll, Waker},
};

/// settle inert immediately ready fixture futures without an executor
fn settle<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("inert fixture must settle immediately"),
    }
}

/// use the actual report owner to seed a source-equivalent report
fn report(pair: &str, daypart: ForecastCalibrationDaypart, count: f64) -> RouteReport {
    let mut report = to_route_report(pair, &create_route_stats(), 2026, daypart).unwrap();
    report.count = count;
    report.full_bias = 0.2;
    report.high_miss_rate = 0.3;
    report.low_miss_rate = 0.4;
    report.mae = 15.0;
    report.p90 = 16.0;
    report.route_class = ForecastRouteClass::HighVariance;
    report
}

/// construct an actual paired report result with distinct candidate routes
fn paired() -> BacktestSweepResult {
    let baseline = BacktestReportSet {
        routes: vec![
            report("5-14-extra", ForecastCalibrationDaypart::All, 4.0),
            report("malformed", ForecastCalibrationDaypart::All, 2.0),
            report("-14", ForecastCalibrationDaypart::All, 2.0),
            report("5-16", ForecastCalibrationDaypart::All, 0.0),
            report("6-7", ForecastCalibrationDaypart::All, 3.0),
        ],
        dayparts: vec![report("5-14", ForecastCalibrationDaypart::Morning, 2.0)],
        overall: report("overall", ForecastCalibrationDaypart::All, 7.0),
    };
    let candidate = BacktestReportSet {
        routes: vec![report("99-98", ForecastCalibrationDaypart::All, 5.0)],
        dayparts: vec![],
        overall: report("overall", ForecastCalibrationDaypart::All, 7.0),
    };
    BacktestSweepResult::Paired(Box::new(BacktestComparison {
        baseline,
        candidate,
        failures: vec!["asOfMatch is not true".to_owned()],
        invariants: BacktestComparisonInvariants {
            as_of_match: false,
            base_comparable_digest: "0".repeat(64),
            base_comparable_digest_match: true,
            target_capacity_match: true,
            target_count_match: true,
        },
    }))
}

/// record each inert database-shaped operation and its projected payload
#[derive(Default)]
struct Persistence {
    trace: Vec<String>,
    failure: Option<&'static str>,
}

impl Persistence {
    /// preserve the exact source lookup predicate
    fn key(key: BacktestCalibrationKey<'_>) -> String {
        format!(
            "{}:{}:{}:{}",
            key.departure_id,
            key.arrival_id,
            key.daypart.as_str(),
            key.year
        )
    }

    /// preserve the complete payload without retaining borrowed report data
    fn payload(payload: BacktestCalibrationPayload<'_>) -> String {
        assert_eq!(payload.full_bias, 0.2);
        assert_eq!(payload.high_miss_rate, 0.3);
        assert_eq!(payload.low_miss_rate, 0.4);
        assert_eq!(payload.mae, 15.0);
        assert_eq!(payload.p90, 16.0);
        assert_eq!(payload.route_class, ForecastRouteClass::HighVariance);
        format!(
            "{}:{}:{}",
            Self::key(payload.key),
            payload.calculated_at,
            payload.sample_size
        )
    }
}

impl BacktestCalibrationPersistence for Persistence {
    type Model = u8;
    type Error = &'static str;

    /// return an existing row for the first baseline direction only
    fn find_one<'a>(
        &'a mut self,
        key: BacktestCalibrationKey<'a>,
    ) -> impl Future<Output = Result<Option<u8>, Self::Error>> + 'a {
        self.trace.push(format!("find:{}", Self::key(key)));
        // preserve a lookup refusal before any write
        if self.failure == Some("find") {
            return ready(Err("find"));
        }
        ready(Ok((key.departure_id == "5"
            && key.daypart == ForecastCalibrationDaypart::All)
            .then_some(42)))
    }

    /// record the retained row identity and allow an inert write refusal
    fn update<'a>(
        &'a mut self,
        model: u8,
        payload: BacktestCalibrationPayload<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'a {
        self.trace
            .push(format!("update:{model}:{}", Self::payload(payload)));
        ready(if self.failure == Some("update") {
            Err("update")
        } else {
            Ok(())
        })
    }

    /// record an insertion only for a preceding absent row
    fn create<'a>(
        &'a mut self,
        payload: BacktestCalibrationPayload<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'a {
        self.trace
            .push(format!("create:{}", Self::payload(payload)));
        ready(if self.failure == Some("create") {
            Err("create")
        } else {
            Ok(())
        })
    }
}

/// preserve source split semantics, baseline-only selection and serial update/create order
#[test]
fn calibration_persists_baseline_route_then_dayparts_only() {
    let result = paired();
    let mut port = Persistence::default();
    assert_eq!(
        settle(persist_backtest_calibration(&result, 123_999, &mut port)),
        Ok(())
    );
    assert_eq!(
        port.trace,
        [
            "find:5:14:all:2026",
            "update:42:5:14:all:2026:123:4",
            "find:6:7:all:2026",
            "create:6:7:all:2026:123:3",
            "find:5:14:morning:2026",
            "create:5:14:morning:2026:123:2",
        ]
    );
}

/// preserve each error boundary and stop without performing later writes
#[test]
fn calibration_failure_stops_at_exact_original_position() {
    let result = paired();
    // exercise the first row lookup, its update and the later absent-row creation
    for (failure, error, steps) in [
        (
            "find",
            BacktestCalibrationError::Lookup {
                position: 0,
                source: "find",
            },
            1,
        ),
        (
            "update",
            BacktestCalibrationError::Update {
                position: 0,
                source: "update",
            },
            2,
        ),
        (
            "create",
            BacktestCalibrationError::Create {
                position: 4,
                source: "create",
            },
            4,
        ),
    ] {
        let mut port = Persistence {
            failure: Some(failure),
            ..Persistence::default()
        };
        assert_eq!(
            settle(persist_backtest_calibration(&result, -1, &mut port)),
            Err(error)
        );
        assert_eq!(port.trace.len(), steps);
        // the exact negative fractional epoch follows Math.floor semantics
        if steps > 1 {
            assert!(port.trace[1].ends_with(":-1:4"));
        }
    }
}

/// assert baseline absolute thresholds before candidate and paired comparison failures
#[test]
fn assertions_fail_in_source_order() {
    let mut result = paired();
    assert_eq!(
        assert_backtest_result(&result),
        Err(BacktestAssertionError::Paired(
            "Forecast demand-shock comparison failed: asOfMatch is not true".to_owned()
        ))
    );
    let BacktestSweepResult::Paired(comparison) = &mut result else {
        unreachable!()
    };
    comparison.candidate.overall.mae = 46.0;
    assert_eq!(
        assert_backtest_result(&result),
        Err(BacktestAssertionError::Threshold(
            "Forecast regression thresholds failed: mae 46 > 45".to_owned()
        ))
    );
    let BacktestSweepResult::Paired(comparison) = &mut result else {
        unreachable!()
    };
    comparison.baseline.overall.p90 = 111.0;
    assert_eq!(
        assert_backtest_result(&result),
        Err(BacktestAssertionError::Threshold(
            "Forecast regression thresholds failed: p90 111 > 110".to_owned()
        ))
    );
}

impl BacktestCompletionEffects for Persistence {
    /// observe clock access only for the requested persistence branch
    fn now_millis(&mut self) -> Result<i64, Self::Error> {
        self.trace.push("clock".to_owned());
        // preserve a clock refusal before opening any persistence operation
        if self.failure == Some("clock") {
            return Err("clock");
        }
        Ok(123_999)
    }

    /// retain an exact output boundary in the inert trace
    fn emit_summary(&mut self, bytes: &[u8]) -> Result<(), Self::Error> {
        assert!(bytes.starts_with(b"{\n  \"adjustmentMode\": \"paired-demand-shock\","));
        assert!(bytes.ends_with(b"\n"));
        self.trace.push("emit".to_owned());
        // output failure preempts assertion failure
        if self.failure == Some("emit") {
            return Err("emit");
        }
        Ok(())
    }
}

/// preserve optional persistence and assertion boundaries and full effect order
#[test]
fn completion_emits_before_assertion_and_stops_on_earlier_failures() {
    let result = paired();
    let options = BacktestCompletionOptions {
        from_iso_date: "2026-01-01",
        to_inclusive_iso_date: "2026-12-31",
        persist_calibration: true,
        json: true,
        assert_thresholds: true,
    };
    let mut effects = Persistence::default();
    assert!(matches!(
        settle(complete_backtest(&result, options, &mut effects)),
        Err(BacktestCompletionError::Assertion(
            BacktestAssertionError::Paired(_)
        ))
    ));
    assert_eq!(effects.trace.first().map(String::as_str), Some("clock"));
    assert_eq!(effects.trace.last().map(String::as_str), Some("emit"));
    assert_eq!(effects.trace.len(), 8);
    let mut effects = Persistence {
        failure: Some("update"),
        ..Persistence::default()
    };
    assert!(matches!(
        settle(complete_backtest(&result, options, &mut effects)),
        Err(BacktestCompletionError::Calibration(
            BacktestCalibrationError::Update { .. }
        ))
    ));
    assert_eq!(effects.trace.len(), 3);
    let mut effects = Persistence {
        failure: Some("emit"),
        ..Persistence::default()
    };
    let options = BacktestCompletionOptions {
        persist_calibration: false,
        ..options
    };
    assert!(matches!(
        settle(complete_backtest(&result, options, &mut effects)),
        Err(BacktestCompletionError::Output("emit"))
    ));
    assert_eq!(effects.trace, ["emit"]);
    let mut effects = Persistence::default();
    let options = BacktestCompletionOptions {
        assert_thresholds: false,
        ..options
    };
    assert!(settle(complete_backtest(&result, options, &mut effects)).is_ok());
    assert_eq!(effects.trace, ["emit"]);
}
