use super::*;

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
const TARGET_YEAR_END: f64 = 1_798_743_600.0;

const ORACLE_BEGIN: &str = "forecast historical direct selection oracle begin";
const ORACLE_END: &str = "forecast historical direct selection oracle end";

/// Build one canonical raw crossing with a visible occurrence label.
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

/// Build the closed raw occurrence matrix without route filtering.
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

/// Build every holiday year used by the closed fixture.
fn holidays() -> BTreeSet<ForecastLocalDate> {
    [
        ForecastLocalDate::new(2025, 1, 1).unwrap(),
        ForecastLocalDate::new(2025, 12, 25).unwrap(),
        ForecastLocalDate::new(2026, 1, 1).unwrap(),
        ForecastLocalDate::new(2026, 12, 25).unwrap(),
        ForecastLocalDate::new(2027, 1, 1).unwrap(),
    ]
    .into_iter()
    .collect()
}

/// Hold a closed Pacific fixture with observable projection custody.
struct FixtureProjection {
    effect_count: usize,
    fail_at_effect: Option<usize>,
    identity: &'static str,
    lose_at_effect: Option<usize>,
    shift_offsets: Vec<i8>,
}

impl FixtureProjection {
    /// Construct one stable closed calendar authority.
    fn pacific() -> Self {
        Self {
            effect_count: 0,
            fail_at_effect: None,
            identity: "fixture-america-los-angeles",
            lose_at_effect: None,
            shift_offsets: Vec::new(),
        }
    }

    /// Advance one calendar effect and apply configured failure or replacement.
    fn begin_effect(&mut self) -> Result<(), &'static str> {
        self.effect_count += 1;
        // a configured replacement occurs during this exact calendar effect
        if self.lose_at_effect == Some(self.effect_count) {
            self.identity = "replacement-america-los-angeles";
        }
        // a configured port failure remains distinct from identity replacement
        if self.fail_at_effect == Some(self.effect_count) {
            return Err("fixture projection failed");
        }
        Ok(())
    }
}

impl ForecastLocalCalendarProjection for FixtureProjection {
    type Error = &'static str;
    type Identity = &'static str;

    /// Identify the exact held fixture-zone authority.
    fn identity(&self) -> Self::Identity {
        self.identity
    }

    /// Project one exact oracle millisecond into checked Pacific fields.
    fn project_local_millis(
        &mut self,
        epoch_millis: f64,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        self.begin_effect()?;
        let seconds = epoch_millis / 1_000.0;
        // fractional ordering fixtures deliberately share calendar fields
        if (-1_000.0..1_000.0).contains(&seconds) {
            return Ok(Some(calendar(1969, 12, 31, 16)));
        }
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
            1_798_743_600 => calendar(2026, 12, 31, 11),
            _ => return Err("unknown fixture timestamp"),
        };
        Ok(Some(calendar))
    }

    /// Apply one local day shift while preserving observable offset order.
    fn shift_local_days(
        &mut self,
        epoch_millis: f64,
        days: i8,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        self.begin_effect()?;
        self.shift_offsets.push(days);
        // invalid DateTimes remain invalid through every local-day shift
        if epoch_millis.is_nan() {
            return Ok(None);
        }
        let local = self.project_local_millis(epoch_millis)?;
        Ok(local.map(|local| shift_calendar(local, days)))
    }
}

/// Construct one trusted checked calendar fixture.
fn calendar(year: i32, month: u8, day: u8, hour: u8) -> ForecastLocalCalendar {
    ForecastLocalCalendar::new(year, month, day, hour).expect("fixture calendar")
}

