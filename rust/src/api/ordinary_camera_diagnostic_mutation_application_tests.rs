use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        camera_ai_mutation::{
            CameraAiCropPreview, CameraAiMutationAdmission, CameraAiMutationEffects,
            CameraAiMutationFailure,
        },
        camera_ai_read_application::{CameraAiQueryEntry, CameraAiQueryValue},
        camera_capture_mutation::{
            CameraCaptureFailure, CameraCaptureMutationEffects, CameraCaptureRunRequest,
        },
        camera_capture_validation::CameraCaptureValidationEffects,
        camera_detect_current::{
            CameraDetectCurrentEffects, CameraDetectCurrentFailure, CameraDetectCurrentRateInput,
            CameraDetectorImage, CameraDetectorMask,
        },
        camera_diagnostic_dispatch::CameraDiagnosticDispatchBody,
        camera_diagnostic_document_mutation::{
            CameraDiagnosticBenchmarkFrame, CameraDiagnosticBenchmarkInputs,
            CameraDiagnosticJsonValue as Json, CameraDiagnosticWritableDocument,
        },
        camera_diagnostic_reads::CameraCaptureRunSummary,
        ordinary_admin_camera_mutation_composition_application::{
            OrdinaryAdminCameraMutationHandoff, OrdinaryAdminCameraMutationPorts,
            execute_ordinary_admin_camera_mutation_composition_terminal,
        },
    },
    contract::{CameraDetectionAreasConfig, camera_detection_areas_config},
    http::{
        admin_typed_confirmation::AdminConfirmationComparison,
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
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
        panic!("unexpected diagnostic mutation codec")
    }

    /// reject codec completion because fixtures use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected diagnostic mutation codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// observe framed bytes while typed diagnostic values remain separately decoded.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(())
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject parsing because the selected lifecycle request has no body.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected bodyless diagnostic parser")
    }
}

/// complete ordinary ingress, body framing, parsing and admission for one JSON mutation.
fn admitted_body(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    admit(decoded_body(method, target))
}

/// complete ordinary framing and parsing before origin or quota admission.
fn decoded_body(method: &'static str, target: &'static str) -> BoundOrdinaryDecoded<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method,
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
        panic!("diagnostic mutation body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("diagnostic mutation framing failed"));
    representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("diagnostic mutation parsing failed"))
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
        panic!("bodyless diagnostic mutation was not admitted")
    };
    body.decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless diagnostic decoding failed"))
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
        partition_digest: [6, 4, 6, 4, 6, 4],
    };
    let status = || WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    };
    let first = decoded_body("POST", "/api/ads/exposures")
        .admit(origin, rate(), &limits, status)
        .unwrap();
    assert!(matches!(first, OrdinaryParsedDispatch::Admitted(_)));
    decoded_body("POST", "/api/ads/exposures")
        .admit(origin, rate(), &limits, status)
        .unwrap()
}

/// extract one admitted bodyless lifecycle mutation for direct application fixtures.
fn admitted_bodyless(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let OrdinaryParsedDispatch::Admitted(request) = parsed_bodyless(method, target) else {
        panic!("bodyless diagnostic mutation did not reach the application")
    };
    request
}

/// apply the real ordinary origin and limiter admission to one parsed request.
fn admit(
    decoded: crate::http::ordinary_request_body::BoundOrdinaryDecoded<'static, ()>,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let OrdinaryParsedDispatch::Admitted(request) = admit_dispatch(decoded, "POST") else {
        panic!("diagnostic mutation did not reach the application")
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
                partition_digest: [6, 4, 6, 4, 6, 4],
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
        Poll::Pending => panic!("diagnostic mutation fixture remained pending"),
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
            issued_at_seconds: Some(104.0),
            subject: Some("auth0|camera-mutation".into()),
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
            authorization: Some("owner-camera-mutation-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://ferry.fyi/api/admin/camera-detection/capture-runs",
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
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// construct one isolated in-memory document and capture fixture.
    pub(in crate::api) const fn new(owner: bool) -> Self {
        Self {
            owner,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = CameraCaptureFailure;

    /// freeze the owner-cache clock for deterministic mutations.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return only the selected token-bound identity before business effects.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-camera-mutation-token");
        self.trace.lock().unwrap().push("owner".into());
        // select the fixture identity without replacing owner policy
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|camera-mutation".into(),
        }))
    }

    /// keep compatibility lookup unreachable after authoritative user-info.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(CameraCaptureFailure::NonError))
    }
}

