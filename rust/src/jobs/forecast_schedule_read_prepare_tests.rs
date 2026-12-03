// verify typed schedule preparation and staged fake read custody

use std::{
    cell::RefCell,
    future::{Future, ready},
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use crate::{
    contract::{
        CancellationReason, Crossing, CrossingEstimate, ForecastConfidence, ForecastFactor,
        ForecastFactorImpact, ForecastFullRisk, ForecastRouteClass, ForecastSource,
        GpsDelayConfidence, GpsDelayDetails, GpsDelayDetailsSource, GpsDelaySignals, MapPoint,
        Schedule, Slot, SlotTide, SlotWeather, ValidRange, Vessel, VesselInfo,
    },
    forecast_schedule_read_prepare::*,
};

type Trace = Rc<RefCell<Vec<String>>>;

/// poll one fully in-memory read future without installing an async runtime
fn finish<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    // ready-backed fake reads must not suspend in the accepted unit fixtures
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("ready-backed forecast read suspended"),
    }
}

/// build one generated vessel for schedule boundary fixtures
fn vessel() -> Vessel {
    Vessel {
        abbreviation: "SUQ".to_owned(),
        arriving_terminal_id: Some(14.0),
        departing_terminal_id: Some(5.0),
        beam: "83 ft".to_owned(),
        class_id: "OLY".to_owned(),
        departed_time: Some(100.0),
        departure_delta: Some(-0.0),
        scheduled_departure_time: Some(120.0),
        gps_delay: Some(GpsDelayDetails {
            confidence: GpsDelayConfidence::High,
            delay_seconds: 12.0,
            explanation: "signals".to_owned(),
            signals: GpsDelaySignals {
                dock_delay_seconds: Some(1.0),
                eta_delay_seconds: None,
                progress: 0.5,
                scheduled_arrival_time: 200.0,
                scheduled_departure_time: 100.0,
            },
            source: GpsDelayDetailsSource::Gps,
        }),
        docked_time: Some(90.0),
        estimated_arrival_time: Some(200.0),
        has_car_deck_restroom: true,
        has_elevator: true,
        has_galley: true,
        has_restroom: true,
        has_wi_fi: true,
        heading: Some(180.0),
        horsepower: 16_000.0,
        id: "22".to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: Some("ada".to_owned()),
            crossing: Some("crossing".to_owned()),
        },
        is_ada_accessible: true,
        is_at_dock: Some(false),
        length: Some("362 ft".to_owned()),
        location: Some(MapPoint {
            latitude: 47.6,
            longitude: -122.3,
        }),
        max_clearance: 15.0,
        mmsi: Some(123_456_789.0),
        name: "Suquamish".to_owned(),
        passenger_capacity: 1_500.0,
        speed: 18.0,
        tall_vehicle_capacity: 60.0,
        vessel_watch_url: "https://example.test/vessel".to_owned(),
        vehicle_capacity: 120.0,
        weight: 4_000.0,
        year_built: 2018.0,
        year_rebuilt: Some(2020.0),
    }
}

/// build one complete generated slot with the selected source-order time
fn slot(time: f64) -> Slot {
    Slot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: Some(time + 1.0),
        cancellation_reason: Some(CancellationReason::Tidal),
        crossing: Some(Crossing {
            arrival_id: "14".to_owned(),
            departure_delta: None,
            departure_id: "5".to_owned(),
            departure_time: time,
            drive_up_capacity: 100.0,
            capacity_report_updated_at: None,
            has_drive_up: true,
            has_reservations: false,
            is_cancelled: false,
            reservable_capacity: 0.0,
            total_capacity: 120.0,
            vessel_id: None,
            vessel_name: None,
        }),
        estimate: Some(CrossingEstimate {
            confidence: Some(ForecastConfidence::High),
            drive_up_capacity: 100.0,
            factors: Some(vec![ForecastFactor {
                detail: "detail".to_owned(),
                impact: ForecastFactorImpact::Higher,
                label: "label".to_owned(),
            }]),
            full_probability: Some(0.25),
            full_risk: Some(ForecastFullRisk::Likely),
            reservable_capacity: Some(0.0),
            route_class: Some(ForecastRouteClass::Standard),
            sample_size: Some(42.0),
            source: Some(ForecastSource::Blended),
        }),
        has_passed: false,
        mate_id: "14".to_owned(),
        time,
        vessel: vessel(),
        vessel_position: Some(0.25),
        tide: Some(SlotTide {
            arrival_station_id: Some("arrive".to_owned()),
            arrival_water_level_m: Some(Some(1.2)),
            lowest_water_level_m: Some(None),
            station_id: "depart".to_owned(),
            water_level_m: Some(1.5),
        }),
        weather: Some(SlotWeather {
            cloud_cover_percent: Some(20.0),
            high_temperature_c: Some(18.0),
            precipitation_mm: Some(0.1),
            temperature_c: Some(16.0),
            wind_gust_kmh: Some(30.0),
            wind_speed_kmh: Some(15.0),
        }),
        wuid: format!("wuid-{time}"),
    }
}

