// verify one route read keeps source order, exact crossings and typed failures

use std::{
    cell::RefCell,
    collections::BTreeSet,
    future::Future,
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use crate::{
    contract::{
        CancellationReason, Crossing, GpsDelayConfidence, GpsDelayDetails, GpsDelayDetailsSource,
        GpsDelaySignals, MapPoint, Schedule, Slot, ValidRange, Vessel, VesselInfo,
    },
    jobs::{
        forecast_historical_candidates::ForecastLocalDate,
        forecast_historical_sample_preparation::{
            ForecastHistoricalAuditId, ForecastHistoricalComparableObservation,
            ForecastHistoricalRawCapacities,
        },
        forecast_schedule_read_prepare::{
            ForecastCalibrationDaypart, ForecastCalibrationReadValue, ForecastReadDatabaseError,
            ForecastRouteReadKey, ForecastScheduleCalendarProjection, ForecastScheduleMetadata,
            ForecastScheduleReadPort, ForecastTerminalCache, HistoricalCrossingsReadRequest,
            OptionalForecastReadDiagnostic, RemainingHistoricalReadCustody,
            RequiredHistoricalReadFailure, RequiredHistoricalReadFirstFailure,
            RequiredHistoricalReadSettlement, RequiredHistoricalReadValues,
            RouteHistoryCountReadRequest, RouteHistoryMaximumReadRequest,
            RouteHistoryMinimumReadRequest,
        },
        forecast_worker_input::ForecastWorkerRawRouteId,
        forecast_worker_route_reads::{
            ForecastWorkerRouteEnrichmentPort, ForecastWorkerRouteObservationsPort,
            ForecastWorkerRouteReadError, read_forecast_worker_route,
        },
    },
};

type Trace = Rc<RefCell<Vec<String>>>;

/// force one real suspension before returning an owned in-memory result
struct OnePending<T> {
    output: Option<T>,
    pending_polls: Rc<RefCell<usize>>,
    suspend: bool,
}

impl<T> OnePending<T> {
    /// hold one output behind an observable pending poll
    fn new(output: T, pending_polls: Rc<RefCell<usize>>) -> Self {
        Self {
            output: Some(output),
            pending_polls,
            suspend: true,
        }
    }
}

impl<T: Unpin> Future for OnePending<T> {
    type Output = T;

    /// suspend once and then return the exact held output
    fn poll(self: std::pin::Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        // the first poll proves the caller cannot assume immediate settlement
        if this.suspend {
            this.suspend = false;
            *this.pending_polls.borrow_mut() += 1;
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        Poll::Ready(this.output.take().expect("one pending output"))
    }
}

/// poll one in-memory future to completion without installing an async runtime
fn finish<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    // bounded fixture futures wake and complete after at most one suspension per stage
    for _ in 0..16 {
        // preserve each real Pending transition instead of assuming immediate readiness
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
    }
    panic!("in-memory forecast route read did not settle")
}

/// build one generated vessel required by the schedule contract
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

/// build one generated slot retaining only the boundary time used by preparation
fn slot(time: f64) -> Slot {
    Slot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: Some(time + 1.0),
        cancellation_reason: Some(CancellationReason::Tidal),
        crossing: None,
        estimate: None,
        has_passed: false,
        mate_id: "14".to_owned(),
        time,
        vessel: vessel(),
        vessel_position: None,
        tide: None,
        weather: None,
        wuid: format!("wuid-{time}"),
    }
}

/// build one generated schedule with source-order boundary slots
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

/// build one canonical crossing returned by the required historical read
fn crossing(time: f64) -> Crossing {
    Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: None,
        departure_id: "5".to_owned(),
        departure_time: time,
        drive_up_capacity: 100.0 + time,
        capacity_report_updated_at: None,
        has_drive_up: true,
        has_reservations: true,
        is_cancelled: false,
        reservable_capacity: 10.0,
        total_capacity: 120.0 + time,
        vessel_id: None,
        vessel_name: None,
    }
}

/// project fixed caller-authoritative bounds and expose every binding check
struct Calendar {
    trace: Trace,
}

impl ForecastScheduleCalendarProjection for Calendar {
    type Binding = u8;
    type Error = &'static str;

    /// identify the stable fixture authority
    fn binding(&self) -> Self::Binding {
        self.trace.borrow_mut().push("binding".to_owned());
        7
    }

