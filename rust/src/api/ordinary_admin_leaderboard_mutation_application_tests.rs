use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        admin_business_ordinary_dispatch::AdminBusinessDispatchBody,
        admin_leaderboard_moderation::{
            AdminLeaderboardDeleteResult, AdminLeaderboardHiddenResult, AdminLeaderboardMetrics,
            AdminLeaderboardQueryValue, AdminLeaderboardResetResult, AdminLeaderboardSubjectQuery,
            AdminLeaderboardSubjectRequest, AdminLeaderboardSubjectState,
        },
        admin_operations_route::{
            AdminOperationName, AdminOperationRunResult, AdminOperationState, AdminOperationStatus,
        },
    },
    contract::generated_admin::AdminConfirmationAction,
    http::{
        admin_typed_confirmation::{
            AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
        },
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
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

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};
const BODY: &[u8] = br#"{"decoded":"outside-application"}"#;

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because typed confirmation input is already supplied.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected mutation codec")
    }

    /// reject codec completion because fixtures contain no transport body.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected mutation codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject JSON parsing because the exact typed body is supplied separately.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected mutation parser")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// Observe framed bytes while typed moderation decoding remains outside this application.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(())
    }
}

/// complete actual ordinary admission for one already-decoded admin request.
fn admitted<'request>(
    method: &'request str,
    target: &'request str,
) -> BoundOrdinaryApplicationRequest<'request, ()> {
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
        panic!("admin leaderboard mutation did not select bounded admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("typed mutation decoding failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.65").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 5, 6, 5, 6, 5],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("admin leaderboard mutation did not reach the application")
    };
    request
}

/// Complete bodyless parsing while retaining a pre-admission owner for handoff tests.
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
        panic!("bodyless moderation request did not complete parsing")
    };
    body.decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless moderation parsing failed"))
}

/// Complete one framed ordinary request before the shared rate policy runs.
fn decoded_mutation(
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
        panic!("ordinary mutation fixture body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    reader
        .end()
        .unwrap_or_else(|_| panic!("ordinary mutation framing failed"))
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("ordinary mutation parsing failed"))
}

/// Produce one actual held preflight without entering the mutation application.
fn preflight() -> OrdinaryParsedDispatch<'static, ()> {
    bodyless_decoded("OPTIONS", "/api/admin/leaderboards/rebuild")
        .admit(
            OrdinaryApiOriginInput {
                origin_header: Some("https://ferry.fyi"),
                requested_method: Some("POST"),
                requested_headers: None,
                trusted_origins: &["https://ferry.fyi"],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.65").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 5, 6, 5, 6, 5],
            },
            &OrdinaryApiRateLimits::default(),
            || STATUS,
        )
        .unwrap()
}

/// Produce the exact second-request ordinary quota terminal used by parser tests.
fn quota_terminal() -> OrdinaryParsedDispatch<'static, ()> {
    let limits = OrdinaryApiRateLimits::new(OrdinaryApiLimitOverrides {
        ad_measurement: Some("1"),
        ..Default::default()
    });
    let origin = OrdinaryApiOriginInput {
        origin_header: Some("https://ferry.fyi"),
        requested_method: None,
        requested_headers: None,
        trusted_origins: &[],
    };
    let rate = || OrdinaryApiRateInput {
        partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
        now_ms: 1_000,
        partition_digest: [0; 6],
    };
    let first = decoded_mutation("POST", "/api/ads/exposures")
        .admit(origin, rate(), &limits, || STATUS)
        .unwrap();
    assert!(matches!(first, OrdinaryParsedDispatch::Admitted(_)));
    decoded_mutation("POST", "/api/ads/exposures")
        .admit(origin, rate(), &limits, || STATUS)
        .unwrap()
}

/// poll one source-only future whose in-memory effects settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("admin leaderboard mutation fixture remained pending"),
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// return one validated subject through the existing authentication boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(104.0),
            subject: Some("auth0|moderation-owner".into()),
        }))
    }

    /// keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|moderation-owner");
        assert_eq!(issued_at_seconds, 104.0);
        ready(Ok(false))
    }
}

/// obtain an unforgeable verified user without constructing private auth fields.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("moderation-owner-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://ferry.fyi/api/admin/leaderboards/rebuild",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("owner fixture did not produce a verified user")
    };
    user
}