/// build one generated schedule retaining the supplied slot occurrence order
fn schedule(times: &[f64]) -> Schedule {
    Schedule {
        date: "2026-08-26".to_owned(),
        key: "5-14".to_owned(),
        valid_range: Some(ValidRange {
            from: 100.0,
            to: 200.0,
        }),
        slots: times.iter().copied().map(slot).collect(),
        terminal_id: "5".to_owned(),
        mate_id: "14".to_owned(),
        source_updated_at: Some(Some(99.0)),
    }
}

/// record caller-authoritative local projections without doing date arithmetic
struct FakeCalendar {
    trace: Trace,
    binding: u8,
    binding_after_minus: Option<u8>,
    binding_after_plus: Option<u8>,
    minus_result: Result<f64, &'static str>,
    plus_result: Result<f64, &'static str>,
}

impl FakeCalendar {
    /// create one stable projection authority
    fn new(trace: Trace, minus_result: f64, plus_result: f64) -> Self {
        Self {
            trace,
            binding: 7,
            binding_after_minus: None,
            binding_after_plus: None,
            minus_result: Ok(minus_result),
            plus_result: Ok(plus_result),
        }
    }
}

impl ForecastScheduleCalendarProjection for FakeCalendar {
    type Binding = u8;
    type Error = &'static str;

    /// expose the current fake calendar binding
    fn binding(&self) -> Self::Binding {
        self.binding
    }

    /// record an exact local-year projection request
    fn minus_local_years(&mut self, epoch_seconds: f64, years: u32) -> Result<f64, Self::Error> {
        self.trace
            .borrow_mut()
            .push(format!("calendar/minus-years/{epoch_seconds}/{years}"));
        // simulate authority drift only after the operation starts
        if let Some(binding) = self.binding_after_minus {
            self.binding = binding;
        }
        self.minus_result
    }

    /// record an exact local-day projection request
    fn plus_local_days(&mut self, epoch_seconds: f64, days: u32) -> Result<f64, Self::Error> {
        self.trace
            .borrow_mut()
            .push(format!("calendar/plus-days/{epoch_seconds}/{days}"));
        // simulate authority drift only after the operation starts
        if let Some(binding) = self.binding_after_plus {
            self.binding = binding;
        }
        self.plus_result
    }
}

/// return an optional cached terminal without external I/O
struct FakeTerminalCache {
    trace: Trace,
    terminal: Option<&'static str>,
}

impl ForecastTerminalCache for FakeTerminalCache {
    type Terminal = &'static str;

    /// record the exact cache key and preserve a missing value
    fn get_by_index(&mut self, terminal_id: &str) -> Option<Self::Terminal> {
        self.trace
            .borrow_mut()
            .push(format!("terminal/get/{terminal_id}"));
        self.terminal
    }
}

type DatabaseResult<T> = Result<T, ForecastReadDatabaseError<&'static str>>;

/// construct one exact modeled database error
fn database_error(
    source: &'static str,
    parent_sqlstate: Option<&str>,
) -> ForecastReadDatabaseError<&'static str> {
    ForecastReadDatabaseError {
        source,
        parent_sqlstate: parent_sqlstate.map(str::to_owned),
    }
}

/// encode exact binary64 results while normalizing NaN payloads
fn number_token(value: f64) -> String {
    // JavaScript does not expose one contractual NaN payload
    if value.is_nan() {
        return "nan".to_owned();
    }
    format!("x{:016x}", value.to_bits())
}

