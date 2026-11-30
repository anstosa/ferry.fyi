use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        camera_ai_read_application::{CameraAiQueryEntry, CameraAiQueryValue},
        camera_detect_current::{
            CameraDetectCurrentFailure, CameraDetectorImage, CameraDetectorMask,
        },
        camera_diagnostic_dispatch::CameraDiagnosticDispatchBody,
        camera_diagnostic_document_mutation::CameraDiagnosticJsonValue,
    },
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryApplicationRequest, OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder,
            OrdinaryJsonDecodeFailure, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const BODY: &[u8] = br#"{"decoded":"outside-application"}"#;
const DETECT_PATH: &str = "/api/admin/camera-detection/detect-current-image";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because fixtures use identity transfer.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected detect-current codec")
    }

    /// Reject codec completion because fixtures use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected detect-current codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// Observe framed bytes while the typed diagnostic value remains separately decoded.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(())
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Reject parsing because the held preflight has no request body.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected detect-current preflight parser")
    }
}

/// Complete ordinary framing, parsing and admission for one JSON POST.
pub(in crate::api) fn admitted(
    target: &'static str,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method: "POST",
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
    });
    let OrdinaryBodyPreparation::Read(mut reader) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(BODY.len() as u64),
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("detect-current body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("detect-current framing failed"));
    let decoded = representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("detect-current parsing failed"));
    let OrdinaryParsedDispatch::Admitted(request) = admit(decoded, "POST") else {
        panic!("detect-current request did not reach the application")
    };
    request
}

/// Complete ordinary framing and admission for one held OPTIONS request.
fn held_preflight() -> OrdinaryParsedDispatch<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method: "OPTIONS",
        target: DETECT_PATH,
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
        panic!("detect-current preflight body was not complete")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("detect-current preflight decoding failed"));
    admit(decoded, "OPTIONS")
}

/// Apply the real ordinary origin and limiter admission to one parsed request.
fn admit(
    decoded: crate::http::ordinary_request_body::BoundOrdinaryDecoded<'static, ()>,
    method: &'static str,
) -> OrdinaryParsedDispatch<'static, ()> {
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: partition(),
                now_ms: 1_000,
                partition_digest: [7, 5, 7, 5, 7, 5],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// Poll one source-only future whose in-memory ports settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("detect-current fixture remained pending"),
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// Return one validated subject through the existing authentication boundary.
    fn validate<'request>(
        &mut self,
        _: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(106.0),
            subject: Some("auth0|camera-detect-current".into()),
        }))
    }

    /// Keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// Obtain an unforgeable verified user without constructing private auth fields.
pub(in crate::api) fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-camera-detect-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://ferry.fyi/api/admin/camera-detection/detect-current-image",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("owner fixture did not produce a verified user")
    };
    user
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::api) struct EffectError(&'static str);

pub(in crate::api) struct Effects {
    owner: bool,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// Construct one isolated in-memory detector fixture.
    pub(in crate::api) const fn new(owner: bool) -> Self {
        Self {
            owner,
            trace: Mutex::new(Vec::new()),
        }
    }

    /// copy the bounded in-memory trace for parent composition assertions.
    pub(in crate::api) fn trace(&self) -> Vec<String> {
        self.trace.lock().unwrap().clone()
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = EffectError;

    /// Freeze the owner-cache clock for deterministic mutations.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return only the selected token-bound owner identity.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-camera-detect-token");
        self.trace.lock().unwrap().push("owner".into());
        // select the fixture identity without replacing owner policy
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|camera-detect-current".into(),
        }))
    }

    /// Keep compatibility lookup unreachable after authoritative user-info.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(EffectError("unexpected compatibility lookup")))
    }
}

impl CameraDetectCurrentEffects for Effects {
    type ValidatedImageUrl = String;

    /// Reject the unused URL branch in these contained frame fixtures.
    fn validate_wsdot_image_url(
        &self,
        _: Option<&CameraDiagnosticJsonValue>,
    ) -> Result<Self::ValidatedImageUrl, Self::Error> {
        Err(EffectError("unexpected url validation"))
    }

