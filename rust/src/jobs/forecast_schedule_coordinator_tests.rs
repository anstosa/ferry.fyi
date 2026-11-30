use super::*;

use std::{
    cell::Cell,
    convert::Infallible,
    future::ready,
    pin::pin,
    task::{Context, Poll, Waker},
};

use crate::{
    contract::{CrossingEstimate, ForecastSource, Schedule, Slot, SlotWeather, Vessel, VesselInfo},
    jobs::{
        forecast_candidate_telemetry::create_forecast_candidate_telemetry,
        forecast_demand_shock_cohorts::DemandShockCohortCalendarObservation,
        forecast_demand_shock_history::{
            DemandShockPacificProjection, DemandShockPacificServiceCalendar,
        },
        forecast_exact_cache_identity::apply_exact_forecast_snapshots,
        forecast_historical_candidates::ForecastLocalCalendar,
        forecast_historical_sample_preparation::{
            ForecastHistoricalAuditId, ForecastHistoricalRawCapacities,
            ForecastHistoricalWeightOccurrence,
        },
        forecast_historical_sample_weight::{
            ForecastHistoricalSampleWeightCrossing, ForecastWeightDemandProfile,
            ForecastWeightHolidayFlags, ForecastWeightLocalTime,
        },
        forecast_schedule_read_prepare::{
            ForecastCalibrationReadValue, ForecastRouteReadKey, HistoricalRecordSummary,
        },
        forecast_weather_capacity_adjustment::HeldWeatherConditions,
        forecast_worker_input::{
            ForecastCapacityReportingStartedAtObservation, ForecastWorkerCrossingIdentity,
            ForecastWorkerData, ForecastWorkerPrivateCrossingObservation,
            ForecastWorkerPrivateCrossingPort, ForecastWorkerRawRouteId,
            normalize_forecast_worker_input,
        },
    },
};

const NOW: f64 = 1_782_154_800.0;
const FIRST: f64 = NOW + 3600.25;
const SECOND: f64 = NOW + 7200.5;
const THIRD: f64 = NOW + 10_800.75;
const LOCAL: ForecastWeightLocalTime = ForecastWeightLocalTime {
    hour: 8.0,
    minute: 0.0,
    month: 7.0,
    ordinal: 185.0,
    utc_offset_minutes: -420.0,
};

/// Finish only a fixture whose isolated operations are ready.
fn settle<F: Future>(future: F) -> F::Output {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("held test authorities unexpectedly suspended"),
    }
}

/// Provide the canonical vessel capacities used by a slot without a crossing.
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

/// Make one canonical crossing with an old report and exact raw departure.
fn crossing(time: f64, drive: f64, reserve: f64, cancelled: bool) -> Crossing {
    Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: None,
        departure_id: "5".to_owned(),
        departure_time: time,
        drive_up_capacity: drive,
        capacity_report_updated_at: Some(Some(NOW - 1801.0)),
        has_drive_up: true,
        has_reservations: true,
        is_cancelled: cancelled,
        reservable_capacity: reserve,
        total_capacity: 100.0,
        vessel_id: None,
        vessel_name: None,
    }
}

/// Model a previous estimate retained when no new source exists.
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

/// Create one source-ordered sailing retaining its original optional forecast fields.
fn slot(time: f64, crossing: Option<Crossing>) -> Slot {
    Slot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: None,
        cancellation_reason: None,
        crossing,
        estimate: Some(old_estimate()),
        has_passed: false,
        mate_id: "14".to_owned(),
        time,
        vessel: vessel(),
        vessel_position: None,
        tide: None,
        weather: Some(SlotWeather {
            cloud_cover_percent: None,
            high_temperature_c: Some(99.0),
            precipitation_mm: None,
            temperature_c: Some(99.0),
            wind_gust_kmh: None,
            wind_speed_kmh: None,
        }),
        wuid: "same-label".to_owned(),
    }
}

/// Construct the canonical schedule with a fractional source revision.
fn schedule(slots: Vec<Slot>) -> Schedule {
    Schedule {
        date: "2026-06-22".to_owned(),
        key: "held-schedule".to_owned(),
        valid_range: None,
        slots,
        terminal_id: "5".to_owned(),
        mate_id: "14".to_owned(),
        source_updated_at: Some(Some(NOW + 0.125)),
    }
}

