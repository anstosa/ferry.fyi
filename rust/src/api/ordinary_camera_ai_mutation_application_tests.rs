use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        camera_ai_mutation::{CameraAiCropPreview, CameraAiMutationFailure},
        camera_ai_read_application::{CameraAiQueryEntry, CameraAiQueryValue},
        camera_diagnostic_dispatch::CameraDiagnosticDispatchBody,
        camera_diagnostic_document_mutation::CameraDiagnosticJsonValue,
    },
    contract::generated_camera_diagnostics::OpenaiCameraCropPreviewSource,
    http::{
        admin_typed_confirmation::{
            AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
        },
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        camera_diagnostic_rate::CameraDiagnosticRateLimits,
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        freshness::Freshness,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiLimitOverrides, OrdinaryApiOriginInput, OrdinaryApiRateInput,
            OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryApplicationRequest, BoundOrdinaryDecoded, OrdinaryBodyPreparation,
            OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure, OrdinaryParsedDispatch,
            prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const BODY: &[u8] = br#"{"decoded":"outside-application"}"#;
const CUSTODY_QUERY: [CameraAiQueryEntry<'static>; 1] = [CameraAiQueryEntry {
    key: "custody",
    value: CameraAiQueryValue::Scalar("retained"),
}];

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because fixtures use identity transfer.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected camera AI mutation codec")
    }

    /// reject codec completion because fixtures use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected camera AI mutation codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// observe framed bytes while the typed body remains separately decoded.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(())
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject parsing because start-run consumes no typed body.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected bodyless camera AI parser")
    }
}

/// complete ordinary ingress, body framing, parsing and admission for one JSON POST.
fn admitted_body(target: &'static str) -> BoundOrdinaryApplicationRequest<'static, ()> {
    admit(decoded_body(target))
}

/// complete ordinary framing and parsing before origin or quota admission.
fn decoded_body(target: &'static str) -> BoundOrdinaryDecoded<'static, ()> {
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
        panic!("camera AI mutation body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("camera AI mutation framing failed"));
    representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("camera AI mutation parsing failed"))
}

/// complete ordinary ingress and admission for one bodyless lifecycle or preflight request.
fn parsed_bodyless(
    method: &'static str,
    target: &'static str,
) -> OrdinaryParsedDispatch<'static, ()> {
    admit_dispatch(decoded_bodyless(method, target), method)
}

/// retain one parsed bodyless request before ordinary admission.
fn decoded_bodyless(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryDecoded<'static, ()> {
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
        panic!("bodyless camera AI mutation was not admitted")
    };
    body.decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless camera AI decoding failed"))
}

/// produce one actual ordinary quota terminal without constructing private fields.
fn quota_terminal() -> OrdinaryParsedDispatch<'static, ()> {
    let limits = OrdinaryApiRateLimits::new(OrdinaryApiLimitOverrides {
        ad_measurement: Some("1"),
        ..Default::default()
    });
    let origin = OrdinaryApiOriginInput {
        origin_header: Some("https://ferry.fyi"),
        requested_method: None,
        requested_headers: None,
        trusted_origins: &[],
    };
    let rate = || OrdinaryApiRateInput {
        partition: partition(),
        now_ms: 1_000,
        partition_digest: [6, 5, 6, 5, 6, 5],
    };
    let first = decoded_body("/api/ads/exposures")
        .admit(origin, rate(), &limits, || WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        })
        .unwrap();
    assert!(matches!(first, OrdinaryParsedDispatch::Admitted(_)));
    decoded_body("/api/ads/exposures")
        .admit(origin, rate(), &limits, || WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        })
        .unwrap()
}

/// extract one admitted bodyless lifecycle mutation for direct application fixtures.
fn admitted_bodyless(target: &'static str) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let OrdinaryParsedDispatch::Admitted(request) = parsed_bodyless("POST", target) else {
        panic!("bodyless camera AI mutation did not reach the application")
    };
    request
}

