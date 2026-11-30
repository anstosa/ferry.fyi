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
            AdminLeaderboardCheckin, AdminLeaderboardDeleteResult, AdminLeaderboardEntityKind,
            AdminLeaderboardHiddenResult, AdminLeaderboardMetrics, AdminLeaderboardProfile,
            AdminLeaderboardQueryValue, AdminLeaderboardResetResult, AdminLeaderboardSubjectQuery,
            AdminLeaderboardSubjectRequest, AdminLeaderboardSubjectState,
            AdminLeaderboardTerminalPresence,
        },
        admin_operations_route::{AdminOperationName, AdminOperationRunResult},
    },
    http::{
        admin_typed_confirmation::{AdminConfirmationComparison, AdminTypedConfirmationBody},
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response::ContentLengthPlan,
        early_policy::PeerTransport,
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

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because the application receives already-decoded requests.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec")
    }

    /// reject codec completion because fixtures contain no transport body.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject JSON parsing because fixture decoding is supplied as typed input.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected read parser")
    }
}

/// complete actual ordinary admission for one bodyless admin request.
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
        panic!("admin leaderboard request did not select bodyless admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless decoding failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.64").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 4, 6, 4, 6, 4],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("admin leaderboard request did not reach the application")
    };
    request
}

/// poll one source-only future whose in-memory effects settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("admin leaderboard fixture remained pending"),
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
            issued_at_seconds: Some(103.0),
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
        assert_eq!(issued_at_seconds, 103.0);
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
            method: "GET",
            request_url: "https://ferry.fyi/api/admin/leaderboards/metrics",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("owner fixture did not produce a verified user")
    };
    user
}

/// return exact aggregate moderation metrics.
const fn metrics() -> AdminLeaderboardMetrics {
    AdminLeaderboardMetrics {
        opted_out_profiles: 1.0,
        participants: 4.0,
        terminal_checkins: 7.0,
        vessel_checkins: 2.0,
    }
}

/// return one minimized owner-support subject projection.
fn subject_state() -> AdminLeaderboardSubjectState {
    AdminLeaderboardSubjectState {
        checkins: vec![AdminLeaderboardCheckin {
            entity_id: "124".into(),
            id: "9".into(),
            kind: AdminLeaderboardEntityKind::Vessel,
            occurred_at: "2026-11-26T16:00:00.000Z".into(),
            sailing_id: Some("sailing-9".into()),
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
            last_credited_at: Some("2026-11-26T15:30:00.000Z".into()),
            terminal_id: "7".into(),
        }],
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

    /// freeze the owner-cache clock for deterministic reads.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return only the selected token-bound identity before moderation access.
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
    /// reject confirmation use because this application exposes reads only.
    fn timing_safe_equal(&self, _: &[u8], _: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirmation".into());
        false
    }
}

impl AdminLeaderboardModerationEffects for Effects {
    type ServiceError = ();

    /// return inert aggregate metrics after owner authorization.
    fn leaderboard_metrics(
        &self,
    ) -> impl Future<Output = Result<AdminLeaderboardMetrics, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("metrics".into());
        ready(Ok(metrics()))
    }

    /// return one bounded exact-subject support projection.
    fn leaderboard_subject_state<'effect>(
        &'effect self,
        request: AdminLeaderboardSubjectRequest<'effect>,
    ) -> impl Future<Output = Result<AdminLeaderboardSubjectState, Self::ServiceError>> + Send + 'effect
    {
        assert_eq!(request.subject, "auth0|target");
        assert_eq!(request.limit, Some(5.0));
        assert_eq!(request.offset, Some(2.0));
        self.trace.lock().unwrap().push("subject".into());
        ready(Ok(subject_state()))
    }

    /// keep check-in deletion inert if read selection regresses.
    fn delete_leaderboard_checkin<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardDeleteResult, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// keep subject exclusion inert if read selection regresses.
    fn set_leaderboard_profile_hidden<'effect>(
        &'effect self,
        _: &'effect str,
        _: bool,
    ) -> impl Future<Output = Result<AdminLeaderboardHiddenResult, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// keep subject reset inert if read selection regresses.
    fn reset_leaderboard_profile<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardResetResult, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// reject operation membership because rebuild is outside this application.
    fn is_admin_operation_name(&self, _: AdminOperationName) -> bool {
        false
    }

    /// keep operation execution inert if read selection regresses.
    fn run_admin_operation(
        &self,
        _: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        ready(Err(()))
    }
}

/// build one decoded subject query using the source parser's raw value shapes.
fn subject_input(limit: &str, offset: &str) -> AdminBusinessDispatchInput {
    AdminBusinessDispatchInput {
        body: AdminBusinessDispatchBody::None,
        leaderboard_subject_query: AdminLeaderboardSubjectQuery {
            limit: AdminLeaderboardQueryValue::String(limit.into()),
            offset: AdminLeaderboardQueryValue::String(offset.into()),
        },
    }
}

