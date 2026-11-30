//! Canonical fixed Pacific SSR refresh-window computation.

pub use super::pacific_projection::{REVIEWED_END_MILLIS, REVIEWED_START_MILLIS};
use super::{
    document_cache_fill::{RefreshWindow, RefreshWindowClass},
    pacific_projection::offset_at_utc,
};

const SECONDS_PER_DAY: i64 = 86_400;
const PACIFIC_OFFSETS: [i32; 2] = [-28_800, -25_200];

/// retain cache identity plus exact UTC boundary instants
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CanonicalPacificRefreshWindow {
    pub cache_window: RefreshWindow,
    pub end_millis: i64,
    pub start_millis: i64,
}

/// fail closed beyond the reviewed TZif transition projection
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PacificRefreshWindowError {
    OutsideReviewedRange,
    UnresolvableBoundary,
}

/// resolve one instant into the canonical local 03:00 or 15:00 Pacific window
pub fn resolve_pacific_refresh_window(
    epoch_millis: i64,
) -> Result<CanonicalPacificRefreshWindow, PacificRefreshWindowError> {
    // reject instants outside the explicitly projected TZif range
    if !(REVIEWED_START_MILLIS..REVIEWED_END_MILLIS).contains(&epoch_millis) {
        return Err(PacificRefreshWindowError::OutsideReviewedRange);
    }
    let utc_seconds = epoch_millis.div_euclid(1_000);
    let local_seconds = utc_seconds + i64::from(offset_at_utc(utc_seconds));
    let local_day = local_seconds.div_euclid(SECONDS_PER_DAY);
    let local_hour = local_seconds.rem_euclid(SECONDS_PER_DAY) / 3_600;
    // select the local half-day containing the input instant
    let (start_day, start_hour, end_day, end_hour) = if local_hour < 3 {
        (local_day - 1, 15, local_day, 3)
    } else if local_hour < 15 {
        (local_day, 3, local_day, 15)
    } else {
        (local_day, 15, local_day + 1, 3)
    };
    let start_seconds = local_boundary_to_utc(start_day, start_hour)?;
    let end_seconds = local_boundary_to_utc(end_day, end_hour)?;
    let (year, month, day) = civil_from_days(start_day);
    // expose the fixed boundary hour as the cache window class
    let classification = if start_hour == 3 {
        RefreshWindowClass::Morning0300
    } else {
        RefreshWindowClass::Afternoon1500
    };
    Ok(CanonicalPacificRefreshWindow {
        cache_window: RefreshWindow {
            classification,
            id: format!("{year:04}-{month:02}-{day:02}T{start_hour:02}:00"),
        },
        end_millis: end_seconds * 1_000,
        start_millis: start_seconds * 1_000,
    })
}

/// map a 03:00 or 15:00 local boundary back to its unique UTC instant
fn local_boundary_to_utc(
    local_day: i64,
    local_hour: i64,
) -> Result<i64, PacificRefreshWindowError> {
    let local_seconds = local_day * SECONDS_PER_DAY + local_hour * 3_600;
    let mut resolved = None;
    // accept only offsets whose resulting UTC instant maps back identically
    for offset in PACIFIC_OFFSETS {
        let candidate = local_seconds - i64::from(offset);
        // 03:00 and 15:00 must resolve through exactly one Pacific offset
        if offset_at_utc(candidate) == offset && resolved.replace(candidate).is_some() {
            return Err(PacificRefreshWindowError::UnresolvableBoundary);
        }
    }
    resolved.ok_or(PacificRefreshWindowError::UnresolvableBoundary)
}

/// convert Unix-epoch days to one proleptic Gregorian civil date
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    // map the March-based month index back to the civil calendar
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month, day)
}
