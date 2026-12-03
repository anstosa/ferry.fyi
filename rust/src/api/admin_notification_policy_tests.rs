//! direct owner notification tests with inert aggregate and policy ports

#![forbid(unsafe_code)]

#[path = "../http/admin_typed_confirmation.rs"]
pub mod admin_typed_confirmation;
#[path = "../http/application_auth.rs"]
pub mod application_auth;
#[path = "../http/application_owner.rs"]
pub mod application_owner;

pub mod http {
    pub use crate::admin_typed_confirmation;
    pub use crate::application_auth;
    pub use crate::application_owner;
}

#[path = "../contract/generated_admin.rs"]
pub mod generated_admin;

pub mod contract {
    pub use crate::generated_admin;
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

pub mod admin_notification_policy;

use admin_notification_policy::{
    AdminNotificationPolicyApiEnvelope, AdminNotificationPolicyEffects,
    AdminNotificationPolicyErrorBody, AdminNotificationPolicyResponseBody,
    AdminNotificationPreview, AdminNotificationPreviewInput, AdminNotificationPreviewMode,
    NotificationChannelDashboard, NotificationChannels, NotificationDashboard, NotificationPolicy,
    NotificationQueueState, NotificationRequestResult, handle_get_admin_notification_dashboard,
    handle_post_admin_notification_broadcast_preview,
    handle_post_admin_notification_targeted_preview, handle_post_admin_notification_test_preview,
    handle_post_admin_notifications_pause, handle_post_admin_notifications_resume,
};
use admin_typed_confirmation::{
    AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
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
            method: "POST",
            request_url: "https://fixture.invalid/api/admin/notifications/pause",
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

/// build stable ferry status for envelope assertions
const fn wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// build one bounded aggregate dashboard
fn dashboard() -> NotificationDashboard {
    let push = NotificationChannelDashboard {
        in_flight: 1.0,
        queue_state: NotificationQueueState::Active,
        queued: 2.0,
        request_result: Some(NotificationRequestResult::Accepted),
    };
    NotificationDashboard {
        channels: NotificationChannels { push: push.clone() },
        in_flight: push.in_flight,
        policy: NotificationPolicy { paused: false },
        queue_state: push.queue_state,
        queued: push.queued,
        request_result: push.request_result,
    }
}

struct FixtureEffects {
    identity: &'static str,
    dashboard_failure: bool,
    policy_failure: bool,
    preview_failure: bool,
    policy_calls: Mutex<Vec<bool>>,
    preview_calls: Mutex<Vec<AdminNotificationPreviewInput>>,
    trace: Mutex<Vec<&'static str>>,
}

impl FixtureEffects {
    /// build one isolated owner and notification fixture
    fn owner() -> Self {
        Self {
            identity: "owner",
            dashboard_failure: false,
            policy_failure: false,
            preview_failure: false,
            policy_calls: Mutex::new(Vec::new()),
            preview_calls: Mutex::new(Vec::new()),
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for FixtureEffects {
    type Error = &'static str;

    /// use one stable positive-cache clock
    fn now_ms(&self) -> u64 {
        1_800_000_000_000
    }

    /// return the selected token-bound owner identity
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace
            .lock()
            .expect("notification trace poisoned")
            .push("user-info");
        ready(match self.identity {
            "owner" => Ok(OwnerIdentity {
                email: Some("ANSTOSA@gmail.com".into()),
                subject: "auth0|owner".into(),
            }),
            "other" => Ok(OwnerIdentity {
                email: Some("other@example.com".into()),
                subject: "auth0|other".into(),
            }),
            value => panic!("unknown identity fixture {value}"),
        })
    }

    /// keep fallback unreachable after an authoritative fixture identity
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err("unreachable compatibility lookup"))
    }
}

impl AdminConfirmationComparison for FixtureEffects {
    /// compare every equal-length byte without an early content return
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        assert_eq!(provided.len(), expected.len());
        self.trace
            .lock()
            .expect("notification trace poisoned")
            .push("timing-safe-equal");
        let mut difference = 0_u8;
        // retain a fixed amount of byte work for the accepted fixture
        for (left, right) in provided.iter().zip(expected) {
            difference |= left ^ right;
        }
        difference == 0
    }
}

impl AdminNotificationPolicyEffects for FixtureEffects {
    type ServiceError = &'static str;

