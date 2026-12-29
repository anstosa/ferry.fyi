use super::*;
use crate::http::{
    admin_typed_confirmation::{AdminConfirmationJsonValue, AdminTypedConfirmationBody},
    application_auth::{AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize},
    application_revocation::RevocationWatermark,
    buffered_response::ContentLengthPlan,
};
use std::{
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const NOW_MS: i64 = 1_795_608_000_000;
const OWNER_SUBJECT: &str = "auth0|owner";
const ROUTE_SUBJECT: &str = "auth0|target";

/// poll only inert fixture futures that intentionally settle immediately
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending force-sign-out fixture"),
    }
}

struct ProofEffects;

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    /// mint one owner subject only through the actual required-auth boundary
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        ready(Ok(ValidatedJwt {
            subject: Some(OWNER_SUBJECT.to_owned()),
            issued_at_seconds: Some(100.0),
            access_token: Some("owner-token"),
        }))
    }

    /// retain the inert owner proof as non-revoked
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, OWNER_SUBJECT);
        assert_eq!(issued_at_seconds, 100.0);
        ready(Ok(false))
    }
}

/// obtain one unforgeable owner proof
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://fixture.invalid/api/admin/users/auth0%7Ctarget/force-sign-out",
        },
        &mut ProofEffects,
    ))
    .expect("verified fixture");
    match decision {
        AuthDecision::User(user) => user,
        _ => panic!("fixture did not produce an owner"),
    }
}

struct ConfirmationEffects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl OwnerIdentityEffects for ConfirmationEffects {
    type Error = &'static str;

    /// use one stable owner-cache clock
    fn now_ms(&self) -> u64 {
        1_800_000_000_000
    }

    /// resolve the inert access token to the fixed owner
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace.lock().expect("trace poisoned").push("owner");
        ready(Ok(OwnerIdentity {
            email: Some("ANSTOSA@gmail.com".to_owned()),
            subject: OWNER_SUBJECT.to_owned(),
        }))
    }

    /// keep the compatibility lookup unreachable
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err("unreachable compatibility lookup"))
    }
}

impl AdminConfirmationComparison for ConfirmationEffects {
    /// compare every equal-length byte and record the confirmation boundary
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().expect("trace poisoned").push("confirm");
        let mut difference = 0_u8;
        // retain fixed byte work for the accepted phrase
        for (left, right) in provided.iter().zip(expected) {
            difference |= left ^ right;
        }
        difference == 0 && provided.len() == expected.len()
    }
}

#[derive(Default)]
struct TransactionState {
    commit_failure: bool,
    lock_failure: bool,
    rollback_failure: bool,
    trace: Vec<&'static str>,
    upsert_failure: bool,
}

#[derive(Clone)]
struct TransactionFixture(Arc<Mutex<TransactionState>>);

impl RevocationIdentityEffects for TransactionFixture {
    type Error = &'static str;

    /// derive one synthetic digest without any secret or credential
    fn subject_digest(&mut self, subject: &str) -> Result<Option<[u8; 32]>, Self::Error> {
        assert_eq!(subject, ROUTE_SUBJECT);
        self.0.lock().expect("state poisoned").trace.push("digest");
        Ok(Some([0x12; 32]))
    }
}

impl RevocationWriteEffects for TransactionFixture {
    /// retain the actual shared watermark only inside the caller transaction
    fn upsert(
        &mut self,
        digest: [u8; 32],
        watermark: RevocationWatermark,
        scope: RevocationWriteScope,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(digest, [0x12; 32]);
        assert_eq!(scope, RevocationWriteScope::CallerTransaction);
        assert_eq!(
            watermark,
            RevocationWatermark {
                expires_at_ms: NOW_MS + 86_400_000,
                revoked_after_ms: NOW_MS,
            }
        );
        let mut state = self.0.lock().expect("state poisoned");
        state.trace.push("upsert");
        // expose only the configured inert write result
        ready(if state.upsert_failure {
            Err("upsert")
        } else {
            Ok(())
        })
    }
}

