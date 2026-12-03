use std::cell::Cell;

use super::*;
use crate::jobs::camera_frame_status_tracker::{
    CameraFrameHeadHeaders, CameraFrameSource, CameraFrameStatusReadStart,
    begin_camera_frame_status_read,
};

struct Zone {
    calls: Cell<usize>,
    identity: &'static str,
    panic_on_call: bool,
    result: Option<i64>,
}

impl Zone {
    /// Build one frozen-zone fixture with an optional exact conversion.
    fn new(result: Option<i64>) -> Self {
        Self {
            calls: Cell::new(0),
            identity: "America/Los_Angeles@fixture",
            panic_on_call: false,
            result,
        }
    }

    /// Build a fixture that proves no local conversion was attempted.
    fn forbidden() -> Self {
        Self {
            calls: Cell::new(0),
            identity: "America/Los_Angeles@fixture",
            panic_on_call: true,
            result: None,
        }
    }
}

impl CameraFrameFrozenZoneConversion for Zone {
    /// Return the explicitly frozen fixture identity.
    fn frozen_zone_identity(&self) -> &'static str {
        self.identity
    }

    /// Record and return only the configured local-wall-time conversion.
    fn local_wall_time_to_utc_milliseconds(&self, _naive_epoch_ms: i64) -> Option<i64> {
        self.calls.set(self.calls.get() + 1);
        // forbidden fixtures prove non-local paths never request a zone conversion
        if self.panic_on_call {
            panic!("unexpected local time conversion");
        }
        self.result
    }
}

struct V8Observation {
    calls: Cell<usize>,
    expected_raw: &'static str,
    result: CameraFrameV8DateObservation,
}

impl V8Observation {
    /// Build one pure exact-raw compatibility observation.
    fn new(expected_raw: &'static str, result: CameraFrameV8DateObservation) -> Self {
        Self {
            calls: Cell::new(0),
            expected_raw,
            result,
        }
    }
}

impl CameraFrameV8DateObservationPort for V8Observation {
    /// Return the held V8 result only for the exact retained header.
    fn observe_v8_date(&self, raw_header: &str) -> CameraFrameV8DateObservation {
        assert_eq!(raw_header, self.expected_raw);
        self.calls.set(self.calls.get() + 1);
        self.result
    }
}

/// Reserve one move-only HEAD command without executing transport.
fn command(
    tracker: &mut CameraFrameStatusTracker,
    camera_id: &str,
    now_ms: i64,
) -> CameraFrameHeadCommand {
    let CameraFrameStatusReadStart::Pending { mut commands, .. } = begin_camera_frame_status_read(
        tracker,
        vec![CameraFrameSource {
            id: camera_id.to_owned(),
            image_url: format!("https://frames/{camera_id}.jpg"),
        }],
        || now_ms,
    ) else {
        panic!("new camera must produce one exact HEAD command");
    };
    assert_eq!(commands.len(), 1);
    commands.remove(0)
}

/// Build one successful response retaining the raw Last-Modified validator.
fn response(raw_last_modified: &str) -> CameraFrameHeadOutcome {
    CameraFrameHeadOutcome::Response {
        status: 200,
        headers: CameraFrameHeadHeaders {
            etag: Some("etag".to_owned()),
            last_modified: Some(raw_last_modified.to_owned()),
            content_length: Some("10".to_owned()),
        },
    }
}

/// Require one exact publication result.
fn published(observation: CameraFrameHeaderObservation) -> CameraFramePublication {
    match observation {
        CameraFrameHeaderObservation::Published(publication) => publication,
        CameraFrameHeaderObservation::Pending(_) => panic!("expected resolved date publication"),
        CameraFrameHeaderObservation::Rejected { .. } => {
            panic!("expected exact tracker ownership")
        }
    }
}

