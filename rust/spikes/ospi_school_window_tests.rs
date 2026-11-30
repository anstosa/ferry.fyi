use super::*;

struct FixedWest;

impl OffsetSource for FixedWest {
    // model a stable pacific winter offset for isolated calendar assertions
    fn offset_seconds(&self, zone: &str, _instant_ms: i64) -> Option<i32> {
        (zone == "America/Los_Angeles").then_some(-28_800)
    }
}

// produce epoch milliseconds with a fixed offset for a synthetic date
fn fixed_input(year: i32, month: u8, date: u8, seconds: i32) -> i64 {
    (Date::new(year, month, date)
        .and_then(Date::civil_ordinal)
        .expect("test date is valid")
        - UNIX_EPOCH_ORDINAL)
        * DAY_MS
        - i64::from(seconds) * 1000
}

#[test]
// match every day in two independent 400-year eras on both sides of year 1
fn civil_days_round_trip_across_negative_and_positive_eras() {
    assert_eq!(
        ordinal(Date {
            year: 1970,
            month: 1,
            day: 1
        }),
        Ok(UNIX_EPOCH_ORDINAL)
    );
    for value in -GREGORIAN_ERA..GREGORIAN_ERA {
        assert_eq!(date_from_ordinal(value).and_then(ordinal), Ok(value));
    }
}

#[test]
// anchor to the pacific date and clamp a leap-day annual shift
fn defaults_shift_calendar_years_not_elapsed_days() {
    let now = fixed_input(2024, 2, 29, -28_800) + 43_200_000;
    let cal = Calendar::new(&FixedWest, now).expect("pacific fixture");
    let planned = cal.resolve(None, None, 5).expect("resolved defaults");
    assert_eq!(planned.window.from_ms, fixed_input(2023, 2, 28, -28_800));
    assert_eq!(planned.window.to_ms, fixed_input(2026, 2, 28, -28_800));
    assert_eq!(planned.years, [2022, 2023, 2024, 2025, 2026]);
    assert_eq!(cal.resolve(None, None, 4), Err(Error::YearLimit));
}

#[test]
// compare each january cursor by instant when endpoints use different offsets
fn include_january_boundary_only_when_it_has_occurred() {
    let now = fixed_input(2024, 1, 1, 0);
    let cal = Calendar::new(&FixedWest, now).expect("pacific fixture");
    let from = Zoned {
        millis: fixed_input(2024, 1, 15, -28_800),
        zone: PACIFIC,
    };
    let earlier = Zoned {
        millis: fixed_input(2024, 1, 1, 0),
        zone: Zone::FixedSeconds(0),
    };
    let at_local = Zoned {
        millis: fixed_input(2024, 1, 1, -28_800),
        zone: PACIFIC,
    };
    assert_eq!(
        cal.resolve(Some(from), Some(earlier), 3)
            .expect("mixed window")
            .years,
        [2023]
    );
    assert_eq!(
        cal.resolve(Some(from), Some(at_local), 3)
            .expect("boundary window")
            .years,
        [2023, 2024]
    );
}

#[test]
// keep the prior-year candidate scan distinct from the later overlap validation
fn preserve_reversed_window_and_its_original_year_scan() {
    let now = fixed_input(2024, 1, 1, -28_800);
    let cal = Calendar::new(&FixedWest, now).expect("pacific fixture");
    let from = Zoned {
        millis: fixed_input(2024, 6, 1, 0),
        zone: Zone::FixedSeconds(0),
    };
    let to = Zoned {
        millis: fixed_input(2023, 1, 1, 0),
        zone: Zone::FixedSeconds(0),
    };
    let prepared = cal
        .resolve(Some(from), Some(to), 1)
        .expect("reversed window");
    assert!(prepared.window.from_ms > prepared.window.to_ms);
    assert_eq!(prepared.years, [2023]);
}

#[test]
// reject a missing named zone instead of guessing an offset
fn unknown_zone_or_unrepresentable_millis_are_typed_errors() {
    let cal = Calendar::new(&FixedWest, 0).expect("pacific fixture");
    let other = Zoned {
        millis: 0,
        zone: Zone::Named("missing"),
    };
    let huge = Zoned {
        millis: i64::MAX,
        zone: Zone::FixedSeconds(0),
    };
    assert_eq!(cal.resolve(Some(other), None, 5), Err(Error::MissingOffset));
    assert_eq!(cal.resolve(None, Some(other), 5), Err(Error::MissingOffset));
    assert_eq!(cal.shift_years(huge, 1), Err(Error::DateLimit));
    assert!(
        cal.day(Date {
            year: 2000,
            month: 2,
            day: 30
        })
        .is_none()
    );
}

#[test]
// derive the inclusive pacific day end even when the corresponding epoch is negative
fn calendar_supplies_millisecond_day_bounds_to_job() {
    let cal = Calendar::new(&FixedWest, 0).expect("pacific fixture");
    let date = Date::new(1969, 12, 30).expect("valid test date");
    let start = fixed_input(1969, 12, 30, -28_800);
    assert_eq!(
        cal.day(date),
        Some(DayBounds {
            start_ms: start,
            end_ms: start + DAY_MS - 1
        })
    );
}