    /// return bounded dashboard state without live storage
    fn notification_dashboard(
        &self,
    ) -> impl Future<Output = Result<NotificationDashboard, Self::ServiceError>> + Send {
        self.trace
            .lock()
            .expect("notification trace poisoned")
            .push("dashboard");
        ready(if self.dashboard_failure {
            Err("private dashboard failure")
        } else {
            Ok(dashboard())
        })
    }

    /// record only the fixed policy boolean
    fn set_notifications_paused(
        &self,
        paused: bool,
    ) -> impl Future<Output = Result<NotificationPolicy, Self::ServiceError>> + Send {
        self.trace
            .lock()
            .expect("notification trace poisoned")
            .push("policy");
        self.policy_calls
            .lock()
            .expect("notification policy calls poisoned")
            .push(paused);
        ready(if self.policy_failure {
            Err("private policy failure")
        } else {
            Ok(NotificationPolicy { paused })
        })
    }

    /// record only trusted mode and subject without any send capability
    fn preview_notification(
        &self,
        input: AdminNotificationPreviewInput,
    ) -> impl Future<Output = Result<AdminNotificationPreview, Self::ServiceError>> + Send {
        self.trace
            .lock()
            .expect("notification trace poisoned")
            .push("preview");
        self.preview_calls
            .lock()
            .expect("notification preview calls poisoned")
            .push(input);
        ready(if self.preview_failure {
            Err("private preview failure")
        } else {
            Ok(AdminNotificationPreview {
                recipient_count: 2.0,
            })
        })
    }
}

/// build one exact global policy confirmation
fn confirmation_body(action: &str) -> AdminTypedConfirmationBody {
    let target = "notification-policy:global";
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String(action.into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(format!("CONFIRM {action} {target}")),
        ),
        (
            "target".into(),
            AdminConfirmationJsonValue::String(target.into()),
        ),
        (
            "ignored".into(),
            AdminConfirmationJsonValue::String("must-not-cross".into()),
        ),
    ])
}

/// build one preview request with optional unrelated fields
fn preview_body(title: String, body: String) -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![
        ("title".into(), AdminConfirmationJsonValue::String(title)),
        ("body".into(), AdminConfirmationJsonValue::String(body)),
        (
            "subject".into(),
            AdminConfirmationJsonValue::String("client-subject".into()),
        ),
    ])
}

/// extract one public error from either response envelope
fn error_body(
    response: admin_notification_policy::AdminNotificationPolicyHttpResponse,
) -> AdminNotificationPolicyErrorBody {
    match response.envelope {
        AdminNotificationPolicyApiEnvelope::Route {
            body: AdminNotificationPolicyResponseBody::Error(error),
            ..
        }
        | AdminNotificationPolicyApiEnvelope::ErrorHandler {
            body: AdminNotificationPolicyResponseBody::Error(error),
            ..
        } => error,
        _ => panic!("expected notification error response"),
    }
}

#[test]
fn dashboard_authorizes_before_bounded_aggregate_state() {
    let effects = FixtureEffects::owner();
    let authorizer = OwnerAuthorizer::new();
    let response = settle(handle_get_admin_notification_dashboard(
        &authorizer,
        &verified_user("auth0|owner"),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.cache_control, "no-store");
    let AdminNotificationPolicyApiEnvelope::Route {
        body: AdminNotificationPolicyResponseBody::Dashboard(actual),
        ..
    } = response.envelope
    else {
        panic!("expected notification dashboard");
    };
    assert_eq!(actual, dashboard());
    assert_eq!(
        *effects.trace.lock().expect("notification trace poisoned"),
        ["user-info", "dashboard"]
    );
    assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 0);
}