/// emit the closed numeric and parent-SQLSTATE differential protocol
fn oracle_protocol_lines() -> Vec<String> {
    let summary_cases = [
        ("empty-zero", 0.0, Some(1.0), Some(2.0)),
        ("empty-null-min", 2.0, None, Some(2.0)),
        ("clamp-zero-range", 2.0, Some(10.0), Some(10.0)),
        ("ceil-over-year", 2.0, Some(0.0), Some(31_557_601.0)),
        ("clamp-negative-range", 2.0, Some(2.0), Some(1.0)),
        ("nan-count", f64::NAN, Some(0.0), Some(1.0)),
        ("nan-range", 2.0, Some(f64::NAN), Some(1.0)),
    ];
    let optional_cases = [
        ("exact-parent", Some("42P01")),
        ("other-parent", Some("42P02")),
        ("no-parent", None),
    ];
    let mut lines = Vec::new();
    // retain the TypeScript fixture declaration order
    for (name, total, earliest, latest) in summary_cases {
        let summary = historical_record_summary_from_range(total, earliest, latest);
        lines.push(format!(
            "supported/summary/{name}=history={};total={}",
            number_token(summary.history_years),
            number_token(summary.total_sailings)
        ));
    }
    // retain the modeled parent SQLSTATE fixture order
    for (name, parent_sqlstate) in optional_cases {
        let error = database_error("fixture", parent_sqlstate);
        lines.push(format!(
            "supported/optional/{name}={}",
            u8::from(error.is_missing_optional_table())
        ));
    }
    lines
}

/// match every closed pure TypeScript oracle vector
#[test]
fn closed_oracle_vectors() {
    let lines = oracle_protocol_lines();
    assert_eq!(lines.len(), 10);
    // emit only when the isolated differential checker requests it
    if std::env::var_os("FORECAST_SCHEDULE_READ_PREPARE_EMIT_ORACLE").is_some() {
        println!("forecast schedule read prepare oracle begin");
        // retain one complete fixture per line
        for line in lines {
            println!("{line}");
        }
        println!("forecast schedule read prepare oracle end");
    }
}

/// keep every fake start request and independently supplied terminal result
struct FakeReadPort {
    trace: Trace,
    historical_request: Option<HistoricalCrossingsReadRequest>,
    count_request: Option<RouteHistoryCountReadRequest>,
    minimum_request: Option<RouteHistoryMinimumReadRequest>,
    maximum_request: Option<RouteHistoryMaximumReadRequest>,
    demand_request: Option<DemandEventsReadRequest>,
    calibration_request: Option<ForecastCalibrationsReadRequest>,
    historical_settlement: Option<RequiredHistoricalReadSettlement<i32, &'static str>>,
    demand_result: Option<DatabaseResult<Vec<i32>>>,
    calibration_result: Option<DatabaseResult<Vec<ForecastCalibrationReadValue<&'static str>>>>,
}

impl FakeReadPort {
    /// build one successful inert read port
    fn successful(trace: Trace) -> Self {
        Self {
            trace,
            historical_request: None,
            count_request: None,
            minimum_request: None,
            maximum_request: None,
            demand_request: None,
            calibration_request: None,
            historical_settlement: Some(RequiredHistoricalReadSettlement::Complete(
                RequiredHistoricalReadValues {
                    crossings: vec![10, 20],
                    total_sailings: 2.0,
                    earliest_departure: Some(0.0),
                    latest_departure: Some(31_557_600.0),
                },
            )),
            demand_result: Some(Ok(vec![30])),
            calibration_result: Some(Ok(vec![])),
        }
    }
}

impl ForecastScheduleReadPort for FakeReadPort {
    type Crossing = i32;
    type DemandEvent = i32;
    type CalibrationValue = &'static str;
    type Error = &'static str;
    type HistoricalCrossingsHandle = u8;
    type RouteHistoryCountHandle = u8;
    type RouteHistoryMinimumHandle = u8;
    type RouteHistoryMaximumHandle = u8;
    type DemandEventsHandle = u8;
    type ForecastCalibrationsHandle = u8;

    /// record the crossing start without observing it
    fn start_historical_crossings(
        &mut self,
        request: &HistoricalCrossingsReadRequest,
    ) -> Self::HistoricalCrossingsHandle {
        self.trace.borrow_mut().push("start/crossings".to_owned());
        self.historical_request = Some(request.clone());
        1
    }

