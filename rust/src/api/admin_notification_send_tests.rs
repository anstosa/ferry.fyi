//! direct owner notification send tests with one inert final-service port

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

pub mod admin_notification_send;

use admin_notification_send::{
    AdminNotificationDelivery, AdminNotificationSendApiEnvelope, AdminNotificationSendEffects,
    AdminNotificationSendErrorBody, AdminNotificationSendInput, AdminNotificationSendMode,
    AdminNotificationSendResponseBody, AdminNotificationSendResult,
    handle_post_admin_notification_broadcast_send, handle_post_admin_notification_targeted_send,
    handle_post_admin_notification_test_send,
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
            request_url: "https://fixture.invalid/api/admin/notifications/broadcast/send",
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

struct FixtureEffects {
    identity: &'static str,
    send_failure: bool,
    sent: Mutex<Vec<AdminNotificationSendInput>>,
    trace: Mutex<Vec<&'static str>>,
}

impl FixtureEffects {
    /// build one isolated owner and final-service fixture
    fn owner() -> Self {
        Self {
            identity: "owner",
            send_failure: false,
            sent: Mutex::new(Vec::new()),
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
            .expect("notification send trace poisoned")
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
            .expect("notification send trace poisoned")
            .push("timing-safe-equal");
        let mut difference = 0_u8;
        // retain a fixed amount of byte work for the accepted fixture
        for (left, right) in provided.iter().zip(expected) {
            difference |= left ^ right;
        }
        difference == 0
    }
}

impl AdminNotificationSendEffects for FixtureEffects {
    type SendError = &'static str;

    /// record sanitized service input without loading users or sending anything
    fn send_admin_notification(
        &self,
        input: AdminNotificationSendInput,
    ) -> impl Future<Output = Result<AdminNotificationSendResult, Self::SendError>> + Send {
        self.trace
            .lock()
            .expect("notification send trace poisoned")
            .push("send-service");
        self.sent
            .lock()
            .expect("notification send calls poisoned")
            .push(input);
        ready(if self.send_failure {
            Err("private final-service failure")
        } else {
            Ok(AdminNotificationSendResult {
                accepted_count: 1.0,
                delivery: AdminNotificationDelivery::NotConfirmed,
                not_submitted_count: 1.0,
                unknown_count: 0.0,
                recipient_count: 2.0,
            })
        })
    }
}

/// build one exact confirmed notification body with untrusted extra fields
fn confirmed_body(
    action: &str,
    target: &str,
    title: String,
    body: String,
) -> AdminTypedConfirmationBody {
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
        ("title".into(), AdminConfirmationJsonValue::String(title)),
        ("body".into(), AdminConfirmationJsonValue::String(body)),
        (
            "subject".into(),
            AdminConfirmationJsonValue::String("client-subject".into()),
        ),
        (
            "provider".into(),
            AdminConfirmationJsonValue::String("must-not-cross".into()),
        ),
    ])
}

/// extract one public error from either response envelope
fn error_body(
    response: admin_notification_send::AdminNotificationSendHttpResponse,
) -> AdminNotificationSendErrorBody {
    match response.envelope {
        AdminNotificationSendApiEnvelope::Route {
            body: AdminNotificationSendResponseBody::Error(error),
            ..
        }
        | AdminNotificationSendApiEnvelope::ErrorHandler {
            body: AdminNotificationSendResponseBody::Error(error),
            ..
        } => error,
        _ => panic!("expected notification send error response"),
    }
}

#[test]
fn broadcast_confirms_then_sends_only_trimmed_typed_input() {
    let effects = FixtureEffects::owner();
    let authorizer = OwnerAuthorizer::new();
    let response = settle(handle_post_admin_notification_broadcast_send(
        &authorizer,
        &verified_user("auth0|owner"),
        confirmed_body(
            "send-broadcast-notification",
            "notification:broadcast",
            "\u{feff} Notice \u{a0}".into(),
            " Ferry update ".into(),
        ),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.cache_control, "no-store");
    assert_eq!(
        *effects
            .sent
            .lock()
            .expect("notification send calls poisoned"),
        [AdminNotificationSendInput {
            body: "Ferry update".into(),
            mode: AdminNotificationSendMode::Broadcast,
            subject: None,
            title: "Notice".into(),
        }]
    );
    assert_eq!(
        *effects
            .trace
            .lock()
            .expect("notification send trace poisoned"),
        ["user-info", "timing-safe-equal", "send-service"]
    );
    assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 0);
}

