//! Direct owner user-data deletion parity and effect-isolation tests.

use super::*;
use crate::{
    http::{
        admin_typed_confirmation::{
            AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
        },
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
    },
    persistence::account_deletion_service::{
        AccountDeletionComplete, AccountDeletionError, AccountDeletionMode,
        tests::{Fixture, State},
    },
};
use std::{
    future::{Future, ready},
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const OWNER_SUBJECT: &str = "auth0|owner";
const ROUTE_SUBJECT: &str = "auth0|target";
const DIRECT_SUBJECT: &str = "fixture-subject";
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// Poll only closed fixture futures to their bounded terminal.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // account-deletion cleanup deliberately settles its three receipts across polls
    for _ in 0..128 {
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("closed admin user-data deletion fixture remained pending")
}

struct ProofEffects {
    state: &'static str,
}

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    /// Produce only test claims admitted through the real required-auth boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        _request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        // preserve a delivered verifier failure as a pre-route failure
        if self.state == "validation-error" {
            return ready(Err("private verifier failure"));
        }
        let subject = (self.state != "subjectless").then(|| OWNER_SUBJECT.into());
        ready(Ok(ValidatedJwt {
            subject,
            issued_at_seconds: Some(1_800_000_000.0),
            access_token: Some("owner-token"),
        }))
    }

    /// Preserve revoked and failed watermark outcomes before route dispatch.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, OWNER_SUBJECT);
        assert_eq!(issued_at_seconds, 1_800_000_000.0);
        ready(match self.state {
            "revocation-error" => Err("private watermark failure"),
            "revoked" => Ok(true),
            _ => Ok(false),
        })
    }
}

/// Obtain one unforgeable verified-user proof.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "DELETE",
            request_url: "https://fixture.invalid/api/admin/users/auth0%7Ctarget",
        },
        &mut ProofEffects { state: "owner" },
    ))
    .expect("verified fixture");
    let AuthDecision::User(user) = decision else {
        panic!("fixture did not produce a verified user")
    };
    user
}

struct ConfirmationEffects {
    state: &'static str,
}

impl OwnerIdentityEffects for ConfirmationEffects {
    type Error = &'static str;

    /// Use one stable positive-cache clock.
    fn now_ms(&self) -> u64 {
        1_800_000_000_000
    }

    /// Select exact owner, non-owner, or unavailable user-info behavior.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        ready(match self.state {
            "identity-unavailable" => Err("private user-info failure"),
            "non-owner" => Ok(OwnerIdentity {
                email: Some("not-owner@example.com".into()),
                subject: OWNER_SUBJECT.into(),
            }),
            _ => Ok(OwnerIdentity {
                email: Some("anstosa@gmail.com".into()),
                subject: OWNER_SUBJECT.into(),
            }),
        })
    }

    /// Preserve the unavailable compatibility lookup only for that scenario.
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        assert_eq!(subject, OWNER_SUBJECT);
        ready(match self.state {
            "identity-unavailable" => Err("private management failure"),
            _ => Ok(Some("anstosa@gmail.com".into())),
        })
    }
}

impl AdminConfirmationComparison for ConfirmationEffects {
    /// Stand in for the already accepted timing-safe adapter's equality result.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        provided == expected
    }
}

struct DeletionEffects {
    outcome: AdminUserDataDeleteEffectOutcome,
    trace: Mutex<Vec<String>>,
}

impl AdminUserDataDeleteEffects for DeletionEffects {
    /// Record only the route-selected subject and return the selected terminal.
    fn delete_owner_user_data(
        &self,
        subject: String,
    ) -> impl Future<Output = AdminUserDataDeleteEffectOutcome> + Send {
        self.trace
            .lock()
            .expect("admin delete trace")
            .push(format!("delete:{subject}"));
        ready(self.outcome)
    }
}