    /// record the count start without observing it
    fn start_route_history_count(
        &mut self,
        request: &RouteHistoryCountReadRequest,
    ) -> Self::RouteHistoryCountHandle {
        self.trace.borrow_mut().push("start/count".to_owned());
        self.count_request = Some(request.clone());
        2
    }

    /// record the minimum start without observing it
    fn start_route_history_minimum(
        &mut self,
        request: &RouteHistoryMinimumReadRequest,
    ) -> Self::RouteHistoryMinimumHandle {
        self.trace.borrow_mut().push("start/minimum".to_owned());
        self.minimum_request = Some(request.clone());
        3
    }

    /// record the maximum start without observing it
    fn start_route_history_maximum(
        &mut self,
        request: &RouteHistoryMaximumReadRequest,
    ) -> Self::RouteHistoryMaximumHandle {
        self.trace.borrow_mut().push("start/maximum".to_owned());
        self.maximum_request = Some(request.clone());
        4
    }

    /// settle the fake concurrent group with sibling handler custody retained
    fn settle_required_historical_reads(
        &mut self,
        crossings_handle: Self::HistoricalCrossingsHandle,
        count_handle: Self::RouteHistoryCountHandle,
        minimum_handle: Self::RouteHistoryMinimumHandle,
        maximum_handle: Self::RouteHistoryMaximumHandle,
    ) -> impl Future<Output = RequiredHistoricalReadSettlement<Self::Crossing, Self::Error>> {
        assert_eq!(
            (
                crossings_handle,
                count_handle,
                minimum_handle,
                maximum_handle
            ),
            (1, 2, 3, 4)
        );
        self.trace.borrow_mut().push("settle/history".to_owned());
        ready(
            self.historical_settlement
                .take()
                .expect("historical settlement"),
        )
    }

    /// record the demand-event start and exact inclusive request
    fn start_demand_events(
        &mut self,
        request: &DemandEventsReadRequest,
    ) -> Self::DemandEventsHandle {
        self.trace.borrow_mut().push("start/demand".to_owned());
        self.demand_request = Some(request.clone());
        5
    }

    /// consume the independently configured demand-event result
    fn observe_demand_events(
        &mut self,
        handle: Self::DemandEventsHandle,
    ) -> impl Future<Output = DatabaseResult<Vec<Self::DemandEvent>>> {
        assert_eq!(handle, 5);
        self.trace.borrow_mut().push("observe/demand".to_owned());
        ready(self.demand_result.take().expect("demand result"))
    }

    /// record the calibration start and exact descending request
    fn start_forecast_calibrations(
        &mut self,
        request: &ForecastCalibrationsReadRequest,
    ) -> Self::ForecastCalibrationsHandle {
        self.trace
            .borrow_mut()
            .push("start/calibrations".to_owned());
        self.calibration_request = Some(request.clone());
        6
    }

    /// consume the independently configured calibration result
    fn observe_forecast_calibrations(
        &mut self,
        handle: Self::ForecastCalibrationsHandle,
    ) -> impl Future<Output = DatabaseResult<Vec<ForecastCalibrationReadValue<Self::CalibrationValue>>>>
    {
        assert_eq!(handle, 6);
        self.trace
            .borrow_mut()
            .push("observe/calibrations".to_owned());
        ready(self.calibration_result.take().expect("calibration result"))
    }
}

/// prepare a schedule and settle its required historical group
fn historical_ready(
    trace: &Trace,
    calendar: &mut FakeCalendar,
    port: &mut FakeReadPort,
) -> HistoricalForecastReadsReady<&'static str, u8, i32> {
    let mut cache = FakeTerminalCache {
        trace: trace.clone(),
        terminal: None,
    };
    let prepared =
        prepare_forecast_schedule_read(&schedule(&[300.0, 100.0, 200.0]), calendar, &mut cache)
            .unwrap()
            .unwrap();
    let pending = start_historical_forecast_reads(prepared, port);
    finish(observe_historical_forecast_reads(pending, port)).unwrap()
}

