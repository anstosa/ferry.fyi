use super::*;
use std::{
    future::ready,
    task::{Context, Poll, Waker},
};

const SOURCE: &str = include_str!("../../../server/lib/weather/calculateCapacityAdjustments.ts");
const SCRIPT: &str = include_str!("../../../server/scripts/calculateWeatherAdjustments.ts");

/// settle the immediate fixture effect without an executor or database
fn settle<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture operation must settle immediately"),
    }
}

/// retain the entire actual TypeScript CTE, replacing only the three source numeric placeholders
#[test]
fn exact_source_query_and_binds_preserve_database_rounding_and_conflict() {
    let source_query = SOURCE
        .split_once("    `\n      WITH route_baselines")
        .unwrap()
        .1
        .split_once("    `,\n")
        .unwrap()
        .0;
    let expected = format!("\n      WITH route_baselines{source_query}")
        .replace(":minEffectSpaces", "$1::integer")
        .replace(":globalMaxWeatherAdjustmentSpaces", "$2::integer")
        .replace(":minAdjustmentSampleSize", "$3::integer");
    let query = weather_adjustment_calculation_query();
    assert_eq!(query.sql, expected);
    assert_eq!(query.int4_binds, [3, 75, 8]);
    assert!(SCRIPT.contains("await dbInit;"));
    assert!(!SCRIPT.contains(".finally("));
}

/// construct the canonical fixture sample with all five distinct weather buckets
fn sample() -> HistoricalWeatherSample {
    HistoricalWeatherSample {
        arrival_id: "2".into(),
        departure_id: "1".into(),
        baseline_drive_up_capacity: 50.0,
        baseline_reservable_capacity: 10.0,
        drive_up_capacity: 40.0,
        reservable_capacity: 8.0,
        weather: HeldWeatherConditions {
            cloud_cover_percent: Some(90.0),
            precipitation_mm: Some(3.0),
            temperature_c: Some(5.0),
            wind_gust_kmh: Some(55.0),
            wind_speed_kmh: Some(40.0),
        },
    }
}

/// compare both residual groups, stable source insertion order, rounding and enable thresholds
#[test]
fn diagnostic_rows_preserve_canonical_thresholds_order_and_mean_absolute_effect() {
    let rows = calculate_weather_adjustment_rows(&vec![sample(); 8]);
    let expected = [
        "precipitation:moderate-heavy",
        "wind:windy",
        "gust:windy",
        "cloud:overcast",
        "temperature:cold",
    ];
    assert_eq!(rows.len(), 10);
    // the source adds each drive-up row before its reservable sibling
    for (bucket, pair) in expected.iter().zip(rows.chunks_exact(2)) {
        assert_eq!(pair[0].weather_bucket, *bucket);
        assert_eq!(pair[0].capacity_type, "driveUp");
        assert_eq!(pair[0].adjustment_spaces, -10.0);
        assert_eq!(pair[0].effect_size, 10.0);
        assert!(pair[0].is_enabled);
        assert_eq!(pair[0].max_adjustment_spaces, 10.0);
        assert_eq!(pair[1].capacity_type, "reservable");
        assert_eq!(pair[1].adjustment_spaces, -2.0);
        assert!(!pair[1].is_enabled);
        assert_eq!(pair[1].max_adjustment_spaces, 3.0);
    }
    assert!(
        calculate_weather_adjustment_rows(&[sample()])
            .iter()
            .all(|row| !row.is_enabled)
    );
    let mut other = sample();
    other.drive_up_capacity = 160.0;
    other.reservable_capacity = 10.0;
    let mut first = sample();
    first.drive_up_capacity = 49.0;
    let rows = calculate_weather_adjustment_rows(&[first, other]);
    assert_eq!(rows[0].adjustment_spaces, 55.0);
    assert_eq!(rows[0].effect_size, 55.5);
    assert_eq!(rows[2].adjustment_spaces, 55.0);
    let mut another = sample();
    another.drive_up_capacity = 200.0;
    assert_eq!(
        calculate_weather_adjustment_rows(&[another])[0].max_adjustment_spaces,
        75.0
    );
}

