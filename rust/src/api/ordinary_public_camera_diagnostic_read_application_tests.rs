use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::camera_diagnostic_reads::{
        CameraCaptureRunSummary, CameraDiagnosticDocument, CameraDiagnosticFrame,
    },
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        camera_diagnostic_rate::CameraDiagnosticRateLimits,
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
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because every fixture request is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected public diagnostic codec")
    }

    /// reject codec completion because every fixture request is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected public diagnostic codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject JSON parsing because every selected public diagnostic request is a read.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected public diagnostic parser")
    }
}

/// complete actual ingress and ordinary admission for one bodyless request.
fn admitted<'request>(
    production: bool,
    method: &'request str,
    target: &'request str,
) -> BoundOrdinaryApplicationRequest<'request, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: production.then_some("ferry.fyi"),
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
        panic!("public diagnostic read did not select bodyless admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless public diagnostic decoding failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.64").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 4, 6, 4, 6, 4],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("public diagnostic read did not reach the application")
    };
    request
}

/// poll one source-only future whose in-memory effects settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("public diagnostic fixture remained pending"),
    }
}

#[derive(Clone, Copy, Debug)]
struct Failure;

struct Effects {
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// construct one isolated public diagnostic fixture.
    const fn new() -> Self {
        Self {
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl CameraDiagnosticReadEffects for Effects {
    type Error = Failure;

    /// return inert reviewed document bytes without opening a file.
    fn read_document(
        &self,
        document: CameraDiagnosticDocument,
    ) -> impl Future<Output = Result<Vec<u8>, Self::Error>> + Send {
        assert_eq!(document, CameraDiagnosticDocument::Annotations);
        self.trace.lock().unwrap().push("document".into());
        ready(Ok(b"{\"schemaVersion\":2}\n".to_vec()))
    }

    /// return one inert already-summarized capture session.
    fn list_capture_runs(
        &self,
    ) -> impl Future<Output = Result<Vec<CameraCaptureRunSummary>, Self::Error>> + Send {
        self.trace.lock().unwrap().push("captures".into());
        ready(Ok(vec![CameraCaptureRunSummary {
            camera_ids: vec!["9166".into()],
            created_at: Some("2026-11-26T16:00:00.000Z".into()),
            duplicate_frames: 0.0,
            failed_frames: 0.0,
            image_limit: 10.0,
            imported_frames: 1.0,
            interval_seconds: 30.0,
            log_tail: "complete".into(),
            rounds_completed: 2.0,
            session_id: "public-capture-fixture".into(),
            status: "completed".into(),
            stored_bytes: 64.0,
            stored_frames: 2.0,
        }]))
    }

    /// return only one inert manifest-selected frame without opening media storage.
    fn read_benchmark_frame<'effect>(
        &'effect self,
        filename: &'effect str,
    ) -> impl Future<Output = Result<Option<CameraDiagnosticFrame>, Self::Error>> + Send + 'effect
    {
        self.trace.lock().unwrap().push(format!("frame:{filename}"));
        // select only the reviewed fixture name and preserve the route's unknown-frame branch
        let frame = (filename == "known frame.jpg").then(|| CameraDiagnosticFrame {
            content_type: "image/jpeg".into(),
            bytes: vec![0xff, 0xd8, 0xff, 0xd9],
        });
        ready(Ok(frame))
    }
}

/// execute one selected public read through the dispatcher and existing route owner.
fn execute(
    target: &'static str,
    limits: &CameraDiagnosticRateLimits,
    effects: &Effects,
) -> OrdinaryPublicCameraDiagnosticReadResponse<'static> {
    let result = settle(execute_ordinary_public_camera_diagnostic_read(
        admitted(false, "GET", target),
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        CameraDiagnosticDispatchInput::without_body(),
        OrdinaryPublicCameraDiagnosticReadPorts {
            rate: CameraDiagnosticReadRate {
                limits,
                partition: IpPartition::from_trusted_text("192.0.2.64").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 4, 6, 4, 6, 4],
            },
            effects,
        },
    ))
    .expect("ordinary public camera diagnostic read");
    let OrdinaryPublicCameraDiagnosticRead::Response(response) = result else {
        panic!("public camera diagnostic read was not selected")
    };
    response
}

