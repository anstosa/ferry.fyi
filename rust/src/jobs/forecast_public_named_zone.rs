//! Resolve the bounded named zones proved by the installed public-schedule oracle.

use crate::{
    jobs::{
        forecast_historical_candidates::ForecastLocalDate,
        forecast_local_calendar::{ForecastCalendarEvidenceError, LUXON_MAX_MILLIS},
        forecast_public_iso_syntax::public_iso_unix_day,
    },
    pacific_projection::{REVIEWED_END_MILLIS, REVIEWED_START_MILLIS, offset_with_next_transition},
};

const PACIFIC_ALIASES: &[&str] = &["America/Los_Angeles", "US/Pacific", "US/Pacific-New", "PST"];
const UTC_ALIASES: &[&str] = &[
    "UTC",
    "Etc/UTC",
    "Etc/UCT",
    "UCT",
    "Universal",
    "Etc/Universal",
    "Zulu",
    "Etc/Zulu",
    "GMT",
    "Etc/GMT",
    "Etc/GMT0",
    "Greenwich",
    "Etc/Greenwich",
];
const SECONDS_PER_HOUR: i32 = 3_600;
const MILLIS_PER_DAY: i64 = 86_400_000;
const FIRST_CONTINUATION_YEAR: i32 = 2038;
const FIRST_YEAR_AFTER_TIME_CLIP: i32 = 275_761;
pub(super) const MAX_IANA_OFFSET_SECONDS: i32 = 86_400;
// complete pinned TZif types and the continuation rule all lie within these bounds
pub(super) const PACIFIC_OFFSET_BOUNDS_SECONDS: (i32, i32) = (-28_800, -25_200);

/// Separate missing reviewed Pacific evidence from a named zone outside this bounded authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicForecastNamedZoneError {
    UnsupportedNamedTimeZone,
    CalendarEvidence(ForecastCalendarEvidenceError),
}

/// Supply UTC offsets without consulting ambient process or filesystem timezone state.
pub trait PublicForecastNamedZones {
    /// Return one proved offset in `[-86400, 86400]` seconds, nonexistence, or an evidence gap.
    fn offset_seconds(
        &mut self,
        name: &str,
        utc_millis: i64,
    ) -> Result<Option<i32>, PublicForecastNamedZoneError>;

    /// Bound every offset for this identity, including times outside the loaded transitions.
    fn offset_bounds_seconds(&self, _name: &str) -> (i32, i32) {
        (-MAX_IANA_OFFSET_SECONDS, MAX_IANA_OFFSET_SECONDS)
    }
}

/// Resolve only installed-Luxon aliases backed by fixed rules or the reviewed Pacific table.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ReviewedPublicForecastNamedZones;

impl PublicForecastNamedZones for ReviewedPublicForecastNamedZones {
    /// Resolve the bounded installed aliases without widening to arbitrary IANA data.
    fn offset_seconds(
        &mut self,
        name: &str,
        utc_millis: i64,
    ) -> Result<Option<i32>, PublicForecastNamedZoneError> {
        // every reviewed UTC alias has an invariant zero offset
        if is_alias(name, UTC_ALIASES) {
            return Ok(Some(0));
        }
        // the installed runtime canonicalizes these aliases to America/Los_Angeles
        if is_alias(name, PACIFIC_ALIASES) {
            return public_service_date_pacific_offset(utc_millis).map(Some);
        }
        // the Etc/GMT family has reversed IANA signs and asymmetric hour limits
        if let Some(offset) = fixed_etc_gmt_offset(name) {
            return Ok(offset);
        }
        Err(PublicForecastNamedZoneError::UnsupportedNamedTimeZone)
    }

    /// Use narrower bounds only for identities with established full offset intervals.
    fn offset_bounds_seconds(&self, name: &str) -> (i32, i32) {
        // fixed reviewed identities never change offset
        if is_alias(name, UTC_ALIASES) {
            return (0, 0);
        }
        // the pinned Pacific types and continuation rule prove every alias's bound
        if is_alias(name, PACIFIC_ALIASES) {
            return PACIFIC_OFFSET_BOUNDS_SECONDS;
        }
        // included Etc/GMT family members have immutable fixed offsets
        if let Some(Some(offset)) = fixed_etc_gmt_offset(name) {
            return (offset, offset);
        }
        (-MAX_IANA_OFFSET_SECONDS, MAX_IANA_OFFSET_SECONDS)
    }
}

/// Compare installed aliases case-insensitively as Node's IANA lookup does.
fn is_alias(name: &str, aliases: &[&str]) -> bool {
    // stop at the first exact ASCII-insensitive alias match
    aliases
        .iter()
        .any(|candidate| name.eq_ignore_ascii_case(candidate))
}

