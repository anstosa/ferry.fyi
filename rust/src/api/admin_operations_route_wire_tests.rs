use super::*;
use crate::{
    api::admin_operations_route::{
        AdminOperationName, AdminOperationStatus, AdminOperationsApiEnvelope, AdminOperationsList,
        AdminOperationsResponse, AdminOperationsResponseMetadata,
    },
    http::{
        admin_typed_confirmation::AdminConfirmationJsonValue,
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        buffered_response::ContentLengthPlan,
    },
};
use std::{
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

/// poll only inert fixture futures that intentionally settle immediately
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending admin operation fixture"),
    }
}

/// return one final ordinary ferry status
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// construct one state containing both present and explicit-null fields
fn operation_state() -> AdminOperationState {
    AdminOperationState {
        can_run: true,
        description: "fixture description".to_owned(),
        ended_at: Some("2026-11-25T01:02:03.000Z".to_owned()),
        error: None,
        lease_expires_at: Some("2026-11-25T01:17:03.000Z".to_owned()),
        last_run_at: Some("2026-11-25T01:02:03.000Z".to_owned()),
        operation: AdminOperationName::WsfRefresh,
        result: Some("fixture result".to_owned()),
        started_at: Some("2026-11-25T01:01:03.000Z".to_owned()),
        status: AdminOperationStatus::Succeeded,
        trigger: "fixture trigger".to_owned(),
    }
}

/// decode the retained response as UTF-8
fn wire(response: &AdminOperationsWireResponse) -> &str {
    std::str::from_utf8(response.representation()).expect("UTF-8 admin operation response")
}

/// construct one exact transport-neutral route response
fn fixture_response(
    status_code: u16,
    body: AdminOperationsResponseBody,
    error_handler: bool,
) -> AdminOperationsResponse {
    // preserve the distinct shared error-handler property order
    let envelope = if error_handler {
        AdminOperationsApiEnvelope::ErrorHandler {
            body,
            wsf_status: status(),
        }
    } else {
        AdminOperationsApiEnvelope::Route {
            body,
            wsf_status: status(),
        }
    };
    AdminOperationsResponse {
        envelope,
        metadata: AdminOperationsResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status: status_code,
            surrogate_control: "no-store",
            x_robots_tag: (status_code >= 400).then_some("noindex, noarchive"),
        },
    }
}

/// preserve source list and state insertion order including explicit nulls
#[test]
fn list_bytes_match_controller_state_order() {
    let response = fixture_response(
        200,
        AdminOperationsResponseBody::List(AdminOperationsList {
            operations: vec![operation_state()],
        }),
        false,
    );
    let encoded = encode_admin_operations_response(&response).expect("operation list wire");
    assert_eq!(encoded.metadata().status, 200);
    assert_eq!(
        wire(&encoded),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"operations":[{"canRun":true,"description":"fixture description","endedAt":"2026-11-25T01:02:03.000Z","error":null,"leaseExpiresAt":"2026-11-25T01:17:03.000Z","lastRunAt":"2026-11-25T01:02:03.000Z","operation":"wsf-refresh","result":"fixture result","startedAt":"2026-11-25T01:01:03.000Z","status":"succeeded","trigger":"fixture trigger"}]}}"#
    );
}

/// preserve run-result order and the distinct shared-error envelope order
#[test]
fn post_and_failure_bytes_retain_source_wrappers() {
    let result = AdminOperationRunResult {
        operation: operation_state(),
        started: false,
    };
    let response = fixture_response(409, AdminOperationsResponseBody::Run(result), false);
    let encoded = encode_admin_operations_response(&response).expect("operation conflict wire");
    assert_eq!(encoded.metadata().status, 409);
    assert_eq!(
        wire(&encoded),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"operation":{"canRun":true,"description":"fixture description","endedAt":"2026-11-25T01:02:03.000Z","error":null,"leaseExpiresAt":"2026-11-25T01:17:03.000Z","lastRunAt":"2026-11-25T01:02:03.000Z","operation":"wsf-refresh","result":"fixture result","startedAt":"2026-11-25T01:01:03.000Z","status":"succeeded","trigger":"fixture trigger"},"started":false}}"#
    );

    let failure = encode_admin_operations_response(&fixture_response(
        500,
        AdminOperationsResponseBody::Error(
            crate::api::admin_operations_route::AdminOperationsErrorBody::InternalError,
        ),
        true,
    ))
    .expect("operation failure wire");
    assert_eq!(
        wire(&failure),
        r#"{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#
    );
}

