use super::*;

use crate::{
    contract::{Crossing, CrossingEstimate, Slot, SlotTide, SlotWeather, Vessel, VesselInfo},
    jobs::{
        forecast_exact_cache_identity::ExactForecastSlotSnapshot,
        forecast_worker_input::{
            ForecastCapacityReportingStartedAtObservation, ForecastWorkerCrossingIdentity,
            ForecastWorkerPrivateCrossingObservation, ForecastWorkerRawRouteId,
        },
    },
};

/// Provide only the generated vessel values needed to hold one detached slot.
fn vessel() -> Vessel {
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
        id: "test".to_owned(),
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
        name: String::new(),
        passenger_capacity: 0.0,
        scheduled_departure_time: None,
        speed: 0.0,
        tall_vehicle_capacity: 0.0,
        vehicle_capacity: 0.0,
        vessel_watch_url: String::new(),
        weight: 0.0,
        year_built: 0.0,
        year_rebuilt: None,
    }
}

/// Encode one distinguishable nullable estimate record without changing its TS type.
const fn estimate(drive: f64) -> CrossingEstimate {
    CrossingEstimate {
        confidence: None,
        drive_up_capacity: drive,
        factors: None,
        full_probability: None,
        full_risk: None,
        reservable_capacity: None,
        route_class: None,
        sample_size: None,
        source: None,
    }
}

/// Encode the same original held numerical tide observation as the TypeScript fixture.
fn tide(level: f64) -> SlotTide {
    SlotTide {
        arrival_station_id: None,
        arrival_water_level_m: None,
        lowest_water_level_m: None,
        station_id: "fixture".to_owned(),
        water_level_m: Some(level),
    }
}

/// Encode the same original held numerical weather observation as the TypeScript fixture.
const fn weather(temperature: f64) -> SlotWeather {
    SlotWeather {
        cloud_cover_percent: None,
        high_temperature_c: None,
        precipitation_mm: None,
        temperature_c: Some(temperature),
        wind_gust_kmh: None,
        wind_speed_kmh: None,
    }
}

/// Reuse the original time and unrelated identity while forecast fields can change.
fn slot(time: f64, drive: f64, wuid: &str) -> Slot {
    Slot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: None,
        cancellation_reason: None,
        crossing: None,
        estimate: Some(estimate(drive)),
        has_passed: false,
        mate_id: "14".to_owned(),
        time,
        vessel: vessel(),
        vessel_position: None,
        tide: Some(tide(drive)),
        weather: Some(weather(drive)),
        wuid: wuid.to_owned(),
    }
}

/// Bind a source revision and a distinguishable earlier forecast stamp.
fn live(
    key: &str,
    revision: Option<Option<f64>>,
    stamp: Option<Option<f64>>,
    slots: Vec<Slot>,
) -> ExactForecastLiveScheduleHandle {
    ExactForecastLiveScheduleHandle::new(ExactForecastLiveSchedule {
        schedule: Schedule {
            date: "schedule-keep".to_owned(),
            key: key.to_owned(),
            valid_range: None,
            slots,
            terminal_id: "5".to_owned(),
            mate_id: "14".to_owned(),
            source_updated_at: revision,
        },
        forecast_source_updated_at: stamp,
    })
}

/// Construct the exact completed worker response for a selected schedule occurrence.
fn snapshot(
    key: &str,
    revision: Option<Option<f64>>,
    slots: &[(f64, f64)],
) -> ExactForecastScheduleSnapshot {
    ExactForecastScheduleSnapshot {
        key: key.to_owned(),
        source_updated_at: revision,
        slots: slots
            .iter()
            .map(|&(time, drive)| ExactForecastSlotSnapshot {
                estimate_capacity: None,
                estimate: Some(estimate(drive)),
                time,
                tide: Some(tide(drive)),
                weather: Some(weather(drive)),
            })
            .collect(),
    }
}

