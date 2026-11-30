//! Validate the reviewed WSF fare-collection policy without deriving policy from provider prose.

use std::fmt;

/// Carry one complete audited policy row for default data or injected fixtures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfFarePolicyEntry<'a> {
    pub arriving_terminal_id: &'a str,
    pub departing_terminal_id: &'a str,
    pub fare_collected: bool,
    pub no_fare_message: Option<&'a str>,
    pub no_fare_source_url: Option<&'a str>,
    pub policy_version: &'a str,
    pub reviewed_at: &'a str,
    pub reviewed_by: &'a str,
    pub reviewed_for_cache_flush_generation: Option<&'a str>,
    pub round_trip: bool,
    pub source_url: &'a str,
}

/// Return the policy fields consumed by the fare adapter after validation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfFareCollectionPolicy {
    pub fare_collected: bool,
    pub no_fare_message: Option<String>,
    pub no_fare_source_url: Option<String>,
    pub policy_version: String,
    pub round_trip: bool,
}

/// Preserve the exact source validation categories and messages.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfFarePolicyError {
    DuplicateFarePolicy,
    MissingFarePolicy,
    NotRecentlyAudited,
    NoFarePolicyLacksOfficialExplanation,
}

impl WsfFarePolicyError {
    /// Return the exact TypeScript validation message.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DuplicateFarePolicy => "Duplicate fare policy.",
            Self::MissingFarePolicy => "Missing fare policy.",
            Self::NotRecentlyAudited => "Fare policy is not recently audited.",
            Self::NoFarePolicyLacksOfficialExplanation => {
                "No-fare policy lacks an official explanation."
            }
        }
    }
}

impl fmt::Display for WsfFarePolicyError {
    /// Render the source-compatible validation message.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[path = "wsf_fare_policy_generated.rs"]
mod generated;

pub use generated::{
    FARE_COLLECTION_POLICY, FARE_POLICY_REVIEWED_AT, FARE_POLICY_REVIEWED_BY,
    FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION, MAX_POLICY_REVIEW_AGE_DAYS,
    WSF_FARE_POLICY_SOURCE_SHA256,
};

/// Borrow the actual generated default policy without copying its rows.
pub const DEFAULT_WSF_FARE_COLLECTION_POLICY: &[WsfFarePolicyEntry<'static>] =
    &FARE_COLLECTION_POLICY;

const MILLIS_PER_DAY: i64 = 86_400_000;

/// Validate one exact direction against reviewed policy and the current provider generation.
pub fn validate_wsf_fare_collection_policy(
    entries: &[WsfFarePolicyEntry<'_>],
    departing_terminal_id: &str,
    arriving_terminal_id: &str,
    live_generation: &str,
    now_epoch_millis: i64,
) -> Result<WsfFareCollectionPolicy, WsfFarePolicyError> {
    let mut matched = None;
    // retain directionality and reject the second matching row immediately
    for entry in entries {
        // both exact terminal IDs must match the same audited row
        if entry.departing_terminal_id == departing_terminal_id
            && entry.arriving_terminal_id == arriving_terminal_id
        {
            // any second match has the source's duplicate-policy outcome
            if matched.is_some() {
                return Err(WsfFarePolicyError::DuplicateFarePolicy);
            }
            matched = Some(*entry);
        }
    }
    let Some(entry) = matched else {
        return Err(WsfFarePolicyError::MissingFarePolicy);
    };
    let Some(reviewed_at_millis) = parse_reviewed_at_millis(entry.reviewed_at) else {
        return Err(WsfFarePolicyError::NotRecentlyAudited);
    };
    let age = i128::from(now_epoch_millis) - i128::from(reviewed_at_millis);
    let max_age = i128::from(MAX_POLICY_REVIEW_AGE_DAYS) * i128::from(MILLIS_PER_DAY);
    // generation equality is deliberately irrelevant after the audit freshness checks
    if live_generation.is_empty() || age < 0 || age > max_age {
        return Err(WsfFarePolicyError::NotRecentlyAudited);
    }
    // no-fare rows require both truthy audited explanation fields
    if !entry.fare_collected
        && (entry.no_fare_message.is_none_or(str::is_empty)
            || entry.no_fare_source_url.is_none_or(str::is_empty))
    {
        return Err(WsfFarePolicyError::NoFarePolicyLacksOfficialExplanation);
    }
    Ok(WsfFareCollectionPolicy {
        fare_collected: entry.fare_collected,
        no_fare_message: entry.no_fare_message.map(str::to_owned),
        no_fare_source_url: entry.no_fare_source_url.map(str::to_owned),
        policy_version: entry.policy_version.to_owned(),
        round_trip: entry.round_trip,
    })
}

/// Parse the audited millisecond UTC ISO form emitted by JavaScript `toISOString`.
fn parse_reviewed_at_millis(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    // audited and injected rows use the exact four-digit millisecond UTC form
    if bytes.len() != 24
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[19] != b'.'
        || bytes[23] != b'Z'
    {
        return None;
    }
    let year = parse_digits(&bytes[0..4])?;
    let month = parse_digits(&bytes[5..7])?;
    let day = parse_digits(&bytes[8..10])?;
    let hour = parse_digits(&bytes[11..13])?;
    let minute = parse_digits(&bytes[14..16])?;
    let second = parse_digits(&bytes[17..19])?;
    let millis = parse_digits(&bytes[20..23])?;
    // reject impossible clock or Gregorian calendar fields
    if !(1..=12).contains(&month)
        || day == 0
        || day > days_in_month(year, month)?
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let day_number = days_from_civil(i64::from(year), month, day);
    Some(
        day_number * MILLIS_PER_DAY
            + i64::from(hour) * 3_600_000
            + i64::from(minute) * 60_000
            + i64::from(second) * 1_000
            + i64::from(millis),
    )
}

/// Parse one nonempty ASCII decimal field.
fn parse_digits(bytes: &[u8]) -> Option<u32> {
    let mut value = 0_u32;
    // reject non-ASCII digits and retain the field's exact width
    for byte in bytes {
        // source date parsing never coerces nondigit field content
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value * 10 + u32::from(*byte - b'0');
    }
    Some(value)
}

/// Return the valid Gregorian day count for one reviewed month.
fn days_in_month(year: u32, month: u32) -> Option<u32> {
    Some(match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => return None,
    })
}

/// Apply proleptic Gregorian leap-year rules used by JavaScript ISO instants.
fn is_leap_year(year: u32) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

/// Convert one valid civil date to its Unix epoch day.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let adjusted_year = year - i64::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    let month_prime = i64::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
#[path = "wsf_fare_policy_tests.rs"]
mod tests;
