use std::{
    future::{Future, ready},
    pin::{Pin, pin},
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::admin_operations_route::{
        AdminOperationName, AdminOperationRunResult, AdminOperationState, AdminOperationStatus,
    },
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::{AdminConfirmationComparison, AdminConfirmationJsonValue},
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiLimitOverrides, OrdinaryApiOriginInput, OrdinaryApiRateInput,
            OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryDecoded, OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder,
            OrdinaryJsonDecodeFailure, OrdinaryParsedDispatch, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const BODY: &[u8] = br#"{"decoded":"outside-application"}"#;
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because fixture bodies use identity transfer.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected operation-run codec")
    }

    /// reject codec completion because fixture bodies use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected operation-run codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// observe framed bytes while typed confirmation remains outside the application.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(())
    }
}

/// complete actual body framing and parsing for one POST
fn decoded_post(target: &'static str) -> BoundOrdinaryDecoded<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method: "POST",
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Read(mut reader) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(BODY.len() as u64),
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("operation-run body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("operation-run framing failed"));
    representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("operation-run parsing failed"))
}

/// complete actual parsing for one bodyless outcome
fn bodyless_decoded(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryDecoded<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Complete(body) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("bodyless operation-run request did not complete parsing")
    };
    struct Bodyless;
    impl OrdinaryCommonJsonDecoder for Bodyless {
        type Decoded = ();

        /// reject JSON parser use for a bodyless request
        fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
            panic!("bodyless operation-run request parsed JSON")
        }
    }
    body.decode(&mut Bodyless)
        .unwrap_or_else(|_| panic!("bodyless operation-run decoding failed"))
}

/// admit one decoded request with stable fixture inputs
fn admit_decoded(
    decoded: BoundOrdinaryDecoded<'static, ()>,
    limits: &OrdinaryApiRateLimits,
) -> OrdinaryParsedDispatch<'static, ()> {
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.92").unwrap(),
                now_ms: 1_000,
                partition_digest: [9, 2, 9, 2, 9, 2],
            },
            limits,
            || STATUS,
        )
        .unwrap()
}

/// complete actual parsing and admission for one POST
fn admitted(target: &'static str) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let OrdinaryParsedDispatch::Admitted(request) =
        admit_decoded(decoded_post(target), &OrdinaryApiRateLimits::default())
    else {
        panic!("operation-run request did not reach the application")
    };
    request
}

/// produce the second-request ordinary quota terminal
fn quota_terminal() -> OrdinaryParsedDispatch<'static, ()> {
    let limits = OrdinaryApiRateLimits::new(OrdinaryApiLimitOverrides {
        ad_measurement: Some("1"),
        ..Default::default()
    });
    let first = admit_decoded(decoded_post("/api/ads/exposures"), &limits);
    assert!(matches!(first, OrdinaryParsedDispatch::Admitted(_)));
    admit_decoded(decoded_post("/api/ads/exposures"), &limits)
}

/// retain one inert effect for a poll before publishing its controlled result.
struct HeldOnce<T> {
    value: Option<T>,
    yielded: bool,
}

impl<T> HeldOnce<T> {
    /// construct one deliberately held result.
    const fn new(value: T) -> Self {
        Self {
            value: Some(value),
            yielded: false,
        }
    }
}

impl<T: Unpin> Future for HeldOnce<T> {
    type Output = T;

    /// publish only after one observable pending poll.
    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        // preserve one held owner or lease-service turn before settlement
        if !self.yielded {
            self.yielded = true;
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        Poll::Ready(self.value.take().expect("held result already consumed"))
    }
}

/// poll only controlled fixture futures with a bounded pending allowance.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit auth, owner and held lease ports to advance without an executor
    for _ in 0..24 {
        // return the first controlled terminal value
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("operation-run fixture remained pending")
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// return one validated owner subject through the existing auth boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(100.0),
            subject: Some("auth0|owner".into()),
        }))
    }

    /// keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// obtain one verified user without constructing private auth fields.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://ferry.fyi/api/admin/operations/wsf-refresh/run",
        },
        &mut Proof,
    ))
    .unwrap();
    // retain only an actual verified user decision
    match decision {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("owner fixture did not produce a verified user")
        }
    }
}