impl AdminConfirmationComparison for Effects {
    /// compare inert bytes only if composition selects the wrong ai owner.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace
            .lock()
            .unwrap()
            .push("unexpected-ai-confirm".into());
        provided == expected
    }
}

impl CameraAiMutationEffects for Effects {
    /// reject accidental ai crop selection from document composition fixtures.
    fn crop_preview<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<CameraAiCropPreview, CameraAiMutationFailure>> + Send + 'effect
    {
        self.trace.lock().unwrap().push("unexpected-ai-crop".into());
        ready(Err(CameraAiMutationFailure::Unexpected))
    }

    /// reject accidental ai run selection from document composition fixtures.
    fn start_run(&self) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send {
        self.trace
            .lock()
            .unwrap()
            .push("unexpected-ai-start".into());
        ready(Err(CameraAiMutationFailure::Unexpected))
    }

    /// reject accidental scoped ai run selection from document composition fixtures.
    fn start_camera_run<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push("unexpected-ai-start-camera".into());
        ready(Err(CameraAiMutationFailure::Unexpected))
    }

    /// reject accidental ai reset selection from document composition fixtures.
    fn reset(&self) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send {
        self.trace
            .lock()
            .unwrap()
            .push("unexpected-ai-reset".into());
        ready(Err(CameraAiMutationFailure::Unexpected))
    }
}

impl CameraDetectCurrentEffects for Effects {
    type ValidatedImageUrl = String;

    /// reject accidental detector url validation from document composition fixtures.
    fn validate_wsdot_image_url(
        &self,
        _: Option<&Json>,
    ) -> Result<Self::ValidatedImageUrl, Self::Error> {
        self.trace
            .lock()
            .unwrap()
            .push("unexpected-detect-url".into());
        Err(CameraCaptureFailure::NonError)
    }

    /// reject accidental detector frame reads from document composition fixtures.
    fn read_benchmark_frame<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<CameraDetectorImage>, Self::Error>> + Send + 'effect
    {
        self.trace
            .lock()
            .unwrap()
            .push("unexpected-detect-frame".into());
        ready(Err(CameraCaptureFailure::NonError))
    }

    /// reject accidental detector image fetches from document composition fixtures.
    fn fetch_wsdot_image<'effect>(
        &'effect self,
        _: &'effect Self::ValidatedImageUrl,
    ) -> impl Future<Output = Result<CameraDetectorImage, Self::Error>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push("unexpected-detect-fetch".into());
        ready(Err(CameraCaptureFailure::NonError))
    }

    /// reject accidental detector compute calls from document composition fixtures.
    fn detect<'effect>(
        &'effect self,
        _: CameraDetectorImage,
        _: CameraDetectorMask<'effect>,
    ) -> impl Future<Output = Result<Json, Self::Error>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push("unexpected-detect-compute".into());
        ready(Err(CameraCaptureFailure::NonError))
    }

    /// retain accidental detector failure routing without physical logging.
    fn log_failure(&self, _: &CameraDetectCurrentFailure<Self::Error>) {
        self.trace
            .lock()
            .unwrap()
            .push("unexpected-detect-log".into());
    }
}

impl CameraDiagnosticDocumentMutationEffects for Effects {
    type MutationError = ();

    /// return inert current document facts for benchmark validation.
    fn benchmark_inputs(
        &self,
    ) -> impl Future<Output = Result<CameraDiagnosticBenchmarkInputs, Self::MutationError>> + Send
    {
        self.trace.lock().unwrap().push("inputs".into());
        ready(Ok(CameraDiagnosticBenchmarkInputs {
            camera_area_ids: vec![("camera-one".into(), vec!["queue-one".into()])],
            frames: vec![CameraDiagnosticBenchmarkFrame {
                camera_id: "camera-one".into(),
                frame_id: "control-one".into(),
            }],
        }))
    }