    /// return the held lower bound without introducing calendar arithmetic
    fn minus_local_years(&mut self, epoch_seconds: f64, years: u32) -> Result<f64, Self::Error> {
        assert_eq!((epoch_seconds, years), (1_000.0, 2));
        self.trace.borrow_mut().push("minus".to_owned());
        Ok(-20.0)
    }

    /// return the held inclusive demand upper bound
    fn plus_local_days(&mut self, epoch_seconds: f64, days: u32) -> Result<f64, Self::Error> {
        assert_eq!((epoch_seconds, days), (2_000.0, 1));
        self.trace.borrow_mut().push("plus".to_owned());
        Ok(3_000.0)
    }
}

/// return one held terminal without creating another lookup path
struct TerminalCache {
    trace: Trace,
}

impl ForecastTerminalCache for TerminalCache {
    type Terminal = String;

    /// return the fixture terminal for the exact schedule route
    fn get_by_index(&mut self, terminal_id: &str) -> Option<Self::Terminal> {
        assert_eq!(terminal_id, "5");
        self.trace.borrow_mut().push("terminal".to_owned());
        Some("terminal-5".to_owned())
    }
}

/// select the first terminal failure exposed by one fake read phase
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Failure {
    None,
    Historical,
    Demand,
    Calibrations,
}

/// expose all route reads as separately started handles over held fixture values
struct ReadPort {
    trace: Trace,
    pending_polls: Rc<RefCell<usize>>,
    failure: Failure,
    optional_demand_missing: bool,
    optional_calibrations_missing: bool,
    crossings: Vec<Crossing>,
}

impl ReadPort {
    /// construct one successful read port with two stable crossing occurrences
    fn new(trace: Trace, pending_polls: Rc<RefCell<usize>>) -> Self {
        Self {
            trace,
            pending_polls,
            failure: Failure::None,
            optional_demand_missing: false,
            optional_calibrations_missing: false,
            crossings: vec![crossing(10.0), crossing(20.0)],
        }
    }

    /// create one exact modeled database failure
    fn database_error(sqlstate: Option<&str>) -> ForecastReadDatabaseError<&'static str> {
        ForecastReadDatabaseError {
            source: "database failed",
            parent_sqlstate: sqlstate.map(str::to_owned),
        }
    }
}

impl ForecastScheduleReadPort for ReadPort {
    type Crossing = Crossing;
    type DemandEvent = String;
    type CalibrationValue = Option<f64>;
    type Error = &'static str;
    type HistoricalCrossingsHandle = &'static str;
    type RouteHistoryCountHandle = &'static str;
    type RouteHistoryMinimumHandle = &'static str;
    type RouteHistoryMaximumHandle = &'static str;
    type DemandEventsHandle = &'static str;
    type ForecastCalibrationsHandle = &'static str;

    /// start the crossing read with the exact route and projected lower bound
    fn start_historical_crossings(
        &mut self,
        request: &HistoricalCrossingsReadRequest,
    ) -> Self::HistoricalCrossingsHandle {
        assert_eq!(request.route, route());
        assert_eq!(request.departure_time_gte, -20.0);
        self.trace.borrow_mut().push("start crossings".to_owned());
        "crossings"
    }

    /// start the independent count read
    fn start_route_history_count(
        &mut self,
        request: &RouteHistoryCountReadRequest,
    ) -> Self::RouteHistoryCountHandle {
        assert_eq!(request.route, route());
        self.trace.borrow_mut().push("start count".to_owned());
        "count"
    }

    /// start the independent minimum read
    fn start_route_history_minimum(
        &mut self,
        request: &RouteHistoryMinimumReadRequest,
    ) -> Self::RouteHistoryMinimumHandle {
        assert_eq!(request.route, route());
        self.trace.borrow_mut().push("start minimum".to_owned());
        "minimum"
    }

    /// start the independent maximum read
    fn start_route_history_maximum(
        &mut self,
        request: &RouteHistoryMaximumReadRequest,
    ) -> Self::RouteHistoryMaximumHandle {
        assert_eq!(request.route, route());
        self.trace.borrow_mut().push("start maximum".to_owned());
        "maximum"
    }

