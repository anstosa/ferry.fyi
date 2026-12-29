use std::{
    future::{Future, ready},
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        admin_force_sign_out_route::{
            AdminAuth0RevocationCapability, AdminAuth0RevocationResult,
            AdminForceSignOutTransaction,
        },
        admin_user_data_delete::AdminUserDataDeleteEffectOutcome,
    },
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::{AdminConfirmationJsonValue, AdminTypedConfirmationBody},
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::OwnerIdentity,
        application_revocation::{
            RevocationIdentityEffects, RevocationWatermark, RevocationWriteEffects,
            RevocationWriteScope,
        },
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{
            BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink,
            tests::{Event, Sink},
        },
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            OrdinaryParsedDispatch, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const BODY: &[u8] = br#"{"decoded":"outside-application"}"#;
const SUBJECT: &str = "auth0|target";
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because fixture bodies use identity transfer.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected admin user mutation codec")
    }

    /// reject codec completion because fixture bodies use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected admin user mutation codec completion")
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

/// complete ordinary ingress, framing, parsing and admission for one mutation request.
fn admitted(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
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
        panic!("admin user mutation body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("admin user mutation framing failed"));
    let decoded = representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("admin user mutation parsing failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.82").unwrap(),
                now_ms: 1_000,
                partition_digest: [8, 2, 8, 2, 8, 2],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("admin user mutation did not reach the application")
    };
    request
}

/// Complete bodyless ordinary parsing and retain the actual held preflight outcome.
fn bodyless_parsed(
    method: &'static str,
    target: &'static str,
) -> OrdinaryParsedDispatch<'static, ()> {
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
        panic!("bodyless admin user mutation did not complete admission")
    };
    let decoded = body
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("bodyless admin user mutation parsing failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.82").unwrap(),
                now_ms: 1_000,
                partition_digest: [8, 2, 8, 2, 8, 2],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// retain one inert effect for a poll before publishing its controlled failure.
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
        // preserve one held owner or persistence turn before settlement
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
    // permit auth, owner and held mutation ports to advance without an executor
    for _ in 0..24 {
        // return the first controlled terminal value
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("admin user mutation fixture remained pending")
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
            request_url: "https://ferry.fyi/api/admin/users/auth0%7Ctarget/force-sign-out",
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

pub(in crate::api) struct Effects {
    owner: bool,
    trace: Arc<Mutex<Vec<String>>>,
}

impl Effects {
    /// construct one isolated owner and data-deletion fixture.
    pub(in crate::api) fn new(owner: bool, trace: Arc<Mutex<Vec<String>>>) -> Self {
        Self { owner, trace }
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

impl AdminUserDataDeleteEffects for Effects {
    /// hold the decoded subject and return only a failed data-only result.
    fn delete_owner_user_data(
        &self,
        subject: String,
    ) -> impl Future<Output = AdminUserDataDeleteEffectOutcome> + Send {
        self.trace.lock().unwrap().push(format!("delete:{subject}"));
        HeldOnce::new(AdminUserDataDeleteEffectOutcome::Failed)
    }
}

pub(in crate::api) struct HeldTransaction;

impl RevocationIdentityEffects for HeldTransaction {
    type Error = ();

    /// expose no subject digest because the held database never yields a transaction.
    fn subject_digest(&mut self, _: &str) -> Result<Option<[u8; 32]>, Self::Error> {
        Err(())
    }
}

impl RevocationWriteEffects for HeldTransaction {
    /// reject any unreachable watermark write from the inert transaction fixture.
    fn upsert(
        &mut self,
        _: [u8; 32],
        _: RevocationWatermark,
        _: RevocationWriteScope,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }
}

impl AdminForceSignOutTransaction for HeldTransaction {
    /// reject unreachable installation cleanup on the inert transaction
    fn detach_notification_installations(&mut self, _: &str) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }

    /// reject any unreachable lock request from the inert transaction fixture.
    fn acquire_subject_authorization_lock(
        &mut self,
        _: i32,
        _: i32,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }

    /// reject any unreachable commit from the inert transaction fixture.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }

    /// reject any unreachable rollback from the inert transaction fixture.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }

    /// reject any unreachable failed-commit disposal from the inert transaction fixture.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }

    /// reject any unreachable failed-rollback disposal from the inert transaction fixture.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }
}

pub(in crate::api) struct HeldDatabase {
    trace: Arc<Mutex<Vec<String>>>,
}

impl HeldDatabase {
    /// construct one test-only held database over a shared trace.
    pub(in crate::api) fn new(trace: Arc<Mutex<Vec<String>>>) -> Self {
        Self { trace }
    }
}

impl AdminForceSignOutDatabase for HeldDatabase {
    type Error = ();
    type Transaction = HeldTransaction;

    /// hold one begin request and fail before any revocation transaction exists.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.trace.lock().unwrap().push("begin".into());
        HeldOnce::new(Err(()))
    }
}

pub(in crate::api) struct HeldAuth0 {
    trace: Arc<Mutex<Vec<String>>>,
}

impl HeldAuth0 {
    /// construct one test-only held provider over a shared trace.
    pub(in crate::api) fn new(trace: Arc<Mutex<Vec<String>>>) -> Self {
        Self { trace }
    }
}

impl AdminForceSignOutAuth0Effects for HeldAuth0 {
    /// record an invalid provider reach while returning only unavailable capabilities.
    fn revoke_auth0_user_credentials<'effect>(
        &'effect mut self,
        _: &'effect str,
    ) -> impl Future<Output = AdminAuth0RevocationResult> + Send + 'effect {
        self.trace.lock().unwrap().push("unexpected-auth0".into());
        HeldOnce::new(AdminAuth0RevocationResult {
            device_credentials: AdminAuth0RevocationCapability::Unavailable,
            sessions: AdminAuth0RevocationCapability::Unavailable,
        })
    }
}

