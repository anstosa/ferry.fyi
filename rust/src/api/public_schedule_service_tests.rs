use super::*;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    convert::Infallible,
    future::{Future, ready},
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use crate::{
    contract::{Schedule, Slot, Vessel, VesselInfo},
    jobs::{
        forecast_exact_async_custody::{
            ExactForecastLiveSchedule, ExactForecastLiveScheduleHandle,
        },
        forecast_public_named_zone::{
            PublicForecastNamedZoneError, ReviewedPublicForecastNamedZones,
        },
        forecast_public_wait::PublicForecastTimeout,
        forecast_worker_input::{
            ForecastCapacityReportingStartedAtObservation, ForecastWorkerCrossingIdentity,
            ForecastWorkerPrivateCrossingObservation, ForecastWorkerRawRouteId,
        },
    },
};

const NOW: f64 = 1_795_521_600_000.0;
/// Share historical query evidence without repeating its nested owner-loop type.
type HistoricalQueryTrace = Rc<RefCell<Vec<(String, String, f64, f64)>>>;

const INPUT: PublicScheduleInput<'static> = PublicScheduleInput {
    arriving_id: "14",
    date: "2026-11-24",
    departing_id: "5",
};

#[derive(Clone, Default)]
struct Handles {
    cache: Rc<RefCell<HashMap<String, ExactForecastLiveScheduleHandle>>>,
    cache_reads: Rc<Cell<usize>>,
    history_queries: HistoricalQueryTrace,
    core_reads: Rc<Cell<usize>>,
    live_work: Rc<RefCell<Option<PublicLiveScheduleWork>>>,
    live_trace: Rc<RefCell<Vec<(String, String, String)>>>,
    timeout: Rc<RefCell<Option<PublicForecastTimeout>>>,
    timer_delay: Rc<Cell<Option<u64>>>,
    forecast_launches: Rc<Cell<usize>>,
    forecast_worker: Rc<RefCell<Option<PublicForecastWorkerStart>>>,
    timer_starts: Rc<Cell<usize>>,
}

struct Port {
    handles: Handles,
    now: f64,
    core_ready: bool,
    named: ReviewedPublicForecastNamedZones,
}

impl Port {
    /// Create one deterministic owner-loop fixture with externally observable worker tokens.
    fn new() -> (Self, Handles) {
        let handles = Handles::default();
        (
            Self {
                handles: handles.clone(),
                now: NOW,
                core_ready: true,
                named: ReviewedPublicForecastNamedZones,
            },
            handles,
        )
    }
}

impl PublicScheduleCachePort for Port {
    type LiveHandle = ExactForecastLiveScheduleHandle;
    type LiveSnapshot = String;

    /// Record exact generated keys and return the original cache object identity.
    fn cached_schedule(&mut self, key: &str) -> Option<ExactForecastLiveScheduleHandle> {
        self.handles
            .cache_reads
            .set(self.handles.cache_reads.get() + 1);
        self.handles.cache.borrow().get(key).cloned()
    }

    /// Project only the key needed by the service protocol.
    fn project_live_schedule(
        &mut self,
        original: &ExactForecastLiveScheduleHandle,
    ) -> Self::LiveSnapshot {
        original.read(|value| value.schedule.key.clone())
    }

    /// Return the held Luxon clock replacement.
    fn now_milliseconds(&mut self) -> f64 {
        self.now
    }
}

impl PublicScheduleHistoricalPort for Port {
    type Error = Infallible;

    /// Record direction and half-open service-day bounds without a database.
    fn read_ordered_public_crossings<'a>(
        &'a mut self,
        query: PublicScheduleHistoricalQuery<'a>,
    ) -> impl Future<
        Output = Result<
            Vec<crate::jobs::public_schedule_historical_read::PublicHistoricalCrossing>,
            Self::Error,
        >,
    > + 'a {
        self.handles.history_queries.borrow_mut().push((
            query.departing_id.to_owned(),
            query.arriving_id.to_owned(),
            query.from_seconds,
            query.to_seconds,
        ));
        ready(Ok(Vec::new()))
    }

    /// No empty historical result can request vessel projection.
    fn cached_historical_vessel(&mut self, _id: &str) -> Option<Vessel> {
        panic!("empty historical fixture requested a vessel")
    }

    /// No empty historical result can request WUID formatting.
    fn historical_wuid(&mut self, _departure_seconds: f64) -> Result<String, Self::Error> {
        panic!("empty historical fixture requested a WUID")
    }
}

