//! Exact tide, weather, and estimate-context projections for forecast slots.

/// Match the TypeScript disruption threshold of fifteen minutes.
pub const DELAY_DISRUPTION_SECONDS: f64 = 15.0 * 60.0;

/// Borrow one tide observation without taking provider or persistence ownership.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastTideConditions<'a> {
    pub station_id: &'a str,
    pub water_level_m: Option<f64>,
}

/// Preserve the runtime slot-tide distinction between omitted and nullable fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastSlotTide<'a> {
    pub arrival_station_id: Option<&'a str>,
    pub arrival_water_level_m: Option<Option<f64>>,
    pub lowest_water_level_m: Option<f64>,
    pub station_id: &'a str,
    pub water_level_m: Option<f64>,
}

/// Carry the nullable weather fields consumed by the forecast slot projection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastWeatherConditions {
    pub cloud_cover_percent: Option<f64>,
    pub precipitation_mm: Option<f64>,
    pub temperature_c: Option<f64>,
    pub wind_gust_kmh: Option<f64>,
    pub wind_speed_kmh: Option<f64>,
}

/// Carry the complete weather object emitted for a forecast slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastSlotWeather {
    pub cloud_cover_percent: Option<f64>,
    pub high_temperature_c: Option<f64>,
    pub precipitation_mm: Option<f64>,
    pub temperature_c: Option<f64>,
    pub wind_gust_kmh: Option<f64>,
    pub wind_speed_kmh: Option<f64>,
}

/// Project only the crossing fields required by the context decisions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastCrossingSignal {
    pub departure_delta: Option<f64>,
    pub is_cancelled: bool,
}

/// Project only the historical sample count required by confidence selection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalSignal {
    pub sample_size: f64,
}

/// Preserve the canonical forecast confidence literals.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastEstimateConfidence {
    Low,
    Medium,
    High,
}

/// Preserve the canonical forecast source literals.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastEstimateSource {
    Blended,
    Disruption,
    Historical,
    Live,
}

/// Reproduce JavaScript `Math.min` including NaN and signed-zero behavior.
fn javascript_math_min(left: f64, right: f64) -> f64 {
    // any NaN argument makes the complete JavaScript result NaN
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // either negative zero wins when both values compare equal to zero
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_negative() || right.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    // select the smaller ordered nonzero value
    if left < right { left } else { right }
}

/// Reproduce JavaScript `Math.max` including NaN and signed-zero behavior.
fn javascript_math_max(left: f64, right: f64) -> f64 {
    // any NaN argument makes the complete JavaScript result NaN
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // either positive zero wins when both values compare equal to zero
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    // select the greater ordered nonzero value
    if left > right { left } else { right }
}

/// Return the lowest present tide level while ignoring only null observations.
pub fn get_lowest_tide_level(
    departure_tide: Option<&ForecastTideConditions<'_>>,
    arrival_tide: Option<&ForecastTideConditions<'_>>,
) -> Option<f64> {
    let departure_level = departure_tide.and_then(|tide| tide.water_level_m);
    let arrival_level = arrival_tide.and_then(|tide| tide.water_level_m);
    match (departure_level, arrival_level) {
        (Some(departure), Some(arrival)) => Some(javascript_math_min(departure, arrival)),
        (Some(departure), None) => Some(departure),
        (None, Some(arrival)) => Some(arrival),
        (None, None) => None,
    }
}

/// Build the slot tide object or preserve its omitted state when both inputs are absent.
pub fn get_slot_tide<'a>(
    departure_tide: Option<&ForecastTideConditions<'a>>,
    arrival_tide: Option<&ForecastTideConditions<'a>>,
) -> Option<ForecastSlotTide<'a>> {
    // an absent pair maps to JavaScript undefined instead of an empty object
    let fallback_tide = departure_tide.or(arrival_tide)?;
    Some(ForecastSlotTide {
        arrival_station_id: arrival_tide.map(|tide| tide.station_id),
        arrival_water_level_m: arrival_tide.map(|tide| tide.water_level_m),
        lowest_water_level_m: get_lowest_tide_level(departure_tide, arrival_tide),
        station_id: fallback_tide.station_id,
        water_level_m: departure_tide.and_then(|tide| tide.water_level_m),
    })
}