pub(in crate::api) struct Status {
    calls: usize,
    trace: Arc<Mutex<Vec<String>>>,
}

impl Status {
    /// construct one test-only status port over a shared trace.
    pub(in crate::api) fn new(trace: Arc<Mutex<Vec<String>>>) -> Self {
        Self { calls: 0, trace }
    }

    /// return the number of final status samples.
    pub(in crate::api) const fn calls(&self) -> usize {
        self.calls
    }
}

impl AdminForceSignOutStatusPort for Status {
    /// sample one stable final status after the route owner settles.
    fn wsf_status(&mut self) -> WsfStatus {
        self.calls += 1;
        self.trace.lock().unwrap().push("status".into());
        STATUS
    }
}

/// build one exact route-shaped typed confirmation body.
fn confirmation_body(action: &str, valid_phrase: bool) -> AdminTypedConfirmationBody {
    let target = format!("user:{SUBJECT}");
    let confirmation = if valid_phrase {
        format!("CONFIRM {action} {target}")
    } else {
        "invalid phrase".into()
    };
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String(action.into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(confirmation),
        ),
        ("target".into(), AdminConfirmationJsonValue::String(target)),
    ])
}

/// execute one selected route with only held failure effects.
fn execute(
    method: &'static str,
    target: &'static str,
    body: AdminTypedConfirmationBody,
    owner: bool,
) -> (
    OrdinaryAdminUserMutationApplication<'static, ()>,
    Vec<String>,
    usize,
) {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Effects::new(owner, Arc::clone(&trace));
    let mut database = HeldDatabase {
        trace: Arc::clone(&trace),
    };
    let mut auth0 = HeldAuth0 {
        trace: Arc::clone(&trace),
    };
    let mut status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let user = verified_user();
    let authorizer = OwnerAuthorizer::new();
    let result = settle(execute_ordinary_admin_user_mutation(
        admitted(method, target),
        OrdinaryRuntimeEnvironment::Production,
        body,
        OrdinaryAdminUserMutationPorts {
            authorizer: &authorizer,
            user: &user,
            now_ms: 1_795_608_000_000,
            configured_lifetime_seconds: None,
            confirmation_effects: &effects,
            deletion_effects: &effects,
            database: &mut database,
            auth0: &mut auth0,
            status: &mut status,
        },
    ))
    .unwrap();
    let calls = status.calls;
    let observed = trace.lock().unwrap().clone();
    (result, observed, calls)
}