/// apply the real ordinary origin and limiter admission to one parsed request.
fn admit(
    decoded: crate::http::ordinary_request_body::BoundOrdinaryDecoded<'static, ()>,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let OrdinaryParsedDispatch::Admitted(request) = admit_dispatch(decoded, "POST") else {
        panic!("camera AI mutation did not reach the application")
    };
    request
}

/// apply ordinary admission while retaining held preflight variants.
fn admit_dispatch(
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
                partition_digest: [6, 5, 6, 5, 6, 5],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// poll one source-only future whose in-memory ports settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("camera AI mutation fixture remained pending"),
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// return one validated subject through the existing authentication boundary.
    fn validate<'request>(
        &mut self,
        _: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(105.0),
            subject: Some("auth0|camera-ai-mutation".into()),
        }))
    }

    /// keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// obtain an unforgeable verified user without constructing private auth fields.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-camera-ai-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://ferry.fyi/api/admin/camera-detection/ai/runs",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("owner fixture did not produce a verified user")
    };
    user
}

pub(in crate::api) struct Effects {
    owner: bool,
    trace: Mutex<Vec<&'static str>>,
}

impl Effects {
    /// construct one isolated in-memory AI fixture.
    pub(in crate::api) const fn new(owner: bool) -> Self {
        Self {
            owner,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// freeze the owner-cache clock for deterministic mutations.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return only the selected token-bound identity before AI effects.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-camera-ai-token");
        self.trace.lock().unwrap().push("owner");
        // select the fixture identity without replacing owner policy
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|camera-ai-mutation".into(),
        }))
    }

    /// keep compatibility lookup unreachable after authoritative user-info.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// compare only inert reset phrases through the existing required port.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirm");
        provided == expected
    }
}

impl CameraAiMutationEffects for Effects {
    /// return a prepared projection for one inert saved camera identity.
    fn crop_preview<'effect>(
        &'effect self,
        camera_id: &'effect str,
    ) -> impl Future<Output = Result<CameraAiCropPreview, CameraAiMutationFailure>> + Send + 'effect
    {
        assert_eq!(camera_id, "camera-fixture");
        self.trace.lock().unwrap().push("crop");
        ready(Ok(CameraAiCropPreview {
            camera_id: camera_id.into(),
            annotation_digest: "fixture-digest".into(),
            saved_config_json: "{\"reviewed\":true}".into(),
            source: OpenaiCameraCropPreviewSource {
                image_base64: "AA==".into(),
                content_type: "image/png".into(),
            },
            prepared: vec![
                (
                    "imageBase64".into(),
                    AdminConfirmationJsonValue::String("AQ==".into()),
                ),
                (
                    "cameraId".into(),
                    AdminConfirmationJsonValue::String(camera_id.into()),
                ),
            ],
        }))
    }

    /// acknowledge one inert run without starting provider or background work.
    fn start_run(&self) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send {
        self.trace.lock().unwrap().push("start");
        ready(Ok("run-fixture".into()))
    }

    /// acknowledge one camera-scoped inert run without provider or background work.
    fn start_camera_run<'effect>(
        &'effect self,
        camera_id: &'effect str,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send + 'effect {
        assert_eq!(camera_id, "9048");
        self.trace.lock().unwrap().push("start-camera");
        ready(Ok("run-camera-fixture".into()))
    }

    /// acknowledge one inert generation after the retained confirmation owner.
    fn reset(&self) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send {
        self.trace.lock().unwrap().push("reset");
        ready(Ok("generation-fixture".into()))
    }
}

/// return one stable trusted partition for the existing owner-AI limiter.
fn partition() -> IpPartition {
    IpPartition::from_trusted_text("192.0.2.65").unwrap()
}

/// construct one decoded scalar string.
fn text(value: &str) -> AdminConfirmationJsonValue {
    AdminConfirmationJsonValue::String(value.into())
}

/// construct one exact crop selector accepted by the existing owner.
fn crop_body() -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![("cameraId".into(), text("camera-fixture"))])
}

