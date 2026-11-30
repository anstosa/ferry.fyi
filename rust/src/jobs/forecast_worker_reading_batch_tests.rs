use super::*;

use std::{
    cell::{Cell, RefCell},
    future::poll_fn,
    rc::Rc,
};

use crate::{
    contract::Schedule,
    jobs::{
        forecast_historical_sample_weight::ForecastWeightTerminalLocation,
        forecast_local_calendar::{
            ForecastCalendarEvidenceError, ForecastLocalCalendarAuthority, ForecastServerLocalZone,
        },
        forecast_schedule_environment_reads::{
            ForecastEnvironmentReadError, ForecastEnvironmentReadPort, OwnedTideForecastRow,
            ScheduleTideRowsQuery, ScheduleWeatherFirstFailure, ScheduleWeatherReadBranch,
            ScheduleWeatherReadSettlement, ScheduleWeatherReadValues,
            ScheduleWeatherRemainingCustody, ScheduleWeatherRowsQuery, ScheduleWeatherRulesQuery,
        },
        forecast_schedule_read_prepare::{
            DemandEventsReadRequest, ForecastCalibrationsReadRequest, ForecastReadDatabaseError,
            ForecastScheduleMetadata, ForecastScheduleReadPort, ForecastTerminalCache,
            HistoricalCrossingsReadRequest, OptionalForecastReadDiagnostic,
            RequiredHistoricalReadSettlement, RequiredHistoricalReadValues,
            RouteHistoryCountReadRequest, RouteHistoryMaximumReadRequest,
            RouteHistoryMinimumReadRequest,
        },
        forecast_source_demand_calendar::{DemandCalendarEvent, DemandCalendarEventType},
        forecast_source_profile::ForecastSourceRefreshYield,
        forecast_worker_reading_batch::{
            ForecastSourceWorkerReadingPorts, ForecastWorkerReadingError,
            ForecastWorkerReadingInput, ForecastWorkerReadingPorts,
            run_route_reading_forecast_worker_batch,
        },
        forecast_worker_route_reads::{
            ForecastWorkerRouteEnrichmentPort, ForecastWorkerRouteObservationsPort,
        },
    },
};

#[path = "forecast_holiday_acquisition_tests.rs"]
mod holidays;
#[path = "forecast_postgres_read_adapter_tests.rs"]
mod postgres;

#[derive(Clone, Default)]
struct Trace(Rc<RefCell<Vec<String>>>, Option<Rc<ReadGates>>);

#[derive(Default)]
struct ReadGates {
    history: Cell<bool>,
    holidays: Cell<bool>,
}

impl Trace {
    /// Preserve exact read and computation event order without an external logger.
    fn event(&self, label: impl Into<String>) {
        self.0.borrow_mut().push(label.into());
    }

