//! Collect source-ordered holiday provider years through one explicit calendar authority.

use crate::{
    contract::{Crossing, Schedule},
    jobs::forecast_historical_candidates::ForecastLocalCalendarProjection,
};

/// Preserve JavaScript `Set<number>` identity for valid years and its single NaN key.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ForecastHolidayYear {
    Calendar(i32),
    Invalid,
}

/// Identify the source collection whose timestamp was being observed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastHolidayYearSource {
    ScheduleSlot,
    HistoricalCrossing,
}

/// Preserve projection failures and calendar-authority changes at their exact occurrence.
#[derive(Debug, Eq, PartialEq)]
pub enum ForecastHolidayYearsError<E> {
    Projection {
        source: ForecastHolidayYearSource,
        index: usize,
        error: E,
    },
    ProjectionIdentityMismatch {
        source: ForecastHolidayYearSource,
        index: usize,
    },
}

/// Collect schedule years before crossing years with JavaScript Set insertion semantics.
pub fn collect_forecast_holiday_years<L>(
    schedule: &Schedule,
    crossings: &[Crossing],
    projection: &mut L,
) -> Result<Vec<ForecastHolidayYear>, ForecastHolidayYearsError<L::Error>>
where
    L: ForecastLocalCalendarProjection,
{
    collect_forecast_holiday_years_for_times(
        schedule.slots.iter().map(|slot| slot.time),
        crossings,
        projection,
    )
}

/// Collect the same years from a zero-copy source-order schedule-time projection.
pub fn collect_forecast_holiday_years_for_times<L>(
    slot_times: impl IntoIterator<Item = f64>,
    crossings: &[Crossing],
    projection: &mut L,
) -> Result<Vec<ForecastHolidayYear>, ForecastHolidayYearsError<L::Error>>
where
    L: ForecastLocalCalendarProjection,
{
    let identity = projection.identity();
    let mut years = Vec::new();
    // source schedule slots establish the first insertion positions
    for (index, slot_time) in slot_times.into_iter().enumerate() {
        let year = observe_year(
            slot_time,
            ForecastHolidayYearSource::ScheduleSlot,
            index,
            &identity,
            projection,
        )?;
        // JavaScript Set retains only the first equal year or NaN
        if !years.contains(&year) {
            years.push(year);
        }
    }
    // historical crossings append only years not already seen in the slots
    for (index, crossing) in crossings.iter().enumerate() {
        let year = observe_year(
            crossing.departure_time,
            ForecastHolidayYearSource::HistoricalCrossing,
            index,
            &identity,
            projection,
        )?;
        // preserve the first source occurrence across both collections
        if !years.contains(&year) {
            years.push(year);
        }
    }
    Ok(years)
}

/// Project one source timestamp without filtering Luxon's invalid-year observation.
fn observe_year<L>(
    epoch_seconds: f64,
    source: ForecastHolidayYearSource,
    index: usize,
    identity: &L::Identity,
    projection: &mut L,
) -> Result<ForecastHolidayYear, ForecastHolidayYearsError<L::Error>>
where
    L: ForecastLocalCalendarProjection,
{
    let local = projection
        .project_local_millis(epoch_seconds * 1000.0)
        .map_err(|error| ForecastHolidayYearsError::Projection {
            source,
            index,
            error,
        })?;
    // one collection cannot combine observations from two calendar authorities
    if projection.identity() != *identity {
        return Err(ForecastHolidayYearsError::ProjectionIdentityMismatch { source, index });
    }
    Ok(local.map_or(ForecastHolidayYear::Invalid, |value| {
        ForecastHolidayYear::Calendar(value.date().year())
    }))
}

#[cfg(test)]
#[path = "forecast_holiday_years_tests.rs"]
mod tests;