/// Read one offset from the exact reviewed Pacific half-open interval.
pub(super) fn reviewed_public_pacific_offset(
    utc_millis: i64,
) -> Result<i32, PublicForecastNamedZoneError> {
    // never extrapolate the first or last table offset outside reviewed evidence
    if !(REVIEWED_START_MILLIS..REVIEWED_END_MILLIS).contains(&utc_millis) {
        return Err(PublicForecastNamedZoneError::CalendarEvidence(
            ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence,
        ));
    }
    let offset = offset_with_next_transition(utc_millis.div_euclid(1_000)).0;
    // the public projection admits only whole-minute offsets within one civil day
    if offset % 60 != 0 || !(-86_400..=86_400).contains(&offset) {
        return Err(PublicForecastNamedZoneError::CalendarEvidence(
            ForecastCalendarEvidenceError::InvalidOffsetEvidence,
        ));
    }
    Ok(offset)
}

/// Read a service-date offset from the table or its byte-pinned POSIX continuation.
pub(super) fn public_service_date_pacific_offset(
    utc_millis: i64,
) -> Result<i32, PublicForecastNamedZoneError> {
    // retain exact transition observations before the continuation begins
    if utc_millis < REVIEWED_END_MILLIS {
        return reviewed_public_pacific_offset(utc_millis);
    }
    // the tzif continuation is used only for valid javascript date instants
    if utc_millis > LUXON_MAX_MILLIS as i64 {
        return Err(PublicForecastNamedZoneError::CalendarEvidence(
            ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence,
        ));
    }
    let year = continuation_year(utc_millis.div_euclid(MILLIS_PER_DAY));
    let (standard, daylight) = PACIFIC_OFFSET_BOUNDS_SECONDS;
    let start = continuation_transition(year, 3, 2, standard);
    let end = continuation_transition(year, 11, 1, daylight);
    // pst8pdt starts on march's second sunday and ends on november's first
    Ok(if (start..end).contains(&utc_millis) {
        daylight
    } else {
        standard
    })
}

/// Find the UTC Gregorian year within the positively clipped continuation domain.
fn continuation_year(epoch_day: i64) -> i32 {
    let mut first = FIRST_CONTINUATION_YEAR;
    let mut end = FIRST_YEAR_AFTER_TIME_CLIP;
    // compare year starts directly to avoid a second civil-date conversion routine
    while end - first > 1 {
        let middle = first + (end - first) / 2;
        // retain the latest january start at or before this utc day
        if gregorian_month_start(middle, 1) <= epoch_day {
            first = middle;
        } else {
            end = middle;
        }
    }
    first
}

/// Resolve the continuation's two a.m. pre-transition local clock in UTC milliseconds.
fn continuation_transition(year: i32, month: u8, occurrence: i64, offset: i32) -> i64 {
    let month_day = gregorian_month_start(year, month);
    let first_weekday = (month_day + 4).rem_euclid(7);
    let first_sunday = (-first_weekday).rem_euclid(7);
    let transition_day = month_day + first_sunday + (occurrence - 1) * 7;
    transition_day * MILLIS_PER_DAY + i64::from(2 * SECONDS_PER_HOUR - offset) * 1_000
}

/// Convert one constructor-owned January, March, or November start to Unix days.
fn gregorian_month_start(year: i32, month: u8) -> i64 {
    public_iso_unix_day(
        ForecastLocalDate::new(year, month, 1).expect("continuation uses valid month starts"),
    )
}

/// Distinguish a non-Etc name from an authoritative invalid or fixed Etc/GMT spelling.
fn fixed_etc_gmt_offset(name: &str) -> Option<Option<i32>> {
    const PREFIX: &str = "Etc/GMT";
    // only this exact case-insensitive family is closed enough to prove nonexistence
    if !name
        .as_bytes()
        .get(..PREFIX.len())
        .is_some_and(|value| value.eq_ignore_ascii_case(PREFIX.as_bytes()))
    {
        return None;
    }
    let suffix = &name[PREFIX.len()..];
    let bytes = suffix.as_bytes();
    // the bare and zero-alias spellings were handled before entering this parser
    if bytes.len() < 2 || bytes.len() > 3 || !matches!(bytes[0], b'+' | b'-') {
        return Some(None);
    }
    // installed IANA aliases never admit a leading zero in a signed hour
    if bytes[1] == b'0' && bytes.len() != 2 {
        return Some(None);
    }
    // reject punctuation and letters without treating another IANA family as nonexistent
    if !bytes[1..].iter().all(u8::is_ascii_digit) {
        return Some(None);
    }
    // parse the only one- or two-digit hour forms admitted by this family
    let hour = match bytes.get(2) {
        Some(second) => i32::from(bytes[1] - b'0') * 10 + i32::from(*second - b'0'),
        None => i32::from(bytes[1] - b'0'),
    };
    let maximum = if bytes[0] == b'+' { 12 } else { 14 };
    // tzdb defines only the asymmetric signed ranges observed by installed Node
    if hour > maximum {
        return Some(None);
    }
    let direction = if bytes[0] == b'+' { -1 } else { 1 };
    Some(Some(direction * hour * SECONDS_PER_HOUR))
}

#[cfg(test)]
#[path = "forecast_public_named_zone_tests.rs"]
mod tests;
