//! direct owner-first typed-confirmation tests with explicit comparison ports

#![forbid(unsafe_code)]

#[path = "application_auth.rs"]
pub mod application_auth;
#[path = "application_owner.rs"]
pub mod application_owner;

#[path = "../contract/generated_admin.rs"]
pub mod generated_admin;

pub mod contract {
    pub use crate::generated_admin;
}

pub mod admin_typed_confirmation;

use admin_typed_confirmation::{
    AdminConfirmationAction, AdminConfirmationComparison, AdminConfirmationJsonValue,
    AdminTypedConfirmationBody, AdminTypedConfirmationDecision, AdminTypedConfirmationEffects,
    AdminTypedConfirmationErrorBody, require_admin_typed_confirmation,
};
use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt, authorize,
};
use application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects};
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

    /// mint a subject only through the real application-auth boundary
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
            request_url: "https://fixture.invalid/api/admin/__test/confirmed-safe-action",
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

struct FixtureEffects {
    identity: &'static str,
    target: Result<Option<&'static str>, &'static str>,
    trace: Mutex<Vec<&'static str>>,
}

impl FixtureEffects {
    /// build one isolated identity and trusted-target fixture
    fn new(identity: &'static str, target: Result<Option<&'static str>, &'static str>) -> Self {
        Self {
            identity,
            target,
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
            .expect("confirmation trace poisoned")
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
            state => panic!("unknown identity fixture {state}"),
        })
    }

    /// keep fallback unreachable after an authoritative fixture identity
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        panic!("unexpected owner compatibility fallback");
        #[allow(unreachable_code)]
        ready(Err("unreachable"))
    }
}

impl AdminConfirmationComparison for FixtureEffects {
    /// observe comparison admission using only nonsecret fixture bytes
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        assert_eq!(provided.len(), expected.len());
        self.trace
            .lock()
            .expect("confirmation trace poisoned")
            .push("timing-safe-equal");
        provided == expected
    }
}

impl AdminTypedConfirmationEffects for FixtureEffects {
    type TargetError = &'static str;

    /// resolve only the route-owned target and never inspect the body
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        self.trace
            .lock()
            .expect("confirmation trace poisoned")
            .push("trusted-target");
        self.target.map(|target| target.map(Into::into))
    }
}

/// construct an ordered body with arbitrary fields around the secret phrase
fn body(action: &str, target: &str, confirmation: String) -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![
        (
            "before".into(),
            AdminConfirmationJsonValue::Array(vec![AdminConfirmationJsonValue::Bool(true)]),
        ),
        (
            "action".into(),
            AdminConfirmationJsonValue::String(action.into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(confirmation),
        ),
        (
            "target".into(),
            AdminConfirmationJsonValue::String(target.into()),
        ),
        ("after".into(), AdminConfirmationJsonValue::Number(7.0)),
    ])
}

/// build the canonical phrase without sharing implementation with the boundary
fn phrase() -> String {
    "CONFIRM test-safe-mutation fixture:confirmation".into()
}

#[test]
fn owner_success_removes_phrase_and_preserves_order_and_trusted_metadata() {
    let effects = FixtureEffects::new("owner", Ok(Some("fixture:confirmation")));
    let authorizer = OwnerAuthorizer::new();
    let decision = settle(require_admin_typed_confirmation(
        &authorizer,
        &verified_user("auth0|owner"),
        AdminConfirmationAction::TestSafeMutation,
        body("test-safe-mutation", "fixture:confirmation", phrase()),
        &effects,
    ));
    let AdminTypedConfirmationDecision::Continue(verified) = decision else {
        panic!("expected verified confirmation");
    };
    assert_eq!(
        verified.confirmation.action(),
        AdminConfirmationAction::TestSafeMutation
    );
    assert_eq!(verified.confirmation.target(), "fixture:confirmation");
    assert_eq!(
        verified
            .body
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        ["before", "action", "target", "after"]
    );
    assert!(!verified.body.iter().any(|(key, _)| key == "confirmation"));
    assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 0);
    assert_eq!(
        *effects.trace.lock().expect("confirmation trace poisoned"),
        ["user-info", "trusted-target", "timing-safe-equal"]
    );
}

#[test]
fn phrase_uses_exact_nfkc_and_javascript_whitespace_projection() {
    let effects = FixtureEffects::new("owner", Ok(Some("fixture:confirmation")));
    let compatible = "　ＣＯＮＦＩＲＭ　test-safe-mutation\tfixture:confirmation\n";
    assert!(matches!(
        settle(require_admin_typed_confirmation(
            &OwnerAuthorizer::new(),
            &verified_user("auth0|owner"),
            AdminConfirmationAction::TestSafeMutation,
            body(
                "test-safe-mutation",
                "fixture:confirmation",
                compatible.into()
            ),
            &effects,
        )),
        AdminTypedConfirmationDecision::Continue(_)
    ));
}

