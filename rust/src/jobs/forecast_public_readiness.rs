//! Decide whether one public schedule needs its exact forecast refresh.

use super::{
    forecast_exact_async_custody::ExactForecastLiveSchedule,
    forecast_local_calendar::{ForecastCalendarEvidenceError, LUXON_MAX_MILLIS},
    forecast_public_iso_syntax::{
        PublicForecastIso, PublicForecastIsoZone, parse_public_forecast_iso, public_iso_unix_day,
    },
    forecast_public_named_zone::{
        MAX_IANA_OFFSET_SECONDS, PACIFIC_OFFSET_BOUNDS_SECONDS, PublicForecastNamedZoneError,
        PublicForecastNamedZones, ReviewedPublicForecastNamedZones,
        public_service_date_pacific_offset, reviewed_public_pacific_offset,
    },
};

const SECOND_MILLIS: i64 = 1_000;
const DAY_MILLIS: i64 = 86_400 * SECOND_MILLIS;
const TIME_CLIP: i64 = LUXON_MAX_MILLIS as i64;
const PACIFIC_OFFSETS: (i64, i64) = (
    PACIFIC_OFFSET_BOUNDS_SECONDS.0 as i64 * SECOND_MILLIS,
    PACIFIC_OFFSET_BOUNDS_SECONDS.1 as i64 * SECOND_MILLIS,
);

/// Distinguish unsupported schedule input from unavailable Pacific evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPublicReadinessError {
    /// The loaded authority could not decide the named zone rather than proving it invalid.
    UnsupportedNamedTimeZone,
    /// The supplied replacement for `DateTime.local()` cannot name a source instant.
    InvalidCurrentTime,
    /// The explicit Pacific projection lacks reviewed evidence for the current instant.
    CalendarEvidence(ForecastCalendarEvidenceError),
}

impl From<PublicForecastNamedZoneError> for ForecastPublicReadinessError {
    /// Keep invalid zone identities separate from an authority's lack of evidence.
    fn from(error: PublicForecastNamedZoneError) -> Self {
        match error {
            PublicForecastNamedZoneError::UnsupportedNamedTimeZone => {
                Self::UnsupportedNamedTimeZone
            }
            PublicForecastNamedZoneError::CalendarEvidence(evidence) => {
                Self::CalendarEvidence(evidence)
            }
        }
    }
}

/// Match the source revision guard and vehicle-slot estimate readiness test.
pub fn is_public_forecast_ready(value: &ExactForecastLiveSchedule) -> bool {
    public_forecast_ready_for(
        value.schedule.source_updated_at,
        value.forecast_source_updated_at,
        // passenger-only schedules are ready and every vehicle slot needs an estimate
        || {
            value
                .schedule
                .slots
                .iter()
                .all(|slot| !slot.allows_vehicles || slot.estimate.is_some())
        },
    )
}

/// Share the source readiness rule without converting a live record to generated fields.
pub(crate) fn public_forecast_ready_for(
    source_updated_at: Option<Option<f64>>,
    forecast_source_updated_at: Option<Option<f64>>,
    all_vehicle_slots_estimated: impl FnOnce() -> bool,
) -> bool {
    // only a finite source revision can complete the source equality guard
    source_updated_at.flatten().is_some_and(|source| {
        source.is_finite() && forecast_source_updated_at == Some(Some(source))
    }) || all_vehicle_slots_estimated()
}

/// Gate refresh with the reviewed Pacific and named-zone evidence.
pub fn needs_public_forecast_refresh(
    value: &ExactForecastLiveSchedule,
    now_milliseconds: f64,
) -> Result<bool, ForecastPublicReadinessError> {
    needs_public_forecast_refresh_with_named_zones(
        value,
        now_milliseconds,
        &mut ReviewedPublicForecastNamedZones,
    )
}

/// Accept a wider source-compatible named zone authority without consulting ambient state.
pub fn needs_public_forecast_refresh_with_named_zones(
    value: &ExactForecastLiveSchedule,
    now_milliseconds: f64,
    named_zones: &mut impl PublicForecastNamedZones,
) -> Result<bool, ForecastPublicReadinessError> {
    let is_future =
        is_public_service_date_future(&value.schedule.date, now_milliseconds, named_zones)?;
    Ok(is_future && !is_public_forecast_ready(value))
}

