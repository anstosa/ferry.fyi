//! Project forecast server-local calendar work through explicit offset evidence.

use std::{format, string::String};

use super::{
    forecast_historical_candidates::{ForecastLocalCalendar, ForecastLocalCalendarProjection},
    forecast_historical_sample_weight::ForecastWeightLocalTime,
    forecast_schedule_coordinator::HeldForecastSlotClock,
    forecast_schedule_read_prepare::ForecastScheduleCalendarProjection,
};
use crate::pacific_projection::{
    REVIEWED_END_MILLIS, REVIEWED_START_MILLIS, offset_with_next_transition,
};

const MILLIS_PER_SECOND: i64 = 1_000;
const MILLIS_PER_MINUTE: i64 = 60 * MILLIS_PER_SECOND;
const MILLIS_PER_HOUR: i64 = 60 * MILLIS_PER_MINUTE;
const MILLIS_PER_DAY: i64 = 24 * MILLIS_PER_HOUR;
pub(super) const LUXON_MAX_MILLIS: f64 = 8_640_000_000_000_000.0;

/// Select server-local behavior explicitly instead of consulting ambient process state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastServerLocalZone {
    Utc,
    ReviewedAmericaLosAngelesTzif,
}

/// Distinguish missing certified coverage from corrupt offset evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastCalendarEvidenceError {
    OutsideReviewedOffsetEvidence,
    InvalidOffsetEvidence,
    InvalidCalendarProjection,
}

/// Hold one caller-authorized server-local calendar projection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastLocalCalendarAuthority {
    zone: ForecastServerLocalZone,
}

impl ForecastLocalCalendarAuthority {
    /// Construct one authority from explicit caller-owned timezone evidence.
    pub const fn new(zone: ForecastServerLocalZone) -> Self {
        Self { zone }
    }

    /// Return the exact explicit timezone selector bound to this authority.
    pub const fn zone(self) -> ForecastServerLocalZone {
        self.zone
    }

    /// project the Luxon slot clock used by hourly lookups and forecast dayparts.
    pub fn project_held_slot_clock(
        &self,
        epoch_seconds: f64,
    ) -> Result<Option<HeldForecastSlotClock>, ForecastCalendarEvidenceError> {
        let epoch_millis = epoch_seconds * MILLIS_PER_SECOND as f64;
        let Some(utc_millis) = self.checked_source_millis(epoch_millis)? else {
            return Ok(None);
        };
        let (civil, original_offset) = self.civil_at_utc_millis(utc_millis)?;
        let local_hour = civil.millis_of_day / MILLIS_PER_HOUR;
        let local_minute = civil.millis_of_day.rem_euclid(MILLIS_PER_HOUR) / MILLIS_PER_MINUTE;
        let hour_local_millis = civil.local_day * MILLIS_PER_DAY + local_hour * MILLIS_PER_HOUR;
        let Some(hour_utc_millis) = self.fix_offset(hour_local_millis, original_offset)? else {
            return Ok(None);
        };
        Ok(Some(HeldForecastSlotClock {
            time_milliseconds: epoch_millis,
            hour_seconds: hour_utc_millis as f64 / MILLIS_PER_SECOND as f64,
            local_hour: local_hour as f64,
            local_minute: local_minute as f64,
        }))
    }

    /// Observe only the local DateTime fields consumed by historical sample weighting.
    pub fn observe_weight_local_time(
        &self,
        epoch_seconds: f64,
    ) -> Result<Option<ForecastWeightLocalTime>, ForecastCalendarEvidenceError> {
        let epoch_millis = epoch_seconds * MILLIS_PER_SECOND as f64;
        let Some(utc_millis) = self.checked_source_millis(epoch_millis)? else {
            return Ok(None);
        };
        let (civil, offset_seconds) = self.civil_at_utc_millis(utc_millis)?;
        let hour = civil.millis_of_day / MILLIS_PER_HOUR;
        let minute = civil.millis_of_day.rem_euclid(MILLIS_PER_HOUR) / MILLIS_PER_MINUTE;
        let ordinal = civil.local_day - days_from_civil(i64::from(civil.year), 1, 1) + 1;
        Ok(Some(ForecastWeightLocalTime {
            hour: hour as f64,
            minute: minute as f64,
            month: f64::from(civil.month),
            ordinal: ordinal as f64,
            utc_offset_minutes: f64::from(offset_seconds) / 60.0,
        }))
    }