#[derive(Clone, Copy)]
enum RunMode {
    Failure,
    LeaseConflict,
}

struct Effects {
    owner: bool,
    mode: RunMode,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// construct one isolated held operation fixture.
    const fn new(owner: bool, mode: RunMode) -> Self {
        Self {
            owner,
            mode,
            trace: Mutex::new(Vec::new()),
        }
    }

    /// copy the current observable call order.
    fn trace(&self) -> Vec<String> {
        self.trace.lock().unwrap().clone()
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// freeze the owner-cache clock for deterministic requests.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return one held token-bound owner or nonowner identity.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace.lock().unwrap().push("owner".into());
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        HeldOnce::new(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|owner".into(),
        }))
    }

    /// keep compatibility lookup unreachable after authoritative identity.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// compare only controlled fixture bytes through the required confirmation port.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirmation".into());
        provided == expected
    }
}

impl AdminOperationsEffects for Effects {
    type ServiceError = ();

    /// reject registry reads from this run-only fixture.
    fn operation_states(
        &self,
    ) -> impl Future<Output = Result<Vec<AdminOperationState>, Self::ServiceError>> + Send {
        ready(Err(()))
    }

    /// retain one typed lease request without executing any job body.
    fn run_operation(
        &self,
        operation: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        self.trace
            .lock()
            .unwrap()
            .push(format!("lease:{}", operation.as_str()));
        let result = match self.mode {
            RunMode::Failure => Err(()),
            RunMode::LeaseConflict => Ok(AdminOperationRunResult {
                operation: operation_state(operation),
                started: false,
            }),
        };
        HeldOnce::new(result)
    }
}

pub(in crate::api) struct Status {
    pub(in crate::api) calls: usize,
}

impl AdminOperationsRouteStatusPort for Status {
    /// return one stable final status after the route owner settles.
    fn wsf_status(&mut self) -> WsfStatus {
        self.calls += 1;
        STATUS
    }
}

/// build one inert lease state without any executable job value.
fn operation_state(operation: AdminOperationName) -> AdminOperationState {
    AdminOperationState {
        can_run: true,
        description: "inert lease conflict".into(),
        ended_at: None,
        error: None,
        lease_expires_at: Some("2026-11-26T18:00:00.000Z".into()),
        last_run_at: None,
        operation,
        result: None,
        started_at: Some("2026-11-26T17:59:00.000Z".into()),
        status: AdminOperationStatus::Running,
        trigger: "admin".into(),
    }
}

/// build one exact typed-confirmation request body.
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
    ])
}

/// build one distinguishable body for custody assertions
fn custody_body(marker: &str) -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![(
        "custody".into(),
        AdminConfirmationJsonValue::String(marker.into()),
    )])
}

/// execute one selected operation route through inert owner and lease ports.
fn execute(
    target: &'static str,
    body: AdminTypedConfirmationBody,
    effects: &Effects,
) -> OrdinaryAdminOperationRunResponse<'static> {
    let user = verified_user();
    let authorizer = OwnerAuthorizer::new();
    let mut status = Status { calls: 0 };
    let result = settle(execute_ordinary_admin_operation_run(
        admitted(target),
        OrdinaryRuntimeEnvironment::Production,
        body,
        OrdinaryAdminOperationRunPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: &mut status,
        },
    ))
    .unwrap();
    assert_eq!(status.calls, 1);
    let OrdinaryAdminOperationRunApplication::Response(response) = result else {
        panic!("canonical operation-run route was not consumed")
    };
    response
}

/// exact allowlisted operation reaches only the held failing lease owner.
#[test]
fn allowlisted_run_preserves_confirmation_and_typed_lease_request() {
    let effects = Effects::new(true, RunMode::Failure);
    let response = execute(
        "/api/admin/operations/wsf-refresh/run",
        confirmation_body("run-operation", "wsf-refresh"),
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace(),
        ["owner", "confirmation", "lease:wsf-refresh"]
    );
    assert_eq!(plan.buffered.status, 500);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
}

