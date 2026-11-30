use super::*;

use std::collections::VecDeque;

use crate::jobs::{
    forecast_postgres_crossing::ForecastPostgresCrossingRow,
    forecast_postgres_environment_adapter::{
        ForecastPostgresEnvironmentAdapter, ForecastPostgresEnvironmentError,
    },
    forecast_postgres_environment_rows::{ForecastPostgresTideRow, ForecastPostgresWeatherRow},
    forecast_postgres_optional_rows::{
        ForecastPostgresCountRow, ForecastPostgresDemandRow, ForecastPostgresRangeRow,
    },
    forecast_postgres_query::{ForecastPostgresQuery, ForecastPostgresQueryKind as Kind},
    forecast_postgres_raw_custody::ForecastPostgresRawCustodyError,
    forecast_postgres_read_adapter::{
        ForecastPostgresAdapterError, ForecastPostgresCompletion, ForecastPostgresDriverError,
        ForecastPostgresQueryRows as Rows, ForecastPostgresReadTransport, ForecastPostgresWaiting,
        bind_forecast_postgres_reads,
    },
    forecast_schedule_read_prepare::{
        RemainingHistoricalReadCustody, RequiredHistoricalReadFailure,
        RequiredHistoricalReadFirstFailure, observe_historical_forecast_reads,
        prepare_forecast_schedule_read, start_historical_forecast_reads,
    },
    forecast_worker_postgres_reads::{
        ForecastPostgresWorkerPorts, run_source_forecast_worker_with_postgres,
    },
};

#[path = "forecast_postgres_environment_adapter_tests.rs"]
mod environment;
#[path = "forecast_postgres_exact_admission_tests.rs"]
mod lifecycle;
#[path = "forecast_public_request_tests.rs"]
mod public_forecast;

struct Postgres {
    events: Trace,
    turns: VecDeque<Vec<ForecastPostgresCompletion<&'static str>>>,
    pending_once: bool,
}

impl Postgres {
    /// Retain closed responses without connecting a PostgreSQL client.
    fn new(
        events: Trace,
        turns: impl Into<VecDeque<Vec<ForecastPostgresCompletion<&'static str>>>>,
    ) -> Self {
        Self {
            events,
            turns: turns.into(),
            pending_once: false,
        }
    }
}

impl ForecastPostgresReadTransport for Postgres {
    type Pending = Kind;
    type Error = &'static str;

    /// Treat each independently prepared statement as an in-flight fixture handle.
    fn start_forecast_query(&mut self, query: ForecastPostgresQuery) -> Kind {
        assert!(query.sql.contains("$1"));
        assert!(!query.binds.is_empty());
        self.events.event(format!("query-start:{:?}", query.kind));
        query.kind
    }

    /// Produce exactly one external delivery turn with the original fixture order.
    async fn observe_forecast_turn<'a>(
        &'a mut self,
        waiting: &'a [ForecastPostgresWaiting<'a, Kind>],
    ) -> Vec<ForecastPostgresCompletion<Self::Error>> {
        // allow the fixture to show independent starts before any response
        if std::mem::take(&mut self.pending_once) {
            let mut first = true;
            poll_fn(|context| {
                // model one dispatcher wake without a thread or timer
                if std::mem::take(&mut first) {
                    context.waker().wake_by_ref();
                    Poll::Pending
                } else {
                    Poll::Ready(())
                }
            })
            .await;
        }
        assert!(waiting.iter().all(|query| query.kind == *query.handle));
        let events = self
            .turns
            .pop_front()
            .expect("fixture provides every delivery turn");
        // report the actual fixture ordering for tested sibling custody
        for event in &events {
            self.events.event(format!("query-observe:{:?}", event.kind));
        }
        events
    }

    /// Retain a losing request instead of dropping its settlement listener.
    fn retain_forecast_query(&mut self, kind: Kind, pending: Kind) {
        assert_eq!(kind, pending);
        self.events.event(format!("query-retain:{kind:?}"));
    }
}

/// Build a decoded fixture response without touching the wire transport.
fn response(kind: Kind, rows: Rows) -> ForecastPostgresCompletion<&'static str> {
    ForecastPostgresCompletion {
        kind,
        result: Ok(rows),
    }
}

/// Keep the driver parent SQLSTATE separate from its ordinary causal text.
fn rejected(
    kind: Kind,
    source: &'static str,
    parent: Option<&str>,
) -> ForecastPostgresCompletion<&'static str> {
    ForecastPostgresCompletion {
        kind,
        result: Err(ForecastPostgresDriverError {
            source,
            parent_sqlstate: parent.map(str::to_owned),
        }),
    }
}

