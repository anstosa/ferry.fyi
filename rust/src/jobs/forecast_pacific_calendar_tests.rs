use super::*;

/// return the fixed source cases that exercise service-day and cohort arithmetic.
fn source_projection_cases() -> Vec<f64> {
    vec![
        REVIEWED_START_MILLIS as f64 / MILLIS_PER_SECOND as f64,
        REVIEWED_START_MILLIS as f64 / MILLIS_PER_SECOND as f64 + 0.000_9,
        1_704_103_200.0,
        1_705_316_399.999,
        1_705_316_400.0,
        1_709_238_896.789,
        1_721_037_599.999,
        1_721_037_600.0,
        1_774_776_600.123_456_7,
        2_145_916_799.999_999_8,
    ]
}

/// add every reviewed transition boundary and both adjacent offset domains.
fn projection_cases() -> Vec<f64> {
    let mut cases = source_projection_cases();
    let mut cursor = REVIEWED_START_MILLIS.div_euclid(MILLIS_PER_SECOND);
    // traverse the shared table through its public transition cursor
    loop {
        let (_, next_transition) = offset_with_next_transition(cursor);
        let Some(transition) = next_transition else {
            break;
        };
        // stop before any transition beyond the reviewed half-open range
        if transition * MILLIS_PER_SECOND >= REVIEWED_END_MILLIS {
            break;
        }
        let transition = transition as f64;
        cases.extend([
            transition - 1.001,
            transition - 0.001,
            transition,
            transition + 0.001,
            transition + 1.001,
        ]);
        cursor = transition as i64;
    }
    cases
}

/// return leap, gap, overlap and submillisecond cohort cases.
fn cohort_cases() -> [f64; 7] {
    [
        1_709_238_896.789,
        1_774_776_600.123,
        1_795_339_800.123,
        1_793_521_800.123,
        1_793_525_400.123,
        1_774_776_600.123_456_7,
        2_120_119_200.999_9,
    ]
}

/// spell one binary64 value without decimal formatting ambiguity.
fn bits(value: f64) -> String {
    format!("{:016x}", value.to_bits())
}

/// map the actual source hour thresholds to their literal daypart.
fn daypart(hour: u8) -> &'static str {
    // retain the first source threshold
    if hour < 5 {
        return "overnight";
    }
    // retain the second source threshold
    if hour < 11 {
        return "morning";
    }
    // retain the third source threshold
    if hour < 16 {
        return "midday";
    }
    "evening"
}

/// emit the closed protocol compared with the actual held TypeScript expressions.
fn oracle_protocol() -> String {
    let mut lines = Vec::new();
    // record every service projection in stable input order
    for seconds in projection_cases() {
        let projected = project_service_calendar(seconds)
            .expect("reviewed projection case succeeds")
            .expect("reviewed projection case is valid");
        lines.push(format!(
            "P\t{}\t{}\t{}\t{}\t{}\t{}",
            bits(seconds),
            daypart(projected.local_hour),
            projected.local_hour,
            projected.service_date,
            projected.service_weekday,
            projected.local_month,
        ));
    }
    let mut calendar = ForecastPacificCalendar::new();
    // record exact binary64 cohort outputs after Luxon's millisecond clipping
    for as_of in cohort_cases() {
        let observed = calendar
            .observe_cohort_calendar(as_of)
            .expect("reviewed cohort case succeeds");
        lines.push(format!(
            "C\t{}\t{}\t{}",
            bits(as_of),
            bits(observed.reference_start),
            bits(observed.recent_start),
        ));
    }
    lines.join("\n")
}

