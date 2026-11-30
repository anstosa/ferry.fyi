use std::{
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use crate::{
    api::{
        supporter_management::{
            SupporterManagementProviderConfig, SupporterManagementProviderRequest,
        },
        supporter_preferences::{
            SupporterCheckoutAvailability, SupporterLifecycleState,
            SupporterPreferencesEffectOutcome, SupporterStatus,
        },
        supporter_status_route::SupporterStatusEffectOutcome,
    },
    contract::WsfStatus,
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::tests::{Event, Sink},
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
    persistence::{
        supporter_management_admission::{
            SupporterManagementHmacSecret, SupporterManagementWindowParams,
            SupporterManagementWindowResult,
        },
        supporter_management_read_sql::{
            SupporterManagementPreparedRead, SupporterManagementSubscriptionRow,
        },
        supporter_runtime_read::{
            AuthorityJson, AuthorityPolicy, RuntimeCustomer, RuntimeEntitlement,
            RuntimeSubscription, ScopedRead, SupporterRuntimeRead,
        },
    },
};

use super::*;

const SUBJECT: &str = "auth0|ordinary-supporter";
const ISSUED_AT_SECONDS: f64 = 1_777_777_777.0;
const TRUSTED_ORIGINS: &[&str] = &["https://ferry.fyi"];
const READY: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject decoding because typed supporter input is supplied separately.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("supporter application unexpectedly decoded a body")
    }

    /// reject completion because admitted fixtures never construct a decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("supporter application unexpectedly completed a decoder")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject parsing because typed supporter input is supplied separately.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("supporter application unexpectedly parsed JSON")
    }
}

/// obtain one parsed dispatch through the actual ingress, body, origin, and rate owners.
fn parsed<'request>(
    method: &'request str,
    target: &'request str,
    requested_method: Option<&'request str>,
) -> OrdinaryParsedDispatch<'request, ()> {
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("supporter requested a decoder") },
    ) else {
        panic!("supporter request did not complete body admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("supporter request did not preserve parser fallthrough"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: requested_method.map(|_| "https://ferry.fyi"),
                requested_method,
                requested_headers: None,
                trusted_origins: TRUSTED_ORIGINS,
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.77").unwrap(),
                now_ms: 1_000,
                partition_digest: [0; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("supporter admission sampled overload status"),
        )
        .unwrap()
}

/// return only an admitted application request for existing supporter tests.
fn admitted<'request>(
    method: &'request str,
    target: &'request str,
) -> BoundOrdinaryApplicationRequest<'request, ()> {
    let OrdinaryParsedDispatch::Admitted(request) = parsed(method, target, None) else {
        panic!("supporter request was not admitted")
    };
    request
}

/// poll only controlled fixture futures that deliberately settle.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit bounded internal owner transitions without an executor
    for _ in 0..24 {
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("supporter fixture remained pending")
}

struct RequiredAuth;

impl AuthEffects for RequiredAuth {
    type Error = ();

    /// return one validated subject only for the required supporter boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(input.authorization, Some("Bearer supporter"));
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(ISSUED_AT_SECONDS),
            access_token: input.authorization,
        }))
    }

    /// keep the synthetic supporter identity above the revocation watermark.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, ISSUED_AT_SECONDS);
        ready(Ok(false))
    }
}

/// construct the opaque identity through the actual required-auth owner.
fn authorized_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("Bearer supporter"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "POST",
        request_url: "https://ferry.fyi/api/supporter/reconcile",
    };
    match settle(authorize(AuthMode::Required, input, &mut RequiredAuth)).unwrap() {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("required fixture did not produce an authorized supporter")
        }
    }
}

enum Item<'a> {
    Boolean(bool),
    Object(&'a [(&'a str, usize)]),
}

