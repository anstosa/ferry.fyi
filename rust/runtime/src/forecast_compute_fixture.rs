//! Verify bounded physical forecast compute without transferring live completion custody.

use ferry_application::{
    contract::{Crossing, CrossingEstimate, ForecastSource, Schedule, Slot, Vessel, VesselInfo},
    jobs::{
        forecast_demand_shock_cohorts::{
            DemandShockCohortCalendarObservation, DemandShockCohortCalendarPort,
        },
        forecast_demand_shock_history::{
            DemandShockPacificProjection, DemandShockPacificServiceCalendar,
        },
        forecast_demand_shock_signal::ForecastDemandShockPow2Port,
        forecast_estimate_async_custody::{
            ForecastEstimateAsyncClock, ForecastEstimateAsyncState, ForecastEstimateAsyncTerminal,
        },
        forecast_exact_async_custody::{
            ExactForecastAsyncObservation, ExactForecastAsyncStart, ExactForecastCompletionCustody,
            ExactForecastCompletionReceipt, ExactForecastComputeOutcome, ExactForecastLiveSchedule,
            ExactForecastLiveScheduleHandle, complete_exact_forecast_async,
            start_exact_forecast_async,
        },
        forecast_historical_candidates::{
            ForecastLocalCalendar, ForecastLocalCalendarProjection, ForecastLocalDate,
        },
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
        forecast_pacific_calendar::ForecastPacificCalendar,
        forecast_postgres_exact_admission::{
            ExactPostgresForecastAdmission, ExactPostgresForecastOwner,
            ExactPostgresForecastResult, ExactPostgresForecastWork, admit_exact_postgres_forecast,
            finish_exact_postgres_forecast,
        },
        forecast_schedule_coordinator::{
            HeldForecastProfileInput, HeldForecastScheduleCoordinatorPorts,
            HeldForecastScheduleProjection, HeldForecastScheduleRouteInput, HeldForecastSlotClock,
        },
        forecast_schedule_read_prepare::{
            ForecastCalibrationDaypart, ForecastCalibrationReadValue, ForecastRouteReadKey,
            ForecastScheduleReadsReady, HistoricalRecordSummary,
        },
        forecast_schedule_slot_mode::ForecastScheduleDemandShockMode,
        forecast_worker_held_batch::{
            ForecastWorkerHeldBatchError, ForecastWorkerHeldBatchInput,
            ForecastWorkerHeldBatchOutput, run_held_forecast_worker_batch,
        },
        forecast_worker_input::{
            ForecastCapacityReportingStartedAtObservation, ForecastWorkerCrossingIdentity,
            ForecastWorkerData, ForecastWorkerPrivateCrossingObservation,
            ForecastWorkerPrivateCrossingPort, ForecastWorkerRawRouteId,
        },
    },
};
use std::{
    cell::Cell,
    collections::BTreeSet,
    convert::Infallible,
    future::{Future, ready},
    io,
    pin::pin,
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError},
    task::{Context, Poll, Waker},
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const NOW_SECONDS: f64 = 1_782_154_800.0;
const SAILING_SECONDS: f64 = NOW_SECONDS + 3_600.25;
const WAIT_LIMIT: Duration = Duration::from_secs(3);
const FIXTURE_ERROR: &str = "bounded forecast compute fixture";
const LOCAL_TIME: ForecastWeightLocalTime = ForecastWeightLocalTime {
    hour: 8.0,
    minute: 0.0,
    month: 7.0,
    ordinal: 185.0,
    utc_offset_minutes: -420.0,
};

type Reads = ForecastScheduleReadsReady<(), u8, Crossing, u8, Option<f64>>;
type BatchError = ForecastWorkerHeldBatchError<Infallible, Infallible, Infallible>;

