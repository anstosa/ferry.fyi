//! bind direct-backtest CLI dates to the reviewed Pacific Luxon authorities

use std::cmp::Ordering;

use super::{
    forecast_backtest_cli::{BacktestCliCalendar, BacktestCliDateParseError, BacktestCliOptions},
    forecast_historical_candidates::{ForecastLocalCalendarProjection, ForecastLocalDate},
    forecast_local_calendar::{
        ForecastCalendarEvidenceError, ForecastLocalCalendarAuthority, ForecastServerLocalZone,
    },
    forecast_public_iso_syntax::public_iso_unix_day,
    forecast_public_named_zone::{
        ReviewedPublicForecastNamedZones, reviewed_public_pacific_offset,
    },
    forecast_public_readiness::{
        ForecastPublicReadinessError, ResolvedPublicIsoPacificInstant,
        resolve_public_iso_pacific_instant, resolve_public_pacific_wall_millis,
    },
};

const MILLIS_PER_SECOND: i64 = 1_000;
const MILLIS_PER_DAY: i64 = 86_400_000;

/// retain one reviewed Pacific instant and its displayed local date
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BacktestCliPacificInstant {
    date: ForecastLocalDate,
    pacific_offset_millis: i64,
    utc_millis: i64,
}

impl BacktestCliPacificInstant {
    /// expose exact integer milliseconds for source-equivalence evidence
    pub const fn utc_millis(self) -> i64 {
        self.utc_millis
    }

    /// expose the reviewed displayed Pacific offset
    pub const fn pacific_offset_millis(self) -> i64 {
        self.pacific_offset_millis
    }

    /// expose the displayed Pacific date
    pub const fn local_date(self) -> ForecastLocalDate {
        self.date
    }
}

/// preserve unsupported dates, zones and evidence gaps without ambient fallback
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BacktestCliPacificCalendarError {
    CalendarArithmetic,
    CalendarEvidence(ForecastCalendarEvidenceError),
    InvalidDateTime,
    InvalidYear,
    Readiness(ForecastPublicReadinessError),
}

impl From<ForecastCalendarEvidenceError> for BacktestCliPacificCalendarError {
    /// retain the reviewed transition authority's exact failure
    fn from(error: ForecastCalendarEvidenceError) -> Self {
        Self::CalendarEvidence(error)
    }
}

impl From<ForecastPublicReadinessError> for BacktestCliPacificCalendarError {
    /// retain ISO, named-zone and supplied-clock failures together
    fn from(error: ForecastPublicReadinessError) -> Self {
        Self::Readiness(error)
    }
}

/// expose the source summary's explicit local date coordinates
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BacktestCliPacificDateRange {
    pub from_iso_date: String,
    pub to_inclusive_iso_date: String,
    pub year: i32,
}

/// own one explicit clock and the reviewed America/Los_Angeles authorities
#[derive(Clone, Copy, Debug)]
pub struct ReviewedBacktestCliCalendar {
    calendar: ForecastLocalCalendarAuthority,
    named_zones: ReviewedPublicForecastNamedZones,
    now_milliseconds: f64,
}

impl ReviewedBacktestCliCalendar {
    /// bind omitted ISO fields and offset guesses to the caller-supplied clock
    pub const fn new(now_milliseconds: f64) -> Self {
        Self {
            calendar: ForecastLocalCalendarAuthority::new(
                ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif,
            ),
            named_zones: ReviewedPublicForecastNamedZones,
            now_milliseconds,
        }
    }

    /// format the exact report year, from date and inclusive to date
    pub fn completion_date_range(
        &mut self,
        options: &BacktestCliOptions<BacktestCliPacificInstant>,
    ) -> Result<BacktestCliPacificDateRange, BacktestCliPacificCalendarError> {
        let to_inclusive = <Self as BacktestCliCalendar>::shift_local_days(self, &options.to, -1)?;
        Ok(BacktestCliPacificDateRange {
            from_iso_date: format_iso_date(options.from.date),
            to_inclusive_iso_date: format_iso_date(to_inclusive.date),
            year: options.from.date.year(),
        })
    }

    /// adopt only an instant whose local fields remain inside reviewed evidence
    fn adopt(
        &mut self,
        resolved: ResolvedPublicIsoPacificInstant,
    ) -> Result<BacktestCliPacificInstant, BacktestCliPacificCalendarError> {
        let projected = self
            .calendar
            .project_local_millis(resolved.utc_millis as f64)?
            .ok_or(BacktestCliPacificCalendarError::InvalidDateTime)?;
        Ok(BacktestCliPacificInstant {
            date: projected.date(),
            pacific_offset_millis: resolved.pacific_offset_millis,
            utc_millis: resolved.utc_millis,
        })
    }

    /// resolve one Pacific wall clock with the supplied offset as Luxon's guess
    fn resolve_wall(
        &mut self,
        wall_millis: i64,
        guess_offset_millis: i64,
    ) -> Result<BacktestCliPacificInstant, BacktestCliPacificCalendarError> {
        let resolved = resolve_public_pacific_wall_millis(wall_millis, guess_offset_millis)?
            .ok_or(BacktestCliPacificCalendarError::InvalidDateTime)?;
        self.adopt(resolved)
    }

    /// read the current reviewed Pacific offset without a host clock or timezone
    fn current_offset_millis(&self) -> Result<i64, BacktestCliPacificCalendarError> {
        // reject a clock no JavaScript date can represent
        if !self.now_milliseconds.is_finite() {
            return Err(ForecastPublicReadinessError::InvalidCurrentTime.into());
        }
        let now = self.now_milliseconds.trunc();
        // reject values outside the integer range before conversion
        if now < i64::MIN as f64 || now > i64::MAX as f64 {
            return Err(ForecastPublicReadinessError::InvalidCurrentTime.into());
        }
        let offset = reviewed_public_pacific_offset(now as i64)
            .map_err(ForecastPublicReadinessError::from)?;
        Ok(i64::from(offset) * MILLIS_PER_SECOND)
    }

