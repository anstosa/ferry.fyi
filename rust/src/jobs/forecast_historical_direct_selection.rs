//! select raw historical crossings through one held local-calendar authority

use std::collections::BTreeSet;

use crate::{
    contract::Crossing,
    jobs::{
        forecast_historical_candidates::{
            ForecastLocalCalendar, ForecastLocalCalendarProjection, ForecastLocalDate,
        },
        forecast_historical_sample_preparation::ForecastHistoricalCrossing,
    },
};

const COMPARABLE_HOUR_DISTANCE: u8 = 2;
const HOLIDAY_WINDOW_DAYS: i8 = 2;

/// Retain one accepted crossing with its original raw occurrence position.
#[derive(Clone, Copy, Debug)]
pub struct ForecastHistoricalDirectSelection<'a, T: ?Sized> {
    crossing: &'a T,
    position: usize,
}

impl<'a, T: ?Sized> ForecastHistoricalDirectSelection<'a, T> {
    /// Return the exact borrowed source occurrence.
    pub const fn crossing(&self) -> &'a T {
        self.crossing
    }

    /// Return the occurrence position before any selection.
    pub const fn position(&self) -> usize {
        self.position
    }
}

/// Expose only the two fields consulted by direct historical selection.
pub trait ForecastHistoricalSelectionCrossing {
    /// Return the source departure instant.
    fn departure_time(&self) -> f64;
    /// Report the source cancellation flag.
    fn is_cancelled(&self) -> bool;
}

impl ForecastHistoricalSelectionCrossing for Crossing {
    /// Return the full schedule crossing departure instant.
    fn departure_time(&self) -> f64 {
        self.departure_time
    }

    /// Report the full schedule crossing cancellation flag.
    fn is_cancelled(&self) -> bool {
        self.is_cancelled
    }
}

impl ForecastHistoricalSelectionCrossing for ForecastHistoricalCrossing<'_> {
    /// Return the reduced historical crossing departure instant.
    fn departure_time(&self) -> f64 {
        self.departure_time
    }

    /// Report the reduced historical crossing cancellation flag.
    fn is_cancelled(&self) -> bool {
        self.is_cancelled
    }
}

/// Distinguish calendar failures from a replaced local authority.
#[derive(Debug, Eq, PartialEq)]
pub enum ForecastHistoricalDirectSelectionError<E> {
    Projection(E),
    ProjectionIdentityMismatch,
}

/// Hold one Luxon-compatible instant and its optional checked local fields.
#[derive(Clone, Copy)]
struct ProjectedLocalInstant {
    epoch_millis: f64,
    local: Option<ForecastLocalCalendar>,
}

/// Select raw crossings in source order without coalescing equal occurrences.
pub fn select_comparable_historical_crossings<'a, C, P, T>(
    target_epoch_seconds: f64,
    crossings: C,
    now_epoch_seconds: f64,
    holidays: &BTreeSet<ForecastLocalDate>,
    projection: &mut P,
) -> Result<
    Vec<ForecastHistoricalDirectSelection<'a, T>>,
    ForecastHistoricalDirectSelectionError<P::Error>,