/// Retain the non-Send owner half while a physical PostgreSQL worker runs elsewhere.
pub(super) struct PhysicalPostgresFixture {
    live: ExactForecastLiveScheduleHandle,
    owner: Option<ExactPostgresForecastOwner>,
    state: ForecastEstimateAsyncState,
    work: Option<ExactPostgresForecastWork>,
}

impl PhysicalPostgresFixture {
    /// Admit one exact source through the production Postgres ownership boundary.
    pub(super) fn new() -> io::Result<Self> {
        let now_seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| io::Error::other(FIXTURE_ERROR))?
            .as_secs_f64();
        let live = physical_live_schedule(now_seconds)?;
        let mut state = ForecastEstimateAsyncState::new();
        let admission = admit_exact_postgres_forecast(
            &mut state,
            std::slice::from_ref(&live),
            &mut AdmissionClock,
            &mut PhysicalPrivateCrossings(now_seconds),
        );
        let ExactPostgresForecastAdmission::Held { work, owner, .. } = admission else {
            return Err(io::Error::other(FIXTURE_ERROR));
        };
        Ok(Self {
            live,
            owner: Some(owner),
            state,
            work: Some(work),
        })
    }

    /// Transfer only the Send worker half while retaining completion custody locally.
    pub(super) fn take_work(&mut self) -> io::Result<ExactPostgresForecastWork> {
        self.work
            .take()
            .ok_or_else(|| io::Error::other(FIXTURE_ERROR))
    }

    /// Reconcile the exact worker result and prove a physical historical estimate was published.
    pub(super) fn finish<E>(
        mut self,
        completion: ExactPostgresForecastResult<E>,
    ) -> io::Result<()> {
        let owner = self
            .owner
            .take()
            .ok_or_else(|| io::Error::other(FIXTURE_ERROR))?;
        let report = finish_exact_postgres_forecast(&mut self.state, owner, completion)
            .map_err(|_| io::Error::other("physical forecast completion identity"))?;
        if !matches!(
            report.observation,
            ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Completed {
                stamped_schedules: 1
            })
        ) || self.state.is_in_flight()
        {
            return Err(io::Error::other("physical forecast terminal outcome"));
        }
        self.live.read(|value| {
            let estimate = value.schedule.slots[0].estimate.as_ref();
            (estimate.is_some_and(|estimate| {
                estimate.source == Some(ForecastSource::Historical) && *estimate != prior_estimate()
            }) && value.forecast_source_updated_at == value.schedule.source_updated_at)
                .then_some(())
                .ok_or_else(|| io::Error::other("physical forecast estimate publication"))
        })
    }
}

struct PhysicalPrivateCrossings(f64);

impl ForecastWorkerPrivateCrossingPort for PhysicalPrivateCrossings {
    /// Bind current physical route metadata to the exact generated fixture occurrence.
    fn observe_private_crossing(
        &mut self,
        _: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Number(
                self.0 - 7_200.0,
            ),
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        }
    }
}

/// Carry the worker-safe half of one exact dispatch through the bounded lane.
struct ComputeCommand {
    input: ForecastWorkerData,
    receipt: ExactForecastCompletionReceipt,
    reply: SyncSender<ComputeReply>,
}

/// Return the actual typed batch output with the same move-only completion receipt.
struct ComputeReply {
    output: Result<ForecastWorkerHeldBatchOutput, BatchError>,
    receipt: ExactForecastCompletionReceipt,
}

/// Describe only fixture-local admission controls and worker work.
enum Command {
    Gate {
        entered: SyncSender<()>,
        release: Receiver<()>,
    },
    Compute(ComputeCommand),
    Probe(SyncSender<()>),
    Stop,
}

/// Own one OS worker and one queued command slot.
struct ComputeLane {
    sender: Option<SyncSender<Command>>,
    worker: Option<JoinHandle<()>>,
}

