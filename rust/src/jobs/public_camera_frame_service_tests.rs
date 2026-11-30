use std::collections::{BTreeMap, HashMap};

use super::*;
use crate::api::camera_frames::{
    CameraFrameApiEnvelope, CameraFrameReadOutcome, CameraFrameResponseBody,
    assemble_public_camera_frames, handle_get_camera_frames,
};
use crate::contract::CameraFrameStatus;
use crate::jobs::camera_frame_status_tracker::{
    CameraFrameDateParseBoundary, CameraFrameHeadHeaders, CameraFrameHeadObservation,
    CameraFrameHeadOutcome,
};

#[derive(Default)]
struct Port {
    cameras: HashMap<String, CameraFrameSource>,
    clock_calls: usize,
    lookup_calls: Vec<String>,
    now_ms: Vec<i64>,
}

impl PublicCameraFrameServicePort for Port {
    /// Resolve one configured fixture while recording every source map occurrence.
    fn camera_by_index(&mut self, camera_id: &str) -> Option<CameraFrameSource> {
        self.lookup_calls.push(camera_id.to_owned());
        self.cameras.get(camera_id).cloned()
    }

    /// Return one clock sample for each already selected known occurrence.
    fn now_ms(&mut self) -> i64 {
        let value = self.now_ms[self.clock_calls];
        self.clock_calls += 1;
        value
    }
}

struct NoDates;

impl CameraFrameDateParseBoundary for NoDates {
    /// Model an invalid or absent Date.parse result without transport work.
    fn observed_milliseconds(&self, _value: &str) -> Option<i64> {
        None
    }
}

/// Build one configured source fixture.
fn source(id: &str, url: &str) -> CameraFrameSource {
    CameraFrameSource {
        id: id.to_owned(),
        image_url: url.to_owned(),
    }
}

/// Build one generated frame DTO for pure envelope decisions.
fn status(camera_id: &str, frame_updated_at: Option<f64>) -> CameraFrameStatus {
    CameraFrameStatus {
        camera_id: camera_id.to_owned(),
        checked_at: 100.0,
        error: None,
        frame_token: Some(format!("token-{camera_id}")),
        frame_updated_at,
        image_url: format!("https://frames/{camera_id}.jpg"),
        is_stale: false,
    }
}

/// Extract actual HEAD intents and pending service custody.
fn pending(
    start: PublicCameraFrameServiceStart,
) -> (
    Vec<CameraFrameHeadCommand>,
    PendingPublicCameraFrameServiceRead,
) {
    match start {
        PublicCameraFrameServiceStart::Pending { commands, read } => (commands, read),
        PublicCameraFrameServiceStart::Ready(_) => panic!("expected pending frame service"),
    }
}

/// Publish one exact tracker command without executing HTTP.
fn publish(
    tracker: &mut CameraFrameStatusTracker,
    command: CameraFrameHeadCommand,
    outcome: CameraFrameHeadOutcome,
) -> CameraFramePublication {
    match tracker.observe_head(command, outcome, &NoDates) {
        CameraFrameHeadObservation::Published(publication) => publication,
        CameraFrameHeadObservation::Rejected { .. } => panic!("expected exact command owner"),
    }
}

/// Extract one settled service result.
fn completed(observation: PublicCameraFrameServiceObservation) -> PublicCameraFrameServiceResult {
    match observation {
        PublicCameraFrameServiceObservation::Completed(result) => result,
        PublicCameraFrameServiceObservation::Pending => panic!("expected completed service"),
        PublicCameraFrameServiceObservation::Rejected => panic!("expected exact publication"),
        PublicCameraFrameServiceObservation::NotPending => panic!("expected pending custody"),
    }
}

/// Return one ordinary successful HEAD outcome.
fn ok() -> CameraFrameHeadOutcome {
    CameraFrameHeadOutcome::Response {
        status: 200,
        headers: CameraFrameHeadHeaders::default(),
    }
}

/// Return a stable WSF wrapper fixture.
fn wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

