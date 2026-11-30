use super::*;

use crate::jobs::{
    forecast_postgres_environment_query::{
        ForecastPostgresEnvironmentNumericField, ForecastPostgresEnvironmentQueryError,
    },
    forecast_schedule_environment_reads::read_forecast_schedule_environment,
};

/// Project a valid fixture departure into the exact UTC forecast hour.
fn hour() -> i32 {
    ((FIRST / 3600.0).floor() * 3600.0) as i32
}

/// Supply weather and tide model rows without invoking PostgreSQL.
pub(super) fn success(events: Trace) -> Postgres {
    Postgres::new(
        events,
        [
            vec![
                response(Kind::WeatherRules, Rows::WeatherRules(vec![])),
                response(
                    Kind::WeatherForecasts,
                    Rows::WeatherForecasts(vec![ForecastPostgresWeatherRow {
                        forecast_for: hour(),
                        cloud_cover_percent: None,
                        precipitation_mm: Some(0.20),
                        temperature_c: Some(19.25),
                        wind_gust_kmh: Some(14.0),
                        wind_speed_kmh: None,
                    }]),
                ),
            ],
            vec![response(
                Kind::TideForecasts,
                Rows::TideForecasts(vec![ForecastPostgresTideRow {
                    forecast_for: hour(),
                    station_id: String::from("depart-fixture"),
                    water_level_m: Some(2.0),
                }]),
            )],
            vec![response(
                Kind::TideForecasts,
                Rows::TideForecasts(vec![ForecastPostgresTideRow {
                    forecast_for: hour(),
                    station_id: String::from("arrive-fixture"),
                    water_level_m: Some(1.0),
                }]),
            )],
        ],
    )
}

