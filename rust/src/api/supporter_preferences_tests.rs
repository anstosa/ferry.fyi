//! direct authenticated supporter preference tests with inert effects

#![forbid(unsafe_code)]

#[path = "../http/application_auth.rs"]
pub mod application_auth;

pub mod http {
    pub use crate::application_auth;
}

#[path = "../contract/generated_supporter.rs"]
pub mod generated_supporter;

pub mod contract {
    pub use crate::generated_supporter;
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

pub mod supporter_preferences;

use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt,
};
use contract::WsfStatus;
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};
use supporter_preferences::{
    SUPPORTER_PREFERENCES_SCHEMA_SHA256, SUPPORTER_PREFERENCES_SOURCE_SHA256,
    SupporterCheckoutAvailability, SupporterLifecycleState, SupporterPlanInterval,
    SupporterPreferenceField, SupporterPreferencesApiEnvelope, SupporterPreferencesEffectOutcome,
    SupporterPreferencesEffects, SupporterPreferencesInput, SupporterPreferencesResponseBody,
    SupporterSource, SupporterStatus, SupporterStore, handle_put_supporter_preferences,
};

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

    // return one validated supporter-action fixture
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
        assert_eq!(request.method, "PUT");
        assert_eq!(
            request.request_url,
            "https://fixture.invalid/api/supporter/preferences"
        );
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
        method: "PUT",
        query_access_token: None,
        request_url: "https://fixture.invalid/api/supporter/preferences",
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

// build one complete compiler-owned status fixture
fn supporter_status(ads_enabled: bool) -> SupporterStatus {
    SupporterStatus {
        active: true,
        active_until: Some("2027-01-02T03:04:05.000Z".into()),
        ads_enabled,
        lifecycle_state: SupporterLifecycleState::Active,
        resolved: true,
        revision: "v1:1:2".into(),
        app_user_id: "auth0|123".into(),
        checkout_availability: SupporterCheckoutAvailability {
            android: true,
            ios: true,
            web: false,
        },
        degraded_code: None,
        last_reconciled_at: Some("2026-11-23T00:00:00.000Z".into()),
        last_verified_at: Some("2026-11-23T00:00:01.000Z".into()),
        supporter_badge_visible: true,
        sources: vec![SupporterSource {
            active_until: Some("2027-01-02T03:04:05.000Z".into()),
            lifecycle_state: SupporterLifecycleState::Active,
            plan_interval: SupporterPlanInterval::Month,
            product_identifier: "supporter_monthly".into(),
            store: SupporterStore::RcBilling,
            will_renew: true,
        }],
    }
}

struct FixtureEffects {
    outcome: SupporterPreferencesEffectOutcome,
    trace: Mutex<Vec<String>>,
}

impl SupporterPreferencesEffects for FixtureEffects {
    // record only the verified identity, issuance time, and requested preference
    fn set_ads_enabled<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
        ads_enabled: bool,
    ) -> impl Future<Output = SupporterPreferencesEffectOutcome> + Send + 'effect {
        assert_eq!(subject, "auth0|123");
        assert_eq!(issued_at_seconds, 123.0);
        self.trace
            .lock()
            .expect("supporter preference trace poisoned")
            .push(format!("set:{ads_enabled}"));
        ready(self.outcome.clone())
    }
}

// map one request fixture to the controller-consumed field projection
fn input(value: &str) -> SupporterPreferencesInput {
    let ads_enabled = match value {
        "missing" | "array" => SupporterPreferenceField::Missing,
        "string" => SupporterPreferenceField::Other,
        "true" => SupporterPreferenceField::Boolean(true),
        "false" => SupporterPreferenceField::Boolean(false),
        _ => panic!("unknown supporter preference input fixture"),
    };
    SupporterPreferencesInput { ads_enabled }
}

// map one service fixture to its exact public outcome
fn effect(name: &str, input: &str) -> SupporterPreferencesEffectOutcome {
    match name {
        "updated" => SupporterPreferencesEffectOutcome::Updated(supporter_status(input == "true")),
        "unauthorized" => SupporterPreferencesEffectOutcome::Unauthorized,
        "error" | "unused" => SupporterPreferencesEffectOutcome::Failed,
        _ => panic!("unknown supporter preference effect fixture"),
    }
}

// normalize the fixture's absent trace sentinel
fn normalize_trace(value: &str) -> &str {
    match value {
        "-" => "",
        trace => trace,
    }
}

#[test]
fn matches_current_supporter_preference_cases() {
    let user = verified_user();
    let status = WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    };
    // exercise validation, preference updates, and service failures
    for row in include_str!("supporter_preferences_cases.tsv")
        .lines()
        .skip(1)
    {
        let [
            label,
            input_name,
            effect_name,
            expected_status,
            x_robots_tag,
            expected_trace,
            expected,
        ]: [&str; 7] = row
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .expect("supporter preference fixture column count");
        let effects = FixtureEffects {
            outcome: effect(effect_name, input_name),
            trace: Mutex::new(Vec::new()),
        };
        let response = settle(handle_put_supporter_preferences(
            &user,
            input(input_name),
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
        assert_eq!(response.metadata.x_robots_tag, x_robots_tag, "{label}");
        let (body, shared_error) = match response.envelope {
            SupporterPreferencesApiEnvelope::Route { body, .. } => (body, false),
            SupporterPreferencesApiEnvelope::ErrorHandler { body, .. } => (body, true),
        };
        match body {
            SupporterPreferencesResponseBody::Status(value) => {
                assert_eq!(value.ads_enabled, expected == "updated:true", "{label}");
                assert!(expected.starts_with("updated:"), "{label}");
            }
            SupporterPreferencesResponseBody::Error(error) => {
                assert_eq!(error.value(), expected, "{label}");
            }
        }
        assert_eq!(shared_error, expected == "internal_error", "{label}");
        assert_eq!(
            effects
                .trace
                .lock()
                .expect("supporter preference trace poisoned")
                .join(",")
                .as_str(),
            normalize_trace(expected_trace),
            "{label}"
        );
    }
    assert_eq!(SUPPORTER_PREFERENCES_SCHEMA_SHA256.len(), 64);
    assert_eq!(SUPPORTER_PREFERENCES_SOURCE_SHA256.len(), 64);
}

#[test]
fn generated_literals_remain_exact() {
    assert_eq!(
        SupporterLifecycleState::BillingIssue.as_str(),
        "billing-issue"
    );
    assert_eq!(
        SupporterLifecycleState::CancelledActive.as_str(),
        "cancelled-active"
    );
    assert_eq!(SupporterLifecycleState::Expired.as_str(), "expired");
    assert_eq!(SupporterLifecycleState::Grace.as_str(), "grace");
    assert_eq!(SupporterLifecycleState::None.as_str(), "none");
    assert_eq!(SupporterLifecycleState::Refunded.as_str(), "refunded");
    assert_eq!(SupporterLifecycleState::Revoked.as_str(), "revoked");
    assert_eq!(
        SupporterLifecycleState::UnknownInactive.as_str(),
        "unknown-inactive"
    );
    assert_eq!(SupporterPlanInterval::Unknown.as_str(), "unknown");
    assert_eq!(SupporterPlanInterval::Year.as_str(), "year");
    assert_eq!(SupporterStore::AppStore.as_str(), "app_store");
    assert_eq!(SupporterStore::PlayStore.as_str(), "play_store");
    assert_eq!(SupporterStore::Unknown.as_str(), "unknown");
}

#[test]
fn authenticated_proof_remains_preference_scoped() {
    assert_eq!(verified_user().into_subject(), "auth0|123");
}
