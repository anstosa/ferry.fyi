use super::*;
use crate::{
    contract::{CameraLineDetectionStatus, WsfStatus},
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response::ContentLengthPlan,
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
            CameraFrameDateParseBoundary, CameraFrameHeadHeaders, CameraFrameHeadObservation,
            CameraFrameHeadOutcome, CameraFrameSource,
        },
        public_camera_frame_service::PublicCameraFrameServicePort,
        public_camera_line_detection_cache::PublicCameraLineDetectionCachePort,
    },
};
use std::collections::HashMap;

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Bodyless reads never need a physical codec.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec")
    }

    /// Bodyless reads never need codec completion.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Bodyless reads fall through the common JSON parser.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected read parser")
    }
}

#[derive(Default)]
struct FramePort {
    cameras: HashMap<String, CameraFrameSource>,
    clock_calls: usize,
}

impl PublicCameraFrameServicePort for FramePort {
    /// Resolve only configured inert camera sources.
    fn camera_by_index(&mut self, camera_id: &str) -> Option<CameraFrameSource> {
        self.cameras.get(camera_id).cloned()
    }

    /// Return one distinct inert clock sample per selected occurrence.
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
    /// Return one inert clock sample per selected cache read.
    fn now_ms(&mut self) -> i64 {
        self.clock_calls += 1;
        100_000 + self.clock_calls as i64
    }

    /// Construct the existing configured-empty public status shape.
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

impl WsfPublicRouteStatusPort for Status {
    /// Observe status only when the actual route serializes its final response.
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
    /// Omit Last-Modified parsing from inert HEAD fixtures.
    fn observed_milliseconds(&self, _: &str) -> Option<i64> {
        None
    }
}

/// Build one real admitted ordinary request without physical middleware effects.
fn admitted<'a>(method: &'a str, target: &'a str) -> BoundOrdinaryApplicationRequest<'a, ()> {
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("no codec") },
    ) else {
        panic!("read body ownership")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("read parser fallthrough"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
                now_ms: 1_000,
                partition_digest: [0; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("admission must not sample status"),
        )
        .unwrap()
    else {
        panic!("ordinary read admission")
    };
    request
}

/// Construct one public line status without provider or detection payloads.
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

/// Begin one application request with the inert retained owners.
fn begin<'request>(
    request: BoundOrdinaryApplicationRequest<'request, ()>,
    camera_ids: &[String],
    ports: OrdinaryWsfCameraPorts<'_, FramePort, LinePort, Status>,
) -> OrdinaryWsfCameraStart<'request, ()> {
    begin_ordinary_wsf_camera(
        request,
        OrdinaryRuntimeEnvironment::Production,
        camera_ids,
        ports,
    )
}

/// Publish one successful inert HEAD command through the actual tracker owner.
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

/// Empty frame reads preserve outer fields and exact implicit HEAD suppression.
#[test]
fn ready_frame_response_retains_outer_headers_and_method() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut frames = FramePort::default();
    let cache = CameraLineDetectionCacheState::new();
    let mut lines = LinePort::default();
    let mut status = Status::default();
    let OrdinaryWsfCameraStart::Response(reply) = begin(
        admitted("HEAD", "/api/cameras/frames"),
        &[],
        OrdinaryWsfCameraPorts {
            frame_tracker: &mut tracker,
            frame_port: &mut frames,
            configured_camera_ids: &[],
            line_cache: &cache,
            line_port: &mut lines,
            status: &mut status,
        },
    ) else {
        panic!("empty frame response did not complete")
    };
    let plan = reply.plan(Freshness::default());
    assert_eq!(status.0, 1);
    assert_eq!(reply.allow_origin, Some("*"));
    assert_eq!(reply.cache.cache_control, Some("no-store"));
    assert_eq!(reply.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(reply.cache.surrogate_control, Some("no-store"));
    assert_eq!(reply.strict_transport_security, Some("max-age=15552000"));
    assert!(reply.rate.is_some());
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert!(plan.buffered.etag.is_some());
    assert!(plan.buffered.body.is_none());
    assert!(matches!(
        plan.buffered.content_length,
        ContentLengthPlan::Set(length) if length > 0
    ));
}

