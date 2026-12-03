//! exact HTTP date observation bridge for move-only camera frame HEAD commands

use super::camera_frame_status_tracker::{
    CameraFrameDateParseBoundary, CameraFrameHeadCommand, CameraFrameHeadObservation,
    CameraFrameHeadOutcome, CameraFramePublication, CameraFrameStatusTracker,
};
use crate::http::http_date::{DateDecodeError, HeaderDate, parse_header_date};

/// Resolve timezone-less source dates only through one explicitly frozen zone.
pub trait CameraFrameFrozenZoneConversion {
    /// Identify the frozen process zone used for this conversion.
    fn frozen_zone_identity(&self) -> &'static str;

    /// Convert one naive epoch-shaped local wall time into UTC milliseconds.
    fn local_wall_time_to_utc_milliseconds(&self, naive_epoch_ms: i64) -> Option<i64>;
}

/// Explain why the native decoder cannot yet finish an exact Date.parse decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraFramePendingDateReason {
    Unclassified,
    LocalWallTimeUnavailable {
        naive_epoch_ms: i64,
        frozen_zone_identity: &'static str,
    },
}

/// Require the injected compatibility boundary to observe this exact raw header value.
pub trait CameraFrameV8DateObservationPort {
    /// Return the actual V8 Date.parse observation or retain unresolved custody.
    fn observe_v8_date(&self, raw_header: &str) -> CameraFrameV8DateObservation;
}

/// Represent the complete externally observed V8 Date.parse result space.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraFrameV8DateObservation {
    Unavailable,
    Invalid,
    Milliseconds(i64),
}

/// Retain one exact command and every raw header until compatibility is observed.
#[must_use = "pending date observations retain the only exact frame command custody"]
pub struct PendingCameraFrameDateObservation {
    command: CameraFrameHeadCommand,
    headers: super::camera_frame_status_tracker::CameraFrameHeadHeaders,
    reason: CameraFramePendingDateReason,
    status: u16,
}

impl PendingCameraFrameDateObservation {
    /// Borrow the exact camera id without exposing command authority.
    pub fn camera_id(&self) -> &str {
        self.command.camera_id()
    }

    /// Borrow the exact configured URL without exposing command authority.
    pub fn url(&self) -> &str {
        self.command.url()
    }

    /// Borrow every original response header retained for the eventual publication.
    pub const fn headers(&self) -> &super::camera_frame_status_tracker::CameraFrameHeadHeaders {
        &self.headers
    }

    /// Return the exact successful HTTP status retained with these headers.
    pub const fn status(&self) -> u16 {
        self.status
    }

    /// Return the unresolved native decode reason.
    pub const fn reason(&self) -> CameraFramePendingDateReason {
        self.reason
    }

    /// Finish only from an explicit V8-compatible observation of this raw header.
    pub fn observe_v8<P: CameraFrameV8DateObservationPort>(
        self,
        tracker: &mut CameraFrameStatusTracker,
        port: &P,
    ) -> CameraFrameHeaderObservation {
        let raw_header = self
            .headers
            .last_modified
            .as_deref()
            .expect("pending date custody always retains its raw header");
        match port.observe_v8_date(raw_header) {
            CameraFrameV8DateObservation::Unavailable => {
                CameraFrameHeaderObservation::Pending(self)
            }
            CameraFrameV8DateObservation::Invalid => {
                complete_observation(tracker, self.command, self.status, self.headers, None)
            }
            CameraFrameV8DateObservation::Milliseconds(milliseconds) => complete_observation(
                tracker,
                self.command,
                self.status,
                self.headers,
                Some(milliseconds),
            ),
        }
    }
}

/// Return publication, unresolved custody or the tracker's exact rejection custody.
pub enum CameraFrameHeaderObservation {
    Published(CameraFramePublication),
    Pending(PendingCameraFrameDateObservation),
    Rejected {
        command: CameraFrameHeadCommand,
        outcome: CameraFrameHeadOutcome,
    },
}

/// Decode one observed HEAD result without performing transport, clock or zone fallback.
pub fn observe_camera_frame_head<Z: CameraFrameFrozenZoneConversion>(
    tracker: &mut CameraFrameStatusTracker,
    command: CameraFrameHeadCommand,
    outcome: CameraFrameHeadOutcome,
    zone: &Z,
) -> CameraFrameHeaderObservation {
    let CameraFrameHeadOutcome::Response { status, headers } = outcome else {
        return map_tracker_observation(tracker.observe_head(command, outcome, &FixedDate(None)));
    };
    // non-success responses become exact HEAD errors before any Date.parse work
    if !(200..300).contains(&status) {
        return map_tracker_observation(tracker.observe_head(
            command,
            CameraFrameHeadOutcome::Response { status, headers },
            &FixedDate(None),
        ));
    }
    let decoded = parse_header_date(headers.last_modified.as_deref());
    let resolved =
        decoded.resolve(|naive_epoch_ms| zone.local_wall_time_to_utc_milliseconds(naive_epoch_ms));
    match resolved {
        Ok(milliseconds) => complete_observation(tracker, command, status, headers, milliseconds),
        Err(DateDecodeError::Unclassified) => {
            CameraFrameHeaderObservation::Pending(PendingCameraFrameDateObservation {
                command,
                headers,
                reason: CameraFramePendingDateReason::Unclassified,
                status,
            })
        }
        Err(DateDecodeError::LocalTimeUnavailable) => {
            let HeaderDate::LocalWallTime { naive_epoch_ms } = decoded else {
                unreachable!("local conversion failure requires a local wall-time date");
            };
            CameraFrameHeaderObservation::Pending(PendingCameraFrameDateObservation {
                command,
                headers,
                reason: CameraFramePendingDateReason::LocalWallTimeUnavailable {
                    naive_epoch_ms,
                    frozen_zone_identity: zone.frozen_zone_identity(),
                },
                status,
            })
        }
    }
}

struct FixedDate(Option<i64>);

impl CameraFrameDateParseBoundary for FixedDate {
    /// Return only the already-decoded observation bound to this exact outcome.
    fn observed_milliseconds(&self, _value: &str) -> Option<i64> {
        self.0
    }
}

/// Publish one successful raw response through the frozen tracker exactly once.
fn complete_observation(
    tracker: &mut CameraFrameStatusTracker,
    command: CameraFrameHeadCommand,
    status: u16,
    headers: super::camera_frame_status_tracker::CameraFrameHeadHeaders,
    milliseconds: Option<i64>,
) -> CameraFrameHeaderObservation {
    map_tracker_observation(tracker.observe_head(
        command,
        CameraFrameHeadOutcome::Response { status, headers },
        &FixedDate(milliseconds),
    ))
}

/// Preserve the accepted tracker's exact publication or rejection ownership result.
fn map_tracker_observation(
    observation: CameraFrameHeadObservation,
) -> CameraFrameHeaderObservation {
    match observation {
        CameraFrameHeadObservation::Published(publication) => {
            CameraFrameHeaderObservation::Published(publication)
        }
        CameraFrameHeadObservation::Rejected { command, outcome } => {
            CameraFrameHeaderObservation::Rejected { command, outcome }
        }
    }
}

#[cfg(test)]
#[path = "camera_frame_header_observation_tests.rs"]
mod tests;
