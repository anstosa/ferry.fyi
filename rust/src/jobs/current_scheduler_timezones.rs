//! Use the pinned Pacific projection without conflating it with server-local time.

use super::{
    current_scheduler_clock::{
        SchedulerOffsetSpanPort, SchedulerOffsetSpanRequest, SchedulerUtcOffsetSpan,
    },
    schedule::TimeZone,
};
use crate::pacific_projection::{
    REVIEWED_END_MILLIS, REVIEWED_START_MILLIS, offset_with_next_transition,
};

/// Keep unknown local timezone configuration and Pacific range failure distinct.
#[derive(Debug, Eq, PartialEq)]
pub enum SchedulerTimeZoneEvidenceError<E> {
    OutsideReviewedPacificRange,
    InvalidPacificOffset,
    ServerLocal(E),
}

/// Bind explicit caller-owned server-local evidence beside the shared Pacific table.
pub struct CurrentSchedulerTimeZones<L> {
    local: L,
}

impl<L> CurrentSchedulerTimeZones<L> {
    /// Do not infer server-local time from the configured application origin.
    pub const fn new(local: L) -> Self {
        Self { local }
    }
}

impl<L: SchedulerOffsetSpanPort> SchedulerOffsetSpanPort for CurrentSchedulerTimeZones<L> {
    type Error = SchedulerTimeZoneEvidenceError<L::Error>;

    /// Route each request to exactly one explicit timezone evidence owner.
    fn offset_spans(
        &mut self,
        request: SchedulerOffsetSpanRequest,
    ) -> Result<Vec<SchedulerUtcOffsetSpan>, Self::Error> {
        match request.time_zone {
            TimeZone::ServerLocal => self
                .local
                .offset_spans(request)
                .map_err(SchedulerTimeZoneEvidenceError::ServerLocal),
            TimeZone::AmericaLosAngeles => pacific_spans(request),
        }
    }
}

/// Project only the exact half-open interval proved by the shared TZif table.
fn pacific_spans<E>(
    request: SchedulerOffsetSpanRequest,
) -> Result<Vec<SchedulerUtcOffsetSpan>, SchedulerTimeZoneEvidenceError<E>> {
    let mut cursor = request.start_utc_ms;
    // never extrapolate the first or last recorded offset beyond its reviewed range
    if cursor < REVIEWED_START_MILLIS
        || request.end_utc_ms > REVIEWED_END_MILLIS
        || cursor >= request.end_utc_ms
    {
        return Err(SchedulerTimeZoneEvidenceError::OutsideReviewedPacificRange);
    }
    let mut result = Vec::new();
    // jump between UTC transitions while preserving exact transition inclusivity
    while cursor < request.end_utc_ms {
        let (offset_seconds, next_transition_utc) =
            offset_with_next_transition(cursor.div_euclid(1000));
        // the bounded scheduler uses whole-minute offsets; the pinned Pacific range has no seconds residue
        if offset_seconds % 60 != 0 {
            return Err(SchedulerTimeZoneEvidenceError::InvalidPacificOffset);
        }
        let end = match next_transition_utc {
            Some(seconds) => seconds
                .checked_mul(1000)
                .ok_or(SchedulerTimeZoneEvidenceError::InvalidPacificOffset)?
                .min(request.end_utc_ms),
            None => request.end_utc_ms,
        };
        // reject any corrupt table that cannot advance the evidence cursor
        if end <= cursor {
            return Err(SchedulerTimeZoneEvidenceError::InvalidPacificOffset);
        }
        result.push(SchedulerUtcOffsetSpan {
            start_utc_ms: cursor,
            end_utc_ms: end,
            offset_minutes: offset_seconds / 60,
        });
        cursor = end;
    }
    Ok(result)
}

#[cfg(test)]
#[path = "current_scheduler_timezones_tests.rs"]
mod tests;
