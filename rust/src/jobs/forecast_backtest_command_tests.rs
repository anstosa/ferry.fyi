use super::*;
use crate::jobs::{
    forecast_backtest_cli::BACKTEST_CROSSING_ATTRIBUTES,
    forecast_backtest_completion::{
        BacktestCalibrationKey, BacktestCalibrationPayload, BacktestCalibrationPersistence,
    },
    forecast_backtest_sweep::{BacktestSweepEstimateError, BacktestSweepEstimateRequest},
    forecast_historical_candidate_composition::ForecastHistoricalCandidateEstimate,
    forecast_historical_estimator_held::ForecastHistoricalAuditSink,
};
use std::{
    future::ready,
    task::{Context, Poll, Waker},
};

/// settle an inert command fixture without scheduling or a runtime
fn settle<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("inert command effects must settle immediately"),
    }
}

/// supply the canonical five read intents with distinct range identities
fn plan(calibrations: bool) -> BacktestReadPlan {
    let crossing = |departure_time_gte| BacktestCrossingRead {
        attributes: BACKTEST_CROSSING_ATTRIBUTES,
        departure_time_gte,
        departure_time_lt: 100.0,
        is_cancelled: false,
        limit: None,
        order_departure_time_ascending: true,
        pair: None,
        raw: true,
        total_capacity_gt: 0.0,
    };
    BacktestReadPlan {
        targets: crossing(10.0),
        history: crossing(1.0),
        holiday_years: vec![2024, 2025, 2026],
        demand_events: BacktestDemandEventRead {
            raw: true,
            starts_at_gte: 1.0,
            starts_at_lte: 110.0,
        },
        calibrations: calibrations.then_some(BacktestCalibrationRead {
            raw: true,
            year_lte: 2026,
        }),
    }
}

/// capture exact read launch order and one aggregate settlement
#[derive(Default)]
struct Effects {
    trace: Vec<&'static str>,
    ready_failure: bool,
    settlement_failure: bool,
    unexpected_calibration: bool,
    output: Vec<u8>,
}

impl BacktestReadEffects for Effects {
    type Error = &'static str;
    type CrossingHandle = &'static str;
    type HolidayHandle = &'static str;
    type DemandHandle = &'static str;
    type CalibrationHandle = &'static str;
    type Holidays = Vec<i32>;
    type DemandEvents = Vec<i32>;

    /// preserve readiness refusal before starting any reads
    fn database_ready(&mut self) -> impl Future<Output = Result<(), Self::Error>> {
        self.trace.push("db");
        ready(if self.ready_failure {
            Err("db")
        } else {
            Ok(())
        })
    }

    /// distinguish target and unbounded history query handles
    fn start_crossings(&mut self, request: &BacktestCrossingRead) -> Self::CrossingHandle {
        let name = if request.departure_time_gte == 10.0 {
            "targets"
        } else {
            "history"
        };
        self.trace.push(name);
        name
    }

    /// preserve the complete source holiday-year request
    fn start_holidays(&mut self, years: &[i32]) -> Self::HolidayHandle {
        assert_eq!(years, [2024, 2025, 2026]);
        self.trace.push("holidays");
        "holidays"
    }

    /// preserve the inclusive demand-event read
    fn start_demand_events(&mut self, request: &BacktestDemandEventRead) -> Self::DemandHandle {
        assert_eq!(request.starts_at_lte, 110.0);
        self.trace.push("demand");
        "demand"
    }

    /// preserve the optional calibration bound
    fn start_calibrations(&mut self, request: &BacktestCalibrationRead) -> Self::CalibrationHandle {
        assert_eq!(request.year_lte, 2026);
        self.trace.push("calibration");
        "calibration"
    }