    /// return one stable source-equivalent timestamp.
    fn now_iso8601(&self) -> String {
        self.trace.lock().unwrap().push("clock".into());
        "2026-11-26T16:00:00.000Z".into()
    }

    /// retain one typed document replacement without touching physical storage.
    fn write_document(
        &self,
        document: CameraDiagnosticWritableDocument,
        _: Json,
    ) -> impl Future<Output = Result<String, Self::MutationError>> + Send {
        self.trace
            .lock()
            .unwrap()
            .push(format!("write:{document:?}"));
        ready(Ok("labels".into()))
    }
}

impl CameraCaptureValidationEffects for Effects {
    type Error = CameraCaptureFailure;

    /// return the static typed configuration without reading saved media or documents.
    fn read_saved_config(
        &self,
    ) -> impl Future<Output = Result<CameraDetectionAreasConfig, Self::Error>> + Send {
        self.trace.lock().unwrap().push("config".into());
        ready(Ok(camera_detection_areas_config().clone()))
    }
}

impl CameraCaptureMutationEffects for Effects {
    /// acknowledge one validated request without starting a process.
    fn start_capture(
        &self,
        request: CameraCaptureRunRequest,
    ) -> impl Future<Output = Result<CameraCaptureRunSummary, CameraCaptureFailure>> + Send {
        assert_eq!(request.session_id, "capture-fixture");
        assert_eq!(request.camera_ids, ["9166"]);
        self.trace.lock().unwrap().push("start".into());
        ready(Ok(summary()))
    }

    /// acknowledge one stop request without writing a marker.
    fn stop_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<(), CameraCaptureFailure>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("stop:{session_id}"));
        ready(Ok(()))
    }

    /// return an inert import count without reading or copying frames.
    fn import_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<f64, CameraCaptureFailure>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("import:{session_id}"));
        ready(Ok(3.0))
    }

    /// acknowledge the typed delete owner without removing physical files.
    fn delete_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<(), CameraCaptureFailure>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("delete:{session_id}"));
        ready(Ok(()))
    }
}

/// return one stable trusted partition for both existing camera limiters.
fn partition() -> IpPartition {
    IpPartition::from_trusted_text("192.0.2.64").unwrap()
}

/// construct one valid benchmark-label document in decoded property order.
fn valid_labels() -> Json {
    Json::Object(vec![(
        "frames".into(),
        Json::Object(vec![(
            "control-one".into(),
            Json::Object(vec![
                (
                    "areaStates".into(),
                    Json::Object(vec![("queue-one".into(), Json::String("empty".into()))]),
                ),
                ("cameraId".into(), Json::String("camera-one".into())),
                ("notes".into(), Json::String("negative control".into())),
            ]),
        )]),
    )])
}

/// construct one valid start request whose service effects remain in memory.
fn valid_start() -> Json {
    Json::Object(vec![
        ("sessionId".into(), Json::String("capture-fixture".into())),
        (
            "cameraIds".into(),
            Json::Array(vec![Json::String("9166".into())]),
        ),
        ("durationSeconds".into(), Json::Number(60.0)),
        ("imageLimit".into(), Json::Number(10.0)),
        ("intervalSeconds".into(), Json::Number(5.0)),
    ])
}

/// return one inert capture summary owned by the existing response projection.
fn summary() -> CameraCaptureRunSummary {
    CameraCaptureRunSummary {
        camera_ids: vec!["9166".into()],
        created_at: Some("2026-11-26T16:00:00.000Z".into()),
        duplicate_frames: 0.0,
        failed_frames: 0.0,
        image_limit: 10.0,
        imported_frames: 0.0,
        interval_seconds: 5.0,
        log_tail: "ready".into(),
        rounds_completed: 0.0,
        session_id: "capture-fixture".into(),
        status: "starting".into(),
        stored_bytes: 0.0,
        stored_frames: 0.0,
    }
}

