//! direct owner leaderboard moderation route tests with inert effects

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

pub mod admin_leaderboard_moderation;
pub mod admin_operations_route;

use admin_leaderboard_moderation::{
    AdminLeaderboardCheckin, AdminLeaderboardDeleteResult, AdminLeaderboardEntityKind,
    AdminLeaderboardHiddenResult, AdminLeaderboardMetrics, AdminLeaderboardModerationApiEnvelope,
    AdminLeaderboardModerationEffects, AdminLeaderboardModerationErrorBody,
    AdminLeaderboardModerationResponse, AdminLeaderboardModerationResponseBody,
    AdminLeaderboardProfile, AdminLeaderboardQueryValue, AdminLeaderboardResetResult,
    AdminLeaderboardSubjectQuery, AdminLeaderboardSubjectRequest, AdminLeaderboardSubjectState,
    AdminLeaderboardTerminalPresence, handle_delete_admin_leaderboard_checkin,
    handle_get_admin_leaderboard_metrics, handle_get_admin_leaderboard_subject,
    handle_post_admin_leaderboard_hide, handle_post_admin_leaderboard_opt_out,
    handle_post_admin_leaderboard_rebuild, handle_post_admin_leaderboard_reset,
};
use admin_operations_route::{
    AdminOperationName, AdminOperationRunResult, AdminOperationState, AdminOperationStatus,
};
use admin_typed_confirmation::{
    AdminConfirmationAction, AdminConfirmationComparison, AdminConfirmationJsonValue,
    AdminTypedConfirmationBody,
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
            request_url: "https://fixture.invalid/api/admin/leaderboards/rebuild",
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

/// build one exact typed confirmation body
fn confirmed(action: AdminConfirmationAction, target: &str) -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String(action.as_str().into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(format!("CONFIRM {} {target}", action.as_str())),
        ),
        (
            "target".into(),
            AdminConfirmationJsonValue::String(target.into()),
        ),
    ])
}

/// build one exact operation result fixture
fn operation_result(started: bool) -> AdminOperationRunResult {
    AdminOperationRunResult {
        operation: AdminOperationState {
            can_run: true,
            description: "rebuild retained leaderboard aggregates".into(),
            ended_at: None,
            error: None,
            lease_expires_at: None,
            last_run_at: None,
            operation: AdminOperationName::LeaderboardRebuild,
            result: None,
            started_at: None,
            status: AdminOperationStatus::Idle,
            trigger: "owner only".into(),
        },
        started,
    }
}

/// build one complete subject support fixture
fn subject_state() -> AdminLeaderboardSubjectState {
    AdminLeaderboardSubjectState {
        checkins: vec![AdminLeaderboardCheckin {
            entity_id: "7".into(),
            id: "42".into(),
            kind: AdminLeaderboardEntityKind::Terminal,
            occurred_at: "2026-11-23T20:00:00.000Z".into(),
            sailing_id: None,
        }],
        checkins_total: 1.0,
        profile: Some(AdminLeaderboardProfile {
            display_name: "Person".into(),
            notifications_enabled: true,
            opted_out: false,
            use_full_name: false,
            verbose_notifications_enabled: false,
        }),
        terminal_presence: vec![AdminLeaderboardTerminalPresence {
            exited_at: None,
            last_credited_at: Some("2026-11-23T20:00:00.000Z".into()),
            terminal_id: "7".into(),
        }],
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Call {
    Metrics,
    Subject {
        limit: Option<f64>,
        offset: Option<f64>,
        subject: String,
    },
    Delete(String),
    Hidden {
        hidden: bool,
        subject: String,
    },
    Reset(String),
    Available(AdminOperationName),
    Run(AdminOperationName),
}

struct FixtureEffects {
    identity: &'static str,
    metrics: Result<AdminLeaderboardMetrics, &'static str>,
    subject: Result<AdminLeaderboardSubjectState, &'static str>,
    delete: Result<AdminLeaderboardDeleteResult, &'static str>,
    hidden: Result<AdminLeaderboardHiddenResult, &'static str>,
    reset: Result<AdminLeaderboardResetResult, &'static str>,
    operation_available: bool,
    operation: Result<AdminOperationRunResult, &'static str>,
    calls: Mutex<Vec<Call>>,
    trace: Mutex<Vec<&'static str>>,
}

impl FixtureEffects {
    /// build one successful owner fixture
    fn owner() -> Self {
        Self {
            identity: "owner",
            metrics: Ok(AdminLeaderboardMetrics {
                opted_out_profiles: 1.0,
                participants: 2.0,
                terminal_checkins: 3.0,
                vessel_checkins: 4.0,
            }),
            subject: Ok(subject_state()),
            delete: Ok(AdminLeaderboardDeleteResult {
                deleted: true,
                id: "abc".into(),
            }),
            hidden: Ok(AdminLeaderboardHiddenResult {
                hidden: true,
                subject: "auth0|person".into(),
            }),
            reset: Ok(AdminLeaderboardResetResult {
                deleted_checkins: 2.0,
                subject: "auth0|person".into(),
            }),
            operation_available: true,
            operation: Ok(operation_result(true)),
            calls: Mutex::new(Vec::new()),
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

    /// return the selected token-bound identity
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace
            .lock()
            .expect("leaderboard trace poisoned")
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
            "unavailable" => Err("identity unavailable"),
            value => panic!("unknown identity fixture {value}"),
        })
    }

    /// keep compatibility lookup unreachable after authoritative identities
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
            .expect("leaderboard trace poisoned")
            .push("timing-safe-equal");
        let mut difference = 0_u8;
        // retain fixed byte work for accepted fixture phrases
        for (left, right) in provided.iter().zip(expected) {
            difference |= left ^ right;
        }
        difference == 0
    }
}