/// Emit the original JavaScript numeric value independently from its bits encoding.
fn number(value: f64) -> String {
    // all NaNs compare unordered as revisions and canonicalize only as Map keys
    if value.is_nan() {
        return "nan".to_owned();
    }
    // preserve the actual signed-zero projection when emitting values
    if value == 0.0 {
        return if value.is_sign_negative() { "-z" } else { "+z" }.to_owned();
    }
    format!("{:016x}", value.to_bits())
}

/// Distinguish undefined, null, and numeric model values.
fn optional(value: Option<Option<f64>>) -> String {
    match value {
        None => "u".to_owned(),
        Some(None) => "n".to_owned(),
        Some(Some(numeric)) => number(numeric),
    }
}

/// Encode one forecast result and unrelated canonical identity in stable test order.
fn encode(live: &ExactForecastLiveScheduleHandle) -> String {
    live.read(|value| {
        let schedule = &value.schedule;
        let fields = schedule
            .slots
            .iter()
            .map(|slot| {
                let forecast = slot.estimate.as_ref().expect("fixture estimate");
                format!(
                    "{}:{}:{}:{}:{}:{}",
                    number(slot.time),
                    number(forecast.drive_up_capacity),
                    optional(forecast.reservable_capacity.map(Some)),
                    optional(slot.tide.as_ref().map(|tide| tide.water_level_m)),
                    optional(slot.weather.as_ref().map(|weather| weather.temperature_c)),
                    slot.wuid,
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "{},{},{},{},[{fields}]",
            schedule.key,
            optional(schedule.source_updated_at),
            optional(value.forecast_source_updated_at),
            schedule.date,
        )
    })
}

/// Run one detached fixture with arbitrary original-object revision changes before reply.
fn emit(
    name: &str,
    schedules: &[ExactForecastLiveScheduleHandle],
    revisions: &[(usize, Option<Option<f64>>)],
    outcome: ExactForecastComputeOutcome,
) {
    let mut state = ForecastEstimateAsyncState::new();
    let (_, receipt, custody) = admit(&mut state, schedules);
    // live input changes happen after the request snapshot was captured
    for &(index, source_updated_at) in revisions {
        schedules[index].mutate_same_object(|live| {
            live.schedule.source_updated_at = source_updated_at;
        });
    }
    let observed = complete_exact_forecast_async(&mut state, custody, receipt.observe(outcome));
    let status = match observed {
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Completed {
            ..
        }) => "ok".to_owned(),
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Failed(
            ForecastEstimateComputeFailure::Worker(error),
        )) => format!("rejected:{error}"),
        _ => panic!("fixture received unexpected custody outcome"),
    };
    assert!(!state.is_in_flight());
    println!(
        "case;{name};{status};{}",
        schedules.iter().map(encode).collect::<Vec<_>>().join("|")
    );
}