/// Compare the parsed instant's Pacific service day, not its input date fields.
pub fn is_public_service_date_future(
    input: &str,
    now_milliseconds: f64,
    named_zones: &mut impl PublicForecastNamedZones,
) -> Result<bool, ForecastPublicReadinessError> {
    let Some(parsed) = prepare_public_iso(input, now_milliseconds, named_zones)? else {
        return Ok(false);
    };
    // compare at the midnight that starts the first strictly future Pacific day
    let tomorrow_wall = (parsed.now_pacific_wall.div_euclid(DAY_MILLIS) + 1) * DAY_MILLIS;
    let (min_offset, max_offset) = parsed.offset_bounds;
    let wall = parsed.wall_millis;
    // widely separated dates need offset bounds, not an extrapolated transition
    if let Some(is_future) = decide_utc_range(wall - max_offset, wall - min_offset, tomorrow_wall)
        && (!is_future || inside_time_clip(wall + max_offset - min_offset))
    {
        return Ok(is_future);
    }
    let Some(utc) = parsed.resolve_utc(named_zones)? else {
        return Ok(false);
    };
    // offset uncertainty far from the current day cannot change an already proven answer
    if let Some(is_future) = decide_utc_range(utc, utc, tomorrow_wall) {
        return Ok(is_future);
    }
    Ok(utc + pacific_offset(utc)? >= tomorrow_wall)
}

/// Retain parsed wall fields and the same offset authority for any later probes.
struct PreparedPublicIso<'a> {
    zone: PublicForecastIsoZone<'a>,
    wall_millis: i64,
    now_pacific_wall: i64,
    guess_offset: i64,
    offset_bounds: (i64, i64),
}

impl PreparedPublicIso<'_> {
    /// Resolve a matched wall time through the interpretation zone before display.
    fn resolve_utc(
        &self,
        named_zones: &mut impl PublicForecastNamedZones,
    ) -> Result<Option<i64>, ForecastPublicReadinessError> {
        match self.zone {
            PublicForecastIsoZone::FixedMinutes(_) => {
                Ok(Some(self.wall_millis - self.guess_offset))
            }
            PublicForecastIsoZone::Local => {
                fix_wall_offset(self.wall_millis, self.guess_offset, pacific_offset)
            }
            PublicForecastIsoZone::Named(name) => {
                fix_wall_offset(self.wall_millis, self.guess_offset, |utc| {
                    named_offset(named_zones, name, utc, self.offset_bounds)?
                        .ok_or(ForecastPublicReadinessError::UnsupportedNamedTimeZone)
                })
            }
        }
    }
}

/// Match source parsing and current-offset selection once for both schedule date decisions.
fn prepare_public_iso<'a>(
    input: &'a str,
    now_milliseconds: f64,
    named_zones: &mut impl PublicForecastNamedZones,
) -> Result<Option<PreparedPublicIso<'a>>, ForecastPublicReadinessError> {
    let Some(iso) = parse_public_forecast_iso(input) else {
        return Ok(None);
    };
    // the current date defaults and provisional clock require a valid source instant
    if !now_milliseconds.is_finite() || now_milliseconds.abs() > LUXON_MAX_MILLIS {
        return Err(ForecastPublicReadinessError::InvalidCurrentTime);
    }
    let now = now_milliseconds.trunc() as i64;
    let pacific_now_offset = checked_pacific_offset(reviewed_public_pacific_offset(now)?)?;
    let (guess_offset, offset_bounds) = match iso.zone {
        PublicForecastIsoZone::Local => (pacific_now_offset, PACIFIC_OFFSETS),
        PublicForecastIsoZone::FixedMinutes(minutes) => {
            let offset = i64::from(minutes) * 60 * SECOND_MILLIS;
            (offset, (offset, offset))
        }
        PublicForecastIsoZone::Named(name) => {
            let bounds = named_bounds(named_zones.offset_bounds_seconds(name))?;
            let Some(guess) = named_offset(named_zones, name, now, bounds)? else {
                // intl rejects a proved unknown name even when all wall fields are valid
                return Ok(None);
            };
            (guess, bounds)
        }
    };
    let wall_millis = iso_wall_millis(&iso, now + guess_offset);
    // Date.UTC clips wall and provisional timestamps before the offset correction
    if !inside_time_clip(wall_millis) || !inside_time_clip(wall_millis - guess_offset) {
        return Ok(None);
    }
    Ok(Some(PreparedPublicIso {
        zone: iso.zone,
        wall_millis,
        now_pacific_wall: now + pacific_now_offset,
        guess_offset,
        offset_bounds,
    }))
}