impl ComputeLane {
    /// Start exactly one named OS worker behind a one-command bounded queue.
    fn start() -> io::Result<Self> {
        let (sender, receiver) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("ferry-forecast-compute-fixture".to_owned())
            .spawn(move || worker_loop(receiver))?;
        Ok(Self {
            sender: Some(sender),
            worker: Some(worker),
        })
    }

    /// Borrow the only bounded admission sender while this lane is live.
    fn sender(&self) -> io::Result<&SyncSender<Command>> {
        self.sender
            .as_ref()
            .ok_or_else(|| io::Error::other(FIXTURE_ERROR))
    }

    /// Stop after all earlier accepted work and join the physical worker.
    fn shutdown(mut self) -> io::Result<()> {
        let sender = self
            .sender
            .take()
            .ok_or_else(|| io::Error::other(FIXTURE_ERROR))?;
        sender
            .send(Command::Stop)
            .map_err(|_| io::Error::other(FIXTURE_ERROR))?;
        drop(sender);
        let worker = self
            .worker
            .take()
            .ok_or_else(|| io::Error::other(FIXTURE_ERROR))?;
        worker.join().map_err(|_| io::Error::other(FIXTURE_ERROR))
    }
}

impl Drop for ComputeLane {
    /// Close admission and join even when a fixture assertion exits early.
    fn drop(&mut self) {
        // closing the sender releases the worker after any accepted command
        drop(self.sender.take());
        // joining prevents a detached fixture worker from surviving failure
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Execute accepted commands serially until explicit stop or sender closure.
fn worker_loop(receiver: Receiver<Command>) {
    // one receiver serializes the sole physical compute lane
    while let Ok(command) = receiver.recv() {
        // each command has one terminal observation before the next admission
        match command {
            Command::Gate { entered, release } => {
                let _ = entered.send(());
                let _ = release.recv();
            }
            Command::Compute(command) => {
                let output = compute_forecast(command.input);
                let _ = command.reply.send(ComputeReply {
                    output,
                    receipt: command.receipt,
                });
            }
            Command::Probe(reply) => {
                let _ = reply.send(());
            }
            Command::Stop => break,
        }
    }
}

/// Poll the fixture's held-only future, which may not suspend on external effects.
fn settle<F: Future>(future: F) -> F::Output {
    // every injected yield and environment read is immediately ready
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("forecast compute fixture suspended"),
    }
}

/// Run one nonempty normalized schedule through the production held batch worker.
fn compute_forecast(
    input: ForecastWorkerData,
) -> Result<ForecastWorkerHeldBatchOutput, BatchError> {
    let historical = crossing(NOW_SECONDS - 604_800.0, 38.0, 12.0);
    let observations = [historical_observation(&historical)];
    let reads = reads(vec![historical]);
    let holidays = BTreeSet::<ForecastLocalDate>::new();
    settle(run_held_forecast_worker_batch(
        ForecastWorkerHeldBatchInput {
            worker: input,
            routes: vec![Some(HeldForecastScheduleRouteInput {
                reads: &reads,
                historical_observations: &observations,
                holidays: &holidays,
                weather_forecast_rows: &[],
                weather_rule_rows: &[],
                tide_forecast_rows: &[],
            })],
            mode: ForecastScheduleDemandShockMode::Off,
            gate: ferry_application::jobs::forecast_capacity_reporting::CapacityReportingGate::On,
            now_milliseconds: NOW_SECONDS * 1_000.0,
        },
        HeldForecastScheduleCoordinatorPorts {
            local_calendar: &mut LocalCalendar,
            projection: &mut Projection,
            pacific_calendar: &mut PacificCalendar,
            pow2: &mut Pow2,
            weight_projection: &mut WeightProjection::default(),
        },
    ))
}

/// Supply a deterministic first-admission clock without process time access.
struct AdmissionClock;

impl ForecastEstimateAsyncClock for AdmissionClock {
    /// Admit at the first exact five-minute boundary.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        300_000
    }
}

/// Supply exact private crossing values while input normalization still owns the occurrence.
struct PrivateCrossings;