struct Graph<'a>(&'a [Item<'a>]);

impl Json for Graph<'_> {
    type Node = usize;

    /// classify one decoded preference value.
    fn kind(&self, node: usize) -> Kind<'_> {
        match self.0[node] {
            Item::Boolean(value) => Kind::Bool(value),
            Item::Object(_) => Kind::Object,
        }
    }

    /// read one own preference field.
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        match self.0[node] {
            Item::Object(fields) => fields
                .iter()
                .find_map(|(field, value)| (*field == name).then_some(*value)),
            Item::Boolean(_) => None,
        }
    }

    /// reject arrays from this object-only fixture graph.
    fn array_len(&self, _: usize) -> Option<usize> {
        None
    }

    /// reject array access from this object-only fixture graph.
    fn array_item(&self, _: usize, _: usize) -> Option<usize> {
        None
    }
}

/// build one complete inert supporter status after a consent update.
fn supporter_status(ads_enabled: bool) -> SupporterStatus {
    SupporterStatus {
        active: true,
        active_until: None,
        ads_enabled,
        app_user_id: "fixture-customer".into(),
        checkout_availability: SupporterCheckoutAvailability {
            android: true,
            ios: true,
            web: true,
        },
        degraded_code: None,
        last_reconciled_at: Some("2026-11-26T00:00:00.000Z".into()),
        last_verified_at: Some("2026-11-26T00:00:01.000Z".into()),
        lifecycle_state: SupporterLifecycleState::Active,
        resolved: true,
        revision: "v1:4:2".into(),
        sources: Vec::new(),
        supporter_badge_visible: true,
    }
}

struct PreferenceEffects {
    trace: Arc<Mutex<Vec<String>>>,
}

impl SupporterPreferencesEffects for PreferenceEffects {
    /// apply only the exact verified subject, token time, and decoded consent value.
    fn set_ads_enabled<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
        ads_enabled: bool,
    ) -> impl Future<Output = SupporterPreferencesEffectOutcome> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, ISSUED_AT_SECONDS);
        assert!(!ads_enabled);
        self.trace.lock().unwrap().push("preference:false".into());
        ready(SupporterPreferencesEffectOutcome::Updated(
            supporter_status(ads_enabled),
        ))
    }
}

struct ReconcileEffects {
    trace: Arc<Mutex<Vec<String>>>,
}

impl SupporterStatusEffects for ReconcileEffects {
    /// retain the existing fail-closed fallback read with exact token fields.
    fn get_status<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, ISSUED_AT_SECONDS);
        self.trace.lock().unwrap().push("status-fallback".into());
        ready(SupporterStatusEffectOutcome::Unauthorized)
    }

    /// return one inert reconciliation failure before the existing fallback read.
    fn reconcile<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, ISSUED_AT_SECONDS);
        self.trace.lock().unwrap().push("reconcile".into());
        ready(SupporterStatusEffectOutcome::Failed)
    }
}

struct ReconcileStatus {
    trace: Arc<Mutex<Vec<String>>>,
}

impl SupporterStatusRouteStatusPort for ReconcileStatus {
    /// sample final WSF state only after reconciliation and fallback settle.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().unwrap().push("status".into());
        READY
    }
}

struct FailedManagementRead {
    trace: Arc<Mutex<Vec<String>>>,
}

impl SupporterRuntimeRead for FailedManagementRead {
    type Error = &'static str;