    /// Suspend only at the test-controlled read boundary.
    async fn wait_for(&self, gate: impl Fn(&ReadGates) -> &Cell<bool>) {
        // normal order fixtures keep these fake I/O reads ready
        if let Some(gates) = &self.1 {
            poll_fn(|_| {
                // the fixture driver opens each gate before polling again
                if gate(gates).get() {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
        }
    }
}

struct TrackedTerminal {
    index: usize,
    trace: Trace,
}

impl Drop for TrackedTerminal {
    /// Verify the first route bundle is released before any later route acquisition.
    fn drop(&mut self) {
        self.trace.event(format!("drop-route:{}", self.index));
    }
}

struct TerminalCache {
    next_index: usize,
    trace: Trace,
}

impl ForecastTerminalCache for TerminalCache {
    type Terminal = TrackedTerminal;

    /// Return one owned terminal from the caller's inert route cache.
    fn get_by_index(&mut self, id: &str) -> Option<Self::Terminal> {
        assert_eq!(id, "5");
        let index = self.next_index;
        self.next_index += 1;
        self.trace.event(format!("terminal:{index}"));
        Some(TrackedTerminal {
            index,
            trace: self.trace.clone(),
        })
    }
}

struct RouteReads<D>(Trace, Option<Vec<D>>);

impl<D> ForecastScheduleReadPort for RouteReads<D> {
    type Crossing = Crossing;
    type DemandEvent = D;
    type CalibrationValue = Option<f64>;
    type Error = &'static str;
    type HistoricalCrossingsHandle = u8;
    type RouteHistoryCountHandle = u8;
    type RouteHistoryMinimumHandle = u8;
    type RouteHistoryMaximumHandle = u8;
    type DemandEventsHandle = u8;
    type ForecastCalibrationsHandle = u8;

    /// Record the exact route before opening all four historical queries.
    fn start_historical_crossings(&mut self, input: &HistoricalCrossingsReadRequest) -> u8 {
        self.0.event("history-start");
        assert_eq!(
            (
                input.route.departure_id.as_str(),
                input.route.arrival_id.as_str()
            ),
            ("5", "14")
        );
        1
    }

    /// Record the independent count query.
    fn start_route_history_count(&mut self, _: &RouteHistoryCountReadRequest) -> u8 {
        self.0.event("count-start");
        2
    }

    /// Record the independent minimum query.
    fn start_route_history_minimum(&mut self, _: &RouteHistoryMinimumReadRequest) -> u8 {
        self.0.event("minimum-start");
        3
    }

    /// Record the independent maximum query.
    fn start_route_history_maximum(&mut self, _: &RouteHistoryMaximumReadRequest) -> u8 {
        self.0.event("maximum-start");
        4
    }

    /// Settle the complete original group only after all starts.
    async fn settle_required_historical_reads(
        &mut self,
        a: u8,
        b: u8,
        c: u8,
        d: u8,
    ) -> RequiredHistoricalReadSettlement<Crossing, Self::Error> {
        assert_eq!([a, b, c, d], [1, 2, 3, 4]);
        self.0.event("history-observe");
        self.0.wait_for(|gates| &gates.history).await;
        RequiredHistoricalReadSettlement::Complete(RequiredHistoricalReadValues {
            crossings: vec![crossing(FIRST - 7.0 * 86_400.0, 38.0, 12.0)],
            total_sailings: 301.0,
            earliest_departure: Some(NOW - 2_000_000.0),
            latest_departure: Some(NOW - 3600.0),
        })
    }

    /// Record demand start only once history has settled.
    fn start_demand_events(&mut self, _: &DemandEventsReadRequest) -> u8 {
        self.0.event("demand-start");
        5
    }

    /// Prove missing optional demand is logged before opening calibrations.
    async fn observe_demand_events(
        &mut self,
        handle: u8,
    ) -> Result<Vec<D>, ForecastReadDatabaseError<Self::Error>> {
        assert_eq!(handle, 5);
        self.0.event("demand-observe");
        // the concrete source pipeline test supplies one real held event
        if let Some(events) = self.1.take() {
            return Ok(events);
        }
        Err(ForecastReadDatabaseError {
            source: "optional demand",
            parent_sqlstate: Some("42P01".to_owned()),
        })
    }

    /// Record calibration opening after the optional demand diagnostic.
    fn start_forecast_calibrations(&mut self, _: &ForecastCalibrationsReadRequest) -> u8 {
        self.0.event("calibrations-start");
        6
    }

    /// Retain the exact empty successful calibration view for the isolated route.
    async fn observe_forecast_calibrations(
        &mut self,
        handle: u8,
    ) -> Result<
        Vec<ForecastCalibrationReadValue<Option<f64>>>,
        ForecastReadDatabaseError<Self::Error>,
    > {
        assert_eq!(handle, 6);
        self.0.event("calibrations-observe");
        Ok(Vec::new())
    }
}

struct Enrichment(Trace);

impl ForecastWorkerRouteObservationsPort for Enrichment {
    type Error = &'static str;

    /// Observe only the diagnosed optional table and preserve its causal order.
    fn record_optional_read_diagnostic(&mut self, value: OptionalForecastReadDiagnostic) {
        assert_eq!(
            value,
            OptionalForecastReadDiagnostic::DemandEventsTableMissing
        );
        self.0.event("demand-optional");
    }

    /// Bind the one raw row to its exact already-settled canonical occurrence.
    fn read_historical_observation(
        &mut self,
        index: usize,
        crossing: &Crossing,
    ) -> Result<ForecastHistoricalComparableObservation, Self::Error> {
        assert_eq!(index, 0);
        self.0.event("raw-history");
        Ok(observation(crossing))
    }
}

impl ForecastWorkerRouteEnrichmentPort for Enrichment {
    /// Produce the held holiday observations for the actual source schedule.
    async fn read_holidays<'a, S>(
        &'a mut self,
        schedule: &'a S,
        history: &'a [Crossing],
    ) -> Result<BTreeSet<ForecastLocalDate>, Self::Error>
    where
        S: ForecastScheduleMetadata + ?Sized + 'a,
    {
        assert_eq!(history.len(), 1);
        self.0.event(format!("holidays:{}", schedule.key()));
        self.0.wait_for(|gates| &gates.holidays).await;
        Ok(BTreeSet::new())
    }
}

struct Environment {
    trace: Trace,
    reject: bool,
}

impl ForecastEnvironmentReadPort for Environment {
    type Error = &'static str;
    type WeatherPending = u8;
    type RulesPending = u8;

    /// Record the weather query after the shared slot clock projection.
    fn start_weather_forecasts(&mut self, query: ScheduleWeatherRowsQuery<'_>) -> u8 {
        assert_eq!(query.terminal_id, "5");
        assert_eq!(query.forecast_hours.len(), 1);
        self.trace.event("weather-start");
        1
    }

    /// Start adjustment rule acquisition before observing weather.
    fn start_weather_rules(&mut self, _: ScheduleWeatherRulesQuery<'_>) -> u8 {
        self.trace.event("rules-start");
        2
    }

    /// Preserve typed rejection and remaining weather read ownership.
    fn observe_weather_group(
        &mut self,
        a: u8,
        b: u8,
    ) -> impl Future<Output = ScheduleWeatherReadSettlement<Self::Error>> {
        assert_eq!([a, b], [1, 2]);
        self.trace.event("weather-observe");
        ready(if self.reject {
            ScheduleWeatherReadSettlement::FirstFailure(ScheduleWeatherFirstFailure {
                branch: ScheduleWeatherReadBranch::Forecasts,
                error: "weather rejection",
                remaining_custody: ScheduleWeatherRemainingCustody::PortSettlementHandlers,
            })
        } else {
            ScheduleWeatherReadSettlement::Complete(ScheduleWeatherReadValues {
                forecasts: Vec::new(),
                rules: Vec::new(),
            })
        })
    }

    /// Record sequential tide acquisition with a real row projected into each slot.
    fn read_tide_rows<'a>(
        &'a mut self,
        query: ScheduleTideRowsQuery<'a>,
    ) -> impl Future<Output = Result<Vec<OwnedTideForecastRow>, Self::Error>> + 'a {
        self.trace.event(format!("tide:{}", query.terminal_id));
        ready(Ok(vec![OwnedTideForecastRow {
            forecast_for_seconds: query.forecast_hours[0],
            station_id: query.terminal_id.to_owned(),
            water_level_m: Some(0.5),
        }]))
    }
}

