//! project demand-shock calendars through the reviewed Pacific TZif authority.

use super::{
    forecast_demand_shock_cohorts::{
        DemandShockCohortCalendarObservation, DemandShockCohortCalendarPort,
    },
    forecast_demand_shock_history::{
        DemandShockPacificProjection, DemandShockPacificServiceCalendar,
    },
};
use crate::pacific_projection::{
    REVIEWED_END_MILLIS, REVIEWED_START_MILLIS, offset_with_next_transition,
};

const MILLIS_PER_SECOND: i64 = 1_000;
const MILLIS_PER_MINUTE: i64 = 60 * MILLIS_PER_SECOND;
const MILLIS_PER_HOUR: i64 = 60 * MILLIS_PER_MINUTE;
const MILLIS_PER_DAY: i64 = 24 * MILLIS_PER_HOUR;
const HISTORY_WINDOW_YEARS: i32 = 2;
const RECENT_WINDOW_DAYS: i64 = 21;

/// identify the one reviewed America/Los_Angeles transition authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPacificCalendarIdentity {
    ReviewedAmericaLosAngelesTzif,
}

/// separate range admission from corrupt Pacific offset evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPacificCalendarError {
    OutsideReviewedPacificRange,
    InvalidPacificOffset,
}

/// project demand-shock service dates and cohort bounds without host timezone state.
#[derive(Clone, Copy, Debug, Default)]
pub struct ForecastPacificCalendar;

impl ForecastPacificCalendar {
    /// construct the stateless reviewed Pacific calendar authority.
    pub const fn new() -> Self {
        Self
    }

    /// Return the same reviewed Pacific service day used by the forecast and WSF cache.
    pub fn project_service_date(
        epoch_seconds: f64,
    ) -> Result<Option<String>, ForecastPacificCalendarError> {
        Ok(project_service_calendar(epoch_seconds)?.map(|projection| projection.service_date))
    }
}

impl DemandShockPacificProjection for ForecastPacificCalendar {
    type Error = ForecastPacificCalendarError;
    type Identity = ForecastPacificCalendarIdentity;

    /// identify the shared pinned America/Los_Angeles TZif projection.
    fn identity(&self) -> Self::Identity {
        ForecastPacificCalendarIdentity::ReviewedAmericaLosAngelesTzif
    }

    /// match Luxon's Pacific fields and the source 03:00 service-day boundary.
    fn project_pacific_service_calendar(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error> {
        let Some(calendar) = project_service_calendar(epoch_seconds)? else {
            return Ok(None);
        };
        let calendar = DemandShockPacificServiceCalendar::new(
            calendar.local_hour,
            calendar.local_month,
            calendar.service_date,
            calendar.service_weekday,
        )
        .ok_or(ForecastPacificCalendarError::InvalidPacificOffset)?;
        Ok(Some(calendar))
    }
}

impl DemandShockCohortCalendarPort for ForecastPacificCalendar {
    /// match Luxon's local two-year and twenty-one-day calendar subtraction.
    fn observe_cohort_calendar(
        &mut self,
        as_of: f64,
    ) -> Result<DemandShockCohortCalendarObservation, Self::Error> {
        let Some(as_of_millis) = checked_source_millis(as_of)? else {
            return Ok(DemandShockCohortCalendarObservation {
                recent_start: f64::NAN,
                reference_start: f64::NAN,
            });
        };
        let (as_of_civil, original_offset) = civil_at_utc_millis(as_of_millis)?;
        let reference_year = as_of_civil.year - HISTORY_WINDOW_YEARS;
        let reference_day = as_of_civil
            .day
            .min(days_in_month(reference_year, as_of_civil.month));
        let reference_local_millis = local_millis(
            reference_year,
            as_of_civil.month,
            reference_day,
            as_of_civil.millis_of_day,
        );
        let recent_local_millis = local_millis(
            as_of_civil.year,
            as_of_civil.month,
            as_of_civil.day,
            as_of_civil.millis_of_day,
        ) - RECENT_WINDOW_DAYS * MILLIS_PER_DAY;
        let reference_start = fix_offset(reference_local_millis, original_offset)?;
        let recent_start = fix_offset(recent_local_millis, original_offset)?;
        Ok(DemandShockCohortCalendarObservation {
            recent_start: recent_start as f64 / MILLIS_PER_SECOND as f64,
            reference_start: reference_start as f64 / MILLIS_PER_SECOND as f64,
        })
    }
}

/// hold the source-visible projection before adapting it to the existing trait type.
#[derive(Debug, Eq, PartialEq)]
struct ProjectedServiceCalendar {
    local_hour: u8,
    local_month: u8,
    service_date: String,
    service_weekday: u8,
}

/// hold one Gregorian local time at Luxon's integer-millisecond precision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CivilTime {
    year: i32,
    month: u8,
    day: u8,
    local_day: i64,
    millis_of_day: i64,
}