impl AdminForceSignOutTransaction for TransactionFixture {
    /// record detachment before publishing the watermark
    fn detach_notification_installations(&mut self, subject: &str) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert!(!subject.is_empty());
        self.0.lock().expect("state poisoned").trace.push("detach");
        ready(Ok(()))
    }

    /// acquire the exact signed advisory keys for the synthetic digest
    fn acquire_subject_authorization_lock(
        &mut self,
        first_key: i32,
        second_key: i32,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(first_key, 0x12121212);
        assert_eq!(second_key, 0x12121212);
        let mut state = self.0.lock().expect("state poisoned");
        state.trace.push("lock");
        // expose only the configured inert lock result
        ready(if state.lock_failure {
            Err("lock")
        } else {
            Ok(())
        })
    }

    /// record one unambiguous commit
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().expect("state poisoned");
        state.trace.push("commit");
        // expose only the configured inert commit result
        ready(if state.commit_failure {
            Err("commit")
        } else {
            Ok(())
        })
    }

    /// record one pre-commit rollback
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().expect("state poisoned");
        state.trace.push("rollback");
        // expose only the configured inert rollback result
        ready(if state.rollback_failure {
            Err("rollback")
        } else {
            Ok(())
        })
    }

    /// retire one ambiguous commit without an unsafe rollback
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0
            .lock()
            .expect("state poisoned")
            .trace
            .push("discard-commit");
        ready(Ok(()))
    }

    /// retire one unusable transaction after rollback failure
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0
            .lock()
            .expect("state poisoned")
            .trace
            .push("discard-rollback");
        ready(Ok(()))
    }
}

struct DatabaseFixture(Arc<Mutex<TransactionState>>);

impl AdminForceSignOutDatabase for DatabaseFixture {
    type Error = &'static str;
    type Transaction = TransactionFixture;

    /// begin one inert managed transaction
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.0.lock().expect("state poisoned").trace.push("begin");
        ready(Ok(TransactionFixture(Arc::clone(&self.0))))
    }
}

struct Auth0Fixture {
    result: AdminAuth0RevocationResult,
    state: Arc<Mutex<TransactionState>>,
}

impl AdminForceSignOutAuth0Effects for Auth0Fixture {
    /// return one typed provider capability only after observed commit
    fn revoke_auth0_user_credentials<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = AdminAuth0RevocationResult> + Send + 'effect {
        assert_eq!(subject, ROUTE_SUBJECT);
        let mut state = self.state.lock().expect("state poisoned");
        assert_eq!(state.trace.last(), Some(&"commit"));
        state.trace.push("auth0");
        ready(self.result)
    }
}

struct StatusFixture(Arc<Mutex<TransactionState>>);

impl AdminForceSignOutStatusPort for StatusFixture {
    /// sample final WSF status after all admitted effects settle
    fn wsf_status(&mut self) -> WsfStatus {
        self.0.lock().expect("state poisoned").trace.push("status");
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// build one exact route-owned typed confirmation body
fn body(valid: bool) -> AdminTypedConfirmationBody {
    let target = format!("user:{ROUTE_SUBJECT}");
    // vary only the phrase while retaining trusted action and target fields
    let phrase = if valid {
        format!("CONFIRM force-sign-out {target}")
    } else {
        "invalid phrase".to_owned()
    };
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".to_owned(),
            AdminConfirmationJsonValue::String("force-sign-out".to_owned()),
        ),
        (
            "confirmation".to_owned(),
            AdminConfirmationJsonValue::String(phrase),
        ),
        (
            "target".to_owned(),
            AdminConfirmationJsonValue::String(target),
        ),
    ])
}

/// execute one inert confirmed request with the selected Auth0 capability result
fn execute(
    state: Arc<Mutex<TransactionState>>,
    auth0_result: AdminAuth0RevocationResult,
) -> AdminForceSignOutWireResponse {
    settle(force_sign_out_admin_user(
        &OwnerAuthorizer::new(),
        &verified_user(),
        AdminForceSignOutRequest {
            subject: ROUTE_SUBJECT,
            body: body(true),
            now_ms: NOW_MS,
            configured_lifetime_seconds: None,
        },
        &ConfirmationEffects {
            trace: Arc::new(Mutex::new(Vec::new())),
        },
        &mut DatabaseFixture(Arc::clone(&state)),
        &mut Auth0Fixture {
            result: auth0_result,
            state: Arc::clone(&state),
        },
        &mut StatusFixture(state),
    ))
    .expect("force-sign-out wire")
}

/// decode one retained response as UTF-8
fn wire(response: &AdminForceSignOutWireResponse) -> &str {
    std::str::from_utf8(response.representation()).expect("UTF-8 force-sign-out response")
}