/// Supply one real PostgreSQL row shape with a nullable capacity and flags.
fn history_row(id: i32) -> ForecastPostgresCrossingRow {
    ForecastPostgresCrossingRow {
        id,
        arrival_id: Some(14),
        departure_id: Some(5),
        departure_time: Some((FIRST - 604_800.0) as i32),
        departure_delta: None,
        drive_up_capacity: Some(38),
        reservable_capacity: Some(12),
        total_capacity: Some(100),
        capacity_report_updated_at: None,
        capacity_reporting_started_at: None,
        has_drive_up: Some(true),
        has_reservations: Some(true),
        is_cancelled: None,
        vessel_id: None,
        vessel_name: None,
    }
}

/// Supply all four distinct source query results in one inert delivery turn.
fn history_success() -> Vec<ForecastPostgresCompletion<&'static str>> {
    vec![
        response(
            Kind::HistoryMaximum,
            Rows::Range(vec![ForecastPostgresRangeRow {
                value: Some(1_782_151_200),
            }]),
        ),
        response(
            Kind::HistoricalCrossings,
            Rows::Crossings(vec![history_row(71), history_row(72)]),
        ),
        response(
            Kind::HistoryCount,
            Rows::Count(vec![ForecastPostgresCountRow { count: 301 }]),
        ),
        response(
            Kind::HistoryMinimum,
            Rows::Range(vec![ForecastPostgresRangeRow {
                value: Some(1_760_000_000),
            }]),
        ),
    ]
}

/// Preserve source-visible rejection order even when inner and outer reads finish together.
#[test]
fn postgres_same_turn_crossing_failure_wins_and_retains_unsettled_siblings() {
    let trace = Trace::default();
    let mut transport = Postgres::new(
        trace.clone(),
        [vec![
            rejected(Kind::HistoryCount, "count rejection", None),
            rejected(
                Kind::HistoricalCrossings,
                "crossing rejection",
                Some("57014"),
            ),
        ]],
    );
    transport.pending_once = true;
    let (mut adapter, _) = bind_forecast_postgres_reads(&mut transport, |_| ());
    let mut calendar = ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::Utc);
    let schedule = schedule("postgres-failed", vec![slot(FIRST)]);
    let prepared =
        prepare_forecast_schedule_read(&schedule, &mut calendar, &mut SourceTerminalCache)
            .unwrap()
            .unwrap();
    let pending = start_historical_forecast_reads(prepared, &mut adapter);
    let mut future = std::pin::pin!(observe_historical_forecast_reads(pending, &mut adapter));
    assert!(
        future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    assert_eq!(
        *trace.0.borrow(),
        [
            "query-start:HistoricalCrossings",
            "query-start:HistoryCount",
            "query-start:HistoryMinimum",
            "query-start:HistoryMaximum",
        ]
    );
    assert!(
        matches!(settle(future), Err(RequiredHistoricalReadFirstFailure {
        first_observed: RequiredHistoricalReadFailure::Crossings(ForecastReadDatabaseError {
            source: ForecastPostgresAdapterError::Driver("crossing rejection"),
            parent_sqlstate: Some(code),
        }),
        remaining_custody: RemainingHistoricalReadCustody::PortSettlementHandlers,
    }) if code == "57014")
    );
    assert_eq!(
        &trace.0.borrow()[4..],
        [
            "query-observe:HistoryCount",
            "query-observe:HistoricalCrossings",
            "query-retain:HistoryMinimum",
            "query-retain:HistoryMaximum",
        ]
    );
}

/// Compare direct and nested failure selection against the actual source promise group.
#[test]
fn postgres_delivery_turn_oracle() {
    let cases = [
        (
            "same-count-crossings",
            vec![vec![
                rejected(Kind::HistoryCount, "count", None),
                rejected(Kind::HistoricalCrossings, "crossings", None),
            ]],
        ),
        (
            "separate-count-crossings",
            vec![
                vec![rejected(Kind::HistoryCount, "count", None)],
                vec![rejected(Kind::HistoricalCrossings, "crossings", None)],
            ],
        ),
        (
            "same-maximum-minimum",
            vec![vec![
                rejected(Kind::HistoryMaximum, "maximum", None),
                rejected(Kind::HistoryMinimum, "minimum", None),
            ]],
        ),
    ];
    println!("forecast postgres turn oracle begin");
    // keep source fixture delivery order intact in both compiler profiles
    for (name, turns) in cases {
        let mut transport = Postgres::new(Trace::default(), turns);
        let (mut adapter, _) = bind_forecast_postgres_reads(&mut transport, |_| ());
        let mut calendar = ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::Utc);
        let schedule = schedule("postgres-turn-oracle", vec![slot(FIRST)]);
        let prepared =
            prepare_forecast_schedule_read(&schedule, &mut calendar, &mut SourceTerminalCache)
                .unwrap()
                .unwrap();
        let pending = start_historical_forecast_reads(prepared, &mut adapter);
        let failure = settle(observe_historical_forecast_reads(pending, &mut adapter)).unwrap_err();
        let error = match failure.first_observed {
            RequiredHistoricalReadFailure::Crossings(error)
            | RequiredHistoricalReadFailure::Count(error)
            | RequiredHistoricalReadFailure::Minimum(error)
            | RequiredHistoricalReadFailure::Maximum(error) => error,
        };
        let ForecastPostgresAdapterError::Driver(name_source) = error.source else {
            panic!("fixture supplies source driver failures");
        };
        println!("{name};{name_source}");
    }
    println!("forecast postgres turn oracle end");
}

