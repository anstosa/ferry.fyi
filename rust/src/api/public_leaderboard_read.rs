//! Held public leaderboard read orchestration over injected database effects.

use std::{collections::BTreeSet, future::Future};

use crate::{
    api::leaderboards::{
        PublicLeaderboardProfile, PublicLeaderboardReadRequest, PublicLeaderboardRow,
        assemble_public_leaderboard, eligible_supporter_subjects,
    },
    contract::{Leaderboard, LeaderboardPeriod},
    pacific_projection::{REVIEWED_END_MILLIS, REVIEWED_START_MILLIS, offset_with_next_transition},
};

const MILLIS_PER_SECOND: i64 = 1_000;
const MILLIS_PER_DAY: i64 = 86_400 * MILLIS_PER_SECOND;

/// Bind one grouped check-in read to its optional Pacific period boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicLeaderboardRowsRead {
    pub request: PublicLeaderboardReadRequest,
    pub start_at_millis: Option<i64>,
}

/// Distinguish unsupported clocks from corrupt Pacific offset evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicLeaderboardPeriodError {
    OutsideReviewedPacificRange,
    InvalidPacificOffset,
}

/// Keep reviewed-time failures separate from database failures.
#[derive(Debug, Eq, PartialEq)]
pub enum PublicLeaderboardServiceError<E> {
    Period(PublicLeaderboardPeriodError),
    Rows(E),
    Profiles(E),
    Supporters(E),
}

impl<E> From<PublicLeaderboardPeriodError> for PublicLeaderboardServiceError<E> {
    /// Preserve period failure identity while adapting it to the service result.
    fn from(error: PublicLeaderboardPeriodError) -> Self {
        Self::Period(error)
    }
}

/// Supply the exact ordered reads without selecting a database driver or runtime.
pub trait PublicLeaderboardReadEffects {
    type Error;

    /// Sample the source `periodStart` clock once for every leaderboard request.
    fn sample_period_now_millis(&mut self) -> i64;

    /// Return grouped rows in score-descending and subject-ascending database order.
    fn read_grouped_rows<'a>(
        &'a mut self,
        read: &'a PublicLeaderboardRowsRead,
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardRow>, Self::Error>> + 'a;

    /// Return only presentation and privacy fields for the ranked subjects.
    fn read_profiles<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardProfile>, Self::Error>> + 'a;

    /// Resolve current supporter subjects without exposing authority rows publicly.
    fn read_active_supporter_subjects<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<BTreeSet<String>, Self::Error>> + 'a;
}

/// Execute the actual service ordering and delegate final privacy projection to the typed owner.
pub async fn get_public_leaderboard<E: PublicLeaderboardReadEffects>(
    effects: &mut E,
    request: PublicLeaderboardReadRequest,
) -> Result<Leaderboard, PublicLeaderboardServiceError<E::Error>> {
    let now_millis = effects.sample_period_now_millis();
    let start_at_millis = public_leaderboard_period_start(request.period, now_millis)?;
    let read = PublicLeaderboardRowsRead {
        request: request.clone(),
        start_at_millis,
    };
    let rows = effects
        .read_grouped_rows(&read)
        .await
        .map_err(PublicLeaderboardServiceError::Rows)?;
    let subjects = rows
        .iter()
        .map(|row| row.subject.clone())
        .collect::<Vec<_>>();
    // the source skips the profile query only when the grouped read is empty
    let profiles = if subjects.is_empty() {
        Vec::new()
    } else {
        effects
            .read_profiles(&subjects)
            .await
            .map_err(PublicLeaderboardServiceError::Profiles)?
    };
    let eligible = eligible_supporter_subjects(&profiles);
    let supporter_subjects = effects
        .read_active_supporter_subjects(&eligible)
        .await
        .map_err(PublicLeaderboardServiceError::Supporters)?;
    Ok(assemble_public_leaderboard(
        request,
        rows,
        profiles,
        &supporter_subjects,
    ))
}