impl ForecastWorkerPrivateCrossingPort for PrivateCrossings {
    /// Bind one int4 route observation and its finite reporting start.
    fn observe_private_crossing(
        &mut self,
        _: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Number(
                NOW_SECONDS - 7_200.0,
            ),
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        }
    }
}

/// Project all held schedule times through one fixed local authority identity.
struct Projection;

impl HeldForecastScheduleProjection<(), u8, u8> for Projection {
    type Error = Infallible;

    /// Match the local calendar identity retained by the route reads.
    fn binding(&self) -> u8 {
        7
    }

    /// Convert the source sailing to the held hour and local clock.
    fn slot_time(&mut self, seconds: f64) -> Result<HeldForecastSlotClock, Self::Error> {
        Ok(HeldForecastSlotClock {
            time_milliseconds: seconds * 1_000.0,
            hour_seconds: (seconds / 3_600.0).floor() * 3_600.0,
            local_hour: LOCAL_TIME.hour,
            local_minute: LOCAL_TIME.minute,
        })
    }

    /// Preserve the source yield boundary without an external executor.
    fn yield_estimate_refresh(&mut self) -> impl Future<Output = ()> {
        ready(())
    }

    /// Return a neutral held profile for this isolated route.
    fn profile<'a>(
        &mut self,
        _: HeldForecastProfileInput<'a, (), u8>,
    ) -> Result<ForecastHistoricalScheduledProfile<'a>, Self::Error> {
        Ok(ForecastHistoricalScheduledProfile {
            calendar_total_pressure: 0.0,
            days_until_holiday: None,
            holiday_name: None,
            is_holiday_date: false,
            is_holiday_window: false,
            local: LOCAL_TIME,
            school_break_name: None,
            school_break_pressure: 0.0,
            sports_event_pressure: 0.0,
            sports_team_name: None,
            summer_weekend_pressure: 0.0,
            terminal: None,
        })
    }

    /// Produce a deterministic label if a future fixture adds cancellation.
    fn format_cancelled_label(&mut self, _: HeldForecastSlotClock) -> String {
        "cancelled".to_owned()
    }
}

/// Provide fixed local calendar fields for candidate selection.
struct LocalCalendar;

impl ForecastLocalCalendarProjection for LocalCalendar {
    type Error = Infallible;
    type Identity = u8;

    /// Identify the same held local authority used by projection.
    fn identity(&self) -> u8 {
        7
    }

    /// Return the fixed valid fixture calendar.
    fn project_local_millis(
        &mut self,
        _: f64,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        Ok(ForecastLocalCalendar::new(2026, 6, 22, 8))
    }

    /// Shift only within the small valid fixture date window.
    fn shift_local_days(
        &mut self,
        _: f64,
        days: i8,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        Ok(ForecastLocalCalendar::new(
            2026,
            6,
            (22_i8 + days).try_into().expect("fixture date"),
            8,
        ))
    }
}

/// Satisfy the disabled demand-shock port with valid held calendar evidence.
struct PacificCalendar;

impl DemandShockPacificProjection for PacificCalendar {
    type Error = Infallible;
    type Identity = u8;

    /// Identify the one fixture Pacific projection.
    fn identity(&self) -> u8 {
        3
    }

    /// Return one valid service-calendar observation if demand shock is enabled later.
    fn project_pacific_service_calendar(
        &mut self,
        _: f64,
    ) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error> {
        Ok(DemandShockPacificServiceCalendar::new(
            8,
            6,
            "2026-06-22".to_owned(),
            1,
        ))
    }
}

impl DemandShockCohortCalendarPort for PacificCalendar {
    /// Return bounded cohort starts without observing a machine clock.
    fn observe_cohort_calendar(
        &mut self,
        _: f64,
    ) -> Result<DemandShockCohortCalendarObservation, Self::Error> {
        Ok(DemandShockCohortCalendarObservation {
            recent_start: NOW_SECONDS - 21.0 * 86_400.0,
            reference_start: NOW_SECONDS - 730.0 * 86_400.0,
        })
    }
}