    /// settle only after receiving all independently started handles
    fn settle_reads(
        &mut self,
        pending: BacktestPendingReads<&'static str, &'static str, &'static str, &'static str>,
    ) -> impl Future<Output = Result<BacktestLoadedData<Vec<i32>, Vec<i32>>, Self::Error>> {
        assert_eq!(
            (
                pending.targets,
                pending.history,
                pending.holidays,
                pending.demand_events
            ),
            ("targets", "history", "holidays", "demand")
        );
        assert_eq!(
            pending.calibrations,
            self.trace.contains(&"calibration").then_some("calibration")
        );
        self.trace.push("settle");
        let calibrations = if pending.calibrations.is_some() || self.unexpected_calibration {
            vec![BacktestLoadedCalibration {
                arrival_id: "14".into(),
                daypart: ForecastCalibrationDaypart::All,
                departure_id: "5".into(),
                full_bias: 0.2,
            }]
        } else {
            vec![]
        };
        ready(if self.settlement_failure {
            Err("read")
        } else {
            Ok(BacktestLoadedData {
                targets: vec![],
                history: vec![],
                holidays: vec![2024, 2025, 2026],
                demand_events: vec![1],
                calibrations,
            })
        })
    }
}

/// retain the five source reads and optional calibration without reordering
#[test]
fn loaded_read_plan_preserves_start_order_and_required_settlement() {
    // exercise both calibration branches through the exact same read owner
    for enabled in [false, true] {
        let mut effects = Effects::default();
        let loaded = settle(load_backtest_data(&plan(enabled), &mut effects)).unwrap();
        assert_eq!(loaded.calibrations.len(), usize::from(enabled));
        assert_eq!(loaded.holidays, [2024, 2025, 2026]);
        assert_eq!(loaded.demand_events, [1]);
        let mut expected = vec!["db", "targets", "history", "holidays", "demand"];
        // disabled calibration is the source's immediately resolved empty array
        if enabled {
            expected.push("calibration");
        }
        expected.push("settle");
        assert_eq!(effects.trace, expected);
    }
}

/// retain database init, read and unauthorized result refusal boundaries
#[test]
fn loaded_read_plan_rejects_before_or_after_exact_starts() {
    let mut effects = Effects {
        ready_failure: true,
        ..Effects::default()
    };
    assert!(matches!(
        settle(load_backtest_data(&plan(true), &mut effects)),
        Err(BacktestReadError::DatabaseReady("db"))
    ));
    assert_eq!(effects.trace, ["db"]);
    let mut effects = Effects {
        settlement_failure: true,
        ..Effects::default()
    };
    assert!(matches!(
        settle(load_backtest_data(&plan(true), &mut effects)),
        Err(BacktestReadError::Reads("read"))
    ));
    assert_eq!(effects.trace.last(), Some(&"settle"));
    let mut effects = Effects {
        unexpected_calibration: true,
        ..Effects::default()
    };
    assert!(matches!(
        settle(load_backtest_data(&plan(false), &mut effects)),
        Err(BacktestReadError::UnexpectedCalibrationRows)
    ));
}

impl BacktestCalibrationPersistence for Effects {
    type Model = ();
    type Error = &'static str;
    /// empty fixture has no calibration rows to write
    fn find_one<'a>(
        &'a mut self,
        _: BacktestCalibrationKey<'a>,
    ) -> impl Future<Output = Result<Option<Self::Model>, Self::Error>> + 'a {
        ready(Err("unexpected calibration read"))
    }
    /// empty fixture has no calibration model to update
    fn update<'a>(
        &'a mut self,
        _: Self::Model,
        _: BacktestCalibrationPayload<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'a {
        ready(Err("unexpected calibration update"))
    }
    /// empty fixture has no calibration payload to insert
    fn create<'a>(
        &'a mut self,
        _: BacktestCalibrationPayload<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'a {
        ready(Err("unexpected calibration create"))
    }
}

impl BacktestCompletionEffects for Effects {
    /// refuse clock access in the non-persisting command case
    fn now_millis(&mut self) -> Result<i64, Self::Error> {
        Err("unexpected clock")
    }
    /// retain the actual summary bytes produced by the source composition
    fn emit_summary(&mut self, bytes: &[u8]) -> Result<(), Self::Error> {
        self.output.extend_from_slice(bytes);
        Ok(())
    }
}

struct EmptyEstimator;
impl BacktestSweepEstimator for EmptyEstimator {
    type DirectionHistory = ();
    type Error = &'static str;
    /// an empty baseline sweep has no paired direction preparation
    fn prepare_direction_history(
        &mut self,
        _: &str,
        _: &[&BacktestCrossing],
    ) -> Result<Self::DirectionHistory, Self::Error> {
        Err("unexpected direction")
    }
    /// an empty target stream has no actual estimator calls
    fn estimate<S: ForecastHistoricalAuditSink>(
        &mut self,
        _: BacktestSweepEstimateRequest<'_, Self::DirectionHistory>,
        _: &mut S,
    ) -> Result<
        Option<ForecastHistoricalCandidateEstimate>,
        BacktestSweepEstimateError<Self::Error, S::Error>,
    > {
        Err(BacktestSweepEstimateError::Estimator("unexpected target"))
    }
}