/// execute one selected moderation read through dispatcher and route owner.
fn execute(
    method: &'static str,
    target: &'static str,
    input: AdminBusinessDispatchInput,
    effects: &Effects,
) -> OrdinaryAdminLeaderboardReadResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let trace = &effects.trace;
    let mut status = || {
        trace.lock().unwrap().push("status".into());
        STATUS
    };
    let result = settle(execute_ordinary_admin_leaderboard_read(
        admitted(method, target),
        OrdinaryRuntimeEnvironment::Production,
        input,
        OrdinaryAdminLeaderboardReadPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: &mut status,
        },
    ))
    .expect("ordinary admin leaderboard read");
    let OrdinaryAdminLeaderboardRead::Response(response) = result else {
        panic!("admin leaderboard read was not selected")
    };
    response
}

/// metrics GET preserves owner-first access and exact outer private headers.
#[test]
fn metrics_get_preserves_owner_and_headers() {
    let effects = Effects::new(true);
    let response = execute(
        "GET",
        "/api/admin/leaderboards/metrics",
        AdminBusinessDispatchInput::without_body(),
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "metrics", "status"]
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
    assert!(plan.buffered.etag.is_some());
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"participants\":4"));
    assert!(body.contains("\"terminalCheckins\":7"));
    assert!(!body.contains("moderation-owner-token"));
    assert!(!body.contains("ANSTOSA"));
}

/// implicit metrics HEAD retains bytes while suppressing transmission.
#[test]
fn metrics_head_preserves_selected_method() {
    let effects = Effects::new(true);
    let response = execute(
        "HEAD",
        "/api/admin/leaderboards/metrics",
        AdminBusinessDispatchInput::without_body(),
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.body, None);
    assert!(matches!(
        plan.buffered.content_length,
        ContentLengthPlan::Set(length) if length > 0
    ));
    assert!(!response.representation().is_empty());
}

/// exact-subject GET preserves decoded pagination and minimized support privacy.
#[test]
fn subject_get_preserves_pagination_and_privacy() {
    let effects = Effects::new(true);
    let response = execute(
        "GET",
        "/api/admin/leaderboards/subjects/auth0%7Ctarget?limit=5&offset=2",
        subject_input("5", "2"),
        &effects,
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "subject", "status"]
    );
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"displayName\":\"Ferry Rider\""));
    assert!(body.contains("\"entityId\":\"124\""));
    assert!(body.contains("\"terminalId\":\"7\""));
    assert!(!body.contains("auth0|target"));
    assert!(!body.contains("latitude"));
    assert!(!body.contains("longitude"));
    assert!(!body.contains("moderation-owner"));
}

/// invalid pagination remains inside the existing owner route before service access.
#[test]
fn invalid_pagination_stops_before_subject_service() {
    let effects = Effects::new(true);
    let response = execute(
        "GET",
        "/api/admin/leaderboards/subjects/auth0%7Ctarget?limit=101&offset=2",
        subject_input("101", "2"),
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "status"]
    );
    assert_eq!(plan.buffered.status, 400);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("Invalid pagination")
    );
}

/// nonowners are rejected before aggregate metrics can be observed.
#[test]
fn owner_denial_stops_before_metrics() {
    let effects = Effects::new(false);
    let response = execute(
        "GET",
        "/api/admin/leaderboards/metrics",
        AdminBusinessDispatchInput::without_body(),
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "status"]
    );
    assert_eq!(plan.buffered.status, 403);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("Administrator access required")
    );
}

/// moderation mutations return unchanged without owner or service effects.
#[test]
fn moderation_mutation_returns_to_original_owner() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status = || panic!("mutation handoff sampled status");
    let result = settle(execute_ordinary_admin_leaderboard_read(
        admitted("POST", "/api/admin/leaderboards/rebuild"),
        OrdinaryRuntimeEnvironment::Production,
        AdminBusinessDispatchInput {
            body: AdminBusinessDispatchBody::AdminConfirmation(AdminTypedConfirmationBody::Other),
            leaderboard_subject_query: AdminLeaderboardSubjectQuery {
                limit: AdminLeaderboardQueryValue::Missing,
                offset: AdminLeaderboardQueryValue::Missing,
            },
        },
        OrdinaryAdminLeaderboardReadPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: &mut status,
        },
    ))
    .expect("moderation mutation handoff");
    let OrdinaryAdminLeaderboardRead::Other(request) = result else {
        panic!("read application consumed a moderation mutation")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/leaderboards/rebuild"
    );
    assert!(effects.trace.lock().unwrap().is_empty());
}