/// execute one selected mutation through dispatch and its existing typed owner.
fn execute(
    request: BoundOrdinaryApplicationRequest<'static, ()>,
    input: CameraDiagnosticDispatchInput<'static>,
    effects: &Effects,
) -> OrdinaryCameraDiagnosticMutationResponse<'static> {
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
    let result = settle(execute_ordinary_camera_diagnostic_mutation(
        request,
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        input,
        OrdinaryCameraDiagnosticMutationPorts {
            authorizer: &authorizer,
            user: &user,
            limits: &limits,
            document_rate: CameraDiagnosticRateInput {
                now_ms: 1_000,
                partition: partition(),
                partition_digest: [6, 4, 6, 4, 6, 4],
            },
            capture_rate: CameraCaptureRateInput {
                now_ms: 1_000,
                partition: partition(),
                partition_digest: [6, 4, 6, 4, 6, 4],
            },
            document_effects: effects,
            capture_effects: effects,
            status: &mut status,
        },
    ))
    .expect("ordinary camera diagnostic mutation");
    let OrdinaryCameraDiagnosticMutation::Response(response) = result else {
        panic!("camera diagnostic mutation was not selected")
    };
    response
}

/// benchmark-label saves preserve typed validation, bytes, headers and effect order.
#[test]
fn document_mutation_uses_existing_owner_and_raw_sender() {
    let effects = Effects::new(true);
    let response = execute(
        admitted_body("POST", "/api/admin/camera-detection/save-benchmark-labels"),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(valid_labels()),
            query: &[],
        },
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(
        response.kind,
        OrdinaryCameraDiagnosticMutationKind::Document
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "inputs", "clock", "write:BenchmarkLabels"]
    );
    assert_eq!(
        response.representation(),
        b"{\"file\":\"labels\",\"ok\":true}\n"
    );
    assert_eq!(response.diagnostic_rate_headers().len(), 2);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert!(plan.buffered.is_none());
    assert_eq!(plan.raw_body, Some(response.representation()));
    assert_eq!(plan.status, 200);
}

/// capture start preserves validation before the held service acknowledgement.
#[test]
fn capture_start_uses_validation_and_typed_service_owner() {
    let effects = Effects::new(true);
    let response = execute(
        admitted_body("POST", "/api/admin/camera-detection/capture-runs"),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(valid_start()),
            query: &[],
        },
        &effects,
    );
    assert_eq!(response.kind, OrdinaryCameraDiagnosticMutationKind::Capture);
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "config", "start"]
    );
    assert_eq!(response.diagnostic_rate_headers().len(), 2);
    assert_eq!(response.plan(Freshness::default()).status, 202);
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("\"sessionId\":\"capture-fixture\"")
    );
}

/// capture stop reaches only the already-owned in-memory service port.
#[test]
fn capture_stop_preserves_decoded_session_identity() {
    let effects = Effects::new(true);
    let response = execute(
        admitted_bodyless(
            "POST",
            "/api/admin/camera-detection/capture-runs/capture-fixture/stop",
        ),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(Json::String(
                "ignored-stop-body".into(),
            )),
            query: &CUSTODY_QUERY,
        },
        &effects,
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "stop:capture-fixture"]
    );
    assert_eq!(response.representation(), b"{\"ok\":true}\n");
    assert_eq!(response.plan(Freshness::default()).status, 202);
}

/// capture import ignores a decoded body only after selecting its exact session.
#[test]
fn capture_import_ignores_decoded_body_after_selection() {
    let effects = Effects::new(true);
    let response = execute(
        admitted_bodyless(
            "POST",
            "/api/admin/camera-detection/capture-runs/capture-fixture/import",
        ),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::AdminConfirmation(
                crate::http::admin_typed_confirmation::AdminTypedConfirmationBody::Other,
            ),
            query: &CUSTODY_QUERY,
        },
        &effects,
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "import:capture-fixture"]
    );
    assert_eq!(
        response.representation(),
        b"{\"importedFrames\":3,\"ok\":true}\n"
    );
    assert_eq!(response.plan(Freshness::default()).status, 200);
}