struct EmptyHash;
impl BacktestInvocationSha256 for EmptyHash {
    type Error = &'static str;
    /// no invocation exists to hash in the empty command
    fn sha256(&mut self, _: &[u8]) -> Result<[u8; 32], Self::Error> {
        Err("unexpected hash")
    }
}
impl BacktestSha256Stream for EmptyHash {
    type Error = &'static str;
    /// no invocation exists to append to a stream
    fn update(&mut self, _: &[u8]) -> Result<(), Self::Error> {
        Err("unexpected update")
    }
    /// baseline-only mode must not finalize unused streams
    fn finish(self) -> Result<[u8; 32], Self::Error> {
        Err("unexpected digest")
    }
}

/// execute the actual empty baseline report and completion over the supplied date projection
#[test]
fn loaded_command_composes_actual_sweep_output_and_assertion() {
    let mut effects = Effects::default();
    let loaded = settle(load_backtest_data(&plan(false), &mut effects)).unwrap();
    let options = BacktestCliOptions {
        assert_thresholds: true,
        compare_demand_shock: false,
        from: (),
        json: true,
        lead_minutes: 30.0,
        limit: None,
        max_candidates: 5.0,
        pair: None,
        persist_calibration: false,
        to: (),
        use_calibration: false,
    };
    let dates = BacktestCliPacificDateRange {
        year: 2026,
        from_iso_date: "2026-01-01".into(),
        to_inclusive_iso_date: "2026-12-31".into(),
    };
    let result = settle(execute_loaded_backtest(
        BacktestLoadedCommand {
            options: &options,
            dates: &dates,
            loaded: &loaded,
        },
        &mut EmptyEstimator,
        &mut EmptyHash,
        BacktestCommandStreams {
            baseline: BacktestInvocationStreams::new(EmptyHash, EmptyHash, EmptyHash),
            candidate: BacktestInvocationStreams::new(EmptyHash, EmptyHash, EmptyHash),
        },
        &mut effects,
    ))
    .unwrap();
    assert!(matches!(result, BacktestSweepResult::Baseline(report) if report.overall.count == 0.0));
    let output = std::str::from_utf8(&effects.output).unwrap();
    assert!(output.contains("\"from\": \"2026-01-01\""));
    assert!(output.contains("\"to\": \"2026-12-31\""));
}

/// help bypasses even invalid clock, CLI values and held database initialization
#[test]
fn command_help_emits_exact_text_without_database_or_calendar_access() {
    let mut effects = Effects {
        ready_failure: true,
        ..Effects::default()
    };
    let mut calendar = ReviewedBacktestCliCalendar::new(f64::NAN);
    let result = settle(start_backtest_command(
        &["--year".into(), "bogus".into(), "--help".into()],
        &mut calendar,
        &mut effects,
    ))
    .unwrap();
    assert!(matches!(result, BacktestCommandStart::Help));
    assert!(effects.trace.is_empty());
    assert_eq!(
        effects.output,
        format!("{}\n", crate::jobs::forecast_backtest_cli::BACKTEST_HELP).as_bytes()
    );
}

#[derive(Default)]
struct Lifecycle {
    trace: Vec<&'static str>,
    report_fails: bool,
    close_fails: bool,
}

impl BacktestCommandLifecycle<&'static str> for Lifecycle {
    type ReportError = &'static str;
    type CloseError = &'static str;

    /// preserve the catch reporting before the finally close
    fn report_failure(&mut self, failure: &&'static str) -> Result<(), Self::ReportError> {
        assert_eq!(*failure, "primary");
        self.trace.push("report");
        if self.report_fails {
            Err("report")
        } else {
            Ok(())
        }
    }

    /// preserve exactly one terminal close and its independent failure
    fn close_database(&mut self) -> impl Future<Output = Result<(), Self::CloseError>> {
        self.trace.push("close");
        ready(if self.close_fails {
            Err("close")
        } else {
            Ok(())
        })
    }
}

