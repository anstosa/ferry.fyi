use super::*;

/// Encode exact binary64 values without erasing NaN or signed zero.
fn bits(value: f64) -> String {
    format!("{:016x}", value.to_bits())
}

/// Encode one nullable binary64 field for the cross-runtime protocol.
fn option_bits(value: Option<f64>) -> String {
    value.map_or_else(|| "null".to_owned(), bits)
}

/// Compare the three ordered row projections with the actual TypeScript mappers.
#[test]
fn environment_rows_differential_protocol() {
    let weather = decode_forecast_postgres_weather_rows(vec![
        ForecastPostgresWeatherRow {
            cloud_cover_percent: Some(f64::NAN),
            forecast_for: i32::MIN,
            precipitation_mm: Some(-0.0),
            temperature_c: None,
            wind_gust_kmh: Some(f64::INFINITY),
            wind_speed_kmh: Some(-12.5),
        },
        ForecastPostgresWeatherRow {
            cloud_cover_percent: None,
            forecast_for: i32::MIN,
            precipitation_mm: None,
            temperature_c: Some(7.25),
            wind_gust_kmh: None,
            wind_speed_kmh: Some(f64::NEG_INFINITY),
        },
    ]);
    let rules = decode_forecast_postgres_weather_rule_rows(vec![
        ForecastPostgresWeatherRuleRow {
            adjustment_spaces: f64::NAN,
            capacity_type: "future-capacity".to_owned(),
            is_enabled: true,
            max_adjustment_spaces: -0.0,
            sample_size: i32::MAX,
            weather_bucket: "future-bucket".to_owned(),
        },
        ForecastPostgresWeatherRuleRow {
            adjustment_spaces: -4.5,
            capacity_type: "driveUp".to_owned(),
            is_enabled: false,
            max_adjustment_spaces: f64::INFINITY,
            sample_size: i32::MIN,
            weather_bucket: "future-bucket".to_owned(),
        },
    ]);
    let tides = decode_forecast_postgres_tide_rows(vec![
        ForecastPostgresTideRow {
            forecast_for: i32::MAX,
            station_id: "9447130".to_owned(),
            water_level_m: None,
        },
        ForecastPostgresTideRow {
            forecast_for: i32::MAX,
            station_id: "future-station".to_owned(),
            water_level_m: Some(f64::NAN),
        },
    ]);

    println!("forecast postgres environment rows oracle begin");
    for (index, row) in weather.iter().enumerate() {
        println!(
            "weather;{index};{};{};{};{};{};{}",
            bits(row.forecast_for_seconds),
            option_bits(row.weather.cloud_cover_percent),
            option_bits(row.weather.precipitation_mm),
            option_bits(row.weather.temperature_c),
            option_bits(row.weather.wind_gust_kmh),
            option_bits(row.weather.wind_speed_kmh),
        );
    }
    for (index, row) in rules.iter().enumerate() {
        println!(
            "rule;{index};{};{};{};{};{};{}",
            bits(row.adjustment_spaces),
            row.capacity_type,
            row.is_enabled,
            bits(row.max_adjustment_spaces),
            bits(row.sample_size),
            row.weather_bucket,
        );
    }
    for (index, row) in tides.iter().enumerate() {
        println!(
            "tide;{index};{};{};{}",
            bits(row.forecast_for_seconds),
            row.station_id,
            option_bits(row.water_level_m),
        );
    }
    println!("forecast postgres environment rows oracle end");
}

/// Preserve physical sequence and duplicates while retaining unknown strings verbatim.
#[test]
fn environment_rows_preserve_sequence_duplicates_and_unknown_strings() {
    let rules = vec![
        ForecastPostgresWeatherRuleRow {
            adjustment_spaces: 1.0,
            capacity_type: "future".to_owned(),
            is_enabled: false,
            max_adjustment_spaces: 2.0,
            sample_size: 3,
            weather_bucket: "unknown".to_owned(),
        },
        ForecastPostgresWeatherRuleRow {
            adjustment_spaces: 1.0,
            capacity_type: "future".to_owned(),
            is_enabled: false,
            max_adjustment_spaces: 2.0,
            sample_size: 3,
            weather_bucket: "unknown".to_owned(),
        },
    ];
    let decoded = decode_forecast_postgres_weather_rule_rows(rules);

    assert_eq!(decoded.len(), 2);
    assert_eq!(decoded[0], decoded[1]);
    assert_eq!(decoded[0].capacity_type, "future");
    assert_eq!(decoded[0].weather_bucket, "unknown");
}