struct Private;

impl ForecastWorkerPrivateCrossingPort for Private {
    /// Bind exact private reporting state to each canonical live report.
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

/// Normalize the schedule through the same generated worker-input boundary.
fn worker(schedule: Schedule) -> ForecastWorkerData {
    normalize_forecast_worker_input(vec![schedule], &mut Private).expect("worker input")
}

type Reads = ForecastScheduleReadsReady<(), u8, Crossing, u8, Option<f64>>;

/// Construct a settled route read bundle with a held calibration and one event.
fn reads(crossings: Vec<Crossing>) -> Reads {
    Reads {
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
        calendar_binding: 7,
    }
}

/// Retain audited raw capacities and IDs for the exact historical crossing.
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
    labels: usize,
}

/// Convert a fixture clock in an explicitly held fixed-hour environment.
fn hour(seconds: f64) -> f64 {
    (seconds / 3600.0).floor() * 3600.0
}

impl HeldForecastScheduleProjection<(), u8, u8> for Projection {
    type Error = Infallible;

    /// Use the fixture local calendar identity shared by the route reads.
    fn binding(&self) -> u8 {
        7
    }

    /// Record each original slot in source order and return its held clock.
    fn slot_time(&mut self, seconds: f64) -> Result<HeldForecastSlotClock, Self::Error> {
        self.times.push(seconds);
        Ok(HeldForecastSlotClock {
            time_milliseconds: seconds * 1000.0,
            hour_seconds: hour(seconds),
            local_hour: LOCAL.hour,
            local_minute: LOCAL.minute,
        })
    }

    /// Record each original yield without spawning a process.
    fn yield_estimate_refresh(&mut self) -> impl Future<Output = ()> {
        self.yielded += 1;
        ready(())
    }

    /// Check held route/event custody and expose a neutral observed demand profile.
    fn profile<'a>(
        &mut self,
        input: HeldForecastProfileInput<'a, (), u8>,
    ) -> Result<ForecastHistoricalScheduledProfile<'a>, Self::Error> {
        self.profiles += 1;
        assert_eq!(input.departure_id, "5");
        assert_eq!(input.arrival_id, "14");
        assert_eq!(input.events, [17]);
        assert!(input.terminal.is_some() && input.holidays.is_empty());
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

    /// Format only the cancelled departure that actually completed.
    fn format_cancelled_label(&mut self, clock: HeldForecastSlotClock) -> String {
        self.labels += 1;
        assert_eq!(clock.time_milliseconds, FIRST * 1000.0);
        "8:00 PM".to_owned()
    }
}

struct Local;

impl ForecastLocalCalendarProjection for Local {
    type Error = Infallible;
    type Identity = u8;

    /// Use the same checked calendar identity as the held schedule reads.
    fn identity(&self) -> u8 {
        7
    }

    /// Provide the measured local weekday and hour for this closed fixture.
    fn project_local_millis(
        &mut self,
        _millis: f64,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        Ok(ForecastLocalCalendar::new(2026, 6, 22, 8))
    }

    /// Supply nonholiday local dates for the two-day window checks.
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

    /// Identify the held Pacific context without inspecting process settings.
    fn identity(&self) -> u8 {
        3
    }

    /// Observe the exact held Pacific service day and count actual index work.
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
    /// Supply already-held cohort bounds for optional shadow calculations.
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
    /// Reject unexpected decay for the empty/reference-free test inputs.
    fn pow2(&mut self, _exponent: f64) -> f64 {
        panic!("fixture requires no historical decay")
    }
}

#[derive(Default)]
struct Weight(Cell<usize>);

impl ForecastHistoricalWeightProjection for Weight {
    type Error = std::convert::Infallible;