#[test]
fn content_validation_runs_after_confirmation_and_uses_raw_utf16_caps() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_notification_broadcast_send(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed_body(
            "send-broadcast-notification",
            "notification:broadcast",
            "😀".repeat(61),
            "body".into(),
        ),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 400);
    assert_eq!(
        error_body(response),
        AdminNotificationSendErrorBody::InvalidNotificationContent
    );
    assert!(
        effects
            .sent
            .lock()
            .expect("notification send calls poisoned")
            .is_empty()
    );
    assert_eq!(
        *effects
            .trace
            .lock()
            .expect("notification send trace poisoned"),
        ["user-info", "timing-safe-equal"]
    );
}

#[test]
fn targeted_send_uses_only_the_bounded_route_subject() {
    let subject = "auth0|target";
    let target = format!("notification:targeted:{subject}");
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_notification_targeted_send(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        subject,
        confirmed_body(
            "send-targeted-notification",
            &target,
            "Notice".into(),
            "Body".into(),
        ),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        effects
            .sent
            .lock()
            .expect("notification send calls poisoned")[0]
            .subject
            .as_deref(),
        Some(subject)
    );
}

#[test]
fn targeted_send_rejects_empty_and_overlong_subjects_before_comparison() {
    // both values map to an undefined trusted target in the Node controller
    for subject in [String::new(), "x".repeat(301)] {
        let effects = FixtureEffects::owner();
        let response = settle(handle_post_admin_notification_targeted_send(
            &OwnerAuthorizer::new(),
            &verified_user("auth0|owner"),
            &subject,
            confirmed_body(
                "send-targeted-notification",
                &format!("notification:targeted:{subject}"),
                "Notice".into(),
                "Body".into(),
            ),
            wsf_status(),
            &effects,
        ));
        assert_eq!(response.metadata.status, 400);
        assert_eq!(
            error_body(response),
            AdminNotificationSendErrorBody::InvalidTypedConfirmation
        );
        assert!(
            effects
                .sent
                .lock()
                .expect("notification send calls poisoned")
                .is_empty()
        );
        assert_eq!(
            *effects
                .trace
                .lock()
                .expect("notification send trace poisoned"),
            ["user-info"]
        );
    }
}

#[test]
fn test_send_uses_the_verified_subject_not_the_body_subject() {
    let subject = "auth0|owner";
    let target = format!("notification:test:{subject}");
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_notification_test_send(
        &OwnerAuthorizer::new(),
        &verified_user(subject),
        confirmed_body(
            "send-test-notification",
            &target,
            "Notice".into(),
            "Body".into(),
        ),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        *effects
            .sent
            .lock()
            .expect("notification send calls poisoned"),
        [AdminNotificationSendInput {
            body: "Body".into(),
            mode: AdminNotificationSendMode::Test,
            subject: Some(subject.into()),
            title: "Notice".into(),
        }]
    );
}

#[test]
fn wrong_route_confirmation_never_reaches_the_service() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_notification_broadcast_send(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed_body(
            "send-broadcast-notification",
            "notification:targeted:auth0|owner",
            "Notice".into(),
            "Body".into(),
        ),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 400);
    assert_eq!(
        error_body(response),
        AdminNotificationSendErrorBody::InvalidTypedConfirmation
    );
    assert!(
        effects
            .sent
            .lock()
            .expect("notification send calls poisoned")
            .is_empty()
    );
}

#[test]
fn nonowner_is_blocked_before_confirmation_or_service() {
    let mut effects = FixtureEffects::owner();
    effects.identity = "other";
    let response = settle(handle_post_admin_notification_broadcast_send(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|other"),
        confirmed_body(
            "send-broadcast-notification",
            "notification:broadcast",
            "Notice".into(),
            "Body".into(),
        ),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 403);
    assert_eq!(
        error_body(response),
        AdminNotificationSendErrorBody::AdministratorAccessRequired
    );
    assert_eq!(
        *effects
            .trace
            .lock()
            .expect("notification send trace poisoned"),
        ["user-info"]
    );
}

#[test]
fn final_service_failures_are_private() {
    let mut effects = FixtureEffects::owner();
    effects.send_failure = true;
    let response = settle(handle_post_admin_notification_broadcast_send(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed_body(
            "send-broadcast-notification",
            "notification:broadcast",
            "Notice".into(),
            "Body".into(),
        ),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 500);
    assert_eq!(
        error_body(response),
        AdminNotificationSendErrorBody::InternalError
    );
}