/// Provide the exact host binary exponent primitive if demand shock is enabled later.
struct Pow2;

impl ForecastDemandShockPow2Port for Pow2 {
    /// Evaluate binary exponentiation without provider or process traffic.
    fn pow2(&mut self, exponent: f64) -> f64 {
        exponent.exp2()
    }
}

/// Count actual historical weight requests made by the production estimator.
#[derive(Default)]
struct WeightProjection(Cell<usize>);

impl ForecastHistoricalWeightProjection for WeightProjection {
    type Error = Infallible;

    /// Return the neutral weight profile for the one retained historical crossing.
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
            local: LOCAL_TIME,
            target_minus_crossing_weeks: 2.0,
        })
    }
}

/// Construct the complete canonical vessel required by the exact live owner.
pub(super) fn vessel() -> Vessel {
    Vessel {
        abbreviation: String::new(),
        arriving_terminal_id: None,
        beam: String::new(),
        class_id: String::new(),
        departed_time: None,
        departing_terminal_id: None,
        departure_delta: None,
        docked_time: None,
        estimated_arrival_time: None,
        gps_delay: None,
        has_car_deck_restroom: false,
        has_elevator: false,
        has_galley: false,
        has_restroom: false,
        has_wi_fi: false,
        heading: None,
        horsepower: 0.0,
        id: "fixture-vessel".to_owned(),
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
        name: "Fixture".to_owned(),
        passenger_capacity: 0.0,
        scheduled_departure_time: None,
        speed: 0.0,
        tall_vehicle_capacity: 30.0,
        vehicle_capacity: 130.0,
        vessel_watch_url: String::new(),
        weight: 0.0,
        year_built: 0.0,
        year_rebuilt: None,
    }
}

/// Construct one canonical crossing for both live and historical inputs.
fn crossing(time: f64, drive: f64, reserve: f64) -> Crossing {
    Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: None,
        departure_id: "5".to_owned(),
        departure_time: time,
        drive_up_capacity: drive,
        capacity_report_updated_at: Some(Some(NOW_SECONDS - 1_801.0)),
        has_drive_up: true,
        has_reservations: true,
        is_cancelled: false,
        reservable_capacity: reserve,
        total_capacity: 100.0,
        vessel_id: None,
        vessel_name: None,
    }
}