    /// retain exact local clock fields while changing the local Gregorian date
    fn resolve_shifted_date(
        &mut self,
        instant: &BacktestCliPacificInstant,
        date: ForecastLocalDate,
    ) -> Result<BacktestCliPacificInstant, BacktestCliPacificCalendarError> {
        let wall = instant
            .utc_millis
            .checked_add(instant.pacific_offset_millis)
            .ok_or(BacktestCliPacificCalendarError::CalendarArithmetic)?;
        let millis_of_day = wall.rem_euclid(MILLIS_PER_DAY);
        let local_day = public_iso_unix_day(date);
        let shifted_wall = local_day
            .checked_mul(MILLIS_PER_DAY)
            .and_then(|value| value.checked_add(millis_of_day))
            .ok_or(BacktestCliPacificCalendarError::CalendarArithmetic)?;
        self.resolve_wall(shifted_wall, instant.pacific_offset_millis)
    }
}

impl BacktestCliCalendar for ReviewedBacktestCliCalendar {
    type Error = BacktestCliPacificCalendarError;
    type Instant = BacktestCliPacificInstant;

    /// match DateTime.fromObject for a reviewed Pacific January first
    fn year_start(&mut self, year: f64) -> Result<Self::Instant, Self::Error> {
        // a valid Luxon year is finite, integral and representable by the date owner
        if !year.is_finite()
            || year.fract() != 0.0
            || year < i32::MIN as f64
            || year > i32::MAX as f64
        {
            return Err(BacktestCliPacificCalendarError::InvalidYear);
        }
        let date = ForecastLocalDate::new(year as i32, 1, 1)
            .ok_or(BacktestCliPacificCalendarError::InvalidYear)?;
        let wall = public_iso_unix_day(date)
            .checked_mul(MILLIS_PER_DAY)
            .ok_or(BacktestCliPacificCalendarError::CalendarArithmetic)?;
        self.resolve_wall(wall, self.current_offset_millis()?)
    }

    /// parse installed-Luxon ISO syntax, display it in Pacific, then select day start
    fn parse_iso_day_start(
        &mut self,
        value: &str,
    ) -> Result<Self::Instant, BacktestCliDateParseError<Self::Error>> {
        let resolved =
            resolve_public_iso_pacific_instant(value, self.now_milliseconds, &mut self.named_zones)
                .map_err(|error| {
                    BacktestCliDateParseError::Calendar(BacktestCliPacificCalendarError::from(
                        error,
                    ))
                })?
                .ok_or(BacktestCliDateParseError::InvalidDate)?;
        let wall = resolved
            .utc_millis
            .checked_add(resolved.pacific_offset_millis)
            .ok_or(BacktestCliPacificCalendarError::CalendarArithmetic)
            .map_err(BacktestCliDateParseError::Calendar)?;
        let midnight = wall.div_euclid(MILLIS_PER_DAY) * MILLIS_PER_DAY;
        self.resolve_wall(midnight, resolved.pacific_offset_millis)
            .map_err(BacktestCliDateParseError::Calendar)
    }

    /// match Luxon's signed local-year shift and leap-day clamp
    fn shift_local_years(
        &mut self,
        instant: &Self::Instant,
        years: i32,
    ) -> Result<Self::Instant, Self::Error> {
        let year = instant
            .date
            .year()
            .checked_add(years)
            .ok_or(BacktestCliPacificCalendarError::CalendarArithmetic)?;
        let mut day = instant.date.day();
        // clamp leap-day and invalid month ends like Luxon
        let date = loop {
            // stop at the first valid day at or before the source day
            if let Some(date) = ForecastLocalDate::new(year, instant.date.month(), day) {
                break date;
            }
            day = day
                .checked_sub(1)
                .ok_or(BacktestCliPacificCalendarError::CalendarArithmetic)?;
        };
        self.resolve_shifted_date(instant, date)
    }

    /// match Luxon's signed local-day shift across Pacific transitions
    fn shift_local_days(
        &mut self,
        instant: &Self::Instant,
        days: i32,
    ) -> Result<Self::Instant, Self::Error> {
        let wall = instant
            .utc_millis
            .checked_add(instant.pacific_offset_millis)
            .ok_or(BacktestCliPacificCalendarError::CalendarArithmetic)?;
        let day_delta = i64::from(days)
            .checked_mul(MILLIS_PER_DAY)
            .ok_or(BacktestCliPacificCalendarError::CalendarArithmetic)?;
        let shifted_wall = wall
            .checked_add(day_delta)
            .ok_or(BacktestCliPacificCalendarError::CalendarArithmetic)?;
        self.resolve_wall(shifted_wall, instant.pacific_offset_millis)
    }

    /// return the already reviewed displayed year
    fn year(&self, instant: &Self::Instant) -> i32 {
        instant.date.year()
    }

    /// preserve JavaScript's integer-millisecond timestamp in seconds
    fn epoch_seconds(&self, instant: &Self::Instant) -> f64 {
        instant.utc_millis as f64 / MILLIS_PER_SECOND as f64
    }

    /// compare source DateTimes by their exact UTC instant
    fn compare(&self, left: &Self::Instant, right: &Self::Instant) -> Ordering {
        left.utc_millis.cmp(&right.utc_millis)
    }
}

/// render the reviewed four-digit Pacific years admitted by the transition table
fn format_iso_date(date: ForecastLocalDate) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

#[cfg(test)]
#[path = "forecast_backtest_cli_calendar_tests.rs"]
mod tests;
