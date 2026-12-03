//! index historical forecast crossings by checked server-local hour

use std::{array, collections::BTreeSet, vec::Vec};

use crate::contract::Crossing;

const HOURS_PER_DAY: usize = 24;
const COMPARABLE_HOUR_DISTANCE: u8 = 2;
const HOLIDAY_WINDOW_DAYS: i8 = 2;

/// retain one validated proleptic Gregorian local date
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ForecastLocalDate {
    day: u8,
    month: u8,
    year: i32,
}

impl ForecastLocalDate {
    /// construct one real Gregorian date
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        valid_calendar_date(year, month, day)?;
        Some(Self { day, month, year })
    }

    /// return the signed calendar year
    pub const fn year(self) -> i32 {
        self.year
    }

    /// return the one-based calendar month
    pub const fn month(self) -> u8 {
        self.month
    }

    /// return the one-based calendar day
    pub const fn day(self) -> u8 {
        self.day
    }
}

/// retain only calendar fields used by the TypeScript comparison
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastLocalCalendar {
    date: ForecastLocalDate,
    hour: u8,
    weekday: u8,
}

impl ForecastLocalCalendar {
    /// construct checked local fields after a server-local projection
    pub fn new(year: i32, month: u8, day: u8, hour: u8) -> Option<Self> {
        // reject a field no local clock can produce
        if hour >= HOURS_PER_DAY as u8 {
            return None;
        }
        let date = ForecastLocalDate::new(year, month, day)?;
        let weekday = iso_weekday(days_from_civil(year, month, day));
        Some(Self {
            date,
            hour,
            weekday,
        })
    }

    /// return the projected Gregorian date
    pub const fn date(self) -> ForecastLocalDate {
        self.date
    }

    /// return the projected zero-based local hour
    pub const fn hour(self) -> u8 {
        self.hour
    }

    /// return the projected ISO weekday
    pub const fn weekday(self) -> u8 {
        self.weekday
    }
}

/// project instants and local-day shifts through one server-local authority
pub trait ForecastLocalCalendarProjection {
    type Error;
    type Identity: Clone + Eq;

    /// identify the exact zone configuration used for every projection
    fn identity(&self) -> Self::Identity;

    /// project one Luxon-compatible epoch millisecond or report an invalid DateTime
    fn project_local_millis(
        &mut self,
        epoch_millis: f64,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error>;

    /// apply Luxon's local calendar-day shift through the same zone authority
    fn shift_local_days(
        &mut self,
        epoch_millis: f64,
        days: i8,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error>;
}

/// distinguish a projection failure from mixing calendar authorities
#[derive(Debug, Eq, PartialEq)]
pub enum ForecastHistoricalCandidatesError<E> {
    Projection(E),
    ProjectionIdentityMismatch,
}

/// retain the rounded Luxon timestamp beside its checked local projection
#[derive(Clone, Copy, Debug, PartialEq)]
struct ProjectedLocalInstant {
    epoch_millis: f64,
    local: ForecastLocalCalendar,
}

/// retain one accepted source occurrence and its precomputed calendar flags
struct HistoricalCrossingCandidate<'a> {
    crossing: &'a Crossing,
    is_holiday: bool,
    is_holiday_window: bool,
    local: Option<ForecastLocalCalendar>,
}

/// preserve candidate order while indexing valid local hours
pub struct HistoricalCrossingCandidates<'a, 'h, I> {
    buckets: [Vec<usize>; HOURS_PER_DAY],
    entries: Vec<HistoricalCrossingCandidate<'a>>,
    holidays: &'h BTreeSet<ForecastLocalDate>,
    projection_identity: I,
}

impl<'a, I> HistoricalCrossingCandidates<'a, '_, I> {
    /// return the exact filtered candidate count
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// report whether every source occurrence was filtered
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// iterate accepted crossings in original occurrence order
    pub fn crossings(&self) -> impl Iterator<Item = &'a Crossing> + '_ {
        self.entries.iter().map(|entry| entry.crossing)
    }
}