    /// Return one manifest-contained inert frame.
    fn read_benchmark_frame<'effect>(
        &'effect self,
        frame_id: &'effect str,
    ) -> impl Future<Output = Result<Option<CameraDetectorImage>, Self::Error>> + Send + 'effect
    {
        self.trace.lock().unwrap().push(format!("frame:{frame_id}"));
        ready(Ok(Some(CameraDetectorImage {
            bytes: vec![0xff, 0xd8, 0xff, 0xd9],
            content_type: "image/jpeg".into(),
        })))
    }

    /// Reject the unused remote fetch branch.
    fn fetch_wsdot_image<'effect>(
        &'effect self,
        _: &'effect Self::ValidatedImageUrl,
    ) -> impl Future<Output = Result<CameraDetectorImage, Self::Error>> + Send + 'effect {
        ready(Err(EffectError("unexpected image fetch")))
    }

    /// Return one inert detector result after observing the contained frame.
    fn detect<'effect>(
        &'effect self,
        image: CameraDetectorImage,
        _: CameraDetectorMask<'effect>,
    ) -> impl Future<Output = Result<CameraDiagnosticJsonValue, Self::Error>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("detect:{}", image.bytes.len()));
        ready(Ok(CameraDiagnosticJsonValue::Object(vec![(
            "ok".into(),
            CameraDiagnosticJsonValue::Bool(true),
        )])))
    }

    /// Retain only a bounded fixture description of the private cause.
    fn log_failure(&self, failure: &CameraDetectCurrentFailure<Self::Error>) {
        let message = match failure {
            CameraDetectCurrentFailure::Expected(message) => *message,
            CameraDetectCurrentFailure::Effect(error) => error.0,
        };
        self.trace.lock().unwrap().push(format!("log:{message}"));
    }
}

/// Return one stable trusted partition for the existing owner-debug limiters.
pub(in crate::api) fn partition() -> IpPartition {
    IpPartition::from_trusted_text("192.0.2.67").unwrap()
}

/// Build one selected contained-frame diagnostic body.
pub(in crate::api) fn selected_body() -> CameraDiagnosticJsonValue {
    CameraDiagnosticJsonValue::Object(vec![(
        "frameId".into(),
        CameraDiagnosticJsonValue::String("frame-fixture".into()),
    )])
}

/// Build one decoded camera sidecar with the requested body profile.
pub(in crate::api) fn input(
    body: CameraDiagnosticDispatchBody,
) -> CameraDiagnosticDispatchInput<'static> {
    CameraDiagnosticDispatchInput { body, query: &[] }
}

/// Execute one admitted request through exact selection and the existing route owner.
fn execute(
    request: BoundOrdinaryApplicationRequest<'static, ()>,
    input: CameraDiagnosticDispatchInput<'static>,
    effects: &Effects,
) -> OrdinaryCameraDetectCurrent<'static, 'static, ()> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let limits = CameraDiagnosticRateLimits::default();
    let status_trace = &effects.trace;
    settle(execute_ordinary_camera_detect_current(
        request,
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        input,
        OrdinaryCameraDetectCurrentPorts {
            authorizer: &authorizer,
            user: &user,
            limits: &limits,
            rate: CameraDetectCurrentRateInput {
                now_ms: 1_000,
                partition: partition(),
                partition_digest: [7, 5, 7, 5, 7, 5],
            },
            effects,
            status: || {
                status_trace.lock().unwrap().push("status".into());
                WsfStatus {
                    core_ready: Some(true),
                    offline: false,
                    warming: Some(false),
                }
            },
        },
    ))
    .expect("ordinary camera detect-current")
}

#[derive(Default)]
struct Sink {
    fail_status: bool,
    statuses: Vec<u16>,
    bodies: Vec<Option<Vec<u8>>>,
}

impl BufferedResponseSink for Sink {
    type Error = &'static str;

