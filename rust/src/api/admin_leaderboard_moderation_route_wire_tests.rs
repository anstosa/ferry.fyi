use super::*;
use crate::{
    api::{
        admin_leaderboard_moderation::{
            AdminLeaderboardDeleteResult, AdminLeaderboardEntityKind, AdminLeaderboardHiddenResult,
            AdminLeaderboardModerationErrorBody, AdminLeaderboardModerationResponseMetadata,
            AdminLeaderboardProfile, AdminLeaderboardResetResult,
        },
        admin_operations_route::{AdminOperationName, AdminOperationStatus},
    },
    http::{
        admin_typed_confirmation::{
            AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
        },
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        buffered_response::ContentLengthPlan,
    },
};
use core::future::Future;
use std::{
    future::ready,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const SUBJECT: &str = "auth0|owner";
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// build the exact aggregate metrics fixture.
fn metrics() -> AdminLeaderboardMetrics {
    AdminLeaderboardMetrics {
        opted_out_profiles: 1.0,
        participants: 4.0,
        terminal_checkins: 7.0,
        vessel_checkins: 2.0,
    }
}

/// build one exact subject support fixture.
fn subject_state() -> AdminLeaderboardSubjectState {
    AdminLeaderboardSubjectState {
        checkins: vec![AdminLeaderboardCheckin {
            entity_id: "124".into(),
            id: "9".into(),
            kind: AdminLeaderboardEntityKind::Vessel,
            occurred_at: "2026-11-25T18:00:00.000Z".into(),
            sailing_id: None,
        }],
        checkins_total: 1.0,
        profile: Some(AdminLeaderboardProfile {
            display_name: "Ferry Rider".into(),
            notifications_enabled: true,
            opted_out: false,
            use_full_name: false,
            verbose_notifications_enabled: true,
        }),
        terminal_presence: vec![AdminLeaderboardTerminalPresence {
            exited_at: None,
            last_credited_at: Some("2026-11-25T17:30:00.000Z".into()),
            terminal_id: "7".into(),
        }],
    }
}

/// build one source-shaped operation result.
fn operation_result(started: bool) -> AdminOperationRunResult {
    AdminOperationRunResult {
        operation: AdminOperationState {
            can_run: true,
            description: "Rebuilds leaderboard aggregates.".into(),
            ended_at: started.then(|| "2026-11-25T18:01:00.000Z".into()),
            error: None,
            lease_expires_at: (!started).then(|| "2026-11-25T18:15:00.000Z".into()),
            last_run_at: Some("2026-11-25T18:00:00.000Z".into()),
            operation: AdminOperationName::LeaderboardRebuild,
            result: started.then(|| "completed".into()),
            started_at: Some("2026-11-25T18:00:00.000Z".into()),
            // started fixtures have already reached the completed state.
            status: if started {
                AdminOperationStatus::Succeeded
            } else {
                AdminOperationStatus::Running
            },
            trigger: "Owner administration only.".into(),
        },
        started,
    }
}

/// bind exact private metadata to one moderation envelope.
fn response(
    status: u16,
    envelope: AdminLeaderboardModerationApiEnvelope,
) -> AdminLeaderboardModerationResponse {
    AdminLeaderboardModerationResponse {
        envelope,
        metadata: AdminLeaderboardModerationResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status,
            surrogate_control: "no-store",
            x_robots_tag: (status >= 400).then_some("noindex, noarchive"),
        },
    }
}

