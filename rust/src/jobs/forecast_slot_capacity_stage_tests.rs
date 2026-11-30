//! Verify weather admission, original live ceilings and rollover arithmetic.
#![allow(dead_code)]
#![forbid(unsafe_code)]

mod forecast_capacity_blend;
mod forecast_capacity_reporting;
mod forecast_slot_capacity_stage;

use forecast_capacity_blend::{ForecastCapacityPair, ForecastHistoricalCapacity};
use forecast_capacity_reporting::{CapacityReportingCrossing, CapacityReportingGate};
use forecast_slot_capacity_stage::*;
use std::{
    future::{Future, Ready, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

const NOW: f64 = 1_775_000_000_000.0;
const SLOT: f64 = NOW + 3_600_000.0;

impl ForecastHistoricalCapacity for ForecastCapacityPair {
    /// Return the held historical drive-up capacity.
    fn drive_up_capacity(&self) -> f64 {
        self.drive_up_capacity
    }

    /// Borrow the held nullable reservable capacity.
    fn reservable_capacity(&self) -> Option<f64> {
        self.reservable_capacity
    }
}

/// Record the authorized held weather request and its exact settlement.
struct Weather {
    reply: Result<ForecastCapacityPair, &'static str>,
    requests: Vec<ForecastSlotWeatherAdjustment>,
}

impl ForecastSlotWeatherAdjustmentPort for Weather {
    type Error = &'static str;
    type Adjustment<'a> = Ready<Result<ForecastCapacityPair, Self::Error>>;

    /// Record one request before returning the controlled future.
    fn adjust(&mut self, request: ForecastSlotWeatherAdjustment) -> Self::Adjustment<'_> {
        self.requests.push(request);
        ready(self.reply)
    }
}

/// Poll a ready fixture once without installing an executor.
fn settle<F: Future>(future: F) -> F::Output {
    let mut context = Context::from_waker(Waker::noop());
    match pin!(future).poll(&mut context) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("a controlled ready fixture did not settle"),
    }
}

/// Construct one nullable pair without a hidden reserve value.
const fn pair(drive: f64, reservable: Option<f64>) -> ForecastCapacityPair {
    ForecastCapacityPair {
        drive_up_capacity: drive,
        reservable_capacity: reservable,
    }
}

/// Hold one current report with admitted finite clocks and optional reserve.
fn reported(drive: f64, reservable: Option<f64>, cancelled: bool) -> CapacityReportingCrossing {
    CapacityReportingCrossing {
        capacity_report_updated_at_seconds: Some(NOW / 1_000.0),
        capacity_reporting_started_at_seconds: Some(NOW / 1_000.0 - 600.0),
        drive_up_capacity: drive,
        is_cancelled: cancelled,
        reservable_capacity: reservable,
    }
}

/// Held capacity requests weather once only after a source and before a nonpassed departure.
#[test]
fn held_weather_runs_once_and_only_for_an_eligible_blend() {
    let history = pair(42.0, Some(17.0));
    let input = |historical, has_passed| ForecastSlotCapacityInput {
        gate: CapacityReportingGate::On,
        has_passed,
        historical,
        live: ForecastSlotLive::Absent,
        live_drive_up_ceiling: None,
        live_reservable_ceiling: None,
        now_milliseconds: NOW,
        rollover_demand: 2.0,
        slot_time_milliseconds: SLOT,
        total_capacity: 100.0,
    };
    assert!(
        prepare_held_forecast_slot_capacity(input(None, false), |_| {
            panic!("no blend must not request weather")
        })
        .is_none()
    );
    let past = prepare_held_forecast_slot_capacity(input(Some(&history), true), |_| {
        panic!("passed departures must not request weather")
    })
    .expect("historical capacity");
    assert_eq!(past.adjusted, history);
    let mut calls = 0;
    let weather = pair(32.0, Some(17.0));
    let future = prepare_held_forecast_slot_capacity(input(Some(&history), false), |request| {
        assert_eq!(request.blended, history);
        assert_eq!(request.slot_time_milliseconds, SLOT);
        calls += 1;
        weather
    })
    .expect("weather-adjusted capacity");
    assert_eq!(calls, 1);
    assert_eq!(future.adjusted, weather);
    assert_eq!(future.rollover_adjusted, pair(30.0, Some(17.0)));
}