    /// settle all four handles through one port-owned operation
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
            ("crossings", "count", "minimum", "maximum")
        );
        self.trace.borrow_mut().push("settle history".to_owned());
        // the first failed required result owns the exact sibling-custody marker
        if self.failure == Failure::Historical {
            return OnePending::new(
                RequiredHistoricalReadSettlement::FirstFailure(
                    RequiredHistoricalReadFirstFailure {
                        first_observed: RequiredHistoricalReadFailure::Count(Self::database_error(
                            None,
                        )),
                        remaining_custody: RemainingHistoricalReadCustody::PortSettlementHandlers,
                    },
                ),
                self.pending_polls.clone(),
            );
        }
        OnePending::new(
            RequiredHistoricalReadSettlement::Complete(RequiredHistoricalReadValues {
                crossings: std::mem::take(&mut self.crossings),
                total_sailings: 2.0,
                earliest_departure: Some(10.0),
                latest_departure: Some(20.0),
            }),
            self.pending_polls.clone(),
        )
    }

    /// start demand only after the required historical group settles
    fn start_demand_events(
        &mut self,
        request: &crate::jobs::forecast_schedule_read_prepare::DemandEventsReadRequest,
    ) -> Self::DemandEventsHandle {
        assert_eq!(
            (request.starts_at_gte, request.starts_at_lte),
            (-20.0, 3_000.0)
        );
        self.trace.borrow_mut().push("start demand".to_owned());
        "demand"
    }

    /// return success, exact optional absence or a required demand failure
    fn observe_demand_events(
        &mut self,
        handle: Self::DemandEventsHandle,
    ) -> impl Future<Output = Result<Vec<Self::DemandEvent>, ForecastReadDatabaseError<Self::Error>>>
    {
        assert_eq!(handle, "demand");
        self.trace.borrow_mut().push("observe demand".to_owned());
        // a required database error must stop the route
        if self.failure == Failure::Demand {
            return OnePending::new(Err(Self::database_error(None)), self.pending_polls.clone());
        }
        // only exact missing-table SQLSTATE is optional
        if self.optional_demand_missing {
            return OnePending::new(
                Err(Self::database_error(Some("42P01"))),
                self.pending_polls.clone(),
            );
        }
        OnePending::new(Ok(vec!["event".to_owned()]), self.pending_polls.clone())
    }

    /// start descending calibrations only after demand reaches a terminal result
    fn start_forecast_calibrations(
        &mut self,
        request: &crate::jobs::forecast_schedule_read_prepare::ForecastCalibrationsReadRequest,
    ) -> Self::ForecastCalibrationsHandle {
        assert_eq!(request.route, route());
        self.trace
            .borrow_mut()
            .push("start calibrations".to_owned());
        "calibrations"
    }

    /// return success, exact optional absence or a required calibration failure
    fn observe_forecast_calibrations(
        &mut self,
        handle: Self::ForecastCalibrationsHandle,
    ) -> impl Future<
        Output = Result<
            Vec<ForecastCalibrationReadValue<Self::CalibrationValue>>,
            ForecastReadDatabaseError<Self::Error>,
        >,
    > {
        assert_eq!(handle, "calibrations");
        self.trace
            .borrow_mut()
            .push("observe calibrations".to_owned());
        // a required database error must stop enrichment
        if self.failure == Failure::Calibrations {
            return OnePending::new(Err(Self::database_error(None)), self.pending_polls.clone());
        }
        // only exact missing-table SQLSTATE is optional
        if self.optional_calibrations_missing {
            return OnePending::new(
                Err(Self::database_error(Some("42P01"))),
                self.pending_polls.clone(),
            );
        }
        OnePending::new(
            Ok(vec![ForecastCalibrationReadValue {
                daypart: ForecastCalibrationDaypart::Morning,
                year: 2026,
                value: Some(1.25),
            }]),
            self.pending_polls.clone(),
        )
    }
}

/// expose held holiday and raw occurrence inputs without cloning canonical crossings
struct Enrichment {
    trace: Trace,
    pending_polls: Rc<RefCell<usize>>,
    holiday_failure: bool,
    observation_failure: Option<usize>,
    expected_crossings: *const Crossing,
}

impl ForecastWorkerRouteObservationsPort for Enrichment {
    type Error = &'static str;

    /// retain the optional diagnostic at the phase where it became visible
    fn record_optional_read_diagnostic(&mut self, diagnostic: OptionalForecastReadDiagnostic) {
        let label = match diagnostic {
            OptionalForecastReadDiagnostic::DemandEventsTableMissing => "diagnostic demand",
            OptionalForecastReadDiagnostic::ForecastCalibrationsTableMissing => {
                "diagnostic calibrations"
            }
        };
        self.trace.borrow_mut().push(label.to_owned());
    }

