//! direct authenticated account deletion tests with inert effects

#![forbid(unsafe_code)]

#[path = "../http/application_auth.rs"]
pub mod application_auth;

pub mod http {
    pub use crate::application_auth;
}

#[path = "../contract/generated_alert_subscriptions.rs"]
pub mod generated_alert_subscriptions;
#[path = "../contract/generated_seo.rs"]
pub mod generated_seo;
#[path = "../contract/generated_supporter.rs"]
pub mod generated_supporter;
#[path = "../contract/generated_user.rs"]
pub mod generated_user;

pub mod contract {
    pub use crate::{
        generated_alert_subscriptions, generated_seo, generated_supporter, generated_user,
    };

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

pub mod user_delete;

use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt,
};
use contract::WsfStatus;
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};
use user_delete::{
    ACCOUNT_DELETION_CONFIRMATION, AccountDeletionResult, AccountDeletionStatus,
    USER_DELETE_SCHEMA_SHA256, USER_DELETE_SOURCE_SHA256, UserDeleteAcknowledgement,
    UserDeleteApiEnvelope, UserDeleteConfirmation, UserDeleteEffectOutcome, UserDeleteEffects,
    UserDeleteErrorBody, UserDeleteInput, UserDeleteResponseBody, handle_delete_current_user,
};

// prove the deletion success envelope uses the canonical shared generated identity
#[test]
fn deletion_result_reuses_canonical_shared_type() {
    let status: generated_user::AccountDeletionStatus = AccountDeletionStatus::Complete;
    let result: generated_user::AccountDeletionResult = AccountDeletionResult { status };
    assert_eq!(result.status.as_str(), "complete");
    assert_eq!(
        generated_user::ACCOUNT_DELETION_CONFIRMATION,
        ACCOUNT_DELETION_CONFIRMATION
    );
}

// poll only intentionally ready fixture effects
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

struct ProofEffects;

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    // return one validated destructive-action fixture
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        assert_eq!(request.dpop_proof, None);
        assert_eq!(request.query_access_token, None);
        assert_eq!(request.body_access_token, None);
        assert!(!request.form_encoded);
        assert_eq!(request.method, "DELETE");
        assert_eq!(request.request_url, "https://fixture.invalid/api/user");
        ready(Ok(ValidatedJwt {
            access_token: Some("validated-token"),
            issued_at_seconds: Some(123.0),
            subject: Some("auth0|123".into()),
        }))
    }

    // retain the fixture as non-revoked
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|123");
        assert_eq!(issued_at_seconds, 123.0);
        ready(Ok(false))
    }
}

// obtain the unforgeable user proof through the real auth boundary
fn verified_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("Bearer fixture"),
        body_access_token: None,
        dpop_proof: None,
        form_encoded: false,
        method: "DELETE",
        query_access_token: None,
        request_url: "https://fixture.invalid/api/user",
    };
    let mut effects = ProofEffects;
    match settle(application_auth::authorize(
        AuthMode::Required,
        input,
        &mut effects,
    )) {
        Ok(AuthDecision::User(user)) => {
            assert_eq!(user.issued_at_seconds(), 123.0);
            assert_eq!(user.access_token(), Some("validated-token"));
            user
        }
        _ => panic!("fixture authorization did not return a verified user"),
    }
}

struct FixtureEffects {
    outcome: UserDeleteEffectOutcome,
    trace: Mutex<Vec<String>>,
}

impl UserDeleteEffects for FixtureEffects {
    // record only the verified identity and normalized acknowledgement
    fn delete_account<'effect>(
        &'effect self,
        subject: &'effect str,
        continuing_billing_acknowledged: bool,
    ) -> impl Future<Output = UserDeleteEffectOutcome> + Send + 'effect {
        assert_eq!(subject, "auth0|123");
        self.trace
            .lock()
            .expect("deletion trace poisoned")
            .push(format!("delete:{continuing_billing_acknowledged}"));
        ready(self.outcome)
    }
}