/// held active lease returns the existing conflict projection without job execution.
#[test]
fn active_lease_preserves_conflict_response() {
    let effects = Effects::new(true, RunMode::LeaseConflict);
    let response = execute(
        "/api/admin/operations/schedule-refresh/run",
        confirmation_body("run-operation", "schedule-refresh"),
        &effects,
    );
    assert_eq!(
        effects.trace(),
        ["owner", "confirmation", "lease:schedule-refresh"]
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 409);
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"started\":false"));
    assert!(body.contains("\"status\":\"running\""));
}

/// wrong confirmation stops before the lease owner.
#[test]
fn wrong_confirmation_stops_before_lease_request() {
    let effects = Effects::new(true, RunMode::Failure);
    let response = execute(
        "/api/admin/operations/wsf-refresh/run",
        confirmation_body("clear-cache", "wsf-refresh"),
        &effects,
    );
    assert_eq!(effects.trace(), ["owner"]);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 400);
}

/// unknown command text remains hidden behind owner-first route policy.
#[test]
fn unknown_operation_stops_before_lease_request() {
    let effects = Effects::new(true, RunMode::Failure);
    let response = execute(
        "/api/admin/operations/unknown-operation/run",
        confirmation_body("run-operation", "unknown-operation"),
        &effects,
    );
    assert_eq!(effects.trace(), ["owner"]);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 404);
}

/// nonowner identity stops before confirmation and allowlist disclosure.
#[test]
fn nonowner_stops_before_confirmation_and_lease_request() {
    let effects = Effects::new(false, RunMode::Failure);
    let response = execute(
        "/api/admin/operations/wsf-refresh/run",
        confirmation_body("run-operation", "wsf-refresh"),
        &effects,
    );
    assert_eq!(effects.trace(), ["owner"]);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 403);
}

/// unrelated confirmed safe actions remain with their distinct application.
#[test]
fn unrelated_safe_action_route_is_returned_unchanged() {
    let effects = Effects::new(true, RunMode::Failure);
    let user = verified_user();
    let authorizer = OwnerAuthorizer::new();
    let mut status = Status { calls: 0 };
    let result = settle(execute_ordinary_admin_operation_run(
        admitted("/api/admin/test-confirmed-safe-action"),
        OrdinaryRuntimeEnvironment::Production,
        AdminTypedConfirmationBody::Other,
        OrdinaryAdminOperationRunPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: &mut status,
        },
    ))
    .unwrap();
    let OrdinaryAdminOperationRunApplication::Other { request, body } = result else {
        panic!("operation-run application consumed safe-action route")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/test-confirmed-safe-action"
    );
    assert!(effects.trace().is_empty());
    assert_eq!(status.calls, 0);
    assert!(body == AdminTypedConfirmationBody::Other);
}

