//! Verify shared Pacific transition ownership and separate server-local evidence.

use super::*;
use crate::{
    current_scheduler_clock::{CurrentSchedulerClockError, next_scheduled_invocation},
    current_scheduler_registrations::{CalendarRegistration, SchedulerMinute},
};

const FALL_2026: i64 = 1_793_523_600_000;
const SPRING_2026: i64 = 1_772_964_000_000;
const HOUR_MS: i64 = 3_600_000;

struct LocalEvidence {
    available: bool,
    requests: Vec<SchedulerOffsetSpanRequest>,
}

impl SchedulerOffsetSpanPort for LocalEvidence {
    type Error = ();

    /// Supply only the exact caller-proven Nepal offset or a fixed error.
    fn offset_spans(
        &mut self,
        request: SchedulerOffsetSpanRequest,
    ) -> Result<Vec<SchedulerUtcOffsetSpan>, ()> {
        assert_eq!(request.time_zone, TimeZone::ServerLocal);
        self.requests.push(request);
        self.available
            .then_some(vec![SchedulerUtcOffsetSpan {
                start_utc_ms: request.start_utc_ms,
                end_utc_ms: request.end_utc_ms,
                offset_minutes: 345,
            }])
            .ok_or(())
    }
}

/// Construct the owned evidence port without reading ambient time settings.
fn timezones(available: bool) -> CurrentSchedulerTimeZones<LocalEvidence> {
    CurrentSchedulerTimeZones::new(LocalEvidence {
        available,
        requests: vec![],
    })
}

/// Project one fixed clock hour for a known timezone branch.
fn cadence(hour: u8, time_zone: TimeZone) -> CalendarRegistration {
    CalendarRegistration {
        hour: Some(hour),
        minute: SchedulerMinute::Exact(0),
        second: 0,
        time_zone,
    }
}

/// Reuse the historical TZif source across all reviewed transitions without gaps.
#[test]
fn pacific_window_is_contiguous_and_matches_the_existing_offset_owner() {
    let mut zones = timezones(false);
    let spans = zones
        .offset_spans(SchedulerOffsetSpanRequest {
            time_zone: TimeZone::AmericaLosAngeles,
            start_utc_ms: REVIEWED_START_MILLIS,
            end_utc_ms: REVIEWED_END_MILLIS,
        })
        .unwrap();
    assert_eq!(spans.len(), 77);
    let mut start = REVIEWED_START_MILLIS;
    // check both boundaries of every offset run
    for span in spans {
        assert_eq!(span.start_utc_ms, start);
        assert!(span.end_utc_ms > start);
        // no interval endpoint may select a different existing SSR offset
        for inside in [span.start_utc_ms, span.end_utc_ms - 1] {
            assert_eq!(
                span.offset_minutes * 60,
                crate::pacific_projection::offset_at_utc(inside.div_euclid(1000))
            );
        }
        start = span.end_utc_ms;
    }
    assert_eq!(start, REVIEWED_END_MILLIS);
    assert!(zones.local.requests.is_empty());
}

/// Convert the missing spring hour and repeated fall hour through the real table.
#[test]
fn pinned_transition_clock_handles_both_gap_and_repeat() {
    let mut zones = timezones(false);
    assert_eq!(
        next_scheduled_invocation(
            cadence(2, TimeZone::AmericaLosAngeles),
            SPRING_2026 - 200,
            SPRING_2026 + 25 * HOUR_MS,
            &mut zones
        ),
        Ok(SPRING_2026 + 23 * HOUR_MS)
    );
    assert_eq!(
        next_scheduled_invocation(
            cadence(1, TimeZone::AmericaLosAngeles),
            FALL_2026 - HOUR_MS,
            FALL_2026 + HOUR_MS,
            &mut zones
        ),
        Ok(FALL_2026)
    );
    assert!(zones.local.requests.is_empty());
}

/// Fail closed outside the verified Pacific projection without trying a local fallback.
#[test]
fn horizons_require_reviewed_evidence_for_the_selected_zone() {
    let mut zones = timezones(true);
    assert_eq!(
        zones.offset_spans(SchedulerOffsetSpanRequest {
            time_zone: TimeZone::AmericaLosAngeles,
            start_utc_ms: REVIEWED_END_MILLIS - 1,
            end_utc_ms: REVIEWED_END_MILLIS + 1,
        }),
        Err(SchedulerTimeZoneEvidenceError::OutsideReviewedPacificRange)
    );
    assert!(zones.local.requests.is_empty());
    assert_eq!(
        next_scheduled_invocation(cadence(6, TimeZone::ServerLocal), 0, HOUR_MS, &mut zones),
        Ok(15 * 60 * 1000)
    );
    assert_eq!(zones.local.requests.len(), 1);
    let mut unavailable = timezones(false);
    assert_eq!(
        next_scheduled_invocation(
            cadence(6, TimeZone::ServerLocal),
            0,
            HOUR_MS,
            &mut unavailable
        ),
        Err(CurrentSchedulerClockError::OffsetSpanPort(
            SchedulerTimeZoneEvidenceError::ServerLocal(())
        ))
    );
}
