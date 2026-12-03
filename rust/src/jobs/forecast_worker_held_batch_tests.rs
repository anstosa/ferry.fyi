use super::*;

use std::{
    cell::Cell,
    collections::BTreeSet,
    convert::Infallible,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use crate::{
    contract::{Crossing, CrossingEstimate, ForecastSource, Schedule, Slot, Vessel, VesselInfo},
    jobs::{
        forecast_demand_shock_cohorts::DemandShockCohortCalendarObservation,
        forecast_demand_shock_history::{
            DemandShockPacificProjection, DemandShockPacificServiceCalendar,
        },
        forecast_estimate_async_custody::{
            ForecastEstimateAsyncClock, ForecastEstimateAsyncState, ForecastEstimateAsyncTerminal,
        },
        forecast_exact_async_custody::{
            ExactForecastAsyncObservation, ExactForecastAsyncStart, ExactForecastCompletionReceipt,
            ExactForecastComputeOutcome, ExactForecastLiveSchedule,
            ExactForecastLiveScheduleHandle, complete_exact_forecast_async,
            start_exact_forecast_async,
        },
        forecast_historical_candidates::{ForecastLocalCalendar, ForecastLocalDate},
        forecast_historical_sample_preparation::{
            ForecastHistoricalAuditId, ForecastHistoricalComparableObservation,
            ForecastHistoricalRawCapacities, ForecastHistoricalWeightOccurrence,
            ForecastHistoricalWeightProjection,
        },
        forecast_historical_sample_weight::{
            ForecastHistoricalSampleWeightCrossing, ForecastWeightDemandProfile,
            ForecastWeightHolidayFlags, ForecastWeightLocalTime,
        },
        forecast_historical_scheduled_pair::ForecastHistoricalScheduledProfile,
        forecast_pacific_calendar::{ForecastPacificCalendar, ForecastPacificCalendarError},
        forecast_schedule_coordinator::{
            HeldForecastProfileInput, HeldForecastScheduleError, HeldForecastScheduleProjection,
            HeldForecastSlotClock,
        },
        forecast_schedule_read_prepare::{
            ForecastCalibrationDaypart, ForecastCalibrationReadValue, ForecastRouteReadKey,
            ForecastScheduleReadsReady, HistoricalRecordSummary,
        },
        forecast_worker_input::{
            ForecastCapacityReportingStartedAtObservation, ForecastWorkSchedule,
            ForecastWorkVessel, ForecastWorkerCrossingIdentity,
            ForecastWorkerPrivateCrossingObservation, ForecastWorkerPrivateCrossingPort,
            ForecastWorkerRawRouteId, normalize_forecast_work_input,
            normalize_forecast_worker_input,
        },
    },
};

#[path = "forecast_worker_held_batch_authorities_tests.rs"]
mod authorities;

#[path = "forecast_worker_reading_batch_tests.rs"]
mod reading;

const NOW: f64 = 1_782_154_800.0;
const FIRST: f64 = NOW + 3600.25;
const LOCAL: ForecastWeightLocalTime = ForecastWeightLocalTime {
    hour: 8.0,
    minute: 0.0,
    month: 7.0,
    ordinal: 185.0,
    utc_offset_minutes: -420.0,
};

struct Clock;

impl ForecastEstimateAsyncClock for Clock {
    /// Admit the fixture at the exact first allowed interval boundary.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        300_000
    }
}

/// Finish only an isolated fixture whose held operations are immediately ready.
fn settle<F: Future>(future: F) -> F::Output {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("held batch fixture unexpectedly suspended"),
    }
}

/// Provide canonical vessel capacity for the generated schedule fixture.
fn vessel() -> Vessel {
    Vessel {
        abbreviation: String::new(),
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
        id: "vessel".to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: None,
            crossing: None,
        },
        is_ada_accessible: true,
        is_at_dock: None,
        length: None,
        location: None,
        max_clearance: 0.0,
        mmsi: None,
        name: "fixture".to_owned(),
        passenger_capacity: 0.0,
        speed: 0.0,
        tall_vehicle_capacity: 30.0,
        vessel_watch_url: String::new(),
        vehicle_capacity: 130.0,
        weight: 0.0,
        year_built: 0.0,
        year_rebuilt: None,
    }
}

