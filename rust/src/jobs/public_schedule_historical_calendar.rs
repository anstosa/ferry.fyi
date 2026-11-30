//! Resolve completed public schedule service days at the source Pacific 03:00 boundary.

use super::{
    forecast_public_named_zone::PublicForecastNamedZones,
    forecast_public_readiness::{
        ForecastPublicReadinessError, resolve_public_iso_pacific_instant,
        resolve_public_pacific_wall_millis,
    },
};

const MILLIS_PER_SECOND: i64 = 1_000;
const MILLIS_PER_DAY: i64 = 86_400 * MILLIS_PER_SECOND;
const SERVICE_DAY_START_MILLIS: i64 = 3 * 3_600 * MILLIS_PER_SECOND;

/// Retain the half-open historical crossing interval used by the PostgreSQL query.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PublicScheduleHistoricalBounds {
    pub from_seconds: f64,
    pub to_seconds: f64,
}

/// Return the exact Pacific service-day interval only after its 03:00 end has elapsed.
pub fn completed_public_schedule_day(
    date: &str,
    now_milliseconds: f64,
    named_zones: &mut impl PublicForecastNamedZones,
) -> Result<Option<PublicScheduleHistoricalBounds>, ForecastPublicReadinessError> {
    let Some(parsed) = resolve_public_iso_pacific_instant(date, now_milliseconds, named_zones)?
    else {
        return Ok(None);
    };
    let displayed_millis = parsed.utc_millis + parsed.pacific_offset_millis;
    let local_day = displayed_millis.div_euclid(MILLIS_PER_DAY);
    let Some(from_wall) = local_day
        .checked_mul(MILLIS_PER_DAY)
        .and_then(|value| value.checked_add(SERVICE_DAY_START_MILLIS))
    else {
        return Ok(None);
    };
    // DateTime.set starts with the parsed object's currently displayed offset
    let Some(from) = resolve_public_pacific_wall_millis(from_wall, parsed.pacific_offset_millis)?
    else {
        return Ok(None);
    };
    let Some(to_wall) = local_day
        .checked_add(1)
        .and_then(|value| value.checked_mul(MILLIS_PER_DAY))
        .and_then(|value| value.checked_add(SERVICE_DAY_START_MILLIS))
    else {
        return Ok(None);
    };
    // plus one local day begins with the service-day start's offset across DST changes
    let Some(to) = resolve_public_pacific_wall_millis(to_wall, from.pacific_offset_millis)? else {
        return Ok(None);
    };
    // the source comparison is inclusive at the exact end instant
    if to.utc_millis as f64 > now_milliseconds {
        return Ok(None);
    }
    Ok(Some(PublicScheduleHistoricalBounds {
        from_seconds: from.utc_millis as f64 / MILLIS_PER_SECOND as f64,
        to_seconds: to.utc_millis as f64 / MILLIS_PER_SECOND as f64,
    }))
}

#[cfg(test)]
#[path = "public_schedule_historical_calendar_tests.rs"]
mod tests;
