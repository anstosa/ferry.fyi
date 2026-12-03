use super::*;
use crate::jobs::forecast_live_crossing::{ForecastLiveCrossing, LiveCrossingValue::Value};

const ORACLE_BEGIN: &str = "forecast operational factors oracle begin";
const ORACLE_END: &str = "forecast operational factors oracle end";

/// Construct one generated crossing with only factor-owned fields varied.
fn crossing(is_cancelled: bool, departure_delta: Option<f64>) -> ForecastLiveCrossing {
    ForecastLiveCrossing {
        arrival_id: "17".to_owned(),
        departure_delta,
        departure_id: "11".to_owned(),
        departure_time: 0.0,
        drive_up_capacity: Value(0.0),
        capacity_report_updated_at: None,
        has_drive_up: Value(true),
        has_reservations: Value(false),
        is_cancelled: Value(is_cancelled),
        reservable_capacity: Value(0.0),
        total_capacity: Value(0.0),
        vessel_id: None,
        vessel_name: None,
    }
}

/// Construct one generated tide preserving missing and explicit-null fields.
const fn tide(
    lowest_water_level_m: Option<Option<f64>>,
    water_level_m: Option<f64>,
    arrival_water_level_m: Option<Option<f64>>,
) -> SlotTide {
    SlotTide {
        arrival_station_id: None,
        arrival_water_level_m,
        lowest_water_level_m,
        station_id: String::new(),
        water_level_m,
    }
}

/// Construct one complete generated weather shape.
const fn weather(
    high_temperature_c: Option<f64>,
    cloud_cover_percent: Option<f64>,
    precipitation_mm: Option<f64>,
    wind_speed_kmh: Option<f64>,
    wind_gust_kmh: Option<f64>,
) -> SlotWeather {
    SlotWeather {
        cloud_cover_percent,
        high_temperature_c,
        precipitation_mm,
        temperature_c: None,
        wind_gust_kmh,
        wind_speed_kmh,
    }
}

/// Construct one borrowed slot view.
const fn slot<'a>(
    mate_id: &'a str,
    has_passed: bool,
    cancellation_reason: Option<CancellationReason>,
    crossing: Option<&'a ForecastLiveCrossing>,
    tide: Option<&'a SlotTide>,
    weather: Option<&'a SlotWeather>,
) -> OperationalForecastSlot<'a> {
    OperationalForecastSlot {
        cancellation_reason,
        crossing,
        has_passed,
        mate_id,
        tide,
        weather,
    }
}

/// Construct one neutral held factor input.
fn input<'a>(
    slot: OperationalForecastSlot<'a>,
    cancelled_run_labels: &'a [String],
) -> OperationalForecastFactorsInput<'a> {
    OperationalForecastFactorsInput {
        adjusted: OperationalForecastCapacityPair {
            drive_up_capacity: 80.0,
            reservable_capacity: Some(20.0),
        },
        blended: OperationalForecastCapacityPair {
            drive_up_capacity: 80.0,
            reservable_capacity: Some(20.0),
        },
        cancelled_run_labels,
        departure_terminal_id: "11",
        disrupted: false,
        forecast_crossing: None,
        historical_factors: None,
        live_is_uninformative: false,
        rollover_demand: 0.0,
        slot,
    }
}

/// Encode generated factors without a serialization dependency.
fn factor_token(factors: &[ForecastFactor]) -> String {
    factors
        .iter()
        .map(|factor| {
            format!(
                "{}|{}|{}",
                factor.label,
                factor.impact.as_str(),
                factor.detail
            )
        })
        .collect::<Vec<_>>()
        .join(";;")
}

/// Encode the complete nullable tidal result.
fn risk_token(
    risk: Option<TidalCancellationRisk>,
) -> Result<String, OperationalForecastFactorError> {
    // null remains distinct from every truthy result object
    let Some(risk) = risk else {
        return Ok("null".to_owned());
    };
    let tide_level = match risk.tide_level_m {
        Some(value) => format_number_text(value)?,
        None => "null".to_owned(),
    };
    Ok(format!(
        "{}|{}|{}",
        risk.title, tide_level, risk.explanation
    ))
}

/// Encode one differential case from both public functions.
fn case_token(
    name: &str,
    input: OperationalForecastFactorsInput<'_>,
) -> Result<String, OperationalForecastFactorError> {
    let departure_terminal_id = input.departure_terminal_id;
    let slot = input.slot;
    let factors = get_operational_forecast_factors(input)?;
    let risk = get_tidal_cancellation_risk(departure_terminal_id, slot)?;
    Ok(format!(
        "{name}\t{}\t{}",
        factor_token(&factors),
        risk_token(risk)?
    ))
}