/// Create one canonical live report for both target and historical inputs.
fn crossing(time: f64, drive: f64, reserve: f64) -> Crossing {
    Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: None,
        departure_id: "5".to_owned(),
        departure_time: time,
        drive_up_capacity: drive,
        capacity_report_updated_at: Some(Some(NOW - 1801.0)),
        has_drive_up: true,
        has_reservations: true,
        is_cancelled: false,
        reservable_capacity: reserve,
        total_capacity: 100.0,
        vessel_id: None,
        vessel_name: None,
    }
}

/// Retain an old estimate so the real baseline builder has complete source state.
const fn old_estimate() -> CrossingEstimate {
    CrossingEstimate {
        confidence: None,
        drive_up_capacity: 91.0,
        factors: None,
        full_probability: None,
        full_risk: None,
        reservable_capacity: Some(6.0),
        route_class: None,
        sample_size: None,
        source: None,
    }
}

/// Create one source sailing with exact generated fields.
fn slot(time: f64) -> Slot {
    Slot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: None,
        cancellation_reason: None,
        crossing: Some(crossing(time, 60.0, 40.0)),
        estimate: Some(old_estimate()),
        has_passed: false,
        mate_id: "14".to_owned(),
        time,
        vessel: vessel(),
        vessel_position: None,
        tide: None,
        weather: None,
        wuid: "duplicate-slot".to_owned(),
    }
}

/// Create one generated schedule while deliberately allowing duplicate keys.
fn schedule(key: &str, slots: Vec<Slot>) -> Schedule {
    Schedule {
        date: "2026-06-22".to_owned(),
        key: key.to_owned(),
        valid_range: None,
        slots,
        terminal_id: "5".to_owned(),
        mate_id: "14".to_owned(),
        source_updated_at: Some(Some(NOW + 0.125)),
    }
}

struct Private;

impl ForecastWorkerPrivateCrossingPort for Private {
    /// Bind exact worker-private fields to each canonical crossing occurrence.
    fn observe_private_crossing(
        &mut self,
        _identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Number(
                NOW - 7200.0,
            ),
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        }
    }
}

/// Normalize the entire owned batch through the real production worker boundary.
fn worker(schedules: Vec<Schedule>) -> ForecastWorkerData {
    normalize_forecast_worker_input(schedules, &mut Private).expect("worker input")
}

type Reads = ForecastScheduleReadsReady<(), u8, Crossing, u8, Option<f64>>;
type BatchError = ForecastWorkerHeldBatchError<Infallible, Infallible, Infallible>;

/// Construct one complete held route read set for the real coordinator.
fn reads(crossings: Vec<Crossing>) -> Reads {
    reads_in(crossings, 7)
}

/// Construct the same held route with the caller's exact calendar binding.
fn reads_in<B>(
    crossings: Vec<Crossing>,
    calendar_binding: B,
) -> ForecastScheduleReadsReady<(), B, Crossing, u8, Option<f64>> {
    ForecastScheduleReadsReady {
        terminal: Some(()),
        route: ForecastRouteReadKey {
            departure_id: "5".to_owned(),
            arrival_id: "14".to_owned(),
        },
        crossings,
        start_time: NOW - 100_000_000.0,
        record_summary: HistoricalRecordSummary {
            history_years: 2.0,
            total_sailings: 400.0,
        },
        demand_events: vec![17],
        calibration_by_daypart: [(
            ForecastCalibrationDaypart::All,
            ForecastCalibrationReadValue {
                daypart: ForecastCalibrationDaypart::All,
                year: 2026,
                value: Some(0.9),
            },
        )]
        .into_iter()
        .collect(),
        diagnostics: Vec::new(),
        calendar_binding,
    }
}

/// Retain audited private history for the exact canonical crossing occurrence.
fn observation(crossing: &Crossing) -> ForecastHistoricalComparableObservation {
    ForecastHistoricalComparableObservation {
        arrival_id: ForecastWorkerRawRouteId::Int4(14),
        departure_id: ForecastWorkerRawRouteId::Int4(5),
        audit_id: ForecastHistoricalAuditId::Number(1.0),
        capacities: ForecastHistoricalRawCapacities {
            drive_up_capacity: Some(crossing.drive_up_capacity),
            reservable_capacity: Some(crossing.reservable_capacity),
            total_capacity: Some(crossing.total_capacity),
        },
    }
}

#[derive(Default)]
struct Projection {
    times: Vec<f64>,
    yielded: usize,
    profiles: usize,
}

/// Convert fixture time to its exact held hour boundary.
fn hour(seconds: f64) -> f64 {
    (seconds / 3600.0).floor() * 3600.0
}