/// verify the true local month remains independent from the shifted service date.
#[test]
fn service_day_retains_true_local_month_and_moves_only_before_three() {
    let mut authority = ForecastPacificCalendar::new();
    assert!(
        authority
            .project_pacific_service_calendar(1_704_103_200.0)
            .expect("reviewed trait projection succeeds")
            .is_some()
    );
    let before_three = project_service_calendar(1_704_103_200.0)
        .expect("reviewed instant succeeds")
        .expect("finite instant projects");
    assert_eq!(before_three.local_hour, 2);
    assert_eq!(before_three.local_month, 1);
    assert_eq!(before_three.service_date, "2023-12-31");
    assert_eq!(before_three.service_weekday, 7);

    let at_three = project_service_calendar(1_705_316_400.0)
        .expect("reviewed instant succeeds")
        .expect("finite instant projects");
    assert_eq!(at_three.local_hour, 3);
    assert_eq!(at_three.service_date, "2024-01-15");
    assert_eq!(at_three.service_weekday, 1);
}

/// verify calendar arithmetic at leap, gap and overlap boundaries.
#[test]
fn cohort_calendar_clamps_leap_day_and_matches_gap_overlap_choice() {
    let mut calendar = ForecastPacificCalendar::new();
    let leap = calendar
        .observe_cohort_calendar(1_709_238_896.789)
        .expect("leap case succeeds");
    assert_eq!(
        leap.reference_start.to_bits(),
        1_646_080_496.789_f64.to_bits()
    );
    assert_eq!(leap.recent_start.to_bits(), 1_707_424_496.789_f64.to_bits());

    let gap = calendar
        .observe_cohort_calendar(1_774_776_600.123)
        .expect("gap case succeeds");
    assert_eq!(gap.recent_start.to_bits(), 1_772_965_800.123_f64.to_bits());

    let overlap = calendar
        .observe_cohort_calendar(1_795_339_800.123)
        .expect("overlap case succeeds");
    assert_eq!(
        overlap.recent_start.to_bits(),
        1_793_525_400.123_f64.to_bits()
    );
}

/// verify invalid Luxon inputs do not acquire a fabricated calendar.
#[test]
fn nonfinite_source_cases_remain_invalid_without_range_fallback() {
    let mut calendar = ForecastPacificCalendar::new();
    // preserve every Luxon nonfinite invalid DateTime spelling
    for seconds in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(calendar.project_pacific_service_calendar(seconds), Ok(None));
        let observed = calendar
            .observe_cohort_calendar(seconds)
            .expect("invalid Luxon calendar arithmetic returns NaN");
        assert!(observed.reference_start.is_nan());
        assert!(observed.recent_start.is_nan());
    }
}

/// verify finite input and derived bounds stay inside reviewed evidence.
#[test]
fn finite_instants_fail_closed_outside_shared_reviewed_range() {
    let mut calendar = ForecastPacificCalendar::new();
    assert_eq!(
        calendar.project_pacific_service_calendar(
            REVIEWED_START_MILLIS as f64 / MILLIS_PER_SECOND as f64 - 0.001,
        ),
        Err(ForecastPacificCalendarError::OutsideReviewedPacificRange)
    );
    assert_eq!(
        calendar.project_pacific_service_calendar(
            REVIEWED_END_MILLIS as f64 / MILLIS_PER_SECOND as f64,
        ),
        Err(ForecastPacificCalendarError::OutsideReviewedPacificRange)
    );
    assert_eq!(
        calendar.observe_cohort_calendar(REVIEWED_START_MILLIS as f64 / MILLIS_PER_SECOND as f64,),
        Err(ForecastPacificCalendarError::OutsideReviewedPacificRange)
    );
}

/// verify the complete differential fixture remains nonempty and optionally emits.
#[test]
fn closed_luxon_oracle_vectors() {
    let protocol = oracle_protocol();
    assert_eq!(
        protocol.lines().count(),
        projection_cases().len() + cohort_cases().len()
    );
    // emit only for the isolated differential checker
    if std::env::var_os("FORECAST_PACIFIC_CALENDAR_EMIT_ORACLE").is_some() {
        println!("forecast pacific calendar oracle begin");
        println!("{protocol}");
        println!("forecast pacific calendar oracle end");
    }
}
