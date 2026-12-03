//! Bounded next-due calculation over caller-proven UTC offset spans.

extern crate alloc;

use alloc::vec::Vec;
use core::cmp::max;

use super::{
    current_scheduler_registrations::{CalendarRegistration, SchedulerMinute},
    schedule::TimeZone,
};

const SECOND_MS: i64 = 1_000;
const MINUTE_MS: i64 = 60 * SECOND_MS;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;
pub(crate) const JAVASCRIPT_DATE_LIMIT_MS: i64 = 8_640_000_000_000_000;

/// Request exact chronological UTC coverage for one scheduler timezone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SchedulerOffsetSpanRequest {
    pub time_zone: TimeZone,
    pub start_utc_ms: i64,
    pub end_utc_ms: i64,
}

/// Prove one constant whole-minute UTC offset over a half-open UTC interval.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SchedulerUtcOffsetSpan {
    pub start_utc_ms: i64,
    pub end_utc_ms: i64,
    pub offset_minutes: i32,
}

/// Supply timezone evidence without embedding host-local or Pacific transition rules.
pub trait SchedulerOffsetSpanPort {
    type Error;

    /// Return exact, contiguous, chronological coverage for the requested horizon.
    fn offset_spans(
        &mut self,
        request: SchedulerOffsetSpanRequest,
    ) -> Result<Vec<SchedulerUtcOffsetSpan>, Self::Error>;
}

/// Fail closed on invalid cadence, timezone evidence, arithmetic, or bounded horizon.
#[derive(Debug, Eq, PartialEq)]
pub enum CurrentSchedulerClockError<E> {
    InvalidCadence,
    InvalidCutoffOrHorizon,
    OffsetSpanPort(E),
    InvalidOffsetSpanCoverage,
    ArithmeticOverflow,
    HorizonExhausted,
}

/// Return the first whole-second invocation strictly after the cutoff.
pub fn next_scheduled_invocation<P: SchedulerOffsetSpanPort>(
    cadence: CalendarRegistration,
    cutoff_utc_ms: i64,
    horizon_end_utc_ms: i64,
    offset_port: &mut P,
) -> Result<i64, CurrentSchedulerClockError<P::Error>> {
    validate_cadence(cadence).map_err(|()| CurrentSchedulerClockError::InvalidCadence)?;
    // JavaScript Date and the explicit half-open horizon must both remain representable
    if !(-JAVASCRIPT_DATE_LIMIT_MS..=JAVASCRIPT_DATE_LIMIT_MS).contains(&cutoff_utc_ms)
        || !(-JAVASCRIPT_DATE_LIMIT_MS..=JAVASCRIPT_DATE_LIMIT_MS).contains(&horizon_end_utc_ms)
    {
        return Err(CurrentSchedulerClockError::InvalidCutoffOrHorizon);
    }
    let search_start_utc_ms = next_whole_second_after(cutoff_utc_ms)
        .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
    // no result can be proven without at least one searched instant
    if search_start_utc_ms >= horizon_end_utc_ms {
        return Err(CurrentSchedulerClockError::InvalidCutoffOrHorizon);
    }
    next_scheduled_invocation_from_start(
        cadence,
        search_start_utc_ms,
        horizon_end_utc_ms,
        offset_port,
    )
}

/// Return the first whole-second invocation in one explicit half-open UTC window.
pub fn next_scheduled_invocation_in_window<P: SchedulerOffsetSpanPort>(
    cadence: CalendarRegistration,
    start_utc_ms: i64,
    end_utc_ms: i64,
    offset_port: &mut P,
) -> Result<i64, CurrentSchedulerClockError<P::Error>> {
    validate_cadence(cadence).map_err(|()| CurrentSchedulerClockError::InvalidCadence)?;
    // both exact bounds must remain valid JavaScript dates and preserve a forward window
    if !(-JAVASCRIPT_DATE_LIMIT_MS..=JAVASCRIPT_DATE_LIMIT_MS).contains(&start_utc_ms)
        || !(-JAVASCRIPT_DATE_LIMIT_MS..=JAVASCRIPT_DATE_LIMIT_MS).contains(&end_utc_ms)
        || start_utc_ms >= end_utc_ms
    {
        return Err(CurrentSchedulerClockError::InvalidCutoffOrHorizon);
    }
    let search_start_utc_ms = first_whole_second_at_or_after(start_utc_ms)
        .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
    // a valid subsecond extension may contain no scheduler-representable instant
    if search_start_utc_ms >= end_utc_ms {
        return Err(CurrentSchedulerClockError::HorizonExhausted);
    }
    next_scheduled_invocation_from_start(cadence, start_utc_ms, end_utc_ms, offset_port)
}

