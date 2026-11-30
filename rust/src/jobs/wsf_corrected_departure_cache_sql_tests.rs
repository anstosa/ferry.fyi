use std::{
    cell::RefCell,
    future::Future,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use crate::{
    contract::Vessel,
    jobs::{
        forecast_postgres_crossing::ForecastPostgresCrossingRow,
        wsf_corrected_departure::{
            CorrectedDepartureEffects, CorrectedDepartureInput, CorrectedDeparturePhase,
            CorrectedDepartureSlot, start_corrected_departure,
        },
        wsf_owned_schedule_crossing::WsfOwnedScheduleCrossing,
        wsf_public_schedule_cache::{WsfPublicScheduleCache, WsfPublicScheduleHandle},
        wsf_schedule_pair_refresh::{
            WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel,
        },
        wsf_terminal_model_cache::WsfTerminalModelCache,
        wsf_vessel_model_cache::WsfVesselModelCache,
        wsf_vessel_status_async::WsfVesselStatusAsyncCache,
        wsf_vessel_status_cache_effects::{
            WsfVesselStatusCacheEffects, WsfVesselStatusCachedSchedule, WsfVesselStatusClock,
        },
    },
    persistence::wsf_corrected_departure_sql::{
        WSF_CORRECTED_DEPARTURE_UPDATE_SQL, WsfCorrectedDepartureIntegerError,
        WsfCorrectedDepartureIntegerField, WsfCorrectedDepartureSqlBind,
        WsfCorrectedDepartureSqlError, WsfCorrectedDepartureSqlTransport,
        WsfCorrectedDepartureStatement, WsfCorrectedDepartureTimestamp,
    },
};

use super::*;

/// Retain one driver outcome until the correction barrier explicitly polls it.
struct DriverTask {
    events: Rc<RefCell<Vec<&'static str>>>,
    result: Option<Result<(), WsfCorrectedDepartureSqlError<&'static str>>>,
}

impl Future for DriverTask {
    type Output = Result<(), WsfCorrectedDepartureSqlError<&'static str>>;

    /// Settle once and expose the exact custody boundary in the fixture trace.
    fn poll(mut self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        self.events.borrow_mut().push("poll");
        Poll::Ready(self.result.take().expect("driver task polled once"))
    }
}

/// Assert synchronous publication before timestamp sampling and SQL initiation.
struct Transport {
    events: Rc<RefCell<Vec<&'static str>>>,
    statements: Vec<WsfCorrectedDepartureStatement>,
    timestamp: WsfCorrectedDepartureTimestamp,
    watch: WsfPublicScheduleHandle,
}

impl WsfCorrectedDepartureSqlTransport for Transport {
    type Error = &'static str;
    type UpdateTask = DriverTask;

    /// Observe the already-published in-memory value before Sequelize timestamp work.
    fn timestamp_now(&mut self) -> WsfCorrectedDepartureTimestamp {
        assert_eq!(
            self.watch
                .corrected_departure_slot(1_000.0)
                .expect("published crossing before clock")
                .crossing()
                .departure_delta,
            Some(200.0)
        );
        self.events.borrow_mut().push("clock");
        self.timestamp
    }

    /// Capture the exact bound physical-row update without settling its driver task.
    fn start_update(&mut self, statement: WsfCorrectedDepartureStatement) -> Self::UpdateTask {
        assert_eq!(
            self.watch
                .corrected_departure_slot(1_000.0)
                .expect("published crossing before SQL")
                .crossing()
                .departure_delta,
            Some(200.0)
        );
        self.events.borrow_mut().push("start");
        self.statements.push(statement);
        DriverTask {
            events: Rc::clone(&self.events),
            result: Some(Err(WsfCorrectedDepartureSqlError::Transport("driver"))),
        }
    }
}

/// Poll transferred tasks only when the legacy completion boundary is invoked.
#[derive(Default)]
struct Barrier;

impl WsfCorrectedDepartureCacheSqlBarrier<DriverTask, &'static str> for Barrier {
    type Error = &'static str;

    /// Settle each ready fixture task and preserve its typed driver failure.
    fn await_tasks(
        &mut self,
        tasks: Vec<WsfCorrectedDepartureCacheSqlTask<DriverTask, &'static str, Self::Error>>,
    ) -> Result<(), WsfCorrectedDepartureCacheSqlError<&'static str, Self::Error>> {
        let mut context = Context::from_waker(Waker::noop());
        // the fixture driver is ready, so any pending result is a typed harness failure
        for task in tasks {
            let mut task = Box::pin(task);
            match task.as_mut().poll(&mut context) {
                Poll::Ready(result) => result?,
                Poll::Pending => {
                    return Err(WsfCorrectedDepartureCacheSqlError::Barrier("pending"));
                }
            }
        }
        Ok(())
    }
}