/// capture delete delegates to the typed owner without application-level file removal.
#[test]
fn capture_delete_remains_behind_inert_effect_port() {
    let effects = Effects::new(true);
    let response = execute(
        admitted_bodyless(
            "DELETE",
            "/api/admin/camera-detection/capture-runs/capture-fixture",
        ),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(Json::Array(vec![Json::Bool(true)])),
            query: &CUSTODY_QUERY,
        },
        &effects,
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "delete:capture-fixture"]
    );
    assert_eq!(response.representation(), b"{\"ok\":true}\n");
    assert_eq!(response.plan(Freshness::default()).status, 200);
}

/// owner denial remains terminal before limiters, validation or held service ports.
#[test]
fn owner_denial_preserves_buffered_error_boundary() {
    let effects = Effects::new(false);
    let response = execute(
        admitted_body("POST", "/api/admin/camera-detection/save-benchmark-labels"),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(valid_labels()),
            query: &[],
        },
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
    assert_eq!(plan.status, 403);
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("Administrator access required")
    );
}

/// AI mutations return unchanged without invoking document or capture owners.
#[test]
fn unrelated_camera_mutation_returns_to_original_owner() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let limits = CameraDiagnosticRateLimits::default();
    let mut status = || panic!("AI handoff sampled status");
    let result = settle(execute_ordinary_camera_diagnostic_mutation(
        admitted_bodyless("POST", "/api/admin/camera-detection/ai/runs"),
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        CameraDiagnosticDispatchInput::without_body(),
        OrdinaryCameraDiagnosticMutationPorts {
            authorizer: &authorizer,
            user: &user,
            limits: &limits,
            document_rate: CameraDiagnosticRateInput {
                now_ms: 1_000,
                partition: partition(),
                partition_digest: [6, 4, 6, 4, 6, 4],
            },
            capture_rate: CameraCaptureRateInput {
                now_ms: 1_000,
                partition: partition(),
                partition_digest: [6, 4, 6, 4, 6, 4],
            },
            document_effects: &effects,
            capture_effects: &effects,
            status: &mut status,
        },
    ))
    .expect("AI mutation handoff");
    let OrdinaryCameraDiagnosticMutation::Other { request, input } = result else {
        panic!("document/capture application consumed an AI mutation")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/camera-detection/ai/runs"
    );
    assert!(matches!(input.body, CameraDiagnosticDispatchBody::None));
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

/// execute one diagnostic mutation terminal with existing inert effect custody.
fn execute_terminal(
    dispatch: OrdinaryParsedDispatch<'static, ()>,
    input: CameraDiagnosticDispatchInput<'static>,
    effects: &Effects,
    sink: &mut Sink,
) -> Result<
    Option<OrdinaryCameraDiagnosticMutationHandoff<'static, 'static, ()>>,
    OrdinaryTerminalError<&'static str, CameraDiagnosticDocumentMutationRouteError<()>>,
> {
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
    settle(execute_ordinary_camera_diagnostic_mutation_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        input,
        OrdinaryCameraDiagnosticMutationPorts {
            authorizer: &authorizer,
            user: &user,
            limits: &limits,
            document_rate: CameraDiagnosticRateInput {
                now_ms: 1_000,
                partition: partition(),
                partition_digest: [6, 4, 6, 4, 6, 4],
            },
            capture_rate: CameraCaptureRateInput {
                now_ms: 1_000,
                partition: partition(),
                partition_digest: [6, 4, 6, 4, 6, 4],
            },
            document_effects: effects,
            capture_effects: effects,
            status: &mut status,
        },
        Freshness::default(),
        sink,
    ))
}

/// execute the parent camera composition through the existing inert effect ports.
fn execute_composition_terminal(
    dispatch: OrdinaryParsedDispatch<'static, ()>,
    input: CameraDiagnosticDispatchInput<'static>,
    effects: &Effects,
    sink: &mut Sink,
) -> Result<
    Option<OrdinaryAdminCameraMutationHandoff<'static, 'static, ()>>,
    OrdinaryTerminalError<&'static str, CameraDiagnosticDocumentMutationRouteError<()>>,