struct InspectProjection(Trace, ForecastLocalCalendarAuthority);

impl HeldForecastScheduleProjection<TrackedTerminal, u8, ForecastServerLocalZone>
    for InspectProjection
{
    type Error = ForecastCalendarEvidenceError;

    /// Use the same explicit TZ authority for both route and slot shapes.
    fn binding(&self) -> ForecastServerLocalZone {
        self.1.zone()
    }
    /// Record exact slot projection before the first environment query.
    fn slot_time(&mut self, time: f64) -> Result<HeldForecastSlotClock, Self::Error> {
        self.0.event("slot-clock");
        Ok(self
            .1
            .project_held_slot_clock(time)?
            .expect("closed fixture time"))
    }
    /// Record every route and slot suspension boundary.
    fn yield_estimate_refresh(&mut self) -> impl Future<Output = ()> {
        self.0.event("yield");
        ready(())
    }
    /// Retain the existing held no-event profile while exercising real orchestration.
    fn profile<'a>(
        &mut self,
        input: HeldForecastProfileInput<'a, TrackedTerminal, u8>,
    ) -> Result<ForecastHistoricalScheduledProfile<'a>, Self::Error> {
        assert!(input.terminal.is_some() && input.events.is_empty());
        self.0.event("profile");
        Ok(ForecastHistoricalScheduledProfile {
            calendar_total_pressure: 0.0,
            days_until_holiday: None,
            holiday_name: None,
            is_holiday_date: false,
            is_holiday_window: false,
            local: LOCAL,
            school_break_name: None,
            school_break_pressure: 0.0,
            sports_event_pressure: 0.0,
            sports_team_name: None,
            summer_weekend_pressure: 0.0,
            terminal: None,
        })
    }
    /// Reject label formatting for the noncancelled fixture.
    fn format_cancelled_label(&mut self, _: HeldForecastSlotClock) -> String {
        panic!("no cancelled fixture sailing")
    }
}