/// every non-help command runs one finally close even after a primary or report rejection
#[test]
fn lifecycle_closes_once_and_preserves_primary_and_close_order() {
    let mut effects = Lifecycle::default();
    effects.trace.push("operation");
    let result = settle(finalize_backtest_lifecycle(&[], &mut effects, Ok(7)));
    assert_eq!(result, Ok(BacktestCommandOutcome::Success(7)));
    assert_eq!(effects.trace, ["operation", "close"]);
    // test all failure permutations and the finally override
    for (report_fails, close_fails) in [(false, false), (true, false), (false, true), (true, true)]
    {
        let mut effects = Lifecycle {
            report_fails,
            close_fails,
            ..Lifecycle::default()
        };
        effects.trace.push("operation");
        let result = settle(finalize_backtest_lifecycle(
            &[],
            &mut effects,
            Err::<(), _>("primary"),
        ));
        assert_eq!(effects.trace, ["operation", "report", "close"]);
        let expected = if close_fails {
            Err(BacktestCommandLifecycleError::Close {
                primary: Some("primary"),
                report_failure: report_fails.then_some("report"),
                source: "close",
            })
        } else if report_fails {
            Err(BacktestCommandLifecycleError::Report {
                primary: "primary",
                source: "report",
            })
        } else {
            Ok(BacktestCommandOutcome::ReportedFailure("primary"))
        };
        assert_eq!(result, expected);
    }
}

/// a help request avoids all DB close effects even after output rejection
#[test]
fn lifecycle_help_never_closes_database() {
    let mut effects = Lifecycle::default();
    effects.trace.push("operation");
    let result = settle(finalize_backtest_lifecycle(
        &["-h".into()],
        &mut effects,
        Err::<(), _>("primary"),
    ));
    assert_eq!(
        result,
        Ok(BacktestCommandOutcome::ReportedFailure("primary"))
    );
    assert_eq!(effects.trace, ["operation", "report"]);
}

/// retain actual prepared-input audit bytes while using only an inert digest fixture
#[derive(Default)]
struct RecordingHash {
    inputs: Vec<Vec<u8>>,
    streams: usize,
}

struct RecordingStream;
impl BacktestSha256Stream for RecordingStream {
    type Error = &'static str;
    /// accept canonical invocation fragments without an external crypto provider
    fn update(&mut self, _: &[u8]) -> Result<(), Self::Error> {
        Ok(())
    }
    /// baseline-only mode must not finalize comparison contexts
    fn finish(self) -> Result<[u8; 32], Self::Error> {
        Err("unexpected comparison digest")
    }
}
impl BacktestInvocationSha256 for RecordingHash {
    type Error = &'static str;
    /// capture the actual historical estimator's canonical normalized input bytes
    fn sha256(&mut self, bytes: &[u8]) -> Result<[u8; 32], Self::Error> {
        self.inputs.push(bytes.to_vec());
        Ok([1; 32])
    }
}
impl BacktestCommandHashFactory for RecordingHash {
    type Stream = RecordingStream;
    /// create each independently observed fixture stream after reads settle
    fn create_sha256_stream(&mut self) -> Result<Self::Stream, Self::Error> {
        self.streams += 1;
        Ok(RecordingStream)
    }
}

