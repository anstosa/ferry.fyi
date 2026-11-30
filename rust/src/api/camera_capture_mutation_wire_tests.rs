use std::{
    fmt::Write as _,
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        camera_capture_mutation::{
            CameraCaptureAdmission, CameraCaptureFailure, CameraCaptureMutation,
            CameraCaptureMutationEffects, CameraCaptureRateInput, CameraCaptureRunRequest,
        },
        camera_capture_validation::CameraCaptureValidationEffects,
        camera_diagnostic_document_mutation::CameraDiagnosticJsonValue as Json,
        camera_diagnostic_reads::DevelopmentCameraDiagnostics,
    },
    contract::{CameraDetectionAreasConfig, WsfStatus, camera_detection_areas_config},
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt, authorize,
        },
        application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects},
        buffered_response::ContentLengthPlan,
        camera_diagnostic_rate::CameraDiagnosticRateLimits,
        freshness::Freshness,
        rate_limit::IpPartition,
    },
};

/// poll only intentionally ready fixture futures.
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

    /// return one ordinary validated owner subject.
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

    /// keep the inert fixture token non-revoked.
    fn revoked(
        &mut self,
        _subject: &str,
        _issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// obtain a verified user through the real application auth boundary.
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
            request_url: "https://fixture.invalid/api/admin/camera-detection/capture-runs",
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
}

