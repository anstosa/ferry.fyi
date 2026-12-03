use std::{
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::admin_operations_route::{
        AdminOperationName, AdminOperationRunResult, AdminOperationState, AdminOperationStatus,
    },
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::AdminConfirmationComparison,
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
    /// reject codec use because every fixture request is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec")
    }

    /// reject codec completion because every fixture request is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject JSON parsing because the operations registry request is bodyless.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected read parser")
    }
}

/// complete actual ordinary admission for one bodyless request.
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
        panic!("operations read did not select bodyless admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless read decoding failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.62").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 2, 6, 2, 6, 2],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("operations read did not reach the application")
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
        Poll::Pending => panic!("operations read fixture remained pending"),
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
            issued_at_seconds: Some(101.0),
            subject: Some("auth0|owner-operations".into()),
        }))
    }

    /// keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|owner-operations");
        assert_eq!(issued_at_seconds, 101.0);
        ready(Ok(false))
    }
}

/// obtain an unforgeable verified user without constructing private auth fields.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://ferry.fyi/api/admin/operations",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("owner fixture did not produce a verified user")
    };
    user
}

/// return one inert registry state in exact route-owner vocabulary.
fn operation_state() -> AdminOperationState {
    AdminOperationState {
        can_run: false,
        description: "Refresh ferry data".into(),
        ended_at: None,
        error: None,
        lease_expires_at: Some("2026-11-26T16:05:00.000Z".into()),
        last_run_at: Some("2026-11-26T15:55:00.000Z".into()),
        operation: AdminOperationName::WsfRefresh,
        result: Some("queued".into()),
        started_at: Some("2026-11-26T16:00:00.000Z".into()),
        status: AdminOperationStatus::Running,
        trigger: "administrator".into(),
    }
}

struct Effects {
    fail_list: bool,
    owner: bool,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl Effects {
    /// construct one isolated owner and registry fixture.
    fn new(owner: bool, fail_list: bool) -> Self {
        Self {
            fail_list,
            owner,
            trace: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = &'static str;

    /// freeze the owner-cache clock for deterministic reads.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return only the selected token-bound identity before registry access.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace.lock().unwrap().push("owner");
        // select the owner or denial fixture without changing authorization policy
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|owner-operations".into(),
        }))
    }

    /// keep compatibility lookup unreachable after authoritative user-info.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err("unexpected compatibility lookup"))
    }
}

impl AdminConfirmationComparison for Effects {
    /// reject confirmation use because this application exposes reads only.
    fn timing_safe_equal(&self, _: &[u8], _: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirm");
        false
    }
}

impl AdminOperationsEffects for Effects {
    type ServiceError = &'static str;

    /// return the inert current registry projection without running an operation.
    fn operation_states(
        &self,
    ) -> impl Future<Output = Result<Vec<AdminOperationState>, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("list");
        // preserve the existing private service failure branch
        if self.fail_list {
            ready(Err("registry unavailable"))
        } else {
            ready(Ok(vec![operation_state()]))
        }
    }

    /// keep operation execution inert and observable if selection regresses.
    fn run_operation(
        &self,
        _: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("run");
        ready(Err("unexpected operation run"))
    }
}

struct Status {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl AdminOperationsRouteStatusPort for Status {
    /// sample status only after owner and registry effects settle.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().unwrap().push("status");
        STATUS
    }
}

/// execute one admitted operations read through dispatcher and route owner.
fn execute(
    method: &'static str,
    effects: &Effects,
) -> OrdinaryAdminOperationsReadResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status = Status {
        trace: Arc::clone(&effects.trace),
    };
    let result = settle(execute_ordinary_admin_operations_read(
        admitted(method, "/api/admin/operations"),
        OrdinaryRuntimeEnvironment::Production,
        &authorizer,
        &user,
        effects,
        &mut status,
    ))
    .expect("ordinary admin operations wire");
    let OrdinaryAdminOperationsRead::Response(response) = result else {
        panic!("owner operations read was not selected")
    };
    response
}

/// owner GET preserves registry order, privacy and exact outer response fields.
#[test]
fn operations_get_executes_existing_owner() {
    let effects = Effects::new(true, false);
    let response = execute("GET", &effects);
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "list", "status"]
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
    assert!(body.contains("\"operation\":\"wsf-refresh\""));
    assert!(body.contains("\"status\":\"running\""));
    assert!(body.contains("\"canRun\":false"));
    assert!(!body.contains("auth0|owner-operations"));
    assert!(!body.contains("ANSTOSA"));
    assert!(!body.contains("owner-token"));
}

/// implicit HEAD retains registry bytes while suppressing transmission only.
#[test]
fn operations_head_preserves_selected_method() {
    let effects = Effects::new(true, false);
    let response = execute("HEAD", &effects);
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.buffered.body, None);
    assert!(matches!(
        plan.buffered.content_length,
        ContentLengthPlan::Set(length) if length > 0
    ));
    assert!(!response.representation().is_empty());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "list", "status"]
    );
}

/// conditional GET reuses the exact route representation and shared buffered sender.
#[test]
fn operations_revalidation_strips_entity_fields() {
    let effects = Effects::new(true, false);
    let response = execute("GET", &effects);
    let tag = response
        .plan(Freshness::default())
        .buffered
        .etag
        .expect("operations read generates a strong tag");
    let plan = response.plan(Freshness {
        if_none_match: Some(&tag),
        ..Freshness::default()
    });
    assert_eq!(plan.buffered.status, 304);
    assert_eq!(plan.buffered.body, None);
    assert_eq!(plan.buffered.content_length, ContentLengthPlan::Remove);
    assert_eq!(plan.content_type, None);
}

/// nonowners are rejected before any registry state can be observed.
#[test]
fn owner_denial_stops_before_registry_read() {
    let effects = Effects::new(false, false);
    let response = execute("GET", &effects);
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "status"]
    );
    assert_eq!(plan.buffered.status, 403);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("Administrator access required"));
    assert!(!body.contains("operations"));
}

/// private registry failures retain shared error ordering and private headers.
#[test]
fn registry_failure_preserves_shared_error_response() {
    let effects = Effects::new(true, true);
    let response = execute("GET", &effects);
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "list", "status"]
    );
    assert_eq!(plan.buffered.status, 500);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.starts_with("{\"body\""));
    assert!(body.contains("\"error\":\"internal_error\""));
    assert!(!body.contains("registry unavailable"));
}

/// unrelated owner-admin reads return unchanged without authorization or registry effects.
#[test]
fn unrelated_admin_read_returns_to_original_owner() {
    let effects = Effects::new(true, false);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status = Status {
        trace: Arc::clone(&effects.trace),
    };
    let result = settle(execute_ordinary_admin_operations_read(
        admitted("GET", "/api/admin/features/leaderboards"),
        OrdinaryRuntimeEnvironment::Production,
        &authorizer,
        &user,
        &effects,
        &mut status,
    ))
    .expect("unrelated ordinary admin operations read");
    let OrdinaryAdminOperationsRead::Other(request) = result else {
        panic!("operations application consumed another admin read")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/features/leaderboards"
    );
    assert!(effects.trace.lock().unwrap().is_empty());
}