/// hold the actual source-shaped rows and terminal effects for a full command fixture
type ReviewedFailure = ReviewedBacktestFailure<ReviewedEffects, RecordingHash>;
struct ReviewedEffects {
    dataset: Option<ReviewedBacktestData>,
    output: Vec<u8>,
    trace: Vec<&'static str>,
}
impl BacktestReadEffects for ReviewedEffects {
    type Error = &'static str;
    type CrossingHandle = &'static str;
    type HolidayHandle = ();
    type DemandHandle = ();
    type CalibrationHandle = ();
    type Holidays = BTreeSet<ForecastLocalDate>;
    type DemandEvents = Vec<DemandCalendarEvent>;
    /// observe database readiness exactly once
    fn database_ready(&mut self) -> impl Future<Output = Result<(), Self::Error>> {
        self.trace.push("db");
        ready(Ok(()))
    }
    /// preserve the first target read followed by unbounded history
    fn start_crossings(&mut self, request: &BacktestCrossingRead) -> Self::CrossingHandle {
        assert_eq!(request.attributes, BACKTEST_CROSSING_ATTRIBUTES);
        let name = if self.trace.contains(&"target") {
            "history"
        } else {
            "target"
        };
        self.trace.push(name);
        name
    }
    /// retain the actual calendar year read set
    fn start_holidays(&mut self, years: &[i32]) {
        assert_eq!(years, [2024, 2025, 2026]);
        self.trace.push("holidays");
    }
    /// retain the actual loaded event query
    fn start_demand_events(&mut self, _: &BacktestDemandEventRead) {
        self.trace.push("events");
    }
    /// calibration is disabled in this fixture
    fn start_calibrations(&mut self, _: &BacktestCalibrationRead) {
        self.trace.push("unexpected calibration");
    }
    /// return the exact held dataset only after all read handles were received
    fn settle_reads(
        &mut self,
        pending: BacktestPendingReads<&'static str, (), (), ()>,
    ) -> impl Future<Output = Result<ReviewedBacktestData, Self::Error>> {
        assert_eq!(pending.targets, "target");
        assert_eq!(pending.history, "history");
        assert_eq!(pending.calibrations, None);
        self.trace.push("settle");
        ready(self.dataset.take().ok_or("missing held rows"))
    }
}
impl BacktestCalibrationPersistence for ReviewedEffects {
    type Model = ();
    type Error = &'static str;
    /// no calibration write is enabled for the reviewed fixture
    fn find_one<'a>(
        &'a mut self,
        _: BacktestCalibrationKey<'a>,
    ) -> impl Future<Output = Result<Option<()>, Self::Error>> + 'a {
        ready(Err("unexpected lookup"))
    }
    /// no calibration update is enabled for the reviewed fixture
    fn update<'a>(
        &'a mut self,
        _: (),
        _: BacktestCalibrationPayload<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'a {
        ready(Err("unexpected update"))
    }
    /// no calibration create is enabled for the reviewed fixture
    fn create<'a>(
        &'a mut self,
        _: BacktestCalibrationPayload<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'a {
        ready(Err("unexpected create"))
    }
}
impl BacktestCompletionEffects for ReviewedEffects {
    /// refuse an unused persistence clock
    fn now_millis(&mut self) -> Result<i64, Self::Error> {
        Err("unexpected clock")
    }
    /// retain the actual command's emitted report or help bytes
    fn emit_summary(&mut self, bytes: &[u8]) -> Result<(), Self::Error> {
        self.trace.push("emit");
        self.output.extend_from_slice(bytes);
        Ok(())
    }
}
impl BacktestCommandLifecycle<ReviewedFailure> for ReviewedEffects {
    type ReportError = &'static str;
    type CloseError = &'static str;
    /// preserve any primary rejection before close
    fn report_failure(&mut self, _: &ReviewedFailure) -> Result<(), Self::ReportError> {
        self.trace.push("reported");
        Ok(())
    }
    /// retain exactly one source finally close
    fn close_database(&mut self) -> impl Future<Output = Result<(), Self::CloseError>> {
        self.trace.push("close");
        ready(Ok(()))
    }
}

/// construct an actual comparable direct crossing containing only source read attributes
fn reviewed_crossing(id: i32, departure_time: f64) -> BacktestCrossing {
    use crate::jobs::{
        forecast_demand_shock_history::DemandShockCrossing,
        forecast_historical_sample_preparation::ForecastHistoricalAuditId,
    };
    BacktestCrossing {
        demand_shock: DemandShockCrossing {
            arrival_id: DemandShockRouteId::Text("14".into()),
            departure_id: DemandShockRouteId::Text("5".into()),
            departure_delta: None,
            departure_time,
            drive_up_capacity: 20.0,
            is_cancelled: false,
            reservable_capacity: Some(0.0),
            total_capacity: 100.0,
        },
        has_reservations: false,
        id: ForecastHistoricalAuditId::Number(f64::from(id)),
    }
}