/// select one source-shaped exact wire fixture.
fn fixture(name: &str) -> AdminLeaderboardModerationWireResponse {
    let (status, envelope) = match name {
        "metrics" | "head" => (
            200,
            AdminLeaderboardModerationApiEnvelope::Route {
                body: AdminLeaderboardModerationResponseBody::Metrics(metrics()),
                wsf_status: STATUS,
            },
        ),
        "subject" => (
            200,
            AdminLeaderboardModerationApiEnvelope::Route {
                body: AdminLeaderboardModerationResponseBody::Subject(Box::new(subject_state())),
                wsf_status: STATUS,
            },
        ),
        "invalid-subject" => (
            400,
            AdminLeaderboardModerationApiEnvelope::Route {
                body: AdminLeaderboardModerationResponseBody::Error(
                    AdminLeaderboardModerationErrorBody::InvalidSubject,
                ),
                wsf_status: STATUS,
            },
        ),
        "invalid-pagination" => (
            400,
            AdminLeaderboardModerationApiEnvelope::Route {
                body: AdminLeaderboardModerationResponseBody::Error(
                    AdminLeaderboardModerationErrorBody::InvalidPagination,
                ),
                wsf_status: STATUS,
            },
        ),
        "delete" => (
            200,
            AdminLeaderboardModerationApiEnvelope::Route {
                body: AdminLeaderboardModerationResponseBody::Delete(
                    AdminLeaderboardDeleteResult {
                        deleted: true,
                        id: "9".into(),
                    },
                ),
                wsf_status: STATUS,
            },
        ),
        "hide" | "opt-out" => (
            200,
            AdminLeaderboardModerationApiEnvelope::Route {
                body: AdminLeaderboardModerationResponseBody::Hidden(
                    AdminLeaderboardHiddenResult {
                        hidden: true,
                        subject: "auth0|target".into(),
                    },
                ),
                wsf_status: STATUS,
            },
        ),
        "reset" => (
            200,
            AdminLeaderboardModerationApiEnvelope::Route {
                body: AdminLeaderboardModerationResponseBody::Reset(AdminLeaderboardResetResult {
                    deleted_checkins: 3.0,
                    subject: "auth0|target".into(),
                }),
                wsf_status: STATUS,
            },
        ),
        "rebuild-started" | "rebuild-active" => {
            // only the active fixture represents a retained operation lease.
            let started = name == "rebuild-started";
            (
                if started { 200 } else { 409 },
                AdminLeaderboardModerationApiEnvelope::Route {
                    body: AdminLeaderboardModerationResponseBody::Operation(Box::new(
                        operation_result(started),
                    )),
                    wsf_status: STATUS,
                },
            )
        }
        "failure" => (
            500,
            AdminLeaderboardModerationApiEnvelope::ErrorHandler {
                body: AdminLeaderboardModerationResponseBody::Error(
                    AdminLeaderboardModerationErrorBody::InternalError,
                ),
                wsf_status: STATUS,
            },
        ),
        _ => panic!("unknown leaderboard moderation fixture"),
    };
    encode_response(response(status, envelope)).unwrap()
}

/// hex-encode exact response bytes without an external dependency.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    // preserve every response byte in transmission order.
    for byte in bytes {
        encoded.push(char::from(DIGITS[usize::from(byte >> 4)]));
        encoded.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    encoded
}

/// project one buffered response into the differential protocol.
fn row(name: &str, method: &str, response: &AdminLeaderboardModerationWireResponse) -> String {
    let plan = response.plan(method, Freshness::default());
    let content_length = match plan.content_length {
        ContentLengthPlan::Set(length) => length.to_string(),
        ContentLengthPlan::Preserve | ContentLengthPlan::Remove => "-".into(),
    };
    [
        name.into(),
        plan.status.to_string(),
        response.metadata.cache_control.into(),
        response.metadata.cdn_cache_control.into(),
        response.metadata.surrogate_control.into(),
        response.metadata.content_type.into(),
        response.metadata.x_robots_tag.unwrap_or("-").into(),
        content_length,
        plan.etag.as_deref().unwrap_or("-").into(),
        plan.body.map_or_else(String::new, hex),
    ]
    .join("\t")
}

#[test]
fn actual_controller_rows_preserve_bytes_order_and_metadata() {
    println!("admin leaderboard moderation route oracle begin");
    // emit each controller state in stable source order.
    for (name, method) in [
        ("metrics", "GET"),
        ("head", "HEAD"),
        ("subject", "GET"),
        ("invalid-subject", "GET"),
        ("invalid-pagination", "GET"),
        ("delete", "DELETE"),
        ("hide", "POST"),
        ("opt-out", "POST"),
        ("reset", "POST"),
        ("rebuild-started", "POST"),
        ("rebuild-active", "POST"),
        ("failure", "GET"),
    ] {
        let response = fixture(name);
        println!("{}", row(name, method, &response));
    }
    println!("admin leaderboard moderation route oracle end");
}

/// poll only fixture futures that deliberately complete immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("leaderboard moderation fixture remained pending"),
    }
}

struct AuthFixture;

impl AuthEffects for AuthFixture {
    type Error = ();

    /// return one verified owner identity.
    fn validate<'request>(
        &mut self,
        _mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(100.0),
            access_token: request.authorization,
        }))
    }

    /// keep the fixture token above the revocation watermark.
    fn revoked(
        &mut self,
        _subject: &str,
        _issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// authorize through the real application identity constructor.
fn owner_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("owner-token"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "POST",
        request_url: "https://fixture.invalid/api/admin/leaderboards/rebuild",
    };
    match settle(authorize(AuthMode::Required, input, &mut AuthFixture)).unwrap() {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("fixture was not authorized")
        }
    }
}