    /// fail the exact verified-subject customer read without physical persistence.
    fn customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send + 'a {
        assert!(!sql.is_empty());
        assert_eq!(subject, SUBJECT);
        self.trace.lock().unwrap().push("customer".into());
        ready(Err("customer-failed"))
    }

    /// keep unreachable authority reads inert.
    fn authority_policy(
        &mut self,
        _: &'static str,
        _: &'static str,
    ) -> impl Future<Output = Result<Option<AuthorityPolicy>, Self::Error>> + Send {
        ready(Err("unreachable-authority"))
    }

    /// expose no unreachable sandbox switch.
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        None
    }

    /// keep unreachable allowlist reads inert.
    fn sandbox_allowlist<'a>(
        &'a mut self,
        _: &'static str,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        ready(Err("unreachable-allowlist"))
    }

    /// reject unreachable authority parsing.
    fn parse_serialized_authority(&mut self, _: &str) -> Option<AuthorityJson> {
        None
    }

    /// reject clocks because customer failure stops before time policy.
    fn now_millis(&mut self) -> i64 {
        panic!("customer failure unexpectedly sampled management time")
    }

    /// keep unreachable entitlement reads inert.
    fn entitlements<'a>(
        &'a mut self,
        _: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeEntitlement>, Self::Error>> + Send + 'a {
        ready(Err("unreachable-entitlements"))
    }

    /// keep unreachable subscription reads inert.
    fn subscriptions<'a>(
        &'a mut self,
        _: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeSubscription>, Self::Error>> + Send + 'a {
        ready(Err("unreachable-subscriptions"))
    }
}

impl SupporterManagementSubscriptionSqlTransport for FailedManagementRead {
    /// keep unreachable management subscription reads inert.
    fn management_subscriptions(
        &mut self,
        _: SupporterManagementPreparedRead,
    ) -> impl Future<Output = Result<Vec<SupporterManagementSubscriptionRow>, Self::Error>> + Send
    {
        ready(Err("unreachable-management-subscriptions"))
    }
}

struct UnusedAdmission;

impl SupporterManagementAdmissionDatabase for UnusedAdmission {
    type Error = &'static str;

    /// reject unreachable transaction start.
    fn begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(Err("unreachable-begin"))
    }

    /// keep unreachable failed-begin cleanup inert.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(Ok(()))
    }

    /// reject unreachable window mutation.
    fn upsert_window<'a>(
        &'a mut self,
        _: &'static str,
        _: SupporterManagementWindowParams<'a>,
    ) -> impl Future<Output = Result<SupporterManagementWindowResult, Self::Error>> + 'a {
        ready(Err("unreachable-upsert"))
    }

    /// reject unreachable commit.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(Err("unreachable-commit"))
    }

    /// keep unreachable failed-commit cleanup inert.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(Ok(()))
    }

    /// reject unreachable rollback.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(Err("unreachable-rollback"))
    }

    /// keep unreachable failed-rollback cleanup inert.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(Ok(()))
    }
}

struct UnusedSecrets;

impl SupporterManagementIpSecretSource for UnusedSecrets {
    /// expose no secret because customer failure stops before admission.
    fn supporter_action_hmac_secret(&mut self) -> Option<String> {
        None
    }

    /// expose no fallback secret because customer failure stops before admission.
    fn auth0_server_secret(&mut self) -> Option<String> {
        None
    }
}

struct UnusedHasher;

impl SupporterManagementIpHasher for UnusedHasher {
    type Error = &'static str;

    /// reject hashing because customer failure stops before IP admission.
    fn hmac_sha256_hex(
        &mut self,
        _: &SupporterManagementHmacSecret,
        _: &str,
    ) -> Result<String, Self::Error> {
        Err("unreachable-hash")
    }
}

struct UnusedProvider;

impl SupporterManagementProviderConfig for UnusedProvider {
    /// reject configuration reads because preparation never admits provider work.
    fn project_id(&mut self) -> Option<String> {
        panic!("customer failure unexpectedly read provider project configuration")
    }

    /// reject credential reads because preparation never admits provider work.
    fn secret_api_key(&mut self) -> Option<String> {
        panic!("customer failure unexpectedly read provider credentials")
    }
}

impl SupporterManagementProviderPort for UnusedProvider {
    type Error = &'static str;

    /// reject provider custody because preparation never reaches handoff.
    fn start_management_url(
        &mut self,
        _: SupporterManagementProviderRequest,
        _: SupporterManagementProviderReceipt,
    ) -> Result<(), Self::Error> {
        Err("unreachable-provider")
    }
}

struct ManagementStatus {
    trace: Arc<Mutex<Vec<String>>>,
}

impl SupporterManagementRouteStatusPort for ManagementStatus {
    /// sample final WSF state after the typed customer-read failure.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().unwrap().push("status".into());
        READY
    }
}