/// Provide only the type boundary needed to obtain actual retained schedule wrappers.
struct InertCorrections;

impl CorrectedDepartureEffects for InertCorrections {
    type Crossing = ();
    type CrossingObjectIdentity = ();
    type Error = ();
    type Schedule = WsfVesselStatusCachedSchedule;
    type UpdateTask = ();

    /// This fixture never invokes correction discovery through the inert authority.
    fn schedule_terminal_id<'a>(&mut self, _schedule: &'a Self::Schedule) -> &'a str {
        panic!("inert correction terminal read")
    }

    /// This fixture never invokes correction discovery through the inert authority.
    fn corrected_slot(
        &mut self,
        _schedule: &Self::Schedule,
        _departure_time_seconds: i64,
    ) -> Option<CorrectedDepartureSlot<Self::Crossing>> {
        panic!("inert correction slot read")
    }

    /// This fixture never invokes correction discovery through the inert authority.
    fn crossing_object_identity(
        &mut self,
        _crossing: &Self::Crossing,
    ) -> Self::CrossingObjectIdentity {
        panic!("inert crossing identity")
    }

    /// This fixture never invokes correction discovery through the inert authority.
    fn crossing_departure_delta(&mut self, _crossing: &Self::Crossing) -> Option<i64> {
        panic!("inert crossing delta")
    }

    /// This fixture never launches through the inert authority.
    fn start_crossing_update(
        &mut self,
        _crossing: Self::Crossing,
        _departure_delta_seconds: i64,
    ) -> Result<Self::UpdateTask, Self::Error> {
        panic!("inert crossing update")
    }

    /// This fixture never joins through the inert authority.
    fn await_crossing_updates(&mut self, _tasks: Vec<Self::UpdateTask>) -> Result<(), Self::Error> {
        panic!("inert crossing barrier")
    }
}

struct Clock;

impl WsfVesselStatusClock for Clock {
    /// Schedule-wrapper projection does not sample the receive clock.
    fn now_ms(&mut self) -> i64 {
        panic!("unexpected receive clock")
    }
}

/// Start one physical update, publish before handoff and retain it across driver rejection.
#[test]
fn physical_sql_launch_is_visible_to_the_next_discovery_before_failure_settles() {
    let cache = WsfPublicScheduleCache::default();
    let handle = cache.publish_owned(schedule_data()).schedule;
    let original = handle
        .corrected_departure_slot(1_000.0)
        .expect("physical source crossing");
    let original_identity = original.object_identity();
    let schedules = correction_schedules(&cache);
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut transport = Transport {
        events: Rc::clone(&events),
        statements: Vec::new(),
        timestamp: WsfCorrectedDepartureTimestamp { unix_micros: 77 },
        watch: handle.clone(),
    };
    let mut barrier = Barrier;
    let input = CorrectedDepartureInput {
        departed_time_seconds: 1_200,
        departure_terminal_id: "5".to_owned(),
        departure_time_seconds: 1_000,
        vessel_id: "74".to_owned(),
    };

    let error = {
        let mut effects = WsfCorrectedDepartureCacheSql::new(&mut transport, &mut barrier);
        let first = start_corrected_departure(&input, &schedules, &mut effects)
            .expect("first correction launch");
        assert_eq!(first.summary().updates_started, 1);
        assert_eq!(&*events.borrow(), &["clock", "start"]);
        let current = handle
            .corrected_departure_slot(1_000.0)
            .expect("same retained crossing");
        assert_eq!(current.object_identity(), original_identity);
        assert_eq!(current.physical().row_id, 7);
        assert_eq!(current.physical().departure_delta, Some(200));
        assert_eq!(current.crossing().departure_delta, Some(200.0));

        let second = start_corrected_departure(&input, &schedules, &mut effects)
            .expect("second discovery observes synchronous assignment");
        let (second_summary, second_tasks) = second.into_parts();
        assert_eq!(second_summary.unchanged_crossings, 1);
        assert_eq!(second_summary.updates_started, 0);
        assert!(second_tasks.is_empty());
        first.complete(&mut effects).expect_err("driver rejection")
    };
    assert_eq!(error.phase, CorrectedDeparturePhase::AwaitUpdates);
    assert_eq!(
        error.source,
        WsfCorrectedDepartureCacheSqlError::Transport("driver")
    );
    assert_eq!(&*events.borrow(), &["clock", "start", "poll"]);
    assert_eq!(transport.statements.len(), 1);
    assert_eq!(
        transport.statements[0].sql,
        WSF_CORRECTED_DEPARTURE_UPDATE_SQL
    );
    assert_eq!(
        transport.statements[0].binds,
        [
            WsfCorrectedDepartureSqlBind::Integer(200),
            WsfCorrectedDepartureSqlBind::Timestamp(transport.timestamp),
            WsfCorrectedDepartureSqlBind::Integer(7),
        ]
    );
    let after_failure = handle
        .corrected_departure_slot(1_000.0)
        .expect("failed save retains live model instance");
    assert_eq!(after_failure.crossing().departure_delta, Some(200.0));
    assert_eq!(after_failure.physical().departure_delta, Some(200));
}

