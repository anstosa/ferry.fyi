use std::{format, string::String, vec, vec::Vec};

use super::*;
use crate::jobs::{
    forecast_historical_candidates::ForecastLocalCalendarProjection,
    forecast_schedule_read_prepare::ForecastScheduleCalendarProjection,
};

const TRANSITION_SOURCE: &str = include_str!("../ssr/refresh_window_transitions.rs");

/// Return fixed leap, DST, millisecond and reviewed-horizon inputs.
fn fixed_projection_cases() -> Vec<f64> {
    vec![
        946_684_800.0,
        946_684_800.000_9,
        1_709_238_896.7891235,
        1_772_963_999.999_9,
        1_772_964_000.0,
        1_793_521_800.0,
        1_793_525_400.0,
        2_145_916_799.999,
    ]
}

/// Parse the pinned generated transition seconds without duplicating timezone data.
fn reviewed_transition_seconds() -> Vec<f64> {
    let mut transitions = Vec::new();
    // retain only generated tuple rows in their reviewed order
    for line in TRANSITION_SOURCE.lines() {
        let trimmed = line.trim();
        // skip declarations and comments outside the tuple table
        if !trimmed.starts_with('(') {
            continue;
        }
        let Some((seconds, _)) = trimmed[1..].split_once(',') else {
            continue;
        };
        transitions.push(
            seconds
                .parse::<f64>()
                .expect("generated transition seconds are numeric"),
        );
    }
    transitions
}

/// Add both adjacent integer-millisecond domains around every reviewed transition.
fn pacific_projection_cases() -> Vec<f64> {
    let mut cases = fixed_projection_cases();
    // preserve the same transition-adjacent ordering as the held Luxon fixture
    for transition in reviewed_transition_seconds() {
        cases.extend([transition - 0.001, transition, transition + 0.001]);
    }
    cases
}

/// Return exact calendar-shift inputs shared with the held source fixture.
fn shift_cases() -> Vec<(f64, i8)> {
    vec![
        (1_709_238_896.7891235, 1),
        (1_709_238_896.7891235, -1),
        (1_772_879_400.1234567, 1),
        (1_793_435_400.999_9, 1),
        (1_793_611_800.999_9, -1),
    ]
}

/// return exact recency inputs spanning fractions, ordering, DST and evidence edges.
fn week_difference_cases() -> Vec<(f64, f64)> {
    let mut cases = vec![
        (1_709_238_896.7891235, 1_709_238_896.7891235),
        (1_709_238_896.0, 1_709_238_896.0),
        (1_709_282_096.5, 1_709_238_896.25),
        (1_710_534_096.321, 1_709_238_896.7891235),
        (1_709_238_896.125, 1_710_534_096.875),
        (1_773_480_600.987, 1_772_879_400.123),
        (1_794_043_800.987, 1_793_435_400.123),
        (946_771_200.123, 946_684_800.999),
        (2_145_225_600.321, 2_144_620_800.123),
        (1_709_832_400.125, 1_709_238_896.875),
    ];
    // cross every reviewed spring and autumn transition by more than one week
    for transition in reviewed_transition_seconds() {
        cases.push((
            transition + 8.0 * 86_400.0 + 0.987,
            transition - 86_400.0 + 0.123,
        ));
    }
    cases
}

/// Spell one Rust number by the exact binary64 payload used by Node.
fn bits(value: f64) -> String {
    format!("{:016x}", value.to_bits())
}

/// Map one explicit selector to the held Luxon zone name.
fn zone_name(zone: ForecastServerLocalZone) -> &'static str {
    match zone {
        ForecastServerLocalZone::Utc => "UTC",
        ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif => "America/Los_Angeles",
    }
}

/// emit one exact slot, local-calendar and weight observation.
fn projection_line(zone: ForecastServerLocalZone, seconds: f64) -> String {
    let mut authority = ForecastLocalCalendarAuthority::new(zone);
    let calendar = authority
        .project_local_millis(seconds * MILLIS_PER_SECOND as f64)
        .expect("closed projection has evidence")
        .expect("closed projection is valid");
    let clock = authority
        .project_held_slot_clock(seconds)
        .expect("closed clock has evidence")
        .expect("closed clock is valid");
    let weight = authority
        .observe_weight_local_time(seconds)
        .expect("closed weight has evidence")
        .expect("closed weight is valid");
    let label = authority
        .format_cancelled_label(clock)
        .expect("closed label has evidence");
    format!(
        "P\t{}\t{}\t1\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        zone_name(zone),
        bits(seconds),
        calendar.date().year(),
        calendar.date().month(),
        calendar.date().day(),
        calendar.hour(),
        clock.local_minute as i64,
        weight.ordinal as i64,
        weight.utc_offset_minutes as i64,
        calendar.weekday(),
        bits(clock.time_milliseconds),
        bits(clock.hour_seconds),
        label,
    )
}