    /// match the source local-calendar week difference used by historical weights.
    pub fn observe_weight_weeks(
        &self,
        target_epoch_seconds: f64,
        crossing_epoch_seconds: f64,
    ) -> Result<f64, ForecastCalendarEvidenceError> {
        let target_millis = target_epoch_seconds * MILLIS_PER_SECOND as f64;
        let crossing_millis = crossing_epoch_seconds * MILLIS_PER_SECOND as f64;
        let Some(target_integer) = self.checked_source_millis(target_millis)? else {
            return Ok(f64::NAN);
        };
        let Some(crossing_integer) = self.checked_source_millis(crossing_millis)? else {
            return Ok(f64::NAN);
        };
        let crossing_is_later = crossing_millis > target_millis;
        // order both valid instants before matching Luxon's positive inner difference
        let (earlier_integer, later_millis, later_integer) = if crossing_is_later {
            (target_integer, crossing_millis, crossing_integer)
        } else {
            (crossing_integer, target_millis, target_integer)
        };
        let earlier_day = self.civil_at_utc_millis(earlier_integer)?.0.local_day;
        let later_day = self.civil_at_utc_millis(later_integer)?.0.local_day;
        let days = later_day - earlier_day;
        let mut weeks = (days - days % 7) / 7;
        let mut high_water = self
            .shift_days_millis(earlier_integer, weeks * 7)?
            .map_or(f64::NAN, |value| value as f64);
        let mut cursor = high_water;
        let mut high_water_is_cursor = true;
        // calendar weeks can overshoot when the end has an earlier local clock
        if high_water > later_millis {
            weeks -= 1;
            cursor = self
                .shift_days_millis(earlier_integer, weeks * 7)?
                .map_or(f64::NAN, |value| value as f64);
            high_water_is_cursor = false;
            // retain Luxon's second backtrack for zone-offset edge cases
            if cursor > later_millis {
                high_water = cursor;
                weeks -= 1;
                cursor = self
                    .shift_days_millis(earlier_integer, weeks * 7)?
                    .map_or(f64::NAN, |value| value as f64);
            }
        }
        let remaining_millis = later_millis - cursor;
        // a partial week uses the next local-calendar week as its denominator
        if high_water < later_millis {
            let Some(cursor_integer) = valid_luxon_millis(cursor as i64) else {
                return Ok(f64::NAN);
            };
            high_water = self
                .shift_days_millis(cursor_integer, 7)?
                .map_or(f64::NAN, |value| value as f64);
            high_water_is_cursor = false;
        }
        let mut result = weeks as f64;
        // object identity makes only an exact integer-week cursor skip the fraction
        if !high_water_is_cursor {
            result += remaining_millis / (high_water - cursor);
        }
        // restore the public target-minus-crossing direction after inner ordering
        Ok(if crossing_is_later { -result } else { result })
    }

    /// format one completed cancellation with Luxon's local `h:mm a` shape.
    pub fn format_cancelled_label(
        &self,
        clock: HeldForecastSlotClock,
    ) -> Result<String, ForecastCalendarEvidenceError> {
        let Some(utc_millis) = self.checked_source_millis(clock.time_milliseconds)? else {
            return Ok(String::from("Invalid DateTime"));
        };
        let (civil, _) = self.civil_at_utc_millis(utc_millis)?;
        let hour = civil.millis_of_day / MILLIS_PER_HOUR;
        let minute = civil.millis_of_day.rem_euclid(MILLIS_PER_HOUR) / MILLIS_PER_MINUTE;
        Ok(format_forecast_local_clock(hour as f64, minute as f64))
    }

    /// Admit one source timestamp through Luxon's range and the selected evidence span.
    fn checked_source_millis(
        &self,
        epoch_millis: f64,
    ) -> Result<Option<i64>, ForecastCalendarEvidenceError> {
        // nonfinite values and values outside JavaScript TimeClip are invalid DateTimes
        if !epoch_millis.is_finite() || epoch_millis.abs() > LUXON_MAX_MILLIS {
            return Ok(None);
        }
        // Pacific evidence is certified only on the reviewed half-open UTC interval
        if self.zone == ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif
            && (epoch_millis < REVIEWED_START_MILLIS as f64
                || epoch_millis >= REVIEWED_END_MILLIS as f64)
        {
            return Err(ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence);
        }
        Ok(Some(epoch_millis.trunc() as i64))
    }