    /// Retain final status selection or inject one output-only refusal.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        // fail before recording any physical response operation
        if self.fail_status {
            return Err("sink failure");
        }
        self.statuses.push(status);
        Ok(())
    }

    /// Accept typed set-header ownership without formatting values.
    fn set(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept typed append-header ownership without formatting values.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept the existing Vary append without formatting a header.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept existing removal ownership without a physical response.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Copy final representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// Execute one terminal with the real selector and inert held effects.
fn execute_terminal(
    dispatch: OrdinaryParsedDispatch<'static, ()>,
    input: CameraDiagnosticDispatchInput<'static>,
    effects: &Effects,
    sink: &mut Sink,
) -> Result<
    Option<OrdinaryCameraDetectCurrentHandoff<'static, 'static, ()>>,
    OrdinaryTerminalError<&'static str>,
> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let limits = CameraDiagnosticRateLimits::default();
    let status_trace = &effects.trace;
    settle(execute_ordinary_camera_detect_current_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        input,
        OrdinaryCameraDetectCurrentPorts {
            authorizer: &authorizer,
            user: &user,
            limits: &limits,
            rate: CameraDetectCurrentRateInput {
                now_ms: 1_000,
                partition: partition(),
                partition_digest: [7, 5, 7, 5, 7, 5],
            },
            effects,
            status: || {
                status_trace.lock().unwrap().push("status".into());
                WsfStatus {
                    core_ready: Some(true),
                    offline: false,
                    warming: Some(false),
                }
            },
        },
        Freshness::default(),
        sink,
    ))
}

/// The exact registered POST consumes diagnostic JSON and returns the detector bytes.
#[test]
fn selected_request_uses_existing_detector_owner() {
    let effects = Effects::new(true);
    let OrdinaryCameraDetectCurrent::Response(response) = execute(
        admitted(DETECT_PATH),
        input(CameraDiagnosticDispatchBody::DiagnosticJson(selected_body())),
        &effects,
    ) else {
        panic!("detect-current registration was not selected")
    };
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "frame:frame-fixture", "detect:4"]
    );
    assert_eq!(response.diagnostic_rate_headers().len(), 2);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.plan(Freshness::default()).status, 200);
    assert_eq!(response.representation(), b"{\"ok\":true}\n");
}

/// Owner denial remains a completed buffered terminal response before detector effects.
#[test]
fn owner_denial_is_terminal() {
    let effects = Effects::new(false);
    let mut sink = Sink::default();
    let remaining = execute_terminal(
        OrdinaryParsedDispatch::Admitted(admitted(DETECT_PATH)),
        input(CameraDiagnosticDispatchBody::DiagnosticJson(selected_body())),
        &effects,
        &mut sink,
    )
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "status"]
    );
    assert_eq!(sink.statuses, [403]);
    assert_eq!(sink.bodies.len(), 1);
}

/// Held parser outcomes retain the complete diagnostic sidecar without selecting effects.
#[test]
fn held_preflight_preserves_input() {
    let effects = Effects::new(true);
    let mut sink = Sink::default();
    let handoff = execute_terminal(
        held_preflight(),
        input(CameraDiagnosticDispatchBody::DiagnosticJson(selected_body())),
        &effects,
        &mut sink,
    )
    .unwrap()
    .expect("held preflight disappeared");
    assert!(matches!(
        handoff.dispatch,
        OrdinaryParsedDispatch::PreflightHeld { .. }
    ));
    assert!(matches!(
        handoff.input.body,
        CameraDiagnosticDispatchBody::DiagnosticJson(_)
    ));
    assert!(effects.trace.lock().unwrap().is_empty());
    assert!(sink.statuses.is_empty());
}

