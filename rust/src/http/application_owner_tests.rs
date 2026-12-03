//! Direct owner authorization tests with inert identity providers and clocks.

mod application_auth;
mod application_owner;

use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt,
};
use application_owner::{
    OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
};
use std::collections::VecDeque;
use std::future::{Future, poll_fn, ready};
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};

type ProviderResult<T> = Result<T, &'static str>;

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

// poll one controlled concurrency step
fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}

// poll one controlled step with an executor-specific wake handle
fn poll_with<F: Future>(future: Pin<&mut F>, waker: &Waker) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(waker))
}

#[derive(Default)]
struct WakeProbe {
    wakes: AtomicUsize,
}

impl Wake for WakeProbe {
    /// Record any unexpected owned wake during the cancellation regression.
    fn wake(self: Arc<Self>) {
        self.wakes.fetch_add(1, Ordering::SeqCst);
    }

    /// Record any unexpected borrowed wake during the cancellation regression.
    fn wake_by_ref(self: &Arc<Self>) {
        self.wakes.fetch_add(1, Ordering::SeqCst);
    }
}

struct ProofEffects {
    subject: &'static str,
    token: Option<&'static str>,
}

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    // mint claims only through the shared validator effect boundary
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
        assert_eq!(request.method, "GET");
        assert_eq!(request.request_url, "https://fixture.invalid/api/admin");
        ready(Ok(ValidatedJwt {
            access_token: self.token,
            issued_at_seconds: Some(123.0),
            subject: Some(self.subject.to_owned()),
        }))
    }

    // retain the fake proof as an authorized non-revoked user
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, self.subject);
        assert_eq!(issued_at_seconds, 123.0);
        ready(Ok(false))
    }
}

// obtain an unforgeable user proof through the actual application auth boundary
fn verified_user(subject: &'static str, token: Option<&'static str>) -> AuthorizedUser<'static> {
    let mut effects = ProofEffects { subject, token };
    let input = AuthInput {
        authorization: Some("Bearer fixture"),
        body_access_token: None,
        dpop_proof: None,
        form_encoded: false,
        method: "GET",
        query_access_token: None,
        request_url: "https://fixture.invalid/api/admin",
    };
    match settle(application_auth::authorize(
        AuthMode::Required,
        input,
        &mut effects,
    )) {
        Ok(AuthDecision::User(user)) => {
            assert_eq!(user.issued_at_seconds(), 123.0);
            user
        }
        _ => panic!("fixture authorization did not return a verified user"),
    }
}

struct FixtureEffects {
    clock: AtomicU64,
    emails: Mutex<VecDeque<ProviderResult<Option<String>>>>,
    trace: Mutex<Vec<&'static str>>,
    user_info: Mutex<VecDeque<ProviderResult<OwnerIdentity>>>,
}

impl FixtureEffects {
    /// Construct one deterministic provider sequence.
    fn new(
        now_ms: u64,
        user_info: Vec<ProviderResult<OwnerIdentity>>,
        emails: Vec<ProviderResult<Option<String>>>,
    ) -> Self {
        Self {
            clock: AtomicU64::new(now_ms),
            emails: Mutex::new(emails.into()),
            trace: Mutex::new(Vec::new()),
            user_info: Mutex::new(user_info.into()),
        }
    }

    /// Replace the deterministic clock value.
    fn set_now_ms(&self, now_ms: u64) {
        self.clock.store(now_ms, Ordering::SeqCst);
    }

    /// Return the provider invocation order.
    fn trace(&self) -> String {
        self.trace.lock().expect("fixture trace poisoned").join(",")
    }
}

impl OwnerIdentityEffects for FixtureEffects {
    type Error = &'static str;

    // expose only the deterministic fixture clock
    fn now_ms(&self) -> u64 {
        self.clock.load(Ordering::SeqCst)
    }

    // consume the next fake user-info response
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = ProviderResult<OwnerIdentity>> + Send + 'effect {
        assert_eq!(access_token, "validated-owner-token");
        self.trace
            .lock()
            .expect("fixture trace poisoned")
            .push("userinfo");
        ready(
            self.user_info
                .lock()
                .expect("fixture user-info queue poisoned")
                .pop_front()
                .expect("unexpected user-info call"),
        )
    }

    // consume the next fake Management API response
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = ProviderResult<Option<String>>> + Send + 'effect {
        assert_eq!(subject, "auth0|owner");
        self.trace
            .lock()
            .expect("fixture trace poisoned")
            .push("email");
        ready(
            self.emails
                .lock()
                .expect("fixture email queue poisoned")
                .pop_front()
                .expect("unexpected email call"),
        )
    }
}