/// hold a scripted query count and capture the direct effect sequence
struct DirectEffects {
    trace: Vec<String>,
    row: Option<WeatherAdjustmentCountRow>,
    failure: Option<&'static str>,
}
impl WeatherAdjustmentCalculationEffects for DirectEffects {
    type Error = &'static str;
    /// await the held readiness result
    fn database_ready(&mut self) -> impl Future<Output = Result<(), Self::Error>> {
        self.trace.push("ready".into());
        ready(if self.failure == Some("ready") {
            Err("ready")
        } else {
            Ok(())
        })
    }
    /// accept only the exact canonical raw SQL and fixed bindings
    fn calculate_and_persist(
        &mut self,
        query: WeatherAdjustmentCalculationQuery,
    ) -> impl Future<Output = Result<Option<WeatherAdjustmentCountRow>, Self::Error>> {
        assert_eq!(query, weather_adjustment_calculation_query());
        self.trace.push("query".into());
        ready(if self.failure == Some("query") {
            Err("query")
        } else {
            Ok(self.row)
        })
    }
    /// record the source log line before output
    fn info(&mut self, message: &str) -> Result<(), Self::Error> {
        self.trace.push(message.into());
        if self.failure == Some("log") {
            Err("log")
        } else {
            Ok(())
        }
    }
    /// retain exact summary bytes
    fn emit_report(&mut self, bytes: &[u8]) -> Result<(), Self::Error> {
        self.trace.push(String::from_utf8(bytes.to_vec()).unwrap());
        if self.failure == Some("output") {
            Err("output")
        } else {
            Ok(())
        }
    }
}

/// preserve the SQL count's nullish behavior and direct console order
#[test]
fn direct_sql_count_log_and_report_are_exact() {
    // a missing row and nullable count both become zero in the source
    for (row, count) in [
        (
            Some(WeatherAdjustmentCountRow {
                rows_written: Some(7),
            }),
            7,
        ),
        (None, 0),
        (Some(WeatherAdjustmentCountRow { rows_written: None }), 0),
    ] {
        let mut effects = DirectEffects {
            trace: vec![],
            row,
            failure: None,
        };
        let report = settle(run_weather_adjustment_calculation(&mut effects)).unwrap();
        assert_eq!(
            report,
            WeatherAdjustmentCalculationReport {
                rows_calculated: count,
                rows_written: count
            }
        );
        assert_eq!(
            effects.trace,
            [
                "ready".to_owned(),
                "query".to_owned(),
                format!("Calculated {count} weather capacity adjustment rows"),
                format!("{{\n  \"rowsCalculated\": {count},\n  \"rowsWritten\": {count}\n}}\n")
            ]
        );
    }
}

/// stop after the source's first rejected effect without logging or reporting a false result
#[test]
fn direct_failures_stop_at_exact_phase() {
    for (failure, error, steps) in [
        (
            "ready",
            WeatherAdjustmentCalculationError::DatabaseReady("ready"),
            1,
        ),
        (
            "query",
            WeatherAdjustmentCalculationError::Query("query"),
            2,
        ),
        ("log", WeatherAdjustmentCalculationError::Log("log"), 3),
        (
            "output",
            WeatherAdjustmentCalculationError::Output("output"),
            4,
        ),
    ] {
        let mut effects = DirectEffects {
            trace: vec![],
            row: None,
            failure: Some(failure),
        };
        assert_eq!(
            settle(run_weather_adjustment_calculation(&mut effects)),
            Err(error)
        );
        assert_eq!(effects.trace.len(), steps);
    }
}

