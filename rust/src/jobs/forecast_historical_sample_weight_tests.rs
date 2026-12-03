use super::*;

use std::cell::Cell;

/// Build one neutral held input with no terminal geometry.
fn base_input() -> ForecastHistoricalSampleWeightInput {
    ForecastHistoricalSampleWeightInput {
        crossing: ForecastHistoricalSampleWeightCrossing {
            demand: ForecastWeightDemandProfile {
                sports_event_pressure: 0.0,
                total_pressure: 0.0,
            },
            holiday: ForecastWeightHolidayFlags {
                is_date: false,
                is_window: false,
            },
            local: ForecastWeightLocalTime {
                hour: 8.0,
                minute: 0.0,
                month: 7.0,
                ordinal: 185.0,
                utc_offset_minutes: -420.0,
            },
            target_minus_crossing_weeks: 2.0,
        },
        target: ForecastHistoricalSampleWeightTarget {
            demand: ForecastWeightDemandProfile {
                sports_event_pressure: 0.0,
                total_pressure: 0.0,
            },
            holiday: ForecastWeightHolidayFlags {
                is_date: false,
                is_window: false,
            },
            local: ForecastWeightLocalTime {
                hour: 8.0,
                minute: 30.0,
                month: 7.0,
                ordinal: 185.0,
                utc_offset_minutes: -420.0,
            },
            terminal: None,
        },
    }
}

#[test]
fn source_multiplication_order_preserves_every_boost() {
    let mut input = base_input();
    input.target.demand = ForecastWeightDemandProfile {
        sports_event_pressure: 0.1,
        total_pressure: 0.2,
    };
    input.crossing.demand = ForecastWeightDemandProfile {
        sports_event_pressure: 0.2,
        total_pressure: 0.18,
    };
    let weight = calculate_forecast_historical_sample_weight(&input);

    assert_eq!(weight.to_bits(), 0x4002_b604_1893_74bd);
}

#[test]
fn demand_thresholds_and_sports_multipliers_match_source_order() {
    let matching = demand_calendar_weight(
        ForecastWeightDemandProfile {
            sports_event_pressure: 0.1,
            total_pressure: 0.05,
        },
        ForecastWeightDemandProfile {
            sports_event_pressure: 0.1,
            total_pressure: 0.0,
        },
    );
    let strict_penalty = demand_calendar_weight(
        ForecastWeightDemandProfile {
            sports_event_pressure: 0.0,
            total_pressure: 0.12,
        },
        ForecastWeightDemandProfile {
            sports_event_pressure: 0.0,
            total_pressure: 0.0,
        },
    );
    let missing_sports = demand_calendar_weight(
        ForecastWeightDemandProfile {
            sports_event_pressure: 0.1,
            total_pressure: 0.2,
        },
        ForecastWeightDemandProfile {
            sports_event_pressure: 0.0,
            total_pressure: 0.0,
        },
    );

    assert_eq!(matching, 1.35 * 1.4);
    assert_eq!(strict_penalty, 1.0);
    assert_eq!(missing_sports, 0.75 * 0.8);
}

#[test]
fn holiday_date_and_window_precedence_matches_source() {
    let none = ForecastWeightHolidayFlags {
        is_date: false,
        is_window: false,
    };
    let window = ForecastWeightHolidayFlags {
        is_date: false,
        is_window: true,
    };
    let date = ForecastWeightHolidayFlags {
        is_date: true,
        is_window: true,
    };

    assert_eq!(holiday_weight(date, date), 8.0);
    assert_eq!(holiday_weight(date, window), 4.0);
    assert_eq!(holiday_weight(window, none), 0.25);
    assert_eq!(holiday_weight(none, window), 0.5);
    assert_eq!(holiday_weight(none, none), 1.1);
}

#[test]
fn daylight_fallback_and_polar_guards_match_source_boundaries() {
    let mut time = base_input().target.local;
    time.hour = 7.0;
    assert!(is_daylight(time, None));
    time.hour = 19.0;
    assert!(!is_daylight(time, None));

    let polar = ForecastWeightTerminalLocation {
        latitude: 90.0,
        longitude: 0.0,
    };
    time.hour = 12.0;
    time.ordinal = 172.0;
    time.utc_offset_minutes = 0.0;
    assert!(is_daylight(time, Some(polar)));
    time.ordinal = 355.0;
    assert!(!is_daylight(time, Some(polar)));
}

#[test]
fn same_value_zero_cache_skips_held_work_for_zero_and_nan_hits() {
    let base = base_input();
    let mut cache = ForecastHistoricalSampleWeightCache::new(base.target);
    let builds = Cell::new(0);
    let zero = cache.get_sample_weight(0.0, || {
        builds.set(builds.get() + 1);
        base.crossing
    });
    let negative_zero =
        cache.get_sample_weight(-0.0, || panic!("negative zero must hit positive zero"));
    let mut nan_input = base_input();
    nan_input.crossing.target_minus_crossing_weeks = f64::NAN;
    let nan = cache.get_sample_weight(f64::from_bits(0x7ff8_0000_0000_0001), || {
        builds.set(builds.get() + 1);
        nan_input.crossing
    });
    let second_nan = cache.get_sample_weight(f64::from_bits(0xfff8_0000_0000_0042), || {
        panic!("every NaN payload must hit the first NaN key")
    });

    assert_eq!(zero.to_bits(), negative_zero.to_bits());
    assert!(nan.is_nan());
    assert!(second_nan.is_nan());
    assert_eq!(builds.get(), 2);
    assert_eq!(cache.len(), 2);
    assert!(!cache.is_empty());
}

#[test]
fn old_samples_floor_at_point_one_while_nan_remains_nan() {
    let mut old = base_input();
    old.crossing.target_minus_crossing_weeks = 1_000.0;
    old.target.holiday.is_window = true;
    old.crossing.local.hour = 20.0;
    old.crossing.local.month = 2.0;
    old.crossing.demand.total_pressure = 0.2;
    let weight = calculate_forecast_historical_sample_weight(&old);

    let mut unknown = old;
    unknown.crossing.target_minus_crossing_weeks = f64::NAN;
    let unknown_weight = calculate_forecast_historical_sample_weight(&unknown);

    assert_eq!(weight, 0.1);
    assert!(unknown_weight.is_nan());
}

#[test]
fn caller_supplied_calendar_weeks_and_wrapped_months_are_not_elapsed_guesses() {
    let mut input = base_input();
    input.crossing.target_minus_crossing_weeks = 3.0;
    input.target.local.month = 1.0;
    input.crossing.local.month = 12.0;
    input.crossing.local.hour = 20.0;
    let weight = calculate_forecast_historical_sample_weight(&input);

    assert_eq!(weight.to_bits(), ((1.0_f64 / 3.0) * 1.1 * 1.25).to_bits());
}