>
where
    C: IntoIterator<Item = &'a T>,
    P: ForecastLocalCalendarProjection,
    T: ForecastHistoricalSelectionCrossing + 'a,
{
    let mut crossings = crossings.into_iter().enumerate().peekable();
    // an empty raw stream never invokes the source predicate or calendar port
    if crossings.peek().is_none() {
        return Ok(Vec::new());
    }
    let projection_identity = projection.identity();
    let target = project_local(target_epoch_seconds, projection)?;
    let now = project_local(now_epoch_seconds, projection)?;
    let mut selected = Vec::new();
    // the source filter visits every raw occurrence exactly once in input order
    for (position, crossing) in crossings {
        let crossing_time = project_local(crossing.departure_time(), projection)?;
        // invalid DateTimes compare false while equal and future values stop first
        if crossing_time.epoch_millis >= now.epoch_millis {
            continue;
        }
        // cancellation follows the future guard without calendar classification
        if crossing.is_cancelled() {
            continue;
        }
        let hour_distance = crossing_time
            .local
            .zip(target.local)
            .map(|(crossing, target)| crossing.hour().abs_diff(target.hour()));
        // local hours use ordinary nonwrapping numeric distance
        if hour_distance.is_some_and(|distance| distance > COMPARABLE_HOUR_DISTANCE) {
            continue;
        }
        let target_is_holiday = is_holiday_date(target, holidays);
        let crossing_is_holiday = is_holiday_date(crossing_time, holidays);
        // exact holiday dates return before either window performs a shift
        if target_is_holiday && crossing_is_holiday {
            selected.push(ForecastHistoricalDirectSelection { crossing, position });
            continue;
        }
        let target_is_holiday_window = is_holiday_window_date(target, holidays, projection)?;
        let crossing_is_holiday_window =
            is_holiday_window_date(crossing_time, holidays, projection)?;
        // window matches precede the ordinary ISO weekday comparison
        if target_is_holiday_window && crossing_is_holiday_window
            || crossing_time
                .local
                .zip(target.local)
                .is_some_and(|(crossing, target)| crossing.weekday() == target.weekday())
        {
            selected.push(ForecastHistoricalDirectSelection { crossing, position });
        }
    }
    // reject an authority replaced after the last observed calendar operation
    ensure_projection_identity(&projection_identity, projection)?;
    Ok(selected)
}

/// Project one source number while preserving invalid comparison behavior.
fn project_local<P: ForecastLocalCalendarProjection>(
    epoch_seconds: f64,
    projection: &mut P,
) -> Result<ProjectedLocalInstant, ForecastHistoricalDirectSelectionError<P::Error>> {
    let epoch_millis = epoch_seconds * 1_000.0;
    // nonfinite inputs become invalid without asking the zone for local fields
    if !epoch_millis.is_finite() {
        return Ok(ProjectedLocalInstant {
            epoch_millis: f64::NAN,
            local: None,
        });
    }
    let local = projection
        .project_local_millis(epoch_millis)
        .map_err(ForecastHistoricalDirectSelectionError::Projection)?;
    Ok(ProjectedLocalInstant {
        epoch_millis: if local.is_some() {
            epoch_millis
        } else {
            f64::NAN
        },
        local,
    })
}

/// Test exact local-date holiday membership without any calendar shift.
fn is_holiday_date(instant: ProjectedLocalInstant, holidays: &BTreeSet<ForecastLocalDate>) -> bool {
    instant
        .local
        .is_some_and(|local| holidays.contains(&local.date()))
}

/// Scan the inclusive local two-day window in source offset order.
fn is_holiday_window_date<P: ForecastLocalCalendarProjection>(
    instant: ProjectedLocalInstant,
    holidays: &BTreeSet<ForecastLocalDate>,
    projection: &mut P,
) -> Result<bool, ForecastHistoricalDirectSelectionError<P::Error>> {
    // Luxon propagates an invalid DateTime without consulting its zone
    if instant.local.is_none() {
        return Ok(false);
    }
    // each side stops independently at its first matching shifted date
    for offset in -HOLIDAY_WINDOW_DAYS..=HOLIDAY_WINDOW_DAYS {
        let shifted = projection
            .shift_local_days(instant.epoch_millis, offset)
            .map_err(ForecastHistoricalDirectSelectionError::Projection)?;
        // a valid matching shift completes only this instant's window scan
        if shifted.is_some_and(|local| holidays.contains(&local.date())) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Refuse calendar results observed across different authority identities.
fn ensure_projection_identity<P: ForecastLocalCalendarProjection>(
    projection_identity: &P::Identity,
    projection: &P,
) -> Result<(), ForecastHistoricalDirectSelectionError<P::Error>> {
    // identity changes invalidate every result accumulated by this selection
    if !projection.identity().eq(projection_identity) {
        return Err(ForecastHistoricalDirectSelectionError::ProjectionIdentityMismatch);
    }
    Ok(())
}

#[cfg(test)]
#[path = "forecast_historical_direct_selection_tests.rs"]
mod tests;