/// Return the high temperature across present hourly values.
pub fn get_high_temperature_c(
    forecasts_by_hour: Option<&[ForecastWeatherConditions]>,
) -> Option<f64> {
    // ignore nullable temperatures before applying the JavaScript maximum reduction
    forecasts_by_hour
        .unwrap_or(&[])
        .iter()
        .filter_map(|weather| weather.temperature_c)
        .reduce(javascript_math_max)
}

/// Build the slot weather object or preserve its omitted state when input is absent.
pub fn get_slot_weather(
    weather: Option<&ForecastWeatherConditions>,
    high_temperature_c: Option<f64>,
) -> Option<ForecastSlotWeather> {
    // absent weather maps to JavaScript undefined regardless of the supplied high
    let weather = weather?;
    Some(ForecastSlotWeather {
        cloud_cover_percent: weather.cloud_cover_percent,
        high_temperature_c,
        precipitation_mm: weather.precipitation_mm,
        temperature_c: weather.temperature_c,
        wind_gust_kmh: weather.wind_gust_kmh,
        wind_speed_kmh: weather.wind_speed_kmh,
    })
}

/// Detect cancellation or an absolute departure delay at the inclusive threshold.
pub fn is_disrupted(crossing: Option<&ForecastCrossingSignal>) -> bool {
    // missing crossings cannot establish a live disruption
    let Some(crossing) = crossing else {
        return false;
    };
    // cancellation short-circuits the delay comparison exactly like JavaScript
    if crossing.is_cancelled {
        return true;
    }
    crossing.departure_delta.unwrap_or(0.0).abs() >= DELAY_DISRUPTION_SECONDS
}

/// Select confidence from disruption, live presence, and historical sample size.
pub fn get_confidence(
    historical: Option<&ForecastHistoricalSignal>,
    crossing: Option<&ForecastCrossingSignal>,
    disrupted: bool,
) -> ForecastEstimateConfidence {
    // disruptions always suppress confidence
    if disrupted {
        return ForecastEstimateConfidence::Low;
    }
    let sample_size = historical.map_or(0.0, |estimate| estimate.sample_size);
    // a live crossing plus five samples is the only high-confidence path
    if crossing.is_some() && sample_size >= 5.0 {
        return ForecastEstimateConfidence::High;
    }
    // either live presence or three samples establishes medium confidence
    if crossing.is_some() || sample_size >= 3.0 {
        return ForecastEstimateConfidence::Medium;
    }
    ForecastEstimateConfidence::Low
}