/// prove the loaded holiday and event data reaches actual estimator audit bytes and terminal close
#[test]
fn reviewed_command_uses_nonempty_loaded_calendar_context() {
    use crate::jobs::forecast_source_demand_calendar::DemandCalendarEventType;
    let target = 1_788_210_000.0;
    let args: Vec<String> = ["--from", "2026-08-31", "--to", "2026-08-31", "--json"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let run = |holiday: bool, event: bool| {
        let mut holidays = BTreeSet::new();
        // the target holiday changes actual source weight without altering the comparable weekday
        if holiday {
            holidays.insert(ForecastLocalDate::new(2026, 8, 31).unwrap());
        }
        let mut demand_events = Vec::new();
        // the event is active only at the actual target time
        if event {
            demand_events.push(DemandCalendarEvent {
                event_type: DemandCalendarEventType::SchoolBreak,
                starts_at: target - 3600.0,
                ends_at: target + 3600.0,
                pressure: 0.8,
                title: "Washington school break".into(),
            });
        }
        let mut effects = ReviewedEffects {
            dataset: Some(ReviewedBacktestData {
                history: vec![reviewed_crossing(2, target - 7.0 * 86400.0)],
                targets: vec![reviewed_crossing(1, target)],
                holidays,
                demand_events,
                calibrations: vec![],
            }),
            output: vec![],
            trace: vec![],
        };
        let mut calendar = ReviewedBacktestCliCalendar::new(target * 1000.0);
        let mut hashes = RecordingHash::default();
        let result = settle(run_reviewed_backtest_command(
            &args,
            &mut calendar,
            ReviewedBacktestContext {
                server_local_zone: ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif,
                terminals: &[],
                hashes: &mut hashes,
            },
            &mut effects,
        ))
        .unwrap();
        let BacktestCommandOutcome::Success(Some(BacktestSweepResult::Baseline(report))) = result
        else {
            panic!("actual baseline command did not complete: {result:?}")
        };
        assert_eq!(report.overall.count, 1.0);
        assert_eq!(hashes.inputs.len(), 1);
        assert_eq!(hashes.streams, 6);
        assert_eq!(
            effects.trace,
            [
                "db", "target", "history", "holidays", "events", "settle", "emit", "close"
            ]
        );
        assert!(!effects.output.is_empty());
        hashes.inputs.remove(0)
    };
    let plain = run(false, false);
    assert_ne!(
        plain,
        run(true, false),
        "loaded holiday must alter actual input weight"
    );
    assert_ne!(
        plain,
        run(false, true),
        "loaded demand event must alter actual input weight"
    );
}

/// help and early CLI rejection preserve actual command-finally behavior without reads or hashes
#[test]
fn reviewed_command_help_and_parse_failure_have_exact_terminal_effects() {
    let mut calendar = ReviewedBacktestCliCalendar::new(1_788_210_000_000.0);
    let mut effects = ReviewedEffects {
        dataset: None,
        output: vec![],
        trace: vec![],
    };
    let mut hashes = RecordingHash::default();
    let help = settle(run_reviewed_backtest_command(
        &["-h".into()],
        &mut calendar,
        ReviewedBacktestContext {
            server_local_zone: ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif,
            terminals: &[],
            hashes: &mut hashes,
        },
        &mut effects,
    ))
    .unwrap();
    assert!(matches!(help, BacktestCommandOutcome::Success(None)));
    assert_eq!(effects.trace, ["emit"]);
    assert_eq!(hashes.streams, 0);
    assert_eq!(
        effects.output,
        format!("{}\n", crate::jobs::forecast_backtest_cli::BACKTEST_HELP).as_bytes()
    );
    effects.trace.clear();
    effects.output.clear();
    let failure = settle(run_reviewed_backtest_command(
        &["--lead-minutes".into(), "bogus".into()],
        &mut calendar,
        ReviewedBacktestContext {
            server_local_zone: ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif,
            terminals: &[],
            hashes: &mut hashes,
        },
        &mut effects,
    ))
    .unwrap();
    let BacktestCommandOutcome::ReportedFailure(ReviewedBacktestRunError::Start(
        BacktestCommandStartError::Cli(error),
    )) = failure
    else {
        panic!("CLI failure did not reach the actual command catch")
    };
    assert_eq!(
        error.source_diagnostic().as_deref(),
        Some("Invalid lead minutes: bogus")
    );
    assert_eq!(effects.trace, ["reported", "close"]);
    assert_eq!(hashes.streams, 0);
    assert!(effects.output.is_empty());
}