/// Construct one ordered raw confirmation object.
fn body(
    action: &str,
    target: &str,
    confirmation: Option<&str>,
    body_subject: Option<&str>,
) -> AdminTypedConfirmationBody {
    let mut entries = vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String(action.into()),
        ),
        (
            "target".into(),
            AdminConfirmationJsonValue::String(target.into()),
        ),
    ];
    // retain optional attacker-controlled body data without making it authoritative
    if let Some(body_subject) = body_subject {
        entries.push((
            "subject".into(),
            AdminConfirmationJsonValue::String(body_subject.into()),
        ));
    }
    // omit the phrase entirely for the malformed-body source case
    if let Some(confirmation) = confirmation {
        entries.push((
            "confirmation".into(),
            AdminConfirmationJsonValue::String(confirmation.into()),
        ));
    }
    AdminTypedConfirmationBody::Object(entries)
}

/// Convert one response into the complete cross-language observation row.
fn observation(
    name: &str,
    response: &AdminUserDataDeleteResponse,
    effects: &DeletionEffects,
) -> String {
    let (envelope, body) = match response.envelope {
        AdminUserDataDeleteApiEnvelope::Route { wsf_status, body } => {
            assert_eq!(wsf_status, STATUS);
            let value = match body {
                AdminUserDataDeleteResponseBody::Complete(complete) => {
                    format!("{}:{}", complete.auth0_identity(), complete.status())
                }
                AdminUserDataDeleteResponseBody::Error(error) => error.value().into(),
            };
            ("route", value)
        }
        AdminUserDataDeleteApiEnvelope::ErrorHandler { body, wsf_status } => {
            assert_eq!(wsf_status, STATUS);
            let AdminUserDataDeleteResponseBody::Error(error) = body else {
                panic!("error handler returned success")
            };
            ("error-handler", error.value().into())
        }
    };
    let trace = effects.trace.lock().expect("admin delete trace").join(",");
    let mut line = format!(
        "ADMIN_USER_DATA_DELETE\t{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{envelope}\t{body}\t{}",
        response.metadata.status,
        response.metadata.cache_control,
        response.metadata.cdn_cache_control,
        response.metadata.surrogate_control,
        response.metadata.content_type,
        response.metadata.x_robots_tag.unwrap_or("-"),
        if trace.is_empty() { "-" } else { &trace },
    );
    // compare exact buffered success and ordinary storage-failure responses
    if matches!(name, "success" | "sql-error") {
        use crate::http::{buffered_response::ContentLengthPlan, freshness::Freshness};
        use std::fmt::Write as _;
        let wire = crate::api::admin_user_data_delete_wire::encode_admin_user_data_delete_response(
            response,
        )
        .unwrap();
        let plan = wire.plan_delete(Freshness::default());
        let ContentLengthPlan::Set(length) = plan.content_length else {
            panic!("expected JSON length");
        };
        write!(&mut line, "\t{length}\t{}\t", plan.etag.as_deref().unwrap()).unwrap();
        // preserve every transmitted byte in the cross-language fixture
        for byte in plan.body.unwrap_or_default() {
            write!(&mut line, "{byte:02x}").unwrap();
        }
    }
    line
}

