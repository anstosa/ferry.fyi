//! direct supporter status and reconcile tests with verified identity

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

pub mod supporter_status_route;

use application_auth::{
    AuthDecision, AuthEffects, AuthFailure, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt,
};
use contract::WsfStatus;
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};
use supporter_status_route::{
    SUPPORTER_SCHEMA_SHA256, SUPPORTER_SOURCE_SHA256, SupporterCheckoutAvailability,
    SupporterLifecycleState, SupporterPlanInterval, SupporterReconcileResultVerification,
    SupporterSource, SupporterStatus, SupporterStatusApiEnvelope, SupporterStatusEffectOutcome,
    SupporterStatusEffects, SupporterStatusErrorBody, SupporterStatusPreRouterFailure,
    SupporterStatusResponseBody, SupporterStore, handle_get_supporter,
    handle_post_supporter_reconcile, supporter_status_pre_router_failure,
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

struct ProofEffects<'fixture> {
    state: &'fixture str,
}

impl AuthEffects for ProofEffects<'_> {
    type Error = &'static str;

    /// return the selected required-verifier fixture
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert!(matches!(request.method, "GET" | "HEAD" | "POST"));
        assert!(
            request
                .request_url
                .starts_with("https://fixture.invalid/api/supporter")
        );
        assert_eq!(request.dpop_proof, None);
        assert_eq!(request.query_access_token, None);
        assert_eq!(request.body_access_token, None);
        assert!(!request.form_encoded);
        // preserve missing and invalid credentials as verifier failures
        if matches!(self.state, "missing" | "invalid") {
            assert_eq!(
                request.authorization,
                (self.state == "invalid").then_some("Bearer fixture")
            );
            return ready(Err("validation"));
        }
        assert_eq!(request.authorization, Some("Bearer fixture"));
        let subject = (self.state != "subjectless").then(|| "auth0|supporter".into());
        ready(Ok(ValidatedJwt {
            access_token: Some("validated-token"),
            issued_at_seconds: Some(1_777_777_777.0),
            subject,
        }))
    }

    /// preserve allowed, revoked, and failed watermark reads
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|supporter");
        assert_eq!(issued_at_seconds, 1_777_777_777.0);
        // keep private watermark failure outside the supporter router
        if self.state == "revocation-error" {
            return ready(Err("revocation"));
        }
        ready(Ok(self.state == "revoked"))
    }
}

struct FixtureEffects<'fixture> {
    get: &'fixture str,
    reconcile: &'fixture str,
    trace: Mutex<Vec<String>>,
}

impl SupporterStatusEffects for FixtureEffects<'_> {
    /// record and return one token-bound status outcome
    fn get_status<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        assert_eq!(subject, "auth0|supporter");
        assert_eq!(issued_at_seconds, 1_777_777_777.0);
        self.trace
            .lock()
            .expect("supporter status trace poisoned")
            .push(format!("get:{subject}:{}", issued_at_seconds as u64));
        ready(effect_outcome(self.get))
    }

    /// record and return one provider reconciliation outcome
    fn reconcile<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        assert_eq!(subject, "auth0|supporter");
        assert_eq!(issued_at_seconds, 1_777_777_777.0);
        self.trace
            .lock()
            .expect("supporter status trace poisoned")
            .push(format!("reconcile:{subject}:{}", issued_at_seconds as u64));
        ready(effect_outcome(self.reconcile))
    }
}