type ReadBatchError = ForecastWorkerReadingError<
    ForecastCalendarEvidenceError,
    &'static str,
    &'static str,
    ForecastCalendarEvidenceError,
    Infallible,
    &'static str,
>;

/// Execute the detached batch through both actual read-group coordinators.
fn run(trace: &Trace, reject: bool) -> Result<ForecastWorkerHeldBatchOutput, ReadBatchError> {
    let zone = ForecastServerLocalZone::Utc;
    finish_batch(
        ForecastWorkerReadingInput {
            worker: worker(vec![
                schedule("first", vec![slot(FIRST)]),
                schedule("empty", Vec::new()),
                schedule("last", vec![slot(FIRST)]),
            ]),
            mode: ForecastScheduleDemandShockMode::Off,
            gate: CapacityReportingGate::On,
            now_milliseconds: NOW * 1000.0,
        },
        ForecastWorkerReadingPorts {
            compute: HeldForecastScheduleCoordinatorPorts {
                local_calendar: &mut ForecastLocalCalendarAuthority::new(zone),
                projection: &mut InspectProjection(
                    trace.clone(),
                    ForecastLocalCalendarAuthority::new(zone),
                ),
                pacific_calendar: &mut Pacific::default(),
                pow2: &mut Pow2,
                weight_projection: &mut Weight::default(),
            },
            terminal_cache: &mut TerminalCache {
                next_index: 0,
                trace: trace.clone(),
            },
            route_reads: &mut RouteReads::<u8>(trace.clone(), None),
            enrichment: &mut Enrichment(trace.clone()),
            environment_reads: &mut Environment {
                trace: trace.clone(),
                reject,
            },
        },
        trace,
    )
}

/// Poll the real batch with no executor, network, or timer.
fn finish_batch(
    input: ForecastWorkerReadingInput,
    ports: ForecastWorkerReadingPorts<
        '_,
        ForecastLocalCalendarAuthority,
        InspectProjection,
        Pacific,
        Pow2,
        Weight,
        TerminalCache,
        RouteReads<u8>,
        Enrichment,
        Environment,
    >,
    trace: &Trace,
) -> Result<ForecastWorkerHeldBatchOutput, ReadBatchError> {
    let future = run_route_reading_forecast_worker_batch(input, ports);
    // only the asynchronous path fixture requires manually stepping the executor
    if let Some(gates) = &trace.1 {
        let mut pinned = std::pin::pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        assert!(pinned.as_mut().poll(&mut context).is_pending());
        assert_eq!(
            *trace.0.borrow(),
            [
                "yield",
                "terminal:0",
                "history-start",
                "count-start",
                "minimum-start",
                "maximum-start",
                "history-observe",
            ]
        );
        gates.history.set(true);
        assert!(pinned.as_mut().poll(&mut context).is_pending());
        assert_eq!(
            &trace.0.borrow()[7..],
            [
                "demand-start",
                "demand-observe",
                "demand-optional",
                "calibrations-start",
                "calibrations-observe",
                "holidays:first",
            ]
        );
        gates.holidays.set(true);
        return settle(pinned);
    }
    settle(future)
}