/// build one exact route-owned typed confirmation body.
fn confirmed(action: AdminConfirmationAction, target: &str) -> AdminBusinessDispatchInput {
    let action = action.as_str();
    AdminBusinessDispatchInput {
        body: AdminBusinessDispatchBody::AdminConfirmation(AdminTypedConfirmationBody::Object(
            vec![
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
            ],
        )),
        leaderboard_subject_query: AdminLeaderboardSubjectQuery {
            limit: AdminLeaderboardQueryValue::Missing,
            offset: AdminLeaderboardQueryValue::Missing,
        },
    }
}

/// Build one semantically unique non-clone business-admin sidecar for custody assertions.
fn custody_input(marker: &str) -> AdminBusinessDispatchInput {
    AdminBusinessDispatchInput {
        body: AdminBusinessDispatchBody::AdminConfirmation(AdminTypedConfirmationBody::Object(
            vec![(
                "custody".into(),
                AdminConfirmationJsonValue::String(marker.into()),
            )],
        )),
        leaderboard_subject_query: AdminLeaderboardSubjectQuery {
            limit: AdminLeaderboardQueryValue::Missing,
            offset: AdminLeaderboardQueryValue::Missing,
        },
    }
}

/// Assert and consume one exact custody marker without cloning its decoded body.
fn assert_custody_marker(input: AdminBusinessDispatchInput, expected: &str) {
    let AdminBusinessDispatchBody::AdminConfirmation(AdminTypedConfirmationBody::Object(fields)) =
        input.body
    else {
        panic!("leaderboard handoff changed its input profile")
    };
    let [(key, value)] = fields.as_slice() else {
        panic!("leaderboard handoff changed its custody field count")
    };
    assert_eq!(key, "custody");
    assert!(*value == AdminConfirmationJsonValue::String(expected.into()));
}

/// return one source-shaped rebuild result without running an operation.
fn operation_result() -> AdminOperationRunResult {
    AdminOperationRunResult {
        operation: AdminOperationState {
            can_run: false,
            description: "Rebuild leaderboard aggregates".into(),
            ended_at: None,
            error: None,
            lease_expires_at: Some("2026-11-26T16:05:00.000Z".into()),
            last_run_at: None,
            operation: AdminOperationName::LeaderboardRebuild,
            result: None,
            started_at: Some("2026-11-26T16:00:00.000Z".into()),
            status: AdminOperationStatus::Running,
            trigger: "administrator".into(),
        },
        started: true,
    }
}

struct Effects {
    owner: bool,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// construct one isolated owner moderation fixture.
    const fn new(owner: bool) -> Self {
        Self {
            owner,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// freeze the owner-cache clock for deterministic mutations.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return only the selected token-bound identity before confirmation.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "moderation-owner-token");
        self.trace.lock().unwrap().push("owner".into());
        // select the owner or denial fixture without changing authorization policy
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|moderation-owner".into(),
        }))
    }

    /// keep compatibility lookup unreachable after authoritative user-info.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// compare the normal fixture phrase through the existing confirmation boundary.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirmation".into());
        provided == expected
    }
}

impl AdminLeaderboardModerationEffects for Effects {
    type ServiceError = ();

    /// keep aggregate reads inert if mutation selection regresses.
    fn leaderboard_metrics(
        &self,
    ) -> impl Future<Output = Result<AdminLeaderboardMetrics, Self::ServiceError>> + Send {
        ready(Err(()))
    }

    /// keep subject reads inert if mutation selection regresses.
    fn leaderboard_subject_state<'effect>(
        &'effect self,
        _: AdminLeaderboardSubjectRequest<'effect>,
    ) -> impl Future<Output = Result<AdminLeaderboardSubjectState, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// apply one inert repeat-safe deletion to the decoded check-in id.
    fn delete_leaderboard_checkin<'effect>(
        &'effect self,
        id: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardDeleteResult, Self::ServiceError>> + Send + 'effect
    {
        assert_eq!(id, "9");
        self.trace.lock().unwrap().push("delete:9".into());
        ready(Ok(AdminLeaderboardDeleteResult {
            deleted: true,
            id: id.into(),
        }))
    }

    /// apply the existing shared true exclusion state to the decoded subject.
    fn set_leaderboard_profile_hidden<'effect>(
        &'effect self,
        subject: &'effect str,
        hidden: bool,
    ) -> impl Future<Output = Result<AdminLeaderboardHiddenResult, Self::ServiceError>> + Send + 'effect
    {
        assert!(hidden);
        self.trace.lock().unwrap().push(format!("hidden:{subject}"));
        ready(Ok(AdminLeaderboardHiddenResult {
            hidden,
            subject: subject.into(),
        }))
    }

    /// reset only the decoded subject's derived score inputs.
    fn reset_leaderboard_profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardResetResult, Self::ServiceError>> + Send + 'effect
    {
        self.trace.lock().unwrap().push(format!("reset:{subject}"));
        ready(Ok(AdminLeaderboardResetResult {
            deleted_checkins: 3.0,
            subject: subject.into(),
        }))
    }

    /// preserve membership for only the fixed rebuild operation.
    fn is_admin_operation_name(&self, operation: AdminOperationName) -> bool {
        self.trace.lock().unwrap().push("available".into());
        operation == AdminOperationName::LeaderboardRebuild
    }

    /// return one inert lease result without invoking a runtime operation.
    fn run_admin_operation(
        &self,
        operation: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        assert_eq!(operation, AdminOperationName::LeaderboardRebuild);
        self.trace.lock().unwrap().push("rebuild".into());
        ready(Ok(operation_result()))
    }
}

