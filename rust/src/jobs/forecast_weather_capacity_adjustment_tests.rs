//! verify held weather adjustment without database or timezone work

#![allow(dead_code)]
#![forbid(unsafe_code)]

mod forecast_capacity_blend;
mod forecast_capacity_reporting;
mod forecast_weather_capacity_adjustment;

use forecast_capacity_blend::ForecastCapacityPair;
use forecast_weather_capacity_adjustment::*;

const HOUR: f64 = 1_775_001_600.0;
const BASE_WEATHER: HeldWeatherConditions = HeldWeatherConditions {
    cloud_cover_percent: Some(50.0),
    precipitation_mm: Some(1.0),
    temperature_c: Some(10.0),
    wind_gust_kmh: Some(30.0),
    wind_speed_kmh: Some(20.0),
};

/// construct one nullable capacity pair
const fn pair(drive_up_capacity: f64, reservable_capacity: Option<f64>) -> ForecastCapacityPair {
    ForecastCapacityPair {
        drive_up_capacity,
        reservable_capacity,
    }
}

/// construct one held rule
const fn rule(
    weather_bucket: &'static str,
    capacity_type: &'static str,
    adjustment_spaces: f64,
    max_adjustment_spaces: f64,
    sample_size: f64,
    is_enabled: bool,
) -> HeldWeatherAdjustmentRule<'static> {
    HeldWeatherAdjustmentRule {
        adjustment_spaces,
        capacity_type,
        is_enabled,
        max_adjustment_spaces,
        sample_size,
        weather_bucket,
    }
}

/// encode one binary64 value
fn number_token(value: f64) -> String {
    format!("{:016x}", value.to_bits())
}

/// encode one capacity pair
fn pair_token(pair: &ForecastCapacityPair) -> String {
    format!(
        "{},{}",
        number_token(pair.drive_up_capacity),
        pair.reservable_capacity
            .map_or_else(|| "null".to_owned(), number_token)
    )
}

/// execute one held case and preserve original versus adjusted custody
fn execute_case(name: &str) -> String {
    let capacity = match name {
        "disabled-clamp" => pair(120.0, None),
        "ordered-buckets" => pair(0.499_999_999_999_999_6, Some(0.0)),
        "global-negative" => pair(100.0, Some(0.0)),
        "nullable-reserve" => pair(20.0, None),
        "nan-cap" => pair(20.0, Some(0.0)),
        "infinity" => pair(f64::INFINITY, Some(f64::INFINITY)),
        _ => pair(20.0, Some(10.0)),
    };
    let live = match name {
        "disabled-clamp" => pair(100.0, None),
        "nullable-reserve" => pair(100.0, Some(20.0)),
        "infinity" => pair(f64::INFINITY, Some(f64::INFINITY)),
        _ => pair(200.0, Some(200.0)),
    };
    let first_weather = HeldWeatherConditions {
        precipitation_mm: Some(0.0),
        ..BASE_WEATHER
    };
    let forecast_rows = match name {
        "missing-forecast" => vec![HeldWeatherForecastRow {
            forecast_for_seconds: HOUR + 3_600.0,
            weather: BASE_WEATHER,
        }],
        "last-row-wins" => vec![
            HeldWeatherForecastRow {
                forecast_for_seconds: HOUR,
                weather: first_weather,
            },
            HeldWeatherForecastRow {
                forecast_for_seconds: HOUR,
                weather: BASE_WEATHER,
            },
        ],
        _ => vec![HeldWeatherForecastRow {
            forecast_for_seconds: HOUR,
            weather: BASE_WEATHER,
        }],
    };
    let rule_rows = match name {
        "missing-rules" | "missing-forecast" | "missing-context" | "missing-terminal" => vec![],
        "disabled-clamp" => vec![
            rule("precipitation:light", "driveUp", 60.0, 60.0, 100.0, false),
            rule("wind:breezy", "reservable", 60.0, 60.0, 7.0, true),
        ],
        "individual-clamp" => vec![rule(
            "precipitation:light",
            "driveUp",
            100.0,
            -10.0,
            8.0,
            true,
        )],
        "global-positive" => vec![
            rule("precipitation:light", "driveUp", 60.0, 75.0, 8.0, true),
            rule("wind:breezy", "driveUp", 60.0, 75.0, 8.0, true),
        ],
        "global-negative" => vec![
            rule("precipitation:light", "driveUp", -60.0, 75.0, 8.0, true),
            rule("wind:breezy", "driveUp", -60.0, 75.0, 8.0, true),
        ],
        "nullable-reserve" => vec![rule(
            "temperature:mild",
            "unexpected",
            10.0,
            75.0,
            8.0,
            true,
        )],
        "last-row-wins" => vec![rule("precipitation:light", "driveUp", 5.0, 75.0, 8.0, true)],
        "ordered-buckets" => vec![
            rule("precipitation:light", "driveUp", 75.0, 75.0, 8.0, true),
            rule("gust:breezy", "driveUp", f64::EPSILON, 75.0, 8.0, true),
            rule("wind:breezy", "driveUp", -75.0, 75.0, 8.0, true),
        ],
        "nan-cap" => vec![rule(
            "precipitation:light",
            "driveUp",
            10.0,
            f64::NAN,
            f64::NAN,
            true,
        )],
        "infinity" => vec![rule("precipitation:light", "driveUp", 0.0, 0.0, 8.0, false)],
        _ => panic!("unknown weather case"),
    };
    let context = ForecastWeatherAdjustmentIndex::new(&forecast_rows, &rule_rows);
    let adjusted = adjust_forecast_capacity_for_weather(ForecastWeatherAdjustmentInput {
        capacity: &capacity,
        context: (name != "missing-context").then_some(&context),
        live_capacity: &live,
        slot_hour_seconds: HOUR,
        terminal_present: name != "missing-terminal",
    });
    // retain the source identity discriminator in the differential protocol
    match adjusted {
        ForecastWeatherAdjustment::Original(pair) => {
            format!("{name}\toriginal\t{}", pair_token(pair))
        }
        ForecastWeatherAdjustment::Adjusted(pair) => {
            format!("{name}\tadjusted\t{}", pair_token(&pair))
        }
    }
}