// build one fake user-info result from the shared source-oracle fixture
fn identity_result(value: &str) -> Option<ProviderResult<OwnerIdentity>> {
    let identity = |email: Option<&str>, subject: &str| OwnerIdentity {
        email: email.map(str::to_owned),
        subject: subject.to_owned(),
    };
    match value {
        "owner" => Some(Ok(identity(Some("anstosa@gmail.com"), "auth0|owner"))),
        "owner-uppercase" => Some(Ok(identity(Some("ANSTOSA@gmail.com"), "auth0|owner"))),
        "subject-mismatch" => Some(Ok(identity(
            Some("anstosa@gmail.com"),
            "auth0|someone-else",
        ))),
        "other" => Some(Ok(identity(Some("other@example.com"), "auth0|owner"))),
        "absent" => Some(Ok(identity(None, "auth0|owner"))),
        "error" => Some(Err("userinfo")),
        "unused" => None,
        _ => panic!("unknown identity fixture"),
    }
}

// build one fake Management API result from the shared source-oracle fixture
fn email_result(value: &str) -> Option<ProviderResult<Option<String>>> {
    match value {
        "owner" => Some(Ok(Some("anstosa@gmail.com".into()))),
        "owner-uppercase" => Some(Ok(Some("ANSTOSA@gmail.com".into()))),
        "other" => Some(Ok(Some("other@example.com".into()))),
        "absent" => Some(Ok(None)),
        "error" => Some(Err("email")),
        "unused" => None,
        _ => panic!("unknown email fixture"),
    }
}

// normalize the transport-neutral decision for fixture comparison
fn decision_key(decision: OwnerRouteDecision) -> String {
    match decision {
        OwnerRouteDecision::Continue => "continue".into(),
        OwnerRouteDecision::Respond(response) => response.status.to_string(),
    }
}

// parse a comma-separated provider response sequence
fn parse_user_info(plan: &str) -> Vec<ProviderResult<OwnerIdentity>> {
    plan.split(',').filter_map(identity_result).collect()
}

#[test]
fn matches_current_owner_authorization_cases() {
    // exercise retry, fallback, mismatch, and failure boundaries
    for row in include_str!("application_owner_cases.tsv").lines() {
        let [label, token, user_info, email, expected, trace]: [&str; 6] = row
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .expect("owner fixture column count");
        let authorizer = OwnerAuthorizer::new();
        let effects = FixtureEffects::new(
            1_000,
            parse_user_info(user_info),
            email_result(email).into_iter().collect(),
        );
        let user = verified_user(
            "auth0|owner",
            (token == "token").then_some("validated-owner-token"),
        );
        let actual = settle(authorize_owner(&authorizer, &user, &effects));
        assert_eq!(decision_key(actual), expected, "{label}");
        assert_eq!(effects.trace(), trace, "{label}");
    }
}

#[test]
fn caches_only_positive_results_for_five_minutes() {
    let authorizer = OwnerAuthorizer::new();
    let effects = FixtureEffects::new(
        1_000,
        vec![
            identity_result("owner").unwrap(),
            identity_result("error").unwrap(),
            identity_result("error").unwrap(),
        ],
        vec![email_result("error").unwrap()],
    );
    let user = verified_user("auth0|owner", Some("validated-owner-token"));

    assert_eq!(
        settle(authorize_owner(&authorizer, &user, &effects)),
        OwnerRouteDecision::Continue
    );
    effects.set_now_ms(300_999);
    assert_eq!(
        settle(authorize_owner(&authorizer, &user, &effects)),
        OwnerRouteDecision::Continue
    );
    assert_eq!(effects.trace(), "userinfo");

    effects.set_now_ms(301_000);
    assert_eq!(
        decision_key(settle(authorize_owner(&authorizer, &user, &effects))),
        "503"
    );
    assert_eq!(effects.trace(), "userinfo,userinfo,userinfo,email");
    authorizer.clear();
}

#[test]
fn does_not_cache_a_successful_non_owner_mismatch() {
    let authorizer = OwnerAuthorizer::new();
    let effects = FixtureEffects::new(
        1_000,
        vec![
            identity_result("other").unwrap(),
            identity_result("other").unwrap(),
        ],
        vec![],
    );
    let user = verified_user("auth0|owner", Some("validated-owner-token"));

    assert_eq!(
        decision_key(settle(authorize_owner(&authorizer, &user, &effects))),
        "403"
    );
    assert_eq!(
        decision_key(settle(authorize_owner(&authorizer, &user, &effects))),
        "403"
    );
    assert_eq!(effects.trace(), "userinfo,userinfo");
}

#[derive(Default)]
struct ControlledState {
    result: Option<ProviderResult<OwnerIdentity>>,
    waiters: Vec<Waker>,
}

#[derive(Default)]
struct ControlledEffects {
    calls: AtomicUsize,
    state: Mutex<ControlledState>,
}

impl ControlledEffects {
    /// Publish the pending fake user-info response.
    fn resolve(&self, result: ProviderResult<OwnerIdentity>) {
        let waiters = {
            let mut state = self.state.lock().expect("controlled state poisoned");
            state.result = Some(result);
            std::mem::take(&mut state.waiters)
        };
        // wake outside the provider lock
        for waiter in waiters {
            waiter.wake();
        }
    }
}

impl OwnerIdentityEffects for ControlledEffects {
    type Error = &'static str;

    // keep the concurrency fixture clock fixed
    fn now_ms(&self) -> u64 {
        1_000
    }