/// Refuse the first physical output operation and reject any write replay after it.
struct RejectOutput {
    status_calls: usize,
}

impl BufferedResponseSink for RejectOutput {
    type Error = &'static str;

    /// Fail the first physical output attempt after counting it exactly once.
    fn status(&mut self, _: u16) -> Result<(), Self::Error> {
        self.status_calls += 1;
        Err("sink refusal")
    }

    /// Reject every field write after the terminal status refusal.
    fn set(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("field write followed rejected status")
    }

    /// Reject every field append after the terminal status refusal.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("field append followed rejected status")
    }

    /// Reject variance changes after the terminal status refusal.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        panic!("variance write followed rejected status")
    }

    /// Reject entity-field removal after the terminal status refusal.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        panic!("entity removal followed rejected status")
    }

    /// Reject body emission after the terminal status refusal.
    fn end(&mut self, _: Option<&[u8]>) -> Result<(), Self::Error> {
        panic!("body write followed rejected status")
    }
}

/// execute one selected moderation mutation through dispatcher and route owner.
fn execute(
    method: &'static str,
    target: &'static str,
    input: AdminBusinessDispatchInput,
    effects: &Effects,
) -> OrdinaryAdminLeaderboardMutationResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let trace = &effects.trace;
    let mut status = || {
        trace.lock().unwrap().push("status".into());
        STATUS
    };
    let result = settle(execute_ordinary_admin_leaderboard_mutation(
        admitted(method, target),
        OrdinaryRuntimeEnvironment::Production,
        input,
        OrdinaryAdminLeaderboardMutationPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: &mut status,
        },
    ))
    .expect("ordinary admin leaderboard mutation");
    let OrdinaryAdminLeaderboardMutation::Response(response) = result else {
        panic!("admin leaderboard mutation was not selected")
    };
    response
}

/// check-in DELETE preserves confirmation, decoded target and private response headers.
#[test]
fn delete_checkin_preserves_confirmation_and_headers() {
    let effects = Effects::new(true);
    let response = execute(
        "DELETE",
        "/api/admin/leaderboards/checkins/9",
        confirmed(AdminConfirmationAction::DeleteCheckin, "checkin:9"),
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "confirmation", "delete:9", "status"]
    );
    assert_eq!(response.allow_origin, None);
    assert_eq!(response.vary_append, None);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert!(response.rate.is_none());
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.robots, None);
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"deleted\":true"));
    assert!(body.contains("\"id\":\"9\""));
    assert!(!body.contains("CONFIRM"));
    assert!(!body.contains("moderation-owner-token"));
}

/// hide and opt-out preserve distinct confirmations and the shared exclusion effect.
#[test]
fn hide_and_opt_out_preserve_distinct_actions() {
    let cases = [
        (
            "/api/admin/leaderboards/subjects/auth0%7Cperson/hide",
            AdminConfirmationAction::HideLeaderboardProfile,
        ),
        (
            "/api/admin/leaderboards/subjects/auth0%7Cperson/opt-out",
            AdminConfirmationAction::OptOutUser,
        ),
    ];
    // exercise each route-owned action independently
    for (target, action) in cases {
        let effects = Effects::new(true);
        let response = execute(
            "POST",
            target,
            confirmed(action, "user:auth0|person"),
            &effects,
        );
        assert_eq!(
            effects.trace.lock().unwrap().as_slice(),
            ["owner", "confirmation", "hidden:auth0|person", "status"]
        );
        let body = std::str::from_utf8(response.representation()).unwrap();
        assert!(body.contains("\"hidden\":true"));
        assert!(body.contains("\"subject\":\"auth0|person\""));
        assert!(!body.contains("confirmation"));
    }
}