impl PublicForecastNamedZones for Port {
    /// Delegate named offsets to the same bounded production authority.
    fn offset_seconds(
        &mut self,
        name: &str,
        utc_millis: i64,
    ) -> Result<Option<i32>, PublicForecastNamedZoneError> {
        self.named.offset_seconds(name, utc_millis)
    }

    /// Preserve the production authority's far-date proof bounds.
    fn offset_bounds_seconds(&self, name: &str) -> (i32, i32) {
        self.named.offset_bounds_seconds(name)
    }
}

impl PublicSchedulePassivePort for Port {
    /// Count only terminal empty-result readiness reads.
    fn core_ready(&mut self) -> bool {
        self.handles
            .core_reads
            .set(self.handles.core_reads.get() + 1);
        self.core_ready
    }
}

impl PublicForecastTimerPort for Port {
    type Handle = ();

    /// Retain the explicit synthetic timeout callback without running a timer.
    fn start_public_forecast_timer(
        &mut self,
        delay_milliseconds: u64,
        notify: PublicForecastTimeout,
    ) {
        self.handles
            .timer_starts
            .set(self.handles.timer_starts.get() + 1);
        self.handles.timer_delay.set(Some(delay_milliseconds));
        *self.handles.timeout.borrow_mut() = Some(notify);
    }
}

impl ForecastWorkerPrivateCrossingPort for Port {
    /// Supply inert aligned route data if a forecast fixture unexpectedly admits work.
    fn observe_private_crossing(
        &mut self,
        _identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Null,
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        }
    }
}

impl PublicScheduleActivePort for Port {
    /// Retain raw provider input and opaque worker ownership outside the request future.
    fn launch_live_refresh(
        &mut self,
        raw: PublicScheduleRefreshInput,
        work: PublicLiveScheduleWork,
    ) {
        self.handles
            .live_trace
            .borrow_mut()
            .push((raw.departing_id, raw.arriving_id, raw.date));
        assert!(self.handles.live_work.borrow_mut().replace(work).is_none());
    }

    /// Forecast launch is not part of the empty-slot live-refresh fixture.
    fn launch_schedule_forecast(&mut self, worker: PublicForecastWorkerStart) {
        self.handles
            .forecast_launches
            .set(self.handles.forecast_launches.get() + 1);
        assert!(
            self.handles
                .forecast_worker
                .borrow_mut()
                .replace(worker)
                .is_none()
        );
    }
}

/// Construct a cached schedule that is public-ready without inventing a crossing.
fn cached(key: &str) -> ExactForecastLiveScheduleHandle {
    ExactForecastLiveScheduleHandle::new(ExactForecastLiveSchedule {
        schedule: Schedule {
            date: "2026-11-24".to_owned(),
            key: key.to_owned(),
            valid_range: None,
            slots: Vec::new(),
            terminal_id: "5".to_owned(),
            mate_id: "14".to_owned(),
            source_updated_at: None,
        },
        forecast_source_updated_at: Some(None),
    })
}

/// Build the minimum generated vessel required by one unready vehicle slot.
fn vessel() -> Vessel {
    Vessel {
        abbreviation: "Sal".to_owned(),
        arriving_terminal_id: None,
        departing_terminal_id: None,
        beam: String::new(),
        class_id: String::new(),
        departed_time: None,
        departure_delta: None,
        scheduled_departure_time: None,
        gps_delay: None,
        docked_time: None,
        estimated_arrival_time: None,
        has_car_deck_restroom: false,
        has_elevator: false,
        has_galley: false,
        has_restroom: false,
        has_wi_fi: false,
        heading: None,
        horsepower: 0.0,
        id: "66".to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: None,
            crossing: None,
        },
        is_ada_accessible: false,
        is_at_dock: None,
        length: None,
        location: None,
        max_clearance: 0.0,
        mmsi: None,
        name: "Salish".to_owned(),
        passenger_capacity: 0.0,
        speed: 0.0,
        tall_vehicle_capacity: 0.0,
        vessel_watch_url: String::new(),
        vehicle_capacity: 0.0,
        weight: 0.0,
        year_built: 0.0,
        year_rebuilt: None,
    }
}