#[test]
fn selection_drops_unknowns_before_clock_and_preserves_duplicate_order() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut port = Port {
        cameras: HashMap::from([
            ("10".to_owned(), source("10", "https://frames/10.jpg")),
            ("x".to_owned(), source("x", "https://frames/x.jpg")),
            ("2".to_owned(), source("2", "https://frames/2.jpg")),
        ]),
        now_ms: vec![10_000, 10_001, 10_002, 10_003],
        ..Port::default()
    };
    let requested = ["missing", "10", "x", "2", "10", "also-missing"].map(String::from);
    let (mut commands, mut read) = pending(begin_public_camera_frame_service(
        &mut tracker,
        &requested,
        &mut port,
    ));

    assert_eq!(
        port.lookup_calls,
        ["missing", "10", "x", "2", "10", "also-missing"]
    );
    assert_eq!(port.clock_calls, 4);
    assert_eq!(commands.len(), 3);
    assert_eq!(commands[0].camera_id(), "10");
    assert_eq!(commands[1].camera_id(), "x");
    assert_eq!(commands[2].camera_id(), "2");
    assert_eq!(commands[0].timeout_ms(), 5_000);

    let ten = commands.remove(0);
    let x = commands.remove(0);
    let two = commands.remove(0);
    let x_publication = publish(&mut tracker, x, ok());
    assert!(matches!(
        read.observe_publication(&x_publication),
        PublicCameraFrameServiceObservation::Pending
    ));
    let two_publication = publish(&mut tracker, two, ok());
    assert!(matches!(
        read.observe_publication(&two_publication),
        PublicCameraFrameServiceObservation::Pending
    ));
    let ten_publication = publish(&mut tracker, ten, ok());
    let result = completed(read.observe_publication(&ten_publication));
    assert_eq!(result.ordered_camera_ids(), ["2", "10", "x"]);
    assert_eq!(result.envelope().frames.len(), 3);
    assert_eq!(
        result.source_timestamp(),
        PublicCameraFrameSourceTimestamp::Missing
    );

    let effects_before_api = (port.lookup_calls.len(), port.clock_calls);
    let api = result.into_api_response(wsf_status());
    assert_eq!(
        (port.lookup_calls.len(), port.clock_calls),
        effects_before_api
    );
    assert_eq!(api.ordered_camera_ids, ["2", "10", "x"]);
    assert_eq!(api.response.metadata.status, 200);
    assert_eq!(
        javascript_object_key_order(
            &["4294967295", "01", "0", "4294967294", "tail"].map(String::from)
        ),
        ["0", "4294967294", "4294967295", "01", "tail"]
    );
}

#[test]
fn empty_and_unknown_only_inputs_resolve_without_clock_or_head() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut empty_port = Port::default();
    let PublicCameraFrameServiceStart::Ready(empty) =
        begin_public_camera_frame_service(&mut tracker, &[], &mut empty_port)
    else {
        panic!("empty tracker call must resolve synchronously");
    };
    assert!(empty.envelope().frames.is_empty());
    assert_eq!(empty.envelope().source_updated_at, None);
    assert!(empty_port.lookup_calls.is_empty());
    assert_eq!(empty_port.clock_calls, 0);

    let mut unknown_port = Port::default();
    let PublicCameraFrameServiceStart::Ready(unknown) = begin_public_camera_frame_service(
        &mut tracker,
        &["missing".to_owned(), "missing".to_owned()],
        &mut unknown_port,
    ) else {
        panic!("unknown-only selection must still invoke an empty tracker read");
    };
    assert!(unknown.envelope().frames.is_empty());
    assert_eq!(unknown_port.lookup_calls, ["missing", "missing"]);
    assert_eq!(unknown_port.clock_calls, 0);
}

#[test]
fn foreign_publication_surfaces_rejection_without_consuming_waiter() {
    let mut owner = CameraFrameStatusTracker::new();
    let mut foreign = CameraFrameStatusTracker::new();
    let mut owner_port = Port {
        cameras: HashMap::from([("A".to_owned(), source("A", "https://frames/a.jpg"))]),
        now_ms: vec![1_000],
        ..Port::default()
    };
    let mut foreign_port = Port {
        cameras: HashMap::from([("A".to_owned(), source("A", "https://frames/other.jpg"))]),
        now_ms: vec![1_000],
        ..Port::default()
    };
    let (mut owner_commands, mut owner_read) = pending(begin_public_camera_frame_service(
        &mut owner,
        &["A".to_owned()],
        &mut owner_port,
    ));
    let (mut foreign_commands, mut foreign_read) = pending(begin_public_camera_frame_service(
        &mut foreign,
        &["A".to_owned()],
        &mut foreign_port,
    ));
    let foreign_publication = publish(&mut foreign, foreign_commands.remove(0), ok());
    assert!(matches!(
        owner_read.observe_publication(&foreign_publication),
        PublicCameraFrameServiceObservation::Rejected
    ));
    let foreign_result = completed(foreign_read.observe_publication(&foreign_publication));
    assert_eq!(
        foreign_result.envelope().frames["A"].image_url,
        "https://frames/other.jpg"
    );

    let owner_publication = publish(&mut owner, owner_commands.remove(0), ok());
    let owner_result = completed(owner_read.observe_publication(&owner_publication));
    assert_eq!(
        owner_result.envelope().frames["A"].image_url,
        "https://frames/a.jpg"
    );
}

