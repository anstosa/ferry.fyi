use super::*;

use std::{
    future::ready,
    pin::pin,
    task::{Context, Poll, Waker},
};

use crate::{
    contract::{Schedule, Slot, Vessel, VesselInfo},
    jobs::{
        forecast_schedule_environment::{
            HeldScheduleEnvironmentInput, build_held_schedule_environment,
        },
        forecast_weather_capacity_adjustment::HeldWeatherConditions,
    },
};

const NOW: f64 = 1_772_978_400_125.0;

/// Wait for a fully in-memory recorded query group.
fn finish<F: Future>(future: F) -> F::Output {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("in-memory recording must settle"),
    }
}

/// Build one real generated slot without needing an upstream vessel provider.
fn slot(mate: &str) -> Slot {
    Slot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: None,
        cancellation_reason: None,
        crossing: None,
        estimate: None,
        has_passed: false,
        mate_id: mate.to_owned(),
        time: 0.0,
        vessel: Vessel {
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
            id: "held vessel".to_owned(),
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
            speed: 0.0,
            tall_vehicle_capacity: 0.0,
            vehicle_capacity: 0.0,
            vessel_watch_url: String::new(),
            weight: 0.0,
            year_built: 0.0,
            year_rebuilt: None,
        },
        vessel_position: None,
        tide: None,
        weather: None,
        wuid: "held".to_owned(),
    }
}

/// Bind one schedule parent to its exact sequence of mate ids.
fn schedule(mates: &[&str]) -> Schedule {
    Schedule {
        date: "2026-03-08".to_owned(),
        key: "schedule".to_owned(),
        valid_range: None,
        slots: mates.iter().map(|mate| slot(mate)).collect(),
        terminal_id: "11".to_owned(),
        mate_id: "17".to_owned(),
        source_updated_at: Some(None),
    }
}

/// Encode Set values without decimal rounding or masking signed-zero normalization.
fn bits(value: f64) -> String {
    // JavaScript Map/Set operations treat all NaNs as one value
    if value.is_nan() {
        "nan".to_owned()
    } else {
        format!("{:016x}", value.to_bits())
    }
}

/// Format exact hour membership in source query order.
fn hours(values: &[f64]) -> String {
    values
        .iter()
        .map(|&value| bits(value))
        .collect::<Vec<_>>()
        .join(",")
}

#[derive(Default)]
struct RecordingReads {
    trace: Vec<String>,
    weather_failure: bool,
    tide_failure: Option<&'static str>,
    pending_weather_rules: Option<u8>,
}

impl ForecastEnvironmentReadPort for RecordingReads {
    type Error = &'static str;
    type WeatherPending = &'static str;
    type RulesPending = u8;

    /// Record the timestamp-filtered first weather query.
    fn start_weather_forecasts(
        &mut self,
        request: ScheduleWeatherRowsQuery<'_>,
    ) -> Self::WeatherPending {
        self.trace.push(format!(
            "weather;{};{};{}",
            request.terminal_id,
            bits(request.fetched_at_gte_seconds),
            hours(request.forecast_hours),
        ));
        "weather"
    }

    /// Record the separate directional second query.
    fn start_weather_rules(
        &mut self,
        request: ScheduleWeatherRulesQuery<'_>,
    ) -> Self::RulesPending {
        self.trace.push(format!(
            "rules;{};{}",
            request.departure_id, request.arrival_id
        ));
        7
    }

    /// Settle only after both original requests were started.
    fn observe_weather_group(
        &mut self,
        forecasts: Self::WeatherPending,
        rules: Self::RulesPending,
    ) -> impl Future<Output = ScheduleWeatherReadSettlement<Self::Error>> {
        assert_eq!((forecasts, rules), ("weather", 7));
        assert_eq!(self.trace.len(), 2);
        // a rejected forecast leaves already-started rules owned by the observer
        if self.weather_failure {
            self.pending_weather_rules = Some(rules);
            return ready(ScheduleWeatherReadSettlement::FirstFailure(
                ScheduleWeatherFirstFailure {
                    branch: ScheduleWeatherReadBranch::Forecasts,
                    error: "weather group rejected",
                    remaining_custody: ScheduleWeatherRemainingCustody::PortSettlementHandlers,
                },
            ));
        }
        ready(ScheduleWeatherReadSettlement::Complete(
            ScheduleWeatherReadValues {
                forecasts: vec![HeldWeatherForecastRow {
                    forecast_for_seconds: 0.0,
                    weather: HeldWeatherConditions {
                        cloud_cover_percent: None,
                        precipitation_mm: None,
                        temperature_c: Some(11.0),
                        wind_gust_kmh: None,
                        wind_speed_kmh: None,
                    },
                }],
                rules: vec![OwnedWeatherAdjustmentRule {
                    adjustment_spaces: 1.0,
                    capacity_type: "driveUp".to_owned(),
                    is_enabled: true,
                    max_adjustment_spaces: 10.0,
                    sample_size: 9.0,
                    weather_bucket: "temperature:mild".to_owned(),
                }],
            },
        ))
    }

