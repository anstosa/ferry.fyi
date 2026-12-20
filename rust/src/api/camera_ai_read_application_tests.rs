use std::{
    future::{Future, ready},
    net::Ipv4Addr,
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    contract::{
        WsfStatus,
        generated_camera_diagnostics::{
            OpenaiDiagnosticArtifact, OpenaiDiagnosticRun, OpenaiDiagnosticRunSummaryStatus,
            OpenaiDiagnosticStatus,
        },
    },
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::OwnerIdentity,
        camera_diagnostic_rate::CameraDiagnosticRateLimits,
        rate_limit::IpPartition,
    },
};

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
            method: "GET",
            query_access_token: None,
            request_url: "https://fixture.invalid/api/admin/camera-detection/ai",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("fixture did not produce a verified user");
    };
    user
}

#[derive(Clone, Copy, Debug)]
enum Failure {
    Expected,
    Unexpected,
    Identity,
}

struct Effects {
    owner: bool,
    service_failure: Option<Failure>,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// construct one inert read fixture
    fn new(owner: bool) -> Self {
        Self {
            owner,
            service_failure: None,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = Failure;

    /// freeze the owner cache clock
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return the selected owner identity
    fn user_info<'effect>(
        &'effect self,
        _access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("owner".into());
        ready(Ok(OwnerIdentity {
            email: Some(
                // select the exact owner address or a normal mismatch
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
        ready(Err(Failure::Identity))
    }
}

impl CameraAiReadEffects for Effects {
    /// expose only the fixture's expected diagnostic failure
    fn expected_failure(error: &Self::Error) -> Option<CameraAiExpectedFailure<'_>> {
        matches!(error, Failure::Expected).then_some(CameraAiExpectedFailure {
            status: 404,
            message: "Diagnostic run was not found",
        })
    }

    /// return one empty status projection or selected failure
    fn status<'effect>(
        &'effect self,
        cursor: Option<&'effect str>,
        limit: Option<u8>,
    ) -> impl Future<Output = Result<OpenaiDiagnosticStatus, Self::Error>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("status:{cursor:?}:{limit:?}"));
        ready(match self.service_failure {
            Some(error) => Err(error),
            None => Ok(empty_status()),
        })
    }

    /// return one empty committed run or selected failure
    fn get_run<'effect>(
        &'effect self,
        run_id: &'effect str,
    ) -> impl Future<Output = Result<OpenaiDiagnosticRun, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push(format!("run:{run_id}"));
        ready(match self.service_failure {
            Some(error) => Err(error),
            None => Ok(empty_run()),
        })
    }

    /// return manifest-selected inert bytes or selected failure
    fn read_artifact<'effect>(
        &'effect self,
        run_id: &'effect str,
        artifact_id: &'effect str,
    ) -> impl Future<Output = Result<CameraAiArtifactReply, Self::Error>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("artifact:{run_id}:{artifact_id}"));
        ready(match self.service_failure {
            Some(error) => Err(error),
            None => Ok(CameraAiArtifactReply {
                bytes: b"inert evidence".to_vec(),
                artifact: OpenaiDiagnosticArtifact {
                    artifact_id: artifact_id.into(),
                    kind: crate::contract::generated_camera_diagnostics::OpenaiDiagnosticArtifactKind::Response,
                    content_type: "text/html".into(),
                    size: 14.0,
                    sha256: "fixture".into(),
                },
            }),
        })
    }
}

/// construct the smallest valid service status
fn empty_status() -> OpenaiDiagnosticStatus {
    OpenaiDiagnosticStatus {
        configured: true,
        automatic_enabled: false,
        model: None,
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
    }
}

/// construct the smallest valid committed run
fn empty_run() -> OpenaiDiagnosticRun {
    OpenaiDiagnosticRun {
        run_id: "run-fixture".into(),
        generation: "generation-fixture".into(),
        started_at: 1.0,
        completed_at: None,
        status: OpenaiDiagnosticRunSummaryStatus::Running,
        image_count: 0.0,
        attempt_count: 0.0,
        error: None,
        images: vec![],
        attempts: vec![],
        state_json: None,
    }
}

/// retain one stable ferry-status fixture
const fn wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

