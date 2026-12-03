use std::{
    fmt::Write as _,
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::camera_diagnostic_document_mutation::{
        CameraDiagnosticBenchmarkFrame, CameraDiagnosticBenchmarkInputs,
        CameraDiagnosticDocumentMutationEffects, CameraDiagnosticMutationAdmission,
        CameraDiagnosticRateInput, CameraDiagnosticWritableDocument,
    },
    api::camera_diagnostic_reads::DevelopmentCameraDiagnostics,
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt, authorize,
        },
        application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects},
        camera_diagnostic_rate::CameraDiagnosticRateLimits,
        rate_limit::IpPartition,
    },
};

type Json = CameraDiagnosticJsonValue;

/// poll only intentionally ready fixture futures
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// return one ordinary validated owner subject
    fn validate<'request>(
        &mut self,
        _mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(100.0),
            subject: Some("auth0|fixture".into()),
        }))
    }

    /// keep the inert fixture token non-revoked
    fn revoked(
        &mut self,
        _subject: &str,
        _issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// obtain a verified user through the real auth boundary
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-token"),
            body_access_token: None,
            dpop_proof: None,
            form_encoded: false,
            method: "POST",
            query_access_token: None,
            request_url: "https://fixture.invalid/api/admin/camera-detection/save-annotations",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("fixture did not produce a verified user");
    };
    user
}

struct Effects {
    owner: bool,
    trace: Mutex<Vec<&'static str>>,
    writes: Mutex<Vec<(CameraDiagnosticWritableDocument, Json)>>,
}

impl Effects {
    /// construct one inert held-effect fixture
    fn new(owner: bool) -> Self {
        Self {
            owner,
            trace: Mutex::new(Vec::new()),
            writes: Mutex::new(Vec::new()),
        }
    }

    /// return the last saved payload encoded like the source write helper
    fn saved_bytes(&self) -> Option<Vec<u8>> {
        self.writes
            .lock()
            .unwrap()
            .last()
            .map(|(_, payload)| encode_camera_diagnostic_document(payload).unwrap())
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// freeze the owner-cache clock
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return the selected owner identity
    fn user_info<'effect>(
        &'effect self,
        _access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("owner");
        ready(Ok(OwnerIdentity {
            email: Some(
                // select the verified identity
                if self.owner {
                    "ANSTOSA@gmail.com"
                } else {
                    "other@example.invalid"
                }
                .into(),
            ),
            subject: "auth0|fixture".into(),
        }))
    }