/// construct one exact reset confirmation accepted by the existing owner.
fn reset_confirmation() -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![
        ("action".into(), text("reset-camera-ai-history")),
        ("target".into(), text("camera-ai-history:local")),
        (
            "confirmation".into(),
            text("CONFIRM reset-camera-ai-history camera-ai-history:local"),
        ),
    ])
}

/// execute one selected AI mutation through dispatch and its existing typed owner.
fn execute(
    request: BoundOrdinaryApplicationRequest<'static, ()>,
    input: CameraDiagnosticDispatchInput<'static>,
    effects: &Effects,
) -> OrdinaryCameraAiMutationResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let limits = CameraDiagnosticRateLimits::default();
    let status_trace = &effects.trace;
    let mut status = || {
        status_trace.lock().unwrap().push("status");
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    };
    let result = settle(execute_ordinary_camera_ai_mutation(
        request,
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        input,
        OrdinaryCameraAiMutationPorts {
            authorizer: &authorizer,
            user: &user,
            admission: CameraAiMutationAdmission {
                limits: &limits,
                partition: partition(),
                now_ms: 1_000,
                partition_digest: [6, 5, 6, 5, 6, 5],
            },
            status: &mut status,
            effects,
        },
    ))
    .expect("ordinary camera AI mutation");
    let OrdinaryCameraAiMutation::Response(response) = result else {
        panic!("camera AI mutation was not selected")
    };
    response
}

/// crop preview retains the saved-camera selector and raw response projection.
#[test]
fn crop_preview_uses_existing_typed_owner() {
    let effects = Effects::new(true);
    let response = execute(
        admitted_body("/api/admin/camera-detection/crop-preview"),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::AdminConfirmation(crop_body()),
            query: &[],
        },
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["owner", "crop"]);
    assert_eq!(response.diagnostic_rate_headers().len(), 1);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, None);
    assert_eq!(response.cache.surrogate_control, None);
    assert!(plan.buffered.is_none());
    assert_eq!(plan.raw_body, Some(response.representation()));
    assert_eq!(plan.status, 200);
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("\"cameraId\":\"camera-fixture\"")
    );
}

/// start-run rejects an already-decoded non-object body without lifecycle work.
#[test]
fn start_run_rejects_a_non_object_body() {
    let effects = Effects::new(true);
    let response = execute(
        admitted_bodyless("/api/admin/camera-detection/ai/runs"),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(CameraDiagnosticJsonValue::String(
                "ignored-start-body".into(),
            )),
            query: &CUSTODY_QUERY,
        },
        &effects,
    );
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["owner"]);
    assert_eq!(
        response.representation(),
        b"{\"error\":\"Expected an optional saved numeric camera ID only\"}\n"
    );
    assert_eq!(response.plan(Freshness::default()).status, 422);
}

/// reset remains behind exact typed confirmation before the held lifecycle effect.
#[test]
fn reset_preserves_confirmation_and_effect_order() {
    let effects = Effects::new(true);
    let response = execute(
        admitted_body("/api/admin/camera-detection/ai/reset"),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::AdminConfirmation(reset_confirmation()),
            query: &[],
        },
        &effects,
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "confirm", "reset"]
    );
    assert_eq!(
        response.representation(),
        b"{\"generation\":\"generation-fixture\"}\n"
    );
    assert_eq!(response.plan(Freshness::default()).status, 200);
}

/// missing reset confirmation remains a buffered owner-middleware response.
#[test]
fn invalid_reset_confirmation_never_reaches_lifecycle_effect() {
    let effects = Effects::new(true);
    let response = execute(
        admitted_body("/api/admin/camera-detection/ai/reset"),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::AdminConfirmation(
                AdminTypedConfirmationBody::Other,
            ),
            query: &[],
        },
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "status"]
    );
    assert!(plan.buffered.is_some());
    assert_eq!(plan.raw_body, None);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert_eq!(plan.status, 400);
}

