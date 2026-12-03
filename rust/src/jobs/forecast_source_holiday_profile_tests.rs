use super::*;

use std::{format, string::String, vec::Vec};

const ORACLE_BEGIN: &str = "forecast source holiday profile oracle begin";
const ORACLE_END: &str = "forecast source holiday profile oracle end";

type FixtureDate = (i32, u8, u8);
type ProtocolCase = (&'static str, Option<FixtureDate>, &'static [FixtureDate]);

/// Hold one deterministic local-date projection with observable shift custody.
struct FixtureProjection {
    base: Option<ForecastLocalCalendar>,
    fail_offset: Option<i8>,
    identity: &'static str,
    replace_offset: Option<i8>,
    shifts: Vec<i8>,
}

impl FixtureProjection {
    /// Construct one valid midnight projection for a checked local date.
    fn at(year: i32, month: u8, day: u8) -> Self {
        Self {
            base: Some(calendar(year, month, day)),
            fail_offset: None,
            identity: "holiday-profile-fixture",
            replace_offset: None,
            shifts: Vec::new(),
        }
    }

    /// Construct one invalid Luxon-compatible projection.
    fn invalid() -> Self {
        Self {
            base: None,
            fail_offset: None,
            identity: "holiday-profile-fixture",
            replace_offset: None,
            shifts: Vec::new(),
        }
    }
}

impl ForecastLocalCalendarProjection for FixtureProjection {
    type Error = &'static str;
    type Identity = &'static str;

    /// Identify the fixed fixture calendar authority.
    fn identity(&self) -> Self::Identity {
        self.identity
    }

    /// Return the fixture's one held local calendar.
    fn project_local_millis(
        &mut self,
        _epoch_millis: f64,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        Ok(self.base)
    }

    /// Shift the held local calendar while recording exact source offset order.
    fn shift_local_days(
        &mut self,
        _epoch_millis: f64,
        days: i8,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        self.shifts.push(days);
        // one configured replacement changes the held identity during this shift
        if self.replace_offset == Some(days) {
            self.identity = "replacement-holiday-profile-fixture";
        }
        // one configured port failure remains distinct from an invalid DateTime
        if self.fail_offset == Some(days) {
            return Err("fixture projection failed");
        }
        Ok(self.base.map(|local| shift_calendar(local, days)))
    }
}

/// Construct one trusted checked midnight calendar.
fn calendar(year: i32, month: u8, day: u8) -> ForecastLocalCalendar {
    ForecastLocalCalendar::new(year, month, day, 0).expect("fixture date is valid")
}

/// Construct one trusted checked local date.
fn date(year: i32, month: u8, day: u8) -> ForecastLocalDate {
    ForecastLocalDate::new(year, month, day).expect("fixture date is valid")
}

/// Shift one fixture calendar through at most two Gregorian dates.
fn shift_calendar(local: ForecastLocalCalendar, days: i8) -> ForecastLocalCalendar {
    let mut year = local.date().year();
    let mut month = local.date().month();
    let mut day = local.date().day();
    let mut remaining = days;
    // advance through each requested local date
    while remaining > 0 {
        let maximum = days_in_month(year, month);
        // the day after a month end starts the next month
        if day == maximum {
            day = 1;
            // December advances both month and year
            if month == 12 {
                month = 1;
                year += 1;
            } else {
                month += 1;
            }
        } else {
            day += 1;
        }
        remaining -= 1;
    }
    // retreat through each requested local date
    while remaining < 0 {
        // the day before a month start ends the preceding month
        if day == 1 {
            // January retreats both month and year
            if month == 1 {
                month = 12;
                year -= 1;
            } else {
                month -= 1;
            }
            day = days_in_month(year, month);
        } else {
            day -= 1;
        }
        remaining += 1;
    }
    calendar(year, month, day)
}

/// Build one exact preloaded holiday index.
fn holidays(values: &[(i32, u8, u8)]) -> BTreeSet<ForecastLocalDate> {
    values
        .iter()
        .map(|&(year, month, day)| date(year, month, day))
        .collect()
}

/// Encode one nullable JavaScript number by its binary64 payload.
fn number_token(value: Option<f64>) -> String {
    value.map_or_else(
        || "null".into(),
        |value| format!("{:016x}", value.to_bits()),
    )
}

/// Encode one profile in the fixture's exact ordered protocol.
fn profile_token(profile: ForecastSourceHolidayProfile) -> String {
    format!(
        "{}\t{}\t{}\t{}",
        number_token(profile.days_until_holiday),
        profile.holiday_name.unwrap_or("null"),
        u8::from(profile.is_holiday_date),
        u8::from(profile.is_holiday_window),
    )
}