/// Run one fixture from the same held capacities as the actual TypeScript oracle.
fn execute(
    name: &str,
) -> (
    Result<Option<ForecastSlotCapacityStage>, &'static str>,
    Vec<ForecastSlotWeatherAdjustment>,
) {
    let live = reported(60.0, Some(30.0), false);
    let suppressed = reported(22.0, None, false);
    let cancelled = reported(20.0, Some(7.0), true);
    let signed = reported(-0.0, Some(0.0), false);
    let placeholder = CapacityReportingCrossing {
        capacity_reporting_started_at_seconds: None,
        ..reported(60.0, Some(40.0), false)
    };
    let history = pair(65.0, Some(20.0));
    let (live, history, passed, demand, reply) = match name {
        "empty" => (
            ForecastSlotLive::Absent,
            None,
            false,
            10.0,
            Ok(pair(1.0, None)),
        ),
        "placeholder" => (
            ForecastSlotLive::Reported(&placeholder),
            None,
            false,
            10.0,
            Err("weather not eligible"),
        ),
        "live" => (
            ForecastSlotLive::Reported(&live),
            None,
            false,
            20.5,
            Ok(pair(55.0, Some(12.0))),
        ),
        "suppressed" => (
            ForecastSlotLive::Suppressed(&suppressed),
            Some(&history),
            false,
            35.0,
            Ok(pair(80.0, Some(30.0))),
        ),
        "cancelled" => (
            ForecastSlotLive::Reported(&cancelled),
            None,
            true,
            10.0,
            Err("weather not eligible"),
        ),
        "blended" => (
            ForecastSlotLive::Reported(&live),
            Some(&history),
            false,
            0.0,
            Ok(pair(90.0, Some(80.0))),
        ),
        "signed" => (
            ForecastSlotLive::Suppressed(&signed),
            Some(&history),
            true,
            -0.0,
            Err("weather not eligible"),
        ),
        "weather-failure" => (
            ForecastSlotLive::Reported(&live),
            None,
            false,
            10.0,
            Err("weather fixture unavailable"),
        ),
        _ => panic!("unknown capacity fixture"),
    };
    let mut weather = Weather {
        reply,
        requests: Vec::new(),
    };
    let result = settle(prepare_forecast_slot_capacity(
        ForecastSlotCapacityInput {
            // exercise the actual stateful suppression of a never-started full report
            gate: if name == "placeholder" {
                CapacityReportingGate::On
            } else {
                CapacityReportingGate::Off
            },
            has_passed: passed,
            historical: history,
            live,
            live_drive_up_ceiling: live.original().map(|value| value.drive_up_capacity),
            live_reservable_ceiling: live.original().and_then(|value| value.reservable_capacity),
            now_milliseconds: NOW,
            rollover_demand: demand,
            slot_time_milliseconds: SLOT,
            total_capacity: 100.0,
        },
        &mut weather,
    ));
    (result, weather.requests)
}

/// Encode every finite binary64 value and missing state consistently.
fn num(value: f64) -> String {
    format!("{:016x}", value.to_bits())
}

/// Encode the exact shape of one admitted capacity pair.
fn pair_token(value: ForecastCapacityPair) -> String {
    format!(
        "{},{}",
        num(value.drive_up_capacity),
        value
            .reservable_capacity
            .map_or_else(|| "null".to_owned(), num)
    )
}

/// Encode one complete stage result and all weather observations.
fn protocol(name: &str) -> String {
    let (result, requests) = execute(name);
    let body = match result {
        Ok(None) => "none".to_owned(),
        Err(error) => format!("error:{error}"),
        Ok(Some(stage)) => format!(
            "blend={};adjusted={};constrained={};rolled={};next={}",
            pair_token(stage.blended),
            pair_token(stage.adjusted),
            pair_token(stage.constrained),
            pair_token(stage.rollover_adjusted),
            num(stage.next_rollover_demand)
        ),
    };
    let events: Vec<String> = requests
        .into_iter()
        // preserve the exact pair, original ceilings and timestamp in the trace
        .map(|event| {
            format!(
                "{},{},{},{}",
                pair_token(event.blended),
                num(event.live_drive_up_capacity),
                num(event.live_reservable_capacity),
                num(event.slot_time_milliseconds)
            )
        })
        .collect();
    format!("{name};{body};weather={}", events.join("|"))
}

