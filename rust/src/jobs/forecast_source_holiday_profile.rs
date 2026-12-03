//! Derive source-exact holiday fields from one held local-calendar authority.

use std::collections::BTreeSet;

use crate::jobs::forecast_historical_candidates::{
    ForecastLocalCalendar, ForecastLocalCalendarProjection, ForecastLocalDate,
};

const HOLIDAY_WINDOW_DAYS: i8 = 2;
const HOLIDAY_FALLBACK: &str = "holiday";

/// Hold the four holiday fields consumed by the source demand profile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastSourceHolidayProfile {
    pub days_until_holiday: Option<f64>,
    pub holiday_name: Option<&'static str>,
    pub is_holiday_date: bool,
    pub is_holiday_window: bool,
}

impl ForecastSourceHolidayProfile {
    /// Match the holiday fields produced from an invalid Luxon DateTime.
    const INVALID: Self = Self {
        days_until_holiday: None,
        holiday_name: None,
        is_holiday_date: false,
        is_holiday_window: false,
    };
}

/// Preserve a typed calendar-port failure without inventing holiday data.
#[derive(Debug, Eq, PartialEq)]
pub enum ForecastSourceHolidayProfileError<E> {
    Projection(E),
    ProjectionIdentityMismatch,
}

/// Preserve source year-key lookup while lowering preloaded holiday dates into one set.
pub fn normalize_forecast_source_holidays(
    dates: impl IntoIterator<Item = (i32, ForecastLocalDate)>,
) -> BTreeSet<ForecastLocalDate> {
    dates
        .into_iter()
        // a date stored in another source year bucket can never match
        .filter_map(|(year, date)| (year == date.year()).then_some(date))
        .collect()
}

/// Project one source instant and derive exact and nearby holiday fields.
pub fn project_forecast_source_holiday_profile<P>(
    epoch_millis: f64,
    holidays: &BTreeSet<ForecastLocalDate>,
    projection: &mut P,
) -> Result<ForecastSourceHolidayProfile, ForecastSourceHolidayProfileError<P::Error>>
where
    P: ForecastLocalCalendarProjection,
{
    let projection_identity = projection.identity();
    let local = projection
        .project_local_millis(epoch_millis)
        .map_err(ForecastSourceHolidayProfileError::Projection)?;
    // an invalid source DateTime makes every extracted holiday field empty
    let Some(local) = local else {
        ensure_projection_identity(&projection_identity, projection)?;
        return Ok(ForecastSourceHolidayProfile::INVALID);
    };
    let mut projected = [None; 5];
    projected[offset_index(0)] = Some(Some(local));
    let mut nearest = None;
    // the source checks each distance with the future date before the past date
    for offset in [0, 1, -1, 2, -2] {
        let shifted = project_offset(epoch_millis, offset, &mut projected, projection)?;
        // the first matching offset is the exact source nearest-holiday result
        if let Some(shifted) = shifted.filter(|value| holidays.contains(&value.date())) {
            nearest = Some((offset, shifted.date()));
            break;
        }
    }
    let mut is_holiday_window = false;
    // the source scans its inclusive holiday window from the past toward the future
    for offset in -HOLIDAY_WINDOW_DAYS..=HOLIDAY_WINDOW_DAYS {
        let shifted = project_offset(epoch_millis, offset, &mut projected, projection)?;
        // the first matching local date completes the source boolean window scan
        if shifted.is_some_and(|value| holidays.contains(&value.date())) {
            is_holiday_window = true;
            break;
        }
    }
    let is_holiday_date = holidays.contains(&local.date());
    let days_until_holiday = nearest.map(|(offset, _)| f64::from(offset));
    let holiday_name =
        nearest.map(|(_, date)| known_holiday_name(date).unwrap_or(HOLIDAY_FALLBACK));
    ensure_projection_identity(&projection_identity, projection)?;
    Ok(ForecastSourceHolidayProfile {
        days_until_holiday,
        holiday_name,
        is_holiday_date,
        is_holiday_window,
    })
}

/// Reject a profile assembled across two local-calendar authorities.
fn ensure_projection_identity<P>(
    expected: &P::Identity,
    projection: &P,
) -> Result<(), ForecastSourceHolidayProfileError<P::Error>>
where
    P: ForecastLocalCalendarProjection,
{
    // every local date in one profile must retain the initial authority identity
    if projection.identity() != *expected {
        return Err(ForecastSourceHolidayProfileError::ProjectionIdentityMismatch);
    }
    Ok(())
}

/// Reuse one projected local date across both source holiday scans.
fn project_offset<P>(
    epoch_millis: f64,
    offset: i8,
    projected: &mut [Option<Option<ForecastLocalCalendar>>; 5],
    projection: &mut P,
) -> Result<Option<ForecastLocalCalendar>, ForecastSourceHolidayProfileError<P::Error>>
where
    P: ForecastLocalCalendarProjection,
{
    let index = offset_index(offset);
    // only the first source observation of an offset asks the held authority
    if projected[index].is_none() {
        projected[index] = Some(
            projection
                .shift_local_days(epoch_millis, offset)
                .map_err(ForecastSourceHolidayProfileError::Projection)?,
        );
    }
    Ok(projected[index].expect("every requested offset is cached"))
}