    /// Read one offset without ever consulting the host or process timezone.
    fn offset_seconds_at_millis(
        &self,
        utc_millis: i64,
    ) -> Result<i32, ForecastCalendarEvidenceError> {
        // read only the offset source selected explicitly at construction
        let offset = match self.zone {
            ForecastServerLocalZone::Utc => 0,
            ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif => {
                // offset lookup must never extrapolate beyond the reviewed evidence
                if !(REVIEWED_START_MILLIS..REVIEWED_END_MILLIS).contains(&utc_millis) {
                    return Err(ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence);
                }
                offset_with_next_transition(utc_millis.div_euclid(MILLIS_PER_SECOND)).0
            }
        };
        // Luxon exposes the selected fixed/IANA offsets at whole-minute precision
        if offset % 60 != 0 {
            return Err(ForecastCalendarEvidenceError::InvalidOffsetEvidence);
        }
        Ok(offset)
    }

    /// Convert one admitted UTC millisecond to local Gregorian fields.
    fn civil_at_utc_millis(
        &self,
        utc_millis: i64,
    ) -> Result<(CivilTime, i32), ForecastCalendarEvidenceError> {
        let offset = self.offset_seconds_at_millis(utc_millis)?;
        let local_millis = utc_millis + i64::from(offset) * MILLIS_PER_SECOND;
        let local_day = local_millis.div_euclid(MILLIS_PER_DAY);
        let millis_of_day = local_millis.rem_euclid(MILLIS_PER_DAY);
        let (year, month, day) = civil_from_days(local_day);
        let year = i32::try_from(year)
            .map_err(|_| ForecastCalendarEvidenceError::InvalidCalendarProjection)?;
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

    /// Reproduce Luxon's offset correction for ordinary, overlap and gap local times.
    fn fix_offset(
        &self,
        local_millis: i64,
        original_offset: i32,
    ) -> Result<Option<i64>, ForecastCalendarEvidenceError> {
        let mut utc_guess = local_millis - i64::from(original_offset) * MILLIS_PER_SECOND;
        let second_offset = self.offset_seconds_at_millis(utc_guess)?;
        // preserve the original offset whenever the requested local time still admits it
        if original_offset == second_offset {
            return Ok(valid_luxon_millis(utc_guess));
        }
        utc_guess -= i64::from(second_offset - original_offset) * MILLIS_PER_SECOND;
        let third_offset = self.offset_seconds_at_millis(utc_guess)?;
        // accept the corrected candidate when both offset observations agree
        if second_offset == third_offset {
            return Ok(valid_luxon_millis(utc_guess));
        }
        let earlier_offset = second_offset.min(third_offset);
        let adjusted = local_millis - i64::from(earlier_offset) * MILLIS_PER_SECOND;
        self.offset_seconds_at_millis(adjusted)?;
        Ok(valid_luxon_millis(adjusted))
    }

    /// Shift one instant by a signed local calendar-day count.
    fn shift_days_millis(
        &self,
        utc_millis: i64,
        days: i64,
    ) -> Result<Option<i64>, ForecastCalendarEvidenceError> {
        let (civil, original_offset) = self.civil_at_utc_millis(utc_millis)?;
        let Some(local_day) = civil.local_day.checked_add(days) else {
            return Ok(None);
        };
        let Some(local_millis) = local_day
            .checked_mul(MILLIS_PER_DAY)
            .and_then(|value| value.checked_add(civil.millis_of_day))
        else {
            return Ok(None);
        };
        self.fix_offset(local_millis, original_offset)
    }

    /// Shift one instant backward by a local Gregorian year count.
    fn minus_years_millis(
        &self,
        utc_millis: i64,
        years: u32,
    ) -> Result<Option<i64>, ForecastCalendarEvidenceError> {
        let (civil, original_offset) = self.civil_at_utc_millis(utc_millis)?;
        let target_year = i64::from(civil.year) - i64::from(years);
        let target_day = civil.day.min(days_in_month(target_year, civil.month));
        let target_day_number = days_from_civil(target_year, civil.month, target_day);
        let Some(local_millis) = target_day_number
            .checked_mul(MILLIS_PER_DAY)
            .and_then(|value| value.checked_add(civil.millis_of_day))
        else {
            return Ok(None);
        };
        self.fix_offset(local_millis, original_offset)
    }
}

/// format verified local fields with Luxon's local clock shape.
pub(super) fn format_forecast_local_clock(hour: f64, minute: f64) -> String {
    // invalid DateTime fields retain Luxon's invalid display text
    if hour.is_nan() || minute.is_nan() {
        return String::from("Invalid DateTime");
    }
    // choose the same uppercase meridiem token as Luxon's a formatter
    let period = if hour < 12.0 { "AM" } else { "PM" };
    // map local midnight and noon to twelve on the display clock
    let display_hour = match hour as i64 % 12 {
        0 => 12,
        value => value,
    };
    format!("{display_hour}:{:02} {period}", minute as i64)
}

impl ForecastLocalCalendarProjection for ForecastLocalCalendarAuthority {
    type Error = ForecastCalendarEvidenceError;
    type Identity = ForecastServerLocalZone;