/// precompute historical candidates and their stable hour index
pub fn get_historical_crossing_candidates<'a, 'h, P>(
    crossings: &'a [Crossing],
    now_epoch_seconds: f64,
    holidays: &'h BTreeSet<ForecastLocalDate>,
    projection: &mut P,
) -> Result<
    HistoricalCrossingCandidates<'a, 'h, P::Identity>,
    ForecastHistoricalCandidatesError<P::Error>,
>
where
    P: ForecastLocalCalendarProjection,
{
    let projection_identity = projection.identity();
    let now_local = project_checked(projection, now_epoch_seconds)
        .map_err(ForecastHistoricalCandidatesError::Projection)?;
    let mut candidates = HistoricalCrossingCandidates {
        buckets: array::from_fn(|_| Vec::new()),
        entries: Vec::with_capacity(crossings.len()),
        holidays,
        projection_identity,
    };
    // project every row before applying the original filter order
    for crossing in crossings {
        let local = project_checked(projection, crossing.departure_time)
            .map_err(ForecastHistoricalCandidatesError::Projection)?;
        // precompute holiday fields before the later filter like the source map
        let (is_holiday, is_holiday_window) = match local {
            Some(instant) => holiday_flags(instant, holidays, projection)
                .map_err(ForecastHistoricalCandidatesError::Projection)?,
            None => (false, false),
        };
        // retain Luxon's invalid comparison behavior
        let future_or_equal = match (local, now_local) {
            (Some(candidate), Some(now)) => candidate.epoch_millis >= now.epoch_millis,
            _ => false,
        };
        // compare the same rounded millisecond values as Luxon DateTime
        if future_or_equal {
            continue;
        }
        // cancellation filtering follows the future comparison
        if crossing.is_cancelled {
            continue;
        }
        let entry_index = candidates.entries.len();
        candidates.entries.push(HistoricalCrossingCandidate {
            crossing,
            is_holiday,
            is_holiday_window,
            local: local.map(|instant| instant.local),
        });
        // invalid DateTimes remain candidates but can never enter a comparable hour
        if let Some(instant) = local {
            candidates.buckets[usize::from(instant.local.hour)].push(entry_index);
        }
    }
    Ok(candidates)
}

/// select comparable occurrences without rescanning unrelated hours
pub fn get_comparable_crossings_from_candidates<'a, P>(
    target_epoch_seconds: f64,
    candidates: &HistoricalCrossingCandidates<'a, '_, P::Identity>,
    projection: &mut P,
) -> Result<Vec<&'a Crossing>, ForecastHistoricalCandidatesError<P::Error>>
where
    P: ForecastLocalCalendarProjection,
{
    // one index cannot be interpreted through a different local zone
    if projection.identity() != candidates.projection_identity {
        return Err(ForecastHistoricalCandidatesError::ProjectionIdentityMismatch);
    }
    let Some(target) = project_checked(projection, target_epoch_seconds)
        .map_err(ForecastHistoricalCandidatesError::Projection)?
    else {
        return Ok(Vec::new());
    };
    let (target_is_holiday, target_is_holiday_window) =
        holiday_flags(target, candidates.holidays, projection)
            .map_err(ForecastHistoricalCandidatesError::Projection)?;
    let first_hour = target.local.hour.saturating_sub(COMPARABLE_HOUR_DISTANCE);
    let last_hour = target
        .local
        .hour
        .saturating_add(COMPARABLE_HOUR_DISTANCE)
        .min((HOURS_PER_DAY - 1) as u8);
    let bucket_count = usize::from(last_hour - first_hour + 1);
    let mut hours = [0_u8; 5];
    let mut cursors = [0_usize; 5];
    // identify only the non-wrapping nearby hour buckets
    for (position, hour) in hours.iter_mut().enumerate().take(bucket_count) {
        *hour = first_hour + u8::try_from(position).expect("five buckets fit u8");
    }
    let mut comparable = Vec::new();
    // merge at most five ordered bucket lists by original entry position
    loop {
        let mut selected: Option<(usize, usize)> = None;
        // select the earliest remaining occurrence across nearby hours
        for position in 0..bucket_count {
            let bucket = &candidates.buckets[usize::from(hours[position])];
            let Some(&entry_index) = bucket.get(cursors[position]) else {
                continue;
            };
            // retain the lower original position across distinct hours
            if selected.is_none_or(|(selected_index, _)| entry_index < selected_index) {
                selected = Some((entry_index, position));
            }
        }
        let Some((entry_index, position)) = selected else {
            break;
        };
        cursors[position] += 1;
        let entry = &candidates.entries[entry_index];
        let local = entry
            .local
            .expect("only valid local projections enter hour buckets");
        // holiday classes match broadly before the ordinary weekday fallback
        if target_is_holiday && entry.is_holiday
            || target_is_holiday_window && entry.is_holiday_window
            || local.weekday == target.local.weekday
        {
            comparable.push(entry.crossing);
        }
    }
    Ok(comparable)
}