/// Retain a distinguishable precompute estimate on the live source object.
const fn prior_estimate() -> CrossingEstimate {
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

/// Construct the one nonempty exact live schedule used for admission.
fn live_schedule() -> ExactForecastLiveScheduleHandle {
    ExactForecastLiveScheduleHandle::new(ExactForecastLiveSchedule {
        schedule: Schedule {
            date: "2026-06-22".to_owned(),
            key: "physical-forecast-compute".to_owned(),
            valid_range: None,
            slots: vec![Slot {
                allows_passengers: true,
                allows_vehicles: true,
                arrival_time: None,
                cancellation_reason: None,
                crossing: Some(crossing(SAILING_SECONDS, 60.0, 40.0)),
                estimate: Some(prior_estimate()),
                has_passed: false,
                mate_id: "14".to_owned(),
                time: SAILING_SECONDS,
                vessel: vessel(),
                vessel_position: None,
                tide: None,
                weather: None,
                wuid: "physical-forecast-slot".to_owned(),
            }],
            terminal_id: "5".to_owned(),
            mate_id: "14".to_owned(),
            source_updated_at: Some(Some(NOW_SECONDS + 0.125)),
        },
        forecast_source_updated_at: Some(Some(NOW_SECONDS - 1.0)),
    })
}

/// Construct a future physical source against the verifier's actual wall clock.
fn physical_live_schedule(now_seconds: f64) -> io::Result<ExactForecastLiveScheduleHandle> {
    let sailing_seconds = now_seconds + 86_400.0;
    let date = ForecastPacificCalendar::project_service_date(sailing_seconds)
        .map_err(|_| io::Error::other(FIXTURE_ERROR))?
        .ok_or_else(|| io::Error::other(FIXTURE_ERROR))?;
    let crossing = Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: None,
        departure_id: "5".to_owned(),
        departure_time: sailing_seconds,
        drive_up_capacity: 60.0,
        capacity_report_updated_at: Some(Some(now_seconds - 1_801.0)),
        has_drive_up: true,
        has_reservations: true,
        is_cancelled: false,
        reservable_capacity: 40.0,
        total_capacity: 100.0,
        vessel_id: None,
        vessel_name: None,
    };
    Ok(ExactForecastLiveScheduleHandle::new(
        ExactForecastLiveSchedule {
            schedule: Schedule {
                date,
                key: "physical-postgres-forecast".to_owned(),
                valid_range: None,
                slots: vec![Slot {
                    allows_passengers: true,
                    allows_vehicles: true,
                    arrival_time: None,
                    cancellation_reason: None,
                    crossing: Some(crossing),
                    estimate: Some(prior_estimate()),
                    has_passed: false,
                    mate_id: "14".to_owned(),
                    time: sailing_seconds,
                    vessel: vessel(),
                    vessel_position: None,
                    tide: None,
                    weather: None,
                    wuid: "physical-postgres-slot".to_owned(),
                }],
                terminal_id: "5".to_owned(),
                mate_id: "14".to_owned(),
                source_updated_at: Some(Some(now_seconds)),
            },
            forecast_source_updated_at: Some(Some(now_seconds - 1.0)),
        },
    ))
}

/// Construct the already-held reads consumed by the real schedule coordinator.
fn reads(crossings: Vec<Crossing>) -> Reads {
    ForecastScheduleReadsReady {
        terminal: Some(()),
        route: ForecastRouteReadKey {
            departure_id: "5".to_owned(),
            arrival_id: "14".to_owned(),
        },
        start_time: NOW_SECONDS - 100_000_000.0,
        crossings,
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
        calendar_binding: 7,
    }
}

/// Bind private historical values to the exact canonical crossing occurrence.
fn historical_observation(crossing: &Crossing) -> ForecastHistoricalComparableObservation {
    ForecastHistoricalComparableObservation {
        arrival_id: ForecastWorkerRawRouteId::Int4(14),
        audit_id: ForecastHistoricalAuditId::Number(1.0),
        capacities: ForecastHistoricalRawCapacities {
            drive_up_capacity: Some(crossing.drive_up_capacity),
            reservable_capacity: Some(crossing.reservable_capacity),
            total_capacity: Some(crossing.total_capacity),
        },
        departure_id: ForecastWorkerRawRouteId::Int4(5),
    }
}

/// Admit one exact request while retaining the non-Send live custody on this thread.
fn admit(
    state: &mut ForecastEstimateAsyncState,
    live: &ExactForecastLiveScheduleHandle,
) -> io::Result<(
    ForecastWorkerData,
    ExactForecastCompletionReceipt,
    ExactForecastCompletionCustody,
)> {
    let started = start_exact_forecast_async(
        state,
        std::slice::from_ref(live),
        &mut AdmissionClock,
        &mut PrivateCrossings,
    );
    // the fresh nonempty fixture must produce exactly one held task
    let ExactForecastAsyncStart::Held(task) = started else {
        return Err(io::Error::other(FIXTURE_ERROR));
    };
    let (request, custody) = task.split();
    let (input, receipt) = request.into_parts();
    Ok((input, receipt, custody))
}

/// Require a worker payload to be transferable without owner-only live state.
fn assert_send<T: Send>() {}

