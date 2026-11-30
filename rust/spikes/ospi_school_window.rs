//! Clock and civil-time planning for the school-break intent machine.
//! Offset lookup is explicit, not a bundled or ambient time database.

use ospi_school_breaks::{self as school, Date};
use ospi_school_job::{DayBounds, PacificCalendar, Window};

const DAY_MS: i64 = 86_400_000;
pub const DATE_CLIP_MS: u64 = 8_640_000_000_000_000;
const UNIX_EPOCH_ORDINAL: i64 = 719_162;
const GREGORIAN_ERA: i64 = 146_097;
const PACIFIC: Zone<'static> = Zone::Named("America/Los_Angeles");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Zone<'a> {
    Named(&'a str),
    FixedSeconds(i32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Zoned<'a> {
    pub millis: i64,
    pub zone: Zone<'a>,
}

// provide second-precision offsets from the named database without process-local substitution
pub trait OffsetSource {
    fn offset_seconds(&self, zone: &str, instant_ms: i64) -> Option<i32>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    DateLimit,
    MissingOffset,
    InvalidOffset,
    InvalidSchoolYear,
    YearLimit,
    NonAdvancingYear,
    Allocation,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Prepared {
    pub window: Window,
    pub years: Vec<i32>,
}

#[derive(Clone, Copy)]
struct Local {
    instant: i64,
    date: Date,
    day_millis: i64,
    offset_seconds: i32,
}

pub struct Calendar<'a, S: OffsetSource> {
    source: &'a S,
    pacific_today: Local,
    pacific_offset_hint: i32,
}

// check the reference datetime's representable millisecond envelope
fn check_millis(ms: i64) -> Result<i64, Error> {
    // reject invalid intermediates before converting them into civil fields
    if ms.unsigned_abs() > DATE_CLIP_MS {
        return Err(Error::DateLimit);
    }
    Ok(ms)
}

// validate the shared civil date before reducing it to a day index
fn ordinal(date: Date) -> Result<i64, Error> {
    date.civil_ordinal().ok_or(Error::DateLimit)
}

// convert a bounded absolute day back to a proleptic gregorian date
pub fn date_from_ordinal(value: i64) -> Result<Date, Error> {
    let era = value.div_euclid(GREGORIAN_ERA);
    let day = value.rem_euclid(GREGORIAN_ERA);
    // leap corrections contribute less than a year inside a 400-year era
    let mut year =
        i32::try_from(era * 400 + (day / 365).min(399) + 1).map_err(|_| Error::DateLimit)?;
    // dividing by 365 can overestimate the year by one but cannot underestimate it
    if value
        < ordinal(Date {
            year,
            month: 1,
            day: 1,
        })?
    {
        year = year.checked_sub(1).ok_or(Error::DateLimit)?;
    }
    let mut day = value
        - ordinal(Date {
            year,
            month: 1,
            day: 1,
        })?;
    // scan the small set of civil months using the same leap rules as extraction
    for month in 1..=12 {
        let len = i64::from(Date::month_length(year, month).ok_or(Error::DateLimit)?);
        if day < len {
            let day = u8::try_from(day + 1).map_err(|_| Error::DateLimit)?;
            return Date::new(year, month, day).ok_or(Error::DateLimit);
        }
        day -= len;
    }
    Err(Error::DateLimit)
}

// read the explicit named zone or treat a supplied fixed offset as constant
fn offset(source: &impl OffsetSource, zone: Zone<'_>, at: i64) -> Result<i32, Error> {
    check_millis(at)?;
    match zone {
        Zone::FixedSeconds(seconds) => Ok(seconds),
        Zone::Named(name) => {
            let seconds = source
                .offset_seconds(name, at)
                .ok_or(Error::MissingOffset)?;
            // a named system timezone cannot be replaced by an arbitrary multi-day offset
            if seconds.unsigned_abs() > 86_400 {
                return Err(Error::InvalidOffset);
            }
            Ok(seconds)
        }
    }
}

// convert an instant with a resolved offset into local civil fields
fn local(instant: i64, offset_seconds: i32) -> Result<Local, Error> {
    let instant = check_millis(instant)?;
    let wall = check_millis(instant + i64::from(offset_seconds) * 1000)?;
    Ok(Local {
        instant,
        date: date_from_ordinal(wall.div_euclid(DAY_MS) + UNIX_EPOCH_ORDINAL)?,
        day_millis: wall.rem_euclid(DAY_MS),
        offset_seconds,
    })
}

// interpret an epoch value in its declared zone
fn at(source: &impl OffsetSource, value: Zoned<'_>) -> Result<Local, Error> {
    local(value.millis, offset(source, value.zone, value.millis)?)
}

// project an instant in its declared zone without sampling ambient time
pub fn civil_date_at(source: &impl OffsetSource, value: Zoned<'_>) -> Result<Date, Error> {
    Ok(at(source, value)?.date)
}

// honor the prior offset for an ambiguous time and move forward across gaps
fn from_wall(
    source: &impl OffsetSource,
    zone: Zone<'_>,
    date: Date,
    day_millis: i64,
    hint: i32,
) -> Result<Local, Error> {
    let wall = check_millis(
        (ordinal(date)? - UNIX_EPOCH_ORDINAL)
            .checked_mul(DAY_MS)
            .and_then(|day| day.checked_add(day_millis))
            .ok_or(Error::DateLimit)?,
    )?;
    let guess = wall - i64::from(hint) * 1000;
    let first = offset(source, zone, guess)?;
    // preserve the prior offset when its translated instant is consistent
    if hint == first {
        return local(guess, first);
    }
    let adjusted = wall - i64::from(first) * 1000;
    let second = offset(source, zone, adjusted)?;
    // a consistent correction selects a valid instant with the intended fields
    if first == second {
        return local(adjusted, first);
    }
    // the pinned offset rule resolves a nonexistent wall time after the jump
    local(
        wall - i64::from(first.min(second)) * 1000,
        first.max(second),
    )
}

// interpret a civil clock using the reference instant's offset to resolve folds
pub fn resolve_wall(
    source: &impl OffsetSource,
    zone: Zone<'_>,
    date: Date,
    clock_ms: i64,
    reference_ms: i64,
) -> Result<i64, Error> {
    // admit a rollover at exactly 24:00 and reject larger offsets from midnight
    if !(0..=DAY_MS).contains(&clock_ms) {
        return Err(Error::DateLimit);
    }
    let hint = offset(source, zone, reference_ms)?;
    Ok(from_wall(source, zone, date, clock_ms, hint)?.instant)
}

// move to a target civil month and preserve the prior offset and clock
fn clamped_month(
    source: &impl OffsetSource,
    zone: Zone<'_>,
    value: Local,
    year: i32,
    month: u8,
) -> Result<Local, Error> {
    let day = value
        .date
        .day
        .min(Date::month_length(year, month).ok_or(Error::DateLimit)?);
    let date = Date::new(year, month, day).ok_or(Error::DateLimit)?;
    from_wall(source, zone, date, value.day_millis, value.offset_seconds)
}

// shift calendar years using the same clamping rules as calendar months
fn plus_years(
    source: &impl OffsetSource,
    zone: Zone<'_>,
    value: Local,
    by: i32,
) -> Result<Local, Error> {
    let year = value.date.year.checked_add(by).ok_or(Error::DateLimit)?;
    clamped_month(source, zone, value, year, value.date.month)
}

// shift calendar months with euclidean division across year zero
fn plus_months(
    source: &impl OffsetSource,
    zone: Zone<'_>,
    value: Local,
    by: i32,
) -> Result<Local, Error> {
    let months = i64::from(value.date.year) * 12 + i64::from(value.date.month) - 1 + i64::from(by);
    let year = i32::try_from(months.div_euclid(12)).map_err(|_| Error::DateLimit)?;
    let month = u8::try_from(months.rem_euclid(12) + 1).map_err(|_| Error::DateLimit)?;
    clamped_month(source, zone, value, year, month)
}

// floor a local day with the existing offset as preference
fn start_of_day(source: &impl OffsetSource, zone: Zone<'_>, value: Local) -> Result<Local, Error> {
    from_wall(source, zone, value.date, 0, value.offset_seconds)
}

impl<'a, S: OffsetSource> Calendar<'a, S> {
    // bind one wall-clock sample for default endpoints and pacific civil dates
    pub fn new(source: &'a S, now_ms: i64) -> Result<Self, Error> {
        let now = at(
            source,
            Zoned {
                millis: now_ms,
                zone: PACIFIC,
            },
        )?;
        Ok(Self {
            source,
            pacific_today: start_of_day(source, PACIFIC, now)?,
            pacific_offset_hint: now.offset_seconds,
        })
    }

    // expose checked calendar-year addition for the same offset rules as window planning
    pub fn shift_years(&self, input: Zoned<'_>, by: i32) -> Result<i64, Error> {
        Ok(plus_years(self.source, input.zone, at(self.source, input)?, by)?.instant)
    }

    // expose checked calendar-month addition for other job windows
    pub fn shift_months(&self, input: Zoned<'_>, by: i32) -> Result<i64, Error> {
        Ok(plus_months(self.source, input.zone, at(self.source, input)?, by)?.instant)
    }

    // keep the instant and zone of the single sampled pacific day
    pub fn pacific_midnight(&self) -> Zoned<'static> {
        Zoned {
            millis: self.pacific_today.instant,
            zone: PACIFIC,
        }
    }

    // project an already resolved instant in its original timezone
    pub fn civil_date(&self, input: Zoned<'_>) -> Result<Date, Error> {
        civil_date_at(self.source, input)
    }

    // prepare the original absolute window and sorted school-year sequence
    pub fn resolve(
        &self,
        from: Option<Zoned<'_>>,
        to: Option<Zoned<'_>>,
        max_years: usize,
    ) -> Result<Prepared, Error> {
        let (from, from_zone) = match from {
            Some(from) => (at(self.source, from)?, from.zone),
            None => (
                plus_years(self.source, PACIFIC, self.pacific_today, -1)?,
                PACIFIC,
            ),
        };
        let to = match to {
            Some(to) => at(self.source, to)?.instant,
            None => plus_years(self.source, PACIFIC, self.pacific_today, 2)?.instant,
        };
        // shift the actual from-time before finding january in the resulting local year
        let previous = plus_years(self.source, from_zone, from, -1)?;
        let january = Date {
            year: previous.date.year,
            month: 1,
            day: 1,
        };
        let mut cursor = from_wall(self.source, from_zone, january, 0, previous.offset_seconds)?;
        let mut years = Vec::new();
        // include jan first exactly at to and keep comparisons in epoch milliseconds
        while cursor.instant <= to {
            // only complete school years can be passed to the downstream job machine
            if !school::complete_year(cursor.date.year) {
                return Err(Error::InvalidSchoolYear);
            }
            if years.len() == max_years {
                return Err(Error::YearLimit);
            }
            years.try_reserve(1).map_err(|_| Error::Allocation)?;
            years.push(cursor.date.year);
            let next = plus_years(self.source, from_zone, cursor, 1)?;
            // an inconsistent provider must not trap the calendar loop
            if next.instant <= cursor.instant || next.date.year <= cursor.date.year {
                return Err(Error::NonAdvancingYear);
            }
            cursor = next;
        }
        Ok(Prepared {
            window: Window {
                from_ms: from.instant,
                to_ms: to,
            },
            years,
        })
    }

    // reproduce construction of a parsed pacific date followed by start and end of day
    fn pacific_day(&self, date: Date) -> Result<DayBounds, Error> {
        let value = from_wall(self.source, PACIFIC, date, 0, self.pacific_offset_hint)?;
        let start = start_of_day(self.source, PACIFIC, value)?;
        let next_date = date_from_ordinal(ordinal(start.date)? + 1)?;
        let next = from_wall(
            self.source,
            PACIFIC,
            next_date,
            start.day_millis,
            start.offset_seconds,
        )?;
        let end = check_millis(start_of_day(self.source, PACIFIC, next)?.instant - 1)?;
        // refuse reversed output from a malformed fixture or provider
        if end < start.instant {
            return Err(Error::DateLimit);
        }
        Ok(DayBounds {
            start_ms: start.instant,
            end_ms: end,
        })
    }
}

impl<S: OffsetSource> PacificCalendar for Calendar<'_, S> {
    // supply the existing calendar boundary without adopting a production zone resolver
    fn day(&self, date: Date) -> Option<DayBounds> {
        self.pacific_day(date).ok()
    }
}

#[cfg(test)]
#[path = "ospi_school_window_tests.rs"]
mod tests;