/// Run the closed actual-source differential cases in stable order.
fn protocol_lines() -> Vec<String> {
    let cases: [ProtocolCase; 9] = [
        (
            "exact-observed-independence",
            Some((2026, 7, 3)),
            &[(2026, 7, 3)],
        ),
        (
            "future-tie-thanksgiving",
            Some((2026, 11, 25)),
            &[(2026, 11, 24), (2026, 11, 26)],
        ),
        (
            "past-native-heritage",
            Some((2026, 11, 28)),
            &[(2026, 11, 27)],
        ),
        ("unknown-exact", Some((2026, 3, 5)), &[(2026, 3, 5)]),
        ("no-holiday", Some((2026, 4, 10)), &[]),
        ("cross-year-new-year", Some((2022, 12, 31)), &[(2023, 1, 1)]),
        (
            "prior-year-observed-new-year-fallback",
            Some((2021, 12, 31)),
            &[(2021, 12, 31)],
        ),
        (
            "sunday-observed-new-year",
            Some((2023, 1, 2)),
            &[(2023, 1, 2)],
        ),
        ("invalid", None, &[]),
    ];
    let mut lines = Vec::new();
    // retain declared case order for the extracted TypeScript comparison
    for (name, base, holiday_values) in cases {
        let mut projection = base.map_or_else(FixtureProjection::invalid, |(year, month, day)| {
            FixtureProjection::at(year, month, day)
        });
        let profile = project_forecast_source_holiday_profile(
            0.0,
            &holidays(holiday_values),
            &mut projection,
        )
        .expect("closed projection succeeds");
        lines.push(format!("{name}\t{}", profile_token(profile)));
    }
    lines
}

#[test]
fn future_dates_win_equal_distance_and_zero_stays_positive() {
    let mut exact_projection = FixtureProjection::at(2026, 7, 3);
    let exact = project_forecast_source_holiday_profile(
        0.0,
        &holidays(&[(2026, 7, 3)]),
        &mut exact_projection,
    )
    .unwrap();
    assert_eq!(
        exact.days_until_holiday.unwrap().to_bits(),
        0.0_f64.to_bits()
    );
    assert_eq!(exact.holiday_name, Some("Independence Day"));
    assert!(exact.is_holiday_date);
    assert!(exact.is_holiday_window);

    let mut tie_projection = FixtureProjection::at(2026, 11, 25);
    let tie = project_forecast_source_holiday_profile(
        0.0,
        &holidays(&[(2026, 11, 24), (2026, 11, 26)]),
        &mut tie_projection,
    )
    .unwrap();
    assert_eq!(tie.days_until_holiday, Some(1.0));
    assert_eq!(tie.holiday_name, Some("Thanksgiving"));
}

#[test]
fn known_names_cover_observed_ordinal_and_last_weekday_rules() {
    let cases = [
        ((2023, 1, 2), Some("New Year's Day")),
        ((2026, 1, 19), Some("Martin Luther King Jr. Day")),
        ((2026, 2, 16), Some("Presidents' Day")),
        ((2026, 5, 25), Some("Memorial Day")),
        ((2027, 6, 18), Some("Juneteenth")),
        ((2026, 7, 3), Some("Independence Day")),
        ((2026, 9, 7), Some("Labor Day")),
        ((2026, 10, 12), Some("Indigenous Peoples' Day")),
        ((2026, 11, 11), Some("Veterans Day")),
        ((2026, 11, 26), Some("Thanksgiving")),
        ((2026, 11, 27), Some("Native American Heritage Day")),
        ((2026, 12, 25), Some("Christmas")),
        ((2021, 12, 31), None),
    ];
    // every name is derived through the actual checked local-date type
    for ((year, month, day), expected) in cases {
        assert_eq!(known_holiday_name(date(year, month, day)), expected);
    }
}

#[test]
fn unknown_preloaded_dates_use_only_the_source_fallback() {
    let mut projection = FixtureProjection::at(2026, 3, 5);
    let profile =
        project_forecast_source_holiday_profile(0.0, &holidays(&[(2026, 3, 5)]), &mut projection)
            .unwrap();
    assert_eq!(profile.holiday_name, Some("holiday"));
}

#[test]
fn invalid_calendar_and_projection_failure_remain_distinct() {
    let mut invalid = FixtureProjection::invalid();
    let profile =
        project_forecast_source_holiday_profile(0.0, &BTreeSet::new(), &mut invalid).unwrap();
    assert_eq!(profile, ForecastSourceHolidayProfile::INVALID);
    assert!(invalid.shifts.is_empty());

    let mut failed = FixtureProjection::at(2026, 7, 3);
    failed.fail_offset = Some(-2);
    let result =
        project_forecast_source_holiday_profile(0.0, &holidays(&[(2026, 7, 3)]), &mut failed);
    assert_eq!(
        result,
        Err(ForecastSourceHolidayProfileError::Projection(
            "fixture projection failed"
        ))
    );

    let mut replaced = FixtureProjection::at(2026, 7, 3);
    replaced.replace_offset = Some(-2);
    let result =
        project_forecast_source_holiday_profile(0.0, &holidays(&[(2026, 7, 3)]), &mut replaced);
    assert_eq!(
        result,
        Err(ForecastSourceHolidayProfileError::ProjectionIdentityMismatch)
    );
}

#[test]
fn closed_vectors_match_actual_typescript() {
    let protocol = protocol_lines().join("\n");
    assert_eq!(protocol.lines().count(), 9);
    // emit only under the isolated checker-controlled differential run
    if std::env::var_os("FORECAST_SOURCE_HOLIDAY_PROFILE_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}\n{protocol}\n{ORACLE_END}");
    }
}