/// Search from one exact lower bound that may be a fractional scheduler second.
fn next_scheduled_invocation_from_start<P: SchedulerOffsetSpanPort>(
    cadence: CalendarRegistration,
    search_start_utc_ms: i64,
    horizon_end_utc_ms: i64,
    offset_port: &mut P,
) -> Result<i64, CurrentSchedulerClockError<P::Error>> {
    let request = SchedulerOffsetSpanRequest {
        time_zone: cadence.time_zone,
        start_utc_ms: search_start_utc_ms,
        end_utc_ms: horizon_end_utc_ms,
    };
    let spans = offset_port
        .offset_spans(request)
        .map_err(CurrentSchedulerClockError::OffsetSpanPort)?;
    validate_span_coverage(&spans, request)?;

    // chronological UTC spans preserve repeated local times as distinct candidates
    for span in spans {
        let offset_ms = i64::from(span.offset_minutes)
            .checked_mul(MINUTE_MS)
            .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
        let local_start_ms = span
            .start_utc_ms
            .checked_add(offset_ms)
            .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
        let local_end_ms = span
            .end_utc_ms
            .checked_add(offset_ms)
            .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
        // jump directly to the next matching local hour and minute in this offset span
        if let Some(local_due_ms) = first_matching_local(cadence, local_start_ms, local_end_ms)? {
            let utc_due_ms = local_due_ms
                .checked_sub(offset_ms)
                .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
            return Ok(utc_due_ms);
        }
    }
    Err(CurrentSchedulerClockError::HorizonExhausted)
}

/// Validate the limited current node-schedule field shapes before searching.
fn validate_cadence(cadence: CalendarRegistration) -> Result<(), ()> {
    // reject impossible wall-clock values instead of inheriting an infinite search
    if cadence.hour.is_some_and(|hour| hour > 23) || cadence.second > 59 {
        return Err(());
    }
    match cadence.minute {
        SchedulerMinute::Any => Ok(()),
        SchedulerMinute::Exact(minute) if minute <= 59 => Ok(()),
        SchedulerMinute::Listed(minutes)
            if !minutes.is_empty() && minutes.iter().all(|minute| *minute <= 59) =>
        {
            Ok(())
        }
        SchedulerMinute::Exact(_) | SchedulerMinute::Listed(_) => Err(()),
    }
}

/// Require exact half-open coverage so the bounded result cannot cross unknown timezone state.
fn validate_span_coverage<E>(
    spans: &[SchedulerUtcOffsetSpan],
    request: SchedulerOffsetSpanRequest,
) -> Result<(), CurrentSchedulerClockError<E>> {
    let Some(first) = spans.first() else {
        return Err(CurrentSchedulerClockError::InvalidOffsetSpanCoverage);
    };
    let Some(last) = spans.last() else {
        return Err(CurrentSchedulerClockError::InvalidOffsetSpanCoverage);
    };
    // the port must clip evidence to the exact requested horizon
    if first.start_utc_ms != request.start_utc_ms || last.end_utc_ms != request.end_utc_ms {
        return Err(CurrentSchedulerClockError::InvalidOffsetSpanCoverage);
    }
    let mut expected_start = request.start_utc_ms;
    // reject gaps, overlaps, reversed spans, and offsets that overflow local projection
    for span in spans {
        if span.start_utc_ms != expected_start
            || span.end_utc_ms <= span.start_utc_ms
            || i64::from(span.offset_minutes)
                .checked_mul(MINUTE_MS)
                .is_none()
        {
            return Err(CurrentSchedulerClockError::InvalidOffsetSpanCoverage);
        }
        expected_start = span.end_utc_ms;
    }
    Ok(())
}

/// Match cron-parser's `addSecond().startOf("second")` strict cutoff behavior.
fn next_whole_second_after(cutoff_utc_ms: i64) -> Option<i64> {
    cutoff_utc_ms
        .div_euclid(SECOND_MS)
        .checked_add(1)?
        .checked_mul(SECOND_MS)
}