impl HeldForecastScheduleProjection<(), u8, u8> for Projection {
    type Error = Infallible;

    /// Use the same local authority identity held by every route read set.
    fn binding(&self) -> u8 {
        7
    }

    /// Record every source sailing while projecting its held local clock.
    fn slot_time(&mut self, seconds: f64) -> Result<HeldForecastSlotClock, Self::Error> {
        self.times.push(seconds);
        Ok(HeldForecastSlotClock {
            time_milliseconds: seconds * 1000.0,
            hour_seconds: hour(seconds),
            local_hour: LOCAL.hour,
            local_minute: LOCAL.minute,
        })
    }

    /// Count each real coordinator yield without starting an external task.
    fn yield_estimate_refresh(&mut self) -> impl Future<Output = ()> {
        self.yielded += 1;
        ready(())
    }

    /// Return the neutral held demand profile used by both duplicate schedules.
    fn profile<'a>(
        &mut self,
        input: HeldForecastProfileInput<'a, (), u8>,
    ) -> Result<ForecastHistoricalScheduledProfile<'a>, Self::Error> {
        self.profiles += 1;
        assert_eq!(input.departure_id, "5");
        assert_eq!(input.arrival_id, "14");
        assert_eq!(input.events, [17]);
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

    /// Reject cancellation formatting because no fixture sailing is cancelled.
    fn format_cancelled_label(&mut self, _clock: HeldForecastSlotClock) -> String {
        panic!("noncancelled batch must not format a cancellation label")
    }
}

struct Local;

impl ForecastLocalCalendarProjection for Local {
    type Error = Infallible;
    type Identity = u8;

    /// Return the one identity shared by projection and route reads.
    fn identity(&self) -> u8 {
        7
    }

    /// Project the fixed local weekday and hour without process time access.
    fn project_local_millis(
        &mut self,
        _millis: f64,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        Ok(ForecastLocalCalendar::new(2026, 6, 22, 8))
    }

    /// Shift within the bounded fixture calendar for holiday-window checks.
    fn shift_local_days(
        &mut self,
        _millis: f64,
        days: i8,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        Ok(ForecastLocalCalendar::new(
            2026,
            6,
            (22i8 + days).try_into().expect("fixture date"),
            8,
        ))
    }
}

#[derive(Default)]
struct Pacific {
    projected: usize,
}

impl DemandShockPacificProjection for Pacific {
    type Error = Infallible;
    type Identity = u8;

    /// Identify the one held Pacific calendar authority.
    fn identity(&self) -> u8 {
        3
    }

    /// Count real demand-index work while returning the fixed service day.
    fn project_pacific_service_calendar(
        &mut self,
        _seconds: f64,
    ) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error> {
        self.projected += 1;
        Ok(DemandShockPacificServiceCalendar::new(
            8,
            6,
            "2026-06-22".to_owned(),
            1,
        ))
    }
}

impl DemandShockCohortCalendarPort for Pacific {
    /// Return already-held cohort bounds for shadow computation.
    fn observe_cohort_calendar(
        &mut self,
        _as_of: f64,
    ) -> Result<DemandShockCohortCalendarObservation, Self::Error> {
        Ok(DemandShockCohortCalendarObservation {
            recent_start: NOW - 21.0 * 86_400.0,
            reference_start: NOW - 730.0 * 86_400.0,
        })
    }
}

struct Pow2;

impl ForecastDemandShockPow2Port for Pow2 {
    /// Reject decay because the fixture contains no applicable shock signals.
    fn pow2(&mut self, _exponent: f64) -> f64 {
        panic!("batch fixture requires no historical decay")
    }
}

#[derive(Default)]
struct Weight(Cell<usize>);

impl ForecastHistoricalWeightProjection for Weight {
    type Error = Infallible;

    /// Count each real historical weight projection and return a neutral profile.
    fn project_weight_crossing(
        &mut self,
        _: f64,
        _: ForecastHistoricalWeightOccurrence<'_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
        self.0.set(self.0.get() + 1);
        Ok(ForecastHistoricalSampleWeightCrossing {
            demand: ForecastWeightDemandProfile {
                sports_event_pressure: 0.0,
                total_pressure: 0.0,
            },
            holiday: ForecastWeightHolidayFlags {
                is_date: false,
                is_window: false,
            },
            local: LOCAL,
            target_minus_crossing_weeks: 2.0,
        })
    }
}

