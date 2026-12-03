//! direct owner-only cached camera status tests with inert effects

#![forbid(unsafe_code)]

#[path = "../http/application_auth.rs"]
pub mod application_auth;
#[path = "../http/application_owner.rs"]
pub mod application_owner;

pub mod http {
    pub use crate::application_auth;
    pub use crate::application_owner;
}

pub mod contract {
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

pub mod admin_openai_camera;

use admin_openai_camera::{
    AdminOpenaiCameraApiEnvelope, AdminOpenaiCameraDefinition, AdminOpenaiCameraEffects,
    AdminOpenaiCameraErrorBody, AdminOpenaiCameraResponseBody, AdminOpenaiCameraStatusInputs,
    OpenaiCameraCachedJsonValue, OpenaiCameraConfiguration, OpenaiCameraPipelineState,
    OpenaiPhysicalLane, handle_get_admin_openai_cameras, openai_camera_configuration,
};
use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt, authorize,
};
use application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects};
use contract::WsfStatus;
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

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

struct ProofEffects {
    subject: String,
}

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    /// mint a subject only through the real required-auth boundary
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        ready(Ok(ValidatedJwt {
            subject: Some(self.subject.clone()),
            issued_at_seconds: Some(100.0),
            access_token: Some("owner-token"),
        }))
    }

    /// retain the fixture token as non-revoked
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, self.subject);
        assert_eq!(issued_at_seconds, 100.0);
        ready(Ok(false))
    }
}

/// obtain one unforgeable verified-user proof
fn verified_user(subject: &str) -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://fixture.invalid/api/admin/openai-cameras",
        },
        &mut ProofEffects {
            subject: subject.into(),
        },
    ))
    .expect("verified fixture");
    let AuthDecision::User(user) = decision else {
        panic!("fixture did not produce a verified user");
    };
    user
}

/// build stable ferry status for response-envelope checks
const fn wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// construct exact empty cached state
fn cached_state() -> OpenaiCameraPipelineState {
    OpenaiCameraPipelineState {
        fields: vec![
            ("version".into(), OpenaiCameraCachedJsonValue::Number(1.0)),
            (
                "lastStartedSlot".into(),
                OpenaiCameraCachedJsonValue::Number(1_800_000_000_000.0),
            ),
            (
                "lastCompletedAt".into(),
                OpenaiCameraCachedJsonValue::Number(1_800_000_001_000.0),
            ),
            (
                "cameras".into(),
                OpenaiCameraCachedJsonValue::Object(Vec::new()),
            ),
            (
                "terminals".into(),
                OpenaiCameraCachedJsonValue::Object(Vec::new()),
            ),
        ],
    }
}

/// construct only credential-free status inputs
fn status_inputs() -> AdminOpenaiCameraStatusInputs {
    AdminOpenaiCameraStatusInputs {
        configuration: openai_camera_configuration(
            Some("true"),
            Some("in-memory-secret-never-returned"),
            Some(" fixture-model "),
            Some("http://processor.invalid/prepare"),
            Some("auto"),
        ),
        prompt: "private reviewed classification prompt".into(),
        prompt_version: "2026-10-23.4".into(),
        cameras: vec![AdminOpenaiCameraDefinition {
            camera_id: "camera-1".into(),
            terminal_id: "7".into(),
            order: 1.0,
            marker_id: "camera-1".into(),
            physical_lanes: vec![OpenaiPhysicalLane {
                lane_id: "lane-1".into(),
                section_ids: vec!["section-1".into()],
            }],
        }],
    }
}

struct FixtureEffects {
    cache_available: bool,
    identity: &'static str,
    trace: Mutex<Vec<String>>,
}

impl FixtureEffects {
    /// build one isolated owner and cache fixture
    fn new(identity: &'static str, cache_available: bool) -> Self {
        Self {
            cache_available,
            identity,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for FixtureEffects {
    type Error = &'static str;

    /// use one stable owner-cache clock
    fn now_ms(&self) -> u64 {
        1_800_000_000_000
    }

    /// return the selected token-bound identity without a real provider
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace
            .lock()
            .expect("camera status trace poisoned")
            .push("user-info".into());
        let outcome = match self.identity {
            "owner" => Ok(OwnerIdentity {
                email: Some("ANSTOSA@gmail.com".into()),
                subject: "auth0|owner".into(),
            }),
            "other" => Ok(OwnerIdentity {
                email: Some("other@example.com".into()),
                subject: "auth0|other".into(),
            }),
            "error" => Err("identity unavailable"),
            state => panic!("unknown identity fixture {state}"),
        };
        ready(outcome)
    }

    /// preserve the compatibility fallback result
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.trace
            .lock()
            .expect("camera status trace poisoned")
            .push("user-email".into());
        ready(Err("identity unavailable"))
    }
}

impl AdminOpenaiCameraEffects for FixtureEffects {
    type CacheError = &'static str;