/// Match every actual owner, confirmation, route, and terminal-handler branch.
#[test]
fn exact_delete_route_cases() {
    let canonical_target = format!("user:{ROUTE_SUBJECT}");
    let canonical_phrase = format!("CONFIRM delete-user-data {canonical_target}");
    let cases = [
        (
            "non-owner",
            "non-owner",
            body(
                "delete-user-data",
                &canonical_target,
                Some(&canonical_phrase),
                None,
            ),
            AdminUserDataDeleteEffectOutcome::Complete(AccountIdentityDeletion::NotAttempted),
        ),
        (
            "identity-unavailable",
            "identity-unavailable",
            body(
                "delete-user-data",
                &canonical_target,
                Some(&canonical_phrase),
                None,
            ),
            AdminUserDataDeleteEffectOutcome::Complete(AccountIdentityDeletion::NotAttempted),
        ),
        (
            "missing-confirmation",
            "owner",
            body("delete-user-data", &canonical_target, None, None),
            AdminUserDataDeleteEffectOutcome::Complete(AccountIdentityDeletion::NotAttempted),
        ),
        (
            "wrong-action",
            "owner",
            body(
                "force-sign-out",
                &canonical_target,
                Some(&canonical_phrase),
                None,
            ),
            AdminUserDataDeleteEffectOutcome::Complete(AccountIdentityDeletion::NotAttempted),
        ),
        (
            "wrong-target",
            "owner",
            body(
                "delete-user-data",
                "user:auth0|attacker",
                Some("CONFIRM delete-user-data user:auth0|attacker"),
                None,
            ),
            AdminUserDataDeleteEffectOutcome::Complete(AccountIdentityDeletion::NotAttempted),
        ),
        (
            "wrong-phrase",
            "owner",
            body(
                "delete-user-data",
                &canonical_target,
                Some("CONFIRM delete-user-data user:auth0|attacker"),
                None,
            ),
            AdminUserDataDeleteEffectOutcome::Complete(AccountIdentityDeletion::NotAttempted),
        ),
        (
            "success",
            "owner",
            body(
                "delete-user-data",
                &canonical_target,
                Some(&canonical_phrase),
                None,
            ),
            AdminUserDataDeleteEffectOutcome::Complete(AccountIdentityDeletion::NotAttempted),
        ),
        (
            "malicious-body-subject",
            "owner",
            body(
                "delete-user-data",
                &canonical_target,
                Some(&canonical_phrase),
                Some("auth0|attacker"),
            ),
            AdminUserDataDeleteEffectOutcome::Complete(AccountIdentityDeletion::NotAttempted),
        ),
        (
            "sql-error",
            "owner",
            body(
                "delete-user-data",
                &canonical_target,
                Some(&canonical_phrase),
                None,
            ),
            AdminUserDataDeleteEffectOutcome::Failed,
        ),
    ];
    // isolate owner cache and effect state for every source scenario
    for (name, identity, body, outcome) in cases {
        let effects = DeletionEffects {
            outcome,
            trace: Mutex::new(Vec::new()),
        };
        let response = settle(handle_delete_admin_user_data(
            &OwnerAuthorizer::new(),
            &verified_user(),
            ROUTE_SUBJECT,
            body,
            STATUS,
            &ConfirmationEffects { state: identity },
            &effects,
        ));
        println!("{}", observation(name, &response, &effects));
    }
}

/// Required-auth failures cannot dispatch the route or materialize deletion work.
#[test]
fn required_auth_failures_have_no_effect() {
    let effects = DeletionEffects {
        outcome: AdminUserDataDeleteEffectOutcome::Complete(AccountIdentityDeletion::NotAttempted),
        trace: Mutex::new(Vec::new()),
    };
    // exercise every required-auth refusal before a verified user exists
    for state in [
        "subjectless",
        "revoked",
        "validation-error",
        "revocation-error",
    ] {
        let result = settle(authorize(
            AuthMode::Required,
            AuthInput {
                authorization: Some("Bearer fixture"),
                dpop_proof: None,
                query_access_token: None,
                body_access_token: None,
                form_encoded: false,
                method: "DELETE",
                request_url: "https://fixture.invalid/api/admin/users/auth0%7Ctarget",
            },
            &mut ProofEffects { state },
        ));
        assert!(!matches!(result, Ok(AuthDecision::User(_))));
    }
    assert!(effects.trace.lock().expect("admin delete trace").is_empty());
}

type DirectResult =
    Result<AccountDeletionComplete, AccountDeletionError<&'static str, &'static str>>;

struct DirectTerminal(Arc<Mutex<Vec<AccountIdentityDeletion>>>);

impl super::super::account_deletion_effects::AccountDeletionTerminalSink<&'static str, &'static str>
    for DirectTerminal
{
    /// Retain the actual application terminal independently of its response mapping.
    fn retain_terminal(&mut self, result: &DirectResult) {
        self.0.lock().expect("terminal trace").push(match result {
            Ok(complete) => complete.identity,
            Err(error) => error.identity,
        });
    }
}