/// Require unresolved compatibility custody.
fn require_pending(observation: CameraFrameHeaderObservation) -> PendingCameraFrameDateObservation {
    match observation {
        CameraFrameHeaderObservation::Pending(pending) => pending,
        CameraFrameHeaderObservation::Published(_) => panic!("expected unresolved date custody"),
        CameraFrameHeaderObservation::Rejected { .. } => {
            panic!("expected exact pending command custody")
        }
    }
}

#[test]
fn native_standard_iso_invalid_epoch_and_negative_dates_publish_exactly() {
    let mut tracker = CameraFrameStatusTracker::new();
    let zone = Zone::forbidden();
    let cases = [
        ("epoch", "Thu, 01 Jan 1970 00:00:00 GMT", 100.0),
        ("negative", "Wed, 31 Dec 1969 23:59:59 GMT", -1.0),
        ("iso-floor", "1969-12-31T23:59:59.999Z", -1.0),
        ("nan", "NaN", 100.0),
        ("invalid", "not-a-date", 100.0),
    ];
    // every recognized or known-invalid source value completes without a zone fallback
    for (camera_id, raw, expected_updated_at) in cases {
        let exact_command = command(&mut tracker, camera_id, 100_000);
        let _publication = published(observe_camera_frame_head(
            &mut tracker,
            exact_command,
            response(raw),
            &zone,
        ));
        let status = tracker.status(camera_id).expect("published camera status");
        assert_eq!(status.frame_updated_at, Some(expected_updated_at));
        assert_eq!(status.error, None);
        assert_eq!(
            status.frame_token.as_deref(),
            Some(format!("etag|{raw}|10").as_str())
        );
    }
    assert_eq!(zone.calls.get(), 0);
}

#[test]
fn local_wall_time_uses_only_injected_frozen_zone_or_remains_pending() {
    let raw = "1970-01-01T00:00:00";
    let mut tracker = CameraFrameStatusTracker::new();
    let zone = Zone::new(Some(28_800_000));
    let exact_command = command(&mut tracker, "local", 100_000);
    let _publication = published(observe_camera_frame_head(
        &mut tracker,
        exact_command,
        response(raw),
        &zone,
    ));
    assert_eq!(
        tracker.status("local").unwrap().frame_updated_at,
        Some(28_800.0)
    );
    assert_eq!(zone.calls.get(), 1);

    let unavailable_zone = Zone::new(None);
    let exact_command = command(&mut tracker, "pending-local", 100_000);
    let pending = require_pending(observe_camera_frame_head(
        &mut tracker,
        exact_command,
        response(raw),
        &unavailable_zone,
    ));
    assert_eq!(pending.camera_id(), "pending-local");
    assert_eq!(pending.url(), "https://frames/pending-local.jpg");
    assert_eq!(pending.status(), 200);
    assert_eq!(pending.headers().last_modified.as_deref(), Some(raw));
    assert_eq!(
        pending.reason(),
        CameraFramePendingDateReason::LocalWallTimeUnavailable {
            naive_epoch_ms: 0,
            frozen_zone_identity: "America/Los_Angeles@fixture",
        }
    );
    let observer = V8Observation::new(raw, CameraFrameV8DateObservation::Milliseconds(28_800_000));
    let _publication = published(pending.observe_v8(&mut tracker, &observer));
    assert_eq!(observer.calls.get(), 1);
    assert_eq!(
        tracker.status("pending-local").unwrap().frame_updated_at,
        Some(28_800.0)
    );
}

#[test]
fn unclassified_v8_date_stays_pending_until_exact_compatibility_result() {
    let raw = "Wed, 21 Oct 2015 07:28:60.5 GMT";
    let mut tracker = CameraFrameStatusTracker::new();
    let zone = Zone::forbidden();
    let exact_command = command(&mut tracker, "v8", 100_000);
    let pending = require_pending(observe_camera_frame_head(
        &mut tracker,
        exact_command,
        response(raw),
        &zone,
    ));
    assert_eq!(pending.reason(), CameraFramePendingDateReason::Unclassified);
    assert!(tracker.status("v8").is_none());

    let unavailable = V8Observation::new(raw, CameraFrameV8DateObservation::Unavailable);
    let pending = require_pending(pending.observe_v8(&mut tracker, &unavailable));
    assert_eq!(unavailable.calls.get(), 1);
    assert!(tracker.status("v8").is_none());

    let exact = V8Observation::new(
        raw,
        CameraFrameV8DateObservation::Milliseconds(1_445_412_485_000),
    );
    let _publication = published(pending.observe_v8(&mut tracker, &exact));
    assert_eq!(exact.calls.get(), 1);
    assert_eq!(
        tracker.status("v8").unwrap().frame_updated_at,
        Some(1_445_412_485.0)
    );
    assert_eq!(zone.calls.get(), 0);
}