/// Skip weather entirely for absent sources and passed cancellations.
#[test]
fn source_and_departure_guards_do_not_start_weather() {
    let (empty, requests) = execute("empty");
    assert_eq!(empty.unwrap(), None);
    assert!(requests.is_empty());
    let (placeholder, requests) = execute("placeholder");
    assert_eq!(placeholder.unwrap(), None);
    assert!(requests.is_empty());
    let (cancelled, requests) = execute("cancelled");
    let cancelled = cancelled.unwrap().unwrap();
    assert_eq!(cancelled.blended, cancelled.rollover_adjusted);
    assert_eq!(cancelled.next_rollover_demand, 10.0);
    assert!(requests.is_empty());
}

/// Use the original suppressed crossing for weather ceilings and later cap.
#[test]
fn suppressed_live_uses_history_but_never_disables_original_ceilings() {
    let (result, requests) = execute("suppressed");
    let output = result.unwrap().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].live_drive_up_capacity, 22.0);
    assert_eq!(requests[0].live_reservable_capacity, 100.0);
    assert_eq!(requests[0].blended, pair(65.0, Some(20.0)));
    assert_eq!(output.constrained, pair(22.0, Some(30.0)));
    assert_eq!(output.rollover_adjusted, pair(0.0, Some(17.0)));
    assert_eq!(output.next_rollover_demand.to_bits(), 0.0_f64.to_bits());
}

/// Allow a live-only result while preserving weather failure unchanged.
#[test]
fn live_only_and_typed_weather_failure_keep_their_exact_outcomes() {
    let (live, requests) = execute("live");
    let live = live.unwrap().unwrap();
    assert_eq!(live.blended, pair(60.0, Some(30.0)));
    assert_eq!(live.rollover_adjusted, pair(34.0, Some(12.0)));
    assert_eq!(requests.len(), 1);
    let (failure, requests) = execute("weather-failure");
    assert_eq!(failure, Err("weather fixture unavailable"));
    assert_eq!(requests.len(), 1);
}

/// Preserve negative zero from the operative ceiling and propagate NaN.
#[test]
fn numeric_boundaries_keep_number_semantics() {
    let (signed, requests) = execute("signed");
    assert!(requests.is_empty());
    let signed = signed.unwrap().unwrap();
    assert_eq!(
        signed.rollover_adjusted.drive_up_capacity.to_bits(),
        (-0.0_f64).to_bits()
    );
    assert_eq!(signed.next_rollover_demand.to_bits(), (-0.0_f64).to_bits());
    let history = pair(40.0, None);
    let negative_cap = reported(-0.0, Some(0.0), false);
    let mut weather = Weather {
        reply: Ok(pair(40.0, Some(f64::NAN))),
        requests: Vec::new(),
    };
    let result = settle(prepare_forecast_slot_capacity(
        ForecastSlotCapacityInput {
            gate: CapacityReportingGate::Off,
            has_passed: false,
            historical: Some(&history),
            live: ForecastSlotLive::Suppressed(&negative_cap),
            live_drive_up_ceiling: Some(negative_cap.drive_up_capacity),
            live_reservable_ceiling: negative_cap.reservable_capacity,
            now_milliseconds: NOW,
            rollover_demand: -0.0,
            slot_time_milliseconds: SLOT,
            total_capacity: 100.0,
        },
        &mut weather,
    ))
    .unwrap()
    .unwrap();
    assert!(result.constrained.drive_up_capacity.is_nan());
    assert!(result.constrained.reservable_capacity.unwrap().is_nan());
    assert_eq!(result.next_rollover_demand.to_bits(), (-0.0_f64).to_bits());
}

/// Emit actual-source differential vectors only for the isolated checker.
#[test]
fn oracle_vectors() {
    let names = [
        "empty",
        "placeholder",
        "live",
        "suppressed",
        "cancelled",
        "blended",
        "signed",
        "weather-failure",
    ];
    let lines = names.map(protocol);
    assert_eq!(lines.len(), 8);
    // normal tests should not emit fixture infrastructure
    if std::env::var_os("FORECAST_SLOT_CAPACITY_STAGE_ORACLE").is_some() {
        println!("forecast slot capacity stage begin");
        // preserve the shared fixture inventory order
        for line in lines {
            println!("{line}");
        }
        println!("forecast slot capacity stage end");
    }
}