/// preference PUT preserves explicit consent, verified token fields, and private metadata.
#[test]
fn preferences_preserve_verified_consent_and_existing_owner() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = PreferenceEffects {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let graph = Graph(&[Item::Object(&[("adsEnabled", 1)]), Item::Boolean(false)]);
    let OrdinarySupporterMutation::Response(response) =
        settle(execute_ordinary_supporter_preferences(
            admitted("PUT", "/api/supporter/preferences"),
            OrdinaryRuntimeEnvironment::Production,
            &user,
            &graph,
            Some(0),
            || {
                trace.lock().unwrap().push("status".into());
                READY
            },
            &effects,
        ))
        .unwrap()
    else {
        panic!("canonical supporter preferences route was not consumed")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(response.kind, OrdinarySupporterKind::Preferences);
    assert_eq!(&*trace.lock().unwrap(), &["preference:false", "status"]);
    assert_eq!(response.allow_origin, None);
    assert_eq!(response.vary_append, None);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.retry_after, None);
    assert_eq!(plan.robots, Some("noindex, noarchive, nofollow"));
    assert_eq!(plan.www_authenticate, None);
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("\"adsEnabled\":false")
    );
}

/// invalid preference shape remains route-owned and starts no consent effect.
#[test]
fn invalid_preferences_stop_before_consent_effect() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = PreferenceEffects {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let graph = Graph(&[Item::Boolean(false)]);
    let OrdinarySupporterMutation::Response(response) =
        settle(execute_ordinary_supporter_preferences(
            admitted("PUT", "/api/supporter/preferences"),
            OrdinaryRuntimeEnvironment::Production,
            &user,
            &graph,
            Some(0),
            || {
                trace.lock().unwrap().push("status".into());
                READY
            },
            &effects,
        ))
        .unwrap()
    else {
        panic!("invalid supporter preferences route was not consumed")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(&*trace.lock().unwrap(), &["status"]);
    assert_eq!(plan.buffered.status, 400);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("\"error\":\"invalid_request\"")
    );
}

/// reconciliation preserves the existing failure fallback and terminal status order.
#[test]
fn reconcile_preserves_token_time_and_fail_closed_fallback() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = ReconcileEffects {
        trace: Arc::clone(&trace),
    };
    let mut status = ReconcileStatus {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let OrdinarySupporterMutation::Response(response) =
        settle(execute_ordinary_supporter_reconcile(
            admitted("POST", "/api/supporter/reconcile"),
            OrdinaryRuntimeEnvironment::Production,
            &user,
            &effects,
            &mut status,
        ))
        .unwrap()
    else {
        panic!("canonical supporter reconcile route was not consumed")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(response.kind, OrdinarySupporterKind::Reconcile);
    assert_eq!(
        &*trace.lock().unwrap(),
        &["reconcile", "status-fallback", "status"]
    );
    assert_eq!(plan.buffered.status, 503);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.retry_after, None);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("\"error\":\"verification_unavailable\"")
    );
}

/// management preserves verified-subject read failure and holds all later effects.
#[test]
fn management_customer_failure_holds_admission_and_provider_effects() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut read = FailedManagementRead {
        trace: Arc::clone(&trace),
    };
    let mut admission = UnusedAdmission;
    let mut secrets = UnusedSecrets;
    let mut hasher = UnusedHasher;
    let mut provider = UnusedProvider;
    let mut status = ManagementStatus {
        trace: Arc::clone(&trace),
    };
    let mut application = SupporterManagementApplication::new();
    let user = authorized_user();
    let OrdinarySupporterManagementStart::Complete(completion) =
        settle(start_ordinary_supporter_management(
            admitted("POST", "/api/supporter/management"),
            OrdinaryRuntimeEnvironment::Production,
            &mut application,
            &user,
            Some("192.0.2.77"),
            SupporterManagementApplicationPorts {
                transport: &mut read,
                admission: &mut admission,
                secrets: &mut secrets,
                hasher: &mut hasher,
                provider: &mut provider,
            },
            &mut status,
        ))
        .unwrap()
    else {
        panic!("management customer failure did not complete immediately")
    };
    let plan = completion.response.plan(Freshness::default());
    assert_eq!(completion.response.kind, OrdinarySupporterKind::Management);
    assert!(completion.failure.is_some());
    assert_eq!(application.pending_requests(), 0);
    assert_eq!(&*trace.lock().unwrap(), &["customer", "status"]);
    assert_eq!(plan.buffered.status, 500);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.retry_after, None);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert!(
        std::str::from_utf8(completion.response.representation())
            .unwrap()
            .contains("\"error\":\"internal_error\"")
    );
}