/// Select the estimate source without inspecting unrelated estimate fields.
pub fn get_source(
    historical: Option<&ForecastHistoricalSignal>,
    crossing: Option<&ForecastCrossingSignal>,
    disrupted: bool,
) -> ForecastEstimateSource {
    // disruptions override all ordinary source combinations
    if disrupted {
        return ForecastEstimateSource::Disruption;
    }
    // two present inputs establish a blended estimate
    if historical.is_some() && crossing.is_some() {
        return ForecastEstimateSource::Blended;
    }
    // a crossing without history is a live-only estimate
    if crossing.is_some() {
        return ForecastEstimateSource::Live;
    }
    ForecastEstimateSource::Historical
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORECAST_SOURCE: &str = include_str!("../../../server/lib/forecast.ts");
    const SCHEDULE_SOURCE: &str = include_str!("../../../shared/contracts/schedules.ts");
    const TIDE_SOURCE: &str = include_str!("../../../server/lib/tides/context.ts");
    const WEATHER_SOURCE: &str = include_str!("../../../server/lib/weather/capacityAdjustment.ts");
    const NODE_ORACLE: &str = include_str!("forecast_slot_context_oracle.cjs");
    const ORACLE_BEGIN: &str = "forecast slot context oracle begin";
    const ORACLE_END: &str = "forecast slot context oracle end";

    /// Construct one nullable weather observation for focused vector cases.
    fn weather(temperature_c: Option<f64>) -> ForecastWeatherConditions {
        ForecastWeatherConditions {
            cloud_cover_percent: None,
            precipitation_mm: None,
            temperature_c,
            wind_gust_kmh: None,
            wind_speed_kmh: None,
        }
    }

    /// Encode a nullable binary64 value without losing NaN or signed zero.
    fn number_token(value: Option<f64>) -> String {
        match value {
            Some(number) if number.is_nan() => "nan".to_owned(),
            Some(number) => format!("x{:016x}", number.to_bits()),
            None => "n".to_owned(),
        }
    }

    /// Encode an omitted-or-nullable binary64 field.
    fn optional_number_token(value: Option<Option<f64>>) -> String {
        match value {
            Some(number) => number_token(number),
            None => "u".to_owned(),
        }
    }

    /// Encode an optional station field used only by closed fixtures.
    fn station_token(value: Option<&str>) -> String {
        match value {
            Some(station) => format!("s:{station}"),
            None => "u".to_owned(),
        }
    }

    /// Encode a projected tide object with stable field order.
    fn tide_token(value: Option<ForecastSlotTide<'_>>) -> String {
        let Some(tide) = value else {
            return "u".to_owned();
        };
        format!(
            "arrivalStation={};arrivalWater={};lowest={};station=s:{};water={}",
            station_token(tide.arrival_station_id),
            optional_number_token(tide.arrival_water_level_m),
            number_token(tide.lowest_water_level_m),
            tide.station_id,
            number_token(tide.water_level_m),
        )
    }

    /// Encode a projected weather object with stable field order.
    fn slot_weather_token(value: Option<ForecastSlotWeather>) -> String {
        let Some(weather) = value else {
            return "u".to_owned();
        };
        format!(
            "cloud={};high={};precip={};temperature={};gust={};wind={}",
            number_token(weather.cloud_cover_percent),
            number_token(weather.high_temperature_c),
            number_token(weather.precipitation_mm),
            number_token(weather.temperature_c),
            number_token(weather.wind_gust_kmh),
            number_token(weather.wind_speed_kmh),
        )
    }

    /// Encode canonical confidence literals for differential fixtures.
    const fn confidence_token(value: ForecastEstimateConfidence) -> &'static str {
        match value {
            ForecastEstimateConfidence::Low => "low",
            ForecastEstimateConfidence::Medium => "medium",
            ForecastEstimateConfidence::High => "high",
        }
    }

    /// Encode canonical source literals for differential fixtures.
    const fn source_token(value: ForecastEstimateSource) -> &'static str {
        match value {
            ForecastEstimateSource::Blended => "blended",
            ForecastEstimateSource::Disruption => "disruption",
            ForecastEstimateSource::Historical => "historical",
            ForecastEstimateSource::Live => "live",
        }
    }

    /// Encode one disruption, confidence, and source decision tuple.
    fn decision_token(
        historical: Option<&ForecastHistoricalSignal>,
        crossing: Option<&ForecastCrossingSignal>,
    ) -> String {
        let disrupted = is_disrupted(crossing);
        format!(
            "{};{};{}",
            u8::from(disrupted),
            confidence_token(get_confidence(historical, crossing, disrupted)),
            source_token(get_source(historical, crossing, disrupted)),
        )
    }

    /// Produce the cross-language cases from the public projection functions.
    fn oracle_vector_lines() -> Vec<String> {
        let departure_null = ForecastTideConditions {
            station_id: "depart",
            water_level_m: None,
        };
        let departure_negative_zero = ForecastTideConditions {
            station_id: "depart",
            water_level_m: Some(-0.0),
        };
        let departure_nan = ForecastTideConditions {
            station_id: "depart",
            water_level_m: Some(f64::NAN),
        };
        let departure_two = ForecastTideConditions {
            station_id: "depart",
            water_level_m: Some(2.0),
        };
        let arrival_positive_zero = ForecastTideConditions {
            station_id: "arrive",
            water_level_m: Some(0.0),
        };
        let arrival_one = ForecastTideConditions {
            station_id: "arrive",
            water_level_m: Some(1.0),
        };
        let arrival_negative_three = ForecastTideConditions {
            station_id: "arrive",
            water_level_m: Some(-3.0),
        };
        let null_weather = weather(None);
        let detailed_weather = ForecastWeatherConditions {
            cloud_cover_percent: Some(f64::NAN),
            precipitation_mm: Some(-0.0),
            temperature_c: Some(7.5),
            wind_gust_kmh: Some(f64::INFINITY),
            wind_speed_kmh: Some(-12.0),
        };
        let negative_zero_weather = weather(Some(-0.0));
        let positive_zero_weather = weather(Some(0.0));
        let negative_five_weather = weather(Some(-5.0));
        let negative_two_weather = weather(Some(-2.0));
        let nan_weather = weather(Some(f64::NAN));
        let ten_weather = weather(Some(10.0));
        let cancelled = ForecastCrossingSignal {
            departure_delta: Some(f64::NAN),
            is_cancelled: true,
        };
        let below_threshold = ForecastCrossingSignal {
            departure_delta: Some(899.999),
            is_cancelled: false,
        };
        let positive_threshold = ForecastCrossingSignal {
            departure_delta: Some(900.0),
            is_cancelled: false,
        };
        let negative_threshold = ForecastCrossingSignal {
            departure_delta: Some(-900.0),
            is_cancelled: false,
        };
        let nan_delta = ForecastCrossingSignal {
            departure_delta: Some(f64::NAN),
            is_cancelled: false,
        };
        let no_delta = ForecastCrossingSignal {
            departure_delta: None,
            is_cancelled: false,
        };
        let history_two = ForecastHistoricalSignal { sample_size: 2.0 };
        let history_three = ForecastHistoricalSignal { sample_size: 3.0 };
        let history_five = ForecastHistoricalSignal { sample_size: 5.0 };
        let history_nan = ForecastHistoricalSignal {
            sample_size: f64::NAN,
        };
        vec![
            format!(
                "lowest/absent={}",
                number_token(get_lowest_tide_level(None, None))
            ),
            format!(
                "lowest/arrival={}",
                number_token(get_lowest_tide_level(None, Some(&arrival_one)))
            ),
            format!(
                "lowest/ordered={}",
                number_token(get_lowest_tide_level(
                    Some(&departure_two),
                    Some(&arrival_negative_three),
                ))
            ),
            format!(
                "lowest/nan={}",
                number_token(get_lowest_tide_level(
                    Some(&departure_nan),
                    Some(&arrival_one),
                ))
            ),
            format!(
                "lowest/signed-zero={}",
                number_token(get_lowest_tide_level(
                    Some(&departure_negative_zero),
                    Some(&arrival_positive_zero),
                ))
            ),
            format!("tide/absent={}", tide_token(get_slot_tide(None, None))),
            format!(
                "tide/departure-null={}",
                tide_token(get_slot_tide(Some(&departure_null), None))
            ),
            format!(
                "tide/arrival-only={}",
                tide_token(get_slot_tide(None, Some(&arrival_one)))
            ),
            format!(
                "tide/both={}",
                tide_token(get_slot_tide(
                    Some(&departure_negative_zero),
                    Some(&arrival_positive_zero),
                ))
            ),
            format!(
                "tide/nan={}",
                tide_token(get_slot_tide(Some(&departure_nan), Some(&arrival_one)))
            ),
            format!("high/absent={}", number_token(get_high_temperature_c(None))),
            format!(
                "high/null={}",
                number_token(get_high_temperature_c(Some(&[null_weather])))
            ),
            format!(
                "high/negative-zero={}",
                number_token(get_high_temperature_c(Some(&[negative_zero_weather])))
            ),
            format!(
                "high/positive-zero={}",
                number_token(get_high_temperature_c(Some(&[
                    negative_zero_weather,
                    positive_zero_weather,
                ])))
            ),
            format!(
                "high/ordered={}",
                number_token(get_high_temperature_c(Some(&[
                    negative_five_weather,
                    negative_two_weather,
                ])))
            ),
            format!(
                "high/nan={}",
                number_token(get_high_temperature_c(Some(&[nan_weather, ten_weather])))
            ),
            format!(
                "weather/absent={}",
                slot_weather_token(get_slot_weather(None, Some(12.0)))
            ),
            format!(
                "weather/null={}",
                slot_weather_token(get_slot_weather(Some(&null_weather), None))
            ),
            format!(
                "weather/detailed={}",
                slot_weather_token(get_slot_weather(Some(&detailed_weather), Some(0.0)))
            ),
            format!("decision/absent={}", decision_token(None, None)),
            format!(
                "decision/cancelled={}",
                decision_token(Some(&history_five), Some(&cancelled))
            ),
            format!(
                "decision/below-threshold={}",
                decision_token(Some(&history_five), Some(&below_threshold))
            ),
            format!(
                "decision/positive-threshold={}",
                decision_token(Some(&history_five), Some(&positive_threshold))
            ),
            format!(
                "decision/negative-threshold={}",
                decision_token(Some(&history_five), Some(&negative_threshold))
            ),
            format!(
                "decision/nan-delta={}",
                decision_token(None, Some(&nan_delta))
            ),
            format!(
                "decision/live-only={}",
                decision_token(None, Some(&no_delta))
            ),
            format!(
                "decision/history-two={}",
                decision_token(Some(&history_two), None)
            ),
            format!(
                "decision/history-three={}",
                decision_token(Some(&history_three), None)
            ),
            format!(
                "decision/blended-five={}",
                decision_token(Some(&history_five), Some(&no_delta))
            ),
            format!(
                "decision/blended-nan={}",
                decision_token(Some(&history_nan), Some(&no_delta))
            ),
        ]
    }

    /// Bind every projection to the current TypeScript helper and contract boundaries.
    #[test]
    fn source_contract_preserves_current_helper_shapes() {
        assert!(FORECAST_SOURCE.contains("const getLowestTideLevel = ("));
        assert!(FORECAST_SOURCE.contains("typeof level === \"number\""));
        assert!(FORECAST_SOURCE.contains("arrivalWaterLevelM: arrivalTide?.waterLevelM"));
        assert!(FORECAST_SOURCE.contains("temperature !== null"));
        assert!(FORECAST_SOURCE.contains("Math.max(...temperatures)"));
        assert!(FORECAST_SOURCE.contains("Math.abs(crossing.departureDelta ?? 0)"));
        assert!(FORECAST_SOURCE.contains("(historical?.sampleSize ?? 0) >= 5"));
        assert!(FORECAST_SOURCE.contains("return \"blended\""));
        assert!(SCHEDULE_SOURCE.contains("arrivalWaterLevelM?: number | null"));
        assert!(TIDE_SOURCE.contains("waterLevelM: number | null"));
        assert!(WEATHER_SOURCE.contains("temperatureC: number | null"));
        assert!(NODE_ORACLE.contains("transpileModule"));
    }

    /// Preserve null filtering plus JavaScript NaN and signed-zero tide ordering.
    #[test]
    fn lowest_tide_matches_javascript_binary64_policy() {
        let negative_zero = ForecastTideConditions {
            station_id: "departure",
            water_level_m: Some(-0.0),
        };
        let positive_zero = ForecastTideConditions {
            station_id: "arrival",
            water_level_m: Some(0.0),
        };
        let nan = ForecastTideConditions {
            station_id: "departure",
            water_level_m: Some(f64::NAN),
        };
        assert_eq!(get_lowest_tide_level(None, None), None);
        assert_eq!(
            get_lowest_tide_level(Some(&negative_zero), Some(&positive_zero))
                .expect("both observations produce one value")
                .to_bits(),
            (-0.0_f64).to_bits()
        );
        assert!(
            get_lowest_tide_level(Some(&nan), Some(&positive_zero))
                .expect("NaN remains a present number")
                .is_nan()
        );
    }

    /// Preserve omitted arrival fields separately from present null arrival levels.
    #[test]
    fn slot_tide_preserves_undefined_and_null() {
        let departure = ForecastTideConditions {
            station_id: "departure",
            water_level_m: None,
        };
        let arrival = ForecastTideConditions {
            station_id: "arrival",
            water_level_m: None,
        };
        assert_eq!(get_slot_tide(None, None), None);
        let departure_only = get_slot_tide(Some(&departure), None).expect("departure emits tide");
        assert_eq!(departure_only.arrival_station_id, None);
        assert_eq!(departure_only.arrival_water_level_m, None);
        assert_eq!(departure_only.lowest_water_level_m, None);
        assert_eq!(departure_only.station_id, "departure");
        assert_eq!(departure_only.water_level_m, None);
        let arrival_only = get_slot_tide(None, Some(&arrival)).expect("arrival emits tide");
        assert_eq!(arrival_only.arrival_station_id, Some("arrival"));
        assert_eq!(arrival_only.arrival_water_level_m, Some(None));
        assert_eq!(arrival_only.station_id, "arrival");
    }

    /// Preserve maximum reduction semantics and direct nullable weather copying.
    #[test]
    fn weather_projection_matches_javascript_binary64_policy() {
        let negative_zero = weather(Some(-0.0));
        let positive_zero = weather(Some(0.0));
        let nan = weather(Some(f64::NAN));
        let ten = weather(Some(10.0));
        assert_eq!(get_high_temperature_c(None), None);
        assert_eq!(
            get_high_temperature_c(Some(&[negative_zero]))
                .expect("one negative zero remains present")
                .to_bits(),
            (-0.0_f64).to_bits()
        );
        assert_eq!(
            get_high_temperature_c(Some(&[negative_zero, positive_zero]))
                .expect("positive zero wins")
                .to_bits(),
            0.0_f64.to_bits()
        );
        assert!(
            get_high_temperature_c(Some(&[nan, ten]))
                .expect("NaN remains present")
                .is_nan()
        );
        assert_eq!(get_slot_weather(None, Some(10.0)), None);
        assert_eq!(
            get_slot_weather(Some(&ten), Some(12.0)),
            Some(ForecastSlotWeather {
                cloud_cover_percent: None,
                high_temperature_c: Some(12.0),
                precipitation_mm: None,
                temperature_c: Some(10.0),
                wind_gust_kmh: None,
                wind_speed_kmh: None,
            })
        );
    }

    /// Preserve inclusive disruption thresholds and confidence/source precedence.
    #[test]
    fn decision_projection_matches_current_precedence() {
        let just_below = ForecastCrossingSignal {
            departure_delta: Some(-899.999),
            is_cancelled: false,
        };
        let threshold = ForecastCrossingSignal {
            departure_delta: Some(-900.0),
            is_cancelled: false,
        };
        let nan = ForecastCrossingSignal {
            departure_delta: Some(f64::NAN),
            is_cancelled: false,
        };
        let history = ForecastHistoricalSignal { sample_size: 5.0 };
        assert!(!is_disrupted(None));
        assert!(!is_disrupted(Some(&just_below)));
        assert!(is_disrupted(Some(&threshold)));
        assert!(!is_disrupted(Some(&nan)));
        assert_eq!(
            get_confidence(Some(&history), Some(&threshold), true),
            ForecastEstimateConfidence::Low
        );
        assert_eq!(
            get_source(Some(&history), Some(&threshold), true),
            ForecastEstimateSource::Disruption
        );
        assert_eq!(
            get_confidence(Some(&history), Some(&just_below), false),
            ForecastEstimateConfidence::High
        );
        assert_eq!(
            get_source(Some(&history), Some(&just_below), false),
            ForecastEstimateSource::Blended
        );
    }

    /// Emit deterministic fixtures only when the closed checker explicitly requests them.
    #[test]
    fn closed_oracle_vectors() {
        let lines = oracle_vector_lines();
        assert_eq!(lines.len(), 30);
        // normal unit runs prove fixture construction without adding captured output
        if std::env::var_os("FORECAST_SLOT_CONTEXT_EMIT_ORACLE").is_none() {
            return;
        }
        println!("\n{ORACLE_BEGIN}");
        // print every stable cross-language vector for the checker
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}
