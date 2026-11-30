// verify exact historical filtering, calendar matching and stable bucket ordering

use std::collections::BTreeSet;

use crate::{
    contract::Crossing,
    forecast_historical_candidates::{
        ForecastHistoricalCandidatesError, ForecastLocalCalendar, ForecastLocalCalendarProjection,
        ForecastLocalDate, get_comparable_crossings_from_candidates,
        get_historical_crossing_candidates,
    },
};

const NOW: f64 = 1_767_643_200.0;
const DUPLICATE: f64 = 1_736_186_400.0;
const NOON: f64 = 1_736_193_600.0;
const PLUS_TWO: f64 = 1_736_200_800.0;
const PLUS_THREE: f64 = 1_736_204_400.0;
const TUESDAY: f64 = 1_736_280_000.0;
const CHRISTMAS: f64 = 1_766_689_200.0;
const NEW_YEAR: f64 = 1_735_758_000.0;
const CHRISTMAS_WINDOW: f64 = 1_766_516_400.0;
const NEW_YEAR_WINDOW: f64 = 1_767_121_200.0;
const FUTURE: f64 = 1_767_729_600.0;
const FOLD_A: f64 = 1_762_072_200.0;
const FOLD_B: f64 = 1_762_075_800.0;
const LATE: f64 = 1_736_233_200.0;
const EARLY: f64 = 1_736_157_600.0;
const TARGET_LATE: f64 = 1_767_682_800.0;
const TARGET_EARLY: f64 = 1_767_600_000.0;
const TARGET_HOLIDAY: f64 = 1_798_225_200.0;
const TARGET_WINDOW: f64 = 1_798_138_800.0;
const TARGET_FOLD: f64 = 1_793_525_400.0;
const TARGET_THURSDAY_ONE: f64 = 1_767_862_800.0;
const TARGET_FOURTEEN: f64 = 1_767_650_400.0;

/// build one generated contract crossing with a visible occurrence label
fn crossing(label: &str, departure_time: f64, is_cancelled: bool) -> Crossing {
    Crossing {
        arrival_id: "arrival".to_owned(),
        departure_delta: None,
        departure_id: label.to_owned(),
        departure_time,
        drive_up_capacity: 0.0,
        capacity_report_updated_at: None,
        has_drive_up: false,
        has_reservations: false,
        is_cancelled,
        reservable_capacity: 0.0,
        total_capacity: 0.0,
        vessel_id: None,
        vessel_name: None,
    }
}

/// build the closed eighteen-occurrence TypeScript oracle matrix
fn crossings() -> Vec<Crossing> {
    vec![
        crossing("dup-a", DUPLICATE, false),
        crossing("dup-b", DUPLICATE, false),
        crossing("noon", NOON, false),
        crossing("plus-two", PLUS_TWO, false),
        crossing("plus-three", PLUS_THREE, false),
        crossing("tuesday", TUESDAY, false),
        crossing("christmas", CHRISTMAS, false),
        crossing("new-year", NEW_YEAR, false),
        crossing("christmas-window", CHRISTMAS_WINDOW, false),
        crossing("new-year-window", NEW_YEAR_WINDOW, false),
        crossing("future", FUTURE, false),
        crossing("equal-now", NOW, false),
        crossing("cancelled", NOON, true),
        crossing("nan", f64::NAN, false),
        crossing("fold-a", FOLD_A, false),
        crossing("fold-b", FOLD_B, false),
        crossing("late", LATE, false),
        crossing("early", EARLY, false),
    ]
}

/// build both holiday years held by the candidate index
fn holidays() -> BTreeSet<ForecastLocalDate> {
    [
        ForecastLocalDate::new(2025, 1, 1).unwrap(),
        ForecastLocalDate::new(2025, 12, 25).unwrap(),
        ForecastLocalDate::new(2026, 1, 1).unwrap(),
        ForecastLocalDate::new(2026, 12, 25).unwrap(),
    ]
    .into_iter()
    .collect()
}

/// project the fixed Pacific oracle instants without runtime timezone access
#[derive(Default)]
struct FixtureProjection {
    identity: &'static str,
    projection_calls: usize,
    shift_calls: usize,
}

