use std::collections::HashMap;

use super::*;
use crate::{
    contract::{CameraLineDetectionStatus, WsfStatus},
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        early_policy::PeerTransport,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            OrdinaryParsedDispatch, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
    jobs::{
        camera_frame_status_tracker::{
            CameraFrameDateParseBoundary, CameraFrameHeadCommand, CameraFrameHeadHeaders,
            CameraFrameHeadObservation, CameraFrameHeadOutcome, CameraFramePublication,
            CameraFrameSource, CameraFrameStatusTracker,
        },
        camera_line_detection_refresh::CameraLineDetectionCacheState,
        public_camera_frame_service::PublicCameraFrameServicePort,
        public_camera_line_detection_cache::PublicCameraLineDetectionCachePort,
    },
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because every fixture request is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected WSF camera terminal codec")
    }

    /// reject codec completion because every fixture request is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected WSF camera terminal codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject JSON parsing because every selected camera request is a read.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected WSF camera terminal parser")
    }
}

/// complete actual bodyless ordinary parsing and policy admission.
fn parsed<'request>(
    method: &'request str,
    target: &'request str,
) -> OrdinaryParsedDispatch<'request, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Complete(body) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("WSF camera read did not select bodyless admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless WSF camera decoding failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.69").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 9, 6, 9, 6, 9],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

#[derive(Default)]
struct FramePort {
    cameras: HashMap<String, CameraFrameSource>,
    clock_calls: usize,
}

impl PublicCameraFrameServicePort for FramePort {
    /// resolve only configured inert camera sources.
    fn camera_by_index(&mut self, camera_id: &str) -> Option<CameraFrameSource> {
        self.cameras.get(camera_id).cloned()
    }

    /// return one distinct inert clock sample per selected occurrence.
    fn now_ms(&mut self) -> i64 {
        self.clock_calls += 1;
        100_000 + self.clock_calls as i64
    }
}

#[derive(Default)]
struct LinePort {
    clock_calls: usize,
}

impl PublicCameraLineDetectionCachePort for LinePort {
    /// return one inert clock sample per selected cache read.
    fn now_ms(&mut self) -> i64 {
        self.clock_calls += 1;
        100_000 + self.clock_calls as i64
    }

    /// construct the existing configured-empty public status shape.
    fn configured_empty_status(
        &mut self,
        camera_id: &str,
        checked_at: i64,
    ) -> CameraLineDetectionStatus {
        line_status(
            camera_id,
            checked_at as f64,
            Some("No cached line detection status"),
        )
    }
}

#[derive(Default)]
struct Status(usize);

impl super::super::wsf_public_route_wire::WsfPublicRouteStatusPort for Status {
    /// sample status only when the actual camera route finalizes a response.
    fn wsf_status(&mut self) -> WsfStatus {
        self.0 += 1;
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

struct NoDates;

impl CameraFrameDateParseBoundary for NoDates {
    /// omit Last-Modified parsing from inert HEAD observations.
    fn observed_milliseconds(&self, _: &str) -> Option<i64> {
        None
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SinkError {
    Refused,
}

#[derive(Default)]
struct Sink {
    bodies: Vec<Option<Vec<u8>>>,
    fail_status: bool,
    set: Vec<BufferedHeaderName>,
    statuses: Vec<u16>,
}

impl BufferedResponseSink for Sink {
    type Error = SinkError;

    /// retain or deliberately refuse the selected status without transmitting it.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        // fail only at the first physical writer step selected by the fixture
        if self.fail_status {
            return Err(SinkError::Refused);
        }
        self.statuses.push(status);
        Ok(())
    }

    /// retain typed set-header ownership without formatting a header.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.set.push(name);
        Ok(())
    }

    /// accept typed append-header ownership without physical output.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept the existing Vary tokens without physical output.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept typed header removal without physical output.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// copy representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// construct one public line status without provider or detection payloads.
fn line_status(camera_id: &str, checked_at: f64, error: Option<&str>) -> CameraLineDetectionStatus {
    CameraLineDetectionStatus {
        area_states: Vec::new(),
        camera_id: camera_id.into(),
        detections: None,
        image_url: format!("https://example.invalid/{camera_id}.jpg"),
        reviewed: true,
        checked_at,
        error: error.map(str::to_owned),
    }
}

/// publish one successful inert command outcome through the exact tracker owner.
fn publish(
    tracker: &mut CameraFrameStatusTracker,
    command: CameraFrameHeadCommand,
) -> CameraFramePublication {
    match tracker.observe_head(
        command,
        CameraFrameHeadOutcome::Response {
            status: 200,
            headers: CameraFrameHeadHeaders::default(),
        },
        &NoDates,
    ) {
        CameraFrameHeadObservation::Published(publication) => publication,
        CameraFrameHeadObservation::Rejected { .. } => panic!("owned command rejected"),
    }
}

/// begin one fixture without executing any returned command or pending cache task.
fn execute<'request>(
    dispatch: OrdinaryParsedDispatch<'request, ()>,
    camera_ids: &[String],
    ports: OrdinaryWsfCameraPorts<'_, FramePort, LinePort, Status>,
    sink: &mut Sink,
) -> Result<OrdinaryWsfCameraTerminal<'request, ()>, OrdinaryTerminalError<SinkError>> {
    execute_ordinary_wsf_camera_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        camera_ids,
        ports,
        Freshness::default(),
        sink,
    )
}