    /// keep the compatibility lookup unreachable
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl CameraDiagnosticDocumentMutationEffects for Effects {
    type MutationError = ();

    /// return the current inert annotation and manifest facts
    fn benchmark_inputs(
        &self,
    ) -> impl Future<Output = Result<CameraDiagnosticBenchmarkInputs, Self::MutationError>> + Send
    {
        self.trace.lock().unwrap().push("inputs");
        ready(Ok(CameraDiagnosticBenchmarkInputs {
            camera_area_ids: vec![("camera-one".into(), vec!["queue-one".into()])],
            frames: vec![CameraDiagnosticBenchmarkFrame {
                camera_id: "camera-one".into(),
                frame_id: "control-one".into(),
            }],
        }))
    }

    /// return one stable source-equivalent clock value
    fn now_iso8601(&self) -> String {
        self.trace.lock().unwrap().push("clock");
        "2026-11-26T04:00:00.000Z".into()
    }

    /// capture the exact payload without touching physical storage
    fn write_document(
        &self,
        document: CameraDiagnosticWritableDocument,
        payload: Json,
    ) -> impl Future<Output = Result<String, Self::MutationError>> + Send {
        self.trace.lock().unwrap().push("write");
        self.writes.lock().unwrap().push((document, payload));
        ready(Ok(match document {
            CameraDiagnosticWritableDocument::Annotations => "annotations",
            CameraDiagnosticWritableDocument::BenchmarkLabels => "labels",
        }
        .into()))
    }
}

/// construct one valid annotation payload in actual request property order
fn valid_annotations() -> Json {
    Json::Object(vec![
        (
            "cameraIds".into(),
            Json::Array(vec![Json::String("camera-one".into())]),
        ),
        (
            "cameras".into(),
            Json::Object(vec![(
                "camera-one".into(),
                Json::Object(vec![
                    (
                        "allowedAreas".into(),
                        Json::Array(vec![Json::Object(vec![
                            ("id".into(), Json::String("queue-one".into())),
                            ("label".into(), Json::String("Queue one".into())),
                            (
                                "polygon".into(),
                                Json::Array(vec![
                                    point(0.0, 0.0),
                                    point(1.0, 0.0),
                                    point(1.0, 1.0),
                                ]),
                            ),
                            ("type".into(), Json::String("queue_lane".into())),
                        ])]),
                    ),
                    ("detectionEnabled".into(), Json::Bool(true)),
                    ("displayName".into(), Json::String("Test camera".into())),
                    ("excludedAreaNotes".into(), Json::Array(Vec::new())),
                    ("excludedAreas".into(), Json::Array(Vec::new())),
                    (
                        "frameSize".into(),
                        Json::Object(vec![
                            ("height".into(), Json::Number(100.0)),
                            ("width".into(), Json::Number(100.0)),
                        ]),
                    ),
                    (
                        "imageUrl".into(),
                        Json::String("https://images.wsdot.wa.gov/test.jpg".into()),
                    ),
                    ("requiresDaylightReview".into(), Json::Bool(false)),
                    ("reviewed".into(), Json::Bool(true)),
                    ("terminal".into(), Json::String("Test terminal".into())),
                    ("terminalId".into(), Json::String("terminal-one".into())),
                    ("title".into(), Json::String("Test camera".into())),
                ]),
            )]),
        ),
        (
            "coordinateSpace".into(),
            Json::String("normalized-image".into()),
        ),
        ("origin".into(), Json::String("top-left".into())),
        (
            "pointFormat".into(),
            Json::Array(vec![Json::String("x".into()), Json::String("y".into())]),
        ),
        (
            "reviewedCameraIds".into(),
            Json::Array(vec![Json::String("camera-one".into())]),
        ),
        ("schemaVersion".into(), Json::Number(2.0)),
        (
            "status".into(),
            Json::String("manual-partial-review".into()),
        ),
        (
            "source".into(),
            Json::Object(vec![("review".into(), Json::String("preserve".into()))]),
        ),
    ])
}

/// construct one normalized annotation point
fn point(x: f64, y: f64) -> Json {
    Json::Array(vec![Json::Number(x), Json::Number(y)])
}

/// construct one benchmark labels payload in actual request property order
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

/// mutate the first normalized coordinate to one source-invalid value
fn invalid_annotations() -> Json {
    let mut body = valid_annotations();
    let Json::Object(root) = &mut body else {
        unreachable!();
    };
    let Json::Object(cameras) = &mut root.iter_mut().find(|(key, _)| key == "cameras").unwrap().1
    else {
        unreachable!();
    };
    let Json::Object(camera) = &mut cameras[0].1 else {
        unreachable!();
    };
    let Json::Array(areas) = &mut camera
        .iter_mut()
        .find(|(key, _)| key == "allowedAreas")
        .unwrap()
        .1
    else {
        unreachable!();
    };
    let Json::Object(area) = &mut areas[0] else {
        unreachable!();
    };
    let Json::Array(points) = &mut area.iter_mut().find(|(key, _)| key == "polygon").unwrap().1
    else {
        unreachable!();
    };
    points[0] = point(2.0, 0.0);
    body
}

/// replace the single area state with one invalid source literal
fn invalid_labels() -> Json {
    let mut body = valid_labels();
    let Json::Object(root) = &mut body else {
        unreachable!();
    };
    let Json::Object(frames) = &mut root[0].1 else {
        unreachable!();
    };
    let Json::Object(label) = &mut frames[0].1 else {
        unreachable!();
    };
    let Json::Object(states) = &mut label[0].1 else {
        unreachable!();
    };
    states[0].1 = Json::String("busy".into());
    body
}

/// retain one stable ferry-status fixture
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// return one stable trusted partition and digest for limiter accounting
fn rate() -> CameraDiagnosticRateInput {
    CameraDiagnosticRateInput {
        now_ms: 1_000,
        partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
        partition_digest: [0; 6],
    }
}

/// bind one development owner request to its process-local limiter instances
fn admission<'context>(
    authorizer: &'context OwnerAuthorizer,
    user: &'context AuthorizedUser<'static>,
    limits: &'context CameraDiagnosticRateLimits,
) -> CameraDiagnosticMutationAdmission<'context, 'static> {
    CameraDiagnosticMutationAdmission {
        environment: DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        authorizer,
        user,
        limits,
        rate: rate(),
    }
}

/// execute one annotation fixture through authorization, application, and wire encoding
fn annotation_case(body: Json) -> (CameraDiagnosticDocumentMutationWireResponse, Effects) {
    let effects = Effects::new(true);
    let limits = CameraDiagnosticRateLimits::default();
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let response = settle(save_camera_annotations_route(
        admission(&authorizer, &user, &limits),
        body,
        &effects,
        || panic!("raw debugger result sampled WSF status"),
    ))
    .unwrap();
    (response, effects)
}

/// execute one label fixture through authorization, application, and wire encoding
fn label_case(body: Json) -> (CameraDiagnosticDocumentMutationWireResponse, Effects) {
    let effects = Effects::new(true);
    let limits = CameraDiagnosticRateLimits::default();
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let response = settle(save_camera_benchmark_labels_route(
        admission(&authorizer, &user, &limits),
        body,
        &effects,
        || panic!("raw debugger result sampled WSF status"),
    ))
    .unwrap();
    (response, effects)
}