/// subject reset forwards only the decoded subject and returns minimized counts.
#[test]
fn reset_preserves_subject_policy_and_privacy() {
    let effects = Effects::new(true);
    let response = execute(
        "POST",
        "/api/admin/leaderboards/subjects/auth0%7Cperson/reset",
        confirmed(
            AdminConfirmationAction::ResetLeaderboardProfile,
            "user:auth0|person",
        ),
        &effects,
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "confirmation", "reset:auth0|person", "status"]
    );
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"deletedCheckins\":3"));
    assert!(body.contains("\"subject\":\"auth0|person\""));
    assert!(!body.contains("ANSTOSA"));
    assert!(!body.contains("moderation-owner"));
}

/// rebuild preserves fixed registry membership and existing operation result semantics.
#[test]
fn rebuild_preserves_fixed_operation_boundary() {
    let effects = Effects::new(true);
    let response = execute(
        "POST",
        "/api/admin/leaderboards/rebuild",
        confirmed(
            AdminConfirmationAction::RunOperation,
            "operation:leaderboard-rebuild",
        ),
        &effects,
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "confirmation", "available", "rebuild", "status"]
    );
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"started\":true"));
    assert!(body.contains("\"operation\":\"leaderboard-rebuild\""));
}

/// nonowners are rejected before confirmation comparison or moderation effects.
#[test]
fn owner_denial_stops_before_confirmation() {
    let effects = Effects::new(false);
    let response = execute(
        "DELETE",
        "/api/admin/leaderboards/checkins/9",
        confirmed(AdminConfirmationAction::DeleteCheckin, "checkin:9"),
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "status"]
    );
    assert_eq!(plan.buffered.status, 403);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("Administrator access required"));
    assert!(!body.contains("checkin:9"));
}

/// moderation reads return unchanged without owner or service effects.
#[test]
fn moderation_read_returns_to_original_owner() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status = || panic!("read handoff sampled status");
    let result = settle(execute_ordinary_admin_leaderboard_mutation(
        admitted("GET", "/api/admin/leaderboards/metrics"),
        OrdinaryRuntimeEnvironment::Production,
        custody_input("metrics-read"),
        OrdinaryAdminLeaderboardMutationPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: &mut status,
        },
    ))
    .expect("moderation read handoff");
    let OrdinaryAdminLeaderboardMutation::Other { request, input } = result else {
        panic!("mutation application consumed a moderation read")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/leaderboards/metrics"
    );
    assert_custody_marker(input, "metrics-read");
    assert!(effects.trace.lock().unwrap().is_empty());
}

/// connect admitted moderation to its existing inert owner and finalized private writer.
#[test]
fn admitted_moderation_terminal_writes_existing_response() {
    use crate::http::buffered_response_writer::tests::{Event, Sink};
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let effects = Effects::new(true);
    let mut status = || {
        effects.trace.lock().unwrap().push("status".into());
        STATUS
    };
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_admin_leaderboard_mutation_terminal(
        OrdinaryParsedDispatch::Admitted(admitted(
            "POST",
            "/api/admin/leaderboards/subjects/auth0%7Cperson/hide",
        )),
        OrdinaryRuntimeEnvironment::Production,
        confirmed(
            AdminConfirmationAction::HideLeaderboardProfile,
            "user:auth0|person",
        ),
        OrdinaryAdminLeaderboardMutationPorts {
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
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "confirmation", "hidden:auth0|person", "status"]
    );
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert!(
        matches!(sink.events.last(), Some(Event::End(Some(body))) if std::str::from_utf8(body).unwrap().contains("\"hidden\":true"))
    );
}