> {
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
    settle(execute_ordinary_admin_camera_mutation_composition_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Development,
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        input,
        OrdinaryAdminCameraMutationPorts {
            authorizer: &authorizer,
            user: &user,
            limits: &limits,
            ai_admission: CameraAiMutationAdmission {
                limits: &limits,
                partition: partition(),
                now_ms: 1_000,
                partition_digest: [6, 4, 6, 4, 6, 4],
            },
            document_rate: CameraDiagnosticRateInput {
                now_ms: 1_000,
                partition: partition(),
                partition_digest: [6, 4, 6, 4, 6, 4],
            },
            capture_rate: CameraCaptureRateInput {
                now_ms: 1_000,
                partition: partition(),
                partition_digest: [6, 4, 6, 4, 6, 4],
            },
            detect_rate: CameraDetectCurrentRateInput {
                now_ms: 1_000,
                partition: partition(),
                partition_digest: [6, 4, 6, 4, 6, 4],
            },
            ai_effects: effects,
            document_effects: effects,
            capture_effects: effects,
            detect_effects: effects,
            status: &mut status,
        },
        Freshness::default(),
        sink,
    ))
}

/// composition selects only the document owner and writes its response once.
#[test]
fn composition_selects_only_document_owner() {
    let effects = Effects::new(true);
    let mut sink = Sink::default();
    let remaining = execute_composition_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_body(
            "POST",
            "/api/admin/camera-detection/save-benchmark-labels",
        )),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(valid_labels()),
            query: &[],
        },
        &effects,
        &mut sink,
    )
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "inputs", "clock", "write:BenchmarkLabels"]
    );
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies.len(), 1);
}

/// composition returns a camera read and its sidecar untouched.
#[test]
fn composition_preserves_unselected_camera_input() {
    let effects = Effects::new(true);
    let mut sink = Sink::default();
    let handoff = execute_composition_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_bodyless(
            "GET",
            "/api/admin/camera-detection/camera-benchmark.json",
        )),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::None,
            query: &CUSTODY_QUERY,
        },
        &effects,
        &mut sink,
    )
    .unwrap()
    .expect("camera read lost composition custody");
    let OrdinaryParsedDispatch::Admitted(request) = handoff.dispatch else {
        panic!("camera read changed parser ownership")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/camera-detection/camera-benchmark.json"
    );
    assert!(matches!(
        handoff.input.body,
        CameraDiagnosticDispatchBody::None
    ));
    assert_eq!(handoff.input.query, CUSTODY_QUERY.as_slice());
    assert!(effects.trace.lock().unwrap().is_empty());
    assert!(sink.statuses.is_empty());
}

/// composition keeps completed effects terminal when output refuses them.
#[test]
fn composition_sink_failure_does_not_replay() {
    let effects = Effects::new(true);
    let mut sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let failure = execute_composition_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_body(
            "POST",
            "/api/admin/camera-detection/save-benchmark-labels",
        )),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(valid_labels()),
            query: &[],
        },
        &effects,
        &mut sink,
    );
    assert!(matches!(
        failure,
        Err(OrdinaryTerminalError::Output("sink failure"))
    ));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "inputs", "clock", "write:BenchmarkLabels"]
    );
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}

/// completed document and capture mutations write their existing raw responses once.
#[test]
fn terminal_writes_completed_document_and_capture_responses() {
    let document_effects = Effects::new(true);
    let mut document_sink = Sink::default();
    let document_remaining = execute_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_body(
            "POST",
            "/api/admin/camera-detection/save-benchmark-labels",
        )),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(valid_labels()),
            query: &[],
        },
        &document_effects,
        &mut document_sink,
    )
    .unwrap();
    assert!(document_remaining.is_none());
    assert_eq!(document_sink.statuses, [200]);
    assert_eq!(document_sink.bodies.len(), 1);

    let capture_effects = Effects::new(true);
    let mut capture_sink = Sink::default();
    let capture_remaining = execute_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_body(
            "POST",
            "/api/admin/camera-detection/capture-runs",
        )),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(valid_start()),
            query: &[],
        },
        &capture_effects,
        &mut capture_sink,
    )
    .unwrap();
    assert!(capture_remaining.is_none());
    assert_eq!(
        capture_effects.trace.lock().unwrap().as_slice(),
        ["owner", "config", "start"]
    );
    assert_eq!(capture_sink.statuses, [202]);
}