    /// bind raw ID and nullable capacity shapes to the exact canonical occurrence
    fn read_historical_observation(
        &mut self,
        index: usize,
        exact_crossing: &Crossing,
    ) -> Result<ForecastHistoricalComparableObservation, Self::Error> {
        // each reference must point into the same ready crossing allocation
        assert_eq!(
            exact_crossing as *const Crossing,
            self.expected_crossings.wrapping_add(index)
        );
        self.trace.borrow_mut().push(format!("observation {index}"));
        // report the exact failed occurrence without returning a partial bundle
        if self.observation_failure == Some(index) {
            return Err("observation failed");
        }
        Ok(ForecastHistoricalComparableObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            audit_id: ForecastHistoricalAuditId::Number(index as f64),
            capacities: ForecastHistoricalRawCapacities {
                drive_up_capacity: Some(exact_crossing.drive_up_capacity),
                reservable_capacity: Some(exact_crossing.reservable_capacity),
                total_capacity: Some(exact_crossing.total_capacity),
            },
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        })
    }
}

impl ForecastWorkerRouteEnrichmentPort for Enrichment {
    /// return one held date for the exact ready crossing allocation
    fn read_holidays<'a, S>(
        &'a mut self,
        exact_schedule: &'a S,
        crossings: &'a [Crossing],
    ) -> impl Future<Output = Result<BTreeSet<ForecastLocalDate>, Self::Error>> + 'a
    where
        S: ForecastScheduleMetadata + ?Sized + 'a,
    {
        assert_eq!(exact_schedule.key(), "5-14");
        assert_eq!(crossings.as_ptr(), self.expected_crossings);
        self.trace.borrow_mut().push("holidays".to_owned());
        // the holiday error remains distinct from later raw occurrence reads
        let result = if self.holiday_failure {
            Err("holidays failed")
        } else {
            Ok([ForecastLocalDate::new(2026, 12, 25).unwrap()]
                .into_iter()
                .collect())
        };
        OnePending::new(result, self.pending_polls.clone())
    }
}

/// construct the immutable route key used by every port assertion
fn route() -> ForecastRouteReadKey {
    ForecastRouteReadKey {
        departure_id: "5".to_owned(),
        arrival_id: "14".to_owned(),
    }
}

/// construct all held authorities and preserve the original crossing allocation pointer
fn authorities(
    trace: Trace,
) -> (
    Calendar,
    TerminalCache,
    ReadPort,
    Enrichment,
    Rc<RefCell<usize>>,
) {
    let pending_polls = Rc::new(RefCell::new(0));
    let port = ReadPort::new(trace.clone(), pending_polls.clone());
    let expected_crossings = port.crossings.as_ptr();
    (
        Calendar {
            trace: trace.clone(),
        },
        TerminalCache {
            trace: trace.clone(),
        },
        port,
        Enrichment {
            trace,
            pending_polls: pending_polls.clone(),
            holiday_failure: false,
            observation_failure: None,
            expected_crossings,
        },
        pending_polls,
    )
}

/// preserve required source order and emit each optional diagnostic at its settled transition
#[test]
fn reads_and_enriches_one_route_in_source_order() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let (mut calendar, mut cache, mut port, mut enrichment, pending_polls) =
        authorities(trace.clone());
    port.optional_demand_missing = true;
    port.optional_calibrations_missing = true;

    let ready = finish(read_forecast_worker_route(
        &schedule(&[1_000.0, 2_000.0]),
        &mut calendar,
        &mut cache,
        &mut port,
        &mut enrichment,
    ))
    .unwrap()
    .unwrap();

    assert_eq!(ready.reads.terminal.as_deref(), Some("terminal-5"));
    assert_eq!(ready.reads.crossings.len(), 2);
    assert!(ready.reads.demand_events.is_empty());
    assert!(ready.reads.calibration_by_daypart.is_empty());
    assert_eq!(ready.observations.len(), 2);
    assert_eq!(*pending_polls.borrow(), 4);
    assert!(
        ready
            .holidays
            .contains(&ForecastLocalDate::new(2026, 12, 25).unwrap())
    );
    assert_eq!(
        trace.borrow().as_slice(),
        [
            "binding",
            "minus",
            "binding",
            "terminal",
            "start crossings",
            "start count",
            "start minimum",
            "start maximum",
            "settle history",
            "binding",
            "plus",
            "binding",
            "start demand",
            "observe demand",
            "diagnostic demand",
            "start calibrations",
            "observe calibrations",
            "diagnostic calibrations",
            "holidays",
            "observation 0",
            "observation 1",
        ]
    );
}