    /// Bind historical indexes to this exact caller-selected zone evidence.
    fn identity(&self) -> Self::Identity {
        self.zone
    }

    /// Match `DateTime.fromSeconds` local fields after source millisecond conversion.
    fn project_local_millis(
        &mut self,
        epoch_millis: f64,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        let Some(utc_millis) = self.checked_source_millis(epoch_millis)? else {
            return Ok(None);
        };
        let (civil, _) = self.civil_at_utc_millis(utc_millis)?;
        let hour = u8::try_from(civil.millis_of_day / MILLIS_PER_HOUR)
            .map_err(|_| ForecastCalendarEvidenceError::InvalidCalendarProjection)?;
        Ok(ForecastLocalCalendar::new(
            civil.year,
            civil.month,
            civil.day,
            hour,
        ))
    }

    /// Match Luxon's signed local calendar-day shift before projecting fields.
    fn shift_local_days(
        &mut self,
        epoch_millis: f64,
        days: i8,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        let Some(utc_millis) = self.checked_source_millis(epoch_millis)? else {
            return Ok(None);
        };
        let Some(shifted_millis) = self.shift_days_millis(utc_millis, i64::from(days))? else {
            return Ok(None);
        };
        self.project_local_millis(shifted_millis as f64)
    }
}

impl ForecastScheduleCalendarProjection for ForecastLocalCalendarAuthority {
    type Binding = ForecastServerLocalZone;
    type Error = ForecastCalendarEvidenceError;

    /// Bind route reads to this exact caller-selected zone evidence.
    fn binding(&self) -> Self::Binding {
        self.zone
    }

    /// Match `DateTime.fromSeconds(value).minus({ years }).toSeconds()`.
    fn minus_local_years(&mut self, epoch_seconds: f64, years: u32) -> Result<f64, Self::Error> {
        let epoch_millis = epoch_seconds * MILLIS_PER_SECOND as f64;
        let Some(utc_millis) = self.checked_source_millis(epoch_millis)? else {
            return Ok(f64::NAN);
        };
        let Some(shifted_millis) = self.minus_years_millis(utc_millis, years)? else {
            return Ok(f64::NAN);
        };
        Ok(shifted_millis as f64 / MILLIS_PER_SECOND as f64)
    }

    /// Match `DateTime.fromSeconds(value).plus({ days }).toSeconds()`.
    fn plus_local_days(&mut self, epoch_seconds: f64, days: u32) -> Result<f64, Self::Error> {
        let epoch_millis = epoch_seconds * MILLIS_PER_SECOND as f64;
        let Some(utc_millis) = self.checked_source_millis(epoch_millis)? else {
            return Ok(f64::NAN);
        };
        let Some(shifted_millis) = self.shift_days_millis(utc_millis, i64::from(days))? else {
            return Ok(f64::NAN);
        };
        Ok(shifted_millis as f64 / MILLIS_PER_SECOND as f64)
    }
}

/// Hold one Gregorian local time at Luxon's integer-millisecond field precision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CivilTime {
    year: i32,
    month: u8,
    day: u8,
    local_day: i64,
    millis_of_day: i64,
}

/// Retain only UTC milliseconds inside JavaScript TimeClip's inclusive range.
fn valid_luxon_millis(utc_millis: i64) -> Option<i64> {
    // integer calendar shifts cannot retain a value beyond the inclusive clip bound
    if (utc_millis as f64).abs() > LUXON_MAX_MILLIS {
        return None;
    }
    Some(utc_millis)
}

/// Return the Gregorian month length used by Luxon's year-subtraction clamp.
const fn days_in_month(year: i64, month: u8) -> u8 {
    // select the proleptic Gregorian month length
    match month {
        2 if is_leap_year(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Apply the proleptic Gregorian leap-year rule.
const fn is_leap_year(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Convert a Gregorian coordinate to Unix epoch days without timezone state.
fn days_from_civil(year: i64, month: u8, day: u8) -> i64 {
    let adjusted_year = year - i64::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    // rotate March to the first arithmetic month
    let shifted_month = i64::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Convert Unix epoch days to a proleptic Gregorian coordinate.
fn civil_from_days(epoch_day: i64) -> (i64, u8, u8) {
    let shifted = epoch_day + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    // rotate the arithmetic month back to January numbering
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (
        year,
        u8::try_from(month).expect("Gregorian months fit u8"),
        u8::try_from(day).expect("Gregorian days fit u8"),
    )
}

#[cfg(test)]
#[path = "forecast_local_calendar_tests.rs"]
mod tests;