/// Build the nine exact actual-source differential vectors.
fn closed_protocol() -> Result<String, OperationalForecastFactorError> {
    let empty_labels = Vec::new();
    let mut cases = Vec::new();

    let forecast_crossing = crossing(false, None);
    let slot_crossing = crossing(false, Some(-901.0));
    let complete_tide = tide(Some(Some(-1.0)), None, None);
    let complete_weather = weather(Some(20.0), Some(25.5), Some(25.4), Some(10.0), Some(20.0));
    let labels = vec!["8:00 AM".to_owned(), "9:00 AM".to_owned()];
    let historical = vec![factor("Historical", ForecastFactorImpact::Neutral, "held")];
    let mut complete = input(
        slot(
            "17",
            false,
            None,
            Some(&slot_crossing),
            Some(&complete_tide),
            Some(&complete_weather),
        ),
        &labels,
    );
    complete.adjusted = OperationalForecastCapacityPair {
        drive_up_capacity: 60.0,
        reservable_capacity: Some(10.0),
    };
    complete.disrupted = true;
    complete.forecast_crossing = Some(&forecast_crossing);
    complete.historical_factors = Some(&historical);
    complete.rollover_demand = 10.0;
    cases.push(case_token("complete-order", complete)?);

    let threshold_tide = tide(Some(Some(-0.6)), None, None);
    let threshold_weather = weather(Some(-17.5), Some(-0.5), Some(0.508), Some(0.0), Some(-0.0));
    let mut live_only = input(
        slot(
            "17",
            false,
            None,
            None,
            Some(&threshold_tide),
            Some(&threshold_weather),
        ),
        &empty_labels,
    );
    live_only.adjusted.drive_up_capacity = 81.0;
    live_only.forecast_crossing = Some(&forecast_crossing);
    cases.push(case_token("live-only-threshold", live_only)?);

    let insensitive_tide = tide(Some(Some(-0.2)), None, None);
    let null_weather = weather(None, None, None, None, None);
    let mut uninformative = input(
        slot(
            "14",
            false,
            None,
            None,
            Some(&insensitive_tide),
            Some(&null_weather),
        ),
        &empty_labels,
    );
    uninformative.departure_terminal_id = "5";
    uninformative.live_is_uninformative = true;
    cases.push(case_token(
        "uninformative-null-weather-insensitive-tide",
        uninformative,
    )?);

    let derived_tide = tide(None, Some(-0.7), None);
    let mut missing_lowest = input(
        slot("17", false, None, None, Some(&derived_tide), None),
        &empty_labels,
    );
    missing_lowest.adjusted.drive_up_capacity = 81.0;
    cases.push(case_token("missing-lowest-derived-risk", missing_lowest)?);

    let cancelled_crossing = crossing(true, Some(0.0));
    let cancelled_tide = tide(Some(Some(-0.1)), None, None);
    let mut cancelled = input(
        slot(
            "17",
            true,
            None,
            Some(&cancelled_crossing),
            Some(&cancelled_tide),
            None,
        ),
        &empty_labels,
    );
    cancelled.disrupted = true;
    cases.push(case_token("cancelled-nontidal-truthy", cancelled)?);

    let past_tide = tide(Some(Some(-1.0)), None, None);
    cases.push(case_token(
        "past-low-tide-no-risk",
        input(
            slot("17", true, None, None, Some(&past_tide), None),
            &empty_labels,
        ),
    )?);

    let tidal_crossing = crossing(true, None);
    let mut confirmed = input(
        slot(
            "17",
            false,
            Some(CancellationReason::Tidal),
            Some(&tidal_crossing),
            None,
            None,
        ),
        &empty_labels,
    );
    confirmed.disrupted = true;
    cases.push(case_token("confirmed-tidal-missing-tide", confirmed)?);

    let below_threshold_tide = tide(Some(Some(-0.6000000000000001)), None, None);
    cases.push(case_token(
        "below-threshold-risk",
        input(
            slot("17", false, None, None, Some(&below_threshold_tide), None),
            &empty_labels,
        ),
    )?);

    let boundary_tide = tide(Some(Some(-2.55 / 3.28084)), None, None);
    let boundary_weather = weather(
        Some((-32.1 * 5.0) / 9.0),
        Some(-0.1),
        Some(67.945),
        Some(-0.1),
        Some(-0.1),
    );
    let mut boundaries = input(
        slot(
            "17",
            false,
            None,
            None,
            Some(&boundary_tide),
            Some(&boundary_weather),
        ),
        &empty_labels,
    );
    boundaries.adjusted.drive_up_capacity = 79.0;
    cases.push(case_token("binary-format-boundaries", boundaries)?);

    let nan_crossing = crossing(false, Some(f64::NAN));
    let nan_tide = tide(Some(Some(f64::NAN)), None, None);
    let nan_weather = weather(
        Some(f64::NAN),
        Some(f64::NAN),
        Some(f64::NAN),
        Some(f64::NAN),
        Some(f64::INFINITY),
    );
    let mut nan = input(
        slot(
            "17",
            false,
            None,
            Some(&nan_crossing),
            Some(&nan_tide),
            Some(&nan_weather),
        ),
        &empty_labels,
    );
    nan.adjusted.drive_up_capacity = f64::NAN;
    nan.disrupted = true;
    cases.push(case_token("nan-branch-semantics", nan)?);

    let infinite_crossing = crossing(false, Some(f64::INFINITY));
    let infinite_tide = tide(Some(Some(f64::INFINITY)), None, None);
    let infinite_weather = weather(
        Some(f64::INFINITY),
        Some(f64::NEG_INFINITY),
        Some(f64::INFINITY),
        Some(f64::INFINITY),
        Some(f64::NEG_INFINITY),
    );
    let mut infinite = input(
        slot(
            "17",
            false,
            None,
            Some(&infinite_crossing),
            Some(&infinite_tide),
            Some(&infinite_weather),
        ),
        &empty_labels,
    );
    infinite.disrupted = true;
    cases.push(case_token("infinite-copy-semantics", infinite)?);

    let large_tide = tide(Some(Some(-1e21)), None, None);
    let large_weather = weather(None, None, Some(25.4 * 1e21), None, None);
    let large_labels = vec!["large carry".to_owned()];
    let mut large = input(
        slot(
            "17",
            false,
            None,
            None,
            Some(&large_tide),
            Some(&large_weather),
        ),
        &large_labels,
    );
    large.adjusted.drive_up_capacity = 79.0;
    large.rollover_demand = f64::INFINITY;
    cases.push(case_token("large-tofixed-and-rollover", large)?);

    Ok(cases.join("\n"))
}