/// prove empty schedules do not touch calendar, cache or read ports
#[test]
fn empty_schedule_is_inert() {
    let trace = Trace::default();
    let mut calendar = FakeCalendar::new(trace.clone(), -1.0, 1.0);
    let mut cache = FakeTerminalCache {
        trace: trace.clone(),
        terminal: Some("terminal"),
    };
    let prepared = prepare_forecast_schedule_read(&schedule(&[]), &mut calendar, &mut cache);
    assert!(prepared.unwrap().is_none());
    assert!(trace.borrow().is_empty());
}

/// prove source-order boundaries and nullable terminal cache semantics
#[test]
fn preparation_uses_first_and_last_occurrences() {
    let trace = Trace::default();
    let mut calendar = FakeCalendar::new(trace.clone(), -7.0, 999.0);
    let mut cache = FakeTerminalCache {
        trace: trace.clone(),
        terminal: None,
    };
    let prepared = prepare_forecast_schedule_read(
        &schedule(&[300.0, 100.0, 200.0]),
        &mut calendar,
        &mut cache,
    )
    .unwrap()
    .unwrap();
    assert_eq!(prepared.start_time(), -7.0);
    assert_eq!(prepared.last_slot_time(), 200.0);
    assert_eq!(prepared.terminal(), None);
    assert_eq!(*prepared.calendar_binding(), 7);
    assert_eq!(
        *trace.borrow(),
        ["calendar/minus-years/300/2", "terminal/get/5"]
    );
}

/// prove a changed calendar authority fails before terminal lookup
#[test]
fn preparation_rejects_calendar_binding_drift() {
    let trace = Trace::default();
    let mut calendar = FakeCalendar::new(trace.clone(), -7.0, 999.0);
    calendar.binding_after_minus = Some(8);
    let mut cache = FakeTerminalCache {
        trace: trace.clone(),
        terminal: Some("terminal"),
    };
    let result = prepare_forecast_schedule_read(&schedule(&[300.0]), &mut calendar, &mut cache);
    assert_eq!(
        result,
        Err(ForecastSchedulePrepareError::CalendarBindingChanged)
    );
    assert_eq!(*trace.borrow(), ["calendar/minus-years/300/2"]);
}

/// prove all four starts precede one fail-fast concurrent settlement
#[test]
fn historical_fanout_exposes_first_settled_rejection() {
    let trace = Trace::default();
    let mut calendar = FakeCalendar::new(trace.clone(), -7.0, 999.0);
    let mut cache = FakeTerminalCache {
        trace: trace.clone(),
        terminal: None,
    };
    let prepared = prepare_forecast_schedule_read(&schedule(&[300.0]), &mut calendar, &mut cache)
        .unwrap()
        .unwrap();
    let mut port = FakeReadPort::successful(trace.clone());
    port.historical_settlement = Some(RequiredHistoricalReadSettlement::FirstFailure(
        RequiredHistoricalReadFirstFailure {
            first_observed: RequiredHistoricalReadFailure::Maximum(database_error(
                "maximum failed first",
                None,
            )),
            remaining_custody: RemainingHistoricalReadCustody::PortSettlementHandlers,
        },
    ));
    let pending = start_historical_forecast_reads(prepared, &mut port);
    let error = finish(observe_historical_forecast_reads(pending, &mut port)).unwrap_err();
    assert_eq!(
        error,
        RequiredHistoricalReadFirstFailure {
            first_observed: RequiredHistoricalReadFailure::Maximum(database_error(
                "maximum failed first",
                None,
            )),
            remaining_custody: RemainingHistoricalReadCustody::PortSettlementHandlers,
        }
    );
    assert_eq!(
        &trace.borrow()[2..],
        [
            "start/crossings",
            "start/count",
            "start/minimum",
            "start/maximum",
            "settle/history",
        ]
    );
    assert!(port.demand_request.is_none());
}

/// prove exact history empty, ceil, clamp and NaN behavior
#[test]
fn historical_summary_matches_typescript_numeric_guards() {
    assert_eq!(
        historical_record_summary_from_range(0.0, Some(1.0), Some(2.0)),
        HistoricalRecordSummary {
            history_years: 0.0,
            total_sailings: 0.0,
        }
    );
    assert_eq!(
        historical_record_summary_from_range(2.0, None, Some(2.0)),
        HistoricalRecordSummary {
            history_years: 0.0,
            total_sailings: 2.0,
        }
    );
    assert_eq!(
        historical_record_summary_from_range(2.0, Some(10.0), Some(10.0)),
        HistoricalRecordSummary {
            history_years: 1.0,
            total_sailings: 2.0,
        }
    );
    assert_eq!(
        historical_record_summary_from_range(2.0, Some(0.0), Some(31_557_601.0)),
        HistoricalRecordSummary {
            history_years: 2.0,
            total_sailings: 2.0,
        }
    );
    let nan_count = historical_record_summary_from_range(f64::NAN, Some(0.0), Some(1.0));
    assert_eq!(nan_count.history_years, 0.0);
    assert!(nan_count.total_sailings.is_nan());
    let nan_range = historical_record_summary_from_range(2.0, Some(f64::NAN), Some(1.0));
    assert!(nan_range.history_years.is_nan());
}