/// Build a future vehicle schedule that requires a separate forecast refresh.
fn unready_cached(key: &str) -> ExactForecastLiveScheduleHandle {
    ExactForecastLiveScheduleHandle::new(ExactForecastLiveSchedule {
        schedule: Schedule {
            date: "2026-11-25".to_owned(),
            key: key.to_owned(),
            valid_range: None,
            slots: vec![Slot {
                allows_passengers: true,
                allows_vehicles: true,
                arrival_time: None,
                cancellation_reason: None,
                crossing: None,
                estimate: None,
                has_passed: false,
                mate_id: "14".to_owned(),
                time: NOW / 1_000.0 + 86_400.0,
                vessel: vessel(),
                vessel_position: None,
                tide: None,
                weather: None,
                wuid: "Wed-12-00".to_owned(),
            }],
            terminal_id: "5".to_owned(),
            mate_id: "14".to_owned(),
            source_updated_at: Some(Some(42.0)),
        },
        forecast_source_updated_at: Some(None),
    })
}

/// Poll one fixture future that is intentionally ready on its first observation.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture unexpectedly remained pending"),
    }
}

/// Read the source-shaped status line without relying on Debug implementations.
fn line(name: &str, result: PublicScheduleServiceResult<String>) -> String {
    match result {
        PublicScheduleServiceResult::Available {
            schedule: PublicSchedulePayload::Live(key),
            timestamp,
        } => format!("case;{name};available;{key};{timestamp}"),
        PublicScheduleServiceResult::Available {
            schedule: PublicSchedulePayload::Historical(_),
            ..
        } => panic!("protocol case unexpectedly returned a historical schedule"),
        PublicScheduleServiceResult::NotFound => format!("case;{name};not-found"),
        PublicScheduleServiceResult::Refreshing => format!("case;{name};refreshing"),
        PublicScheduleServiceResult::Warming => format!("case;{name};warming"),
    }
}

/// Extract a completed service result from the fixture's infallible historical port.
fn completed(
    result: Result<PublicScheduleServiceResult<String>, PublicScheduleServiceError<Infallible>>,
) -> PublicScheduleServiceResult<String> {
    match result {
        Ok(value) => value,
        Err(error) => panic!("fixture service failed: {error:?}"),
    }
}