/// owner denial stops before limiter accounting and every held AI effect.
#[test]
fn owner_denial_preserves_buffered_error_boundary() {
    let effects = Effects::new(false);
    let response = execute(
        admitted_bodyless("/api/admin/camera-detection/ai/runs"),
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
    assert_eq!(plan.status, 403);
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("Administrator access required")
    );
}

/// document mutations return unchanged without invoking the AI owner.
#[test]
fn unrelated_camera_mutation_returns_to_original_owner() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let limits = CameraDiagnosticRateLimits::default();
    let mut status = || panic!("document handoff sampled status");
    let result = settle(execute_ordinary_camera_ai_mutation(
        admitted_body("/api/admin/camera-detection/save-annotations"),
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(CameraDiagnosticJsonValue::Null),
            query: &[],
        },
        OrdinaryCameraAiMutationPorts {
            authorizer: &authorizer,
            user: &user,
            admission: CameraAiMutationAdmission {
                limits: &limits,
                partition: partition(),
                now_ms: 1_000,
                partition_digest: [6, 5, 6, 5, 6, 5],
            },
            status: &mut status,
            effects: &effects,
        },
    ))
    .expect("document mutation handoff");
    let OrdinaryCameraAiMutation::Other { request, input } = result else {
        panic!("AI application consumed a document mutation")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/camera-detection/save-annotations"
    );
    assert!(matches!(
        input.body,
        CameraDiagnosticDispatchBody::DiagnosticJson(CameraDiagnosticJsonValue::Null)
    ));
    assert!(effects.trace.lock().unwrap().is_empty());
}

#[derive(Default)]
struct Sink {
    fail_status: bool,
    statuses: Vec<u16>,
    headers: Vec<BufferedHeaderName>,
    bodies: Vec<Option<Vec<u8>>>,
}

impl BufferedResponseSink for Sink {
    type Error = &'static str;

    /// retain final status selection or inject one output-only refusal.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        // fail before recording any physical response operation
        if self.fail_status {
            return Err("sink failure");
        }
        self.statuses.push(status);
        Ok(())
    }

    /// retain only typed set-header ownership.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.headers.push(name);
        Ok(())
    }

    /// retain only typed append-header ownership.
    fn append(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.headers.push(name);
        Ok(())
    }

    /// accept the existing Vary append without formatting a header.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept existing removal ownership without a physical response.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// copy final representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// execute one AI mutation terminal with existing inert effect custody.
fn execute_terminal(
    dispatch: OrdinaryParsedDispatch<'static, ()>,
    input: CameraDiagnosticDispatchInput<'static>,
    effects: &Effects,
    sink: &mut Sink,
) -> Result<
    Option<OrdinaryCameraAiMutationHandoff<'static, 'static, ()>>,
    OrdinaryTerminalError<&'static str>,
> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let limits = CameraDiagnosticRateLimits::default();
    let status_trace = &effects.trace;
    let mut status = || {
        status_trace.lock().unwrap().push("status");
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    };
    settle(execute_ordinary_camera_ai_mutation_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        input,
        OrdinaryCameraAiMutationPorts {
            authorizer: &authorizer,
            user: &user,
            admission: CameraAiMutationAdmission {
                limits: &limits,
                partition: partition(),
                now_ms: 1_000,
                partition_digest: [6, 5, 6, 5, 6, 5],
            },
            status: &mut status,
            effects,
        },
        Freshness::default(),
        sink,
    ))
}

/// completed crop and lifecycle mutations write only their existing responses.
#[test]
fn terminal_writes_completed_crop_and_start_responses() {
    let crop_effects = Effects::new(true);
    let mut crop_sink = Sink::default();
    let crop_remaining = execute_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_body("/api/admin/camera-detection/crop-preview")),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::AdminConfirmation(crop_body()),
            query: &[],
        },
        &crop_effects,
        &mut crop_sink,
    )
    .unwrap();
    assert!(crop_remaining.is_none());
    assert_eq!(
        crop_effects.trace.lock().unwrap().as_slice(),
        ["owner", "crop"]
    );
    assert_eq!(crop_sink.statuses, [200]);
    assert_eq!(crop_sink.bodies.len(), 1);

    let start_effects = Effects::new(true);
    let mut start_sink = Sink::default();
    let start_remaining = execute_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_bodyless("/api/admin/camera-detection/ai/runs")),
        CameraDiagnosticDispatchInput::without_body(),
        &start_effects,
        &mut start_sink,
    )
    .unwrap();
    assert!(start_remaining.is_none());
    assert_eq!(
        start_effects.trace.lock().unwrap().as_slice(),
        ["owner", "start"]
    );
    assert_eq!(start_sink.statuses, [202]);
}