/// Prove pending database and holiday reads suspend before any later work starts.
#[test]
fn worker_suspends_at_history_and_holiday_boundaries() {
    let trace = Trace(Rc::default(), Some(Rc::default()));
    let output = run(&trace, false).expect("route reads resume after both gates open");
    assert_eq!(output.snapshots.len(), 3);
    assert_eq!(
        &trace.0.borrow()[13..17],
        ["raw-history", "slot-clock", "weather-start", "rules-start"]
    );
}

struct SourceTerminalCache;

impl ForecastTerminalCache for SourceTerminalCache {
    type Terminal = ForecastWeightTerminalLocation;

    /// Return the held route geometry used by source daylight checks.
    fn get_by_index(&mut self, id: &str) -> Option<Self::Terminal> {
        assert_eq!(id, "5");
        Some(ForecastWeightTerminalLocation {
            latitude: 47.62,
            longitude: -122.51,
        })
    }
}

impl ForecastSourceRefreshYield for Trace {
    /// Record the actual source adapter's yield without a scheduler process.
    fn yield_refresh(&mut self) -> impl Future<Output = ()> {
        self.event("yield");
        ready(())
    }
}

/// Run one detached source worker against closed database and holiday observations.
fn run_fixture_source_worker(
    trace: &Trace,
    schedules: Vec<Schedule>,
    events: Option<Vec<DemandCalendarEvent>>,
    holidays: &mut holidays::HolidayProvider,
) -> ForecastWorkerHeldBatchOutput {
    let local =
        ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif);
    settle(holidays::run_source_forecast_worker_with_holidays(
        ForecastWorkerReadingInput {
            worker: worker(schedules),
            mode: ForecastScheduleDemandShockMode::Off,
            gate: CapacityReportingGate::On,
            now_milliseconds: NOW * 1000.0,
        },
        ForecastSourceWorkerReadingPorts {
            local_calendar: local,
            yield_port: trace.clone(),
            pacific_calendar: &mut Pacific::default(),
            pow2: &mut Pow2,
            terminal_cache: &mut SourceTerminalCache,
            route_reads: &mut RouteReads(trace.clone(), events),
            enrichment: &mut Enrichment(trace.clone()),
            environment_reads: &mut Environment {
                trace: trace.clone(),
                reject: false,
            },
        },
        holidays,
    ))
    .expect("real source calendar, holiday and weight integration")
}

/// Prove the streamed worker composes actual holiday and weight authorities without cache leakage.
#[test]
fn worker_estimates_with_source_calendar_and_historical_weights() {
    let trace = Trace::default();
    let mut holidays = holidays::HolidayProvider::new(trace.clone());
    holidays.add(
        holidays::Calendar(2026),
        Ok(holidays::payload("2026-06-22")),
    );
    holidays.add(
        holidays::Calendar(2026),
        Ok(holidays::payload("2026-06-23")),
    );
    let output = run_fixture_source_worker(
        &trace,
        vec![
            schedule("source", vec![slot(FIRST)]),
            schedule("source-without-event", vec![slot(FIRST)]),
        ],
        Some(vec![DemandCalendarEvent {
            starts_at: FIRST + 7200.0,
            ends_at: FIRST + 14_400.0,
            event_type: DemandCalendarEventType::Sports,
            pressure: 0.20,
            title: "Seattle Storm vs Los Angeles".to_owned(),
        }]),
        &mut holidays,
    );
    let estimate = output.snapshots[0].slots[0].estimate.as_ref().unwrap();
    assert_eq!(estimate.source, Some(ForecastSource::Historical));
    assert!(
        estimate
            .factors
            .as_ref()
            .unwrap()
            .iter()
            .any(|factor| factor.label == "Major Seattle home game"
                && factor.detail == "Seattle Storm")
    );
    let next = output.snapshots[1].slots[0].estimate.as_ref().unwrap();
    assert_eq!(next.source, Some(ForecastSource::Historical));
    assert!(
        next.factors
            .as_ref()
            .unwrap()
            .iter()
            .all(|factor| factor.label != "Major Seattle home game")
    );
    // both routes observe the source holiday factor from one retained provider fetch
    for estimate in [estimate, next] {
        assert!(
            estimate.factors.as_ref().unwrap().iter().any(|factor| {
                factor.label == "Washington holiday" && factor.detail == "holiday"
            })
        );
    }
    {
        let events = trace.0.borrow();
        assert_eq!(
            events
                .iter()
                .filter(|event| *event == "holiday-start:2026")
                .count(),
            1
        );
        assert_eq!(events.iter().filter(|event| *event == "yield").count(), 4);
        let observe = events
            .iter()
            .position(|event| event == "holiday-observe:2026");
        let raw = events.iter().position(|event| event == "raw-history");
        assert!(observe.unwrap() < raw.unwrap());
    }
    // a second detached worker observes a changed provider date for the same year
    let second = run_fixture_source_worker(
        &trace,
        vec![schedule("second-worker", vec![slot(FIRST)])],
        None,
        &mut holidays,
    );
    let factors = second.snapshots[0].slots[0]
        .estimate
        .as_ref()
        .unwrap()
        .factors
        .as_ref()
        .unwrap();
    assert!(
        factors
            .iter()
            .any(|factor| factor.label == "Day before Washington holiday")
    );
    assert_eq!(
        trace
            .0
            .borrow()
            .iter()
            .filter(|event| *event == "holiday-start:2026")
            .count(),
        2
    );
}