/// preserve exact complete response bytes after application commit
#[test]
fn complete_response_follows_committed_application_revocation() {
    let state = Arc::new(Mutex::new(TransactionState::default()));
    let response = execute(
        Arc::clone(&state),
        AdminAuth0RevocationResult {
            device_credentials: AdminAuth0RevocationCapability::Complete,
            sessions: AdminAuth0RevocationCapability::Complete,
        },
    );
    assert_eq!(response.metadata().status, 200);
    assert_eq!(
        wire(&response),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"applicationTokens":{"expiresAt":"2026-11-26T12:00:00.000Z","status":"complete"},"auth0":{"deviceCredentials":"complete","sessions":"complete","status":"complete"},"status":"complete"}}"#
    );
    assert_eq!(
        state.lock().expect("state poisoned").trace,
        [
            "begin", "digest", "lock", "digest", "upsert", "detach", "commit", "auth0", "status"
        ]
    );
}

/// preserve truthful partial Auth0 capabilities without weakening application success
#[test]
fn partial_auth0_response_remains_successful_and_truthful() {
    let state = Arc::new(Mutex::new(TransactionState::default()));
    let response = execute(
        state,
        AdminAuth0RevocationResult {
            device_credentials: AdminAuth0RevocationCapability::Complete,
            sessions: AdminAuth0RevocationCapability::Unavailable,
        },
    );
    assert_eq!(response.metadata().status, 200);
    assert_eq!(
        wire(&response),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"applicationTokens":{"expiresAt":"2026-11-26T12:00:00.000Z","status":"complete"},"auth0":{"deviceCredentials":"complete","sessions":"unavailable","status":"partial"},"status":"partial"}}"#
    );
}

/// never begin external work after an ambiguous application commit
#[test]
fn commit_failure_skips_auth0_and_uses_shared_error_order() {
    let state = Arc::new(Mutex::new(TransactionState {
        commit_failure: true,
        ..TransactionState::default()
    }));
    let response = execute(
        Arc::clone(&state),
        AdminAuth0RevocationResult {
            device_credentials: AdminAuth0RevocationCapability::Complete,
            sessions: AdminAuth0RevocationCapability::Complete,
        },
    );
    assert_eq!(response.metadata().status, 500);
    assert_eq!(
        wire(&response),
        r#"{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#
    );
    assert_eq!(
        state.lock().expect("state poisoned").trace,
        [
            "begin",
            "digest",
            "lock",
            "digest",
            "upsert",
            "detach",
            "commit",
            "discard-commit",
            "status"
        ]
    );
}

/// reject invalid confirmation before opening an application transaction
#[test]
fn invalid_confirmation_stops_before_revocation() {
    let state = Arc::new(Mutex::new(TransactionState::default()));
    let confirmation_trace = Arc::new(Mutex::new(Vec::new()));
    let response = settle(force_sign_out_admin_user(
        &OwnerAuthorizer::new(),
        &verified_user(),
        AdminForceSignOutRequest {
            subject: ROUTE_SUBJECT,
            body: body(false),
            now_ms: NOW_MS,
            configured_lifetime_seconds: None,
        },
        &ConfirmationEffects {
            trace: Arc::clone(&confirmation_trace),
        },
        &mut DatabaseFixture(Arc::clone(&state)),
        &mut Auth0Fixture {
            result: AdminAuth0RevocationResult {
                device_credentials: AdminAuth0RevocationCapability::Complete,
                sessions: AdminAuth0RevocationCapability::Complete,
            },
            state: Arc::clone(&state),
        },
        &mut StatusFixture(Arc::clone(&state)),
    ))
    .expect("invalid confirmation wire");
    assert_eq!(response.metadata().status, 400);
    assert_eq!(
        wire(&response),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"Invalid typed confirmation"}}"#
    );
    assert_eq!(state.lock().expect("state poisoned").trace, ["status"]);
    assert_eq!(
        *confirmation_trace.lock().expect("trace poisoned"),
        ["owner"]
    );
}

/// retain POST representation metadata without conditional-read behavior
#[test]
fn shared_sender_buffers_post_without_revalidation() {
    let response = execute(
        Arc::new(Mutex::new(TransactionState::default())),
        AdminAuth0RevocationResult {
            device_credentials: AdminAuth0RevocationCapability::Complete,
            sessions: AdminAuth0RevocationCapability::Complete,
        },
    );
    let first = response.plan_post(Freshness::default());
    let tag = first.etag.as_deref().expect("generated entity tag");
    let conditional = response.plan_post(Freshness {
        if_none_match: Some(tag),
        ..Freshness::default()
    });
    assert_eq!(conditional.status, 200);
    assert_eq!(conditional.body, Some(response.representation()));
    assert_eq!(
        conditional.content_length,
        ContentLengthPlan::Set(response.representation().len())
    );
}