/// Keep same-valued crossings in exact source custody, including their distinct audit IDs.
#[test]
fn postgres_raw_observations_require_original_crossing_occurrences() {
    let mut transport = Postgres::new(Trace::default(), [history_success()]);
    let (mut adapter, mut raw) = bind_forecast_postgres_reads(&mut transport, |_| ());
    let mut calendar = ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::Utc);
    let schedule = schedule("postgres-custody", vec![slot(FIRST)]);
    let prepared =
        prepare_forecast_schedule_read(&schedule, &mut calendar, &mut SourceTerminalCache)
            .unwrap()
            .unwrap();
    let pending = start_historical_forecast_reads(prepared, &mut adapter);
    let ready = settle(observe_historical_forecast_reads(pending, &mut adapter)).unwrap();
    assert_eq!(ready.crossings[0], ready.crossings[1]);
    assert_eq!(ready.record_summary.total_sailings, 301.0);
    assert_eq!(
        raw.read_historical_observation(0, &ready.crossings[0].clone()),
        Err(ForecastPostgresRawCustodyError::WrongOccurrence),
    );
    let first = raw
        .read_historical_observation(0, &ready.crossings[0])
        .unwrap();
    let second = raw
        .read_historical_observation(1, &ready.crossings[1])
        .unwrap();
    assert_eq!(first.audit_id, ForecastHistoricalAuditId::Number(71.0));
    assert_eq!(second.audit_id, ForecastHistoricalAuditId::Number(72.0));
    assert!(matches!(
        first.departure_id,
        ForecastWorkerRawRouteId::Int4(5)
    ));
}

/// Connect the actual PostgreSQL plans and row projections through the source worker.
#[test]
fn postgres_worker_uses_optional_parent_codes_and_raw_rows() {
    let trace = Trace::default();
    let mut transport = Postgres::new(
        trace.clone(),
        [
            history_success(),
            vec![response(
                Kind::DemandEvents,
                Rows::DemandEvents(vec![ForecastPostgresDemandRow {
                    ends_at: (FIRST + 14_400.0) as i32,
                    event_type: "sports".to_owned(),
                    pressure: 0.25,
                    starts_at: (FIRST + 7200.0) as i32,
                    title: "Seattle Storm final".to_owned(),
                }]),
            )],
            vec![rejected(
                Kind::Calibrations,
                "optional calibration table",
                Some("42P01"),
            )],
        ],
    );
    let mut holiday_port = holidays::HolidayProvider::new(trace.clone());
    holiday_port.add(
        holidays::Calendar(2026),
        Ok(holidays::payload("2026-06-22")),
    );
    let local_calendar = ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::Utc);
    let mut environment_transport = environment::success(trace.clone());
    let output = settle(run_source_forecast_worker_with_postgres(
        ForecastWorkerReadingInput {
            worker: worker(vec![schedule("postgres", vec![slot(FIRST)])]),
            mode: ForecastScheduleDemandShockMode::Off,
            gate: CapacityReportingGate::On,
            now_milliseconds: NOW * 1000.0,
        },
        ForecastPostgresWorkerPorts {
            local_calendar,
            yield_port: trace.clone(),
            pacific_calendar: &mut Pacific::default(),
            pow2: &mut Pow2,
            terminal_cache: &mut SourceTerminalCache,
            database: &mut transport,
            holidays: &mut holiday_port,
            environment_database: &mut environment_transport,
            diagnostic: {
                let trace = trace.clone();
                move |diagnostic| trace.event(format!("query-diagnostic:{diagnostic:?}"))
            },
        },
    ))
    .expect("typed prepared route queries produce an actual worker estimate");
    let estimate = output.snapshots[0].slots[0].estimate.as_ref().unwrap();
    assert_eq!(estimate.source, Some(ForecastSource::Historical));
    assert_eq!(estimate.sample_size, Some(2.0));
    let slot = &output.snapshots[0].slots[0];
    let weather = slot.weather.as_ref().unwrap();
    assert_eq!(weather.temperature_c, Some(19.25));
    assert_eq!(weather.high_temperature_c, Some(19.25));
    let tide = slot.tide.as_ref().unwrap();
    assert_eq!(tide.station_id, "depart-fixture");
    assert_eq!(tide.arrival_station_id.as_deref(), Some("arrive-fixture"));
    assert!(
        estimate
            .factors
            .as_ref()
            .unwrap()
            .iter()
            .any(|factor| factor.detail == "Seattle Storm")
    );
    let events = trace.0.borrow();
    let diagnostic = events
        .iter()
        .position(|event| event == "query-diagnostic:ForecastCalibrationsTableMissing")
        .unwrap();
    let holiday = events
        .iter()
        .position(|event| event == "holiday-start:2026")
        .unwrap();
    assert!(diagnostic < holiday);
    let environmental = events
        .iter()
        .position(|event| event == "query-start:WeatherForecasts")
        .unwrap();
    assert!(holiday < environmental);
    assert_eq!(
        &events[environmental..environmental + 8],
        [
            "query-start:WeatherForecasts",
            "query-start:WeatherRules",
            "query-observe:WeatherRules",
            "query-observe:WeatherForecasts",
            "query-start:TideForecasts",
            "query-observe:TideForecasts",
            "query-start:TideForecasts",
            "query-observe:TideForecasts",
        ]
    );
}