struct DirectOwner {
    fixture: Fixture,
    terminals: Arc<Mutex<Vec<AccountIdentityDeletion>>>,
}

impl AccountDeletionTaskOwner for DirectOwner {
    type Database = Fixture;
    type Identity = Fixture;
    type Receipt = Pin<Box<dyn Future<Output = DirectResult> + Send>>;
    type TerminalSink = DirectTerminal;

    /// Bind terminal evidence to the exact route subject and data-only mode.
    fn terminal_sink(&self, subject: &str, mode: AccountDeletionMode) -> Self::TerminalSink {
        assert_eq!(subject, DIRECT_SUBJECT);
        assert_eq!(mode, AccountDeletionMode::OwnerDataOnly);
        DirectTerminal(Arc::clone(&self.terminals))
    }

    /// Return the closed actual transaction fixture.
    fn database(&self) -> Self::Database {
        self.fixture.clone()
    }

    /// Return the closed identity fixture, which data-only mode must not invoke.
    fn identity(&self) -> Self::Identity {
        self.fixture.clone()
    }

    /// Use the accepted source default revocation lifetime.
    fn configured_lifetime_seconds(&self) -> Option<String> {
        None
    }

    /// Transfer the actual operation into one independently typed receipt.
    fn issue(
        &self,
        operation: impl Future<Output = DirectResult> + Send + 'static,
    ) -> Self::Receipt {
        Box::pin(operation)
    }
}

/// The direct application adapter commits data-only work and never calls Auth0 deletion.
#[test]
fn actual_application_adapter_retains_auth0() {
    let fixture = Fixture::new(State::default());
    let terminals = Arc::new(Mutex::new(Vec::new()));
    let application = AccountDeletionApplication::new(DirectOwner {
        fixture: fixture.clone(),
        terminals: Arc::clone(&terminals),
    });
    let target = format!("user:{DIRECT_SUBJECT}");
    let phrase = format!("CONFIRM delete-user-data {target}");
    let response = settle(
        crate::api::admin_user_data_delete_wire::delete_admin_user_data_wire(
            &OwnerAuthorizer::new(),
            &verified_user(),
            DIRECT_SUBJECT,
            body("delete-user-data", &target, Some(&phrase), None),
            || {
                // the retained transaction terminal must precede final status sampling
                assert_eq!(
                    *terminals.lock().unwrap(),
                    [AccountIdentityDeletion::NotAttempted]
                );
                STATUS
            },
            &ConfirmationEffects { state: "owner" },
            &application,
        ),
    )
    .unwrap();
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.representation(), br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"auth0Identity":"retained","status":"complete"}}"#);
    assert_eq!(
        *terminals.lock().expect("terminal trace"),
        [AccountIdentityDeletion::NotAttempted]
    );
    let state = fixture.0.lock().expect("account deletion state");
    assert!(!state.trace.iter().any(|value| value == "delete-auth0"));
    assert_eq!(state.trace.last().map(String::as_str), Some("commit"));
}

/// Any identity-attempting terminal is rejected instead of claiming Auth0 retention.
#[test]
fn identity_attempt_is_a_generic_failure() {
    let effects = DeletionEffects {
        outcome: AdminUserDataDeleteEffectOutcome::Complete(AccountIdentityDeletion::Complete),
        trace: Mutex::new(Vec::new()),
    };
    let target = format!("user:{ROUTE_SUBJECT}");
    let phrase = format!("CONFIRM delete-user-data {target}");
    let response = settle(handle_delete_admin_user_data(
        &OwnerAuthorizer::new(),
        &verified_user(),
        ROUTE_SUBJECT,
        body("delete-user-data", &target, Some(&phrase), None),
        STATUS,
        &ConfirmationEffects { state: "owner" },
        &effects,
    ));
    assert_eq!(response.metadata.status, 500);
    assert!(matches!(
        response.envelope,
        AdminUserDataDeleteApiEnvelope::ErrorHandler {
            body: AdminUserDataDeleteResponseBody::Error(
                AdminUserDataDeleteErrorBody::InternalError
            ),
            ..
        }
    ));
}