/// Compare actual original worker merge and stamp fences over the same held observations.
#[test]
fn detached_exact_completion_differential() {
    use ExactForecastComputeOutcome::{Failed, Success};

    let rev = |value| Some(Some(value));
    let object = |key, revision, time, drive| {
        live(key, revision, None, vec![slot(time, drive, "slot-keep")])
    };
    let time = 100.125;
    println!("forecast exact custody oracle begin");
    emit(
        "merge-current",
        &[object("m", rev(1.25), time, 1.0)],
        &[(0, rev(2.5))],
        Success(vec![snapshot("m", rev(2.5), &[(time, 9.5)])]),
    );
    emit(
        "changed-stale",
        &[object("cs", rev(1.25), time, 2.0)],
        &[(0, rev(2.5))],
        Success(vec![snapshot("cs", rev(1.25), &[(time, 9.0)])]),
    );
    emit(
        "stamp-stale",
        &[object("ss", rev(3.25), time, 3.0)],
        &[],
        Success(vec![snapshot("ss", rev(4.5), &[(time, 9.0)])]),
    );
    emit(
        "no-snapshot",
        &[object("ns", rev(5.125), time, 4.0)],
        &[],
        Success(Vec::new()),
    );
    emit(
        "crossed-duplicates",
        &[
            object("dup", rev(10.25), 0.0, 5.0),
            object("dup", rev(20.5), -0.0, 6.0),
        ],
        &[(0, rev(20.5)), (1, rev(10.25))],
        Success(vec![
            snapshot("dup", rev(20.5), &[(0.0, 8.0)]),
            snapshot("dup", rev(10.25), &[(-0.0, 7.0), (0.0, 9.0)]),
        ]),
    );
    emit(
        "omitted-null",
        &[
            object("u", None, 200.25, 6.0),
            object("n", Some(None), 200.25, 7.0),
        ],
        &[],
        Success(vec![
            snapshot("u", None, &[(200.25, 11.0)]),
            snapshot("n", None, &[(200.25, 12.0)]),
        ]),
    );
    emit(
        "nan-fence",
        &[object("nan", rev(f64::NAN), f64::NAN, 7.0)],
        &[],
        Success(vec![snapshot("nan", rev(f64::NAN), &[(f64::NAN, 12.0)])]),
    );
    let mut zero = snapshot("z", rev(0.0), &[(0.0, f64::NAN)]);
    let mut fraction = snapshot("f", rev(12.125), &[(123.125, 0.1)]);
    // independently retain the worker output's nullable and signed numeric fields
    for exact in [&mut zero, &mut fraction] {
        let slot = &mut exact.slots[0];
        slot.estimate.as_mut().unwrap().reservable_capacity = Some(13.125);
        slot.tide = Some(tide(-0.0));
        slot.weather = Some(weather(0.0));
    }
    emit(
        "exact-values",
        &[
            object("z", rev(-0.0), -0.0, 8.0),
            object("f", rev(12.125), 123.125, 8.0),
        ],
        &[(0, rev(0.0))],
        Success(vec![zero, fraction]),
    );
    emit(
        "failure",
        &[object("fail", rev(30.25), 200.25, 8.0)],
        &[(0, rev(31.5))],
        Failed(ForecastEstimateComputeFailure::Worker(
            "worker-failure".to_owned(),
        )),
    );
    println!("forecast exact custody oracle end");
}

/// Store an admission clock value and count exactly the requested samples.
struct Clock {
    millis: i64,
    reads: usize,
}

impl ForecastEstimateAsyncClock for Clock {
    /// Return the held caller clock without reading machine time.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        self.reads += 1;
        self.millis
    }
}

/// Provide raw int4 IDs and reporting start for worker normalization tests.
#[derive(Default)]
struct Private {
    calls: usize,
    mismatch: bool,
}

impl ForecastWorkerPrivateCrossingPort for Private {
    /// Record exactly one raw observation for each normalized actual crossing.
    fn observe_private_crossing(
        &mut self,
        identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        self.calls += 1;
        assert_eq!(identity.crossing.arrival_id, "14");
        ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(if self.mismatch { 15 } else { 14 }),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Number(
                0.125,
            ),
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        }
    }
}

/// Start an eligible detached task using already-held objects.
fn admit(
    state: &mut ForecastEstimateAsyncState,
    schedules: &[ExactForecastLiveScheduleHandle],
) -> (
    ForecastWorkerData,
    ExactForecastCompletionReceipt,
    ExactForecastCompletionCustody,
) {
    let started = start_exact_forecast_async(
        state,
        schedules,
        &mut Clock {
            millis: 300_000,
            reads: 0,
        },
        &mut Private::default(),
    );
    // a focused fixture uses an exact first eligible admission
    let ExactForecastAsyncStart::Held(task) = started else {
        panic!("eligible closed fixture must be admitted");
    };
    let (request, custody) = task.split();
    let (input, receipt) = request.into_parts();
    (input, receipt, custody)
}

/// Attach one real crossing so prechecked admission has an observable private read.
fn attach_crossing(original: &ExactForecastLiveScheduleHandle) {
    original.mutate_same_object(|live| {
        live.schedule.slots[0].crossing = Some(Crossing {
            arrival_id: "14".to_owned(),
            departure_delta: None,
            departure_id: "5".to_owned(),
            departure_time: 2.5,
            drive_up_capacity: 6.0,
            capacity_report_updated_at: None,
            has_drive_up: true,
            has_reservations: true,
            is_cancelled: false,
            reservable_capacity: 0.0,
            total_capacity: 10.0,
            vessel_id: None,
            vessel_name: None,
        });
    });
}