impl FixtureProjection {
    /// construct the exact fixture-zone authority
    fn pacific() -> Self {
        Self {
            identity: "fixture-america-los-angeles",
            projection_calls: 0,
            shift_calls: 0,
        }
    }
}

impl ForecastLocalCalendarProjection for FixtureProjection {
    type Error = &'static str;
    type Identity = &'static str;

    /// identify this closed local calendar table
    fn identity(&self) -> Self::Identity {
        self.identity
    }

    /// project one fixture millisecond into its verified local calendar
    fn project_local_millis(
        &mut self,
        epoch_millis: f64,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        self.projection_calls += 1;
        let seconds = epoch_millis / 1_000.0;
        // every normal fixture timestamp is an exact whole second
        if seconds.fract() != 0.0 {
            return Err("unexpected fractional fixture timestamp");
        }
        // select one known local fixture label
        let calendar = match seconds as i64 {
            1_767_643_200 => calendar(2026, 1, 5, 12),
            1_767_636_000 => calendar(2026, 1, 5, 10),
            1_736_186_400 => calendar(2025, 1, 6, 10),
            1_736_193_600 => calendar(2025, 1, 6, 12),
            1_736_200_800 => calendar(2025, 1, 6, 14),
            1_736_204_400 => calendar(2025, 1, 6, 15),
            1_736_280_000 => calendar(2025, 1, 7, 12),
            1_766_689_200 => calendar(2025, 12, 25, 11),
            1_735_758_000 => calendar(2025, 1, 1, 11),
            1_766_516_400 => calendar(2025, 12, 23, 11),
            1_767_121_200 => calendar(2025, 12, 30, 11),
            1_767_729_600 => calendar(2026, 1, 6, 12),
            1_762_072_200 | 1_762_075_800 => calendar(2025, 11, 2, 1),
            1_736_233_200 => calendar(2025, 1, 6, 23),
            1_736_157_600 => calendar(2025, 1, 6, 2),
            1_767_682_800 => calendar(2026, 1, 5, 23),
            1_767_600_000 => calendar(2026, 1, 5, 0),
            1_798_225_200 => calendar(2026, 12, 25, 11),
            1_798_138_800 => calendar(2026, 12, 24, 11),
            1_793_525_400 => calendar(2026, 11, 1, 1),
            1_767_862_800 => calendar(2026, 1, 8, 1),
            1_767_650_400 => calendar(2026, 1, 5, 14),
            _ => return Err("unknown fixture timestamp"),
        };
        Ok(Some(calendar))
    }

    /// shift one fixture instant by a normal Pacific local calendar day
    fn shift_local_days(
        &mut self,
        epoch_millis: f64,
        days: i8,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        self.shift_calls += 1;
        let Some(local) = self.project_local_millis(epoch_millis)? else {
            return Ok(None);
        };
        Ok(Some(shift_calendar(local, days)))
    }
}

/// construct one trusted local calendar fixture
fn calendar(year: i32, month: u8, day: u8, hour: u8) -> ForecastLocalCalendar {
    ForecastLocalCalendar::new(year, month, day, hour).expect("fixture calendar")
}