struct Effects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// use one stable positive-cache clock.
    fn now_ms(&self) -> u64 {
        1_800_000_000_000
    }

    /// return the owner identity before any moderation effect.
    fn user_info<'effect>(
        &'effect self,
        _access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("owner");
        ready(Ok(OwnerIdentity {
            email: Some("ANSTOSA@gmail.com".into()),
            subject: SUBJECT.into(),
        }))
    }

    /// reject the unused compatibility lookup.
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// compare the accepted phrase without an early byte return.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirmation");
        provided == expected
    }
}

impl AdminLeaderboardModerationEffects for Effects {
    type ServiceError = ();

    /// record one inert metrics read.
    fn leaderboard_metrics(
        &self,
    ) -> impl Future<Output = Result<AdminLeaderboardMetrics, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("metrics");
        ready(Ok(metrics()))
    }

    /// return one inert subject support state.
    fn leaderboard_subject_state<'effect>(
        &'effect self,
        _request: super::super::admin_leaderboard_moderation::AdminLeaderboardSubjectRequest<
            'effect,
        >,
    ) -> impl Future<Output = Result<AdminLeaderboardSubjectState, Self::ServiceError>> + Send + 'effect
    {
        ready(Ok(subject_state()))
    }

    /// record one inert repeat-safe deletion.
    fn delete_leaderboard_checkin<'effect>(
        &'effect self,
        id: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardDeleteResult, Self::ServiceError>> + Send + 'effect
    {
        self.trace.lock().unwrap().push("delete");
        ready(Ok(AdminLeaderboardDeleteResult {
            deleted: true,
            id: id.into(),
        }))
    }

    /// return one inert exclusion result.
    fn set_leaderboard_profile_hidden<'effect>(
        &'effect self,
        subject: &'effect str,
        hidden: bool,
    ) -> impl Future<Output = Result<AdminLeaderboardHiddenResult, Self::ServiceError>> + Send + 'effect
    {
        ready(Ok(AdminLeaderboardHiddenResult {
            hidden,
            subject: subject.into(),
        }))
    }

    /// return one inert reset result.
    fn reset_leaderboard_profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardResetResult, Self::ServiceError>> + Send + 'effect
    {
        ready(Ok(AdminLeaderboardResetResult {
            deleted_checkins: 3.0,
            subject: subject.into(),
        }))
    }

    /// record the fixed registry membership decision.
    fn is_admin_operation_name(&self, operation: AdminOperationName) -> bool {
        self.trace.lock().unwrap().push("available");
        operation == AdminOperationName::LeaderboardRebuild
    }

    /// record one inert existing operation request.
    fn run_admin_operation(
        &self,
        _operation: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("rebuild");
        ready(Ok(operation_result(true)))
    }
}

/// build one exact accepted confirmation body.
fn confirmed(action: &str, target: &str) -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String(action.into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(format!("CONFIRM {action} {target}")),
        ),
        (
            "target".into(),
            AdminConfirmationJsonValue::String(target.into()),
        ),
    ])
}

#[test]
fn read_delete_and_rebuild_sample_status_after_retained_effects() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Effects {
        trace: Arc::clone(&trace),
    };
    settle(read_admin_leaderboard_metrics_route(
        &OwnerAuthorizer::new(),
        &owner_user(),
        &effects,
        || {
            trace.lock().unwrap().push("status");
            STATUS
        },
    ))
    .unwrap();
    assert_eq!(*trace.lock().unwrap(), ["owner", "metrics", "status"]);

    trace.lock().unwrap().clear();
    settle(delete_admin_leaderboard_checkin_route(
        &OwnerAuthorizer::new(),
        &owner_user(),
        "9",
        confirmed("delete-checkin", "checkin:9"),
        &effects,
        || {
            trace.lock().unwrap().push("status");
            STATUS
        },
    ))
    .unwrap();
    assert_eq!(
        *trace.lock().unwrap(),
        ["owner", "confirmation", "delete", "status"]
    );

    trace.lock().unwrap().clear();
    settle(rebuild_admin_leaderboard_route(
        &OwnerAuthorizer::new(),
        &owner_user(),
        confirmed("run-operation", "operation:leaderboard-rebuild"),
        &effects,
        || {
            trace.lock().unwrap().push("status");
            STATUS
        },
    ))
    .unwrap();
    assert_eq!(
        *trace.lock().unwrap(),
        ["owner", "confirmation", "available", "rebuild", "status"]
    );
}

#[test]
fn head_suppresses_only_transmission_bytes() {
    let response = fixture("metrics");
    let get = response.plan("GET", Freshness::default());
    let head = response.plan("HEAD", Freshness::default());
    assert_eq!(head.body, None);
    assert_eq!(head.content_length, get.content_length);
    assert_eq!(head.etag, get.etag);
}