#[test]
fn pending_command_cannot_publish_through_a_foreign_tracker() {
    let raw = "Wed, 21 Oct 2015 07:28:60.5 GMT";
    let mut owner = CameraFrameStatusTracker::new();
    let mut foreign = CameraFrameStatusTracker::new();
    let zone = Zone::forbidden();
    let exact_command = command(&mut owner, "A", 100_000);
    let pending = require_pending(observe_camera_frame_head(
        &mut owner,
        exact_command,
        response(raw),
        &zone,
    ));
    let exact = V8Observation::new(
        raw,
        CameraFrameV8DateObservation::Milliseconds(1_445_412_485_000),
    );
    let CameraFrameHeaderObservation::Rejected { command, outcome } =
        pending.observe_v8(&mut foreign, &exact)
    else {
        panic!("foreign tracker must return exact command and raw outcome custody");
    };
    assert!(foreign.status("A").is_none());

    let pending = require_pending(observe_camera_frame_head(
        &mut owner, command, outcome, &zone,
    ));
    let _publication = published(pending.observe_v8(&mut owner, &exact));
    assert_eq!(
        owner.status("A").unwrap().frame_updated_at,
        Some(1_445_412_485.0)
    );
}

#[test]
fn non_success_and_provider_failure_never_request_date_or_zone_decoding() {
    let raw = "1970-01-01T00:00:00";
    let mut tracker = CameraFrameStatusTracker::new();
    let zone = Zone::forbidden();
    let non_success = command(&mut tracker, "status", 100_000);
    let _publication = published(observe_camera_frame_head(
        &mut tracker,
        non_success,
        CameraFrameHeadOutcome::Response {
            status: 418,
            headers: CameraFrameHeadHeaders {
                etag: None,
                last_modified: Some(raw.to_owned()),
                content_length: None,
            },
        },
        &zone,
    ));
    assert_eq!(
        tracker.status("status").unwrap().error.as_deref(),
        Some("HEAD 418")
    );

    let provider_failure = command(&mut tracker, "provider", 100_000);
    let _publication = published(observe_camera_frame_head(
        &mut tracker,
        provider_failure,
        CameraFrameHeadOutcome::Failure {
            error: "AbortError: deadline".to_owned(),
        },
        &zone,
    ));
    assert_eq!(
        tracker.status("provider").unwrap().error.as_deref(),
        Some("AbortError: deadline")
    );
    assert_eq!(zone.calls.get(), 0);
}

#[test]
fn recognized_date_reuses_tracker_rejection_without_forging_identity() {
    let raw = "Thu, 01 Jan 1970 00:00:01 GMT";
    let mut owner = CameraFrameStatusTracker::new();
    let mut foreign = CameraFrameStatusTracker::new();
    let zone = Zone::forbidden();
    let exact_command = command(&mut owner, "A", 100_000);
    let CameraFrameHeaderObservation::Rejected { command, outcome } =
        observe_camera_frame_head(&mut foreign, exact_command, response(raw), &zone)
    else {
        panic!("foreign recognized command must retain tracker rejection custody");
    };
    assert!(foreign.status("A").is_none());
    let _publication = published(observe_camera_frame_head(
        &mut owner, command, outcome, &zone,
    ));
    assert_eq!(owner.status("A").unwrap().frame_updated_at, Some(1.0));
}