/// Reject invalid deltas and stale source targets before any physical SQL side effect.
#[test]
fn invalid_or_replaced_crossings_never_start_sql() {
    let cache = WsfPublicScheduleCache::default();
    let handle = cache.publish_owned(schedule_data()).schedule;
    let crossing = handle
        .corrected_departure_slot(1_000.0)
        .expect("physical source crossing");
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut transport = Transport {
        events: Rc::clone(&events),
        statements: Vec::new(),
        timestamp: WsfCorrectedDepartureTimestamp { unix_micros: 77 },
        watch: handle.clone(),
    };
    let mut barrier = Barrier;
    let mut effects = WsfCorrectedDepartureCacheSql::new(&mut transport, &mut barrier);
    assert!(matches!(
        effects.start_crossing_update(crossing.clone(), i64::MAX),
        Err(WsfCorrectedDepartureCacheSqlError::Integer(
            WsfCorrectedDepartureIntegerError {
                field: WsfCorrectedDepartureIntegerField::DepartureDelta,
                value: i64::MAX,
            }
        ))
    ));
    assert!(events.borrow().is_empty());

    cache.publish_owned(schedule_data());
    assert_eq!(
        effects.start_crossing_update(crossing, 200).err(),
        Some(WsfCorrectedDepartureCacheSqlError::PublicationLost)
    );
    assert!(events.borrow().is_empty());
    assert!(transport.statements.is_empty());
}

/// Project actual schedule handles through the accepted cache boundary once per batch.
fn correction_schedules(cache: &WsfPublicScheduleCache) -> Vec<WsfVesselStatusCachedSchedule> {
    let mut vessels = WsfVesselModelCache::new();
    let terminals = WsfTerminalModelCache::<String, String, String>::new();
    let mut inert = InertCorrections;
    let mut clock = Clock;
    WsfVesselStatusCacheEffects::new(&mut vessels, cache, &terminals, &mut inert, &mut clock)
        .vessel_status_schedules()
        .correction_schedules
}

/// Build one physical source row and its actual fallback vessel assignment.
fn schedule_data() -> WsfSchedulePairData<WsfOwnedScheduleCrossing, Vessel> {
    let crossing = WsfOwnedScheduleCrossing::from_postgres_row(ForecastPostgresCrossingRow {
        id: 7,
        arrival_id: Some(2),
        departure_delta: None,
        departure_id: Some(5),
        departure_time: Some(1_000),
        drive_up_capacity: Some(100),
        capacity_report_updated_at: None,
        capacity_reporting_started_at: None,
        has_drive_up: Some(true),
        has_reservations: Some(false),
        is_cancelled: Some(false),
        reservable_capacity: Some(0),
        total_capacity: Some(100),
        vessel_id: Some("74".to_owned()),
        vessel_name: Some("Chimacum".to_owned()),
    })
    .expect("physical crossing");
    WsfSchedulePairData {
        date: "2026-11-24".to_owned(),
        forecast_source_updated_at: None,
        key: "5-2-2026-11-24".to_owned(),
        mate_id: "2".to_owned(),
        slots: vec![WsfSchedulePairSlot {
            allows_passengers: true,
            allows_vehicles: true,
            arrival_time: Some(1_600.0),
            cancellation_reason: None,
            crossing: Some(crossing),
            has_passed: false,
            mate_id: "2".to_owned(),
            time: 1_000.0,
            vessel: WsfScheduleSlotVessel::Fallback {
                abbreviation: "CHI".to_owned(),
                id: "74".to_owned(),
                name: "Chimacum".to_owned(),
                speed: 18.0,
                tall_vehicle_capacity: 30.0,
                vehicle_capacity: 144.0,
                vessel_watch_url: "https://vessel.test/Chimacum".to_owned(),
            },
            vessel_position: None,
            wuid: "fixture".to_owned(),
        }],
        source_updated_at: 10.0,
        terminal_id: "5".to_owned(),
        valid_range: None,
    }
}