/// Prove each route is released after sequential tide and its slots but before the next route.
#[test]
fn route_reads_and_compute_stream_in_source_order() {
    let trace = Trace::default();
    let output = run(&trace, false).expect("closed reading batch");
    assert_eq!(
        output
            .snapshots
            .iter()
            .map(|s| s.key.as_str())
            .collect::<Vec<_>>(),
        ["first", "empty", "last"]
    );
    assert!(output.snapshots[1].slots.is_empty());
    assert_eq!(
        output.snapshots[0].slots[0]
            .tide
            .as_ref()
            .unwrap()
            .station_id,
        "5"
    );
    assert_eq!(
        output.snapshots[0].slots[0]
            .estimate
            .as_ref()
            .unwrap()
            .source,
        Some(ForecastSource::Historical)
    );
    let expected = |index, key| {
        vec![
            "yield".to_owned(),
            format!("terminal:{index}"),
            "history-start".to_owned(),
            "count-start".to_owned(),
            "minimum-start".to_owned(),
            "maximum-start".to_owned(),
            "history-observe".to_owned(),
            "demand-start".to_owned(),
            "demand-observe".to_owned(),
            "demand-optional".to_owned(),
            "calibrations-start".to_owned(),
            "calibrations-observe".to_owned(),
            format!("holidays:{key}"),
            "raw-history".to_owned(),
            "slot-clock".to_owned(),
            "weather-start".to_owned(),
            "rules-start".to_owned(),
            "weather-observe".to_owned(),
            "tide:5".to_owned(),
            "tide:14".to_owned(),
            "yield".to_owned(),
            "profile".to_owned(),
            format!("drop-route:{index}"),
        ]
    };
    let mut want = expected(0, "first");
    want.push("yield".to_owned());
    want.extend(expected(1, "last"));
    assert_eq!(*trace.0.borrow(), want);
}

/// A typed environment rejection ends the batch before tides, slots, or a later route.
#[test]
fn environment_error_finishes_without_exposing_partial_batch() {
    let trace = Trace::default();
    assert!(matches!(
        run(&trace, true),
        Err(ForecastWorkerReadingError::Compute {
            index: 0,
            error: HeldForecastScheduleError::Environment(ForecastEnvironmentReadError::Weather(
                ScheduleWeatherFirstFailure {
                    error: "weather rejection",
                    ..
                }
            )),
        })
    ));
    let events = trace.0.borrow();
    assert_eq!(
        &events[events.len() - 2..],
        ["weather-observe", "drop-route:0"]
    );
    assert!(
        !events
            .iter()
            .any(|value| value.starts_with("tide:") || value == "profile" || value == "terminal:1")
    );
}
