use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        camera_ai_read_application::{
            CameraAiArtifactReply, CameraAiExpectedFailure, CameraAiQueryEntry, CameraAiQueryValue,
        },
        camera_diagnostic_reads::{
            CameraCaptureRunSummary, CameraDiagnosticDocument, CameraDiagnosticFrame,
        },
    },
    contract::generated_camera_diagnostics::{OpenaiDiagnosticRun, OpenaiDiagnosticStatus},
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::tests::{Event, Sink},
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

const STATUS_QUERY: [CameraAiQueryEntry<'static>; 1] = [CameraAiQueryEntry {
    key: "limit",
    value: CameraAiQueryValue::Scalar("5"),
}];

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because every fixture request is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec")
    }

    /// reject codec completion because every fixture request is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject JSON parsing because every selected diagnostic request is a read.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected read parser")
    }
}

/// complete actual development ingress and admission for one bodyless request.
fn admitted<'request>(
    method: &'request str,
    target: &'request str,
) -> BoundOrdinaryApplicationRequest<'request, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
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
        panic!("diagnostic read did not select bodyless admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless read decoding failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.63").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 3, 6, 3, 6, 3],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("diagnostic read did not reach the application")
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
        Poll::Pending => panic!("diagnostic read fixture remained pending"),
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// return one validated subject through the existing authentication boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(102.0),
            subject: Some("auth0|owner-camera".into()),
        }))
    }

    /// keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|owner-camera");
        assert_eq!(issued_at_seconds, 102.0);
        ready(Ok(false))
    }
}

/// obtain an unforgeable verified user without constructing private auth fields.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-camera-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://ferry.fyi/api/admin/camera-detection/ai",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("owner fixture did not produce a verified user")
    };
    user
}

#[derive(Clone, Copy, Debug)]
enum Failure {
    Inert,
}

struct Effects {
    owner: bool,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// construct one isolated owner and diagnostic read fixture.
    const fn new(owner: bool) -> Self {
        Self {
            owner,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = Failure;

    /// freeze the owner-cache clock for deterministic reads.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return only the selected token-bound identity before diagnostic access.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-camera-token");
        self.trace.lock().unwrap().push("owner".into());
        // select the owner or denial fixture without changing authorization policy
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|owner-camera".into(),
        }))
    }

    /// keep compatibility lookup unreachable after authoritative user-info.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(Failure::Inert))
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
            session_id: "capture-fixture".into(),
            status: "completed".into(),
            stored_bytes: 64.0,
            stored_frames: 2.0,
        }]))
    }

    /// return inert manifest-selected bytes without opening media storage.
    fn read_benchmark_frame<'effect>(
        &'effect self,
        filename: &'effect str,
    ) -> impl Future<Output = Result<Option<CameraDiagnosticFrame>, Self::Error>> + Send + 'effect
    {
        self.trace.lock().unwrap().push(format!("frame:{filename}"));
        ready(Ok(Some(CameraDiagnosticFrame {
            content_type: "image/jpeg".into(),
            bytes: vec![0xff, 0xd8, 0xff, 0xd9],
        })))
    }
}

impl CameraAiReadEffects for Effects {
    /// classify no inert fixture failure as a public service error.
    fn expected_failure(_: &Self::Error) -> Option<CameraAiExpectedFailure<'_>> {
        None
    }

    /// return one minimal diagnostic status without provider or media access.
    fn status<'effect>(
        &'effect self,
        cursor: Option<&'effect str>,
        limit: Option<u8>,
    ) -> impl Future<Output = Result<OpenaiDiagnosticStatus, Self::Error>> + Send + 'effect {
        assert_eq!(cursor, None);
        assert_eq!(limit, Some(5));
        self.trace.lock().unwrap().push("ai-status".into());
        ready(Ok(OpenaiDiagnosticStatus {
            configured: true,
            automatic_enabled: false,
            model: Some("fixture-model".into()),
            detail: "ready".into(),
            missing_configuration: vec![],
            storage_available: true,
            storage_bytes: 0.0,
            storage_limit_bytes: 1.0,
            active_run_id: None,
            generation: None,
            runs: vec![],
            next_cursor: None,
            error: None,
        }))
    }

    /// keep unselected run detail access inert.
    fn get_run<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<OpenaiDiagnosticRun, Self::Error>> + Send + 'effect {
        ready(Err(Failure::Inert))
    }

    /// keep unselected artifact access inert.
    fn read_artifact<'effect>(
        &'effect self,
        _: &'effect str,
        _: &'effect str,
    ) -> impl Future<Output = Result<CameraAiArtifactReply, Self::Error>> + Send + 'effect {
        ready(Err(Failure::Inert))
    }
}