/// Map the closed signed source window onto its fixed cache.
fn offset_index(offset: i8) -> usize {
    usize::try_from(offset + HOLIDAY_WINDOW_DAYS)
        .expect("holiday offsets stay in the source window")
}

/// Return the source's static known name for one local holiday date.
fn known_holiday_name(date: ForecastLocalDate) -> Option<&'static str> {
    let year = date.year();
    // later source insertions win when two known dates collide
    if is_fixed_holiday_date(date, 12, 25) {
        return Some("Christmas");
    }
    let thanksgiving = nth_weekday_of_month(year, 11, 4, 4);
    // the day-after insertion follows and therefore takes precedence over Thanksgiving
    if date.month() == 11 && date.day() == thanksgiving + 1 {
        return Some("Native American Heritage Day");
    }
    // Thanksgiving is the fourth Thursday in November
    if date.month() == 11 && date.day() == thanksgiving {
        return Some("Thanksgiving");
    }
    // fixed and observed Veterans Day dates follow earlier autumn holidays
    if is_fixed_holiday_date(date, 11, 11) {
        return Some("Veterans Day");
    }
    // Indigenous Peoples' Day is the second Monday in October
    if is_nth_weekday_date(date, 10, 1, 2) {
        return Some("Indigenous Peoples' Day");
    }
    // Labor Day is the first Monday in September
    if is_nth_weekday_date(date, 9, 1, 1) {
        return Some("Labor Day");
    }
    // fixed and observed Independence Day dates precede Labor Day
    if is_fixed_holiday_date(date, 7, 4) {
        return Some("Independence Day");
    }
    // fixed and observed Juneteenth dates precede Independence Day
    if is_fixed_holiday_date(date, 6, 19) {
        return Some("Juneteenth");
    }
    // Memorial Day is the last Monday in May
    if date.month() == 5 && date.day() == last_weekday_of_month(year, 5, 1) {
        return Some("Memorial Day");
    }
    // Presidents' Day is the third Monday in February
    if is_nth_weekday_date(date, 2, 1, 3) {
        return Some("Presidents' Day");
    }
    // Martin Luther King Jr. Day is the third Monday in January
    if is_nth_weekday_date(date, 1, 1, 3) {
        return Some("Martin Luther King Jr. Day");
    }
    // New Year's Day is inserted first in the source map
    if is_fixed_holiday_date(date, 1, 1) {
        return Some("New Year's Day");
    }
    None
}

/// Match one fixed holiday's calendar and same-map observed dates.
fn is_fixed_holiday_date(date: ForecastLocalDate, month: u8, day: u8) -> bool {
    // the calendar date is always included before an observed date
    if date.month() == month && date.day() == day {
        return true;
    }
    let weekday = calendar_weekday(date.year(), month, day);
    // a Saturday holiday is observed on the preceding Friday
    if weekday == 6 && day > 1 && date.month() == month && date.day() == day - 1 {
        return true;
    }
    // a Sunday holiday is observed on the following Monday
    if weekday == 7 && date.month() == month && date.day() == day + 1 {
        return true;
    }
    false
}

/// Match one source ordinal weekday without allocating a date string.
fn is_nth_weekday_date(date: ForecastLocalDate, month: u8, weekday: u8, occurrence: u8) -> bool {
    date.month() == month
        && date.day() == nth_weekday_of_month(date.year(), month, weekday, occurrence)
}

/// Compute the one-based day for an ordinal ISO weekday.
fn nth_weekday_of_month(year: i32, month: u8, weekday: u8, occurrence: u8) -> u8 {
    let first_weekday = calendar_weekday(year, month, 1);
    let days_until_weekday = (weekday + 7 - first_weekday) % 7;
    1 + days_until_weekday + (occurrence - 1) * 7
}

/// Compute the one-based day for the final ISO weekday in a month.
fn last_weekday_of_month(year: i32, month: u8, weekday: u8) -> u8 {
    let last_day = days_in_month(year, month);
    let last_weekday = calendar_weekday(year, month, last_day);
    last_day - (last_weekday + 7 - weekday) % 7
}

/// Read an ISO weekday through the accepted checked calendar type.
fn calendar_weekday(year: i32, month: u8, day: u8) -> u8 {
    ForecastLocalCalendar::new(year, month, day, 0)
        .expect("known holiday coordinates are valid")
        .weekday()
}

/// Return the Gregorian month length used by known holiday rules.
const fn days_in_month(year: i32, month: u8) -> u8 {
    // February follows the proleptic Gregorian leap-year rule
    if month == 2 {
        return if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
            29
        } else {
            28
        };
    }
    // four civil months have thirty days
    if matches!(month, 4 | 6 | 9 | 11) {
        return 30;
    }
    31
}

#[cfg(test)]
#[path = "forecast_source_holiday_profile_tests.rs"]
mod tests;