/// Unselected, malformed and non-admitted requests retain exact typed input custody.
#[test]
fn moderation_terminal_preserves_all_unselected_custody() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let preflight = preflight();
    let terminal = quota_terminal();
    let inconsistent = OrdinaryParsedDispatch::InconsistentSelection(bodyless_decoded(
        "GET",
        "/api/admin/leaderboards/metrics",
    ));
    assert!(matches!(
        &preflight,
        OrdinaryParsedDispatch::PreflightHeld { .. }
    ));
    assert!(matches!(&terminal, OrdinaryParsedDispatch::Terminal { .. }));
    assert!(matches!(
        &inconsistent,
        OrdinaryParsedDispatch::InconsistentSelection(_)
    ));
    // exercise each independent parser and route-selection handoff
    for (marker, dispatch) in [
        (
            "metrics-read",
            OrdinaryParsedDispatch::Admitted(admitted("GET", "/api/admin/leaderboards/metrics")),
        ),
        (
            "subject-read",
            OrdinaryParsedDispatch::Admitted(admitted(
                "GET",
                "/api/admin/leaderboards/subjects/auth0%7Cperson",
            )),
        ),
        (
            "unrelated",
            OrdinaryParsedDispatch::Admitted(admitted("POST", "/api/admin/notifications/pause")),
        ),
        (
            "malformed-id",
            OrdinaryParsedDispatch::Admitted(admitted(
                "DELETE",
                "/api/admin/leaderboards/checkins/%ZZ",
            )),
        ),
        (
            "malformed-subject",
            OrdinaryParsedDispatch::Admitted(admitted(
                "POST",
                "/api/admin/leaderboards/subjects/%ZZ/hide",
            )),
        ),
        ("preflight", preflight),
        ("terminal", terminal),
        ("inconsistent", inconsistent),
    ] {
        let mut status = || panic!("unselected moderation sampled status");
        let mut sink = Sink::default();
        let handoff = settle(execute_ordinary_admin_leaderboard_mutation_terminal(
            dispatch,
            OrdinaryRuntimeEnvironment::Production,
            custody_input(marker),
            OrdinaryAdminLeaderboardMutationPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &effects,
                status: &mut status,
            },
            Freshness::default(),
            &mut sink,
        ))
        .unwrap()
        .expect("unselected leaderboard mutation lost custody");

        assert_custody_marker(handoff.input, marker);
        assert!(sink.events.is_empty());
    }
    assert!(effects.trace.lock().unwrap().is_empty());
}

/// An exact mutation with a wrong input profile returns both original owners unchanged.
#[test]
fn moderation_terminal_preserves_wrong_body_profile() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status = || panic!("wrong moderation profile sampled status");
    let mut sink = Sink::default();
    let handoff = settle(execute_ordinary_admin_leaderboard_mutation_terminal(
        OrdinaryParsedDispatch::Admitted(admitted("POST", "/api/admin/leaderboards/rebuild")),
        OrdinaryRuntimeEnvironment::Production,
        AdminBusinessDispatchInput::without_body(),
        OrdinaryAdminLeaderboardMutationPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap()
    .expect("wrong leaderboard body profile lost custody");

    assert!(matches!(
        handoff.input.body,
        AdminBusinessDispatchBody::None
    ));
    assert!(matches!(
        handoff.dispatch,
        OrdinaryParsedDispatch::Admitted(_)
    ));
    assert!(effects.trace.lock().unwrap().is_empty());
    assert!(sink.events.is_empty());
}

/// A selected owner refusal is terminal and never reaches moderation effects.
#[test]
fn moderation_terminal_security_refusal_does_not_fall_through() {
    let effects = Effects::new(false);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status = || STATUS;
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_admin_leaderboard_mutation_terminal(
        OrdinaryParsedDispatch::Admitted(admitted("DELETE", "/api/admin/leaderboards/checkins/9")),
        OrdinaryRuntimeEnvironment::Production,
        confirmed(AdminConfirmationAction::DeleteCheckin, "checkin:9"),
        OrdinaryAdminLeaderboardMutationPorts {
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
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["owner"]);
    assert_eq!(sink.events.first(), Some(&Event::Status(403)));
}

/// A selected output refusal surfaces once without replaying its completed mutation.
#[test]
fn moderation_terminal_output_refusal_never_replays() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status = || STATUS;
    let mut sink = RejectOutput { status_calls: 0 };
    let result = settle(execute_ordinary_admin_leaderboard_mutation_terminal(
        OrdinaryParsedDispatch::Admitted(admitted("DELETE", "/api/admin/leaderboards/checkins/9")),
        OrdinaryRuntimeEnvironment::Production,
        confirmed(AdminConfirmationAction::DeleteCheckin, "checkin:9"),
        OrdinaryAdminLeaderboardMutationPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ));

    assert!(matches!(
        result,
        Err(OrdinaryTerminalError::Output("sink refusal"))
    ));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "confirmation", "delete:9"]
    );
    assert_eq!(sink.status_calls, 1);
}