/// encode exact bucket boundaries
fn bucket_protocol() -> String {
    let values = [
        precipitation_bucket(None),
        precipitation_bucket(Some(0.0)),
        precipitation_bucket(Some(f64::MIN_POSITIVE)),
        precipitation_bucket(Some(2.5)),
        precipitation_bucket(Some(f64::NAN)),
        wind_bucket(None),
        wind_bucket(Some(14.999_999_999_999_998)),
        wind_bucket(Some(15.0)),
        wind_bucket(Some(35.0)),
        wind_bucket(Some(f64::NAN)),
        gust_bucket(None),
        gust_bucket(Some(24.999_999_999_999_996)),
        gust_bucket(Some(25.0)),
        gust_bucket(Some(50.0)),
        gust_bucket(Some(f64::NAN)),
        cloud_bucket(None),
        cloud_bucket(Some(24.999_999_999_999_996)),
        cloud_bucket(Some(25.0)),
        cloud_bucket(Some(75.0)),
        cloud_bucket(Some(f64::NAN)),
        temperature_bucket(None),
        temperature_bucket(Some(7.999_999_999_999_999)),
        temperature_bucket(Some(8.0)),
        temperature_bucket(Some(22.0)),
        temperature_bucket(Some(f64::NAN)),
    ];
    format!("buckets\t{}", values.join(","))
}

const CASES: &[&str] = &[
    "missing-terminal",
    "missing-context",
    "missing-forecast",
    "missing-rules",
    "disabled-clamp",
    "individual-clamp",
    "global-positive",
    "global-negative",
    "nullable-reserve",
    "last-row-wins",
    "ordered-buckets",
    "nan-cap",
    "infinity",
];

/// guards retain the original object reference
#[test]
fn missing_inputs_retain_original_pair() {
    // every missing-input path remains borrowed rather than reconstructed
    for name in [
        "missing-terminal",
        "missing-context",
        "missing-forecast",
        "missing-rules",
    ] {
        assert!(execute_case(name).contains("\toriginal\t"));
    }
}

/// bucket boundaries and order match the source
#[test]
fn buckets_preserve_null_strict_threshold_and_nan_behavior() {
    let protocol = bucket_protocol();
    assert!(
        protocol
            .starts_with("buckets\tprecipitation:unknown,precipitation:none,precipitation:light,")
    );
    assert!(protocol.contains("wind:calm,wind:breezy,wind:windy,wind:windy"));
    assert!(
        protocol.contains("temperature:cold,temperature:mild,temperature:warm,temperature:warm")
    );
    assert_eq!(weather_buckets(BASE_WEATHER)[0], "precipitation:light");
    assert_eq!(weather_buckets(BASE_WEATHER)[4], "temperature:mild");
}

/// present disabled rules still round and clamp both fields
#[test]
fn disabled_and_weak_rules_still_apply_outer_clamps() {
    let token = execute_case("disabled-clamp");
    assert!(token.contains("\tadjusted\t4059000000000000,0000000000000000"));
}

/// rule caps and aggregate caps remain separate
#[test]
fn individual_and_global_clamps_match_javascript() {
    assert!(execute_case("individual-clamp").ends_with("403e000000000000,4024000000000000"));
    assert!(execute_case("global-positive").ends_with("4057c00000000000,4024000000000000"));
    assert!(execute_case("global-negative").ends_with("4039000000000000,0000000000000000"));
}

/// last forecast wins and bucket order precedes row order
#[test]
fn held_ordering_matches_map_and_flat_map_semantics() {
    assert!(execute_case("last-row-wins").ends_with("4039000000000000,4024000000000000"));
    assert!(execute_case("ordered-buckets").ends_with("3ff0000000000000,0000000000000000"));
}

/// nullable and nonfinite values preserve JavaScript number behavior
#[test]
fn nullable_and_nonfinite_edges_match_javascript() {
    assert!(execute_case("nullable-reserve").ends_with("4034000000000000,4024000000000000"));
    assert!(execute_case("nan-cap").ends_with("fff8000000000000,0000000000000000"));
    assert!(execute_case("infinity").ends_with("7ff0000000000000,7ff0000000000000"));
}

/// print deterministic differential vectors
fn main() {
    println!("{}", bucket_protocol());
    // preserve the exact held case inventory order
    for name in CASES {
        println!("{}", execute_case(name));
    }
}