/// document ownership and held preflight remain outside the AI mutation terminal.
#[test]
fn terminal_preserves_document_and_preflight_dispatches() {
    let cases = [
        (
            OrdinaryParsedDispatch::Admitted(admitted_body(
                "/api/admin/camera-detection/save-annotations",
            )),
            "POST",
        ),
        (
            parsed_bodyless("OPTIONS", "/api/admin/camera-detection/ai/runs"),
            "OPTIONS",
        ),
        (quota_terminal(), "TERMINAL"),
        (
            OrdinaryParsedDispatch::InconsistentSelection(decoded_bodyless(
                "GET",
                "/api/admin/camera-detection/ai",
            )),
            "INCONSISTENT",
        ),
    ];
    // exercise one distinct camera owner and one parser-held preflight independently
    for (dispatch, method) in cases {
        let effects = Effects::new(true);
        let mut sink = Sink::default();
        let handoff = execute_terminal(
            dispatch,
            CameraDiagnosticDispatchInput {
                body: CameraDiagnosticDispatchBody::DiagnosticJson(CameraDiagnosticJsonValue::Null),
                query: &CUSTODY_QUERY,
            },
            &effects,
            &mut sink,
        )
        .unwrap()
        .expect("unselected camera AI dispatch disappeared");

        // retain either exact document ownership or the held preflight variant
        match handoff.dispatch {
            OrdinaryParsedDispatch::Admitted(request) => assert_eq!(
                request.ingress().request().target,
                "/api/admin/camera-detection/save-annotations"
            ),
            OrdinaryParsedDispatch::PreflightHeld { .. } => assert_eq!(method, "OPTIONS"),
            OrdinaryParsedDispatch::Terminal { .. } => assert_eq!(method, "TERMINAL"),
            OrdinaryParsedDispatch::InconsistentSelection(_) => assert_eq!(method, "INCONSISTENT"),
        }
        assert!(matches!(
            handoff.input.body,
            CameraDiagnosticDispatchBody::DiagnosticJson(CameraDiagnosticJsonValue::Null)
        ));
        assert_eq!(handoff.input.query, CUSTODY_QUERY.as_slice());
        assert!(effects.trace.lock().unwrap().is_empty());
        assert!(sink.statuses.is_empty());
    }

    let effects = Effects::new(true);
    let mut sink = Sink::default();
    let handoff = execute_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_body("/api/admin/camera-detection/crop-preview")),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(CameraDiagnosticJsonValue::Null),
            query: &CUSTODY_QUERY,
        },
        &effects,
        &mut sink,
    )
    .unwrap()
    .expect("wrong AI profile lost custody");
    assert!(matches!(
        handoff.input.body,
        CameraDiagnosticDispatchBody::DiagnosticJson(CameraDiagnosticJsonValue::Null)
    ));
    assert_eq!(handoff.input.query, CUSTODY_QUERY.as_slice());
    assert!(effects.trace.lock().unwrap().is_empty());
    assert!(sink.statuses.is_empty());
}

/// a held sink refusal returns through the common output error without effect replay.
#[test]
fn terminal_types_sink_failure() {
    let effects = Effects::new(true);
    let mut sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let failure = execute_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_bodyless("/api/admin/camera-detection/ai/runs")),
        CameraDiagnosticDispatchInput::without_body(),
        &effects,
        &mut sink,
    );
    assert!(matches!(
        failure,
        Err(OrdinaryTerminalError::Output("sink failure"))
    ));
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["owner", "start"]);
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}