/// return empty before touching any calendar, cache, read or enrichment authority
#[test]
fn empty_schedule_has_no_authority_effects() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let (mut calendar, mut cache, mut port, mut enrichment, _pending_polls) =
        authorities(trace.clone());

    let result = finish(read_forecast_worker_route(
        &schedule(&[]),
        &mut calendar,
        &mut cache,
        &mut port,
        &mut enrichment,
    ));

    assert!(matches!(result, Ok(None)));
    assert!(trace.borrow().is_empty());
}

/// stop after the one concurrent required-history settlement failure
#[test]
fn historical_failure_keeps_first_failure_and_sibling_custody() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let (mut calendar, mut cache, mut port, mut enrichment, _pending_polls) =
        authorities(trace.clone());
    port.failure = Failure::Historical;

    let result = finish(read_forecast_worker_route(
        &schedule(&[1_000.0, 2_000.0]),
        &mut calendar,
        &mut cache,
        &mut port,
        &mut enrichment,
    ));

    assert!(matches!(
        result,
        Err(ForecastWorkerRouteReadError::Historical(
            RequiredHistoricalReadFirstFailure {
                first_observed: RequiredHistoricalReadFailure::Count(_),
                remaining_custody: RemainingHistoricalReadCustody::PortSettlementHandlers,
            }
        ))
    ));
    assert_eq!(
        trace.borrow().last().map(String::as_str),
        Some("settle history")
    );
}

/// stop a required demand failure before calibration start or enrichment
#[test]
fn demand_failure_remains_typed_and_terminal() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let (mut calendar, mut cache, mut port, mut enrichment, _pending_polls) =
        authorities(trace.clone());
    port.failure = Failure::Demand;

    let result = finish(read_forecast_worker_route(
        &schedule(&[1_000.0, 2_000.0]),
        &mut calendar,
        &mut cache,
        &mut port,
        &mut enrichment,
    ));

    assert!(matches!(
        result,
        Err(ForecastWorkerRouteReadError::Demand(_))
    ));
    assert_eq!(
        trace.borrow().last().map(String::as_str),
        Some("observe demand")
    );
}

/// emit settled demand diagnostics before a later required calibration failure
#[test]
fn calibration_failure_preserves_earlier_diagnostic_timing() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let (mut calendar, mut cache, mut port, mut enrichment, _pending_polls) =
        authorities(trace.clone());
    port.optional_demand_missing = true;
    port.failure = Failure::Calibrations;

    let result = finish(read_forecast_worker_route(
        &schedule(&[1_000.0, 2_000.0]),
        &mut calendar,
        &mut cache,
        &mut port,
        &mut enrichment,
    ));

    assert!(matches!(
        result,
        Err(ForecastWorkerRouteReadError::Calibrations(_))
    ));
    assert_eq!(
        &trace.borrow()[trace.borrow().len() - 3..],
        [
            "diagnostic demand",
            "start calibrations",
            "observe calibrations"
        ]
    );
}

/// keep holiday acquisition failure distinct and skip every raw occurrence read
#[test]
fn holiday_failure_stops_before_observations() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let (mut calendar, mut cache, mut port, mut enrichment, _pending_polls) =
        authorities(trace.clone());
    enrichment.holiday_failure = true;

    let result = finish(read_forecast_worker_route(
        &schedule(&[1_000.0, 2_000.0]),
        &mut calendar,
        &mut cache,
        &mut port,
        &mut enrichment,
    ));

    assert_eq!(
        result.unwrap_err(),
        ForecastWorkerRouteReadError::Holidays("holidays failed")
    );
    assert_eq!(trace.borrow().last().map(String::as_str), Some("holidays"));
}

/// report the exact raw occurrence failure and withhold a partial ready bundle
#[test]
fn observation_failure_reports_source_index() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let (mut calendar, mut cache, mut port, mut enrichment, _pending_polls) =
        authorities(trace.clone());
    enrichment.observation_failure = Some(1);

    let result = finish(read_forecast_worker_route(
        &schedule(&[1_000.0, 2_000.0]),
        &mut calendar,
        &mut cache,
        &mut port,
        &mut enrichment,
    ));

    assert_eq!(
        result.unwrap_err(),
        ForecastWorkerRouteReadError::HistoricalObservation {
            index: 1,
            source: "observation failed",
        }
    );
    assert_eq!(
        trace.borrow().last().map(String::as_str),
        Some("observation 1")
    );
}