impl AdminLeaderboardModerationEffects for FixtureEffects {
    type ServiceError = &'static str;

    /// return bounded fixture metrics
    fn leaderboard_metrics(
        &self,
    ) -> impl Future<Output = Result<AdminLeaderboardMetrics, Self::ServiceError>> + Send {
        self.calls
            .lock()
            .expect("leaderboard calls poisoned")
            .push(Call::Metrics);
        ready(self.metrics)
    }

    /// record exact parsed subject pagination
    fn leaderboard_subject_state<'effect>(
        &'effect self,
        request: AdminLeaderboardSubjectRequest<'effect>,
    ) -> impl Future<Output = Result<AdminLeaderboardSubjectState, Self::ServiceError>> + Send + 'effect
    {
        self.calls
            .lock()
            .expect("leaderboard calls poisoned")
            .push(Call::Subject {
                limit: request.limit,
                offset: request.offset,
                subject: request.subject.into(),
            });
        ready(self.subject.clone())
    }

    /// record only the route-owned check-in id
    fn delete_leaderboard_checkin<'effect>(
        &'effect self,
        id: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardDeleteResult, Self::ServiceError>> + Send + 'effect
    {
        self.calls
            .lock()
            .expect("leaderboard calls poisoned")
            .push(Call::Delete(id.into()));
        ready(self.delete.clone())
    }

    /// record only the route subject and fixed true state
    fn set_leaderboard_profile_hidden<'effect>(
        &'effect self,
        subject: &'effect str,
        hidden: bool,
    ) -> impl Future<Output = Result<AdminLeaderboardHiddenResult, Self::ServiceError>> + Send + 'effect
    {
        self.calls
            .lock()
            .expect("leaderboard calls poisoned")
            .push(Call::Hidden {
                hidden,
                subject: subject.into(),
            });
        ready(self.hidden.clone())
    }

    /// record only the route subject
    fn reset_leaderboard_profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardResetResult, Self::ServiceError>> + Send + 'effect
    {
        self.calls
            .lock()
            .expect("leaderboard calls poisoned")
            .push(Call::Reset(subject.into()));
        ready(self.reset.clone())
    }

    /// record the exact post-confirmation registry check
    fn is_admin_operation_name(&self, operation: AdminOperationName) -> bool {
        self.calls
            .lock()
            .expect("leaderboard calls poisoned")
            .push(Call::Available(operation));
        self.operation_available
    }

    /// record the typed fixed operation without running it
    fn run_admin_operation(
        &self,
        operation: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        self.calls
            .lock()
            .expect("leaderboard calls poisoned")
            .push(Call::Run(operation));
        ready(self.operation.clone())
    }
}