/// Frame task commands and admitted request custody persist until every publication settles.
#[test]
fn pending_frames_complete_only_after_all_exact_publications() {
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
    let requested = ["A".to_owned(), "B".to_owned()];
    let OrdinaryWsfCameraStart::FramePending {
        mut commands,
        pending,
    } = begin(
        admitted("GET", "/api/cameras/frames"),
        &requested,
        OrdinaryWsfCameraPorts {
            frame_tracker: &mut tracker,
            frame_port: &mut frames,
            configured_camera_ids: &[],
            line_cache: &cache,
            line_port: &mut lines,
            status: &mut status,
        },
    )
    else {
        panic!("configured frame read did not retain custody")
    };
    assert_eq!(commands.len(), 2);
    assert_eq!(status.0, 0);
    let first = publish(&mut tracker, commands.remove(0));
    let OrdinaryWsfCameraFrameObservation::Pending(pending) =
        pending.observe_publication(&first, &mut status)
    else {
        panic!("first publication completed early")
    };
    assert_eq!(status.0, 0);
    let second = publish(&mut tracker, commands.remove(0));
    let OrdinaryWsfCameraFrameObservation::Completed(reply) =
        pending.observe_publication(&second, &mut status)
    else {
        panic!("final publication did not complete")
    };
    let plan = reply.plan(Freshness::default());
    assert_eq!(status.0, 1);
    assert_eq!(plan.buffered.status, 200);
    let body = std::str::from_utf8(plan.buffered.body.unwrap()).unwrap();
    assert!(body.contains("\"A\""));
    assert!(body.contains("\"B\""));
}

/// Invalid line ids complete before clock, cache, or pending-custody effects.
#[test]
fn invalid_line_request_uses_existing_ready_owner() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut frames = FramePort::default();
    let cache = CameraLineDetectionCacheState::new();
    let mut lines = LinePort::default();
    let mut status = Status::default();
    let requested = ["missing".to_owned()];
    let OrdinaryWsfCameraStart::Response(reply) = begin(
        admitted("GET", "/api/cameras/line-detection"),
        &requested,
        OrdinaryWsfCameraPorts {
            frame_tracker: &mut tracker,
            frame_port: &mut frames,
            configured_camera_ids: &["A".to_owned()],
            line_cache: &cache,
            line_port: &mut lines,
            status: &mut status,
        },
    ) else {
        panic!("invalid line id did not complete")
    };
    assert_eq!(lines.clock_calls, 0);
    assert_eq!(status.0, 1);
    let plan = reply.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 400);
    assert_eq!(plan.robots, None);
}

/// The line-only entry point never enters the frame cache or transport owner.
#[test]
fn line_only_entry_preserves_frame_route_without_effects() {
    let cache = CameraLineDetectionCacheState::new();
    let mut lines = LinePort::default();
    let mut status = Status::default();
    let OrdinaryWsfCameraLineStart::Other(_request) = begin_ordinary_wsf_camera_line(
        admitted("GET", "/api/cameras/frames"),
        OrdinaryRuntimeEnvironment::Production,
        &["A".to_owned()],
        &["A".to_owned()],
        &cache,
        &mut lines,
        &mut status,
    ) else {
        panic!("line-only entry claimed the frame route")
    };
    assert_eq!((lines.clock_calls, status.0), (0, 0));
}

/// The line-only entry completes a cold configured cache miss through the real wire owner.
#[test]
fn line_only_entry_completes_a_configured_miss() {
    let cache = CameraLineDetectionCacheState::new();
    let mut lines = LinePort::default();
    let mut status = Status::default();
    let OrdinaryWsfCameraLineStart::Response(reply) = begin_ordinary_wsf_camera_line(
        admitted("GET", "/api/cameras/line-detection"),
        OrdinaryRuntimeEnvironment::Production,
        &["A".to_owned()],
        &["A".to_owned()],
        &cache,
        &mut lines,
        &mut status,
    ) else {
        panic!("line-only entry did not complete a cold cache miss")
    };
    assert_eq!((lines.clock_calls, status.0), (1, 1));
    let plan = reply.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 200);
    assert!(
        std::str::from_utf8(plan.buffered.body.unwrap())
            .unwrap()
            .contains("\"A\"")
    );
}