/// output an already admitted inert lease-conflict result without starting any job.
#[test]
fn admitted_operation_terminal_writes_held_lease_conflict() {
    use crate::http::buffered_response_writer::tests::{Event, Sink};
    let effects = Effects::new(true, RunMode::LeaseConflict);
    let user = verified_user();
    let authorizer = OwnerAuthorizer::new();
    let mut status = Status { calls: 0 };
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_admin_operation_run_terminal(
        OrdinaryParsedDispatch::Admitted(admitted("/api/admin/operations/schedule-refresh/run")),
        OrdinaryRuntimeEnvironment::Production,
        confirmation_body("run-operation", "schedule-refresh"),
        OrdinaryAdminOperationRunPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(
        effects.trace(),
        ["owner", "confirmation", "lease:schedule-refresh"]
    );
    assert_eq!(sink.events.first(), Some(&Event::Status(409)));
    assert!(
        matches!(sink.events.last(), Some(Event::End(Some(body))) if std::str::from_utf8(body).unwrap().contains("\"started\":false"))
    );
}

/// retain the exact body for every unselected outcome
#[test]
fn operation_terminal_preserves_all_unselected_body_custody() {
    use crate::http::buffered_response_writer::tests::Sink;

    let preflight = bodyless_decoded("OPTIONS", "/api/admin/operations/wsf-refresh/run")
        .admit(
            OrdinaryApiOriginInput {
                origin_header: Some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.92").unwrap(),
                now_ms: 1_000,
                partition_digest: [9, 2, 9, 2, 9, 2],
            },
            &OrdinaryApiRateLimits::default(),
            || STATUS,
        )
        .unwrap();
    assert!(matches!(
        preflight,
        OrdinaryParsedDispatch::PreflightHeld { .. }
    ));
    let inconsistent = OrdinaryParsedDispatch::InconsistentSelection(bodyless_decoded(
        "GET",
        "/api/admin/operations",
    ));
    let cases = [
        (
            "unrelated",
            OrdinaryParsedDispatch::Admitted(admitted("/api/admin/test-confirmed-safe-action")),
        ),
        (
            "malformed",
            OrdinaryParsedDispatch::Admitted(admitted("/api/admin/operations/wsf%ZZ/run")),
        ),
        ("preflight", preflight),
        ("terminal", quota_terminal()),
        ("inconsistent", inconsistent),
    ];
    // exercise every independent custody return without invoking effects
    for (marker, dispatch) in cases {
        let effects = Effects::new(true, RunMode::Failure);
        let user = verified_user();
        let authorizer = OwnerAuthorizer::new();
        let mut status = Status { calls: 0 };
        let mut sink = Sink::default();
        let handoff = settle(execute_ordinary_admin_operation_run_terminal(
            dispatch,
            OrdinaryRuntimeEnvironment::Production,
            custody_body(marker),
            OrdinaryAdminOperationRunPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &effects,
                status: &mut status,
            },
            Freshness::default(),
            &mut sink,
        ))
        .unwrap()
        .expect("unselected operation-run request lost body custody");
        assert!(handoff.body == custody_body(marker));
        assert!(effects.trace().is_empty());
        assert_eq!(status.calls, 0);
        assert!(sink.events.is_empty());
    }
}

struct FailingSink;

impl BufferedResponseSink for FailingSink {
    type Error = &'static str;

    /// refuse the first selected response operation
    fn status(&mut self, _: u16) -> Result<(), Self::Error> {
        Err("sink failure")
    }

    /// reject headers after the status refusal
    fn set(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("status refusal must stop operation-run output")
    }

    /// reject appended headers after the status refusal
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("status refusal must stop operation-run output")
    }

    /// reject vary output after the status refusal
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        panic!("status refusal must stop operation-run output")
    }

    /// reject removal after the status refusal
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        panic!("status refusal must stop operation-run output")
    }

    /// reject body output after the status refusal
    fn end(&mut self, _: Option<&[u8]>) -> Result<(), Self::Error> {
        panic!("status refusal must stop operation-run output")
    }
}

/// keep selected sink refusal terminal after effects
#[test]
fn operation_terminal_output_refusal_never_replays() {
    let effects = Effects::new(true, RunMode::LeaseConflict);
    let user = verified_user();
    let authorizer = OwnerAuthorizer::new();
    let mut status = Status { calls: 0 };
    let failure = settle(execute_ordinary_admin_operation_run_terminal(
        OrdinaryParsedDispatch::Admitted(admitted("/api/admin/operations/schedule-refresh/run")),
        OrdinaryRuntimeEnvironment::Production,
        confirmation_body("run-operation", "schedule-refresh"),
        OrdinaryAdminOperationRunPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut FailingSink,
    ));
    assert!(matches!(
        failure,
        Err(OrdinaryTerminalError::Output("sink failure"))
    ));
    assert_eq!(
        effects.trace(),
        ["owner", "confirmation", "lease:schedule-refresh"]
    );
    assert_eq!(status.calls, 1);
}