/// hold legacy query/write fixtures and exact observed read parameters
#[derive(Default)]
struct HistoricalEffects {
    crossings: Vec<HistoricalWeatherCrossing>,
    observations: Vec<HistoricalWeatherObservation>,
    request: Option<HistoricalWeatherObservationRead>,
    writes: usize,
}
impl HistoricalWeatherAdjustmentEffects for HistoricalEffects {
    type Error = &'static str;
    /// preserve the source crossing attribute and filter projection
    fn read_crossings(
        &mut self,
        attributes: [&'static str; 5],
        raw: bool,
        is_cancelled: bool,
    ) -> impl Future<Output = Result<Vec<HistoricalWeatherCrossing>, Self::Error>> {
        assert_eq!(attributes, HISTORICAL_WEATHER_CROSSING_ATTRIBUTES);
        assert!(raw);
        assert!(!is_cancelled);
        ready(Ok(std::mem::take(&mut self.crossings)))
    }
    /// capture distinct source-order query predicates
    fn read_observations(
        &mut self,
        request: &HistoricalWeatherObservationRead,
    ) -> impl Future<Output = Result<Vec<HistoricalWeatherObservation>, Self::Error>> {
        self.request = Some(request.clone());
        ready(Ok(std::mem::take(&mut self.observations)))
    }
    /// preserve legacy bulk upsert metadata and calculated timestamp
    fn persist_rows(
        &mut self,
        rows: &[CalculatedWeatherAdjustment],
        calculated_at: f64,
        conflict: [&'static str; 4],
        update: [&'static str; 7],
    ) -> impl Future<Output = Result<(), Self::Error>> {
        assert!(!rows.is_empty());
        assert_eq!(calculated_at, 123.5);
        assert_eq!(
            conflict,
            ["departureId", "arrivalId", "weatherBucket", "capacityType"]
        );
        assert_eq!(
            update,
            [
                "adjustmentSpaces",
                "calculatedAt",
                "effectSize",
                "isEnabled",
                "maxAdjustmentSpaces",
                "sampleSize",
                "updatedAt"
            ]
        );
        self.writes += 1;
        ready(Ok(()))
    }
}

/// construct one held noncancelled crossing with source route attributes
fn crossing(
    departure: &str,
    time: f64,
    drive: f64,
    reservable: Option<f64>,
) -> HistoricalWeatherCrossing {
    HistoricalWeatherCrossing {
        arrival_id: "2".into(),
        departure_id: departure.into(),
        departure_time: time,
        drive_up_capacity: drive,
        reservable_capacity: reservable,
    }
}

/// preserve duplicate-last observation lookup, source baselines and DST overlap hour identity
#[test]
fn historical_samples_keep_all_crossings_in_baseline_and_duplicate_last_weather() {
    // Pacific fall overlap 2026-11-01 01:15 PDT then 01:15 PST are distinct UTC hours
    let first = 1_793_520_900.0;
    let second = first + 3600.0;
    let hour = (first / 3600.0_f64).floor() * 3600.0;
    let weather = sample().weather;
    let mut later = weather;
    later.wind_gust_kmh = Some(20.0);
    let mut effects = HistoricalEffects {
        crossings: vec![
            crossing("1", first, 40.0, Some(10.0)),
            crossing("1", second, 60.0, None),
            crossing("2", first, 30.0, None),
        ],
        observations: vec![
            HistoricalWeatherObservation {
                terminal_id: "1".into(),
                observed_at: hour,
                weather,
            },
            HistoricalWeatherObservation {
                terminal_id: "1".into(),
                observed_at: hour,
                weather: later,
            },
        ],
        ..HistoricalEffects::default()
    };
    let samples = settle(load_historical_weather_samples(&mut effects)).unwrap();
    let request = effects.request.as_ref().unwrap();
    assert_eq!(request.terminal_ids, ["1", "2"]);
    assert_eq!(request.observed_hours, [hour, hour + 3600.0]);
    assert_eq!(samples.len(), 1);
    assert_eq!(samples[0].baseline_drive_up_capacity, 50.0);
    assert_eq!(samples[0].baseline_reservable_capacity, 5.0);
    assert_eq!(samples[0].weather, later);
    let rows = calculate_weather_adjustment_rows(&samples);
    assert_eq!(
        settle(persist_weather_adjustment_rows(&rows, 123.5, &mut effects)),
        Ok(10)
    );
    assert_eq!(
        settle(persist_weather_adjustment_rows(&[], 123.5, &mut effects)),
        Ok(0)
    );
    assert_eq!(effects.writes, 1);
    let mut empty = HistoricalEffects::default();
    assert!(
        settle(load_historical_weather_samples(&mut empty))
            .unwrap()
            .is_empty()
    );
    assert!(empty.request.is_none());
}