/// An exact in-flight cache publication completes the retained ordinary response once.
#[test]
fn pending_line_publication_completes_exact_custody() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut frames = FramePort::default();
    let mut cache = CameraLineDetectionCacheState::new();
    let token = cache.begin_in_progress("A", 90_000);
    let mut lines = LinePort::default();
    let mut status = Status::default();
    let requested = ["A".to_owned()];
    let OrdinaryWsfCameraStart::LinePending(pending) = begin(
        admitted("GET", "/api/cameras/line-detection"),
        &requested,
        OrdinaryWsfCameraPorts {
            frame_tracker: &mut tracker,
            frame_port: &mut frames,
            configured_camera_ids: &requested,
            line_cache: &cache,
            line_port: &mut lines,
            status: &mut status,
        },
    ) else {
        panic!("in-flight line read did not retain custody")
    };
    assert_eq!(status.0, 0);
    let publication = cache
        .complete_with_publication("A", token, 90_000, line_status("A", 90.0, None))
        .unwrap();
    let OrdinaryWsfCameraLineObservation::Completed(reply) =
        pending.observe_publication(&publication, &mut status)
    else {
        panic!("exact line publication did not complete")
    };
    assert_eq!(status.0, 1);
    let plan = reply.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 200);
    assert!(
        std::str::from_utf8(plan.buffered.body.unwrap())
            .unwrap()
            .contains("\"A\"")
    );
}

/// Exact line abandonment terminates through the retained route's internal-error owner.
#[test]
fn pending_line_abandonment_returns_final_error_headers() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut frames = FramePort::default();
    let mut cache = CameraLineDetectionCacheState::new();
    let token = cache.begin_in_progress("A", 90_000);
    let mut lines = LinePort::default();
    let mut status = Status::default();
    let requested = ["A".to_owned()];
    let OrdinaryWsfCameraStart::LinePending(pending) = begin(
        admitted("GET", "/api/cameras/line-detection"),
        &requested,
        OrdinaryWsfCameraPorts {
            frame_tracker: &mut tracker,
            frame_port: &mut frames,
            configured_camera_ids: &requested,
            line_cache: &cache,
            line_port: &mut lines,
            status: &mut status,
        },
    ) else {
        panic!("in-flight line read did not retain custody")
    };
    let receipt = cache.abandon_in_progress("A", token).unwrap();
    let OrdinaryWsfCameraLineObservation::Failed(reply) =
        pending.observe_abandoned(&receipt, &mut status)
    else {
        panic!("exact abandonment did not fail terminally")
    };
    let plan = reply.plan(Freshness::default());
    assert_eq!(status.0, 1);
    assert_eq!(plan.buffered.status, 500);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert_eq!(reply.cache.cache_control, Some("no-store"));
    assert_eq!(reply.allow_origin, Some("*"));
}

/// Non-camera WSF routes retain their original admitted request and touch no camera owner.
#[test]
fn unrelated_wsf_route_remains_owned_by_original_application() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut frames = FramePort::default();
    let cache = CameraLineDetectionCacheState::new();
    let mut lines = LinePort::default();
    let mut status = Status::default();
    let OrdinaryWsfCameraStart::Other(request) = begin(
        admitted("GET", "/api/vessels"),
        &[],
        OrdinaryWsfCameraPorts {
            frame_tracker: &mut tracker,
            frame_port: &mut frames,
            configured_camera_ids: &[],
            line_cache: &cache,
            line_port: &mut lines,
            status: &mut status,
        },
    ) else {
        panic!("unrelated WSF route was consumed")
    };
    assert_eq!(request.ingress().request().target, "/api/vessels");
    assert_eq!(frames.clock_calls, 0);
    assert_eq!(lines.clock_calls, 0);
    assert_eq!(status.0, 0);
}