/// public document GET preserves raw bytes, privacy metadata and the original limiter.
#[test]
fn document_get_preserves_raw_response_and_headers() {
    let limits = CameraDiagnosticRateLimits::default();
    let effects = Effects::new();
    let response = execute(
        "/api/debug/camera-detection/camera-detection-areas.json",
        &limits,
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["document"]);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.allow_origin, None);
    assert_eq!(response.vary_append, None);
    assert_eq!(response.ordinary_rate, None);
    assert_eq!(response.strict_transport_security, None);
    assert_eq!(response.diagnostic_rate_headers().len(), 1);
    assert!(
        response.diagnostic_rate_headers()[0]
            .policy
            .contains("q=60")
    );
    assert!(plan.buffered.is_none());
    assert_eq!(plan.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.raw_body, Some(b"{\"schemaVersion\":2}\n".as_slice()));
    // the held sender retains the raw representation without introducing a buffered validator
    let mut sink = crate::http::buffered_response_writer::tests::Sink::default();
    response.write(Freshness::default(), &mut sink).unwrap();
    assert_eq!(
        sink.events.last(),
        Some(&crate::http::buffered_response_writer::tests::Event::End(
            Some(response.representation().to_vec())
        ))
    );
    assert!(!sink.events.iter().any(|event| matches!(
        event,
        crate::http::buffered_response_writer::tests::Event::Set(
            crate::http::buffered_response_writer::BufferedHeaderName::Etag,
            _
        )
    )));
    assert_eq!(plan.robots, None);
    assert_eq!(response.representation(), b"{\"schemaVersion\":2}\n");
}

/// capture GET preserves only the existing public projection and trailing newline.
#[test]
fn capture_get_preserves_public_projection() {
    let limits = CameraDiagnosticRateLimits::default();
    let effects = Effects::new();
    let response = execute(
        "/api/debug/camera-detection/capture-runs",
        &limits,
        &effects,
    );
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["captures"]);
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.starts_with("[{"));
    assert!(body.contains("\"sessionId\":\"public-capture-fixture\""));
    assert!(body.contains("\"status\":\"completed\""));
    assert!(body.ends_with('\n'));
    assert!(!body.contains("wsfStatus"));
    assert!(!body.contains("accessToken"));
}

/// encoded frame identity stays opaque while raw image bytes and content type are retained.
#[test]
fn frame_get_preserves_decoded_identity_and_raw_media() {
    let limits = CameraDiagnosticRateLimits::default();
    let effects = Effects::new();
    let response = execute(
        "/api/debug/camera-detection/camera-benchmark-frame/known%20frame.jpg",
        &limits,
        &effects,
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["frame:known frame.jpg"]
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.status, 200);
    assert_eq!(plan.content_type, Some("image/jpeg"));
    assert_eq!(plan.raw_body, Some([0xff, 0xd8, 0xff, 0xd9].as_slice()));
    assert_eq!(response.representation(), [0xff, 0xd8, 0xff, 0xd9]);
}

/// unknown frame preserves the existing raw 404 without exposing a storage path.
#[test]
fn unknown_frame_preserves_minimized_raw_error() {
    let limits = CameraDiagnosticRateLimits::default();
    let effects = Effects::new();
    let response = execute(
        "/api/debug/camera-detection/camera-benchmark-frame/missing.jpg",
        &limits,
        &effects,
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["frame:missing.jpg"]
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.status, 404);
    assert_eq!(
        plan.raw_body,
        Some(b"{\"error\":\"Unknown benchmark frame\"}\n".as_slice())
    );
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(!body.contains('/'));
    assert!(!body.contains("missing.jpg"));
}