/// extract one fixed error body
fn error_body(response: AdminLeaderboardModerationResponse) -> AdminLeaderboardModerationErrorBody {
    match response.envelope {
        AdminLeaderboardModerationApiEnvelope::Route {
            body: AdminLeaderboardModerationResponseBody::Error(error),
            ..
        }
        | AdminLeaderboardModerationApiEnvelope::ErrorHandler {
            body: AdminLeaderboardModerationResponseBody::Error(error),
            ..
        } => error,
        _ => panic!("expected leaderboard error response"),
    }
}

/// assert the common private response metadata
fn assert_metadata(response: &AdminLeaderboardModerationResponse, status: u16) {
    assert_eq!(response.metadata.status, status);
    assert_eq!(response.metadata.cache_control, "no-store");
    assert_eq!(response.metadata.cdn_cache_control, "no-store");
    assert_eq!(response.metadata.surrogate_control, "no-store");
}

#[test]
/// authorizes metrics before the bounded service read
fn metrics_authorizes_before_returning_bounded_counts() {
    let effects = FixtureEffects::owner();
    let authorizer = OwnerAuthorizer::new();
    let response = settle(handle_get_admin_leaderboard_metrics(
        &authorizer,
        &verified_user("auth0|owner"),
        wsf_status(),
        &effects,
    ));

    assert_metadata(&response, 200);
    assert_eq!(
        *effects.calls.lock().expect("leaderboard calls poisoned"),
        [Call::Metrics]
    );
    assert_eq!(
        *effects.trace.lock().expect("leaderboard trace poisoned"),
        ["user-info"]
    );
    assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 0);
}

#[test]
/// preserves the asymmetric limit and offset parser
fn subject_pagination_ignores_invalid_limit_and_parses_digit_offset() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_get_admin_leaderboard_subject(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "auth0|person",
        &AdminLeaderboardSubjectQuery {
            limit: AdminLeaderboardQueryValue::String("invalid".into()),
            offset: AdminLeaderboardQueryValue::String("0002".into()),
        },
        wsf_status(),
        &effects,
    ));

    assert_metadata(&response, 200);
    assert_eq!(
        *effects.calls.lock().expect("leaderboard calls poisoned"),
        [Call::Subject {
            limit: None,
            offset: Some(2.0),
            subject: "auth0|person".into(),
        }]
    );
}

#[test]
/// forwards digit overflow as the javascript infinity value
fn subject_pagination_forwards_infinite_digit_offset() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_get_admin_leaderboard_subject(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "auth0|person",
        &AdminLeaderboardSubjectQuery {
            limit: AdminLeaderboardQueryValue::Missing,
            offset: AdminLeaderboardQueryValue::String("9".repeat(400)),
        },
        wsf_status(),
        &effects,
    ));

    assert_metadata(&response, 200);
    let calls = effects.calls.lock().expect("leaderboard calls poisoned");
    let [Call::Subject { offset, .. }] = calls.as_slice() else {
        panic!("expected one subject call");
    };
    assert_eq!(*offset, Some(f64::INFINITY));
}

#[test]
/// rejects present invalid offsets and out-of-range digit limits
fn subject_rejects_only_the_source_invalid_pagination_cases() {
    let effects = FixtureEffects::owner();
    let invalid_offset = settle(handle_get_admin_leaderboard_subject(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "auth0|person",
        &AdminLeaderboardSubjectQuery {
            limit: AdminLeaderboardQueryValue::Missing,
            offset: AdminLeaderboardQueryValue::Strings(vec!["2".into()]),
        },
        wsf_status(),
        &effects,
    ));
    assert_eq!(invalid_offset.metadata.status, 400);
    assert_eq!(
        error_body(invalid_offset),
        AdminLeaderboardModerationErrorBody::InvalidPagination
    );

    let invalid_limit = settle(handle_get_admin_leaderboard_subject(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "auth0|person",
        &AdminLeaderboardSubjectQuery {
            limit: AdminLeaderboardQueryValue::String("101".into()),
            offset: AdminLeaderboardQueryValue::Missing,
        },
        wsf_status(),
        &effects,
    ));
    assert_eq!(invalid_limit.metadata.status, 400);
    assert!(
        effects
            .calls
            .lock()
            .expect("leaderboard calls poisoned")
            .is_empty()
    );
}