/// Round one inclusive UTC lower bound up to a scheduler whole second.
fn first_whole_second_at_or_after(start_utc_ms: i64) -> Option<i64> {
    let quotient = start_utc_ms.div_euclid(SECOND_MS);
    // retain an already aligned instant and advance every fractional instant
    let whole_second = if start_utc_ms.rem_euclid(SECOND_MS) == 0 {
        quotient
    } else {
        quotient.checked_add(1)?
    };
    whole_second.checked_mul(SECOND_MS)
}

/// Find the first matching local timestamp within one constant-offset half-open span.
fn first_matching_local<E>(
    cadence: CalendarRegistration,
    local_start_ms: i64,
    local_end_ms: i64,
) -> Result<Option<i64>, CurrentSchedulerClockError<E>> {
    // an offset transition can clip a span before its first candidate
    if local_start_ms >= local_end_ms {
        return Ok(None);
    }
    let candidate = match cadence.hour {
        Some(hour) => first_daily_candidate(cadence.minute, cadence.second, hour, local_start_ms)?,
        None => first_hourly_candidate(cadence.minute, cadence.second, local_start_ms)?,
    };
    Ok((candidate < local_end_ms).then_some(candidate))
}

/// Jump to the selected hour today or the next local day.
fn first_daily_candidate<E>(
    minute: SchedulerMinute,
    second: u8,
    hour: u8,
    local_start_ms: i64,
) -> Result<i64, CurrentSchedulerClockError<E>> {
    let day_start = local_start_ms
        .div_euclid(DAY_MS)
        .checked_mul(DAY_MS)
        .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
    let hour_offset = i64::from(hour)
        .checked_mul(HOUR_MS)
        .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
    let today_hour = day_start
        .checked_add(hour_offset)
        .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
    // first try the selected hour on the local day containing the lower bound
    if let Some(candidate) = first_in_hour(minute, second, today_hour, local_start_ms)? {
        return Ok(candidate);
    }
    let next_day_hour = today_hour
        .checked_add(DAY_MS)
        .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
    first_in_hour(minute, second, next_day_hour, next_day_hour)?
        .ok_or(CurrentSchedulerClockError::InvalidCadence)
}

/// Jump within the current local hour or directly to the following hour.
fn first_hourly_candidate<E>(
    minute: SchedulerMinute,
    second: u8,
    local_start_ms: i64,
) -> Result<i64, CurrentSchedulerClockError<E>> {
    let hour_start = local_start_ms
        .div_euclid(HOUR_MS)
        .checked_mul(HOUR_MS)
        .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
    // first preserve a still-reachable minute in the current local hour
    if let Some(candidate) = first_in_hour(minute, second, hour_start, local_start_ms)? {
        return Ok(candidate);
    }
    let next_hour = hour_start
        .checked_add(HOUR_MS)
        .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
    first_in_hour(minute, second, next_hour, next_hour)?
        .ok_or(CurrentSchedulerClockError::InvalidCadence)
}

/// Inspect at most sixty minute fields, never wall-clock seconds.
fn first_in_hour<E>(
    minute: SchedulerMinute,
    second: u8,
    hour_start_ms: i64,
    lower_bound_ms: i64,
) -> Result<Option<i64>, CurrentSchedulerClockError<E>> {
    let hour_end_ms = hour_start_ms
        .checked_add(HOUR_MS)
        .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
    let lower_bound_ms = max(lower_bound_ms, hour_start_ms);
    // examine only possible minute boundaries inside this one selected hour
    for candidate_minute in 0_u8..60 {
        if !minute_matches(minute, candidate_minute) {
            continue;
        }
        let minute_offset = i64::from(candidate_minute)
            .checked_mul(MINUTE_MS)
            .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
        let second_offset = i64::from(second)
            .checked_mul(SECOND_MS)
            .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
        let candidate = hour_start_ms
            .checked_add(minute_offset)
            .and_then(|value| value.checked_add(second_offset))
            .ok_or(CurrentSchedulerClockError::ArithmeticOverflow)?;
        // return the first whole-second candidate inside this hour and lower bound
        if candidate >= lower_bound_ms && candidate < hour_end_ms {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

/// Match one current minute selector without normalizing list order or duplicates.
fn minute_matches(minute: SchedulerMinute, candidate: u8) -> bool {
    match minute {
        SchedulerMinute::Any => true,
        SchedulerMinute::Exact(expected) => candidate == expected,
        SchedulerMinute::Listed(expected) => expected.contains(&candidate),
    }
}

#[cfg(test)]
#[path = "current_scheduler_clock_tests.rs"]
mod tests;