#[test]
fn validates_exact_status_pagination() {
    let unicode_cursor = "é".repeat(200);
    let query = [
        CameraAiQueryEntry {
            key: "cursor",
            value: CameraAiQueryValue::Scalar("cursor-fixture"),
        },
        CameraAiQueryEntry {
            key: "limit",
            value: CameraAiQueryValue::Scalar("0005"),
        },
    ];
    assert_eq!(
        parse_history_page(&query),
        Some(CameraAiHistoryPage {
            cursor: Some("cursor-fixture"),
            limit: Some(5),
        })
    );
    assert!(
        parse_history_page(&[CameraAiQueryEntry {
            key: "cursor",
            value: CameraAiQueryValue::Scalar(&unicode_cursor),
        }])
        .is_some()
    );
    // check representative unknown, out-of-range, and nonscalar inputs
    for invalid in [
        CameraAiQueryEntry {
            key: "other",
            value: CameraAiQueryValue::Scalar("1"),
        },
        CameraAiQueryEntry {
            key: "limit",
            value: CameraAiQueryValue::Scalar("51"),
        },
        CameraAiQueryEntry {
            key: "cursor",
            value: CameraAiQueryValue::NonScalar,
        },
    ] {
        assert!(parse_history_page(&[invalid]).is_none());
    }
}

#[test]
fn owner_precedes_pagination_and_service_effects() {
    let effects = Effects::new(false);
    let response = settle(handle_owner_camera_ai_read(
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        &OwnerAuthorizer::new(),
        &verified_user(),
        CameraAiReadRequest::Status {
            query: &[CameraAiQueryEntry {
                key: "unknown",
                value: CameraAiQueryValue::Scalar("value"),
            }],
        },
        wsf_status,
        &effects,
        CameraDiagnosticReadRate {
            limits: &CameraDiagnosticRateLimits::default(),
            partition: IpPartition::V4(Ipv4Addr::LOCALHOST),
            now_ms: 10_000,
            partition_digest: [1, 2, 3, 4, 5, 6],
        },
    ));
    assert_eq!(response.metadata.status, 403);
    assert!(matches!(response.body, CameraAiReadBody::OwnerError { .. }));
    assert_eq!(*effects.trace.lock().unwrap(), ["owner"]);
}

// do not open review storage after owner refusal or exhausted AI quota
#[test]
fn trial_review_requires_owner_and_shared_rate_admission() {
    let environment = DevelopmentCameraDiagnostics::admit(Some("development")).unwrap();
    let limits = CameraDiagnosticRateLimits::default();
    let authorizer = OwnerAuthorizer::new();
    let partition = IpPartition::V4(Ipv4Addr::LOCALHOST);
    // leave each request with its own admission parameters
    let rate = || CameraDiagnosticReadRate {
        limits: &limits,
        partition,
        now_ms: 10_000,
        partition_digest: [1, 2, 3, 4, 5, 6],
    };
    let response = settle(handle_owner_camera_trial_review(
        environment,
        &authorizer,
        &verified_user(),
        wsf_status,
        &Effects::new(false),
        rate(),
        || -> std::future::Ready<_> { panic!("unverified owner cannot reach storage") },
    ));
    assert_eq!(response.metadata.status, 403);
    // use the shared camera AI quota before attempting one review
    for _ in 0..120 {
        assert!(
            limits
                .admit(
                    CameraDiagnosticRatePath::OwnerAi,
                    partition,
                    10_000,
                    [1, 2, 3, 4, 5, 6]
                )
                .admitted
        );
    }
    let response = settle(handle_owner_camera_trial_review(
        environment,
        &OwnerAuthorizer::new(),
        &verified_user(),
        wsf_status,
        &Effects::new(true),
        rate(),
        || -> std::future::Ready<_> { panic!("rate-limited owner cannot reach storage") },
    ));
    assert_eq!(response.metadata.status, 429);
    assert_eq!(response.metadata.cache_control, "no-store");
}

#[test]
fn valid_status_forwards_bounded_query_after_owner() {
    let effects = Effects::new(true);
    let response = settle(handle_owner_camera_ai_read(
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        &OwnerAuthorizer::new(),
        &verified_user(),
        CameraAiReadRequest::Status {
            query: &[
                CameraAiQueryEntry {
                    key: "cursor",
                    value: CameraAiQueryValue::Scalar("cursor-fixture"),
                },
                CameraAiQueryEntry {
                    key: "limit",
                    value: CameraAiQueryValue::Scalar("5"),
                },
            ],
        },
        || panic!("success cannot sample ferry status"),
        &effects,
        CameraDiagnosticReadRate {
            limits: &CameraDiagnosticRateLimits::default(),
            partition: IpPartition::V4(Ipv4Addr::LOCALHOST),
            now_ms: 10_000,
            partition_digest: [1, 2, 3, 4, 5, 6],
        },
    ));
    assert_eq!(response.metadata.status, 200);
    assert!(matches!(response.body, CameraAiReadBody::Status(_)));
    assert_eq!(
        *effects.trace.lock().unwrap(),
        ["owner", "status:Some(\"cursor-fixture\"):Some(5)"]
    );
}

