use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use crate::http::{
    application_auth::{AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize},
    application_owner::{OwnerIdentity, OwnerIdentityEffects},
};

use super::*;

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

    /// return one ordinary validated subject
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

    /// keep the inert token non-revoked
    fn revoked(
        &mut self,
        _subject: &str,
        _issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// obtain one verified-user proof through the real auth boundary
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
            request_url: "https://fixture.invalid/api/admin/camera-detection/ai/runs",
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
    /// construct one inert read fixture
    fn new(owner: bool) -> Self {
        Self {
            owner,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// freeze the owner cache clock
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

impl AdminConfirmationComparison for Effects {
    /// Compare only inert fixture phrases while observing middleware ordering.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirm");
        provided == expected
    }
}

impl CameraAiMutationEffects for Effects {
    /// Return a prepared preview for one inert saved camera, not a network resource.
    fn crop_preview<'effect>(
        &'effect self,
        camera_id: &'effect str,
    ) -> impl Future<Output = Result<CameraAiCropPreview, CameraAiMutationFailure>> + Send + 'effect
    {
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
                ("imageBase64".into(), text("AQ==")),
                ("width".into(), AdminConfirmationJsonValue::Number(10.0)),
                ("fingerprint".into(), text("fixture-fingerprint")),
                ("cameraId".into(), text(camera_id)),
            ],
        }))
    }

    /// Return one acknowledged inert run.
    fn start_run(&self) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send {
        self.trace.lock().unwrap().push("start");
        ready(Ok("run-fixture".into()))
    }

    /// return one acknowledged camera-scoped inert run.
    fn start_camera_run<'effect>(
        &'effect self,
        camera_id: &'effect str,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send + 'effect {
        self.trace.lock().unwrap().push("start-camera");
        ready(Ok(format!("run-{camera_id}")))
    }

    /// Return one inert generation after the confirmation boundary.
    fn reset(&self) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send {
        self.trace.lock().unwrap().push("reset");
        ready(Ok("generation-fixture".into()))
    }
}

/// Construct one already decoded JSON string.
fn text(value: &str) -> AdminConfirmationJsonValue {
    AdminConfirmationJsonValue::String(value.into())
}

/// Build a normal reset confirmation payload.
fn confirmation() -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![
        ("action".into(), text("reset-camera-ai-history")),
        ("target".into(), text("camera-ai-history:local")),
        (
            "confirmation".into(),
            text("CONFIRM reset-camera-ai-history camera-ai-history:local"),
        ),
    ])
}

// the start decoder accepts only compatibility empty bodies or one bounded numeric selector.
#[test]
fn start_body_decoder_rejects_caller_owned_fields_and_malformed_ids() {
    assert!(matches!(
        decode_camera_ai_start_body(AdminTypedConfirmationBody::Object(Vec::new())),
        CameraAiMutationRequest::StartRun
    ));
    let selected = decode_camera_ai_start_body(AdminTypedConfirmationBody::Object(vec![(
        "cameraId".into(),
        text("9048"),
    )]));
    assert!(matches!(
        selected,
        CameraAiMutationRequest::StartCamera(camera_id) if camera_id == "9048"
    ));
    let extra = decode_camera_ai_start_body(AdminTypedConfirmationBody::Object(vec![
        ("cameraId".into(), text("9048")),
        ("imageUrl".into(), text("https://example.invalid/frame.jpg")),
    ]));
    assert!(matches!(extra, CameraAiMutationRequest::InvalidStartRun));
    let malformed = decode_camera_ai_start_body(AdminTypedConfirmationBody::Object(vec![(
        "cameraId".into(),
        text("camera-9048"),
    )]));
    assert!(matches!(
        malformed,
        CameraAiMutationRequest::InvalidStartRun
    ));
}

/// Execute the route with normal in-memory request and service effects.
fn run(
    request: CameraAiMutationRequest,
    effects: &Effects,
    limits: &CameraDiagnosticRateLimits,
) -> CameraAiMutationResponse {
    settle(mutate_camera_ai_route(
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        &OwnerAuthorizer::new(),
        &verified_user(),
        request,
        CameraAiMutationAdmission {
            limits,
            partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
            now_ms: 1000,
            partition_digest: [0; 6],
        },
        || {
            effects.trace.lock().unwrap().push("status");
            WsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: Some(false),
            }
        },
        effects,
    ))
    .unwrap()
}