/// Shift one fixture date by its small local calendar-day offset.
fn shift_calendar(local: ForecastLocalCalendar, days: i8) -> ForecastLocalCalendar {
    let mut year = local.date().year();
    let mut month = local.date().month();
    let mut day = local.date().day();
    let mut remaining = days;
    // advance through Gregorian fixture dates one day at a time
    while remaining > 0 {
        let maximum = days_in_month(year, month);
        // month boundaries advance only after the last local date
        if day == maximum {
            day = 1;
            // December advances into the next calendar year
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
    // retreat through Gregorian fixture dates one day at a time
    while remaining < 0 {
        // month boundaries retreat before the first local date
        if day == 1 {
            // January retreats into the preceding calendar year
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

/// Return one Gregorian fixture month length.
fn days_in_month(year: i32, month: u8) -> u8 {
    // select the exact proleptic Gregorian month length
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

/// Encode selected raw positions and labels without coalescing duplicates.
fn selected_token(selected: &[ForecastHistoricalDirectSelection<'_, Crossing>]) -> String {
    selected
        .iter()
        .map(|selected| {
            format!(
                "{}:{}",
                selected.position(),
                selected.crossing().departure_id
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Encode observed shift offsets in exact effect order.
fn shift_token(offsets: &[i8]) -> String {
    offsets
        .iter()
        .map(i8::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// Execute the actual-selector matrix and focused trace vectors.
fn protocol_lines() -> Vec<String> {
    let rows = crossings();
    let holiday_dates = holidays();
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
    let mut lines = Vec::new();
    // retain declared target order across isolated selector executions
    for (name, target) in targets {
        let mut projection = FixtureProjection::pacific();
        let selected = select_comparable_historical_crossings(
            target,
            &rows,
            NOW,
            &holiday_dates,
            &mut projection,
        )
        .unwrap();
        lines.push(format!("target/{name}={}", selected_token(&selected)));
    }

    let guard_rows = vec![
        crossing("future", FUTURE, false),
        crossing("equal", NOW, false),
        crossing("cancelled", CHRISTMAS, true),
        crossing("hour-out", PLUS_THREE, false),
        crossing("exact", CHRISTMAS, false),
    ];
    let mut guard_projection = FixtureProjection::pacific();
    let guard_selected = select_comparable_historical_crossings(
        TARGET_HOLIDAY,
        &guard_rows,
        NOW,
        &holiday_dates,
        &mut guard_projection,
    )
    .unwrap();
    lines.push(format!(
        "guard={};shifts={}",
        selected_token(&guard_selected),
        shift_token(&guard_projection.shift_offsets)
    ));

    let year_end_rows = vec![crossing("window", NEW_YEAR_WINDOW, false)];
    let mut year_end_projection = FixtureProjection::pacific();
    let year_end_selected = select_comparable_historical_crossings(
        TARGET_YEAR_END,
        &year_end_rows,
        NOW,
        &holiday_dates,
        &mut year_end_projection,
    )
    .unwrap();
    lines.push(format!(
        "year-end={};shifts={}",
        selected_token(&year_end_selected),
        shift_token(&year_end_projection.shift_offsets)
    ));

    let fractional_rows = vec![
        crossing("past", 100.0003, false),
        crossing("equal", 100.0004, false),
        crossing("future", 100.0005, false),
        crossing("invalid", f64::NAN, false),
    ];
    let mut fractional_projection = FixtureProjection::pacific();
    let fractional_selected = select_comparable_historical_crossings(
        50.0,
        &fractional_rows,
        100.0004,
        &BTreeSet::new(),
        &mut fractional_projection,
    )
    .unwrap();
    lines.push(format!(
        "fractional={}",
        selected_token(&fractional_selected)
    ));
    lines
}

/// Match the exact harvested TypeScript selector and holiday trace.
#[test]
fn closed_oracle_vectors() {
    let lines = protocol_lines();
    assert_eq!(lines.len(), 14);
    // checker-only output keeps ordinary focused tests quiet
    if std::env::var_os("FORECAST_HISTORICAL_DIRECT_SELECTION_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}");
        // preserve exact target and trace declaration order
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}

/// Retain duplicate crossing references and their original source positions.
#[test]
fn duplicates_remain_distinct_and_stable() {
    let rows = crossings();
    let mut projection = FixtureProjection::pacific();
    let selected =
        select_comparable_historical_crossings(NOW, &rows, NOW, &holidays(), &mut projection)
            .unwrap();

    assert_eq!(
        selected_token(&selected),
        "0:dup-a,1:dup-b,2:noon,3:plus-two"
    );
    assert!(std::ptr::eq(selected[0].crossing(), &rows[0]));
    assert!(std::ptr::eq(selected[1].crossing(), &rows[1]));
}

/// Stop future, equal, cancelled and distant rows before holiday shifts.
#[test]
fn guard_order_and_exact_holidays_avoid_shifts() {
    let rows = vec![
        crossing("future", FUTURE, false),
        crossing("equal", NOW, false),
        crossing("cancelled", CHRISTMAS, true),
        crossing("hour-out", PLUS_THREE, false),
        crossing("exact", CHRISTMAS, false),
    ];
    let mut projection = FixtureProjection::pacific();
    let selected = select_comparable_historical_crossings(
        TARGET_HOLIDAY,
        &rows,
        NOW,
        &holidays(),
        &mut projection,
    )
    .unwrap();

    assert_eq!(selected_token(&selected), "4:exact");
    assert!(projection.shift_offsets.is_empty());
}

/// Preserve ordered independent window scans across a calendar-year boundary.
#[test]
fn holiday_windows_short_circuit_independently() {
    let rows = vec![crossing("window", NEW_YEAR_WINDOW, false)];
    let mut projection = FixtureProjection::pacific();
    let selected = select_comparable_historical_crossings(
        TARGET_YEAR_END,
        &rows,
        NOW,
        &holidays(),
        &mut projection,
    )
    .unwrap();

    assert_eq!(selected_token(&selected), "0:window");
    assert_eq!(projection.shift_offsets, [-2, -1, 0, 1, -2, -1, 0, 1, 2]);
}

/// Compare original fractional milliseconds and exclude an invalid DateTime.
#[test]
fn fractional_and_invalid_instants_follow_luxon_comparison() {
    let rows = vec![
        crossing("past", 100.0003, false),
        crossing("equal", 100.0004, false),
        crossing("future", 100.0005, false),
        crossing("invalid", f64::NAN, false),
    ];
    let mut projection = FixtureProjection::pacific();
    let selected = select_comparable_historical_crossings(
        50.0,
        &rows,
        100.0004,
        &BTreeSet::new(),
        &mut projection,
    )
    .unwrap();

    assert_eq!(selected_token(&selected), "0:past");
}

/// Refuse a replacement calendar authority without returning partial rows.
#[test]
fn identity_loss_is_distinct_from_projection_failure() {
    let rows = vec![crossing("row", NOON, false)];
    let mut replacement = FixtureProjection::pacific();
    replacement.lose_at_effect = Some(3);
    let replaced =
        select_comparable_historical_crossings(NOW, &rows, NOW, &holidays(), &mut replacement);
    assert!(matches!(
        replaced,
        Err(ForecastHistoricalDirectSelectionError::ProjectionIdentityMismatch)
    ));

    let mut failed = FixtureProjection::pacific();
    failed.fail_at_effect = Some(3);
    let failure = select_comparable_historical_crossings(NOW, &rows, NOW, &holidays(), &mut failed);
    assert!(matches!(
        failure,
        Err(ForecastHistoricalDirectSelectionError::Projection(
            "fixture projection failed"
        ))
    ));
}

/// Invalid target fields never become a weekday or holiday match.
#[test]
fn invalid_target_returns_no_crossing() {
    let rows = vec![crossing("row", NOON, false)];
    let mut projection = FixtureProjection::pacific();
    let selected =
        select_comparable_historical_crossings(f64::NAN, &rows, NOW, &holidays(), &mut projection)
            .unwrap();

    assert!(selected.is_empty());
    assert_eq!(projection.shift_offsets.len(), 5);
}

/// Accept borrowed noncontiguous occurrences and skip all effects when empty.
#[test]
fn borrowed_iterators_need_no_materialized_crossing_slice() {
    let rows = crossings();
    let borrowed = [&rows[0], &rows[2]];
    let mut projection = FixtureProjection::pacific();
    let selected =
        select_comparable_historical_crossings(NOW, borrowed, NOW, &holidays(), &mut projection)
            .unwrap();
    assert_eq!(selected_token(&selected), "0:dup-a,1:noon");

    let effects_before_empty = projection.effect_count;
    let empty = std::iter::empty::<&Crossing>();
    let selected = select_comparable_historical_crossings(
        f64::NAN,
        empty,
        f64::NAN,
        &holidays(),
        &mut projection,
    )
    .unwrap();
    assert!(selected.is_empty());
    assert_eq!(projection.effect_count, effects_before_empty);
}