/// the sixty-first public hit preserves refusal bytes and stops before diagnostic effects.
#[test]
fn original_public_limit_refuses_before_effects() {
    let limits = CameraDiagnosticRateLimits::default();
    let effects = Effects::new();
    let mut last = None;
    // consume exactly the installed sixty-request public debugger budget plus one refusal
    for _ in 0..=60 {
        last = Some(execute(
            "/api/debug/camera-detection/camera-detection-areas.json",
            &limits,
            &effects,
        ));
    }
    assert_eq!(effects.trace.lock().unwrap().len(), 60);
    let response = last.unwrap();
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.status, 429);
    assert_eq!(
        plan.raw_body,
        Some(b"{\"error\":\"Rate limit exceeded\"}\n".as_slice())
    );
    assert_eq!(response.diagnostic_rate_headers().len(), 1);
    assert!(response.diagnostic_rate_headers()[0].retry_after.is_some());
}

/// development, GET-only and public-family gates leave every rejected request untouched.
#[test]
fn environment_head_and_owner_routes_return_unchanged() {
    assert!(DevelopmentCameraDiagnostics::admit(Some("production")).is_none());
    let cases = [
        (
            false,
            "HEAD",
            "/api/debug/camera-detection/camera-benchmark.json",
            OrdinaryRuntimeEnvironment::Development,
        ),
        (
            true,
            "GET",
            "/api/debug/camera-detection/camera-benchmark.json",
            OrdinaryRuntimeEnvironment::Production,
        ),
        (
            false,
            "GET",
            "/api/admin/camera-detection/camera-benchmark.json",
            OrdinaryRuntimeEnvironment::Development,
        ),
    ];
    // exercise the outer HEAD guard, runtime environment index and owner-family handoff
    for (production, method, target, environment) in cases {
        let limits = CameraDiagnosticRateLimits::default();
        let effects = Effects::new();
        let result = settle(execute_ordinary_public_camera_diagnostic_read(
            admitted(production, method, target),
            environment,
            DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
            CameraDiagnosticDispatchInput::without_body(),
            OrdinaryPublicCameraDiagnosticReadPorts {
                rate: CameraDiagnosticReadRate {
                    limits: &limits,
                    partition: IpPartition::from_trusted_text("192.0.2.64").unwrap(),
                    now_ms: 1_000,
                    partition_digest: [6, 4, 6, 4, 6, 4],
                },
                effects: &effects,
            },
        ))
        .expect("public diagnostic handoff");
        let OrdinaryPublicCameraDiagnosticRead::Other(request) = result else {
            panic!("public diagnostic application consumed a rejected request")
        };
        assert_eq!(request.ingress().request().target, target);
        assert!(effects.trace.lock().unwrap().is_empty());
    }
}

/// write the existing raw public fixture once while preserving unrelated admitted requests.
#[test]
fn admitted_diagnostic_terminal_owns_only_selected_raw_response() {
    use crate::http::buffered_response_writer::tests::{Event, Sink};
    let limits = CameraDiagnosticRateLimits::default();
    let effects = Effects::new();
    // the ordinary admission and exact existing diagnostic owner retain the real response
    for (target, expected) in [
        (
            "/api/debug/camera-detection/camera-detection-areas.json",
            true,
        ),
        ("/api/terminals", false),
    ] {
        let mut sink = Sink::default();
        let remaining = settle(execute_ordinary_public_camera_diagnostic_terminal(
            OrdinaryParsedDispatch::Admitted(admitted(false, "GET", target)),
            OrdinaryRuntimeEnvironment::Development,
            DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
            CameraDiagnosticDispatchInput::without_body(),
            OrdinaryPublicCameraDiagnosticReadPorts {
                rate: CameraDiagnosticReadRate {
                    limits: &limits,
                    partition: IpPartition::from_trusted_text("192.0.2.64").unwrap(),
                    now_ms: 1_000,
                    partition_digest: [6, 4, 6, 4, 6, 4],
                },
                effects: &effects,
            },
            Freshness::default(),
            &mut sink,
        ))
        .unwrap();
        assert_eq!(remaining.is_none(), expected);
        // unrelated request custody never starts a diagnostic read or output
        if expected {
            assert_eq!(sink.events.first(), Some(&Event::Status(200)));
            assert_eq!(
                sink.events.last(),
                Some(&Event::End(Some(b"{\"schemaVersion\":2}\n".to_vec())))
            );
        } else {
            assert!(sink.events.is_empty());
        }
    }
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["document"]);
}
