//! direct owner feature-policy route tests with inert typed effects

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
    pub enum HttpMethod {
        Delete,
        Get,
        Head,
        Post,
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

pub mod admin_feature_policy;
pub mod public_features {
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum FeatureFlagName {
        AutomaticLeaderboardCheckins,
        Leaderboards,
    }

    impl FeatureFlagName {
        /// return the exact persisted key from the production sibling module
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::AutomaticLeaderboardCheckins => "automaticLeaderboardCheckins",
                Self::Leaderboards => "leaderboards",
            }
        }
    }
}

use admin_feature_policy::{
    AdminFeaturePolicyApiEnvelope, AdminFeaturePolicyEffects, AdminFeaturePolicyErrorBody,
    AdminFeaturePolicyResponse, AdminFeaturePolicyResponseBody, AdminFeaturePolicyState,
    AdminFeaturePolicyUpdate, handle_get_admin_feature, handle_get_admin_feature_with_status,
    handle_put_admin_feature, handle_put_admin_feature_kill_switch,
};
use admin_typed_confirmation::{
    AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
};
use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt, authorize,
};
use application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects};
use contract::WsfStatus;
use public_features::FeatureFlagName;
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
            method: "PUT",
            request_url: "https://fixture.invalid/api/admin/features/leaderboards",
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

/// construct one current feature state
fn state(name: FeatureFlagName) -> AdminFeaturePolicyState {
    AdminFeaturePolicyState {
        enabled: false,
        kill_switch: false,
        name,
        subjects: vec!["auth0|pilot".into()],
    }
}

struct FixtureEffects {
    fail_feature: bool,
    identity: &'static str,
    trace: Mutex<Vec<String>>,
    update: Mutex<Option<AdminFeaturePolicyUpdate>>,
}

impl FixtureEffects {
    /// build one isolated owner and feature fixture
    fn new(identity: &'static str) -> Self {
        Self {
            fail_feature: false,
            identity,
            trace: Mutex::new(Vec::new()),
            update: Mutex::new(None),
        }
    }
}

impl OwnerIdentityEffects for FixtureEffects {
    type Error = &'static str;

    /// use one stable owner-cache clock
    fn now_ms(&self) -> u64 {
        1_800_000_000_000
    }

    /// return the selected token-bound identity without a provider
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace
            .lock()
            .expect("feature trace poisoned")
            .push("user-info".into());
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
    /// compare all bytes without an early content return
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        assert_eq!(provided.len(), expected.len());
        self.trace
            .lock()
            .expect("feature trace poisoned")
            .push("timing-safe-equal".into());
        let mut difference = 0_u8;
        // visit every byte through one fixed iteration count
        for (provided, expected) in provided.iter().zip(expected) {
            difference |= provided ^ expected;
        }
        difference == 0
    }
}

impl AdminFeaturePolicyEffects for FixtureEffects {
    type FeatureError = &'static str;

    /// return one exact supported feature state
    fn read_feature(
        &self,
        feature: FeatureFlagName,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        self.trace
            .lock()
            .expect("feature trace poisoned")
            .push(format!("read:{}", feature.as_str()));
        ready((!self.fail_feature).then(|| state(feature)).ok_or("read"))
    }

    /// retain only the typed update and synthesize its exact response state
    fn update_feature(
        &self,
        feature: FeatureFlagName,
        update: AdminFeaturePolicyUpdate,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        self.trace
            .lock()
            .expect("feature trace poisoned")
            .push(format!("update:{}", feature.as_str()));
        *self.update.lock().expect("feature update poisoned") = Some(update.clone());
        let mut next = state(feature);
        // apply only the route's selected narrow update in the fake port
        match update {
            AdminFeaturePolicyUpdate::EnabledOnly { enabled } => {
                next.enabled = enabled;
            }
            AdminFeaturePolicyUpdate::EnabledSubjects { enabled, subjects } => {
                next.enabled = enabled;
                next.subjects = subjects;
            }
            AdminFeaturePolicyUpdate::KillSwitch { enabled } => {
                next.kill_switch = enabled;
            }
        }
        ready((!self.fail_feature).then_some(next).ok_or("update"))
    }
}

