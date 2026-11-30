use super::*;

const ORACLE_BEGIN: &str = "forecast schedule environment oracle begin";
const ORACLE_END: &str = "forecast schedule environment oracle end";

/// Build one weather row without losing signed or unordered numbers.
const fn weather(
    hour: f64,
    cloud: Option<f64>,
    precipitation: Option<f64>,
    temperature: Option<f64>,
    gust: Option<f64>,
    wind: Option<f64>,
) -> HeldWeatherForecastRow {
    HeldWeatherForecastRow {
        forecast_for_seconds: hour,
        weather: HeldWeatherConditions {
            cloud_cover_percent: cloud,
            precipitation_mm: precipitation,
            temperature_c: temperature,
            wind_gust_kmh: gust,
            wind_speed_kmh: wind,
        },
    }
}

/// Build one tide row returned by its terminal-specific query.
const fn tide<'a>(
    terminal_id: &'a str,
    hour: f64,
    station_id: &'a str,
    water_level_m: Option<f64>,
) -> HeldTideForecastRow<'a> {
    HeldTideForecastRow {
        forecast_for_seconds: hour,
        station_id,
        terminal_id,
        water_level_m,
    }
}

/// Encode nullable binary64 values with no text conversion.
fn number(value: Option<f64>) -> String {
    value.map_or_else(
        || "n".to_owned(),
        |number| format!("{:016x}", number.to_bits()),
    )
}

/// Encode generated weather in original field order.
fn weather_token(value: Option<&SlotWeather>) -> String {
    // omitted weather is distinct from an all-null object
    let Some(value) = value else {
        return "u".to_owned();
    };
    format!(
        "w:{}:{}:{}:{}:{}:{}",
        number(value.cloud_cover_percent),
        number(value.high_temperature_c),
        number(value.precipitation_mm),
        number(value.temperature_c),
        number(value.wind_gust_kmh),
        number(value.wind_speed_kmh),
    )
}

/// Encode generated tide optional and nullable fields separately.
fn tide_token(value: Option<&SlotTide>) -> String {
    // omitted tide is distinct from one present nullable tide object
    let Some(value) = value else {
        return "u".to_owned();
    };
    let arrival_level = match value.arrival_water_level_m {
        Some(level) => format!("p{}", number(level)),
        None => "u".to_owned(),
    };
    let lowest = value
        .lowest_water_level_m
        .expect("present tide always writes required lowest level");
    format!(
        "t:{}:{}:{}:{}:{}",
        value.arrival_station_id.as_deref().unwrap_or("u"),
        arrival_level,
        number(lowest),
        value.station_id,
        number(value.water_level_m),
    )
}

/// Encode one projected slot exactly like the actual TypeScript fixture.
fn projection_token(value: HeldSlotEnvironmentProjection) -> String {
    format!(
        "{}|{}",
        weather_token(value.weather.as_ref()),
        tide_token(value.tide.as_ref())
    )
}

/// Execute the complete held context corpus for cross-runtime comparison.
#[test]
fn environment_oracle() {
    let rules = [
        HeldWeatherAdjustmentRule {
            adjustment_spaces: -3.0,
            capacity_type: "driveUp",
            is_enabled: true,
            max_adjustment_spaces: 10.0,
            sample_size: 12.0,
            weather_bucket: "temperature:mild",
        },
        HeldWeatherAdjustmentRule {
            adjustment_spaces: 2.0,
            capacity_type: "reservable",
            is_enabled: true,
            max_adjustment_spaces: 10.0,
            sample_size: 12.0,
            weather_bucket: "precipitation:light",
        },
    ];
    let weather_a = weather(
        100.0,
        Some(20.0),
        Some(0.0),
        Some(10.0),
        Some(15.0),
        Some(8.0),
    );
    let missing_weather = [weather_a];
    let missing_tides = [
        tide("11", 100.0, "D", Some(1.0)),
        tide("17", 100.0, "A", None),
    ];
    let missing = build_held_schedule_environment(HeldScheduleEnvironmentInput {
        slot_hour_seconds: &[100.0],
        terminal_present: false,
        tide_forecast_rows: &missing_tides,
        tide_terminal_ids: &["11", "17"],
        weather_forecast_rows: &missing_weather,
        weather_rule_rows: &rules,
    });
    let empty = build_held_schedule_environment(HeldScheduleEnvironmentInput {
        slot_hour_seconds: &[],
        terminal_present: true,
        tide_forecast_rows: &missing_tides,
        tide_terminal_ids: &["11", "17"],
        weather_forecast_rows: &missing_weather,
        weather_rule_rows: &rules,
    });
    let mapped_weather = [
        weather_a,
        weather(
            200.0,
            Some(70.0),
            Some(1.0),
            Some(-0.0),
            Some(30.0),
            Some(20.0),
        ),
        weather(100.0, None, Some(3.0), Some(20.0), None, Some(40.0)),
        weather(
            f64::NAN,
            Some(20.0),
            Some(0.0),
            Some(10.0),
            Some(15.0),
            Some(8.0),
        ),
        weather(
            f64::NAN,
            Some(50.0),
            Some(2.0),
            Some(8.0),
            Some(20.0),
            Some(10.0),
        ),
        weather(
            0.0,
            Some(20.0),
            Some(0.0),
            Some(10.0),
            Some(15.0),
            Some(8.0),
        ),
        weather(-0.0, Some(95.0), None, Some(30.0), Some(60.0), None),
    ];
    let mapped_tides = [
        tide("11", 100.0, "D1", Some(1.0)),
        tide("11", 100.0, "D2", Some(-0.0)),
        tide("17", 100.0, "A", Some(2.0)),
        tide("17", f64::NAN, "AN1", None),
        tide("17", f64::NAN, "AN2", Some(-3.0)),
        tide("11", -0.0, "DZ", Some(4.0)),
        tide("99", 100.0, "ignored", Some(9.0)),
    ];
    let mapped = build_held_schedule_environment(HeldScheduleEnvironmentInput {
        slot_hour_seconds: &[100.0, 200.0, f64::NAN, -0.0],
        terminal_present: true,
        tide_forecast_rows: &mapped_tides,
        tide_terminal_ids: &["11", "17"],
        weather_forecast_rows: &mapped_weather,
        weather_rule_rows: &rules,
    });

    println!("{ORACLE_BEGIN}");
    println!(
        "missing-terminal\tn\t{}\t{}",
        number(missing.high_temperature_c()),
        projection_token(missing.project_slot("11", "17", 100.0)),
    );
    println!(
        "empty\tp\t{}\t{}",
        number(empty.high_temperature_c()),
        projection_token(empty.project_slot("11", "17", 100.0)),
    );
    let mapped_outputs = [
        mapped.project_slot("11", "17", 100.0),
        mapped.project_slot("11", "17", 200.0),
        mapped.project_slot("11", "17", f64::NAN),
        mapped.project_slot("11", "17", -0.0),
        mapped.project_slot("88", "17", 100.0),
    ];
    print!("mapped\tp\t{}", number(mapped.high_temperature_c()));
    // retain the source query order for slot projection outputs
    for output in mapped_outputs {
        print!("\t{}", projection_token(output));
    }
    println!();
    println!("{ORACLE_END}");
}

