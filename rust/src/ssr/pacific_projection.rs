//! One reviewed Pacific transition owner for service days and cache windows.

#[path = "refresh_window_transitions.rs"]
mod transitions;

pub const REVIEWED_START_MILLIS: i64 = transitions::REVIEWED_START_MILLIS;
pub const REVIEWED_END_MILLIS: i64 = transitions::REVIEWED_END_MILLIS;

/// Look up an offset within the reviewed transition table and its mapped boundaries.
pub fn offset_at_utc(utc_seconds: i64) -> i32 {
    offset_with_next_transition(utc_seconds).0
}

/// Return one offset and the next recorded transition, with range admission left to the caller.
pub fn offset_with_next_transition(utc_seconds: i64) -> (i32, Option<i64>) {
    let index =
        transitions::TRANSITIONS.partition_point(|(transition, _)| *transition <= utc_seconds);
    // before the first included transition the pinned base offset is authoritative
    let current = if index == 0 {
        transitions::BASE_OFFSET_SECONDS
    } else {
        transitions::TRANSITIONS[index - 1].1
    };
    (
        current,
        transitions::TRANSITIONS
            .get(index)
            .map(|transition| transition.0),
    )
}