/// Match all extracted TypeScript factors and full tidal objects byte for byte.
#[test]
fn closed_vectors_match_actual_typescript() {
    let protocol = closed_protocol().expect("closed fixtures retain exact number copy");
    assert_eq!(protocol.lines().count(), 12);
    assert!(protocol.contains("2.67 in"));
    assert!(protocol.contains("cancelled-nontidal-truthy\t"));
    // emit marker-delimited bytes only for the isolated differential checker
    if std::env::var_os("FORECAST_OPERATIONAL_FACTORS_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}\n{protocol}\n{ORACLE_END}");
    }
}

/// Preserve null, signed-zero, half-rounding, and exact binary `toFixed` copy.
#[test]
fn copy_helpers_match_numeric_edges() {
    assert_eq!(get_temperature_text(None).unwrap(), "high unavailable");
    assert_eq!(get_cloud_cover_text(Some(-0.5)).unwrap(), "clear");
    assert_eq!(get_precipitation_text(Some(0.0)).unwrap(), "None");
    assert_eq!(javascript_to_fixed(2.675, 2).unwrap(), "2.67");
    assert_eq!(javascript_to_fixed(2.55, 1).unwrap(), "2.5");
    assert_eq!(javascript_to_fixed(-0.0, 2).unwrap(), "0.00");
    assert!(javascript_math_round(-0.1).is_sign_negative());
}

/// Preserve sensitive-route cancellation truthiness and threshold ordering.
#[test]
fn tidal_risk_matches_shared_result_semantics() {
    let empty_tide = tide(None, None, None);
    let cancelled = crossing(true, None);
    let non_tidal = get_tidal_cancellation_risk(
        "11",
        slot("17", true, None, Some(&cancelled), Some(&empty_tide), None),
    )
    .unwrap()
    .expect("non-tidal cancellation remains truthy");
    assert_eq!(non_tidal.title, "Sailing Cancelled");
    let threshold = tide(Some(Some(-0.6)), None, None);
    assert_eq!(
        get_tidal_cancellation_risk("11", slot("17", false, None, None, Some(&threshold), None))
            .unwrap(),
        None
    );
    let past = tide(Some(Some(-1.0)), None, None);
    assert_eq!(
        get_tidal_cancellation_risk("11", slot("17", true, None, None, Some(&past), None)).unwrap(),
        None
    );
}

/// Preserve exceptional and large-number JavaScript copy without narrowing.
#[test]
fn exceptional_and_large_number_copy_matches_javascript() {
    assert_eq!(get_cloud_cover_text(Some(f64::NAN)).unwrap(), "NaN% cover");
    assert_eq!(
        get_delay_forecast_text(Some(f64::NAN)).unwrap(),
        "delay unavailable"
    );
    assert_eq!(javascript_to_fixed(f64::INFINITY, 2).unwrap(), "Infinity");
    assert_eq!(
        javascript_to_fixed(TO_FIXED_DECIMAL_LIMIT, 2).unwrap(),
        "1e+21"
    );
}

/// Clone historical factor values before appending operational explanations.
#[test]
fn historical_factors_remain_source_owned() {
    let historical = vec![factor("held", ForecastFactorImpact::Lower, "original")];
    let labels = Vec::new();
    let mut value = input(slot("17", false, None, None, None, None), &labels);
    value.historical_factors = Some(&historical);
    let factors = get_operational_forecast_factors(value).unwrap();
    assert_eq!(historical.len(), 1);
    assert_eq!(historical[0].detail, "original");
    assert_eq!(factors[0], historical[0]);
    assert_eq!(factors.len(), 2);
}