/// unrelated admitted routes return unchanged without starting supporter effects.
#[test]
fn unrelated_route_returns_without_supporter_effects() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = ReconcileEffects {
        trace: Arc::clone(&trace),
    };
    let mut status = ReconcileStatus {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let OrdinarySupporterMutation::Other(request) = settle(execute_ordinary_supporter_reconcile(
        admitted("POST", "/api/user"),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        &effects,
        &mut status,
    ))
    .unwrap() else {
        panic!("supporter owner consumed an unrelated account route")
    };
    assert_eq!(request.ingress().request().target, "/api/user");
    assert!(trace.lock().unwrap().is_empty());
}

/// exact admitted preferences terminate through the existing private shared writer.
#[test]
fn preferences_terminal_executes_and_writes_existing_response() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = PreferenceEffects {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let graph = Graph(&[Item::Object(&[("adsEnabled", 1)]), Item::Boolean(false)]);
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_supporter_preferences_terminal(
        parsed("PUT", "/api/supporter/preferences", None),
        OrdinaryRuntimeEnvironment::Production,
        OrdinarySupporterPreferencesTerminalPorts {
            user: &user,
            json: &graph,
            root: Some(0),
            status: || {
                trace.lock().unwrap().push("status".into());
                READY
            },
            effects: &effects,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(&*trace.lock().unwrap(), &["preference:false", "status"]);
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert!(matches!(sink.events.last(), Some(Event::End(Some(_)))));
}

/// reconcile and held preflight remain with their owners without effects or output.
#[test]
fn preferences_terminal_preserves_unrelated_and_preflight_dispatches() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = PreferenceEffects {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let graph = Graph(&[Item::Object(&[("adsEnabled", 1)]), Item::Boolean(false)]);
    let mut sink = Sink::default();
    let unrelated = settle(execute_ordinary_supporter_preferences_terminal(
        parsed("POST", "/api/supporter/reconcile", None),
        OrdinaryRuntimeEnvironment::Production,
        OrdinarySupporterPreferencesTerminalPorts {
            user: &user,
            json: &graph,
            root: Some(0),
            status: || {
                trace.lock().unwrap().push("unexpected-status".into());
                READY
            },
            effects: &effects,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap()
    .expect("supporter reconcile lost its original owner");
    let OrdinaryParsedDispatch::Admitted(request) = unrelated else {
        panic!("supporter reconcile changed dispatch ownership")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/supporter/reconcile"
    );
    assert!(trace.lock().unwrap().is_empty());
    assert!(sink.events.is_empty());

    let preflight = settle(execute_ordinary_supporter_preferences_terminal(
        parsed("OPTIONS", "/api/supporter/preferences", Some("PUT")),
        OrdinaryRuntimeEnvironment::Production,
        OrdinarySupporterPreferencesTerminalPorts {
            user: &user,
            json: &graph,
            root: Some(0),
            status: || {
                trace.lock().unwrap().push("unexpected-status".into());
                READY
            },
            effects: &effects,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(
        preflight,
        Some(OrdinaryParsedDispatch::PreflightHeld { .. })
    ));
    assert!(trace.lock().unwrap().is_empty());
    assert!(sink.events.is_empty());
}