/// Exact parent SQLSTATE is required for an optional read to fall back to an empty view.
#[test]
fn postgres_observer_does_not_promote_top_level_missing_table_error() {
    let mut transport = Postgres::new(
        Trace::default(),
        [vec![rejected(Kind::DemandEvents, "42P01", None)]],
    );
    let (mut adapter, _) = bind_forecast_postgres_reads(&mut transport, |_| ());
    let pending = adapter.start_demand_events(&DemandEventsReadRequest {
        starts_at_gte: FIRST,
        starts_at_lte: FIRST + 3600.0,
    });
    let error = settle(adapter.observe_demand_events(pending)).unwrap_err();
    assert!(!error.is_missing_optional_table());
    assert_eq!(error.source, ForecastPostgresAdapterError::Driver("42P01"));
}

/// A foreign reply does not erase or retain the valid completions delivered beside it.
#[test]
fn postgres_history_drains_valid_completions_after_a_foreign_reply() {
    let trace = Trace::default();
    let mut transport = Postgres::new(
        trace.clone(),
        [vec![
            response(Kind::DemandEvents, Rows::DemandEvents(Vec::new())),
            response(
                Kind::HistoryCount,
                Rows::Count(vec![ForecastPostgresCountRow { count: 8 }]),
            ),
            response(
                Kind::HistoryMaximum,
                Rows::Range(vec![ForecastPostgresRangeRow { value: Some(23) }]),
            ),
        ]],
    );
    let (mut adapter, _) = bind_forecast_postgres_reads(&mut transport, |_| ());
    let mut calendar = ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::Utc);
    let schedule = schedule("postgres-mixed", vec![slot(FIRST)]);
    let prepared =
        prepare_forecast_schedule_read(&schedule, &mut calendar, &mut SourceTerminalCache)
            .unwrap()
            .unwrap();
    let pending = start_historical_forecast_reads(prepared, &mut adapter);
    assert!(matches!(
        settle(observe_historical_forecast_reads(pending, &mut adapter)),
        Err(RequiredHistoricalReadFirstFailure {
            first_observed: RequiredHistoricalReadFailure::Crossings(ForecastReadDatabaseError {
                source: ForecastPostgresAdapterError::UnknownCompletion(Kind::DemandEvents),
                parent_sqlstate: None,
            }),
            ..
        })
    ));
    assert_eq!(
        &trace.0.borrow()[7..],
        [
            "query-retain:HistoricalCrossings",
            "query-retain:HistoryMinimum",
        ]
    );
}

/// An already completed optional handle must not be retained after a mixed turn.
#[test]
fn postgres_optional_does_not_retain_a_delivered_handle() {
    let trace = Trace::default();
    let mut transport = Postgres::new(
        trace.clone(),
        [vec![
            response(Kind::Calibrations, Rows::Calibrations(Vec::new())),
            response(Kind::DemandEvents, Rows::DemandEvents(Vec::new())),
        ]],
    );
    let (mut adapter, _) = bind_forecast_postgres_reads(&mut transport, |_| ());
    let pending = adapter.start_demand_events(&DemandEventsReadRequest {
        starts_at_gte: FIRST,
        starts_at_lte: FIRST + 3600.0,
    });
    let error = settle(adapter.observe_demand_events(pending)).unwrap_err();
    assert_eq!(
        error.source,
        ForecastPostgresAdapterError::UnknownCompletion(Kind::Calibrations)
    );
    assert_eq!(
        *trace.0.borrow(),
        [
            "query-start:DemandEvents",
            "query-observe:Calibrations",
            "query-observe:DemandEvents",
        ]
    );
}