/// print one exact wire and captured atomic-write payload row
fn row(
    name: &str,
    response: &CameraDiagnosticDocumentMutationWireResponse,
    saved: Option<Vec<u8>>,
) {
    let mut body = String::new();
    // encode every transmitted byte without relying on terminal encoding
    for byte in response.representation() {
        write!(&mut body, "{byte:02x}").unwrap();
    }
    let mut saved_hex = String::from("-");
    // include only the held payload that would reach the atomic writer
    if let Some(saved) = saved {
        saved_hex.clear();
        for byte in saved {
            write!(&mut saved_hex, "{byte:02x}").unwrap();
        }
    }
    println!(
        "{name}\t{}\t-\t-\t{}\t{}\t{}\t{}\t{}\t{body}\t{saved_hex}",
        response.metadata.status,
        response.metadata.cache_control,
        response.metadata.cdn_cache_control,
        response.metadata.surrogate_control,
        response.metadata.content_type,
        response.metadata.x_robots_tag.unwrap_or("-"),
    );
}

// compare both success decorations and both validation failures with actual source handlers
#[test]
fn emits_camera_diagnostic_document_mutation_wire() {
    println!("camera diagnostic document mutation wire begin");
    let (response, effects) = annotation_case(valid_annotations());
    row("annotations-valid", &response, effects.saved_bytes());
    let (response, effects) = annotation_case(invalid_annotations());
    row("annotations-invalid", &response, effects.saved_bytes());
    let (response, effects) = label_case(valid_labels());
    row("labels-valid", &response, effects.saved_bytes());
    let (response, effects) = label_case(invalid_labels());
    row("labels-invalid", &response, effects.saved_bytes());
    println!("camera diagnostic document mutation wire end");
}

// preserve owner-first effect order and source decoration ordering
#[test]
fn annotation_owner_and_decoration_order() {
    let (_response, effects) = annotation_case(valid_annotations());
    assert_eq!(*effects.trace.lock().unwrap(), ["owner", "write"]);
    let saved = effects.saved_bytes().unwrap();
    let saved = String::from_utf8(saved).unwrap();
    assert!(saved.contains(
        "    \"review\": \"preserve\",\n    \"savedBy\": \"ferry-fyi-camera-detection-debugger\"\n"
    ));
}

// validation failure must perform no document read, clock, or write effect
#[test]
fn annotation_validation_stops_before_effects() {
    let (response, effects) = annotation_case(invalid_annotations());
    assert_eq!(response.metadata.status, 400);
    assert_eq!(*effects.trace.lock().unwrap(), ["owner"]);
    assert!(effects.writes.lock().unwrap().is_empty());
}

// benchmark validation reads current inputs before stamping and atomic replacement
#[test]
fn benchmark_validation_precedes_clock_and_write() {
    let (_response, effects) = label_case(valid_labels());
    assert_eq!(
        *effects.trace.lock().unwrap(),
        ["owner", "inputs", "clock", "write"]
    );
    let saved = String::from_utf8(effects.saved_bytes().unwrap()).unwrap();
    assert!(
        saved.ends_with(
            "  \"schemaVersion\": 1,\n  \"updatedAt\": \"2026-11-26T04:00:00.000Z\"\n}\n"
        )
    );
}

// a non-owner response samples final status and never reaches document effects
#[test]
fn owner_rejection_stops_all_document_effects() {
    let effects = Effects::new(false);
    let limits = CameraDiagnosticRateLimits::default();
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status_calls = 0;
    let response = settle(save_camera_annotations_route(
        admission(&authorizer, &user, &limits),
        valid_annotations(),
        &effects,
        || {
            status_calls += 1;
            status()
        },
    ))
    .unwrap();
    assert_eq!(response.metadata.status, 403);
    assert_eq!(response.representation(), br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"Administrator access required"}}"#);
    assert_eq!(status_calls, 1);
    assert_eq!(*effects.trace.lock().unwrap(), ["owner"]);
}

// shared limiter refusal retains both installed router header observations and skips the handler
#[test]
fn owner_debugger_rate_limit_precedes_validation_and_write() {
    let limits = CameraDiagnosticRateLimits::default();
    // consume the exact sixty-request debugger budget with admitted normal mutations
    for _ in 0..60 {
        let effects = Effects::new(true);
        let authorizer = OwnerAuthorizer::new();
        let user = verified_user();
        let response = settle(save_camera_annotations_route(
            admission(&authorizer, &user, &limits),
            valid_annotations(),
            &effects,
            || panic!("raw debugger result sampled WSF status"),
        ))
        .unwrap();
        assert_eq!(response.metadata.status, 200);
    }
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let response = settle(save_camera_annotations_route(
        admission(&authorizer, &user, &limits),
        invalid_annotations(),
        &effects,
        || panic!("raw limiter result sampled WSF status"),
    ))
    .unwrap();
    assert_eq!(response.metadata.status, 429);
    assert_eq!(
        response.representation(),
        b"{\"error\":\"Rate limit exceeded\"}\n"
    );
    assert_eq!(response.metadata.rate_headers.len(), 2);
    assert_eq!(response.metadata.rate_headers[0].retry_after, None);
    assert_eq!(response.metadata.rate_headers[1].retry_after, Some(60));
    assert_eq!(*effects.trace.lock().unwrap(), ["owner"]);
    assert!(effects.writes.lock().unwrap().is_empty());
}