#[test]
/// validates subjects in javascript UTF-16 units
fn subject_rejects_empty_and_more_than_255_utf16_units() {
    let effects = FixtureEffects::owner();
    // one emoji occupies two JavaScript code units
    let too_long = "😀".repeat(128);
    let response = settle(handle_get_admin_leaderboard_subject(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        &too_long,
        &AdminLeaderboardSubjectQuery {
            limit: AdminLeaderboardQueryValue::Missing,
            offset: AdminLeaderboardQueryValue::Missing,
        },
        wsf_status(),
        &effects,
    ));

    assert_eq!(response.metadata.status, 400);
    assert_eq!(
        error_body(response),
        AdminLeaderboardModerationErrorBody::InvalidSubject
    );
}

#[test]
/// confirms the check-in route target before deletion
fn delete_uses_only_the_route_id_after_one_confirmation() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_delete_admin_leaderboard_checkin(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "abc",
        confirmed(AdminConfirmationAction::DeleteCheckin, "checkin:abc"),
        wsf_status(),
        &effects,
    ));

    assert_metadata(&response, 200);
    assert_eq!(
        *effects.calls.lock().expect("leaderboard calls poisoned"),
        [Call::Delete("abc".into())]
    );
    assert_eq!(
        *effects.trace.lock().expect("leaderboard trace poisoned"),
        ["user-info", "timing-safe-equal"]
    );
}

#[test]
/// rejects a mismatched delete action before the service
fn delete_rejects_wrong_confirmation_metadata() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_delete_admin_leaderboard_checkin(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "abc",
        confirmed(AdminConfirmationAction::OptOutUser, "checkin:abc"),
        wsf_status(),
        &effects,
    ));

    assert_eq!(response.metadata.status, 400);
    assert_eq!(
        error_body(response),
        AdminLeaderboardModerationErrorBody::InvalidTypedConfirmation
    );
    assert!(
        effects
            .calls
            .lock()
            .expect("leaderboard calls poisoned")
            .is_empty()
    );
}

#[test]
/// keeps hide and opt-out actions distinct while sharing the true mutation
fn hide_and_opt_out_use_distinct_actions_and_the_same_typed_effect() {
    let effects = FixtureEffects::owner();
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user("auth0|owner");
    let target = "user:auth0|person";

    let hide = settle(handle_post_admin_leaderboard_hide(
        &authorizer,
        &user,
        "auth0|person",
        confirmed(AdminConfirmationAction::HideLeaderboardProfile, target),
        wsf_status(),
        &effects,
    ));
    let opt_out = settle(handle_post_admin_leaderboard_opt_out(
        &authorizer,
        &user,
        "auth0|person",
        confirmed(AdminConfirmationAction::OptOutUser, target),
        wsf_status(),
        &effects,
    ));

    assert_metadata(&hide, 200);
    assert_metadata(&opt_out, 200);
    assert_eq!(
        *effects.calls.lock().expect("leaderboard calls poisoned"),
        [
            Call::Hidden {
                hidden: true,
                subject: "auth0|person".into(),
            },
            Call::Hidden {
                hidden: true,
                subject: "auth0|person".into(),
            },
        ]
    );
}

#[test]
/// confirms the user target before reset
fn reset_passes_only_the_route_subject_to_the_service() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_leaderboard_reset(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "auth0|person",
        confirmed(
            AdminConfirmationAction::ResetLeaderboardProfile,
            "user:auth0|person",
        ),
        wsf_status(),
        &effects,
    ));

    assert_metadata(&response, 200);
    assert_eq!(
        *effects.calls.lock().expect("leaderboard calls poisoned"),
        [Call::Reset("auth0|person".into())]
    );
}