impl Effects {
    /// construct one inert service fixture.
    fn new(owner: bool) -> Self {
        Self {
            owner,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// freeze the owner-cache clock.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return the selected owner identity.
    fn user_info<'effect>(
        &'effect self,
        _access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("owner");
        ready(Ok(OwnerIdentity {
            email: Some(
                // select the fixture owner identity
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

    /// keep the compatibility lookup unreachable.
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl CameraCaptureValidationEffects for Effects {
    type Error = CameraCaptureFailure;

    /// lend a normal typed fixture configuration without accessing physical storage.
    fn read_saved_config(
        &self,
    ) -> impl Future<Output = Result<CameraDetectionAreasConfig, Self::Error>> + Send {
        self.trace.lock().unwrap().push("config");
        ready(Ok(camera_detection_areas_config().clone()))
    }
}

impl CameraCaptureMutationEffects for Effects {
    /// return one service-owned summary or one classified fixture failure.
    fn start_capture(
        &self,
        request: CameraCaptureRunRequest,
    ) -> impl Future<Output = Result<CameraCaptureRunSummary, CameraCaptureFailure>> + Send {
        self.trace.lock().unwrap().push("start");
        assert_eq!(request.camera_ids, ["9166"]);
        assert_eq!(request.duration_seconds, 60.0);
        assert_eq!(request.image_limit, 10.0);
        assert_eq!(request.interval_seconds, 5.0);
        let result = match request.session_id.as_str() {
            "start-error" => Err(CameraCaptureFailure::Error("Capture already exists".into())),
            "start-nonerror" => Err(CameraCaptureFailure::NonError),
            _ => Ok(summary()),
        };
        ready(result)
    }

    /// simulate only the terminal result of the held stop service.
    fn stop_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<(), CameraCaptureFailure>> + Send + 'effect {
        self.trace.lock().unwrap().push("stop");
        ready(failure(session_id, "Capture run does not exist"))
    }

    /// return one inert imported-frame count or classified service failure.
    fn import_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<f64, CameraCaptureFailure>> + Send + 'effect {
        self.trace.lock().unwrap().push("import");
        ready(
            match failure(
                session_id,
                "Stop the capture run before adding frames to labeling",
            ) {
                Ok(()) => Ok(3.0),
                Err(error) => Err(error),
            },
        )
    }

    /// simulate only the terminal result of the held delete service.
    fn delete_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<(), CameraCaptureFailure>> + Send + 'effect {
        self.trace.lock().unwrap().push("delete");
        ready(failure(
            session_id,
            "Stop the capture run before deleting its files",
        ))
    }
}

/// select one normal, error, or non-error fixture result from the session identity.
fn failure(session_id: &str, message: &str) -> Result<(), CameraCaptureFailure> {
    match session_id {
        "error" => Err(CameraCaptureFailure::Error(message.into())),
        "nonerror" => Err(CameraCaptureFailure::NonError),
        _ => Ok(()),
    }
}

/// construct a normal decoded request for native validation.
fn request_body(session_id: &str, camera_ids: Vec<Json>) -> Json {
    Json::Object(vec![
        ("sessionId".into(), Json::String(session_id.into())),
        ("cameraIds".into(), Json::Array(camera_ids)),
        ("durationSeconds".into(), Json::Number(60.0)),
        ("imageLimit".into(), Json::Number(10.0)),
        ("intervalSeconds".into(), Json::Number(5.0)),
    ])
}

/// retain a valid source request with duplicate camera IDs and normalization.
fn valid_start_body() -> Json {
    request_body(
        " CAPTURE-FIXTURE ",
        vec![Json::String("9166".into()), Json::String("9166".into())],
    )
}

/// construct one exact capture summary in source projection order.
fn summary() -> CameraCaptureRunSummary {
    CameraCaptureRunSummary {
        camera_ids: vec!["9166".into()],
        created_at: Some("2026-11-26T04:00:00.000Z".into()),
        duplicate_frames: 1.0,
        failed_frames: 0.0,
        image_limit: 10.0,
        imported_frames: 0.0,
        interval_seconds: 5.0,
        log_tail: "ready\n".into(),
        rounds_completed: 1.0,
        session_id: "capture-fixture".into(),
        status: "starting".into(),
        stored_bytes: 512.0,
        stored_frames: 2.0,
    }
}

/// retain one stable ferry-status fixture for outer owner errors only.
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// return one stable trusted partition and digest for limiter accounting.
fn rate() -> CameraCaptureRateInput {
    CameraCaptureRateInput {
        now_ms: 1_000,
        partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
        partition_digest: [0; 6],
    }
}

/// execute one owner route through authorization, both limiters, service, and wire encoding.
fn execute<'request>(
    request: CameraCaptureMutation<'request>,
    effects: &Effects,
    limits: &CameraDiagnosticRateLimits,
) -> CameraCaptureMutationWireResponse {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    settle(mutate_camera_capture_route(
        CameraCaptureAdmission {
            environment: DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
            authorizer: &authorizer,
            user: &user,
            limits,
            rate: rate(),
        },
        request,
        effects,
        || panic!("raw capture result sampled WSF status"),
    ))
    .unwrap()
}

/// encode every response byte for exact TypeScript differential rows.
fn row(name: &str, response: &CameraCaptureMutationWireResponse) {
    let mut body = String::new();
    // retain every raw byte including the terminal newline
    for byte in response.representation() {
        write!(&mut body, "{byte:02x}").unwrap();
    }
    println!(
        "{name}\t{}\t-\t-\t{}\t{}\t{}\t{}\t{}\t{body}",
        response.metadata.status,
        response.metadata.cache_control,
        response.metadata.cdn_cache_control,
        response.metadata.surrogate_control,
        response.metadata.content_type,
        response.metadata.x_robots_tag.unwrap_or("-"),
    );
}

// compare every capture route's normal and caught-error response with the actual controller
#[test]
fn emits_camera_capture_mutation_wire() {
    println!("camera capture mutation wire begin");
    let cases = [
        (
            "start-success",
            CameraCaptureMutation::Start {
                body: valid_start_body(),
            },
        ),
        (
            "start-error",
            CameraCaptureMutation::Start {
                body: request_body("capture-fixture", Vec::new()),
            },
        ),
        (
            "start-ineligible",
            CameraCaptureMutation::Start {
                body: request_body(
                    "capture-fixture",
                    vec![Json::String("camera-fixture".into())],
                ),
            },
        ),
        (
            "stop-success",
            CameraCaptureMutation::Stop {
                session_id: "capture-fixture",
            },
        ),
        (
            "stop-error",
            CameraCaptureMutation::Stop {
                session_id: "error",
            },
        ),
        (
            "import-success",
            CameraCaptureMutation::Import {
                session_id: "capture-fixture",
            },
        ),
        (
            "import-error",
            CameraCaptureMutation::Import {
                session_id: "error",
            },
        ),
        (
            "delete-success",
            CameraCaptureMutation::Delete {
                session_id: "capture-fixture",
            },
        ),
        (
            "delete-error",
            CameraCaptureMutation::Delete {
                session_id: "error",
            },
        ),
    ];
    // use a fresh limiter so source wire cases do not depend on fixture case order
    for (name, request) in cases {
        row(
            name,
            &execute(
                request,
                &Effects::new(true),
                &CameraDiagnosticRateLimits::default(),
            ),
        );
    }
    println!("camera capture mutation wire end");
}

// validation must precede start and stop all later service effects on failure
#[test]
fn start_validation_precedes_recorder_ownership() {
    let effects = Effects::new(true);
    let response = execute(
        CameraCaptureMutation::Start {
            body: request_body("capture-fixture", Vec::new()),
        },
        &effects,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.metadata.status, 400);
    assert_eq!(*effects.trace.lock().unwrap(), ["owner"]);
}

// saved-camera eligibility rejects the complete request before recorder ownership
#[test]
fn ineligible_saved_camera_never_reaches_recorder() {
    let effects = Effects::new(true);
    let response = execute(
        CameraCaptureMutation::Start {
            body: request_body(
                "capture-fixture",
                vec![Json::String("camera-fixture".into())],
            ),
        },
        &effects,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.metadata.status, 400);
    assert_eq!(
        response.representation(),
        b"{\"error\":\"Camera is not enabled for detection: camera-fixture\"}\n"
    );
    assert_eq!(*effects.trace.lock().unwrap(), ["owner", "config"]);
}

// successful start must acknowledge the service summary after validation
#[test]
fn start_returns_only_service_acknowledgement() {
    let effects = Effects::new(true);
    let response = execute(
        CameraCaptureMutation::Start {
            body: valid_start_body(),
        },
        &effects,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.metadata.status, 202);
    assert_eq!(response.metadata.rate_headers.len(), 2);
    assert_eq!(*effects.trace.lock().unwrap(), ["owner", "config", "start"]);
}

// non-error throws retain each route's current fixed fallback string
#[test]
fn non_error_failures_use_route_specific_messages() {
    let effects = Effects::new(true);
    let response = execute(
        CameraCaptureMutation::Delete {
            session_id: "nonerror",
        },
        &effects,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.metadata.status, 400);
    assert_eq!(
        response.representation(),
        b"{\"error\":\"Capture delete failed\"}\n"
    );
}

// owner middleware must stop before both limiters and every capture service port
#[test]
fn owner_rejection_is_terminal_and_samples_status_once() {
    let effects = Effects::new(false);
    let mut status_calls = 0;
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let limits = CameraDiagnosticRateLimits::default();
    let response = settle(mutate_camera_capture_route(
        CameraCaptureAdmission {
            environment: DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
            authorizer: &authorizer,
            user: &user,
            limits: &limits,
            rate: rate(),
        },
        CameraCaptureMutation::Delete {
            session_id: "capture-fixture",
        },
        &effects,
        || {
            status_calls += 1;
            status()
        },
    ))
    .unwrap();
    assert_eq!(response.metadata.status, 403);
    assert!(response.metadata.rate_headers.is_empty());
    let plan = response.buffered_plan(Freshness::default()).unwrap();
    assert!(matches!(plan.content_length, ContentLengthPlan::Set(_)));
    assert!(plan.etag.is_some());
    assert_eq!(status_calls, 1);
    assert_eq!(*effects.trace.lock().unwrap(), ["owner"]);
}

// the owner AI limiter and debugger limiter both precede request validation
#[test]
fn dual_limiter_refusal_stops_before_capture_validation() {
    let limits = CameraDiagnosticRateLimits::default();
    // consume the exact debugger budget using direct normal admissions
    for _ in 0..60 {
        assert!(
            limits
                .admit(
                    crate::http::camera_diagnostic_rate::CameraDiagnosticRatePath::OwnerDebugger,
                    rate().partition,
                    rate().now_ms,
                    rate().partition_digest,
                )
                .admitted
        );
    }
    let effects = Effects::new(true);
    let response = execute(
        CameraCaptureMutation::Start {
            body: request_body("capture-fixture", Vec::new()),
        },
        &effects,
        &limits,
    );
    assert_eq!(response.metadata.status, 429);
    assert_eq!(response.metadata.rate_headers.len(), 2);
    assert_eq!(response.metadata.rate_headers[0].retry_after, None);
    assert_eq!(response.metadata.rate_headers[1].retry_after, Some(60));
    assert_eq!(
        response.representation(),
        b"{\"error\":\"Rate limit exceeded\"}\n"
    );
    assert_eq!(*effects.trace.lock().unwrap(), ["owner"]);
}