/// prove staged success preserves requests, rows, ties and first calibration occurrence
#[test]
fn successful_stages_preserve_exact_order_and_bounds() {
    let trace = Trace::default();
    let mut calendar = FakeCalendar::new(trace.clone(), -7.0, 999.0);
    let mut port = FakeReadPort::successful(trace.clone());
    port.calibration_result = Some(Ok(vec![
        ForecastCalibrationReadValue {
            daypart: ForecastCalibrationDaypart::Morning,
            year: 2026,
            value: "newest-first",
        },
        ForecastCalibrationReadValue {
            daypart: ForecastCalibrationDaypart::Morning,
            year: 2026,
            value: "same-year-second",
        },
        ForecastCalibrationReadValue {
            daypart: ForecastCalibrationDaypart::Evening,
            year: 2025,
            value: "older-evening",
        },
    ]));
    let historical = historical_ready(&trace, &mut calendar, &mut port);
    let demand_pending = start_demand_events_read(historical, &mut calendar, &mut port).unwrap();
    let demand = finish(observe_demand_events_read(demand_pending, &mut port)).unwrap();
    let calibration_pending = start_forecast_calibrations_read(demand, &mut port);
    let ready = finish(observe_forecast_calibrations_read(
        calibration_pending,
        &mut port,
    ))
    .unwrap();
    assert_eq!(ready.terminal, None);
    assert_eq!(ready.crossings, [10, 20]);
    assert_eq!(ready.demand_events, [30]);
    assert!(ready.diagnostics.is_empty());
    assert_eq!(
        ready
            .calibration_by_daypart
            .get(&ForecastCalibrationDaypart::Morning)
            .unwrap()
            .value,
        "newest-first"
    );
    assert_eq!(
        ready
            .calibration_by_daypart
            .get(&ForecastCalibrationDaypart::Evening)
            .unwrap()
            .value,
        "older-evening"
    );
    assert_eq!(
        port.historical_request,
        Some(HistoricalCrossingsReadRequest {
            route: ForecastRouteReadKey {
                departure_id: "5".to_owned(),
                arrival_id: "14".to_owned(),
            },
            departure_time_gte: -7.0,
        })
    );
    assert_eq!(
        port.demand_request,
        Some(DemandEventsReadRequest {
            starts_at_gte: -7.0,
            starts_at_lte: 999.0,
        })
    );
    assert_eq!(
        port.calibration_request.unwrap().order,
        ForecastCalibrationReadOrder::YearDescending
    );
    assert_eq!(
        *trace.borrow(),
        [
            "calendar/minus-years/300/2",
            "terminal/get/5",
            "start/crossings",
            "start/count",
            "start/minimum",
            "start/maximum",
            "settle/history",
            "calendar/plus-days/200/1",
            "start/demand",
            "observe/demand",
            "start/calibrations",
            "observe/calibrations",
        ]
    );
}

/// prove only exact parent missing-table errors produce distinct empty diagnostics
#[test]
fn exact_parent_missing_table_errors_are_optional() {
    let trace = Trace::default();
    let mut calendar = FakeCalendar::new(trace.clone(), -7.0, 999.0);
    let mut port = FakeReadPort::successful(trace.clone());
    port.demand_result = Some(Err(database_error("demand missing", Some("42P01"))));
    port.calibration_result = Some(Err(database_error("calibration missing", Some("42P01"))));
    let historical = historical_ready(&trace, &mut calendar, &mut port);
    let demand_pending = start_demand_events_read(historical, &mut calendar, &mut port).unwrap();
    let demand = finish(observe_demand_events_read(demand_pending, &mut port)).unwrap();
    assert!(demand.demand_events.is_empty());
    let calibration_pending = start_forecast_calibrations_read(demand, &mut port);
    let ready = finish(observe_forecast_calibrations_read(
        calibration_pending,
        &mut port,
    ))
    .unwrap();
    assert!(ready.calibration_by_daypart.is_empty());
    assert_eq!(
        ready.diagnostics,
        [
            OptionalForecastReadDiagnostic::DemandEventsTableMissing,
            OptionalForecastReadDiagnostic::ForecastCalibrationsTableMissing,
        ]
    );
}