/// retain representation metadata while suppressing only HEAD transmission
#[test]
fn shared_sender_handles_get_head_and_post() {
    let response = fixture_response(
        200,
        AdminOperationsResponseBody::List(AdminOperationsList {
            operations: vec![operation_state()],
        }),
        false,
    );
    let encoded = encode_admin_operations_response(&response).expect("operation list wire");
    let get = encoded.plan_read(AdminOperationsReadMethod::Get, Freshness::default());
    assert_eq!(get.body, Some(encoded.representation()));
    assert_eq!(
        get.content_length,
        ContentLengthPlan::Set(encoded.representation().len())
    );
    assert!(get.etag.is_some());

    let head = encoded.plan_read(AdminOperationsReadMethod::Head, Freshness::default());
    assert_eq!(head.status, 200);
    assert_eq!(head.body, None);
    assert_eq!(head.content_length, get.content_length);
    assert_eq!(head.etag, get.etag);

    let tag = get.etag.as_deref().expect("generated entity tag");
    let post = encoded.plan_post(Freshness {
        if_none_match: Some(tag),
        ..Freshness::default()
    });
    assert_eq!(post.status, 200);
    assert_eq!(post.body, Some(encoded.representation()));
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
            subject: Some("auth0|owner".to_owned()),
            issued_at_seconds: Some(100.0),
            access_token: Some("owner-token"),
        }))
    }

    /// keep the inert proof non-revoked
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|owner");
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
            request_url: "https://fixture.invalid/api/admin/operations/wsf-refresh/run",
        },
        &mut ProofEffects,
    ))
    .expect("verified fixture");
    match decision {
        AuthDecision::User(user) => user,
        _ => panic!("fixture did not produce a verified owner"),
    }
}

struct FixtureEffects {
    started: bool,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl OwnerIdentityEffects for FixtureEffects {
    type Error = &'static str;

    /// use one stable owner-cache clock
    fn now_ms(&self) -> u64 {
        1_800_000_000_000
    }

    /// resolve the inert token to the fixed owner
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace.lock().expect("trace poisoned").push("owner");
        ready(Ok(OwnerIdentity {
            email: Some("ANSTOSA@gmail.com".to_owned()),
            subject: "auth0|owner".to_owned(),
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

impl crate::http::admin_typed_confirmation::AdminConfirmationComparison for FixtureEffects {
    /// compare all equal-length fixture bytes and record the confirmation boundary
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().expect("trace poisoned").push("confirm");
        let mut difference = 0_u8;
        // retain fixed byte work for the ordinary accepted fixture
        for (left, right) in provided.iter().zip(expected) {
            difference |= left ^ right;
        }
        difference == 0 && provided.len() == expected.len()
    }
}

impl AdminOperationsEffects for FixtureEffects {
    type ServiceError = &'static str;

    /// return one inert current state
    fn operation_states(
        &self,
    ) -> impl Future<Output = Result<Vec<AdminOperationState>, Self::ServiceError>> + Send {
        self.trace.lock().expect("trace poisoned").push("list");
        ready(Ok(vec![operation_state()]))
    }

    /// return one inert lease result without invoking an operation
    fn run_operation(
        &self,
        _operation: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        self.trace.lock().expect("trace poisoned").push("run");
        ready(Ok(AdminOperationRunResult {
            operation: operation_state(),
            started: self.started,
        }))
    }
}

struct FixtureStatus {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl AdminOperationsRouteStatusPort for FixtureStatus {
    /// sample status only when the connected route requests its final envelope
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().expect("trace poisoned").push("status");
        status()
    }
}

/// build the exact accepted typed confirmation payload
fn confirmation_body() -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".to_owned(),
            AdminConfirmationJsonValue::String("run-operation".to_owned()),
        ),
        (
            "confirmation".to_owned(),
            AdminConfirmationJsonValue::String(
                "CONFIRM run-operation operation:wsf-refresh".to_owned(),
            ),
        ),
        (
            "target".to_owned(),
            AdminConfirmationJsonValue::String("operation:wsf-refresh".to_owned()),
        ),
    ])
}

/// sample final WSF status after owner confirmation and operation effects
#[test]
fn connected_routes_sample_status_after_effects() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = FixtureEffects {
        started: true,
        trace: Arc::clone(&trace),
    };
    let mut status = FixtureStatus {
        trace: Arc::clone(&trace),
    };
    let read = settle(read_admin_operations_wire(
        &OwnerAuthorizer::new(),
        &verified_user(),
        &effects,
        &mut status,
    ))
    .expect("connected operation list");
    assert_eq!(read.metadata().status, 200);
    assert_eq!(
        *trace.lock().expect("trace poisoned"),
        ["owner", "list", "status"]
    );

    trace.lock().expect("trace poisoned").clear();
    let run = settle(run_admin_operation_wire(
        &OwnerAuthorizer::new(),
        &verified_user(),
        "wsf-refresh",
        confirmation_body(),
        &effects,
        &mut status,
    ))
    .expect("connected operation run");
    assert_eq!(run.metadata().status, 200);
    assert_eq!(
        *trace.lock().expect("trace poisoned"),
        ["owner", "confirm", "run", "status"]
    );
}