/// Bounded terminal result retaining an unselected typed sidecar.
type TerminalResult<E> =
    Result<Option<OrdinaryAdminUserMutationHandoff<'static, ()>>, OrdinaryTerminalError<E>>;

/// Result and inert effect observations from one terminal execution.
type TerminalExecution<E> = (TerminalResult<E>, Vec<String>, usize);

/// Execute one terminal fixture with only the supplied held output owner.
fn execute_terminal<O: BufferedResponseSink>(
    dispatch: OrdinaryParsedDispatch<'static, ()>,
    body: AdminTypedConfirmationBody,
    owner: bool,
    output: &mut O,
) -> TerminalExecution<O::Error> {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Effects::new(owner, Arc::clone(&trace));
    let mut database = HeldDatabase {
        trace: Arc::clone(&trace),
    };
    let mut auth0 = HeldAuth0 {
        trace: Arc::clone(&trace),
    };
    let mut status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let user = verified_user();
    let authorizer = OwnerAuthorizer::new();
    let result = settle(execute_ordinary_admin_user_mutation_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        body,
        OrdinaryAdminUserMutationPorts {
            authorizer: &authorizer,
            user: &user,
            now_ms: 1_795_608_000_000,
            configured_lifetime_seconds: None,
            confirmation_effects: &effects,
            deletion_effects: &effects,
            database: &mut database,
            auth0: &mut auth0,
            status: &mut status,
        },
        Freshness::default(),
        output,
    ));
    let calls = status.calls;
    let observed = trace.lock().unwrap().clone();
    (result, observed, calls)
}

/// Build a semantically distinguishable non-clone sidecar for custody assertions.
fn custody_body(marker: &str) -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![(
        "custody".into(),
        AdminConfirmationJsonValue::String(marker.into()),
    )])
}

/// Refuse the first physical output operation and reject any replay after it.
struct RejectOutput {
    status_calls: usize,
}

impl BufferedResponseSink for RejectOutput {
    type Error = &'static str;

    /// Fail the first output operation after retaining its single attempt.
    fn status(&mut self, _: u16) -> Result<(), Self::Error> {
        self.status_calls += 1;
        Err("sink refusal")
    }

    /// No field write may follow the rejected status.
    fn set(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("field write followed rejected status")
    }

    /// No appended field may follow the rejected status.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("field append followed rejected status")
    }

    /// No variance update may follow the rejected status.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        panic!("variance update followed rejected status")
    }

    /// No entity removal may follow the rejected status.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        panic!("entity removal followed rejected status")
    }

    /// No terminal body may follow the rejected status.
    fn end(&mut self, _: Option<&[u8]>) -> Result<(), Self::Error> {
        panic!("body write followed rejected status")
    }
}

/// preserve decoded subject and stop at the held data-only failure.
#[test]
fn data_delete_reaches_only_held_data_failure() {
    let (result, trace, calls) = execute(
        "DELETE",
        "/api/admin/users/auth0%7Ctarget",
        confirmation_body("delete-user-data", true),
        true,
    );
    let OrdinaryAdminUserMutationApplication::Response(response) = result else {
        panic!("canonical data-delete route was not consumed")
    };
    assert_eq!(response.kind, OrdinaryAdminUserMutationKind::DataDelete);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 500);
    assert_eq!(
        trace,
        ["owner", "confirmation", "delete:auth0|target", "status"]
    );
    assert_eq!(calls, 1);
}