// Preserve raw preview bytes and the runtime prepared projection.
#[test]
fn saved_crop_preview_is_raw_and_ordered() {
    let effects = Effects::new(true);
    let response = run(
        CameraAiMutationRequest::CropPreview(AdminTypedConfirmationBody::Object(vec![(
            "cameraId".into(),
            text("camera-fixture"),
        )])),
        &effects,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.status, 200);
    assert_eq!(response.rate_headers.len(), 1);
    assert!(response.buffered_plan(Freshness::default()).is_none());
    assert_eq!(
        response.representation(),
        b"{\"cameraId\":\"camera-fixture\",\"annotationDigest\":\"fixture-digest\",\"savedConfigJson\":\"{\\\"reviewed\\\":true}\",\"source\":{\"imageBase64\":\"AA==\",\"contentType\":\"image/png\"},\"prepared\":{\"imageBase64\":\"AQ==\",\"width\":10,\"fingerprint\":\"fixture-fingerprint\",\"cameraId\":\"camera-fixture\"}}\n",
    );
    assert_eq!(*effects.trace.lock().unwrap(), ["owner", "crop"]);
}

// Preserve successful durable run acknowledgment before emitting 202.
#[test]
fn start_returns_only_acknowledged_run_id() {
    let effects = Effects::new(true);
    let response = run(
        CameraAiMutationRequest::StartRun,
        &effects,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.status, 202);
    assert_eq!(response.representation(), b"{\"runId\":\"run-fixture\"}\n");
    assert_eq!(*effects.trace.lock().unwrap(), ["owner", "start"]);
}

// a selected camera reaches only the dedicated scoped effect after owner admission.
#[test]
fn selected_start_returns_only_its_acknowledged_run_id() {
    let effects = Effects::new(true);
    let response = run(
        CameraAiMutationRequest::StartCamera("9048".into()),
        &effects,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.status, 202);
    assert_eq!(response.representation(), b"{\"runId\":\"run-9048\"}\n");
    assert_eq!(*effects.trace.lock().unwrap(), ["owner", "start-camera"]);
}

// a malformed selector is refused after auth and rate admission without service effects.
#[test]
fn invalid_selected_start_never_invokes_service() {
    let effects = Effects::new(true);
    let response = run(
        CameraAiMutationRequest::InvalidStartRun,
        &effects,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.status, 422);
    assert_eq!(
        response.representation(),
        b"{\"error\":\"Expected an optional saved numeric camera ID only\"}\n"
    );
    assert_eq!(*effects.trace.lock().unwrap(), ["owner"]);
}

// The existing confirmation middleware remains before the reset service.
#[test]
fn confirmed_reset_emits_generation_without_ferry_status() {
    let effects = Effects::new(true);
    let response = run(
        CameraAiMutationRequest::Reset(confirmation()),
        &effects,
        &CameraDiagnosticRateLimits::default(),
    );
    assert_eq!(response.status, 200);
    assert_eq!(
        response.representation(),
        b"{\"generation\":\"generation-fixture\"}\n"
    );
    assert_eq!(
        *effects.trace.lock().unwrap(),
        ["owner", "confirm", "reset"]
    );
}

// Body validation and owner errors remain distinct from controller success.
#[test]
fn invalid_crop_and_owner_denial_never_invoke_service() {
    let effects = Effects::new(true);
    let limits = CameraDiagnosticRateLimits::default();
    let response = run(
        CameraAiMutationRequest::CropPreview(AdminTypedConfirmationBody::Other),
        &effects,
        &limits,
    );
    assert_eq!(response.status, 400);
    assert_eq!(
        response.representation(),
        b"{\"error\":\"Expected a saved camera ID only\"}\n"
    );
    assert_eq!(*effects.trace.lock().unwrap(), ["owner"]);

    let denied = Effects::new(false);
    let response = run(CameraAiMutationRequest::StartRun, &denied, &limits);
    assert_eq!(response.status, 403);
    assert!(response.rate_headers.is_empty());
    assert!(response.buffered_plan(Freshness::default()).is_some());
    assert_eq!(*denied.trace.lock().unwrap(), ["owner", "status"]);
}