/// project seconds through Luxon's binary64 millisecond multiplication
fn project_checked<P: ForecastLocalCalendarProjection>(
    projection: &mut P,
    epoch_seconds: f64,
) -> Result<Option<ProjectedLocalInstant>, P::Error> {
    // nonfinite TypeScript numbers create invalid Luxon values
    if !epoch_seconds.is_finite() {
        return Ok(None);
    }
    let epoch_millis = epoch_seconds * 1_000.0;
    // multiplication can leave Luxon's representable numeric domain
    if !epoch_millis.is_finite() {
        return Ok(None);
    }
    projection.project_local_millis(epoch_millis).map(|local| {
        local.map(|local| ProjectedLocalInstant {
            epoch_millis,
            local,
        })
    })
}

/// precompute exact-date and two-day-window membership
fn holiday_flags<P: ForecastLocalCalendarProjection>(
    instant: ProjectedLocalInstant,
    holidays: &BTreeSet<ForecastLocalDate>,
    projection: &mut P,
) -> Result<(bool, bool), P::Error> {
    let is_holiday = holidays.contains(&instant.local.date);
    let mut is_holiday_window = false;
    // delegate the same inclusive local-day shifts to the zone authority
    for offset in -HOLIDAY_WINDOW_DAYS..=HOLIDAY_WINDOW_DAYS {
        let shifted = projection.shift_local_days(instant.epoch_millis, offset)?;
        // an invalid shifted DateTime cannot name a holiday
        if shifted.is_some_and(|calendar| holidays.contains(&calendar.date)) {
            is_holiday_window = true;
            break;
        }
    }
    Ok((is_holiday, is_holiday_window))
}

/// validate one Gregorian coordinate and return its epoch day
fn valid_calendar_date(year: i32, month: u8, day: u8) -> Option<i64> {
    // choose the Gregorian month length
    let maximum = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_gregorian_leap_year(year) => 29,
        2 => 28,
        _ => return None,
    };
    // calendar days are one-based and bounded by their month
    if day == 0 || day > maximum {
        return None;
    }
    Some(days_from_civil(year, month, day))
}

/// apply proleptic Gregorian leap-year rules
fn is_gregorian_leap_year(year: i32) -> bool {
    year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0)
}

/// convert one Gregorian coordinate to Unix epoch days
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let year = i64::from(year);
    let adjusted_year = year - i64::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    let adjusted_month = i64::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * adjusted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// return one ISO weekday where Monday is one
fn iso_weekday(epoch_day: i64) -> u8 {
    u8::try_from((epoch_day + 3).rem_euclid(7) + 1).expect("weekday range")
}
