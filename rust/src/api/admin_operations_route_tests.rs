//! direct owner operation route tests with inert registry and run ports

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

pub mod admin_operations_route;

use admin_operations_route::{
    AdminOperationName, AdminOperationRunResult, AdminOperationState, AdminOperationStatus,
    AdminOperationsApiEnvelope, AdminOperationsEffects, AdminOperationsErrorBody,
    AdminOperationsResponseBody, handle_get_admin_operations, handle_post_admin_operation_run,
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
            request_url: "https://fixture.invalid/api/admin/operations/wsf-refresh/run",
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

/// build one exact operation state fixture
fn operation_state(operation: AdminOperationName) -> AdminOperationState {
    AdminOperationState {
        can_run: operation.admin_allowed(),
        description: "fixture description".into(),
        ended_at: None,
        error: None,
        lease_expires_at: None,
        last_run_at: None,
        operation,
        result: None,
        started_at: None,
        status: AdminOperationStatus::Idle,
        trigger: "fixture trigger".into(),
    }
}

struct FixtureEffects {
    identity: &'static str,
    list_failure: bool,
    run_failure: bool,
    started: bool,
    run_calls: Mutex<Vec<AdminOperationName>>,
    trace: Mutex<Vec<&'static str>>,
}

impl FixtureEffects {
    /// build one isolated owner and operation fixture
    fn owner() -> Self {
        Self {
            identity: "owner",
            list_failure: false,
            run_failure: false,
            started: true,
            run_calls: Mutex::new(Vec::new()),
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
            .expect("operation trace poisoned")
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
            .expect("operation trace poisoned")
            .push("timing-safe-equal");
        let mut difference = 0_u8;
        // retain a fixed amount of byte work for the accepted fixture
        for (left, right) in provided.iter().zip(expected) {
            difference |= left ^ right;
        }
        difference == 0
    }
}

impl AdminOperationsEffects for FixtureEffects {
    type ServiceError = &'static str;

    /// return exact typed registry states without live storage
    fn operation_states(
        &self,
    ) -> impl Future<Output = Result<Vec<AdminOperationState>, Self::ServiceError>> + Send {
        self.trace
            .lock()
            .expect("operation trace poisoned")
            .push("list");
        ready(if self.list_failure {
            Err("private list failure")
        } else {
            Ok(AdminOperationName::ALL
                .into_iter()
                .map(operation_state)
                .collect())
        })
    }

    /// record one typed run request without invoking a real operation
    fn run_operation(
        &self,
        operation: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        self.trace
            .lock()
            .expect("operation trace poisoned")
            .push("run");
        self.run_calls
            .lock()
            .expect("operation calls poisoned")
            .push(operation);
        ready(if self.run_failure {
            Err("private run failure")
        } else {
            Ok(AdminOperationRunResult {
                operation: operation_state(operation),
                started: self.started,
            })
        })
    }
}

/// build one exact typed-confirmation request body
fn confirmation_body(action: &str, operation: &str) -> AdminTypedConfirmationBody {
    let target = format!("operation:{operation}");
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String(action.into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(format!("CONFIRM {action} {target}")),
        ),
        ("target".into(), AdminConfirmationJsonValue::String(target)),
        (
            "callerMetadata".into(),
            AdminConfirmationJsonValue::String("must-not-cross".into()),
        ),
    ])
}

/// extract one public error from either response envelope
fn error_body(
    response: admin_operations_route::AdminOperationsResponse,
) -> AdminOperationsErrorBody {
    match response.envelope {
        AdminOperationsApiEnvelope::Route {
            body: AdminOperationsResponseBody::Error(error),
            ..
        }
        | AdminOperationsApiEnvelope::ErrorHandler {
            body: AdminOperationsResponseBody::Error(error),
            ..
        } => error,
        _ => panic!("expected operation error response"),
    }
}

#[test]
fn registry_literals_and_allowlist_match_the_current_typescript_source() {
    let expected = [
        "capacity-observation-retention",
        "google-routes-usage-export",
        "camera-line-detection-refresh",
        "openai-camera-line-detection-refresh",
        "clear-wsf-memory-cache",
        "demand-events-refresh",
        "leaderboard-rebuild",
        "fare-catalog-refresh",
        "schedule-refresh",
        "supporter-entitlement-reconcile",
        "supporter-provider-action-window-cleanup",
        "tide-forecast-refresh",
        "weather-forecast-refresh",
        "wsf-daily-refresh",
        "wsf-long-refresh",
        "wsf-refresh",
        "wsf-short-notifying-refresh",
        "wsf-short-refresh",
        "wsf-notifying-refresh",
    ];
    // prove the copied closed vocabulary and insertion order
    for (operation, expected) in AdminOperationName::ALL.into_iter().zip(expected) {
        assert_eq!(operation.as_str(), expected);
        assert_eq!(AdminOperationName::parse(expected), Some(operation));
    }
    assert!(!AdminOperationName::WsfShortNotifyingRefresh.admin_allowed());
    assert!(!AdminOperationName::WsfNotifyingRefresh.admin_allowed());
    assert!(AdminOperationName::CapacityObservationRetention.destructive());
    assert!(AdminOperationName::ClearWsfMemoryCache.destructive());
}