/// prove non-parent and nonexact failures stop before calibration start
#[test]
fn other_demand_errors_fail_closed_without_calibration() {
    let trace = Trace::default();
    let mut calendar = FakeCalendar::new(trace.clone(), -7.0, 999.0);
    let mut port = FakeReadPort::successful(trace.clone());
    port.demand_result = Some(Err(database_error("message mentions 42P01", Some("42P02"))));
    let historical = historical_ready(&trace, &mut calendar, &mut port);
    let demand_pending = start_demand_events_read(historical, &mut calendar, &mut port).unwrap();
    let error = finish(observe_demand_events_read(demand_pending, &mut port)).unwrap_err();
    assert_eq!(
        error,
        database_error("message mentions 42P01", Some("42P02"))
    );
    assert!(port.calibration_request.is_none());
    assert!(
        !trace
            .borrow()
            .iter()
            .any(|entry| entry == "start/calibrations")
    );
}

/// prove calibration order drift and nonoptional failures are never repaired
#[test]
fn calibration_failures_do_not_sort_or_fallback() {
    let trace = Trace::default();
    let mut calendar = FakeCalendar::new(trace.clone(), -7.0, 999.0);
    let mut port = FakeReadPort::successful(trace.clone());
    port.calibration_result = Some(Ok(vec![
        ForecastCalibrationReadValue {
            daypart: ForecastCalibrationDaypart::All,
            year: 2025,
            value: "older",
        },
        ForecastCalibrationReadValue {
            daypart: ForecastCalibrationDaypart::All,
            year: 2026,
            value: "ascending",
        },
    ]));
    let historical = historical_ready(&trace, &mut calendar, &mut port);
    let demand_pending = start_demand_events_read(historical, &mut calendar, &mut port).unwrap();
    let demand = finish(observe_demand_events_read(demand_pending, &mut port)).unwrap();
    let calibration_pending = start_forecast_calibrations_read(demand, &mut port);
    let error = finish(observe_forecast_calibrations_read(
        calibration_pending,
        &mut port,
    ))
    .unwrap_err();
    assert_eq!(
        error,
        ForecastCalibrationsReadError::YearOrder {
            index: 1,
            previous_year: 2025,
            observed_year: 2026,
        }
    );

    let trace = Trace::default();
    let mut calendar = FakeCalendar::new(trace.clone(), -7.0, 999.0);
    let mut port = FakeReadPort::successful(trace.clone());
    port.calibration_result = Some(Err(database_error("permission denied", Some("42501"))));
    let historical = historical_ready(&trace, &mut calendar, &mut port);
    let demand_pending = start_demand_events_read(historical, &mut calendar, &mut port).unwrap();
    let demand = finish(observe_demand_events_read(demand_pending, &mut port)).unwrap();
    let calibration_pending = start_forecast_calibrations_read(demand, &mut port);
    let error = finish(observe_forecast_calibrations_read(
        calibration_pending,
        &mut port,
    ))
    .unwrap_err();
    assert_eq!(
        error,
        ForecastCalibrationsReadError::Database(database_error("permission denied", Some("42501")))
    );
}

/// prove the later local-day projection must retain the held binding
#[test]
fn demand_bound_rejects_calendar_binding_drift() {
    let trace = Trace::default();
    let mut calendar = FakeCalendar::new(trace.clone(), -7.0, 999.0);
    let mut port = FakeReadPort::successful(trace.clone());
    let historical = historical_ready(&trace, &mut calendar, &mut port);
    calendar.binding_after_plus = Some(8);
    let error = start_demand_events_read(historical, &mut calendar, &mut port).unwrap_err();
    assert_eq!(error, DemandEventsStartError::CalendarBindingChanged);
    assert!(port.demand_request.is_none());
}