/// Weather uses the first rejection of a flat group, not the nested history priority.
#[test]
fn postgres_weather_flat_group_preserves_first_rejection_and_drains_same_turn() {
    let trace = Trace::default();
    let mut transport = Postgres::new(
        trace.clone(),
        [vec![
            rejected(Kind::WeatherRules, "rules first", Some("42P01")),
            rejected(Kind::WeatherForecasts, "forecast second", Some("57014")),
        ]],
    );
    transport.pending_once = true;
    let mut adapter = ForecastPostgresEnvironmentAdapter::new(&mut transport);
    let schedule = schedule("failed-weather", vec![slot(FIRST)]);
    let hours = [f64::from(hour())];
    let mut future = std::pin::pin!(read_forecast_schedule_environment(
        &schedule,
        &hours,
        true,
        NOW * 1000.0,
        &mut adapter
    ));
    assert!(
        future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    assert_eq!(
        *trace.0.borrow(),
        ["query-start:WeatherForecasts", "query-start:WeatherRules",]
    );
    assert!(matches!(
        settle(future),
        Err(ForecastEnvironmentReadError::Weather(ScheduleWeatherFirstFailure {
            branch: ScheduleWeatherReadBranch::AdjustmentRules,
            error: ForecastPostgresEnvironmentError::Driver(ForecastPostgresDriverError {
                source: "rules first", parent_sqlstate: Some(code),
            }),
            remaining_custody: ScheduleWeatherRemainingCustody::PortSettlementHandlers,
        })) if code == "42P01"
    ));
    assert_eq!(
        &trace.0.borrow()[2..],
        [
            "query-observe:WeatherRules",
            "query-observe:WeatherForecasts",
        ]
    );
}

/// Keep the still-pending weather listener on a flat failure and never start tides.
#[test]
fn postgres_weather_failure_retains_only_the_active_sibling() {
    let trace = Trace::default();
    let mut transport = Postgres::new(
        trace.clone(),
        [vec![rejected(Kind::WeatherRules, "rules first", None)]],
    );
    let mut adapter = ForecastPostgresEnvironmentAdapter::new(&mut transport);
    let schedule = schedule("pending-weather", vec![slot(FIRST)]);
    let hours = [f64::from(hour())];
    assert!(matches!(
        settle(read_forecast_schedule_environment(
            &schedule,
            &hours,
            true,
            NOW * 1000.0,
            &mut adapter
        )),
        Err(ForecastEnvironmentReadError::Weather(
            ScheduleWeatherFirstFailure {
                branch: ScheduleWeatherReadBranch::AdjustmentRules,
                ..
            }
        ))
    ));
    assert_eq!(
        &trace.0.borrow()[2..],
        [
            "query-observe:WeatherRules",
            "query-retain:WeatherForecasts",
        ]
    );
}

/// A local weather-plan error still retains the independently started rules listener.
#[test]
fn postgres_invalid_weather_hour_retains_the_rules_request() {
    let trace = Trace::default();
    let mut transport = Postgres::new(trace.clone(), VecDeque::new());
    let mut adapter = ForecastPostgresEnvironmentAdapter::new(&mut transport);
    let schedule = schedule("invalid-weather-hour", vec![slot(FIRST)]);
    assert!(matches!(
        settle(read_forecast_schedule_environment(
            &schedule,
            &[f64::NAN],
            true,
            NOW * 1000.0,
            &mut adapter
        )),
        Err(ForecastEnvironmentReadError::Weather(
            ScheduleWeatherFirstFailure {
                branch: ScheduleWeatherReadBranch::Forecasts,
                error: ForecastPostgresEnvironmentError::Query(
                    ForecastPostgresEnvironmentQueryError::NonFinite(
                        ForecastPostgresEnvironmentNumericField::WeatherForecastHour(0)
                    )
                ),
                ..
            }
        ))
    ));
    assert_eq!(
        *trace.0.borrow(),
        ["query-start:WeatherRules", "query-retain:WeatherRules",]
    );
}

/// A foreign reply cannot make a legitimate same-turn weather completion pending again.
#[test]
fn postgres_weather_drains_valid_completions_after_a_foreign_reply() {
    let trace = Trace::default();
    let mut transport = Postgres::new(
        trace.clone(),
        [vec![
            response(Kind::Calibrations, Rows::Calibrations(vec![])),
            response(Kind::WeatherRules, Rows::WeatherRules(vec![])),
        ]],
    );
    let mut adapter = ForecastPostgresEnvironmentAdapter::new(&mut transport);
    let schedule = schedule("mixed-weather-turn", vec![slot(FIRST)]);
    let hours = [f64::from(hour())];
    assert!(matches!(
        settle(read_forecast_schedule_environment(
            &schedule,
            &hours,
            true,
            NOW * 1000.0,
            &mut adapter
        )),
        Err(ForecastEnvironmentReadError::Weather(
            ScheduleWeatherFirstFailure {
                error: ForecastPostgresEnvironmentError::UnknownCompletion(Kind::Calibrations),
                ..
            }
        ))
    ));
    assert_eq!(
        &trace.0.borrow()[2..],
        [
            "query-observe:Calibrations",
            "query-observe:WeatherRules",
            "query-retain:WeatherForecasts",
        ]
    );
}

/// Reject a tide failure on its original terminal without starting the second.
#[test]
fn postgres_tides_stop_at_the_failed_terminal() {
    let trace = Trace::default();
    let mut transport = Postgres::new(
        trace.clone(),
        [vec![rejected(
            Kind::TideForecasts,
            "first tide fails",
            None,
        )]],
    );
    let mut adapter = ForecastPostgresEnvironmentAdapter::new(&mut transport);
    let schedule = schedule("failed-tide", vec![slot(FIRST)]);
    let hours = [f64::from(hour())];
    assert!(matches!(
        settle(read_forecast_schedule_environment(&schedule, &hours, false, NOW * 1000.0, &mut adapter)),
        Err(ForecastEnvironmentReadError::Tide {
            terminal_id,
            error: ForecastPostgresEnvironmentError::Driver(ForecastPostgresDriverError {
                source: "first tide fails", parent_sqlstate: None,
            }),
        }) if terminal_id == "5"
    ));
    assert_eq!(
        *trace.0.borrow(),
        ["query-start:TideForecasts", "query-observe:TideForecasts",]
    );
}

/// Compare both same-turn arrival orders and a separate-turn failure with the actual source.
#[test]
fn postgres_weather_delivery_turn_oracle() {
    let cases = [
        (
            "weather-same-rules-forecast",
            vec![vec![
                rejected(Kind::WeatherRules, "rules", None),
                rejected(Kind::WeatherForecasts, "forecast", None),
            ]],
        ),
        (
            "weather-same-forecast-rules",
            vec![vec![
                rejected(Kind::WeatherForecasts, "forecast", None),
                rejected(Kind::WeatherRules, "rules", None),
            ]],
        ),
        (
            "weather-separate-rules-forecast",
            vec![
                vec![rejected(Kind::WeatherRules, "rules", None)],
                vec![rejected(Kind::WeatherForecasts, "forecast", None)],
            ],
        ),
    ];
    println!("forecast postgres weather oracle begin");
    // run each source delivery against a fresh weather group
    for (name, turns) in cases {
        let mut transport = Postgres::new(Trace::default(), turns);
        let mut adapter = ForecastPostgresEnvironmentAdapter::new(&mut transport);
        let schedule = schedule("postgres-weather-oracle", vec![slot(FIRST)]);
        let hours = [f64::from(hour())];
        let error = settle(read_forecast_schedule_environment(
            &schedule,
            &hours,
            true,
            NOW * 1000.0,
            &mut adapter,
        ))
        .unwrap_err();
        let ForecastEnvironmentReadError::Weather(ScheduleWeatherFirstFailure {
            error: ForecastPostgresEnvironmentError::Driver(driver),
            ..
        }) = error
        else {
            panic!("weather oracle supplies source driver failures");
        };
        println!("{name};{}", driver.source);
    }
    println!("forecast postgres weather oracle end");
}

/// Report a malformed empty delivery against the only still-active weather branch.
#[test]
fn postgres_empty_weather_delivery_identifies_pending_rules() {
    let trace = Trace::default();
    let mut transport = Postgres::new(
        trace.clone(),
        [
            vec![response(
                Kind::WeatherForecasts,
                Rows::WeatherForecasts(Vec::new()),
            )],
            vec![],
        ],
    );
    let mut adapter = ForecastPostgresEnvironmentAdapter::new(&mut transport);
    let schedule = schedule("postgres-empty-weather-delivery", vec![slot(FIRST)]);
    let hours = [f64::from(hour())];
    assert!(matches!(
        settle(read_forecast_schedule_environment(
            &schedule,
            &hours,
            true,
            NOW * 1000.0,
            &mut adapter,
        )),
        Err(ForecastEnvironmentReadError::Weather(
            ScheduleWeatherFirstFailure {
                branch: ScheduleWeatherReadBranch::AdjustmentRules,
                error: ForecastPostgresEnvironmentError::EmptyDelivery,
                ..
            }
        ))
    ));
    assert_eq!(
        &trace.0.borrow()[2..],
        [
            "query-observe:WeatherForecasts",
            "query-retain:WeatherRules",
        ]
    );
}