/// Prove unmatched completion halves and unknown observations cannot clear the active task.
#[test]
fn crossed_and_unknown_results_preserve_original_authority() {
    let schedule_a = live(
        "a",
        Some(Some(1.25)),
        Some(None),
        vec![slot(1.25, 8.0, "a")],
    );
    let schedule_b = live("b", Some(None), None, vec![slot(1.25, 9.0, "b")]);
    let mut a = ForecastEstimateAsyncState::new();
    let mut b = ForecastEstimateAsyncState::new();
    let (_, receipt_a, custody_a) = admit(&mut a, std::slice::from_ref(&schedule_a));
    let (_, receipt_b, custody_b) = admit(&mut b, std::slice::from_ref(&schedule_b));
    let observation = complete_exact_forecast_async(
        &mut a,
        custody_a,
        receipt_b.observe(ExactForecastComputeOutcome::Success(Vec::new())),
    );
    // crossed halves must return both exact owners without effect
    let ExactForecastAsyncObservation::Rejected {
        completion: completion_b,
        custody: custody_a,
    } = observation
    else {
        panic!("crossed generations were accepted");
    };
    assert!(a.is_in_flight() && b.is_in_flight());
    assert_eq!(
        schedule_a.read(|value| value.forecast_source_updated_at),
        Some(None)
    );
    let observation = complete_exact_forecast_async(
        &mut a,
        custody_a,
        receipt_a.observe(ExactForecastComputeOutcome::Unknown(
            "unsettled fixture".to_owned(),
        )),
    );
    // a diagnostic wait is not a terminal failure
    let ExactForecastAsyncObservation::Quarantined(unknown) = observation else {
        panic!("unknown observation released custody");
    };
    assert_eq!(unknown.reason(), "unsettled fixture");
    assert!(a.is_in_flight());
    let mut clock = Clock {
        millis: 700_000,
        reads: 0,
    };
    assert!(matches!(
        start_exact_forecast_async(
            &mut a,
            std::slice::from_ref(&schedule_a),
            &mut clock,
            &mut Private::default()
        ),
        ExactForecastAsyncStart::Skipped(ForecastEstimateSkipReason::InFlight)
    ));
    assert_eq!(clock.reads, 0);
    let (custody_a, completion_a) =
        unknown.observe_authoritative(ExactForecastAuthoritativeOutcome::Success(Vec::new()));
    assert!(matches!(
        complete_exact_forecast_async(&mut a, custody_a, completion_a),
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Completed {
            stamped_schedules: 1
        })
    ));
    assert!(matches!(
        complete_exact_forecast_async(&mut b, custody_b, completion_b),
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Completed {
            stamped_schedules: 1
        })
    ));
    assert!(!a.is_in_flight() && !b.is_in_flight());
    assert_eq!(
        schedule_a.read(|value| value.forecast_source_updated_at),
        Some(Some(1.25))
    );
    assert_eq!(
        schedule_b.read(|value| value.forecast_source_updated_at),
        Some(None)
    );
}