/// execute one selected owner read through the dispatcher and existing route owner.
fn execute(
    method: &'static str,
    target: &'static str,
    input: CameraDiagnosticDispatchInput<'static>,
    effects: &Effects,
) -> OrdinaryCameraDiagnosticReadResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let limits = CameraDiagnosticRateLimits::default();
    let status_trace = &effects.trace;
    let mut status = || {
        status_trace.lock().unwrap().push("status".into());
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    };
    let result = settle(execute_ordinary_camera_diagnostic_read(
        admitted(method, target),
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        input,
        OrdinaryCameraDiagnosticReadPorts {
            authorizer: &authorizer,
            user: &user,
            rate: CameraDiagnosticReadRate {
                limits: &limits,
                partition: IpPartition::from_trusted_text("192.0.2.63").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 3, 6, 3, 6, 3],
            },
            status: &mut status,
            effects,
        },
    ))
    .expect("ordinary camera diagnostic read");
    let OrdinaryCameraDiagnosticRead::Response(response) = result else {
        panic!("owner camera diagnostic read was not selected")
    };
    response
}

/// owner document GET preserves raw bytes and both installed limiter headers.
#[test]
fn document_get_preserves_raw_response_and_owner_gate() {
    let effects = Effects::new(true);
    let response = execute(
        "GET",
        "/api/admin/camera-detection/camera-detection-areas.json",
        CameraDiagnosticDispatchInput::without_body(),
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "document"]
    );
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.allow_origin, None);
    assert_eq!(response.vary_append, None);
    assert_eq!(response.strict_transport_security, None);
    assert_eq!(response.diagnostic_rate_headers().len(), 2);
    assert!(plan.buffered.is_none());
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.raw_body, Some(b"{\"schemaVersion\":2}\n".as_slice()));
    assert_eq!(response.representation(), b"{\"schemaVersion\":2}\n");
}

/// capture summary GET retains service status fields and source trailing newline.
#[test]
fn capture_summary_get_preserves_projection() {
    let effects = Effects::new(true);
    let response = execute(
        "GET",
        "/api/admin/camera-detection/capture-runs",
        CameraDiagnosticDispatchInput::without_body(),
        &effects,
    );
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "captures"]
    );
    assert!(body.contains("\"sessionId\":\"capture-fixture\""));
    assert!(body.contains("\"status\":\"completed\""));
    assert!(body.ends_with('\n'));
    assert!(!body.contains("auth0|owner-camera"));
}

/// owner document HEAD retains bytes while the raw transport suppresses transmission.
#[test]
fn document_head_preserves_native_suppression() {
    let effects = Effects::new(true);
    let response = execute(
        "HEAD",
        "/api/admin/camera-detection/camera-detection-areas.json",
        CameraDiagnosticDispatchInput::without_body(),
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert!(plan.buffered.is_none());
    assert_eq!(plan.raw_body, None);
    assert_eq!(plan.content_length, None);
    assert!(!response.representation().is_empty());
}

/// owner AI status GET preserves typed pagination and the single AI limiter header.
#[test]
fn ai_status_get_preserves_typed_summary() {
    let effects = Effects::new(true);
    let response = execute(
        "GET",
        "/api/admin/camera-detection/ai?limit=5",
        CameraDiagnosticDispatchInput {
            body: crate::api::camera_diagnostic_dispatch::CameraDiagnosticDispatchBody::None,
            query: &STATUS_QUERY,
        },
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "ai-status"]
    );
    assert_eq!(response.diagnostic_rate_headers().len(), 1);
    assert!(plan.buffered.is_none());
    assert_eq!(plan.raw_body, Some(response.representation()));
    assert_eq!(plan.content_disposition, None);
    assert_eq!(plan.x_content_type_options, None);
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"configured\":true"));
    assert!(body.contains("\"model\":\"fixture-model\""));
    assert!(!body.contains("owner-camera-token"));
}