#[test]
fn get_authorizes_before_returning_all_registry_states() {
    let effects = FixtureEffects::owner();
    let authorizer = OwnerAuthorizer::new();
    let response = settle(handle_get_admin_operations(
        &authorizer,
        &verified_user("auth0|owner"),
        || wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.cache_control, "no-store");
    let AdminOperationsApiEnvelope::Route {
        body: AdminOperationsResponseBody::List(list),
        ..
    } = response.envelope
    else {
        panic!("expected operation list response");
    };
    assert_eq!(list.operations.len(), 19);
    assert_eq!(
        *effects.trace.lock().expect("operation trace poisoned"),
        ["user-info", "list"]
    );
    assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 0);
}

#[test]
fn get_blocks_nonowners_before_the_registry_port() {
    let mut effects = FixtureEffects::owner();
    effects.identity = "other";
    let response = settle(handle_get_admin_operations(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|other"),
        || wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 403);
    assert_eq!(
        error_body(response),
        AdminOperationsErrorBody::AdministratorAccessRequired
    );
    assert_eq!(
        *effects.trace.lock().expect("operation trace poisoned"),
        ["user-info"]
    );
}

#[test]
fn get_hides_private_registry_failures() {
    let mut effects = FixtureEffects::owner();
    effects.list_failure = true;
    let response = settle(handle_get_admin_operations(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        || wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 500);
    assert_eq!(
        error_body(response),
        AdminOperationsErrorBody::InternalError
    );
}

#[test]
fn post_confirms_and_runs_one_non_destructive_operation_after_one_owner_lookup() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_operation_run(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "wsf-refresh",
        confirmation_body("run-operation", "wsf-refresh"),
        || wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        *effects.run_calls.lock().expect("operation calls poisoned"),
        [AdminOperationName::WsfRefresh]
    );
    assert_eq!(
        *effects.trace.lock().expect("operation trace poisoned"),
        ["user-info", "timing-safe-equal", "run"]
    );
}

#[test]
fn post_uses_clear_cache_for_each_destructive_allowlist_entry() {
    // exercise both and only current destructive entries
    for operation in ["capacity-observation-retention", "clear-wsf-memory-cache"] {
        let effects = FixtureEffects::owner();
        let response = settle(handle_post_admin_operation_run(
            &OwnerAuthorizer::new(),
            &verified_user("auth0|owner"),
            operation,
            confirmation_body("clear-cache", operation),
            || wsf_status(),
            &effects,
        ));
        assert_eq!(response.metadata.status, 200);
        assert_eq!(
            effects
                .run_calls
                .lock()
                .expect("operation calls poisoned")
                .len(),
            1
        );
    }
}

#[test]
fn post_returns_conflict_when_the_lease_does_not_start() {
    let mut effects = FixtureEffects::owner();
    effects.started = false;
    let response = settle(handle_post_admin_operation_run(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "wsf-refresh",
        confirmation_body("run-operation", "wsf-refresh"),
        || wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 409);
    let AdminOperationsApiEnvelope::Route {
        body: AdminOperationsResponseBody::Run(result),
        ..
    } = response.envelope
    else {
        panic!("expected operation conflict result");
    };
    assert!(!result.started);
}

#[test]
fn post_rejects_unknown_and_scheduler_only_names_after_owner_auth() {
    // verify arbitrary command text and known non-admin registry entries share 404
    for operation in ["sh -c whoami", "wsf-notifying-refresh"] {
        let effects = FixtureEffects::owner();
        let response = settle(handle_post_admin_operation_run(
            &OwnerAuthorizer::new(),
            &verified_user("auth0|owner"),
            operation,
            confirmation_body("run-operation", operation),
            || wsf_status(),
            &effects,
        ));
        assert_eq!(response.metadata.status, 404);
        assert_eq!(
            error_body(response),
            AdminOperationsErrorBody::UnknownAdminOperation
        );
        assert!(
            effects
                .run_calls
                .lock()
                .expect("operation calls poisoned")
                .is_empty()
        );
        assert_eq!(
            *effects.trace.lock().expect("operation trace poisoned"),
            ["user-info"]
        );
    }
}

#[test]
fn post_does_not_reveal_unknown_names_to_nonowners() {
    let mut effects = FixtureEffects::owner();
    effects.identity = "other";
    let response = settle(handle_post_admin_operation_run(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|other"),
        "sh -c whoami",
        confirmation_body("run-operation", "sh -c whoami"),
        || wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 403);
    assert_eq!(
        error_body(response),
        AdminOperationsErrorBody::AdministratorAccessRequired
    );
    assert!(
        effects
            .run_calls
            .lock()
            .expect("operation calls poisoned")
            .is_empty()
    );
}

#[test]
fn post_rejects_wrong_confirmation_without_running() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_operation_run(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "wsf-refresh",
        confirmation_body("clear-cache", "wsf-refresh"),
        || wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 400);
    assert_eq!(
        error_body(response),
        AdminOperationsErrorBody::InvalidTypedConfirmation
    );
    assert!(
        effects
            .run_calls
            .lock()
            .expect("operation calls poisoned")
            .is_empty()
    );
}

#[test]
fn post_hides_private_run_failures() {
    let mut effects = FixtureEffects::owner();
    effects.run_failure = true;
    let response = settle(handle_post_admin_operation_run(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "wsf-refresh",
        confirmation_body("run-operation", "wsf-refresh"),
        || wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 500);
    assert_eq!(
        error_body(response),
        AdminOperationsErrorBody::InternalError
    );
}