    // hold user-info until the test publishes a response
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = ProviderResult<OwnerIdentity>> + Send + 'effect {
        assert_eq!(access_token, "validated-owner-token");
        self.calls.fetch_add(1, Ordering::SeqCst);
        poll_fn(|context| {
            let mut state = self.state.lock().expect("controlled state poisoned");
            // return the published provider result
            if let Some(result) = state.result.clone() {
                return Poll::Ready(result);
            }
            // retain one equivalent wake handle for this provider call
            if !state
                .waiters
                .iter()
                .any(|waiter| waiter.will_wake(context.waker()))
            {
                state.waiters.push(context.waker().clone());
            }
            Poll::Pending
        })
    }

    // fail if a successful user-info test reaches the compatibility path
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = ProviderResult<Option<String>>> + Send + 'effect {
        ready(Err("unexpected email fallback"))
    }
}

#[test]
fn coalesces_only_the_same_verified_subject() {
    let authorizer = OwnerAuthorizer::new();
    let effects = ControlledEffects::default();
    let first_user = verified_user("auth0|owner", Some("validated-owner-token"));
    let second_user = verified_user("auth0|owner", Some("validated-owner-token"));
    let mut first = pin!(authorize_owner(&authorizer, &first_user, &effects));
    let mut second = pin!(authorize_owner(&authorizer, &second_user, &effects));

    assert!(poll_once(first.as_mut()).is_pending());
    assert!(poll_once(second.as_mut()).is_pending());
    assert_eq!(effects.calls.load(Ordering::SeqCst), 1);

    effects.resolve(identity_result("owner").unwrap());
    assert_eq!(
        poll_once(first.as_mut()),
        Poll::Ready(OwnerRouteDecision::Continue)
    );
    assert_eq!(
        poll_once(second.as_mut()),
        Poll::Ready(OwnerRouteDecision::Continue)
    );
    assert_eq!(effects.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn starts_independent_flights_for_different_subjects() {
    let authorizer = OwnerAuthorizer::new();
    let effects = ControlledEffects::default();
    let first_user = verified_user("auth0|one", Some("validated-owner-token"));
    let second_user = verified_user("auth0|two", Some("validated-owner-token"));
    let mut first = Box::pin(authorize_owner(&authorizer, &first_user, &effects));
    let mut second = Box::pin(authorize_owner(&authorizer, &second_user, &effects));

    assert!(poll_once(first.as_mut()).is_pending());
    assert!(poll_once(second.as_mut()).is_pending());
    assert_eq!(effects.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn retires_cancelled_and_replaced_follower_wakers() {
    let authorizer = OwnerAuthorizer::new();
    let effects = ControlledEffects::default();
    let leader_user = verified_user("auth0|owner", Some("validated-owner-token"));
    let follower_user = verified_user("auth0|owner", Some("validated-owner-token"));
    let mut leader = Box::pin(authorize_owner(&authorizer, &leader_user, &effects));

    assert!(poll_once(leader.as_mut()).is_pending());
    assert_eq!(effects.calls.load(Ordering::SeqCst), 1);
    // repeatedly replace and cancel followers while the provider never settles
    for _ in 0..256 {
        let mut follower = Box::pin(authorize_owner(&authorizer, &follower_user, &effects));
        let first_probe = Arc::new(WakeProbe::default());
        let first_waker = Waker::from(Arc::clone(&first_probe));
        assert!(poll_with(follower.as_mut(), &first_waker).is_pending());
        assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 1);
        drop(first_waker);
        assert_eq!(Arc::strong_count(&first_probe), 2);

        let replacement_probe = Arc::new(WakeProbe::default());
        let replacement_waker = Waker::from(Arc::clone(&replacement_probe));
        assert!(poll_with(follower.as_mut(), &replacement_waker).is_pending());
        assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 1);
        assert_eq!(Arc::strong_count(&first_probe), 1);
        drop(replacement_waker);
        assert_eq!(Arc::strong_count(&replacement_probe), 2);

        drop(follower);
        assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 0);
        assert_eq!(Arc::strong_count(&replacement_probe), 1);
    }
    assert_eq!(effects.calls.load(Ordering::SeqCst), 1);
    drop(leader);
    assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 0);
}

#[test]
fn exposes_exact_error_response_metadata() {
    let authorizer = OwnerAuthorizer::new();
    let effects = FixtureEffects::new(1_000, vec![identity_result("other").unwrap()], vec![]);
    let user = verified_user("auth0|owner", Some("validated-owner-token"));

    let OwnerRouteDecision::Respond(response) =
        settle(authorize_owner(&authorizer, &user, &effects))
    else {
        panic!("expected owner denial response");
    };
    assert_eq!(response.status, 403);
    assert_eq!(response.content_type, "application/json; charset=utf-8");
    assert_eq!(
        response.body,
        br#"{"error":"Administrator access required"}"#
    );
}

#[test]
fn verified_user_proof_can_enter_a_subject_scoped_service() {
    let user = verified_user("auth0|owner", None);
    assert_eq!(user.into_subject(), "auth0|owner");
}