/// build one ordinary settings body
fn settings_body(
    enabled: AdminConfirmationJsonValue,
    subjects: Vec<AdminConfirmationJsonValue>,
    kill_switch: bool,
) -> AdminTypedConfirmationBody {
    let mut entries = vec![
        ("enabled".into(), enabled),
        (
            "subjects".into(),
            AdminConfirmationJsonValue::Array(subjects),
        ),
        (
            "unrelated".into(),
            AdminConfirmationJsonValue::String("preserved-by-express".into()),
        ),
    ];
    // model JavaScript's `in` rejection even when the value is false
    if kill_switch {
        entries.push(("killSwitch".into(), AdminConfirmationJsonValue::Bool(false)));
    }
    AdminTypedConfirmationBody::Object(entries)
}

/// build the exact route-owned confirmation body
fn kill_switch_body(
    feature: FeatureFlagName,
    enabled: AdminConfirmationJsonValue,
) -> AdminTypedConfirmationBody {
    let target = format!("feature:{}:kill-switch", feature.as_str());
    let confirmation = format!("CONFIRM set-feature-kill-switch {target}");
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String("set-feature-kill-switch".into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(confirmation),
        ),
        ("enabled".into(), enabled),
        ("target".into(), AdminConfirmationJsonValue::String(target)),
    ])
}

/// extract one successful state after checking private response metadata
fn response_state(response: AdminFeaturePolicyResponse) -> AdminFeaturePolicyState {
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.cache_control, "no-store");
    assert_eq!(response.metadata.x_robots_tag, None);
    let AdminFeaturePolicyApiEnvelope::Route {
        body: AdminFeaturePolicyResponseBody::State(state),
        wsf_status: actual_status,
    } = response.envelope
    else {
        panic!("expected feature state response");
    };
    assert_eq!(actual_status, wsf_status());
    state
}

#[test]
fn owner_reads_one_exact_feature_state() {
    let effects = FixtureEffects::new("owner");
    let authorizer = OwnerAuthorizer::new();
    let state = response_state(settle(handle_get_admin_feature_with_status(
        &authorizer,
        &verified_user("auth0|owner"),
        FeatureFlagName::Leaderboards,
        || {
            // status sampling observes the completed owner and feature read effects
            assert_eq!(
                *effects.trace.lock().expect("feature trace poisoned"),
                ["user-info", "read:leaderboards"]
            );
            wsf_status()
        },
        &effects,
    )));
    assert_eq!(state, self::state(FeatureFlagName::Leaderboards));
    assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 0);
    assert_eq!(
        *effects.trace.lock().expect("feature trace poisoned"),
        ["user-info", "read:leaderboards"]
    );
}

#[test]
fn settings_update_preserves_subject_values_for_the_domain_transaction() {
    let effects = FixtureEffects::new("owner");
    let response = settle(handle_put_admin_feature(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        FeatureFlagName::AutomaticLeaderboardCheckins,
        settings_body(
            AdminConfirmationJsonValue::Bool(true),
            vec![
                AdminConfirmationJsonValue::String(" auth0|pilot ".into()),
                AdminConfirmationJsonValue::String("auth0|pilot".into()),
            ],
            false,
        ),
        wsf_status(),
        &effects,
    ));
    let state = response_state(response);
    assert!(state.enabled);
    assert_eq!(state.subjects, [" auth0|pilot ", "auth0|pilot"]);
    assert_eq!(
        *effects.update.lock().expect("feature update poisoned"),
        Some(AdminFeaturePolicyUpdate::EnabledSubjects {
            enabled: true,
            subjects: vec![" auth0|pilot ".into(), "auth0|pilot".into()],
        })
    );
}

#[test]
fn settings_reject_kill_switch_types_and_utf16_overflow_before_effects() {
    let overlong = "😀".repeat(151);
    for body in [
        settings_body(
            AdminConfirmationJsonValue::Bool(false),
            vec![AdminConfirmationJsonValue::String("auth0|next".into())],
            true,
        ),
        settings_body(
            AdminConfirmationJsonValue::String("false".into()),
            vec![AdminConfirmationJsonValue::String("auth0|next".into())],
            false,
        ),
        settings_body(
            AdminConfirmationJsonValue::Bool(false),
            vec![AdminConfirmationJsonValue::String(overlong)],
            false,
        ),
    ] {
        let effects = FixtureEffects::new("owner");
        let response = settle(handle_put_admin_feature(
            &OwnerAuthorizer::new(),
            &verified_user("auth0|owner"),
            FeatureFlagName::Leaderboards,
            body,
            wsf_status(),
            &effects,
        ));
        assert_eq!(response.metadata.status, 400);
        assert!(matches!(
            response.envelope,
            AdminFeaturePolicyApiEnvelope::Route {
                body: AdminFeaturePolicyResponseBody::Error(
                    AdminFeaturePolicyErrorBody::InvalidFeatureSettings
                ),
                ..
            }
        ));
        assert_eq!(
            *effects.trace.lock().expect("feature trace poisoned"),
            ["user-info"]
        );
    }
}