    /// Record one original terminal and complete it before returning.
    fn read_tide_rows<'a>(
        &'a mut self,
        request: ScheduleTideRowsQuery<'a>,
    ) -> impl Future<Output = Result<Vec<OwnedTideForecastRow>, Self::Error>> + 'a {
        self.trace.push(format!(
            "tide;{};{}",
            request.terminal_id,
            hours(request.forecast_hours)
        ));
        // a failed tide terminal prevents all later terminal acquisition
        let result = if Some(request.terminal_id) == self.tide_failure {
            Err("tide rejected")
        } else {
            Ok(vec![OwnedTideForecastRow {
                forecast_for_seconds: 0.0,
                station_id: format!("station-{}", request.terminal_id),
                water_level_m: Some(-0.25),
            }])
        };
        ready(result)
    }
}

/// Compare the closed query trace and pass its rows to the real schedule environment.
#[test]
fn acquisition_order_matches_original_environment_queries() {
    let schedule = schedule(&["17", "11", "9", "17", "11"]);
    let slot_hours = [-0.0, 3600.5, f64::NAN, 0.0, f64::NAN];
    let mut ports = RecordingReads::default();
    let values = finish(read_forecast_schedule_environment(
        &schedule,
        &slot_hours,
        true,
        NOW,
        &mut ports,
    ))
    .expect("complete held environment");
    let tide_rows = values.tide_rows().collect::<Vec<_>>();
    let rules = values.weather_rules().collect::<Vec<_>>();
    let environment = build_held_schedule_environment(HeldScheduleEnvironmentInput {
        slot_hour_seconds: &slot_hours,
        terminal_present: true,
        tide_forecast_rows: &tide_rows,
        tide_terminal_ids: &["11", "17", "9"],
        weather_forecast_rows: values.weather_rows(),
        weather_rule_rows: &rules,
    });
    let slot = environment.project_slot("11", "17", 0.0);
    assert_eq!(slot.weather.unwrap().temperature_c, Some(11.0));
    assert_eq!(slot.tide.unwrap().station_id, "station-11");
    assert_eq!(rules[0].weather_bucket, "temperature:mild");
    assert_eq!(
        tide_rows
            .iter()
            .map(|row| row.terminal_id)
            .collect::<Vec<_>>(),
        ["11", "17", "9"]
    );
    println!("forecast environment queries begin");
    // emit only the original model query filters and order
    for row in ports.trace {
        println!("{row}");
    }
    println!("forecast environment queries end");
}

/// Do not read weather without a terminal, and do not read any group without slots.
#[test]
fn closed_guards_and_shape_mismatch_avoid_effects() {
    let mut ports = RecordingReads::default();
    let empty = schedule(&[]);
    let values = finish(read_forecast_schedule_environment(
        &empty,
        &[],
        true,
        NOW,
        &mut ports,
    ))
    .unwrap();
    assert!(values.weather.is_some());
    assert_eq!(values.tide_rows().count(), 0);
    assert!(ports.trace.is_empty());
    let schedule = schedule(&["17"]);
    let invalid = finish(read_forecast_schedule_environment(
        &schedule,
        &[],
        true,
        NOW,
        &mut ports,
    ));
    assert_eq!(
        invalid,
        Err(ForecastEnvironmentReadError::SlotClockCount {
            slots: 1,
            clocks: 0
        })
    );
    assert!(ports.trace.is_empty());
    let no_terminal = finish(read_forecast_schedule_environment(
        &schedule,
        &[0.0],
        false,
        NOW,
        &mut ports,
    ))
    .unwrap();
    assert!(no_terminal.weather.is_none());
    assert_eq!(
        ports.trace,
        ["tide;11;0000000000000000", "tide;17;0000000000000000"]
    );
}

/// Guard against treating either acquisition failure as a successful empty group.
#[test]
fn acquisition_failures_do_not_start_later_queries() {
    let schedule = schedule(&["17", "9"]);
    let mut weather_failure = RecordingReads {
        weather_failure: true,
        ..RecordingReads::default()
    };
    let failure = finish(read_forecast_schedule_environment(
        &schedule,
        &[1.0, 2.0],
        true,
        NOW,
        &mut weather_failure,
    ));
    assert_eq!(
        failure,
        Err(ForecastEnvironmentReadError::Weather(
            ScheduleWeatherFirstFailure {
                branch: ScheduleWeatherReadBranch::Forecasts,
                error: "weather group rejected",
                remaining_custody: ScheduleWeatherRemainingCustody::PortSettlementHandlers,
            }
        ))
    );
    assert_eq!(weather_failure.trace.len(), 2);
    assert_eq!(weather_failure.pending_weather_rules, Some(7));
    let mut tide_failure = RecordingReads {
        tide_failure: Some("17"),
        ..RecordingReads::default()
    };
    let failure = finish(read_forecast_schedule_environment(
        &schedule,
        &[1.0, 2.0],
        true,
        NOW,
        &mut tide_failure,
    ));
    assert_eq!(
        failure,
        Err(ForecastEnvironmentReadError::Tide {
            terminal_id: "17".to_owned(),
            error: "tide rejected",
        })
    );
    assert_eq!(tide_failure.trace.len(), 4);
    assert!(tide_failure.trace[3].starts_with("tide;17;"));
}