/// build one complete compiler-generated supporter status fixture
fn supporter_status() -> SupporterStatus {
    SupporterStatus {
        active: true,
        active_until: Some("2027-01-02T03:04:05.000Z".into()),
        ads_enabled: false,
        lifecycle_state: SupporterLifecycleState::Active,
        resolved: true,
        revision: "v1:1:2".into(),
        app_user_id: "fixture-customer".into(),
        checkout_availability: SupporterCheckoutAvailability {
            android: true,
            ios: false,
            web: true,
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

/// map one fake service state to its exact handler-visible outcome
fn effect_outcome(state: &str) -> SupporterStatusEffectOutcome {
    match state {
        "success" => SupporterStatusEffectOutcome::Status(supporter_status()),
        "unauthorized" => SupporterStatusEffectOutcome::Unauthorized,
        "error" => SupporterStatusEffectOutcome::Failed,
        value => panic!("unused supporter status fixture reached: {value}"),
    }
}

/// pass one fixture through the actual required application auth boundary
fn authorize_fixture(
    state: &str,
    method: &'static str,
) -> Result<AuthDecision<'static>, AuthFailure<&'static str>> {
    let authorization = (state != "missing").then_some("Bearer fixture");
    let request_url = match method {
        "POST" => "https://fixture.invalid/api/supporter/reconcile",
        "GET" | "HEAD" => "https://fixture.invalid/api/supporter",
        value => panic!("unknown supporter status method: {value}"),
    };
    let input = AuthInput {
        authorization,
        body_access_token: None,
        dpop_proof: None,
        form_encoded: false,
        method,
        query_access_token: None,
        request_url,
    };
    let mut effects = ProofEffects { state };
    settle(application_auth::authorize(
        AuthMode::Required,
        input,
        &mut effects,
    ))
}

/// convert common auth results without passing them into a route handler
fn pre_router_response(
    result: &Result<AuthDecision<'static>, AuthFailure<&'static str>>,
    status: WsfStatus,
) -> supporter_status_route::SupporterStatusResponse {
    let failure = match result {
        Ok(AuthDecision::Unauthorized) => SupporterStatusPreRouterFailure::Unauthorized,
        Err(AuthFailure::Validation(_)) => SupporterStatusPreRouterFailure::Rejected {
            www_authenticate: Some("Bearer realm=\"fixture\"".into()),
        },
        Err(AuthFailure::Revocation(_)) => SupporterStatusPreRouterFailure::Failed,
        Ok(AuthDecision::Anonymous | AuthDecision::User(_)) => {
            panic!("pre-router fixture unexpectedly admitted a user")
        }
    };
    supporter_status_pre_router_failure(failure, status)
}

/// normalize the fixture's absent sentinel
fn optional(value: &str) -> Option<&str> {
    (value != "-").then_some(value)
}

/// require one cryptographically authorized user result
fn authorized_user<'result>(
    result: &'result Result<AuthDecision<'static>, AuthFailure<&'static str>>,
) -> &'result AuthorizedUser<'static> {
    match result {
        Ok(AuthDecision::User(user)) => user,
        _ => panic!("handler fixture did not produce an authorized user"),
    }
}

/// assert one exact public supporter response body
fn assert_body(kind: &str, body: SupporterStatusResponseBody) {
    match (kind, body) {
        ("status", SupporterStatusResponseBody::Status(status)) => {
            assert_eq!(*status, supporter_status());
        }
        ("complete", SupporterStatusResponseBody::Reconcile(result)) => {
            assert_eq!(result.status, supporter_status());
            assert_eq!(
                result.verification,
                SupporterReconcileResultVerification::Complete
            );
        }
        ("pending", SupporterStatusResponseBody::Reconcile(result)) => {
            assert_eq!(result.status, supporter_status());
            assert_eq!(
                result.verification,
                SupporterReconcileResultVerification::Pending
            );
        }
        ("internal-error", SupporterStatusResponseBody::Error(error)) => {
            assert_eq!(error, SupporterStatusErrorBody::InternalError);
        }
        ("unauthorized", SupporterStatusResponseBody::Error(error)) => {
            assert_eq!(error, SupporterStatusErrorBody::Unauthorized);
        }
        ("verification-unavailable", SupporterStatusResponseBody::Error(error)) => {
            assert_eq!(error, SupporterStatusErrorBody::VerificationUnavailable);
        }
        _ => panic!("supporter status fixture body did not match Rust response"),
    }
}

#[test]
fn matches_current_supporter_status_cases() {
    let wsf_status = WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    };
    // exercise common auth separately from each admitted handler
    for row in include_str!("supporter_status_cases.tsv").lines().skip(1) {
        let fields = row.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 12);
        let auth = authorize_fixture(fields[2], fields[1]);
        let effects = FixtureEffects {
            get: fields[4],
            reconcile: fields[3],
            trace: Mutex::new(Vec::new()),
        };
        let response = if fields[11] == "pre-router" {
            pre_router_response(&auth, wsf_status)
        } else {
            let user = authorized_user(&auth);
            match fields[1] {
                "GET" | "HEAD" => settle(handle_get_supporter(user, wsf_status, &effects)),
                "POST" => settle(handle_post_supporter_reconcile(user, wsf_status, &effects)),
                value => panic!("unknown supporter status method: {value}"),
            }
        };
        assert_eq!(
            response.metadata.status.to_string(),
            fields[5],
            "{}",
            fields[0]
        );
        assert_eq!(response.metadata.cache_control, "no-store");
        assert_eq!(response.metadata.cdn_cache_control, "no-store");
        assert_eq!(response.metadata.surrogate_control, "no-store");
        assert_eq!(
            response.metadata.content_type,
            "application/json; charset=utf-8"
        );
        assert_eq!(response.metadata.x_robots_tag, fields[6], "{}", fields[0]);
        assert_eq!(
            response.metadata.www_authenticate.as_deref(),
            optional(fields[10]),
            "{}",
            fields[0]
        );
        assert_eq!(
            response.emits_body(fields[1] == "HEAD"),
            fields[1] != "HEAD"
        );
        let actual_trace = effects
            .trace
            .into_inner()
            .expect("supporter status trace poisoned")
            .join(",");
        assert_eq!(
            actual_trace,
            optional(fields[9]).unwrap_or_default(),
            "{}",
            fields[0]
        );
        let body = match (fields[7], response.envelope) {
            (
                "route",
                SupporterStatusApiEnvelope::Route {
                    body,
                    wsf_status: actual,
                },
            ) => {
                assert_eq!(actual, wsf_status);
                body
            }
            (
                "error-handler",
                SupporterStatusApiEnvelope::ErrorHandler {
                    body,
                    wsf_status: actual,
                },
            ) => {
                assert_eq!(actual, wsf_status);
                body
            }
            _ => panic!("supporter status fixture envelope did not match Rust response"),
        };
        assert_body(fields[8], body);
    }
}

#[test]
fn binds_existing_generated_supporter_contract() {
    assert_eq!(SUPPORTER_SCHEMA_SHA256.len(), 64);
    assert_eq!(SUPPORTER_SOURCE_SHA256.len(), 64);
    assert_ne!(SUPPORTER_SCHEMA_SHA256, SUPPORTER_SOURCE_SHA256);
}
