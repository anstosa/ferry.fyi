//! verify reviewed Pacific CLI dates against installed Luxon fixture observations

use super::*;
use crate::jobs::forecast_backtest_cli::{BacktestCliPlan, plan_backtest_cli};

const BACKTEST_SOURCE: &str = include_str!("../../../server/scripts/backtestForecasts.ts");
const NOW_MILLIS: f64 = 1_781_524_800_000.0;

/// convert literals into owned CLI values
fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

/// prove year construction and ISO day starts match installed Luxon milliseconds
#[test]
fn parses_reviewed_pacific_days_like_luxon() {
    let mut calendar = ReviewedBacktestCliCalendar::new(NOW_MILLIS);
    let year_start = calendar.year_start(2025.0).expect("reviewed year");
    assert_eq!(year_start.utc_millis(), 1_735_718_400_000);
    assert_eq!(year_start.pacific_offset_millis(), -28_800_000);

    for (input, expected_millis, expected_offset) in [
        ("2026-03-08T02:30", 1_772_956_800_000, -28_800_000),
        ("2026-11-01T01:30", 1_793_516_400_000, -25_200_000),
        ("2026-06-10T23:45:30.500Z", 1_781_074_800_000, -25_200_000),
        ("05:30", 1_781_506_800_000, -25_200_000),
    ] {
        let instant = calendar.parse_iso_day_start(input).expect("reviewed ISO");
        assert_eq!(instant.utc_millis(), expected_millis, "{input}");
        assert_eq!(instant.pacific_offset_millis(), expected_offset, "{input}");
    }
}

/// prove local day and year shifts preserve Luxon's DST and leap-day behavior
#[test]
fn shifts_reviewed_calendar_dates_like_luxon() {
    let mut calendar = ReviewedBacktestCliCalendar::new(NOW_MILLIS);
    let spring = calendar
        .parse_iso_day_start("2026-03-08")
        .expect("spring day");
    let spring_next = calendar
        .shift_local_days(&spring, 1)
        .expect("spring next day");
    assert_eq!(spring.utc_millis(), 1_772_956_800_000);
    assert_eq!(spring_next.utc_millis(), 1_773_039_600_000);
    assert_eq!(spring_next.utc_millis() - spring.utc_millis(), 82_800_000);

    let fall = calendar
        .parse_iso_day_start("2026-11-01")
        .expect("fall day");
    let fall_next = calendar.shift_local_days(&fall, 1).expect("fall next day");
    assert_eq!(fall_next.utc_millis() - fall.utc_millis(), 90_000_000);

    let leap = calendar
        .parse_iso_day_start("2024-02-29")
        .expect("leap day");
    let next_year = calendar.shift_local_years(&leap, 1).expect("clamped year");
    assert_eq!(next_year.utc_millis(), 1_740_729_600_000);
    assert_eq!(format_iso_date(next_year.local_date()), "2025-02-28");
}

/// prove parsed options expose the exact report date range after exclusive-to decrement
#[test]
fn completion_range_formats_explicit_inclusive_dates() {
    let mut calendar = ReviewedBacktestCliCalendar::new(NOW_MILLIS);
    let BacktestCliPlan::Run(options) = plan_backtest_cli(
        &args(&["--from", "2026-03-08", "--to", "2026-03-10"]),
        &mut calendar,
    )
    .expect("reviewed options") else {
        panic!("date options run")
    };
    let range = calendar
        .completion_date_range(&options)
        .expect("completion range");

    assert_eq!(
        range,
        BacktestCliPacificDateRange {
            from_iso_date: "2026-03-08".into(),
            to_inclusive_iso_date: "2026-03-10".into(),
            year: 2026,
        }
    );
    assert_eq!(options.to.utc_millis(), 1_773_212_400_000);
}

/// prove unsupported zones and dates never consult ambient timezone state
#[test]
fn unsupported_inputs_fail_closed() {
    let mut calendar = ReviewedBacktestCliCalendar::new(NOW_MILLIS);
    assert_eq!(
        calendar.parse_iso_day_start("2026-06-10T12:00[America/New_York]"),
        Err(BacktestCliDateParseError::Calendar(
            BacktestCliPacificCalendarError::Readiness(
                ForecastPublicReadinessError::UnsupportedNamedTimeZone,
            ),
        ))
    );
    assert_eq!(
        calendar.parse_iso_day_start("not-a-date"),
        Err(BacktestCliDateParseError::InvalidDate)
    );
    let mut invalid_clock = ReviewedBacktestCliCalendar::new(f64::NAN);
    assert_eq!(
        invalid_clock.parse_iso_day_start("05:30"),
        Err(BacktestCliDateParseError::Calendar(
            BacktestCliPacificCalendarError::Readiness(
                ForecastPublicReadinessError::InvalidCurrentTime,
            ),
        ))
    );
}

/// pin the canonical parse and completion expressions owned by this adapter
#[test]
fn metadata_matches_current_backtest_source() {
    assert!(BACKTEST_SOURCE.contains("DateTime.fromISO(value, { zone: \"America/Los_Angeles\" })"));
    assert!(BACKTEST_SOURCE.contains("return parsed.startOf(\"day\") ?? fallback;"));
    assert!(
        BACKTEST_SOURCE.contains(
            "parseDate(getArgValue(args, \"--to\") ?? \"\", defaultTo).plus({ days: 1 })"
        )
    );
    assert!(BACKTEST_SOURCE.contains("to: options.to.minus({ days: 1 }).toISODate() ?? \"\""));
}
