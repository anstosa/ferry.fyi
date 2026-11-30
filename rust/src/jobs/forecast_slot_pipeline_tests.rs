use super::*;
use crate::jobs::forecast_live_crossing::{
    ForecastLiveCrossing,
    LiveCrossingValue::{Missing, Null, Value},
};

use crate::{
    contract::{
        ForecastFactor, ForecastFactorImpact, ForecastFullRisk, ForecastRouteClass, SlotTide,
        SlotWeather,
    },
    jobs::{
        forecast_historical_numeric_pipeline::ForecastHistoricalNumericEstimate,
        forecast_peak_calibration::{
            ForecastCapacityPair as PeakCapacityPair, ForecastPeakCalibration,
        },
        forecast_weather_capacity_adjustment::{
            HeldWeatherAdjustmentRule, HeldWeatherConditions, HeldWeatherForecastRow,
        },
    },
};

const NOW: f64 = 1_772_388_000.0;
const HOUR: f64 = NOW + 3600.0;

/// Create one generated slot crossing with a fresh report.
fn crossing(drive_up_capacity: f64, reservable_capacity: f64) -> ForecastLiveCrossing {
    ForecastLiveCrossing {
        arrival_id: "17".to_owned(),
        departure_delta: None,
        departure_id: "11".to_owned(),
        departure_time: HOUR,
        drive_up_capacity: Value(drive_up_capacity),
        capacity_report_updated_at: Some(Some(NOW)),
        has_drive_up: Value(true),
        has_reservations: Value(true),
        is_cancelled: Value(false),
        reservable_capacity: Value(reservable_capacity),
        total_capacity: Value(100.0),
        vessel_id: None,
        vessel_name: None,
    }
}

/// Retain the exact input estimate's numeric values and first factor.
fn historical(
    drive_up_capacity: f64,
    reservable_capacity: f64,
    full_probability: f64,
    full_risk: ForecastFullRisk,
) -> ForecastHistoricalCandidateEstimate {
    ForecastHistoricalCandidateEstimate {
        demand_shock_adjustment: None,
        factors: vec![ForecastFactor {
            detail: "kept first".to_owned(),
            impact: ForecastFactorImpact::Neutral,
            label: "fixture historical".to_owned(),
        }],
        numeric: ForecastHistoricalNumericEstimate {
            calibration: ForecastPeakCalibration {
                demand_pressure: 0.0,
                full_probability,
                full_risk,
                route_class: ForecastRouteClass::Reservation,
                should_use_peak_capacity: false,
                weighted_full_share: 0.0,
                weighted_fullish_share: 0.0,
                weighted_quantile: 0.5,
            },
            capacity: PeakCapacityPair {
                drive_up_capacity,
                reservable_capacity: Some(reservable_capacity),
            },
            full_probability,
            full_risk,
            route_class: ForecastRouteClass::Reservation,
            sample_size: 7,
            weight: 7.0,
        },
    }
}

/// Construct the generated tide field used for both explanation and risk.
fn tide(level: f64) -> SlotTide {
    SlotTide {
        arrival_station_id: None,
        arrival_water_level_m: None,
        lowest_water_level_m: Some(Some(level)),
        station_id: "held".to_owned(),
        water_level_m: Some(level),
    }
}

/// Construct one already-returned rule with enough samples to apply.
const fn rule(
    capacity_type: &'static str,
    adjustment_spaces: f64,
) -> HeldWeatherAdjustmentRule<'static> {
    HeldWeatherAdjustmentRule {
        adjustment_spaces,
        capacity_type,
        is_enabled: true,
        max_adjustment_spaces: 30.0,
        sample_size: 12.0,
        weather_bucket: "precipitation:light",
    }
}

/// Encode binary64 numbers without losing signed zero or meaningful precision.
fn numeric(value: Option<f64>) -> String {
    // retain null while canonicalizing unordered values
    match value {
        None => "null".to_owned(),
        Some(number) if number.is_nan() => "nan".to_owned(),
        Some(number) => format!("{:016x}", number.to_bits()),
    }
}