/// AI ownership and held preflight remain outside the document and capture terminal.
#[test]
fn terminal_preserves_ai_and_preflight_dispatches() {
    let cases = [
        (
            OrdinaryParsedDispatch::Admitted(admitted_bodyless(
                "POST",
                "/api/admin/camera-detection/ai/runs",
            )),
            "POST",
        ),
        (
            parsed_bodyless("OPTIONS", "/api/admin/camera-detection/capture-runs"),
            "OPTIONS",
        ),
        (quota_terminal(), "TERMINAL"),
        (
            OrdinaryParsedDispatch::InconsistentSelection(decoded_bodyless(
                "GET",
                "/api/admin/camera-detection/capture-runs",
            )),
            "INCONSISTENT",
        ),
        (
            OrdinaryParsedDispatch::Admitted(admitted_bodyless(
                "POST",
                "/api/admin/camera-detection/capture-runs/session%ZZ/stop",
            )),
            "MALFORMED",
        ),
    ];
    // exercise a distinct mutation owner and one parser-held preflight independently
    for (dispatch, method) in cases {
        let effects = Effects::new(true);
        let mut sink = Sink::default();
        let handoff = execute_terminal(
            dispatch,
            CameraDiagnosticDispatchInput {
                body: CameraDiagnosticDispatchBody::None,
                query: &CUSTODY_QUERY,
            },
            &effects,
            &mut sink,
        )
        .unwrap()
        .expect("unselected diagnostic mutation disappeared");

        // retain either exact AI ownership or the held preflight variant
        match handoff.dispatch {
            OrdinaryParsedDispatch::Admitted(request) => {
                let target = match method {
                    "POST" => "/api/admin/camera-detection/ai/runs",
                    "MALFORMED" => "/api/admin/camera-detection/capture-runs/session%ZZ/stop",
                    _ => panic!("unexpected admitted diagnostic handoff marker"),
                };
                assert_eq!(request.ingress().request().target, target);
            }
            OrdinaryParsedDispatch::PreflightHeld { .. } => assert_eq!(method, "OPTIONS"),
            OrdinaryParsedDispatch::Terminal { .. } => assert_eq!(method, "TERMINAL"),
            OrdinaryParsedDispatch::InconsistentSelection(_) => assert_eq!(method, "INCONSISTENT"),
        }
        assert!(matches!(
            handoff.input.body,
            CameraDiagnosticDispatchBody::None
        ));
        assert_eq!(handoff.input.query, CUSTODY_QUERY.as_slice());
        assert!(effects.trace.lock().unwrap().is_empty());
        assert!(sink.statuses.is_empty());
    }

    let effects = Effects::new(true);
    let mut sink = Sink::default();
    let handoff = execute_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_body(
            "POST",
            "/api/admin/camera-detection/save-benchmark-labels",
        )),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::None,
            query: &CUSTODY_QUERY,
        },
        &effects,
        &mut sink,
    )
    .unwrap()
    .expect("wrong diagnostic profile lost custody");
    assert!(matches!(
        handoff.input.body,
        CameraDiagnosticDispatchBody::None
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
        OrdinaryParsedDispatch::Admitted(admitted_body(
            "POST",
            "/api/admin/camera-detection/save-benchmark-labels",
        )),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(valid_labels()),
            query: &[],
        },
        &effects,
        &mut sink,
    );
    assert!(matches!(
        failure,
        Err(OrdinaryTerminalError::Output("sink failure"))
    ));
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}