/// Run the full batch against one caller-held set of pure authorities.
fn run<'a>(
    worker: ForecastWorkerData,
    routes: Vec<Option<HeldForecastScheduleRouteInput<'a, (), u8, u8>>>,
    mode: ForecastScheduleDemandShockMode,
    projection: &mut Projection,
    pacific: &mut Pacific,
    weight: &mut Weight,
) -> Result<ForecastWorkerHeldBatchOutput, BatchError> {
    settle(run_held_forecast_worker_batch(
        ForecastWorkerHeldBatchInput {
            worker,
            routes,
            mode,
            gate: CapacityReportingGate::On,
            now_milliseconds: NOW * 1000.0,
        },
        HeldForecastScheduleCoordinatorPorts {
            local_calendar: &mut Local,
            projection,
            pacific_calendar: pacific,
            pow2: &mut Pow2,
            weight_projection: weight,
        },
    ))
}

/// Refuse route misalignment before the first real schedule yield or projection.
#[test]
fn route_count_mismatch_precedes_all_batch_work() {
    let worker = worker(vec![
        schedule("first", Vec::new()),
        schedule("second", Vec::new()),
    ]);
    let mut projection = Projection::default();
    let result = run(
        worker,
        vec![None],
        ForecastScheduleDemandShockMode::Off,
        &mut projection,
        &mut Pacific::default(),
        &mut Weight::default(),
    );
    assert_eq!(
        result,
        Err(ForecastWorkerHeldBatchError::RouteCountMismatch {
            schedules: 2,
            routes: 1,
        })
    );
    assert_eq!(projection.yielded, 0);
    assert!(projection.times.is_empty());
}

/// Preserve duplicate schedule order and accumulate telemetry across the whole batch.
#[test]
fn duplicate_and_empty_schedules_return_one_ordered_batch_and_shared_telemetry() {
    let worker = worker(vec![
        schedule("duplicate", vec![slot(FIRST)]),
        schedule("empty", Vec::new()),
        schedule("duplicate", vec![slot(FIRST)]),
    ]);
    let ready = reads(vec![crossing(NOW - 604_800.0, 38.0, 12.0)]);
    let observations = [observation(&ready.crossings[0])];
    let mut ignored = reads(Vec::new());
    ignored.route.departure_id = "unused".to_owned();
    ignored.route.arrival_id = "unused".to_owned();
    let holidays = BTreeSet::<ForecastLocalDate>::new();
    let route = || {
        Some(HeldForecastScheduleRouteInput {
            reads: &ready,
            historical_observations: &observations,
            holidays: &holidays,
            weather_forecast_rows: &[],
            weather_rule_rows: &[],
            tide_forecast_rows: &[],
        })
    };
    let ignored_empty_route = Some(HeldForecastScheduleRouteInput {
        reads: &ignored,
        historical_observations: &[],
        holidays: &holidays,
        weather_forecast_rows: &[],
        weather_rule_rows: &[],
        tide_forecast_rows: &[],
    });
    let mut projection = Projection::default();
    let mut pacific = Pacific::default();
    let mut weight = Weight::default();
    let output = run(
        worker,
        vec![route(), ignored_empty_route, route()],
        ForecastScheduleDemandShockMode::Shadow,
        &mut projection,
        &mut pacific,
        &mut weight,
    )
    .expect("complete duplicate batch");
    assert_eq!(
        output
            .snapshots
            .iter()
            .map(|snapshot| snapshot.key.as_str())
            .collect::<Vec<_>>(),
        ["duplicate", "empty", "duplicate"]
    );
    assert_eq!(output.snapshots[0].slots[0].time, FIRST);
    assert!(output.snapshots[1].slots.is_empty());
    assert_eq!(output.snapshots[2].slots[0].time, FIRST);
    assert_eq!(projection.times, [FIRST, FIRST]);
    assert_eq!(projection.yielded, 5);
    assert_eq!(projection.profiles, 2);
    assert_eq!(weight.0.get(), 2);
    assert!(pacific.projected >= 2);
    assert_eq!(output.telemetry.suppressed_all_open_rows, 2.0);
    assert_eq!(output.telemetry.stale_all_open_rows, 2.0);
    assert_eq!(output.telemetry.probability_after.iter().sum::<f64>(), 2.0);
    assert!(
        output
            .snapshots
            .iter()
            .enumerate()
            .all(|(index, snapshot)| {
                index == 1
                    || snapshot.slots[0]
                        .estimate
                        .as_ref()
                        .is_some_and(|estimate| estimate.source == Some(ForecastSource::Historical))
            })
    );
}