#[test]
/// rejects invalid subjects through the shared confirmation target
fn mutations_reject_invalid_subjects_before_service_effects() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_leaderboard_hide(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "",
        confirmed(
            AdminConfirmationAction::HideLeaderboardProfile,
            "user:person",
        ),
        wsf_status(),
        &effects,
    ));

    assert_eq!(response.metadata.status, 400);
    assert_eq!(
        error_body(response),
        AdminLeaderboardModerationErrorBody::InvalidTypedConfirmation
    );
    assert!(
        effects
            .calls
            .lock()
            .expect("leaderboard calls poisoned")
            .is_empty()
    );
}

#[test]
/// checks operation membership only after confirmation
fn rebuild_returns_404_when_the_fixed_operation_is_unavailable() {
    let mut effects = FixtureEffects::owner();
    effects.operation_available = false;
    let response = settle(handle_post_admin_leaderboard_rebuild(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed(
            AdminConfirmationAction::RunOperation,
            "operation:leaderboard-rebuild",
        ),
        wsf_status(),
        &effects,
    ));

    assert_eq!(response.metadata.status, 404);
    assert_eq!(
        error_body(response),
        AdminLeaderboardModerationErrorBody::UnknownAdminOperation
    );
    assert_eq!(
        *effects.calls.lock().expect("leaderboard calls poisoned"),
        [Call::Available(AdminOperationName::LeaderboardRebuild)]
    );
}

#[test]
/// preserves the active-lease conflict status
fn rebuild_returns_409_for_a_nonstarted_operation() {
    let mut effects = FixtureEffects::owner();
    effects.operation = Ok(operation_result(false));
    let response = settle(handle_post_admin_leaderboard_rebuild(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed(
            AdminConfirmationAction::RunOperation,
            "operation:leaderboard-rebuild",
        ),
        wsf_status(),
        &effects,
    ));

    assert_metadata(&response, 409);
    assert_eq!(response.metadata.x_robots_tag, Some("noindex, noarchive"));
    assert_eq!(
        *effects.calls.lock().expect("leaderboard calls poisoned"),
        [
            Call::Available(AdminOperationName::LeaderboardRebuild),
            Call::Run(AdminOperationName::LeaderboardRebuild),
        ]
    );
}

#[test]
/// preserves the successful started status
fn rebuild_returns_200_for_a_started_operation() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_leaderboard_rebuild(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed(
            AdminConfirmationAction::RunOperation,
            "operation:leaderboard-rebuild",
        ),
        wsf_status(),
        &effects,
    ));

    assert_metadata(&response, 200);
    assert_eq!(response.metadata.x_robots_tag, None);
    assert_eq!(
        *effects.calls.lock().expect("leaderboard calls poisoned"),
        [
            Call::Available(AdminOperationName::LeaderboardRebuild),
            Call::Run(AdminOperationName::LeaderboardRebuild),
        ]
    );
}

#[test]
/// blocks a nonowner before every read and mutation effect
fn owner_boundary_precedes_validation_confirmation_and_services() {
    let mut effects = FixtureEffects::owner();
    effects.identity = "other";
    let response = settle(handle_get_admin_leaderboard_subject(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|other"),
        "",
        &AdminLeaderboardSubjectQuery {
            limit: AdminLeaderboardQueryValue::Missing,
            offset: AdminLeaderboardQueryValue::Missing,
        },
        wsf_status(),
        &effects,
    ));

    assert_eq!(response.metadata.status, 403);
    assert_eq!(
        error_body(response),
        AdminLeaderboardModerationErrorBody::AdministratorAccessRequired
    );
    assert!(
        effects
            .calls
            .lock()
            .expect("leaderboard calls poisoned")
            .is_empty()
    );
}

#[test]
/// hides private service failures behind the shared handler
fn service_failures_return_only_the_internal_error() {
    let mut effects = FixtureEffects::owner();
    effects.metrics = Err("database unavailable");
    let response = settle(handle_get_admin_leaderboard_metrics(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        wsf_status(),
        &effects,
    ));

    assert_eq!(response.metadata.status, 500);
    assert!(matches!(
        response.envelope,
        AdminLeaderboardModerationApiEnvelope::ErrorHandler {
            body: AdminLeaderboardModerationResponseBody::Error(
                AdminLeaderboardModerationErrorBody::InternalError
            ),
            ..
        }
    ));
}