/// Receive one bounded response without allowing an isolated worker to hang the command.
fn receive<T>(receiver: &Receiver<T>) -> io::Result<T> {
    receiver.recv_timeout(WAIT_LIMIT).map_err(|error| {
        // preserve timeout versus disconnect only within the local diagnostic message
        let message = match error {
            RecvTimeoutError::Timeout => "forecast compute fixture timed out",
            RecvTimeoutError::Disconnected => "forecast compute fixture disconnected",
        };
        io::Error::other(message)
    })
}

/// Verify bounded admission, typed compute, local completion, and joined teardown.
pub(super) fn verify() -> io::Result<()> {
    assert_send::<ForecastWorkerData>();
    assert_send::<ExactForecastCompletionReceipt>();
    assert_send::<ForecastWorkerHeldBatchOutput>();

    let live = live_schedule();
    let source_revision = live.read(|value| value.schedule.source_updated_at);
    let mut state = ForecastEstimateAsyncState::new();
    let (input, receipt, custody) = admit(&mut state, &live)?;
    let lane = ComputeLane::start()?;

    let (entered_sender, entered_receiver) = mpsc::sync_channel(0);
    let (release_sender, release_receiver) = mpsc::sync_channel(0);
    lane.sender()?
        .send(Command::Gate {
            entered: entered_sender,
            release: release_receiver,
        })
        .map_err(|_| io::Error::other(FIXTURE_ERROR))?;
    receive(&entered_receiver)?;

    let (reply_sender, reply_receiver) = mpsc::sync_channel(0);
    lane.sender()?
        .try_send(Command::Compute(ComputeCommand {
            input,
            receipt,
            reply: reply_sender,
        }))
        .map_err(|_| io::Error::other(FIXTURE_ERROR))?;
    let (probe_sender, _probe_receiver) = mpsc::sync_channel(0);
    // a blocked worker plus one queued compute must reject the next admission
    if !matches!(
        lane.sender()?.try_send(Command::Probe(probe_sender)),
        Err(TrySendError::Full(Command::Probe(_)))
    ) {
        return Err(io::Error::other(FIXTURE_ERROR));
    }
    release_sender
        .send(())
        .map_err(|_| io::Error::other(FIXTURE_ERROR))?;

    let ComputeReply { output, receipt } = receive(&reply_receiver)?;
    let output = output.map_err(|_| io::Error::other(FIXTURE_ERROR))?;
    let [snapshot] = output.snapshots.as_slice() else {
        return Err(io::Error::other(FIXTURE_ERROR));
    };
    let [computed_slot] = snapshot.slots.as_slice() else {
        return Err(io::Error::other(FIXTURE_ERROR));
    };
    let computed_estimate = computed_slot
        .estimate
        .clone()
        .ok_or_else(|| io::Error::other(FIXTURE_ERROR))?;
    // prove this is a historical estimator result rather than the prior source value
    if snapshot.key != "physical-forecast-compute"
        || snapshot.source_updated_at != source_revision
        || computed_slot.time != SAILING_SECONDS
        || computed_estimate.source != Some(ForecastSource::Historical)
        || computed_estimate == prior_estimate()
    {
        return Err(io::Error::other(FIXTURE_ERROR));
    }

    lane.shutdown()?;
    let completion = receipt.observe(ExactForecastComputeOutcome::Success(output.snapshots));
    let observed = complete_exact_forecast_async(&mut state, custody, completion);
    // only the owner thread may reconcile the returned snapshots into the live Rc
    if !matches!(
        observed,
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Completed {
            stamped_schedules: 1
        })
    ) || state.is_in_flight()
    {
        return Err(io::Error::other(FIXTURE_ERROR));
    }
    live.read(|value| {
        (value.schedule.slots[0].estimate.as_ref() == Some(&computed_estimate)
            && value.forecast_source_updated_at == source_revision)
            .then_some(())
            .ok_or_else(|| io::Error::other(FIXTURE_ERROR))
    })
}