/// Retain one exact source instant beside its displayed Pacific offset.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ResolvedPublicIsoPacificInstant {
    pub utc_millis: i64,
    pub pacific_offset_millis: i64,
}

/// Resolve one installed-Luxon ISO input all the way through its displayed Pacific instant.
pub(super) fn resolve_public_iso_pacific_instant(
    input: &str,
    now_milliseconds: f64,
    named_zones: &mut impl PublicForecastNamedZones,
) -> Result<Option<ResolvedPublicIsoPacificInstant>, ForecastPublicReadinessError> {
    let Some(parsed) = prepare_public_iso(input, now_milliseconds, named_zones)? else {
        return Ok(None);
    };
    let Some(utc_millis) = parsed.resolve_utc(named_zones)? else {
        return Ok(None);
    };
    let pacific_offset_millis = pacific_offset(utc_millis)?;
    // Luxon invalidates the output when its offset-adjusted Date cannot expose fields
    if !inside_time_clip(utc_millis + pacific_offset_millis) {
        return Ok(None);
    }
    Ok(Some(ResolvedPublicIsoPacificInstant {
        utc_millis,
        pacific_offset_millis,
    }))
}

/// Resolve one Pacific wall clock with the same two-probe DST correction used by Luxon.
pub(super) fn resolve_public_pacific_wall_millis(
    wall_millis: i64,
    guess_offset_millis: i64,
) -> Result<Option<ResolvedPublicIsoPacificInstant>, ForecastPublicReadinessError> {
    if !inside_time_clip(wall_millis) {
        return Ok(None);
    }
    let Some(utc_millis) = fix_wall_offset(wall_millis, guess_offset_millis, pacific_offset)?
    else {
        return Ok(None);
    };
    let pacific_offset_millis = pacific_offset(utc_millis)?;
    // a valid DateTime needs both the instant and its offset-adjusted field source
    if !inside_time_clip(utc_millis) || !inside_time_clip(utc_millis + pacific_offset_millis) {
        return Ok(None);
    }
    Ok(Some(ResolvedPublicIsoPacificInstant {
        utc_millis,
        pacific_offset_millis,
    }))
}

/// Use the interpretation zone's current date only when ISO omitted the date.
fn iso_wall_millis(iso: &PublicForecastIso<'_>, zone_now_wall: i64) -> i64 {
    let day = iso
        .date
        .map_or_else(|| zone_now_wall.div_euclid(DAY_MILLIS), public_iso_unix_day);
    // Luxon resets y/m/d after Date.UTC's legacy 1900 shift for years zero through 99
    let hour = if iso.hour == 24 && iso.date.is_some_and(|date| (0..100).contains(&date.year())) {
        0
    } else {
        i64::from(iso.hour)
    };
    day * DAY_MILLIS
        + ((hour * 60 + i64::from(iso.minute)) * 60 + i64::from(iso.second)) * SECOND_MILLIS
        + i64::from(iso.millisecond)
}

/// Prove an answer when every possible projection is on one side of tomorrow.
fn decide_utc_range(earliest: i64, latest: i64, tomorrow_wall: i64) -> Option<bool> {
    // dates too early stay false even if a platform clip would invalidate them
    if latest + PACIFIC_OFFSETS.1 < tomorrow_wall {
        return Some(false);
    }
    // a future date requires every possible utc and displayed timestamp to stay valid
    let earliest_wall = earliest + PACIFIC_OFFSETS.0;
    let latest_wall = latest + PACIFIC_OFFSETS.1;
    (earliest_wall >= tomorrow_wall
        && inside_time_clip(earliest)
        && inside_time_clip(latest)
        && inside_time_clip(earliest_wall)
        && inside_time_clip(latest_wall))
    .then_some(true)
}