#[test]
fn source_decision_protocol() {
    println!("public schedule service oracle begin");
    let key = INPUT.schedule_key();

    let service = PublicScheduleService::default();
    let (mut port, handles) = Port::new();
    handles.cache.borrow_mut().insert(key.clone(), cached(&key));
    println!(
        "{}",
        line(
            "cached",
            service.get_cached_public_schedule(INPUT, &mut port)
        )
    );
    println!(
        "{}",
        line(
            "ssr-cache",
            completed(settle(service.get_public_ssr_schedule(INPUT, &mut port)))
        )
    );

    handles.cache.borrow_mut().clear();
    println!(
        "{}",
        line(
            "ssr-current-miss",
            completed(settle(service.get_public_ssr_schedule(INPUT, &mut port)))
        )
    );

    let historical = PublicScheduleInput {
        date: "2026-11-22",
        ..INPUT
    };
    println!(
        "{}",
        line(
            "ssr-historical-empty-ready",
            completed(settle(
                service.get_public_ssr_schedule(historical, &mut port)
            ))
        )
    );

    let service = PublicScheduleService::default();
    let (mut port, handles) = Port::new();
    let mut waiting = Box::pin(service.get_public_schedule(INPUT, &mut port));
    assert!(
        waiting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    let work = handles
        .live_work
        .borrow_mut()
        .take()
        .expect("live miss launched one detached worker");
    handles.cache.borrow_mut().insert(key.clone(), cached(&key));
    assert!(service.finish_live_refresh(work).is_ok());
    println!(
        "{}",
        line(
            "live-refresh-success",
            completed(
                match waiting
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
                {
                    Poll::Ready(value) => value,
                    Poll::Pending => panic!("settled worker did not wake request"),
                }
            )
        )
    );

    let service = PublicScheduleService::default();
    let (mut port, handles) = Port::new();
    let mut waiting = Box::pin(service.get_public_schedule(INPUT, &mut port));
    assert!(
        waiting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    handles
        .timeout
        .borrow_mut()
        .take()
        .expect("request registered its timeout")
        .report_elapsed();
    println!(
        "{}",
        line(
            "live-timeout",
            completed(
                match waiting
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
                {
                    Poll::Ready(value) => value,
                    Poll::Pending => panic!("elapsed request remained pending"),
                }
            )
        )
    );
    drop(waiting);
    println!(
        "{}",
        line(
            "ssr-active-after-timeout",
            completed(settle(service.get_public_ssr_schedule(INPUT, &mut port)))
        )
    );
    println!("public schedule service oracle end");
}

#[test]
fn timeout_rereads_cache_but_retains_worker_ownership() {
    let service = PublicScheduleService::default();
    let (mut port, handles) = Port::new();
    let mut waiting = Box::pin(service.get_public_schedule(INPUT, &mut port));
    assert!(
        waiting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    assert_eq!(handles.cache_reads.get(), 1);
    assert_eq!(
        handles.live_trace.borrow().as_slice(),
        &[("5".to_owned(), "14".to_owned(), "2026-11-24".to_owned())]
    );
    assert_eq!(handles.timer_delay.get(), Some(800));
    handles
        .timeout
        .borrow_mut()
        .take()
        .expect("request registered an explicit timeout")
        .report_elapsed();
    assert!(matches!(
        waiting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(PublicScheduleServiceResult::Refreshing))
    ));
    assert_eq!(handles.cache_reads.get(), 2);
    assert!(handles.live_work.borrow().is_some());
    assert_eq!(handles.forecast_launches.get(), 0);
    drop(waiting);
    let work = handles
        .live_work
        .borrow_mut()
        .take()
        .expect("HTTP timeout retained detached worker custody");
    assert!(service.finish_live_refresh(work).is_ok());
}

#[test]
fn live_refresh_hands_future_unready_schedule_to_a_separate_forecast_wait() {
    let service = PublicScheduleService::default();
    let (mut port, handles) = Port::new();
    let future_input = PublicScheduleInput {
        date: "2026-11-25",
        ..INPUT
    };
    let key = future_input.schedule_key();
    let mut waiting = Box::pin(service.get_public_schedule(future_input, &mut port));
    assert!(
        waiting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    assert_eq!(handles.timer_starts.get(), 1);
    let live = handles
        .live_work
        .borrow_mut()
        .take()
        .expect("cache miss starts the live refresh only");
    assert!(handles.forecast_worker.borrow().is_none());
    handles
        .cache
        .borrow_mut()
        .insert(key, unready_cached(&future_input.schedule_key()));
    assert!(service.finish_live_refresh(live).is_ok());

    assert!(
        waiting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    assert_eq!(handles.timer_starts.get(), 2);
    assert_eq!(handles.forecast_launches.get(), 1);
    let worker = handles
        .forecast_worker
        .borrow_mut()
        .take()
        .expect("future unready schedule starts exact forecast independently");
    let PublicForecastWorkerStart {
        job,
        work,
        exit_receipt,
    } = worker;
    drop(work);
    assert!(
        service
            .finish_forecast_exit(&job, exit_receipt.observe_terminal_exit(143))
            .is_ok()
    );
    assert!(matches!(
        waiting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(PublicScheduleServiceResult::Refreshing))
    ));
}