/// Match Luxon's Pacific start-of-month and ISO start-of-week within reviewed evidence.
pub fn public_leaderboard_period_start(
    period: LeaderboardPeriod,
    now_millis: i64,
) -> Result<Option<i64>, PublicLeaderboardPeriodError> {
    // all-time reads still sample the source clock but need no timezone projection
    if period == LeaderboardPeriod::All {
        return Ok(None);
    }
    let offset = reviewed_offset(now_millis)?;
    let local_millis = now_millis
        .checked_add(i64::from(offset) * MILLIS_PER_SECOND)
        .ok_or(PublicLeaderboardPeriodError::InvalidPacificOffset)?;
    let local_day = local_millis.div_euclid(MILLIS_PER_DAY);
    let (year, month, _) = civil_from_days(local_day);
    let start_day = match period {
        LeaderboardPeriod::Month => days_from_civil(year, month, 1),
        LeaderboardPeriod::Week => local_day - i64::from(iso_weekday(local_day) - 1),
        LeaderboardPeriod::All => unreachable!("all returned before Pacific projection"),
    };
    let wall_millis = start_day
        .checked_mul(MILLIS_PER_DAY)
        .ok_or(PublicLeaderboardPeriodError::InvalidPacificOffset)?;
    Ok(Some(resolve_reviewed_pacific_midnight(wall_millis)?))
}

/// Resolve one reviewed UTC instant to its pinned Pacific offset.
fn reviewed_offset(utc_millis: i64) -> Result<i32, PublicLeaderboardPeriodError> {
    // never infer an offset beyond the pinned half-open range
    if !(REVIEWED_START_MILLIS..REVIEWED_END_MILLIS).contains(&utc_millis) {
        return Err(PublicLeaderboardPeriodError::OutsideReviewedPacificRange);
    }
    let offset = offset_with_next_transition(utc_millis.div_euclid(MILLIS_PER_SECOND)).0;
    // Luxon-compatible Pacific evidence must remain minute-aligned
    if offset % 60 != 0 {
        return Err(PublicLeaderboardPeriodError::InvalidPacificOffset);
    }
    Ok(offset)
}

/// Convert an unambiguous Pacific local midnight to its reviewed UTC instant.
fn resolve_reviewed_pacific_midnight(
    wall_millis: i64,
) -> Result<i64, PublicLeaderboardPeriodError> {
    let first_offset = reviewed_offset(wall_millis)?;
    let first_candidate = wall_millis
        .checked_sub(i64::from(first_offset) * MILLIS_PER_SECOND)
        .ok_or(PublicLeaderboardPeriodError::InvalidPacificOffset)?;
    let candidate_offset = reviewed_offset(first_candidate)?;
    let candidate = wall_millis
        .checked_sub(i64::from(candidate_offset) * MILLIS_PER_SECOND)
        .ok_or(PublicLeaderboardPeriodError::InvalidPacificOffset)?;
    let final_offset = reviewed_offset(candidate)?;
    // a changing final offset would make the local midnight unresolved
    if final_offset != candidate_offset {
        return Err(PublicLeaderboardPeriodError::InvalidPacificOffset);
    }
    Ok(candidate)
}

/// Convert a civil date to days since the Unix epoch.
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let adjusted_year = year - i32::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    // shift march to the arithmetic year origin
    let shifted_month = i32::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + i32::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    i64::from(era * 146_097 + day_of_era - 719_468)
}

/// Convert Unix-epoch days to a proleptic Gregorian date.
fn civil_from_days(epoch_day: i64) -> (i32, u8, u8) {
    let shifted = epoch_day + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    // shift the arithmetic month back to january
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (
        i32::try_from(year).expect("reviewed Pacific years fit i32"),
        u8::try_from(month).expect("Gregorian months fit u8"),
        u8::try_from(day).expect("Gregorian days fit u8"),
    )
}

/// Return Luxon's ISO weekday numbering for one local day.
fn iso_weekday(epoch_day: i64) -> u8 {
    u8::try_from((epoch_day + 3).rem_euclid(7) + 1).expect("ISO weekdays fit u8")
}
