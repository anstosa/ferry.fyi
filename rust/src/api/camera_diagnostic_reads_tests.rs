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
            method: "GET",
            query_access_token: None,
            request_url: "https://fixture.invalid/api/admin/camera-detection/camera-benchmark.json",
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

impl CameraDiagnosticReadEffects for Effects {
    type Error = ();

    /// return exact inert repository bytes
    fn read_document(
        &self,
        _document: CameraDiagnosticDocument,
    ) -> impl Future<Output = Result<Vec<u8>, Self::Error>> + Send {
        self.trace.lock().unwrap().push("document");
        ready(Ok(b"{ \"schemaVersion\": 2 }\n".to_vec()))
    }

    /// return one already-summarized inert capture run
    fn list_capture_runs(
        &self,
    ) -> impl Future<Output = Result<Vec<CameraCaptureRunSummary>, Self::Error>> + Send {
        self.trace.lock().unwrap().push("captures");
        ready(Ok(vec![capture_run()]))
    }

    /// return one manifest-selected inert frame
    fn read_benchmark_frame<'effect>(
        &'effect self,
        filename: &'effect str,
    ) -> impl Future<Output = Result<Option<CameraDiagnosticFrame>, Self::Error>> + Send + 'effect
    {
        assert_eq!(filename, "frame-1.jpg");
        self.trace.lock().unwrap().push("frame");
        ready(Ok(Some(CameraDiagnosticFrame {
            content_type: "image/jpeg".into(),
            bytes: vec![0xff, 0xd8, 0xff, 0xd9],
        })))
    }
}

/// construct one ordinary capture summary
fn capture_run() -> CameraCaptureRunSummary {
    CameraCaptureRunSummary {
        camera_ids: vec!["9166".into()],
        created_at: Some("2026-11-25T20:00:00.000Z".into()),
        duplicate_frames: 1.0,
        failed_frames: 0.0,
        image_limit: 10.0,
        imported_frames: 2.0,
        interval_seconds: 30.0,
        log_tail: "complete\n".into(),
        rounds_completed: 3.0,
        session_id: "fixture-run".into(),
        status: "completed".into(),
        stored_bytes: 4_096.0,
        stored_frames: 8.0,
    }
}

/// retain one stable ferry-status fixture
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

#[test]
fn admits_only_development_gets_on_the_public_surface() {
    let development = DevelopmentCameraDiagnostics::admit(Some("development"));
    assert!(PublicCameraDiagnosticRead::admit(development, "GET").is_some());
    assert!(PublicCameraDiagnosticRead::admit(development, "HEAD").is_none());
    assert!(
        PublicCameraDiagnosticRead::admit(
            DevelopmentCameraDiagnostics::admit(Some("production")),
            "GET"
        )
        .is_none()
    );
}

/// Construct a normal trusted request partition for existing router accounting.
fn read_rate(limits: &CameraDiagnosticRateLimits) -> CameraDiagnosticReadRate<'_> {
    CameraDiagnosticReadRate {
        limits,
        partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
        now_ms: 1000,
        partition_digest: [0; 6],
    }
}

#[test]
fn public_reads_only_the_selected_typed_port() {
    let effects = Effects::new(false);
    let permit = PublicCameraDiagnosticRead::admit(
        DevelopmentCameraDiagnostics::admit(Some("development")),
        "GET",
    )
    .unwrap();
    let response = settle(handle_public_camera_diagnostic_read(
        permit,
        CameraDiagnosticRead::CaptureRuns,
        read_rate(&CameraDiagnosticRateLimits::default()),
        &effects,
    ))
    .unwrap();
    assert!(matches!(
        response.body,
        CameraDiagnosticResponseBody::CaptureRuns(_)
    ));
    assert_eq!(response.metadata.rate_headers.len(), 1);
    assert_eq!(*effects.trace.lock().unwrap(), ["captures"]);
}

#[test]
fn owner_authorization_precedes_reads_and_success_never_samples_status() {
    let effects = Effects::new(true);
    let response = settle(handle_owner_camera_diagnostic_read(
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        &OwnerAuthorizer::new(),
        &verified_user(),
        CameraDiagnosticRead::Document(CameraDiagnosticDocument::BenchmarkManifest),
        read_rate(&CameraDiagnosticRateLimits::default()),
        || panic!("raw success bypasses the API status wrapper"),
        &effects,
    ))
    .unwrap();
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.rate_headers.len(), 2);
    assert_eq!(*effects.trace.lock().unwrap(), ["owner", "document"]);
}

#[test]
fn non_owner_is_wrapped_after_status_without_any_file_read() {
    let effects = Effects::new(false);
    let mut calls = 0;
    let response = settle(handle_owner_camera_diagnostic_read(
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        &OwnerAuthorizer::new(),
        &verified_user(),
        CameraDiagnosticRead::BenchmarkFrame {
            filename: "frame-1.jpg",
        },
        read_rate(&CameraDiagnosticRateLimits::default()),
        || {
            calls += 1;
            assert_eq!(*effects.trace.lock().unwrap(), ["owner"]);
            status()
        },
        &effects,
    ))
    .unwrap();
    assert_eq!(response.metadata.status, 403);
    assert!(response.metadata.rate_headers.is_empty());
    assert_eq!(calls, 1);
}

// Test the established public read budget without entering the file service.
#[test]
fn refused_public_request_never_reads_files() {
    let effects = Effects::new(false);
    let limits = CameraDiagnosticRateLimits::default();
    let partition = IpPartition::from_trusted_text("192.0.2.10").unwrap();
    // account for normal requests to the independent public limiter
    for _ in 0..60 {
        assert!(
            limits
                .admit(
                    CameraDiagnosticRatePath::PublicDebugger,
                    partition,
                    1000,
                    [0; 6]
                )
                .admitted
        );
    }
    let response = settle(handle_public_camera_diagnostic_read(
        PublicCameraDiagnosticRead::admit(
            DevelopmentCameraDiagnostics::admit(Some("development")),
            "GET",
        )
        .unwrap(),
        CameraDiagnosticRead::CaptureRuns,
        read_rate(&limits),
        &effects,
    ))
    .unwrap();
    assert_eq!(response.metadata.status, 429);
    assert_eq!(response.metadata.rate_headers[0].retry_after, Some(60));
    assert!(effects.trace.lock().unwrap().is_empty());
}