/// Emit exact historical-window and route-read calendar shifts.
fn shift_line(zone: ForecastServerLocalZone, seconds: f64, days: i8) -> String {
    let mut authority = ForecastLocalCalendarAuthority::new(zone);
    let utc_millis = authority
        .checked_source_millis(seconds * MILLIS_PER_SECOND as f64)
        .expect("closed shift has source evidence")
        .expect("closed shift source is valid");
    let shifted_millis = authority
        .shift_days_millis(utc_millis, i64::from(days))
        .expect("closed shift has target evidence")
        .expect("closed shift target is valid");
    let shifted = authority
        .shift_local_days(seconds * MILLIS_PER_SECOND as f64, days)
        .expect("closed field shift has evidence")
        .expect("closed field shift is valid");
    let start_time = authority
        .minus_local_years(seconds, 2)
        .expect("closed start has evidence");
    let demand_end = authority
        .plus_local_days(seconds, 1)
        .expect("closed end has evidence");
    format!(
        "S\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        zone_name(zone),
        bits(seconds),
        days,
        bits(shifted_millis as f64 / MILLIS_PER_SECOND as f64),
        shifted.date().year(),
        shifted.date().month(),
        shifted.date().day(),
        shifted.hour(),
        bits(start_time),
        bits(demand_end),
    )
}

/// emit the exact raw week difference used before the recency clamp.
fn week_difference_line(
    zone: ForecastServerLocalZone,
    target_seconds: f64,
    crossing_seconds: f64,
) -> String {
    let authority = ForecastLocalCalendarAuthority::new(zone);
    let weeks = authority
        .observe_weight_weeks(target_seconds, crossing_seconds)
        .expect("closed week difference has evidence");
    format!(
        "W\t{}\t{}\t{}\t{}",
        zone_name(zone),
        bits(target_seconds),
        bits(crossing_seconds),
        bits(weeks),
    )
}

#[test]
fn explicit_zone_selectors_retain_separate_bindings() {
    let utc = ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::Utc);
    let pacific =
        ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif);
    assert_eq!(utc.zone(), ForecastServerLocalZone::Utc);
    assert_eq!(utc.identity(), ForecastServerLocalZone::Utc);
    assert_eq!(utc.binding(), ForecastServerLocalZone::Utc);
    assert_eq!(
        pacific.zone(),
        ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif
    );
    assert_ne!(utc.identity(), pacific.identity());
}

#[test]
fn invalid_luxon_values_and_reviewed_gaps_fail_closed() {
    let mut utc = ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::Utc);
    // invalid Luxon inputs remain invalid instead of inventing local fields
    for invalid in [f64::NAN, f64::INFINITY, LUXON_MAX_MILLIS + 1.0] {
        assert_eq!(utc.project_local_millis(invalid), Ok(None));
    }
    assert!(utc.minus_local_years(f64::NAN, 2).unwrap().is_nan());
    assert!(utc.plus_local_days(f64::INFINITY, 1).unwrap().is_nan());
    assert!(
        utc.observe_weight_weeks(f64::NAN, 1_709_238_896.0)
            .unwrap()
            .is_nan()
    );

    let mut pacific =
        ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif);
    assert!(
        pacific
            .project_local_millis(REVIEWED_START_MILLIS as f64)
            .unwrap()
            .is_some()
    );
    assert!(
        pacific
            .project_local_millis(REVIEWED_END_MILLIS as f64 - 0.001)
            .unwrap()
            .is_some()
    );
    assert_eq!(
        pacific.project_local_millis(REVIEWED_START_MILLIS as f64 - 0.25),
        Err(ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence)
    );
    assert_eq!(
        pacific.project_local_millis(REVIEWED_END_MILLIS as f64),
        Err(ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence)
    );
    assert_eq!(
        pacific.minus_local_years(REVIEWED_START_MILLIS as f64 / 1_000.0, 2),
        Err(ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence)
    );
    assert_eq!(
        pacific.plus_local_days((REVIEWED_END_MILLIS - 1) as f64 / 1_000.0, 1),
        Err(ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence)
    );
    assert_eq!(
        pacific.observe_weight_weeks(
            REVIEWED_END_MILLIS as f64 / 1_000.0,
            (REVIEWED_END_MILLIS - MILLIS_PER_DAY) as f64 / 1_000.0,
        ),
        Err(ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence)
    );
    let final_fractional_second = REVIEWED_END_MILLIS as f64 / 1_000.0 - 0.0005;
    assert_eq!(
        pacific.observe_weight_weeks(final_fractional_second, final_fractional_second),
        Err(ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence)
    );
}