/// Match the two-probe Luxon offset correction, including ambiguous and missing times.
fn fix_wall_offset(
    wall: i64,
    guess_offset: i64,
    mut offset: impl FnMut(i64) -> Result<i64, ForecastPublicReadinessError>,
) -> Result<Option<i64>, ForecastPublicReadinessError> {
    let first = wall - guess_offset;
    // JS clips the first candidate before the zone can observe its offset
    if !inside_time_clip(first) {
        return Ok(None);
    }
    let second_offset = offset(first)?;
    // the source uses today's offset when it also matches the parsed wall time
    if second_offset == guess_offset {
        return Ok(Some(first));
    }
    let second = wall - second_offset;
    // the source cannot determine offsets for a clipped provisional timestamp
    if !inside_time_clip(second) {
        return Ok(None);
    }
    let third_offset = offset(second)?;
    // gaps use the smaller offset for utc and the larger for the resulting local clock
    let earlier = second_offset.min(third_offset);
    let later = second_offset.max(third_offset);
    let corrected = wall - earlier;
    Ok((inside_time_clip(corrected) && inside_time_clip(corrected + later)).then_some(corrected))
}

/// Use the pinned table and its explicit continuation when the exact target offset matters.
fn pacific_offset(utc_millis: i64) -> Result<i64, ForecastPublicReadinessError> {
    checked_pacific_offset(public_service_date_pacific_offset(utc_millis)?)
}

/// Convert a proved Pacific offset to the bound checker's unit before comparison.
fn checked_pacific_offset(seconds: i32) -> Result<i64, ForecastPublicReadinessError> {
    let millis = i64::from(seconds) * SECOND_MILLIS;
    // the pinned table must lie inside the bounds used to prove far-date comparisons
    if !(PACIFIC_OFFSETS.0..=PACIFIC_OFFSETS.1).contains(&millis) {
        return Err(ForecastPublicReadinessError::CalendarEvidence(
            ForecastCalendarEvidenceError::InvalidOffsetEvidence,
        ));
    }
    Ok(millis)
}

/// Treat an unavailable named authority differently from an established invalid name.
fn named_offset(
    named_zones: &mut impl PublicForecastNamedZones,
    name: &str,
    utc_millis: i64,
    bounds: (i64, i64),
) -> Result<Option<i64>, ForecastPublicReadinessError> {
    let offset = named_zones
        .offset_seconds(name, utc_millis)?
        .map(|value| i64::from(value) * SECOND_MILLIS);
    // each lookup must agree with the bound used to prove distant comparisons
    if offset.is_some_and(|value| !(bounds.0..=bounds.1).contains(&value)) {
        return Err(ForecastPublicReadinessError::CalendarEvidence(
            ForecastCalendarEvidenceError::InvalidOffsetEvidence,
        ));
    }
    Ok(offset)
}

/// Reject malformed authority evidence before applying any interval proof.
fn named_bounds(
    (minimum, maximum): (i32, i32),
) -> Result<(i64, i64), ForecastPublicReadinessError> {
    // all supported iana authorities bound their offsets to one day of utc
    if minimum > maximum || minimum < -MAX_IANA_OFFSET_SECONDS || maximum > MAX_IANA_OFFSET_SECONDS
    {
        return Err(ForecastPublicReadinessError::CalendarEvidence(
            ForecastCalendarEvidenceError::InvalidOffsetEvidence,
        ));
    }
    Ok((
        i64::from(minimum) * SECOND_MILLIS,
        i64::from(maximum) * SECOND_MILLIS,
    ))
}

/// Limit bridge inputs to JavaScript's inclusive Date timestamp domain.
const fn inside_time_clip(value: i64) -> bool {
    -TIME_CLIP <= value && value <= TIME_CLIP
}

#[cfg(test)]
#[path = "forecast_public_readiness_tests.rs"]
mod tests;