#[test]
fn head_failure_becomes_one_exact_public_status_without_retry() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut port = Port {
        cameras: HashMap::from([("A".to_owned(), source("A", "https://frames/a.jpg"))]),
        now_ms: vec![10_000],
        ..Port::default()
    };
    let (mut commands, mut read) = pending(begin_public_camera_frame_service(
        &mut tracker,
        &["A".to_owned()],
        &mut port,
    ));
    assert_eq!(commands.len(), 1);
    let publication = publish(
        &mut tracker,
        commands.remove(0),
        CameraFrameHeadOutcome::Response {
            status: 418,
            headers: CameraFrameHeadHeaders::default(),
        },
    );
    let result = completed(read.observe_publication(&publication));
    assert_eq!(
        result.envelope().frames["A"].error.as_deref(),
        Some("HEAD 418")
    );
    assert_eq!(result.envelope().frames["A"].frame_updated_at, None);
    assert_eq!(result.envelope().source_updated_at, None);
    assert_eq!(port.clock_calls, 1);
}

#[test]
fn envelope_min_matches_javascript_nan_and_signed_zero() {
    let mut zero_frames = BTreeMap::new();
    zero_frames.insert("A".to_owned(), status("A", Some(0.0)));
    zero_frames.insert("B".to_owned(), status("B", Some(-0.0)));
    zero_frames.insert("C".to_owned(), status("C", None));
    let zero = assemble_public_camera_frames(zero_frames)
        .source_updated_at
        .expect("numeric values produce a source time");
    assert_eq!(zero, 0.0);
    assert!(zero.is_sign_negative());
    let mut reverse_zero_frames = BTreeMap::new();
    reverse_zero_frames.insert("A".to_owned(), status("A", Some(-0.0)));
    reverse_zero_frames.insert("B".to_owned(), status("B", Some(0.0)));
    let reverse_zero = assemble_public_camera_frames(reverse_zero_frames)
        .source_updated_at
        .expect("reversed signed zero values produce a source time");
    assert!(reverse_zero.is_sign_negative());

    let mut nan_frames = BTreeMap::new();
    nan_frames.insert("A".to_owned(), status("A", Some(f64::NAN)));
    nan_frames.insert("B".to_owned(), status("B", Some(-5.0)));
    let nan = assemble_public_camera_frames(nan_frames)
        .source_updated_at
        .expect("typed NaN remains a numeric source field");
    assert!(nan.is_nan());
    assert_eq!(
        classify_source_timestamp(Some(nan)),
        PublicCameraFrameSourceTimestamp::NotANumber
    );
    let mut handler_frames = BTreeMap::new();
    handler_frames.insert("A".to_owned(), status("A", Some(f64::NAN)));
    handler_frames.insert("B".to_owned(), status("B", Some(-5.0)));
    let handler = handle_get_camera_frames(
        CameraFrameReadOutcome::Completed(handler_frames),
        wsf_status(),
    );
    let CameraFrameApiEnvelope::Route {
        body: CameraFrameResponseBody::Frames(handler_envelope),
        ..
    } = handler.envelope
    else {
        panic!("existing completed handler must retain its route shape");
    };
    assert!(
        handler_envelope
            .source_updated_at
            .expect("handler retains typed numeric source")
            .is_nan()
    );
}

#[test]
fn preassembled_envelope_enters_api_without_recomputation_or_effects() {
    let mut frames = BTreeMap::new();
    frames.insert("B".to_owned(), status("B", Some(10.0)));
    let result = PublicCameraFrameServiceResult {
        envelope: CameraFrameStatusEnvelope {
            frames,
            source_updated_at: Some(-0.0),
        },
        ordered_camera_ids: vec!["B".to_owned()],
        source_timestamp: PublicCameraFrameSourceTimestamp::Numeric(-0.0),
    };
    let api = result.into_api_response(wsf_status());
    let CameraFrameApiEnvelope::Route {
        wsf_status: actual_status,
        body: CameraFrameResponseBody::Frames(envelope),
    } = api.response.envelope
    else {
        panic!("completed service result must use the existing success route envelope");
    };
    assert_eq!(actual_status, wsf_status());
    assert!(
        envelope
            .source_updated_at
            .expect("preassembled timestamp")
            .is_sign_negative()
    );
    assert_eq!(api.ordered_camera_ids, ["B"]);
    let PublicCameraFrameSourceTimestamp::Numeric(observed) = api.source_timestamp else {
        panic!("negative zero remains an explicit numeric timestamp observation");
    };
    assert!(observed.is_sign_negative());
}