/// ready frame response writes immediately and retains implicit HEAD suppression.
#[test]
fn immediate_frame_response_writes_once() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut frames = FramePort::default();
    let cache = CameraLineDetectionCacheState::new();
    let mut lines = LinePort::default();
    let mut status = Status::default();
    let mut sink = Sink::default();
    let result = execute(
        parsed("HEAD", "/api/cameras/frames"),
        &[],
        OrdinaryWsfCameraPorts {
            configured_camera_ids: &[],
            frame_tracker: &mut tracker,
            frame_port: &mut frames,
            line_cache: &cache,
            line_port: &mut lines,
            status: &mut status,
        },
        &mut sink,
    )
    .unwrap();
    assert!(matches!(result, OrdinaryWsfCameraTerminal::Completed));
    assert_eq!(status.0, 1);
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies, [None]);
    assert!(sink.set.contains(&BufferedHeaderName::ContentType));
}

/// frame commands remain held until exact inert publications complete the typed observation.
#[test]
fn pending_frame_custody_completes_through_observation_writer() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut frames = FramePort {
        cameras: HashMap::from([
            (
                "A".into(),
                CameraFrameSource {
                    id: "A".into(),
                    image_url: "https://example.invalid/a.jpg".into(),
                },
            ),
            (
                "B".into(),
                CameraFrameSource {
                    id: "B".into(),
                    image_url: "https://example.invalid/b.jpg".into(),
                },
            ),
        ]),
        ..FramePort::default()
    };
    let cache = CameraLineDetectionCacheState::new();
    let mut lines = LinePort::default();
    let mut status = Status::default();
    let mut sink = Sink::default();
    let requested = ["A".to_owned(), "B".to_owned()];
    let OrdinaryWsfCameraTerminal::FramePending {
        mut commands,
        pending,
    } = execute(
        parsed("GET", "/api/cameras/frames"),
        &requested,
        OrdinaryWsfCameraPorts {
            configured_camera_ids: &[],
            frame_tracker: &mut tracker,
            frame_port: &mut frames,
            line_cache: &cache,
            line_port: &mut lines,
            status: &mut status,
        },
        &mut sink,
    )
    .unwrap()
    else {
        panic!("configured frame read did not retain custody")
    };
    assert_eq!(commands.len(), 2);
    assert!(sink.statuses.is_empty());
    assert_eq!(status.0, 0);
    let first = publish(&mut tracker, commands.remove(0));
    let retained = write_ordinary_wsf_camera_frame_observation(
        pending.observe_publication(&first, &mut status),
        Freshness::default(),
        &mut sink,
    )
    .unwrap()
    .expect("first frame publication lost pending custody");
    let OrdinaryWsfCameraFrameObservation::Pending(pending) = retained else {
        panic!("first publication changed pending observation")
    };
    assert!(sink.statuses.is_empty());
    let second = publish(&mut tracker, commands.remove(0));
    let remaining = write_ordinary_wsf_camera_frame_observation(
        pending.observe_publication(&second, &mut status),
        Freshness::default(),
        &mut sink,
    )
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(status.0, 1);
    assert_eq!(sink.statuses, [200]);
    let body = std::str::from_utf8(sink.bodies[0].as_deref().unwrap()).unwrap();
    assert!(body.contains("\"A\""));
    assert!(body.contains("\"B\""));
}