/// Emit one unambiguous held protocol row including every estimate field.
fn emit(name: &str, output: Option<FinalizedForecastSlot<CrossingEstimate>>) {
    // a missing forecast is distinct from present zero-valued capacities
    let Some(output) = output else {
        println!("{name}\tnull");
        return;
    };
    let estimate = output.estimate;
    let factors = estimate.factors.expect("generated factors");
    print!(
        "{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        output.coherence_rewritten,
        estimate.confidence.expect("generated confidence").as_str(),
        numeric(Some(estimate.drive_up_capacity)),
        numeric(estimate.full_probability),
        estimate.full_risk.expect("generated full risk").as_str(),
        numeric(Some(output.next_rollover_demand)),
        numeric(Some(output.pre_coherence_probability)),
        numeric(estimate.reservable_capacity),
        estimate
            .route_class
            .expect("generated route class")
            .as_str(),
        numeric(estimate.sample_size),
        estimate.source.expect("generated estimate source").as_str(),
        factors.len(),
    );
    // each ordered factor retains its full original text and wire enum
    for factor in factors {
        assert!(!factor.label.contains(['\t', '\n']));
        assert!(!factor.detail.contains(['\t', '\n']));
        print!(
            "\t{}\t{}\t{}",
            factor.label,
            factor.detail,
            factor.impact.as_str()
        );
    }
    println!();
}

