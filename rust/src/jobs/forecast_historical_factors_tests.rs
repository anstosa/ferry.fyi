use super::*;
use crate::jobs::forecast_peak_calibration::{ForecastCapacityPair, ForecastPeakCalibration};

const ORACLE_BEGIN: &str = "forecast historical factors oracle begin";
const ORACLE_END: &str = "forecast historical factors oracle end";

/// Admit one exact fixture count.
const fn count(value: u64) -> ForecastHistoricalCount {
    ForecastHistoricalCount::new(value).expect("fixture count is exactly representable")
}

/// Admit one exact fixture epoch second.
const fn time(value: i64) -> ForecastHistoricalDepartureTime {
    ForecastHistoricalDepartureTime::new(value).expect("fixture time is exactly representable")
}

/// Construct one neutral held factor profile.
const fn neutral_profile() -> ForecastHistoricalFactorProfile<'static> {
    ForecastHistoricalFactorProfile {
        days_until_holiday: None,
        holiday_name: None,
        is_holiday_date: false,
        is_holiday_window: false,
        school_break_name: None,
        school_break_pressure: 0.0,
        sports_event_pressure: 0.0,
        sports_team_name: None,
        summer_weekend_pressure: 0.0,
    }
}

/// Construct one numeric estimate whose final calibration drives explanations.
const fn numeric(
    sample_size: usize,
    route_class: ForecastRouteClass,
    full_risk: ForecastFullRisk,
    should_use_peak_capacity: bool,
) -> ForecastHistoricalNumericEstimate {
    ForecastHistoricalNumericEstimate {
        calibration: ForecastPeakCalibration {
            demand_pressure: 0.0,
            full_probability: 0.0,
            full_risk,
            route_class,
            should_use_peak_capacity,
            weighted_full_share: 0.0,
            weighted_fullish_share: 0.0,
            weighted_quantile: 0.5,
        },
        capacity: ForecastCapacityPair {
            drive_up_capacity: 80.0,
            reservable_capacity: Some(20.0),
        },
        full_probability: 0.0,
        full_risk,
        route_class,
        sample_size,
        weight: 1.0,
    }
}

/// Encode one ordered factor vector for cross-runtime comparison.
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

/// Encode one exact record summary.
fn summary_token(summary: ForecastHistoricalRecordSummary) -> String {
    format!(
        "years={};total={}",
        summary.history_years.value(),
        summary.total_sailings.value()
    )
}

/// Preserve raw and range summary empty, floor and ceiling-year behavior.
#[test]
fn record_summaries_match_source_range_edges() {
    assert_eq!(
        get_historical_record_summary(&[]).unwrap(),
        zero_record_summary()
    );
    assert_eq!(
        get_historical_record_summary(&[time(10)]).unwrap(),
        ForecastHistoricalRecordSummary {
            history_years: count(1),
            total_sailings: count(1),
        }
    );
    assert_eq!(
        get_historical_record_summary(&[time(HISTORY_YEAR_SECONDS), time(0)])
            .unwrap()
            .history_years,
        count(1)
    );
    assert_eq!(
        get_historical_record_summary(&[time(0), time(HISTORY_YEAR_SECONDS + 1)])
            .unwrap()
            .history_years,
        count(2)
    );
    assert_eq!(
        get_historical_record_summary_from_range(None, Some(time(10)), count(7)),
        ForecastHistoricalRecordSummary {
            history_years: count(0),
            total_sailings: count(7),
        }
    );
    assert_eq!(
        get_historical_record_summary_from_range(Some(time(0)), Some(time(10)), count(0)),
        zero_record_summary()
    );
    assert_eq!(
        get_historical_record_summary_from_range(Some(time(10)), Some(time(0)), count(2))
            .history_years,
        count(1)
    );
}

/// Preserve en-US grouping and singular grammar over admitted actual counts.
#[test]
fn historical_pattern_uses_exact_grouping_and_grammar() {
    let grouped = get_historical_pattern_detail(
        ForecastHistoricalRecordSummary {
            history_years: count(2),
            total_sailings: count(MAX_SAFE_INTEGER),
        },
        count(1_234),
    );
    assert_eq!(
        grouped,
        "1,234 comparable past sailings are weighted by date, time, route, and vessel capacity. 9,007,199,254,740,991 total sailings over 2 years recorded for this route."
    );
    let singular = get_historical_pattern_detail(
        ForecastHistoricalRecordSummary {
            history_years: count(1),
            total_sailings: count(1),
        },
        count(1),
    );
    assert!(singular.starts_with("1 comparable past sailing "));
    assert!(singular.ends_with("1 total sailing over 1 year recorded for this route."));
}

/// Emit every factor in exact source order with nullish and empty-name behavior.
#[test]
fn complete_factor_order_uses_final_calibration() {
    let profile = ForecastHistoricalFactorProfile {
        days_until_holiday: Some(1.0),
        holiday_name: Some(""),
        is_holiday_date: true,
        is_holiday_window: true,
        school_break_name: Some(""),
        school_break_pressure: 0.1,
        sports_event_pressure: 0.2,
        sports_team_name: None,
        summer_weekend_pressure: 0.3,
    };
    let factors = get_historical_forecast_factors(
        numeric(
            1,
            ForecastRouteClass::Reservation,
            ForecastFullRisk::High,
            true,
        ),
        profile,
        None,
        ForecastHistoricalRecordSummary {
            history_years: count(1),
            total_sailings: count(1),
        },
    )
    .unwrap();
    let labels = factors
        .iter()
        .map(|factor| factor.label.as_str())
        .collect::<Vec<_>>();

    assert_eq!(
        labels,
        [
            "Historical pattern",
            "Washington school break",
            "Summer weekend",
            "Major Seattle home game",
            "Washington holiday",
            "Reservation-heavy route",
            "Full-boat spikes on this route",
            "Busier than average pattern",
        ]
    );
    assert_eq!(factors[1].detail, "");
    assert_eq!(factors[3].detail, "Seattle team");
    assert_eq!(factors[4].detail, "");
}