/// A malformed selected detector object terminates with the owner's fixed redacted failure.
#[test]
fn malformed_detector_body_is_terminal() {
    let effects = Effects::new(true);
    let mut sink = Sink::default();
    let remaining = execute_terminal(
        OrdinaryParsedDispatch::Admitted(admitted(DETECT_PATH)),
        input(CameraDiagnosticDispatchBody::DiagnosticJson(
            CameraDiagnosticJsonValue::Null,
        )),
        &effects,
        &mut sink,
    )
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(sink.statuses, [502]);
    assert_eq!(
        sink.bodies,
        [Some(b"{\"error\":\"Detector unavailable\"}\n".to_vec())]
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "log:Expected a detector request object"]
    );
}

/// A wrong body profile returns the exact request, body and query sidecar unchanged.
#[test]
fn wrong_profile_preserves_full_input() {
    let query = [CameraAiQueryEntry {
        key: "cursor",
        value: CameraAiQueryValue::Scalar("fixture"),
    }];
    let effects = Effects::new(true);
    let result = settle(execute_ordinary_camera_detect_current(
        admitted(DETECT_PATH),
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::None,
            query: &query,
        },
        OrdinaryCameraDetectCurrentPorts {
            authorizer: &OwnerAuthorizer::new(),
            user: &verified_user(),
            limits: &CameraDiagnosticRateLimits::default(),
            rate: CameraDetectCurrentRateInput {
                now_ms: 1_000,
                partition: partition(),
                partition_digest: [7, 5, 7, 5, 7, 5],
            },
            effects: &effects,
            status: || panic!("wrong-profile handoff sampled status"),
        },
    ))
    .unwrap();
    let OrdinaryCameraDetectCurrent::Other { request, input } = result else {
        panic!("wrong-profile input was consumed")
    };
    assert_eq!(request.ingress().request().target, DETECT_PATH);
    assert!(matches!(input.body, CameraDiagnosticDispatchBody::None));
    assert_eq!(input.query, query.as_slice());
    assert!(effects.trace.lock().unwrap().is_empty());
}

/// A different registered camera mutation retains its complete decoded sidecar.
#[test]
fn nonselected_route_preserves_full_input() {
    let query = [CameraAiQueryEntry {
        key: "limit",
        value: CameraAiQueryValue::Scalar("5"),
    }];
    let effects = Effects::new(true);
    let result = settle(execute_ordinary_camera_detect_current(
        admitted("/api/admin/camera-detection/capture-runs/session%ZZ/stop"),
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(CameraDiagnosticJsonValue::String(
                "retained-body-marker".into(),
            )),
            query: &query,
        },
        OrdinaryCameraDetectCurrentPorts {
            authorizer: &OwnerAuthorizer::new(),
            user: &verified_user(),
            limits: &CameraDiagnosticRateLimits::default(),
            rate: CameraDetectCurrentRateInput {
                now_ms: 1_000,
                partition: partition(),
                partition_digest: [7, 5, 7, 5, 7, 5],
            },
            effects: &effects,
            status: || panic!("nonselected handoff sampled status"),
        },
    ))
    .unwrap();
    let OrdinaryCameraDetectCurrent::Other { request, input } = result else {
        panic!("nonselected camera input was consumed")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/camera-detection/capture-runs/session%ZZ/stop"
    );
    assert!(matches!(
        input.body,
        CameraDiagnosticDispatchBody::DiagnosticJson(CameraDiagnosticJsonValue::String(value))
            if value == "retained-body-marker"
    ));
    assert_eq!(input.query, query.as_slice());
    assert!(effects.trace.lock().unwrap().is_empty());
}

/// A sink refusal reports output failure after one effect sequence without replay.
#[test]
fn sink_failure_does_not_replay_selected_effects() {
    let effects = Effects::new(true);
    let mut sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let failure = execute_terminal(
        OrdinaryParsedDispatch::Admitted(admitted(DETECT_PATH)),
        input(CameraDiagnosticDispatchBody::DiagnosticJson(selected_body())),
        &effects,
        &mut sink,
    );
    assert!(matches!(
        failure,
        Err(OrdinaryTerminalError::Output("sink failure"))
    ));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "frame:frame-fixture", "detect:4"]
    );
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}