#[test]
fn artifact_is_forced_to_inert_text_headers() {
    let effects = Effects::new(true);
    let response = settle(handle_owner_camera_ai_read(
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        &OwnerAuthorizer::new(),
        &verified_user(),
        CameraAiReadRequest::Artifact {
            run_id: "run-fixture",
            artifact_id: "artifact-fixture",
        },
        || panic!("success cannot sample ferry status"),
        &effects,
        CameraDiagnosticReadRate {
            limits: &CameraDiagnosticRateLimits::default(),
            partition: IpPartition::V4(Ipv4Addr::LOCALHOST),
            now_ms: 10_000,
            partition_digest: [1, 2, 3, 4, 5, 6],
        },
    ));
    assert_eq!(response.metadata.content_type, "text/plain; charset=utf-8");
    assert_eq!(
        response.metadata.content_disposition,
        Some("attachment; filename=\"camera-evidence.txt\"")
    );
    assert_eq!(response.metadata.x_content_type_options, Some("nosniff"));
    assert_eq!(response.metadata.content_length, Some(14));
}

#[test]
fn owner_ai_limit_precedes_validation_and_service_access() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let limits = CameraDiagnosticRateLimits::default();
    let mut response = None;
    // consume the exact 120-request owner AI budget plus its first refusal
    for _ in 0..=120 {
        response = Some(settle(handle_owner_camera_ai_read(
            DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
            &authorizer,
            &user,
            CameraAiReadRequest::Status { query: &[] },
            || panic!("raw limiter response cannot sample ferry status"),
            &effects,
            CameraDiagnosticReadRate {
                limits: &limits,
                partition: IpPartition::V4(Ipv4Addr::LOCALHOST),
                now_ms: 10_000,
                partition_digest: [1, 2, 3, 4, 5, 6],
            },
        )));
    }
    let response = response.unwrap();
    assert_eq!(response.metadata.status, 429);
    assert_eq!(
        response.body,
        CameraAiReadBody::Error("Rate limit exceeded".into())
    );
    assert_eq!(response.metadata.rate_headers.len(), 1);
    assert!(response.metadata.rate_headers[0].retry_after.is_some());
    let trace = effects.trace.lock().unwrap();
    assert_eq!(
        trace
            .iter()
            .filter(|entry| entry.starts_with("status:"))
            .count(),
        120
    );
}

#[test]
fn service_errors_preserve_only_reviewed_failure_details() {
    // preserve expected store text while replacing unknown causes
    for (failure, status, error) in [
        (Failure::Expected, 404, "Diagnostic run was not found"),
        (
            Failure::Unexpected,
            503,
            "Camera diagnostic operation failed",
        ),
    ] {
        let effects = Effects {
            owner: true,
            service_failure: Some(failure),
            trace: Mutex::new(Vec::new()),
        };
        let response = settle(handle_owner_camera_ai_read(
            DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
            &OwnerAuthorizer::new(),
            &verified_user(),
            CameraAiReadRequest::Run {
                run_id: "run-fixture",
            },
            || panic!("route-local error cannot sample ferry status"),
            &effects,
            CameraDiagnosticReadRate {
                limits: &CameraDiagnosticRateLimits::default(),
                partition: IpPartition::V4(Ipv4Addr::LOCALHOST),
                now_ms: 10_000,
                partition_digest: [1, 2, 3, 4, 5, 6],
            },
        ));
        assert_eq!(response.metadata.status, status);
        assert_eq!(response.body, CameraAiReadBody::Error(error.into()));
    }
}

// Invalid ordinary history input retains the first router's already-accounted quota.
#[test]
fn invalid_pagination_retains_rate_headers_without_service_read() {
    let effects = Effects::new(true);
    let response = settle(handle_owner_camera_ai_read(
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        &OwnerAuthorizer::new(),
        &verified_user(),
        CameraAiReadRequest::Status {
            query: &[CameraAiQueryEntry {
                key: "limit",
                value: CameraAiQueryValue::Scalar("51"),
            }],
        },
        || panic!("raw validation error never samples ferry status"),
        &effects,
        CameraDiagnosticReadRate {
            limits: &CameraDiagnosticRateLimits::default(),
            partition: IpPartition::V4(Ipv4Addr::LOCALHOST),
            now_ms: 10_000,
            partition_digest: [1, 2, 3, 4, 5, 6],
        },
    ));
    assert_eq!(response.metadata.status, 400);
    assert_eq!(response.metadata.rate_headers.len(), 1);
    assert_eq!(*effects.trace.lock().unwrap(), ["owner"]);
}