#[test]
fn kill_switch_uses_one_owner_check_and_exact_route_confirmation() {
    for feature in [
        FeatureFlagName::Leaderboards,
        FeatureFlagName::AutomaticLeaderboardCheckins,
    ] {
        let effects = FixtureEffects::new("owner");
        let state = response_state(settle(handle_put_admin_feature_kill_switch(
            &OwnerAuthorizer::new(),
            &verified_user("auth0|owner"),
            feature,
            kill_switch_body(feature, AdminConfirmationJsonValue::Bool(true)),
            wsf_status(),
            &effects,
        )));
        assert!(state.kill_switch);
        assert_eq!(
            *effects.update.lock().expect("feature update poisoned"),
            Some(AdminFeaturePolicyUpdate::KillSwitch { enabled: true })
        );
        assert_eq!(
            *effects.trace.lock().expect("feature trace poisoned"),
            [
                "user-info",
                "timing-safe-equal",
                &format!("update:{}", feature.as_str())
            ]
        );
    }
}

#[test]
fn kill_switch_rejects_missing_confirmation_and_nonboolean_state() {
    let missing = FixtureEffects::new("owner");
    let response = settle(handle_put_admin_feature_kill_switch(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        FeatureFlagName::Leaderboards,
        AdminTypedConfirmationBody::Object(vec![(
            "enabled".into(),
            AdminConfirmationJsonValue::Bool(true),
        )]),
        wsf_status(),
        &missing,
    ));
    assert_eq!(response.metadata.status, 400);
    assert!(matches!(
        response.envelope,
        AdminFeaturePolicyApiEnvelope::Route {
            body: AdminFeaturePolicyResponseBody::Error(
                AdminFeaturePolicyErrorBody::InvalidTypedConfirmation
            ),
            ..
        }
    ));
    assert!(
        missing
            .update
            .lock()
            .expect("feature update poisoned")
            .is_none()
    );

    let wrong_type = FixtureEffects::new("owner");
    let response = settle(handle_put_admin_feature_kill_switch(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        FeatureFlagName::Leaderboards,
        kill_switch_body(
            FeatureFlagName::Leaderboards,
            AdminConfirmationJsonValue::String("true".into()),
        ),
        wsf_status(),
        &wrong_type,
    ));
    assert_eq!(response.metadata.status, 400);
    assert!(matches!(
        response.envelope,
        AdminFeaturePolicyApiEnvelope::Route {
            body: AdminFeaturePolicyResponseBody::Error(
                AdminFeaturePolicyErrorBody::InvalidKillSwitchState
            ),
            ..
        }
    ));
}

#[test]
fn non_owner_and_feature_failures_do_not_leak_or_mutate() {
    let non_owner = FixtureEffects::new("other");
    let response = settle(handle_get_admin_feature(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|other"),
        FeatureFlagName::Leaderboards,
        wsf_status(),
        &non_owner,
    ));
    assert_eq!(response.metadata.status, 403);
    assert_eq!(
        *non_owner.trace.lock().expect("feature trace poisoned"),
        ["user-info"]
    );

    let mut failed = FixtureEffects::new("owner");
    failed.fail_feature = true;
    let response = settle(handle_get_admin_feature(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        FeatureFlagName::Leaderboards,
        wsf_status(),
        &failed,
    ));
    assert_eq!(response.metadata.status, 500);
    assert!(matches!(
        response.envelope,
        AdminFeaturePolicyApiEnvelope::ErrorHandler {
            body: AdminFeaturePolicyResponseBody::Error(AdminFeaturePolicyErrorBody::InternalError),
            ..
        }
    ));
}