#[test]
fn dashboard_blocks_nonowners_before_the_service() {
    let mut effects = FixtureEffects::owner();
    effects.identity = "other";
    let response = settle(handle_get_admin_notification_dashboard(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|other"),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 403);
    assert_eq!(
        error_body(response),
        AdminNotificationPolicyErrorBody::AdministratorAccessRequired
    );
    assert_eq!(
        *effects.trace.lock().expect("notification trace poisoned"),
        ["user-info"]
    );
}

#[test]
fn dashboard_hides_private_failures() {
    let mut effects = FixtureEffects::owner();
    effects.dashboard_failure = true;
    let response = settle(handle_get_admin_notification_dashboard(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 500);
    assert_eq!(
        error_body(response),
        AdminNotificationPolicyErrorBody::InternalError
    );
}

#[test]
fn pause_and_resume_use_one_confirmation_and_only_fixed_booleans() {
    // exercise each route action independently so owner cache cannot hide a second check
    for (action, paused) in [
        ("pause-notifications", true),
        ("resume-notifications", false),
    ] {
        let effects = FixtureEffects::owner();
        let response = if paused {
            settle(handle_post_admin_notifications_pause(
                &OwnerAuthorizer::new(),
                &verified_user("auth0|owner"),
                confirmation_body(action),
                wsf_status(),
                &effects,
            ))
        } else {
            settle(handle_post_admin_notifications_resume(
                &OwnerAuthorizer::new(),
                &verified_user("auth0|owner"),
                confirmation_body(action),
                wsf_status(),
                &effects,
            ))
        };
        assert_eq!(response.metadata.status, 200);
        assert_eq!(
            *effects
                .policy_calls
                .lock()
                .expect("notification policy calls poisoned"),
            [paused]
        );
        assert_eq!(
            *effects.trace.lock().expect("notification trace poisoned"),
            ["user-info", "timing-safe-equal", "policy"]
        );
    }
}

#[test]
fn pause_rejects_wrong_action_without_policy_effect() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_notifications_pause(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmation_body("resume-notifications"),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 400);
    assert_eq!(
        error_body(response),
        AdminNotificationPolicyErrorBody::InvalidTypedConfirmation
    );
    assert!(
        effects
            .policy_calls
            .lock()
            .expect("notification policy calls poisoned")
            .is_empty()
    );
}

#[test]
fn policy_hides_private_failures() {
    let mut effects = FixtureEffects::owner();
    effects.policy_failure = true;
    let response = settle(handle_post_admin_notifications_pause(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmation_body("pause-notifications"),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 500);
    assert_eq!(
        error_body(response),
        AdminNotificationPolicyErrorBody::InternalError
    );
}

#[test]
fn broadcast_preview_validates_javascript_whitespace_without_forwarding_content() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_notification_broadcast_preview(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        preview_body("\u{feff}Notice\u{a0}".into(), " Ferry update ".into()),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        *effects
            .preview_calls
            .lock()
            .expect("notification preview calls poisoned"),
        [AdminNotificationPreviewInput {
            mode: AdminNotificationPreviewMode::Broadcast,
            subject: None,
        }]
    );
}

#[test]
fn preview_enforces_raw_javascript_utf16_caps() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_notification_broadcast_preview(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        preview_body("😀".repeat(61), "body".into()),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 400);
    assert_eq!(
        error_body(response),
        AdminNotificationPolicyErrorBody::InvalidNotificationContent
    );
    assert!(
        effects
            .preview_calls
            .lock()
            .expect("notification preview calls poisoned")
            .is_empty()
    );
}

#[test]
fn targeted_preview_uses_only_the_route_subject_and_preserves_undefined_for_overflow() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_notification_targeted_preview(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "auth0|target",
        preview_body("Notice".into(), "body".into()),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        effects
            .preview_calls
            .lock()
            .expect("notification preview calls poisoned")[0]
            .subject
            .as_deref(),
        Some("auth0|target")
    );

    let overflow_effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_notification_targeted_preview(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        &"x".repeat(301),
        preview_body("Notice".into(), "body".into()),
        wsf_status(),
        &overflow_effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        overflow_effects
            .preview_calls
            .lock()
            .expect("notification preview calls poisoned")[0]
            .subject,
        None
    );
}

#[test]
fn test_preview_uses_the_verified_subject_not_the_body_subject() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_notification_test_preview(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        preview_body("Notice".into(), "body".into()),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        *effects
            .preview_calls
            .lock()
            .expect("notification preview calls poisoned"),
        [AdminNotificationPreviewInput {
            mode: AdminNotificationPreviewMode::Test,
            subject: Some("auth0|owner".into()),
        }]
    );
}

#[test]
fn preview_hides_private_failures() {
    let mut effects = FixtureEffects::owner();
    effects.preview_failure = true;
    let response = settle(handle_post_admin_notification_broadcast_preview(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        preview_body("Notice".into(), "body".into()),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 500);
    assert_eq!(
        error_body(response),
        AdminNotificationPolicyErrorBody::InternalError
    );
}