/// project one finite reviewed instant or preserve Luxon's invalid nonfinite case.
fn project_service_calendar(
    epoch_seconds: f64,
) -> Result<Option<ProjectedServiceCalendar>, ForecastPacificCalendarError> {
    let Some(utc_millis) = checked_source_millis(epoch_seconds)? else {
        return Ok(None);
    };
    let (civil, _) = civil_at_utc_millis(utc_millis)?;
    let local_hour = u8::try_from(civil.millis_of_day / MILLIS_PER_HOUR)
        .map_err(|_| ForecastPacificCalendarError::InvalidPacificOffset)?;
    // move only the service date while retaining the true local hour and month
    let service_day = if local_hour < 3 {
        civil.local_day - 1
    } else {
        civil.local_day
    };
    let (service_year, service_month, service_date) = civil_from_days(service_day);
    Ok(Some(ProjectedServiceCalendar {
        local_hour,
        local_month: civil.month,
        service_date: format!("{service_year:04}-{service_month:02}-{service_date:02}"),
        service_weekday: iso_weekday(service_day),
    }))
}

/// convert a source binary64 second value through JavaScript's timestamp clipping.
fn checked_source_millis(epoch_seconds: f64) -> Result<Option<i64>, ForecastPacificCalendarError> {
    // Luxon retains all three nonfinite inputs as invalid DateTimes
    if !epoch_seconds.is_finite() {
        return Ok(None);
    }
    let epoch_millis = epoch_seconds * MILLIS_PER_SECOND as f64;
    // admit only instants covered by the reviewed half-open transition range
    if epoch_millis < REVIEWED_START_MILLIS as f64 || epoch_millis >= REVIEWED_END_MILLIS as f64 {
        return Err(ForecastPacificCalendarError::OutsideReviewedPacificRange);
    }
    Ok(Some(epoch_millis.trunc() as i64))
}

/// read one reviewed offset at the same integer millisecond seen by JavaScript Date.
fn offset_seconds_at_millis(utc_millis: i64) -> Result<i32, ForecastPacificCalendarError> {
    // never infer an offset beyond the reviewed transition authority
    if !(REVIEWED_START_MILLIS..REVIEWED_END_MILLIS).contains(&utc_millis) {
        return Err(ForecastPacificCalendarError::OutsideReviewedPacificRange);
    }
    let offset = offset_with_next_transition(utc_millis.div_euclid(MILLIS_PER_SECOND)).0;
    // reject offset evidence that cannot represent Luxon's minute-based zone result
    if offset % 60 != 0 {
        return Err(ForecastPacificCalendarError::InvalidPacificOffset);
    }
    Ok(offset)
}

/// convert one reviewed UTC millisecond to local Gregorian fields and its offset.
fn civil_at_utc_millis(utc_millis: i64) -> Result<(CivilTime, i32), ForecastPacificCalendarError> {
    let offset = offset_seconds_at_millis(utc_millis)?;
    let local_millis = utc_millis + i64::from(offset) * MILLIS_PER_SECOND;
    let local_day = local_millis.div_euclid(MILLIS_PER_DAY);
    let millis_of_day = local_millis.rem_euclid(MILLIS_PER_DAY);
    let (year, month, day) = civil_from_days(local_day);
    Ok((
        CivilTime {
            year,
            month,
            day,
            local_day,
            millis_of_day,
        },
        offset,
    ))
}

/// reproduce Luxon's offset-fixing algorithm for overlap and gap local times.
fn fix_offset(
    local_millis: i64,
    original_offset: i32,
) -> Result<i64, ForecastPacificCalendarError> {
    let mut utc_guess = local_millis - i64::from(original_offset) * MILLIS_PER_SECOND;
    let second_offset = offset_seconds_at_millis(utc_guess)?;
    // preserve the original offset when the target local time admits it
    if original_offset == second_offset {
        return Ok(utc_guess);
    }
    utc_guess -= i64::from(second_offset - original_offset) * MILLIS_PER_SECOND;
    let third_offset = offset_seconds_at_millis(utc_guess)?;
    // accept the corrected candidate when both lookups agree
    if second_offset == third_offset {
        return Ok(utc_guess);
    }
    let earlier_offset = second_offset.min(third_offset);
    let adjusted = local_millis - i64::from(earlier_offset) * MILLIS_PER_SECOND;
    offset_seconds_at_millis(adjusted)?;
    Ok(adjusted)
}

/// convert a Gregorian date and local time of day to a naive local timestamp.
fn local_millis(year: i32, month: u8, day: u8, millis_of_day: i64) -> i64 {
    days_from_civil(year, month, day) * MILLIS_PER_DAY + millis_of_day
}

/// return the Gregorian month length used by Luxon's year subtraction clamp.
const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        2 if is_leap_year(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// apply the proleptic Gregorian leap-year rule.
const fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// convert a civil date to days since the Unix epoch.
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let adjusted_year = year - i32::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    let shifted_month = i32::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + i32::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    i64::from(era * 146_097 + day_of_era - 719_468)
}

/// convert Unix-epoch days to a proleptic Gregorian date.
fn civil_from_days(epoch_day: i64) -> (i32, u8, u8) {
    let shifted = epoch_day + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (
        i32::try_from(year).expect("reviewed Pacific years fit i32"),
        u8::try_from(month).expect("Gregorian months fit u8"),
        u8::try_from(day).expect("Gregorian days fit u8"),
    )
}

/// return Luxon's ISO weekday numbering for one local service day.
fn iso_weekday(epoch_day: i64) -> u8 {
    u8::try_from((epoch_day + 3).rem_euclid(7) + 1).expect("ISO weekdays fit u8")
}

#[cfg(test)]
#[path = "forecast_pacific_calendar_tests.rs"]
mod tests;