#[test]
fn local_day_and_year_shifts_match_gap_overlap_and_leap_rules() {
    let mut pacific =
        ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif);
    assert_eq!(
        pacific.plus_local_days(1_772_879_400.1234567, 1),
        Ok(1_772_965_800.123)
    );
    assert_eq!(
        pacific.plus_local_days(1_793_435_400.999_9, 1),
        Ok(1_793_521_800.999)
    );
    assert_eq!(
        pacific.minus_local_years(1_709_238_896.7891235, 2),
        Ok(1_646_080_496.789)
    );

    let first_overlap = pacific
        .project_held_slot_clock(1_793_521_800.0)
        .unwrap()
        .unwrap();
    let second_overlap = pacific
        .project_held_slot_clock(1_793_525_400.0)
        .unwrap()
        .unwrap();
    assert_eq!(first_overlap.hour_seconds, 1_793_520_000.0);
    assert_eq!(second_overlap.hour_seconds, 1_793_523_600.0);
}

#[test]
fn local_observations_and_labels_share_one_authority() {
    let authority =
        ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif);
    let clock = authority
        .project_held_slot_clock(1_709_238_896.7891235)
        .unwrap()
        .unwrap();
    let local = authority
        .observe_weight_local_time(1_709_238_896.7891235)
        .unwrap()
        .unwrap();
    assert_eq!(clock.local_hour, 12.0);
    assert_eq!(clock.local_minute, 34.0);
    assert_eq!(clock.hour_seconds, 1_709_236_800.0);
    assert_eq!(local.month, 2.0);
    assert_eq!(local.ordinal, 60.0);
    assert_eq!(local.utc_offset_minutes, -480.0);
    assert_eq!(authority.format_cancelled_label(clock).unwrap(), "12:34 PM");
    assert_eq!(format_forecast_local_clock(0.0, 5.0), "12:05 AM");
    assert_eq!(format_forecast_local_clock(12.0, 5.0), "12:05 PM");
    assert_eq!(
        format_forecast_local_clock(f64::NAN, f64::NAN),
        "Invalid DateTime"
    );
}

#[test]
fn weight_week_difference_preserves_fractional_and_signed_source_results() {
    let authority =
        ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif);
    let same_fractional = authority
        .observe_weight_weeks(1_709_238_896.7891235, 1_709_238_896.7891235)
        .unwrap();
    let forward = authority
        .observe_weight_weeks(1_710_534_096.321, 1_709_238_896.7891235)
        .unwrap();
    let backward = authority
        .observe_weight_weeks(1_709_238_896.7891235, 1_710_534_096.321)
        .unwrap();
    assert!(same_fractional > 0.0);
    assert_eq!(forward, -backward);
}

#[test]
fn closed_luxon_oracle_vectors() {
    // keep ordinary unit runs quiet while the checker requests the exact protocol
    if std::env::var_os("FORECAST_LOCAL_CALENDAR_EMIT_ORACLE").is_none() {
        return;
    }
    let mut lines = Vec::new();
    // each selector uses the actual slot, route and holiday-window expressions
    for zone in [
        ForecastServerLocalZone::Utc,
        ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif,
    ] {
        // choose the closed vector set authorized for this selector
        let projections = match zone {
            ForecastServerLocalZone::Utc => fixed_projection_cases(),
            ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif => pacific_projection_cases(),
        };
        // Pacific additionally proves every pinned transition-adjacent offset domain
        for seconds in projections {
            lines.push(projection_line(zone, seconds));
        }
        // preserve the held fixture's exact shift ordering
        for (seconds, days) in shift_cases() {
            lines.push(shift_line(zone, seconds, days));
        }
        // retain raw IEEE differences before the source recency clamp
        for (target, crossing) in week_difference_cases() {
            lines.push(week_difference_line(zone, target, crossing));
        }
    }
    println!("forecast local calendar oracle begin");
    println!("{}", lines.join("\n"));
    println!("forecast local calendar oracle end");
}