/// Compute a real historical estimate while retaining only observed partial vessel fields.
#[test]
fn partial_vessel_work_schedule_reaches_actual_forecast_compute() {
    let mut detached = ForecastWorkSchedule::from(schedule("partial-vessel", vec![slot(FIRST)]));
    detached.slots[0].vessel = ForecastWorkVessel::Partial {
        abbreviation: "PTL".to_owned(),
        id: "partial-vessel-id".to_owned(),
        name: "Partial Vessel".to_owned(),
        speed: 17.5,
        tall_vehicle_capacity: 30.0,
        vehicle_capacity: 130.0,
        vessel_watch_url: "/vessels/partial-vessel".to_owned(),
    };
    let worker =
        normalize_forecast_work_input(vec![detached], &mut Private).expect("partial work input");
    let ready = reads(vec![crossing(NOW - 604_800.0, 38.0, 12.0)]);
    let observations = [observation(&ready.crossings[0])];
    let holidays = BTreeSet::new();
    let mut projection = Projection::default();
    let output = run(
        worker,
        vec![Some(HeldForecastScheduleRouteInput {
            reads: &ready,
            historical_observations: &observations,
            holidays: &holidays,
            weather_forecast_rows: &[],
            weather_rule_rows: &[],
            tide_forecast_rows: &[],
        })],
        ForecastScheduleDemandShockMode::Off,
        &mut projection,
        &mut Pacific::default(),
        &mut Weight::default(),
    )
    .expect("partial vessel schedule computes without a synthetic complete vessel");
    assert_eq!(output.snapshots[0].key, "partial-vessel");
    assert_eq!(output.snapshots[0].slots.len(), 1);
    assert_eq!(
        output.snapshots[0].slots[0]
            .estimate
            .as_ref()
            .and_then(|estimate| estimate.source),
        Some(ForecastSource::Historical)
    );
}

/// Return only the exact failing schedule index after earlier compute has completed.
#[test]
fn later_schedule_failure_exposes_no_partial_output() {
    let worker = worker(vec![
        schedule("completed-first", vec![slot(FIRST)]),
        schedule("failed-second", vec![slot(FIRST)]),
    ]);
    let ready = reads(Vec::new());
    let holidays = BTreeSet::new();
    let mut projection = Projection::default();
    let result = run(
        worker,
        vec![
            Some(HeldForecastScheduleRouteInput {
                reads: &ready,
                historical_observations: &[],
                holidays: &holidays,
                weather_forecast_rows: &[],
                weather_rule_rows: &[],
                tide_forecast_rows: &[],
            }),
            None,
        ],
        ForecastScheduleDemandShockMode::Off,
        &mut projection,
        &mut Pacific::default(),
        &mut Weight::default(),
    );
    assert!(matches!(
        result,
        Err(ForecastWorkerHeldBatchError::Schedule {
            index: 1,
            error: HeldForecastScheduleError::MissingRoute,
        })
    ));
    assert_eq!(projection.yielded, 3);
    assert_eq!(projection.times, [FIRST]);
}

/// Carry exact custody through real batch compute before mutating the original cache.
#[test]
fn exact_request_batch_and_completion_keep_compute_separate_from_live_custody() {
    /// Require worker-side values to cross a detached thread boundary without live custody.
    fn assert_send<T: Send>() {}

    assert_send::<ForecastWorkerData>();
    assert_send::<ExactForecastCompletionReceipt>();
    assert_send::<ForecastWorkerHeldBatchOutput>();
    let live = ExactForecastLiveScheduleHandle::new(ExactForecastLiveSchedule {
        schedule: schedule("exact-integrated", vec![slot(FIRST)]),
        forecast_source_updated_at: Some(Some(NOW - 1.0)),
    });
    let source_revision = live.read(|value| value.schedule.source_updated_at);
    let mut state = ForecastEstimateAsyncState::new();
    let started = start_exact_forecast_async(
        &mut state,
        std::slice::from_ref(&live),
        &mut Clock,
        &mut Private,
    );
    let ExactForecastAsyncStart::Held(task) = started else {
        panic!("exact fixture must admit one detached request");
    };
    let (request, custody) = task.split();
    let (input, receipt) = request.into_parts();
    let ready = reads(Vec::new());
    let holidays = BTreeSet::new();
    let mut projection = Projection::default();
    let output = run(
        input,
        vec![Some(HeldForecastScheduleRouteInput {
            reads: &ready,
            historical_observations: &[],
            holidays: &holidays,
            weather_forecast_rows: &[],
            weather_rule_rows: &[],
            tide_forecast_rows: &[],
        })],
        ForecastScheduleDemandShockMode::Off,
        &mut projection,
        &mut Pacific::default(),
        &mut Weight::default(),
    )
    .expect("exact request compute batch");
    let computed_estimate = output.snapshots[0].slots[0].estimate.clone();
    let completion = receipt.observe(ExactForecastComputeOutcome::Success(output.snapshots));
    let observation = complete_exact_forecast_async(&mut state, custody, completion);
    assert!(matches!(
        observation,
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Completed {
            stamped_schedules: 1,
        })
    ));
    assert!(!state.is_in_flight());
    live.read(|value| {
        assert_eq!(value.schedule.key, "exact-integrated");
        assert_eq!(value.schedule.slots[0].estimate, computed_estimate);
        assert_eq!(value.forecast_source_updated_at, source_revision);
    });
}