/// Retain the original integer start-rate and avoid exposing partially normalized compute input.
#[test]
fn input_rejection_releases_the_guard_without_rewinding_admission() {
    let original = live(
        "route",
        Some(Some(f64::NAN)),
        Some(None),
        vec![slot(2.5, 6.0, "observed")],
    );
    attach_crossing(&original);
    let mut state = ForecastEstimateAsyncState::new();
    let mut clock = Clock {
        millis: 300_000,
        reads: 0,
    };
    let mut private = Private {
        calls: 0,
        mismatch: true,
    };
    assert!(matches!(
        start_exact_forecast_async(&mut state, &[], &mut clock, &mut private),
        ExactForecastAsyncStart::SkippedEmpty
    ));
    assert_eq!((clock.reads, private.calls), (0, 0));
    assert!(matches!(
        start_exact_forecast_async(
            &mut state,
            std::slice::from_ref(&original),
            &mut clock,
            &mut private
        ),
        ExactForecastAsyncStart::RejectedInput(_)
    ));
    assert!(!state.is_in_flight());
    assert_eq!(state.last_started_at_ms(), 300_000);
    assert_eq!((clock.reads, private.calls), (1, 1));
    clock.millis = 599_999;
    assert!(matches!(
        start_exact_forecast_async(
            &mut state,
            std::slice::from_ref(&original),
            &mut clock,
            &mut private
        ),
        ExactForecastAsyncStart::Skipped(ForecastEstimateSkipReason::Recent)
    ));
    assert_eq!((clock.reads, private.calls), (2, 1));
    clock.millis = 600_000;
    private.mismatch = false;
    let started = start_exact_forecast_async(
        &mut state,
        std::slice::from_ref(&original),
        &mut clock,
        &mut private,
    );
    // a second request at the exact boundary uses real private worker normalization
    let ExactForecastAsyncStart::Held(task) = started else {
        panic!("exact boundary was rejected");
    };
    let (request, custody) = task.split();
    let (input, receipt) = request.into_parts();
    let request = &input.schedules()[0];
    assert_eq!(request.shared().source_updated_at, None);
    assert_eq!(
        request
            .slots()
            .next()
            .unwrap()
            .crossing()
            .unwrap()
            .capacity_reporting_started_at()
            .wire_value(),
        Some(0.125)
    );
    let exit = ForecastEstimateComputeFailure::MissingResponse { exit_code: 1 };
    assert!(matches!(
        complete_exact_forecast_async(
            &mut state,
            custody,
            receipt.observe(ExactForecastComputeOutcome::Failed(exit))
        ),
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Failed(
            ForecastEstimateComputeFailure::MissingResponse { exit_code: 1 }
        ))
    ));
    assert!(!state.is_in_flight());
    assert_eq!(
        original.read(|value| value.forecast_source_updated_at),
        Some(None)
    );
}

/// Preserve the caller's cadence decision while retaining empty and overlap admission guards.
#[test]
fn prechecked_batch_never_reads_a_clock_or_recaptures_an_active_source() {
    let original = live(
        "prechecked",
        Some(Some(2.5)),
        Some(None),
        vec![slot(2.5, 6.0, "prechecked")],
    );
    attach_crossing(&original);
    let mut state = ForecastEstimateAsyncState::new();
    let mut private = Private::default();
    let empty: &[ExactForecastLiveScheduleHandle] = &[];
    assert!(matches!(
        start_exact_prechecked_forecast_async(&mut state, empty, &mut private),
        ExactForecastAsyncStart::SkippedEmpty
    ));
    assert_eq!((state.last_started_at_ms(), private.calls), (0, 0));

    let started = start_exact_prechecked_forecast_async(
        &mut state,
        std::slice::from_ref(&original),
        &mut private,
    );
    let ExactForecastAsyncStart::Held(task) = started else {
        panic!("prechecked nonempty fixture was rejected");
    };
    let (request, custody) = task.split();
    let (_, receipt) = request.into_parts();
    assert_eq!((state.last_started_at_ms(), private.calls), (0, 1));
    assert!(matches!(
        start_exact_prechecked_forecast_async(
            &mut state,
            std::slice::from_ref(&original),
            &mut private
        ),
        ExactForecastAsyncStart::Skipped(ForecastEstimateSkipReason::InFlight)
    ));
    assert_eq!((state.last_started_at_ms(), private.calls), (0, 1));
    assert!(matches!(
        complete_exact_forecast_async(
            &mut state,
            custody,
            receipt.observe(ExactForecastComputeOutcome::Failed(
                ForecastEstimateComputeFailure::MissingResponse { exit_code: 1 }
            ))
        ),
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Failed(
            ForecastEstimateComputeFailure::MissingResponse { exit_code: 1 }
        ))
    ));
    assert!(!state.is_in_flight());
}