/// Preserve holiday priority, explicit empty names and fallback-only null names.
#[test]
fn holiday_and_profile_name_branches_are_exact() {
    let mut profile = neutral_profile();
    profile.school_break_pressure = 1.0;
    profile.sports_event_pressure = 1.0;
    profile.sports_team_name = Some("");
    profile.days_until_holiday = Some(1.0);
    profile.is_holiday_window = true;
    let factors = get_historical_forecast_factors(
        numeric(
            2,
            ForecastRouteClass::Standard,
            ForecastFullRisk::Low,
            false,
        ),
        profile,
        None,
        ForecastHistoricalRecordSummary {
            history_years: count(0),
            total_sailings: count(0),
        },
    )
    .unwrap();

    assert_eq!(factors[1].detail, "school break");
    assert_eq!(factors[2].detail, "");
    assert_eq!(factors[3].label, "Day before Washington holiday");
    assert_eq!(factors[3].detail, "holiday");
}

/// Preserve route alternatives and the inclusive learned-bias threshold.
#[test]
fn route_and_learned_bias_thresholds_are_exact() {
    let summary = ForecastHistoricalRecordSummary {
        history_years: count(1),
        total_sailings: count(2),
    };
    let below = get_historical_forecast_factors(
        numeric(
            2,
            ForecastRouteClass::HighVariance,
            ForecastFullRisk::Low,
            false,
        ),
        neutral_profile(),
        Some(1.05_f64.next_down()),
        summary,
    )
    .unwrap();
    assert_eq!(below.len(), 2);
    assert_eq!(below[1].label, "Less predictable terminal");

    let exact = get_historical_forecast_factors(
        numeric(
            2,
            ForecastRouteClass::Standard,
            ForecastFullRisk::Low,
            false,
        ),
        neutral_profile(),
        Some(1.05),
        summary,
    )
    .unwrap();
    assert_eq!(exact.len(), 2);
    assert_eq!(exact[1].label, "Full-boat spikes on this route");
}

/// Reject runtime number shapes outside admitted exact integer authorities.
#[test]
fn numeric_domains_exclude_unrepresentable_counts_and_times() {
    assert_eq!(
        ForecastHistoricalCount::new(MAX_SAFE_INTEGER),
        Some(count(MAX_SAFE_INTEGER))
    );
    assert_eq!(ForecastHistoricalCount::new(MAX_SAFE_INTEGER + 1), None);
    assert_eq!(
        ForecastHistoricalDepartureTime::new(MAX_SAFE_INTEGER as i64),
        Some(time(MAX_SAFE_INTEGER as i64))
    );
    assert_eq!(
        ForecastHistoricalDepartureTime::new(MAX_SAFE_INTEGER as i64 + 1),
        None
    );
    assert_eq!(ForecastHistoricalDepartureTime::new(i64::MIN), None);
}

/// Emit actual-source summaries, grouping and factor vectors for the checker.
#[test]
fn closed_oracle_vectors() {
    let raw = get_historical_record_summary(&[time(HISTORY_YEAR_SECONDS + 1), time(100), time(0)])
        .unwrap();
    let missing = get_historical_record_summary_from_range(None, Some(time(10)), count(7));
    let grouped_summary = ForecastHistoricalRecordSummary {
        history_years: count(2),
        total_sailings: count(MAX_SAFE_INTEGER),
    };
    let grouped = get_historical_pattern_detail(grouped_summary, count(1_234));
    let profile = ForecastHistoricalFactorProfile {
        days_until_holiday: Some(1.0),
        holiday_name: Some(""),
        is_holiday_date: true,
        is_holiday_window: true,
        school_break_name: Some(""),
        school_break_pressure: 0.1,
        sports_event_pressure: 0.2,
        sports_team_name: None,
        summer_weekend_pressure: 0.3,
    };
    let complete = get_historical_forecast_factors(
        numeric(
            1,
            ForecastRouteClass::Reservation,
            ForecastFullRisk::High,
            true,
        ),
        profile,
        None,
        ForecastHistoricalRecordSummary {
            history_years: count(1),
            total_sailings: count(1),
        },
    )
    .unwrap();
    let bias = get_historical_forecast_factors(
        numeric(
            2,
            ForecastRouteClass::Standard,
            ForecastFullRisk::Low,
            false,
        ),
        neutral_profile(),
        Some(1.05),
        ForecastHistoricalRecordSummary {
            history_years: count(1),
            total_sailings: count(2),
        },
    )
    .unwrap();
    let lines = [
        format!("summary/raw={}", summary_token(raw)),
        format!("summary/missing={}", summary_token(missing)),
        format!("pattern/grouped={grouped}"),
        format!("factors/complete={}", factor_token(&complete)),
        format!("factors/bias={}", factor_token(&bias)),
    ];

    assert_eq!(lines.len(), 5);
    // checker-only output keeps ordinary tests quiet
    if std::env::var_os("FORECAST_HISTORICAL_FACTORS_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}");
        // preserve exact result order across summary and factor branches
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}