// The mounted limiter runs before both typed confirmation and reset work.
#[test]
fn reset_respects_the_installed_owner_ai_budget() {
    let effects = Effects::new(true);
    let limits = CameraDiagnosticRateLimits::default();
    // account for the ordinary request budget without introducing any provider work
    for _ in 0..120 {
        assert!(
            limits
                .admit(
                    CameraDiagnosticRatePath::OwnerAi,
                    IpPartition::from_trusted_text("192.0.2.10").unwrap(),
                    1000,
                    [0; 6]
                )
                .admitted
        );
    }
    let response = run(
        CameraAiMutationRequest::Reset(confirmation()),
        &effects,
        &limits,
    );
    assert_eq!(response.status, 429);
    assert_eq!(
        response.representation(),
        b"{\"error\":\"Rate limit exceeded\"}\n"
    );
    assert_eq!(response.rate_headers[0].retry_after, Some(60));
    assert_eq!(*effects.trace.lock().unwrap(), ["owner"]);
}

// An ordinary missing typed confirmation produces the wrapped middleware error.
#[test]
fn reset_without_confirmation_remains_buffered() {
    let effects = Effects::new(true);
    let limits = CameraDiagnosticRateLimits::default();
    let response = run(
        CameraAiMutationRequest::Reset(AdminTypedConfirmationBody::Other),
        &effects,
        &limits,
    );
    assert_eq!(response.status, 400);
    assert_eq!(response.rate_headers.len(), 1);
    assert!(response.buffered_plan(Freshness::default()).is_some());
    assert_eq!(*effects.trace.lock().unwrap(), ["owner", "status"]);
}

// Emit exact raw normal controller observations for the socketless TypeScript differential.
#[test]
fn emits_camera_ai_mutation_wire() {
    let cases = [
        (
            "crop",
            CameraAiMutationRequest::CropPreview(AdminTypedConfirmationBody::Object(vec![(
                "cameraId".into(),
                text("camera-fixture"),
            )])),
        ),
        (
            "invalid-crop",
            CameraAiMutationRequest::CropPreview(AdminTypedConfirmationBody::Other),
        ),
        ("start", CameraAiMutationRequest::StartRun),
        (
            "selected-start",
            CameraAiMutationRequest::StartCamera("9048".into()),
        ),
        ("invalid-start", CameraAiMutationRequest::InvalidStartRun),
        ("reset", CameraAiMutationRequest::Reset(confirmation())),
        (
            "invalid-reset",
            CameraAiMutationRequest::Reset(AdminTypedConfirmationBody::Other),
        ),
    ];
    println!("camera ai mutation wire begin");
    // compare only inert requests and service results
    for (name, request) in cases {
        let response = run(
            request,
            &Effects::new(true),
            &CameraDiagnosticRateLimits::default(),
        );
        let mut hex = String::new();
        // retain every byte, including terminal newline or its absence
        for byte in response.representation() {
            use std::fmt::Write as _;
            write!(hex, "{byte:02x}").unwrap();
        }
        let plan = response.buffered_plan(Freshness::default());
        let length = plan.as_ref().map_or_else(
            || "-".into(),
            |plan| match plan.content_length {
                crate::http::buffered_response::ContentLengthPlan::Set(length) => {
                    length.to_string()
                }
                _ => "-".into(),
            },
        );
        let etag = plan
            .as_ref()
            .and_then(|plan| plan.etag.as_deref())
            .unwrap_or("-");
        println!(
            "{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            response.status,
            CameraAiMutationResponse::CONTENT_TYPE,
            CameraAiMutationResponse::CACHE_CONTROL,
            response.x_robots_tag.unwrap_or("-"),
            length,
            etag,
            hex
        );
    }
    println!("camera ai mutation wire end");
}