/// preserve force-sign-out confirmation and stop at the held database begin failure.
#[test]
fn force_sign_out_reaches_only_held_database_failure() {
    let (result, trace, calls) = execute(
        "POST",
        "/api/admin/users/auth0%7Ctarget/force-sign-out",
        confirmation_body("force-sign-out", true),
        true,
    );
    let OrdinaryAdminUserMutationApplication::Response(response) = result else {
        panic!("canonical force-sign-out route was not consumed")
    };
    assert_eq!(response.kind, OrdinaryAdminUserMutationKind::ForceSignOut);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 500);
    assert_eq!(trace, ["owner", "confirmation", "begin", "status"]);
    assert_eq!(calls, 1);
}

/// reject wrong data-delete confirmation before the deletion port.
#[test]
fn wrong_data_delete_confirmation_stops_before_deletion() {
    let (result, trace, calls) = execute(
        "DELETE",
        "/api/admin/users/auth0%7Ctarget",
        confirmation_body("delete-user-data", false),
        true,
    );
    let OrdinaryAdminUserMutationApplication::Response(response) = result else {
        panic!("data-delete confirmation response was not consumed")
    };
    assert_eq!(response.plan(Freshness::default()).buffered.status, 400);
    assert_eq!(trace, ["owner", "status"]);
    assert_eq!(calls, 1);
}

/// reject wrong force-sign-out confirmation before database or provider ports.
#[test]
fn wrong_force_sign_out_confirmation_stops_before_revocation() {
    let (result, trace, calls) = execute(
        "POST",
        "/api/admin/users/auth0%7Ctarget/force-sign-out",
        confirmation_body("force-sign-out", false),
        true,
    );
    let OrdinaryAdminUserMutationApplication::Response(response) = result else {
        panic!("force-sign-out confirmation response was not consumed")
    };
    assert_eq!(response.plan(Freshness::default()).buffered.status, 400);
    assert_eq!(trace, ["owner", "status"]);
    assert_eq!(calls, 1);
}

/// reject a nonowner before confirmation and every mutation effect.
#[test]
fn nonowner_stops_before_user_mutation_effects() {
    let (result, trace, calls) = execute(
        "DELETE",
        "/api/admin/users/auth0%7Ctarget",
        confirmation_body("delete-user-data", true),
        false,
    );
    let OrdinaryAdminUserMutationApplication::Response(response) = result else {
        panic!("nonowner response was not consumed")
    };
    assert_eq!(response.plan(Freshness::default()).buffered.status, 403);
    assert_eq!(trace, ["owner", "status"]);
    assert_eq!(calls, 1);
}

/// return an unrelated confirmed owner route unchanged without touching effects.
#[test]
fn unrelated_safe_action_route_is_returned_unchanged() {
    let (result, trace, calls) = execute(
        "POST",
        "/api/admin/test-confirmed-safe-action",
        confirmation_body("force-sign-out", true),
        true,
    );
    let OrdinaryAdminUserMutationApplication::Other(request) = result else {
        panic!("user mutation application consumed an unrelated safe action")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/test-confirmed-safe-action"
    );
    assert!(trace.is_empty());
    assert_eq!(calls, 0);
}

/// The terminal selects each canonical mutation, writes once, and releases custody.
#[test]
fn terminal_writes_data_delete_and_force_sign_out_once() {
    // exercise each exact registered mutation independently
    for (method, target, body, expected_trace) in [
        (
            "DELETE",
            "/api/admin/users/auth0%7Ctarget",
            confirmation_body("delete-user-data", true),
            vec![
                "owner".to_string(),
                "confirmation".to_string(),
                "delete:auth0|target".to_string(),
                "status".to_string(),
            ],
        ),
        (
            "POST",
            "/api/admin/users/auth0%7Ctarget/force-sign-out",
            confirmation_body("force-sign-out", true),
            vec![
                "owner".to_string(),
                "confirmation".to_string(),
                "begin".to_string(),
                "status".to_string(),
            ],
        ),
    ] {
        let mut sink = Sink::default();
        let (result, trace, calls) = execute_terminal(
            OrdinaryParsedDispatch::Admitted(admitted(method, target)),
            body,
            true,
            &mut sink,
        );

        assert!(result.unwrap().is_none());
        assert_eq!(trace, expected_trace);
        assert_eq!(calls, 1);
        assert_eq!(sink.events.first(), Some(&Event::Status(500)));
        assert!(matches!(sink.events.last(), Some(Event::End(Some(_)))));
    }
}