    /// return static data only after the handler's owner gate
    fn status_inputs(&self) -> AdminOpenaiCameraStatusInputs {
        self.trace
            .lock()
            .expect("camera status trace poisoned")
            .push("status-inputs".into());
        status_inputs()
    }

    /// read only cached state and expose no refresh operation
    fn read_cached_state(
        &self,
    ) -> impl Future<Output = Result<OpenaiCameraPipelineState, Self::CacheError>> + Send {
        self.trace
            .lock()
            .expect("camera status trace poisoned")
            .push("read-cache".into());
        ready(
            self.cache_available
                .then(cached_state)
                .ok_or("missing table"),
        )
    }
}

#[test]
fn configuration_matches_typescript_nullish_and_trim_semantics_without_secrets() {
    assert_eq!(
        openai_camera_configuration(
            Some("true "),
            Some("\u{feff}"),
            Some(" model \u{feff}"),
            Some("\u{a0}"),
            Some("")
        ),
        OpenaiCameraConfiguration {
            enabled: false,
            configured: false,
            active: false,
            missing_configuration: vec![
                "OPENAI_CAMERA_API_KEY".into(),
                "OPENAI_CAMERA_PREPROCESSOR_ENDPOINT".into(),
                "OPENAI_CAMERA_IMAGE_DETAIL".into(),
            ],
            model: Some("model".into()),
            detail: "".into(),
        }
    );
    assert_eq!(
        openai_camera_configuration(None, None, None, None, None).detail,
        "auto"
    );
}

#[test]
fn owner_reads_only_safe_inputs_then_cached_state() {
    let effects = FixtureEffects::new("owner", true);
    let authorizer = OwnerAuthorizer::new();
    let response = settle(handle_get_admin_openai_cameras(
        &authorizer,
        &verified_user("auth0|owner"),
        || {
            effects
                .trace
                .lock()
                .expect("camera status trace poisoned")
                .push("status".into());
            wsf_status()
        },
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.cache_control, "no-store");
    let AdminOpenaiCameraApiEnvelope::Route {
        body: AdminOpenaiCameraResponseBody::Status(status),
        wsf_status: actual_status,
    } = response.envelope
    else {
        panic!("expected owner status response");
    };
    assert_eq!(actual_status, wsf_status());
    assert!(status.active && status.configured && status.storage_available);
    assert_eq!(status.model.as_deref(), Some("fixture-model"));
    assert_eq!(status.state, Some(cached_state()));
    assert_eq!(status.cameras.len(), 1);
    assert!(!format!("{status:?}").contains("in-memory-secret"));
    assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 0);
    assert_eq!(
        *effects.trace.lock().expect("camera status trace poisoned"),
        ["user-info", "read-cache", "status-inputs", "status"]
    );
}

#[test]
fn missing_storage_remains_a_successful_disabled_cache_projection() {
    let effects = FixtureEffects::new("owner", false);
    let response = settle(handle_get_admin_openai_cameras(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        wsf_status,
        &effects,
    ));
    let AdminOpenaiCameraApiEnvelope::Route {
        body: AdminOpenaiCameraResponseBody::Status(status),
        ..
    } = response.envelope
    else {
        panic!("expected inspectable status response");
    };
    assert!(!status.storage_available);
    assert_eq!(status.state, None);
}

#[test]
fn non_owner_is_rejected_before_status_or_storage_access() {
    let effects = FixtureEffects::new("other", true);
    let response = settle(handle_get_admin_openai_cameras(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|other"),
        wsf_status,
        &effects,
    ));
    assert_eq!(response.metadata.status, 403);
    assert_eq!(response.metadata.cache_control, "no-store");
    assert_eq!(response.metadata.x_robots_tag, Some("noindex, noarchive"));
    assert!(matches!(
        response.envelope,
        AdminOpenaiCameraApiEnvelope::Route {
            body: AdminOpenaiCameraResponseBody::Error(
                AdminOpenaiCameraErrorBody::AdministratorAccessRequired
            ),
            ..
        }
    ));
    assert_eq!(
        *effects.trace.lock().expect("camera status trace poisoned"),
        ["user-info"]
    );
}

#[test]
fn identity_failure_is_unavailable_without_private_status_reads() {
    let effects = FixtureEffects::new("error", true);
    let response = settle(handle_get_admin_openai_cameras(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        wsf_status,
        &effects,
    ));
    assert_eq!(response.metadata.status, 503);
    assert!(matches!(
        response.envelope,
        AdminOpenaiCameraApiEnvelope::Route {
            body: AdminOpenaiCameraResponseBody::Error(
                AdminOpenaiCameraErrorBody::AdministratorIdentityVerificationUnavailable
            ),
            ..
        }
    ));
    assert_eq!(
        *effects.trace.lock().expect("camera status trace poisoned"),
        ["user-info", "user-info", "user-email"]
    );
}