/// Prove the source guards and existing adjustment context use the same held rows.
#[test]
fn weather_context_guards_retain_exact_rows_and_rules() {
    let weather_rows = [weather(100.0, None, None, Some(10.0), None, None)];
    let rules = [HeldWeatherAdjustmentRule {
        adjustment_spaces: 1.0,
        capacity_type: "driveUp",
        is_enabled: true,
        max_adjustment_spaces: 2.0,
        sample_size: 10.0,
        weather_bucket: "temperature:mild",
    }];
    let missing = build_held_schedule_environment(HeldScheduleEnvironmentInput {
        slot_hour_seconds: &[100.0],
        terminal_present: false,
        tide_forecast_rows: &[],
        tide_terminal_ids: &[],
        weather_forecast_rows: &weather_rows,
        weather_rule_rows: &rules,
    });
    assert!(missing.weather_adjustment_index().is_none());
    let empty = build_held_schedule_environment(HeldScheduleEnvironmentInput {
        slot_hour_seconds: &[],
        terminal_present: true,
        tide_forecast_rows: &[],
        tide_terminal_ids: &[],
        weather_forecast_rows: &weather_rows,
        weather_rule_rows: &rules,
    });
    let empty_context = empty
        .weather_adjustment_index()
        .expect("empty present context");
    assert_eq!(empty_context.forecasts().len(), 0);
    assert_eq!(empty_context.weather(100.0), None);
    let present = build_held_schedule_environment(HeldScheduleEnvironmentInput {
        slot_hour_seconds: &[100.0],
        terminal_present: true,
        tide_forecast_rows: &[],
        tide_terminal_ids: &[],
        weather_forecast_rows: &weather_rows,
        weather_rule_rows: &rules,
    });
    let present_context = present
        .weather_adjustment_index()
        .expect("held present context");
    assert_eq!(
        present_context.forecasts().collect::<Vec<_>>(),
        [weather_rows[0].weather]
    );
    let live = crate::jobs::forecast_capacity_blend::ForecastCapacityPair {
        drive_up_capacity: 100.0,
        reservable_capacity: Some(50.0),
    };
    let capacity = crate::jobs::forecast_capacity_blend::ForecastCapacityPair {
        drive_up_capacity: 11.0,
        reservable_capacity: Some(5.0),
    };
    use crate::jobs::forecast_weather_capacity_adjustment::{
        ForecastWeatherAdjustmentInput, adjust_forecast_capacity_for_weather,
    };
    // the same settled index serves multiple request pairs with independent ceilings
    for (input, expected) in [(&capacity, 12.0), (&live, 100.0)] {
        let result = adjust_forecast_capacity_for_weather(ForecastWeatherAdjustmentInput {
            capacity: input,
            context: Some(present_context),
            live_capacity: &live,
            slot_hour_seconds: 100.0,
            terminal_present: true,
        });
        assert_eq!(result.pair().drive_up_capacity, expected);
    }
}