/// Exercise complete held slot calculation under matching original TypeScript observations.
#[test]
fn held_slot_pipeline_differential() {
    use ForecastFullRisk::{High, Likely, Low};
    use ForecastSlotReportSelection::{
        Informative, UninformativeAccepted, UninformativeSuppressed,
    };

    let labels = ["7:10 AM".to_owned(), "8:20 AM".to_owned()];
    let base = || ForecastSlotPipelineInput {
        cancelled_run_labels: &labels,
        historical: None,
        reconcile: false,
        report_selection: Informative,
        rollover_demand: 0.0,
        held: HeldForecastSlot {
            capacity_reporting_started_at_seconds: Some(NOW - 600.0),
            departure_terminal_id: "11",
            gate: CapacityReportingGate::On,
            now_milliseconds: NOW * 1000.0,
            slot: OperationalForecastSlot {
                cancellation_reason: None,
                crossing: None,
                has_passed: false,
                mate_id: "17",
                tide: None,
                weather: None,
            },
            slot_hour_seconds: HOUR,
            slot_time_milliseconds: HOUR * 1000.0,
            terminal_present: true,
            total_capacity: 100.0,
            weather_context: None,
        },
    };
    let conditions = HeldWeatherConditions {
        cloud_cover_percent: Some(50.0),
        precipitation_mm: Some(1.0),
        temperature_c: Some(8.0),
        wind_gust_kmh: Some(28.0),
        wind_speed_kmh: Some(14.0),
    };
    let weather = SlotWeather {
        cloud_cover_percent: conditions.cloud_cover_percent,
        high_temperature_c: Some(14.0),
        precipitation_mm: conditions.precipitation_mm,
        temperature_c: conditions.temperature_c,
        wind_gust_kmh: conditions.wind_gust_kmh,
        wind_speed_kmh: conditions.wind_speed_kmh,
    };
    let rules = [rule("driveUp", -10.0), rule("reservable", 6.0)];
    let current = [HeldWeatherForecastRow {
        forecast_for_seconds: HOUR,
        weather: conditions,
    }];
    let previous = [HeldWeatherForecastRow {
        forecast_for_seconds: HOUR - 3600.0,
        weather: conditions,
    }];
    let context = ForecastWeatherAdjustmentIndex::new(&current, &rules);
    let yesterday = ForecastWeatherAdjustmentIndex::new(&previous, &rules);
    let live = crossing(60.0, 30.0);
    let full = crossing(60.0, 40.0);
    let late = ForecastLiveCrossing {
        departure_delta: Some(900.0),
        ..crossing(43.0, 13.0)
    };
    let cancelled = ForecastLiveCrossing {
        is_cancelled: Value(true),
        ..crossing(40.0, 20.0)
    };
    let suppressed = crossing(22.0, 0.0);
    let no_hour = crossing(40.0, 0.0);
    let null_drive_passed_crossing = ForecastLiveCrossing {
        drive_up_capacity: Null,
        ..crossing(0.0, 30.0)
    };
    let missing_drive_passed_crossing = ForecastLiveCrossing {
        drive_up_capacity: Missing,
        ..crossing(0.0, 30.0)
    };
    let null_drive_weather_crossing = ForecastLiveCrossing {
        drive_up_capacity: Null,
        ..crossing(0.0, 30.0)
    };
    let null_drive_historical_crossing = ForecastLiveCrossing {
        drive_up_capacity: Null,
        ..crossing(0.0, 30.0)
    };
    let history = historical(52.0, 18.0, 0.84, High);
    let late_history = historical(60.0, 12.0, 0.55, Likely);
    let cancelled_history = historical(52.0, 18.0, 0.91, High);
    let suppressed_history = historical(60.0, 20.0, 0.08, Low);
    let low_tide = tide(-0.8);
    let average_tide = tide(0.0);

    let mut observed_live = base();
    observed_live.held.slot.crossing = Some(&live);
    observed_live.held.slot.weather = Some(&weather);
    observed_live.held.weather_context = Some(&context);
    let mut placeholder = base();
    placeholder.held.slot.crossing = Some(&full);
    placeholder.held.capacity_reporting_started_at_seconds = None;
    placeholder.report_selection = UninformativeAccepted;
    let mut candidate = base();
    candidate.historical = Some(&history);
    candidate.reconcile = true;
    candidate.rollover_demand = 4.5;
    let mut disruption = base();
    disruption.held.slot.crossing = Some(&late);
    disruption.held.slot.tide = Some(&low_tide);
    disruption.held.slot.weather = Some(&weather);
    disruption.historical = Some(&late_history);
    disruption.reconcile = true;
    disruption.rollover_demand = 4.5;
    disruption.held.weather_context = Some(&context);
    let mut passed = base();
    passed.held.slot.crossing = Some(&cancelled);
    passed.held.slot.has_passed = true;
    passed.held.slot.tide = Some(&average_tide);
    passed.held.slot.weather = Some(&weather);
    passed.historical = Some(&cancelled_history);
    passed.reconcile = true;
    passed.rollover_demand = 5.0;
    passed.held.weather_context = Some(&context);
    let mut withheld = base();
    withheld.held.slot.crossing = Some(&suppressed);
    withheld.held.slot.weather = Some(&weather);
    withheld.historical = Some(&suppressed_history);
    withheld.report_selection = UninformativeSuppressed;
    withheld.rollover_demand = 1.0;
    withheld.held.weather_context = Some(&context);
    let mut missing_hour = base();
    missing_hour.held.slot.crossing = Some(&no_hour);
    missing_hour.held.weather_context = Some(&yesterday);
    let mut null_drive_passed = base();
    null_drive_passed.held.slot.crossing = Some(&null_drive_passed_crossing);
    null_drive_passed.held.slot.has_passed = true;
    let mut missing_drive_passed = base();
    missing_drive_passed.held.slot.crossing = Some(&missing_drive_passed_crossing);
    missing_drive_passed.held.slot.has_passed = true;
    let mut null_drive_weather = base();
    null_drive_weather.held.slot.crossing = Some(&null_drive_weather_crossing);
    null_drive_weather.held.slot.weather = Some(&weather);
    null_drive_weather.held.weather_context = Some(&context);
    let mut null_drive_historical = base();
    null_drive_historical.held.slot.crossing = Some(&null_drive_historical_crossing);
    null_drive_historical.held.slot.has_passed = true;
    null_drive_historical.historical = Some(&history);

    println!("held slot pipeline corpus begin");
    // preserve case order for comparison against the actual TypeScript
    for (name, input) in [
        ("empty", base()),
        ("live", observed_live),
        ("full-placeholder", placeholder),
        ("historical-candidate", candidate),
        ("blended-disruption", disruption),
        ("cancelled-passed", passed),
        ("suppressed-historical", withheld),
        ("empty-weather-hour", missing_hour),
        ("null-drive-passed", null_drive_passed),
        ("missing-drive-passed", missing_drive_passed),
        ("null-drive-weather", null_drive_weather),
        ("null-drive-historical", null_drive_historical),
    ] {
        emit(
            name,
            build_held_forecast_slot(input).expect("exact factor text"),
        );
    }
    println!("held slot pipeline corpus end");
}