/// Exercise the real reviewed calendar in the candidate batch at the spring transition.
#[test]
fn batch_uses_reviewed_pacific_calendar_and_off_mode_skips_its_range_gate() {
    use crate::{
        jobs::forecast_demand_shock_history::DemandShockHistoryError,
        pacific_projection::REVIEWED_END_MILLIS,
    };

    // after the spring switch 14:00 UTC is 07:00 Pacific
    const AS_OF: f64 = 1_772_978_400.0;
    const SAILING: f64 = AS_OF + 3600.125;
    // the prior Sunday at the same Pacific wall hour still uses standard time
    let prior = SAILING - 7.0 * 86_400.0 + 3600.0;
    let run = |rows: Vec<Crossing>, mode| {
        let ready = reads(rows);
        let observed = ready.crossings.iter().map(observation).collect::<Vec<_>>();
        let mut sailing = slot(SAILING);
        sailing
            .crossing
            .as_mut()
            .unwrap()
            .capacity_report_updated_at = Some(Some(AS_OF - 1801.0));
        let input = worker(vec![schedule("dst-reviewed", vec![sailing])]);
        settle(run_held_forecast_worker_batch(
            ForecastWorkerHeldBatchInput {
                worker: input,
                routes: vec![Some(HeldForecastScheduleRouteInput {
                    reads: &ready,
                    historical_observations: &observed,
                    holidays: &BTreeSet::new(),
                    weather_forecast_rows: &[],
                    weather_rule_rows: &[],
                    tide_forecast_rows: &[],
                })],
                mode,
                gate: CapacityReportingGate::On,
                now_milliseconds: AS_OF * 1000.0,
            },
            HeldForecastScheduleCoordinatorPorts {
                local_calendar: &mut Local,
                projection: &mut Projection::default(),
                pacific_calendar: &mut ForecastPacificCalendar::new(),
                pow2: &mut Pow2,
                weight_projection: &mut Weight::default(),
            },
        ))
    };
    let reference = crossing(prior, 38.0, 12.0);
    let shadow = run(
        vec![reference.clone()],
        ForecastScheduleDemandShockMode::Shadow,
    )
    .expect("actual Pacific calendar accepts the DST schedule");
    assert_eq!(shadow.telemetry.probability_after.iter().sum::<f64>(), 1.0);
    assert_eq!(shadow.snapshots[0].slots[0].time, SAILING);
    assert_eq!(
        shadow.snapshots[0].slots[0]
            .estimate
            .as_ref()
            .and_then(|estimate| estimate.source),
        Some(ForecastSource::Historical),
    );

    let out_of_range = crossing(REVIEWED_END_MILLIS as f64 / 1000.0, 5.0, 0.0);
    let enabled = run(
        vec![reference.clone(), out_of_range.clone()],
        ForecastScheduleDemandShockMode::Shadow,
    );
    assert!(matches!(
        enabled,
        Err(ForecastWorkerHeldBatchError::Schedule {
            index: 0,
            error: HeldForecastScheduleError::DemandHistory(DemandShockHistoryError::Projection(
                ForecastPacificCalendarError::OutsideReviewedPacificRange,
            )),
        })
    ));
    let off = run(
        vec![reference, out_of_range],
        ForecastScheduleDemandShockMode::Off,
    )
    .expect("off does not project a demand index");
    assert_eq!(off.snapshots, shadow.snapshots);
    assert_eq!(off.telemetry.probability_after, [0.0; 4]);
}