#[test]
fn wrong_action_target_and_phrase_fail_before_timing_comparison_when_possible() {
    for (action, target, confirmation) in [
        ("delete-user-data", "fixture:confirmation", phrase()),
        ("test-safe-mutation", "fixture:other", phrase()),
        ("test-safe-mutation", "fixture:confirmation", "wrong".into()),
    ] {
        let effects = FixtureEffects::new("owner", Ok(Some("fixture:confirmation")));
        let decision = settle(require_admin_typed_confirmation(
            &OwnerAuthorizer::new(),
            &verified_user("auth0|owner"),
            AdminConfirmationAction::TestSafeMutation,
            body(action, target, confirmation),
            &effects,
        ));
        let AdminTypedConfirmationDecision::Respond(error) = decision else {
            panic!("expected invalid confirmation");
        };
        assert_eq!(error.status, 400);
        assert_eq!(
            error.body,
            AdminTypedConfirmationErrorBody::InvalidTypedConfirmation
        );
    }
}

#[test]
fn malformed_or_overlong_payload_and_noncanonical_trusted_target_fail_closed() {
    let overlong = "😀".repeat(151);
    for (target, request) in [
        (
            Some("fixture:confirmation"),
            body("test-safe-mutation", "fixture:confirmation", overlong),
        ),
        (
            Some(" fixture:confirmation"),
            body("test-safe-mutation", "fixture:confirmation", phrase()),
        ),
        (
            Some("Fixture:confirmation"),
            body("test-safe-mutation", "fixture:confirmation", phrase()),
        ),
        (
            Some("fixture:bad space"),
            body("test-safe-mutation", "fixture:confirmation", phrase()),
        ),
        (
            None,
            body("test-safe-mutation", "fixture:confirmation", phrase()),
        ),
    ] {
        let effects = FixtureEffects::new("owner", Ok(target));
        assert!(matches!(
            settle(require_admin_typed_confirmation(
                &OwnerAuthorizer::new(),
                &verified_user("auth0|owner"),
                AdminConfirmationAction::TestSafeMutation,
                request,
                &effects,
            )),
            AdminTypedConfirmationDecision::Respond(error) if error.status == 400
        ));
    }
}

/// Apply the UTF-16 limit before normalization, not a UTF-8 or normalized limit.
#[test]
fn compatibility_whitespace_respects_the_exact_input_cap() {
    let canonical = phrase();
    for (utf16_len, allowed) in [(300, true), (301, false)] {
        let padded = "\u{a0}".repeat(utf16_len - canonical.len()) + &canonical;
        assert_eq!(padded.encode_utf16().count(), utf16_len);
        assert!(padded.len() > 300);
        let effects = FixtureEffects::new("owner", Ok(Some("fixture:confirmation")));
        let decision = settle(require_admin_typed_confirmation(
            &OwnerAuthorizer::new(),
            &verified_user("auth0|owner"),
            AdminConfirmationAction::TestSafeMutation,
            body("test-safe-mutation", "fixture:confirmation", padded),
            &effects,
        ));
        assert_eq!(
            matches!(decision, AdminTypedConfirmationDecision::Continue(_)),
            allowed
        );
        // retain proof that an overlong body never reaches the comparison port
        assert_eq!(
            effects.trace.lock().unwrap().contains(&"timing-safe-equal"),
            allowed
        );
    }
}

/// Reject broken parser projections rather than keeping any duplicate phrase.
#[test]
fn duplicate_required_fields_never_reach_comparison() {
    let effects = FixtureEffects::new("owner", Ok(Some("fixture:confirmation")));
    let AdminTypedConfirmationBody::Object(mut entries) =
        body("test-safe-mutation", "fixture:confirmation", phrase())
    else {
        panic!("fixture must produce an object");
    };
    entries.push((
        "confirmation".into(),
        AdminConfirmationJsonValue::String(phrase()),
    ));
    let decision = settle(require_admin_typed_confirmation(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        AdminConfirmationAction::TestSafeMutation,
        AdminTypedConfirmationBody::Object(entries),
        &effects,
    ));
    assert!(matches!(
        decision,
        AdminTypedConfirmationDecision::Respond(error) if error.status == 400
    ));
    assert_eq!(
        *effects.trace.lock().unwrap(),
        ["user-info", "trusted-target"]
    );
}

#[test]
fn owner_gate_precedes_trusted_lookup_and_target_errors_remain_private() {
    let non_owner = FixtureEffects::new("other", Ok(Some("fixture:confirmation")));
    let decision = settle(require_admin_typed_confirmation(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|other"),
        AdminConfirmationAction::TestSafeMutation,
        body("test-safe-mutation", "fixture:confirmation", phrase()),
        &non_owner,
    ));
    assert!(matches!(
        decision,
        AdminTypedConfirmationDecision::Respond(error)
            if error.status == 403
                && error.body == AdminTypedConfirmationErrorBody::AdministratorAccessRequired
    ));
    assert_eq!(
        *non_owner.trace.lock().expect("confirmation trace poisoned"),
        ["user-info"]
    );

    let failed_target = FixtureEffects::new("owner", Err("private lookup path"));
    let decision = settle(require_admin_typed_confirmation(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        AdminConfirmationAction::TestSafeMutation,
        body("test-safe-mutation", "fixture:confirmation", phrase()),
        &failed_target,
    ));
    assert!(matches!(
        decision,
        AdminTypedConfirmationDecision::Respond(error)
            if error.status == 500
                && error.body == AdminTypedConfirmationErrorBody::InternalError
    ));
}

// prove middleware exports the one canonical generated action type
#[test]
fn typed_confirmation_action_is_canonical() {
    let action: generated_admin::AdminConfirmationAction =
        AdminConfirmationAction::TestSafeMutation;
    assert_eq!(
        action,
        generated_admin::AdminConfirmationAction::TestSafeMutation
    );
}