/// Every unselected or held request returns its exact typed sidecar without effects.
#[test]
fn terminal_preserves_unselected_preflight_and_malformed_body_custody() {
    // exercise each custody-preserving handoff independently
    for (marker, dispatch, expected_target, preflight) in [
        (
            "unselected",
            OrdinaryParsedDispatch::Admitted(admitted(
                "POST",
                "/api/admin/test-confirmed-safe-action",
            )),
            "/api/admin/test-confirmed-safe-action",
            false,
        ),
        (
            "preflight",
            bodyless_parsed("OPTIONS", "/api/admin/users/auth0%7Ctarget"),
            "/api/admin/users/auth0%7Ctarget",
            true,
        ),
        (
            "malformed",
            OrdinaryParsedDispatch::Admitted(admitted("DELETE", "/api/admin/users/auth0%ZZtarget")),
            "/api/admin/users/auth0%ZZtarget",
            false,
        ),
    ] {
        let mut sink = Sink::default();
        let (result, trace, calls) =
            execute_terminal(dispatch, custody_body(marker), true, &mut sink);
        let handoff = result
            .unwrap()
            .expect("unselected user mutation lost custody");

        assert!(handoff.body == custody_body(marker));
        match handoff.dispatch {
            OrdinaryParsedDispatch::Admitted(request) => {
                assert!(!preflight);
                assert_eq!(request.ingress().request().target, expected_target);
            }
            OrdinaryParsedDispatch::PreflightHeld { .. } => {
                assert!(preflight);
            }
            OrdinaryParsedDispatch::Terminal { .. }
            | OrdinaryParsedDispatch::InconsistentSelection(_) => {
                panic!("unselected user mutation changed parser ownership")
            }
        }
        assert!(trace.is_empty());
        assert_eq!(calls, 0);
        assert!(sink.events.is_empty());
    }
}

/// A selected security refusal is written once and never falls through to another owner.
#[test]
fn terminal_security_refusal_is_terminal() {
    let mut sink = Sink::default();
    let (result, trace, calls) = execute_terminal(
        OrdinaryParsedDispatch::Admitted(admitted("DELETE", "/api/admin/users/auth0%7Ctarget")),
        confirmation_body("delete-user-data", true),
        false,
        &mut sink,
    );

    assert!(result.unwrap().is_none());
    assert_eq!(trace, ["owner", "status"]);
    assert_eq!(calls, 1);
    assert_eq!(sink.events.first(), Some(&Event::Status(403)));
    assert!(matches!(sink.events.last(), Some(Event::End(Some(_)))));
}

/// An output refusal surfaces once without replaying the completed mutation.
#[test]
fn terminal_output_refusal_never_replays() {
    let mut sink = RejectOutput { status_calls: 0 };
    let (result, trace, calls) = execute_terminal(
        OrdinaryParsedDispatch::Admitted(admitted("DELETE", "/api/admin/users/auth0%7Ctarget")),
        confirmation_body("delete-user-data", true),
        true,
        &mut sink,
    );

    assert!(matches!(
        result,
        Err(OrdinaryTerminalError::Output("sink refusal"))
    ));
    assert_eq!(
        trace,
        ["owner", "confirmation", "delete:auth0|target", "status"]
    );
    assert_eq!(calls, 1);
    assert_eq!(sink.status_calls, 1);
}