    /// Return a stable nonzero projection for each exact cache miss.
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

/// Build one held weather context row without reading any upstream source.
fn weather(seconds: f64, temperature: f64) -> HeldWeatherForecastRow {
    HeldWeatherForecastRow {
        forecast_for_seconds: hour(seconds),
        weather: HeldWeatherConditions {
            cloud_cover_percent: None,
            precipitation_mm: None,
            temperature_c: Some(temperature),
            wind_gust_kmh: None,
            wind_speed_kmh: None,
        },
    }
}

/// Run the actual coordinator without any effect or live root.
fn run(
    worker: &ForecastWorkerScheduleInput,
    route: Option<HeldForecastScheduleRouteInput<'_, (), u8, u8>>,
    mode: ForecastScheduleDemandShockMode,
    projection: &mut Projection,
    pacific: &mut Pacific,
    weight: &mut Weight,
) -> Result<
    (ExactForecastScheduleSnapshot, ForecastCandidateTelemetry),
    HeldForecastScheduleError<Infallible, Infallible, Infallible>,
> {
    let mut telemetry = create_forecast_candidate_telemetry();
    let snapshot = settle(run_held_forecast_schedule(
        HeldForecastScheduleInput {
            worker_schedule: worker,
            route,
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
        &mut telemetry,
    ))?;
    Ok((snapshot, telemetry))
}

/// Preserve source order, fractional clocks, missing estimates and sequential cancellation carry.
#[test]
fn whole_schedule_output_uses_real_rollover_weather_and_exact_cache_numbers() {
    let original = schedule(vec![
        slot(FIRST, Some(crossing(FIRST, 30.0, 10.0, true))),
        slot(SECOND, Some(crossing(SECOND, 70.0, 10.0, false))),
        slot(THIRD, None),
        slot(SECOND, Some(crossing(SECOND, 70.0, 10.0, false))),
    ]);
    let worker = worker(original.clone());
    let ready = reads(Vec::new());
    let mut projection = Projection::default();
    let mut pacific = Pacific::default();
    let weather = [
        weather(FIRST, 40.0),
        weather(FIRST, 8.0),
        weather(SECOND, 17.0),
    ];
    let (result, telemetry) = run(
        &worker.schedules()[0],
        Some(HeldForecastScheduleRouteInput {
            reads: &ready,
            historical_observations: &[],
            holidays: &BTreeSet::new(),
            weather_forecast_rows: &weather,
            weather_rule_rows: &[],
            tide_forecast_rows: &[],
        }),
        ForecastScheduleDemandShockMode::Off,
        &mut projection,
        &mut pacific,
        &mut Weight::default(),
    )
    .expect("complete schedule");
    assert_eq!(projection.times, [FIRST, SECOND, THIRD, SECOND]);
    assert_eq!(projection.yielded, 5);
    assert_eq!(projection.profiles, 3);
    assert_eq!(projection.labels, 1);
    assert_eq!(pacific.projected, 0);
    assert_eq!(telemetry.probability_after, [0.0; 4]);
    assert_eq!(result.source_updated_at, Some(Some(NOW + 0.125)));
    assert_eq!(
        result
            .slots
            .iter()
            .map(|slot| slot.time)
            .collect::<Vec<_>>(),
        projection.times
    );
    assert_eq!(
        result.slots[0].estimate.as_ref().unwrap().source,
        Some(ForecastSource::Disruption)
    );
    let adjusted = result.slots[1]
        .estimate
        .as_ref()
        .expect("next sailing estimate");
    assert_eq!(adjusted.drive_up_capacity, 34.0);
    assert!(
        adjusted
            .factors
            .as_ref()
            .unwrap()
            .iter()
            .any(|factor| factor.detail == "8:00 PM")
    );
    assert_eq!(
        result.slots[1].weather.as_ref().unwrap().high_temperature_c,
        Some(17.0)
    );
    assert_eq!(result.slots[2].estimate, Some(old_estimate()));
    assert_eq!(result.slots[2].weather, None);
    assert_eq!(
        result.slots[3].estimate.as_ref().unwrap().drive_up_capacity,
        70.0
    );
    emit_oracle(&result, projection.yielded, projection.labels);
    let mut stale = original.clone();
    stale.source_updated_at = Some(Some(NOW + 0.25));
    let mut live = [original, stale.clone()];
    apply_exact_forecast_snapshots(&mut live, &[result]);
    assert_eq!(
        live[0].slots[1]
            .estimate
            .as_ref()
            .unwrap()
            .drive_up_capacity,
        70.0
    );
    assert_eq!(live[0].slots[2].weather, None);
    assert_eq!(live[1], stale);
}

/// Encode complete numeric slot identity and selected outputs without decimal conversion.
fn emit_oracle(result: &ExactForecastScheduleSnapshot, yielded: usize, labels: usize) {
    /// Print optional binary64 bits for the source differential.
    fn number(value: Option<f64>) -> String {
        value.map_or_else(
            || "-".to_owned(),
            |value| format!("{:016x}", value.to_bits()),
        )
    }
    println!("held schedule oracle begin");
    println!(
        "{}\t{}\t{yielded}\t{labels}",
        result.key,
        number(result.source_updated_at.flatten())
    );
    // compare all sailings before the original cache collapses duplicate keys
    for slot in &result.slots {
        let estimate = slot
            .estimate
            .as_ref()
            .expect("retained or replaced estimate");
        let rollover_label = estimate
            .factors
            .as_ref()
            .and_then(|factors| {
                factors
                    .iter()
                    .find(|factor| factor.label == "High demand due to previous cancellation")
            })
            .map_or("-", |factor| factor.detail.as_str());
        println!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{rollover_label}",
            number(Some(slot.time)),
            estimate.source.map_or("-", ForecastSource::as_str),
            number(Some(estimate.drive_up_capacity)),
            number(estimate.reservable_capacity),
            number(estimate.full_probability),
            number(
                slot.weather
                    .as_ref()
                    .and_then(|weather| weather.temperature_c)
            ),
            number(
                slot.weather
                    .as_ref()
                    .and_then(|weather| weather.high_temperature_c)
            ),
        );
    }
    println!("held schedule oracle end");
}

/// Build actual historical and demand indexes once and publish per-slot results in shadow.
#[test]
fn history_and_candidate_mode_reach_the_complete_schedule() {
    let worker = worker(schedule(vec![
        slot(FIRST, Some(crossing(FIRST, 60.0, 40.0, false))),
        slot(FIRST, Some(crossing(FIRST, 60.0, 40.0, false))),
    ]));
    let ready = reads(vec![crossing(NOW - 604_800.0, 38.0, 12.0, false)]);
    let observations = [observation(&ready.crossings[0])];
    let mut projection = Projection::default();
    let mut pacific = Pacific::default();
    let mut weight = Weight::default();
    let (result, telemetry) = run(
        &worker.schedules()[0],
        Some(HeldForecastScheduleRouteInput {
            reads: &ready,
            historical_observations: &observations,
            holidays: &BTreeSet::new(),
            weather_forecast_rows: &[],
            weather_rule_rows: &[],
            tide_forecast_rows: &[],
        }),
        ForecastScheduleDemandShockMode::Shadow,
        &mut projection,
        &mut pacific,
        &mut weight,
    )
    .expect("historical whole schedule");
    assert_eq!(projection.profiles, 1);
    assert_eq!(weight.0.get(), 2);
    assert!(pacific.projected >= 1);
    assert!(
        result
            .slots
            .iter()
            .all(|slot| slot.estimate.as_ref().unwrap().source == Some(ForecastSource::Historical))
    );
    assert_eq!(telemetry.suppressed_all_open_rows, 2.0);
    assert_eq!(telemetry.stale_all_open_rows, 2.0);
    assert_eq!(telemetry.probability_after.iter().sum::<f64>(), 2.0);
}

/// Empty input must not require any held reads; missing nonempty input fails closed.
#[test]
fn empty_schedule_never_observes_calendar_or_route_data() {
    let worker_data = worker(schedule(Vec::new()));
    let mut projection = Projection::default();
    let (empty, _) = run(
        &worker_data.schedules()[0],
        None,
        ForecastScheduleDemandShockMode::On,
        &mut projection,
        &mut Pacific::default(),
        &mut Weight::default(),
    )
    .expect("empty source schedules get an empty forecast snapshot");
    assert!(empty.slots.is_empty() && projection.times.is_empty());
    let nonempty = worker(schedule(vec![slot(FIRST, None)]));
    let missing = run(
        &nonempty.schedules()[0],
        None,
        ForecastScheduleDemandShockMode::Off,
        &mut projection,
        &mut Pacific::default(),
        &mut Weight::default(),
    );
    assert!(matches!(
        missing,
        Err(HeldForecastScheduleError::MissingRoute)
    ));
    assert!(projection.times.is_empty());
}