// map one request fixture to the controller-consumed field projection
fn input<'a>(confirmation: &'a str, acknowledgement: &str) -> UserDeleteInput<'a> {
    let confirmation = match confirmation {
        "missing" => UserDeleteConfirmation::Missing,
        "valid" => UserDeleteConfirmation::String(ACCOUNT_DELETION_CONFIRMATION),
        "wrong" => UserDeleteConfirmation::String("NO"),
        "other" => UserDeleteConfirmation::Other,
        _ => panic!("unknown confirmation fixture"),
    };
    let continuing_billing_acknowledged = match acknowledgement {
        "missing" => UserDeleteAcknowledgement::Missing,
        "true" => UserDeleteAcknowledgement::Boolean(true),
        "false" => UserDeleteAcknowledgement::Boolean(false),
        "other" => UserDeleteAcknowledgement::Other,
        _ => panic!("unknown acknowledgement fixture"),
    };
    UserDeleteInput {
        confirmation,
        continuing_billing_acknowledged,
    }
}

// map one service fixture to its exact public outcome
fn effect(value: &str) -> UserDeleteEffectOutcome {
    match value {
        "complete" => UserDeleteEffectOutcome::Complete(AccountDeletionResult {
            status: AccountDeletionStatus::Complete,
        }),
        "billing" => UserDeleteEffectOutcome::ContinuingBillingAcknowledgementRequired,
        "error" => UserDeleteEffectOutcome::Failed,
        "unused" => UserDeleteEffectOutcome::Failed,
        _ => panic!("unknown deletion effect fixture"),
    }
}

#[test]
fn matches_current_account_deletion_cases() {
    let user = verified_user();
    let status = WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    };
    // exercise confirmation, acknowledgement, and service outcomes
    for row in include_str!("user_delete_cases.tsv").lines().skip(1) {
        let [
            label,
            confirmation,
            acknowledgement,
            effect_name,
            expected_status,
            x_robots_tag,
            expected_trace,
            expected,
        ]: [&str; 8] = row
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .expect("user deletion fixture column count");
        let effects = FixtureEffects {
            outcome: effect(effect_name),
            trace: Mutex::new(Vec::new()),
        };
        let response = settle(handle_delete_current_user(
            &user,
            input(confirmation, acknowledgement),
            status,
            &effects,
        ));
        assert_eq!(
            response.metadata.status.to_string(),
            expected_status,
            "{label}"
        );
        assert_eq!(response.metadata.cache_control, "no-store", "{label}");
        assert_eq!(response.metadata.cdn_cache_control, "no-store", "{label}");
        assert_eq!(response.metadata.surrogate_control, "no-store", "{label}");
        assert_eq!(
            response.metadata.content_type, "application/json; charset=utf-8",
            "{label}"
        );
        assert_eq!(
            response.metadata.x_robots_tag,
            (x_robots_tag != "-").then_some(x_robots_tag),
            "{label}"
        );
        let (body, shared_error) = match response.envelope {
            UserDeleteApiEnvelope::Route { body, .. } => (body, false),
            UserDeleteApiEnvelope::ErrorHandler { body, .. } => (body, true),
        };
        match body {
            UserDeleteResponseBody::Complete(result) => {
                assert_eq!(result.status.as_str(), expected, "{label}");
            }
            UserDeleteResponseBody::Error(error) => {
                assert_eq!(error.value(), expected, "{label}");
            }
        }
        assert_eq!(shared_error, expected == "internal_error", "{label}");
        assert_eq!(
            effects
                .trace
                .lock()
                .expect("deletion trace poisoned")
                .join(",")
                .as_str(),
            if expected_trace == "-" {
                ""
            } else {
                expected_trace
            },
            "{label}"
        );
    }
    assert_eq!(USER_DELETE_SCHEMA_SHA256.len(), 64);
    assert_eq!(USER_DELETE_SOURCE_SHA256.len(), 64);
}

#[test]
fn authenticated_proof_remains_deletion_scoped() {
    assert_eq!(verified_user().into_subject(), "auth0|123");
}

#[test]
fn fixed_errors_remain_distinct() {
    assert_ne!(
        UserDeleteErrorBody::ConfirmationRequired.value(),
        UserDeleteErrorBody::ContinuingBillingAcknowledgementRequired.value()
    );
}