/// shift a normal Gregorian fixture date by at most two days
fn shift_calendar(local: ForecastLocalCalendar, days: i8) -> ForecastLocalCalendar {
    let mut year = local.date().year();
    let mut month = local.date().month();
    let mut day = local.date().day();
    let mut remaining = days;
    // advance one normal fixture date at a time
    while remaining > 0 {
        let maximum = days_in_month(year, month);
        // cross the month only after its final date
        if day == maximum {
            day = 1;
            // cross the year only after December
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
    // retreat one normal fixture date at a time
    while remaining < 0 {
        // cross the month before its first date
        if day == 1 {
            // cross the year before January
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
    calendar(year, month, day, local.hour())
}

/// return the Gregorian fixture month length
fn days_in_month(year: i32, month: u8) -> u8 {
    // choose the Gregorian fixture month length
    match month {
        2 if year.rem_euclid(4) == 0
            && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0) =>
        {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// join visible occurrence labels without collapsing references
fn ids<'a>(crossings: impl IntoIterator<Item = &'a Crossing>) -> String {
    crossings
        .into_iter()
        .map(|crossing| crossing.departure_id.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

/// execute the closed matrix and emit the differential protocol
fn protocol_lines() -> Vec<String> {
    let rows = crossings();
    let holiday_dates = holidays();
    let mut projection = FixtureProjection::pacific();
    let candidates =
        get_historical_crossing_candidates(&rows, NOW, &holiday_dates, &mut projection).unwrap();
    let mut lines = vec![format!("candidates/valid={}", ids(candidates.crossings()))];
    let targets = [
        ("normal-noon", NOW),
        ("normal-ten", 1_767_636_000.0),
        ("late-no-wrap", TARGET_LATE),
        ("early-no-wrap", TARGET_EARLY),
        ("holiday-cross-name", TARGET_HOLIDAY),
        ("window-cross-name", TARGET_WINDOW),
        ("ordinary-tuesday", FUTURE),
        ("dst-fold", TARGET_FOLD),
        ("invalid", f64::NAN),
        ("ordinary-thursday-one", TARGET_THURSDAY_ONE),
        ("normal-fourteen", TARGET_FOURTEEN),
    ];
    // preserve target declaration order in the protocol
    for (name, target) in targets {
        let selected =
            get_comparable_crossings_from_candidates(target, &candidates, &mut projection).unwrap();
        lines.push(format!("target/{name}={}", ids(selected)));
    }
    let mut invalid_now_projection = FixtureProjection::pacific();
    let invalid_now_candidates = get_historical_crossing_candidates(
        &rows,
        f64::NAN,
        &holiday_dates,
        &mut invalid_now_projection,
    )
    .unwrap();
    lines.push(format!(
        "candidates/invalid-now={}",
        ids(invalid_now_candidates.crossings())
    ));
    let invalid_now_selected = get_comparable_crossings_from_candidates(
        NOW,
        &invalid_now_candidates,
        &mut invalid_now_projection,
    )
    .unwrap();
    lines.push(format!(
        "invalid-now/normal-noon={}",
        ids(invalid_now_selected)
    ));
    lines
}

const EXPECTED_PROTOCOL: [&str; 14] = [
    "candidates/valid=dup-a,dup-b,noon,plus-two,plus-three,tuesday,christmas,new-year,christmas-window,new-year-window,nan,fold-a,fold-b,late,early",
    "target/normal-noon=dup-a,dup-b,noon,plus-two",
    "target/normal-ten=dup-a,dup-b,noon",
    "target/late-no-wrap=late",
    "target/early-no-wrap=early",
    "target/holiday-cross-name=christmas,new-year,christmas-window,new-year-window",
    "target/window-cross-name=christmas,new-year,christmas-window,new-year-window",
    "target/ordinary-tuesday=tuesday,christmas-window,new-year-window",
    "target/dst-fold=fold-a,fold-b",
    "target/invalid=",
    "target/ordinary-thursday-one=",
    "target/normal-fourteen=noon,plus-two,plus-three",
    "candidates/invalid-now=dup-a,dup-b,noon,plus-two,plus-three,tuesday,christmas,new-year,christmas-window,new-year-window,future,equal-now,nan,fold-a,fold-b,late,early",
    "invalid-now/normal-noon=dup-a,dup-b,noon,plus-two,equal-now",
];

/// match every exact transpiled TypeScript oracle vector
#[test]
fn closed_oracle_vectors() {
    let lines = protocol_lines();
    assert_eq!(
        lines,
        EXPECTED_PROTOCOL
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    );
    // emit only when the differential checker requests the protocol
    if std::env::var_os("FORECAST_HISTORICAL_CANDIDATES_EMIT_ORACLE").is_some() {
        println!("forecast historical candidates oracle begin");
        // retain one complete case per line
        for line in lines {
            println!("{line}");
        }
        println!("forecast historical candidates oracle end");
    }
}

/// candidate filtering retains duplicates and invalid timestamps in row order
#[test]
fn candidates_preserve_original_occurrences_and_filter_order() {
    let rows = crossings();
    let holiday_dates = holidays();
    let mut projection = FixtureProjection::pacific();
    let candidates =
        get_historical_crossing_candidates(&rows, NOW, &holiday_dates, &mut projection).unwrap();
    assert_eq!(candidates.len(), 15);
    assert!(!candidates.is_empty());
    assert_eq!(
        ids(candidates.crossings()),
        EXPECTED_PROTOCOL[0]
            .strip_prefix("candidates/valid=")
            .unwrap()
    );
}

/// stable bucket merge preserves source order and never wraps midnight
#[test]
fn comparable_bucket_merge_is_stable_and_nonwrapping() {
    let rows = crossings();
    let holiday_dates = holidays();
    let mut projection = FixtureProjection::pacific();
    let candidates =
        get_historical_crossing_candidates(&rows, NOW, &holiday_dates, &mut projection).unwrap();
    assert_eq!(
        ids(get_comparable_crossings_from_candidates(NOW, &candidates, &mut projection).unwrap()),
        "dup-a,dup-b,noon,plus-two"
    );
    assert_eq!(
        ids(
            get_comparable_crossings_from_candidates(TARGET_LATE, &candidates, &mut projection)
                .unwrap()
        ),
        "late"
    );
    assert_eq!(
        ids(
            get_comparable_crossings_from_candidates(TARGET_EARLY, &candidates, &mut projection)
                .unwrap()
        ),
        "early"
    );
}

/// holiday booleans match across names and across the New Year boundary
#[test]
fn holiday_windows_use_held_dates_without_name_equality() {
    let rows = crossings();
    let holiday_dates = holidays();
    let mut projection = FixtureProjection::pacific();
    let candidates =
        get_historical_crossing_candidates(&rows, NOW, &holiday_dates, &mut projection).unwrap();
    assert_eq!(
        ids(
            get_comparable_crossings_from_candidates(TARGET_HOLIDAY, &candidates, &mut projection)
                .unwrap()
        ),
        "christmas,new-year,christmas-window,new-year-window"
    );
    assert_eq!(
        ids(
            get_comparable_crossings_from_candidates(TARGET_WINDOW, &candidates, &mut projection)
                .unwrap()
        ),
        "christmas,new-year,christmas-window,new-year-window"
    );
}

/// equal rounded Luxon milliseconds are filtered even when raw seconds differ
#[test]
fn future_guard_compares_rounded_luxon_milliseconds() {
    let crossing_seconds = 1_775_000_000.000_005;
    let now_seconds = 1_775_000_000.000_005_2;
    assert!(crossing_seconds < now_seconds);
    assert_eq!(crossing_seconds * 1_000.0, now_seconds * 1_000.0);
    let rows = [crossing("rounded-equal", crossing_seconds, false)];
    let holidays = BTreeSet::new();
    let mut projection = AnyInstantProjection::new("rounding");
    let candidates =
        get_historical_crossing_candidates(&rows, now_seconds, &holidays, &mut projection).unwrap();
    assert!(candidates.is_empty());
}

/// local date skips are delegated instead of inferred from Gregorian adjacency
#[test]
fn holiday_window_uses_zone_authority_day_shift() {
    let rows = [crossing("apia-before-skip", 1.0, false)];
    let holidays = BTreeSet::from([
        ForecastLocalDate::new(2011, 12, 30).unwrap(),
        ForecastLocalDate::new(2012, 1, 3).unwrap(),
    ]);
    let mut projection = SamoaSkipProjection;
    let candidates =
        get_historical_crossing_candidates(&rows, 100.0, &holidays, &mut projection).unwrap();
    let selected =
        get_comparable_crossings_from_candidates(2.0, &candidates, &mut projection).unwrap();
    assert!(selected.is_empty());
}

/// a candidate index rejects a different local projection identity
#[test]
fn candidate_index_rejects_mixed_calendar_authority() {
    let rows = crossings();
    let holiday_dates = holidays();
    let mut original = FixtureProjection::pacific();
    let candidates =
        get_historical_crossing_candidates(&rows, NOW, &holiday_dates, &mut original).unwrap();
    let mut foreign = FixtureProjection {
        identity: "foreign-zone",
        projection_calls: 0,
        shift_calls: 0,
    };
    assert_eq!(
        get_comparable_crossings_from_candidates(NOW, &candidates, &mut foreign),
        Err(ForecastHistoricalCandidatesError::ProjectionIdentityMismatch)
    );
    assert_eq!(foreign.projection_calls, 0);
}

/// checked labels and projection failures stop malformed calendar state
#[test]
fn calendar_and_projection_validation_fail_closed() {
    assert!(ForecastLocalDate::new(2025, 2, 29).is_none());
    assert!(ForecastLocalDate::new(2024, 2, 29).is_some());
    assert!(ForecastLocalCalendar::new(2025, 1, 1, 24).is_none());
    let rows = [crossing("unknown", 123.0, false)];
    let holidays = BTreeSet::new();
    let mut projection = FixtureProjection::pacific();
    assert_eq!(
        get_historical_crossing_candidates(&rows, NOW, &holidays, &mut projection).map(|_| ()),
        Err(ForecastHistoricalCandidatesError::Projection(
            "unknown fixture timestamp"
        ))
    );
}

/// project any finite instant into one fixed calendar for rounding tests
struct AnyInstantProjection {
    identity: &'static str,
}

impl AnyInstantProjection {
    /// construct one fixed projection authority
    fn new(identity: &'static str) -> Self {
        Self { identity }
    }
}

impl ForecastLocalCalendarProjection for AnyInstantProjection {
    type Error = &'static str;
    type Identity = &'static str;

    /// return the fixed fixture identity
    fn identity(&self) -> Self::Identity {
        self.identity
    }

    /// project every finite millisecond into one valid local calendar
    fn project_local_millis(
        &mut self,
        _epoch_millis: f64,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        Ok(Some(calendar(2026, 4, 1, 12)))
    }

    /// shift fixed dates only for an empty holiday map
    fn shift_local_days(
        &mut self,
        _epoch_millis: f64,
        days: i8,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        Ok(Some(shift_calendar(calendar(2026, 4, 1, 12), days)))
    }
}

/// model the real 2011 Pacific/Apia skipped local date
struct SamoaSkipProjection;

impl ForecastLocalCalendarProjection for SamoaSkipProjection {
    type Error = &'static str;
    type Identity = &'static str;

    /// return the skipped-date fixture identity
    fn identity(&self) -> Self::Identity {
        "fixture-pacific-apia-2011"
    }

    /// project the three inert fixture instants
    fn project_local_millis(
        &mut self,
        epoch_millis: f64,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        match epoch_millis as i64 {
            1_000 => Ok(Some(calendar(2011, 12, 29, 12))),
            2_000 => Ok(Some(calendar(2012, 1, 3, 12))),
            100_000 => Ok(Some(calendar(2012, 1, 5, 12))),
            _ => Err("unknown Apia fixture timestamp"),
        }
    }

    /// preserve Apia's skipped December thirtieth for the historical instant
    fn shift_local_days(
        &mut self,
        epoch_millis: f64,
        days: i8,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        // target shifts retain its real January third holiday
        if epoch_millis == 2_000.0 {
            return Ok(Some(shift_calendar(calendar(2012, 1, 3, 12), days)));
        }
        // candidate shifts skip every occurrence of December thirtieth
        if epoch_millis == 1_000.0 {
            // reproduce every observed local result around the skipped day
            let shifted = match days {
                -2 => calendar(2011, 12, 27, 12),
                -1 => calendar(2011, 12, 28, 12),
                0 => calendar(2011, 12, 29, 12),
                1 => calendar(2011, 12, 31, 12),
                2 => calendar(2011, 12, 31, 12),
                _ => return Err("unsupported Apia day shift"),
            };
            return Ok(Some(shifted));
        }
        // now is never inspected for holiday membership
        Err("unexpected Apia day shift")
    }
}