/// line-cache task custody remains held until the exact publication completes it.
#[test]
fn pending_line_custody_completes_through_observation_writer() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut frames = FramePort::default();
    let mut cache = CameraLineDetectionCacheState::new();
    let token = cache.begin_in_progress("A", 90_000);
    let mut lines = LinePort::default();
    let mut status = Status::default();
    let mut sink = Sink::default();
    let requested = ["A".to_owned()];
    let OrdinaryWsfCameraTerminal::LinePending(pending) = execute(
        parsed("GET", "/api/cameras/line-detection"),
        &requested,
        OrdinaryWsfCameraPorts {
            configured_camera_ids: &requested,
            frame_tracker: &mut tracker,
            frame_port: &mut frames,
            line_cache: &cache,
            line_port: &mut lines,
            status: &mut status,
        },
        &mut sink,
    )
    .unwrap() else {
        panic!("in-flight line read did not retain custody")
    };
    assert!(sink.statuses.is_empty());
    let publication = cache
        .complete_with_publication("A", token, 90_000, line_status("A", 90.0, None))
        .unwrap();
    let remaining = write_ordinary_wsf_camera_line_observation(
        pending.observe_publication(&publication, &mut status),
        Freshness::default(),
        &mut sink,
    )
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(status.0, 1);
    assert_eq!(sink.statuses, [200]);
    let body = std::str::from_utf8(sink.bodies[0].as_deref().unwrap()).unwrap();
    assert!(body.contains("\"A\""));
}

/// unrelated admitted WSF routes retain their exact original application owner.
#[test]
fn unrelated_admitted_request_is_preserved() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut frames = FramePort::default();
    let cache = CameraLineDetectionCacheState::new();
    let mut lines = LinePort::default();
    let mut status = Status::default();
    let mut sink = Sink::default();
    let OrdinaryWsfCameraTerminal::Other(OrdinaryParsedDispatch::Admitted(request)) = execute(
        parsed("GET", "/api/vessels"),
        &[],
        OrdinaryWsfCameraPorts {
            configured_camera_ids: &[],
            frame_tracker: &mut tracker,
            frame_port: &mut frames,
            line_cache: &cache,
            line_port: &mut lines,
            status: &mut status,
        },
        &mut sink,
    )
    .unwrap() else {
        panic!("unrelated admitted request changed ownership")
    };
    assert_eq!(request.ingress().request().target, "/api/vessels");
    assert_eq!(frames.clock_calls, 0);
    assert_eq!(lines.clock_calls, 0);
    assert_eq!(status.0, 0);
    assert!(sink.statuses.is_empty());
}

/// held preflight bypasses camera selection and retains its exact parser-owned variant.
#[test]
fn held_preflight_is_preserved_without_effects() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut frames = FramePort::default();
    let cache = CameraLineDetectionCacheState::new();
    let mut lines = LinePort::default();
    let mut status = Status::default();
    let mut sink = Sink::default();
    let OrdinaryWsfCameraTerminal::Other(remaining) = execute(
        parsed("OPTIONS", "/api/cameras/frames"),
        &[],
        OrdinaryWsfCameraPorts {
            configured_camera_ids: &[],
            frame_tracker: &mut tracker,
            frame_port: &mut frames,
            line_cache: &cache,
            line_port: &mut lines,
            status: &mut status,
        },
        &mut sink,
    )
    .unwrap() else {
        panic!("held preflight changed ownership")
    };
    assert!(matches!(
        remaining,
        OrdinaryParsedDispatch::PreflightHeld { .. }
    ));
    assert_eq!(frames.clock_calls, 0);
    assert_eq!(lines.clock_calls, 0);
    assert_eq!(status.0, 0);
    assert!(sink.statuses.is_empty());
}

/// immediate writer failure returns through the common typed terminal error.
#[test]
fn sink_error_is_typed_without_pending_fallback() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut frames = FramePort::default();
    let cache = CameraLineDetectionCacheState::new();
    let mut lines = LinePort::default();
    let mut status = Status::default();
    let mut sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let error = match execute(
        parsed("HEAD", "/api/cameras/frames"),
        &[],
        OrdinaryWsfCameraPorts {
            configured_camera_ids: &[],
            frame_tracker: &mut tracker,
            frame_port: &mut frames,
            line_cache: &cache,
            line_port: &mut lines,
            status: &mut status,
        },
        &mut sink,
    ) {
        Ok(_) => panic!("sink refusal unexpectedly succeeded"),
        Err(error) => error,
    };
    assert!(matches!(
        error,
        OrdinaryTerminalError::Output(SinkError::Refused)
    ));
    assert_eq!(status.0, 1);
    assert!(sink.statuses.is_empty());
}