/// nonowners receive the existing wrapped error before limiter or service access.
#[test]
fn owner_denial_stops_before_diagnostic_access() {
    let effects = Effects::new(false);
    let response = execute(
        "GET",
        "/api/admin/camera-detection/camera-detection-areas.json",
        CameraDiagnosticDispatchInput::without_body(),
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "status"]
    );
    assert!(response.diagnostic_rate_headers().is_empty());
    assert!(plan.buffered.is_some());
    assert_eq!(plan.raw_body, None);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("Administrator access required"));
    assert!(!body.contains("schemaVersion"));
}

/// camera mutations return unchanged without owner, limiter or service effects.
#[test]
fn camera_mutation_returns_to_original_owner() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let limits = CameraDiagnosticRateLimits::default();
    let mut status = || panic!("mutation handoff sampled status");
    let result = settle(execute_ordinary_camera_diagnostic_read(
        admitted("POST", "/api/admin/camera-detection/ai/runs"),
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        CameraDiagnosticDispatchInput::without_body(),
        OrdinaryCameraDiagnosticReadPorts {
            authorizer: &authorizer,
            user: &user,
            rate: CameraDiagnosticReadRate {
                limits: &limits,
                partition: IpPartition::from_trusted_text("192.0.2.63").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 3, 6, 3, 6, 3],
            },
            status: &mut status,
            effects: &effects,
        },
    ))
    .expect("camera mutation handoff");
    let OrdinaryCameraDiagnosticRead::Other(request) = result else {
        panic!("read application consumed a camera mutation")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/camera-detection/ai/runs"
    );
    assert!(effects.trace.lock().unwrap().is_empty());
}

/// The diagnostic read terminal preserves raw output and both existing rate owners.
#[test]
fn diagnostic_read_terminal_executes_and_writes_raw_response() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let limits = CameraDiagnosticRateLimits::default();
    let mut status = || panic!("successful document read sampled status");
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_camera_diagnostic_read_terminal(
        OrdinaryParsedDispatch::Admitted(admitted(
            "GET",
            "/api/admin/camera-detection/camera-detection-areas.json",
        )),
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        CameraDiagnosticDispatchInput::without_body(),
        OrdinaryCameraDiagnosticReadPorts {
            authorizer: &authorizer,
            user: &user,
            rate: CameraDiagnosticReadRate {
                limits: &limits,
                partition: IpPartition::from_trusted_text("192.0.2.63").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 3, 6, 3, 6, 3],
            },
            status: &mut status,
            effects: &effects,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();

    assert!(remaining.is_none());
    assert!(sink.events.contains(&Event::Status(200)));
    assert!(matches!(
        sink.events.last(),
        Some(Event::End(Some(body))) if body == b"{\"schemaVersion\":2}\n"
    ));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "document"]
    );
}

/// Camera mutations retain their independent owner without effects or output.
#[test]
fn diagnostic_read_terminal_preserves_mutation_owner() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let limits = CameraDiagnosticRateLimits::default();
    let mut status = || panic!("mutation handoff sampled status");
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_camera_diagnostic_read_terminal(
        OrdinaryParsedDispatch::Admitted(admitted("POST", "/api/admin/camera-detection/ai/runs")),
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        CameraDiagnosticDispatchInput::without_body(),
        OrdinaryCameraDiagnosticReadPorts {
            authorizer: &authorizer,
            user: &user,
            rate: CameraDiagnosticReadRate {
                limits: &limits,
                partition: IpPartition::from_trusted_text("192.0.2.63").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 3, 6, 3, 6, 3],
            },
            status: &mut status,
            effects: &effects,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap()
    .expect("camera mutation lost its terminal owner");

    let OrdinaryParsedDispatch::Admitted(request) = remaining else {
        panic!("camera mutation changed parser ownership")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/camera-detection/ai/runs"
    );
    assert!(effects.trace.lock().unwrap().is_empty());
    assert!(sink.events.is_empty());
}
