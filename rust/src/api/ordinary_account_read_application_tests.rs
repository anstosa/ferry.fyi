use std::{
    cmp::Ordering,
    future::{Future, ready},
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use crate::{
    api::{
        ticket_lookup_ids::{TicketLookupUrl, TicketLookupUrlParser},
        ticket_lookup_service::{
            TicketCacheDiagnostic, TicketLookupService, TicketProviderFailure,
        },
        tickets::Ticket,
        user_read::{
            AppMetadata, UserReadJson, UserReadNormalizedMetadata, UserSettingsProjection,
            UserSettingsReadRequest,
        },
    },
    contract::{
        WsfStatus,
        generated_supporter::{SupporterLifecycleState, SupporterSummary},
    },
    http::{
        application_auth::{AuthDecision, AuthMode, ValidatedJwt, authorize},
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
    persistence::{
        admin_ticket_settings_sql::{
            AdminTicketSettingsCreateBind, AdminTicketSettingsSqlTransport,
            AdminTicketSettingsUpdateBind, TicketLookupControlRow,
        },
        keyed_find_or_create::KeyedReadScope,
        user_ticket_cache_sql::{UserTicketBind, UserTicketCacheSqlTransport, UserTicketSqlRow},
    },
};

use super::*;

const SUBJECT: &str = "auth0|ordinary-account";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject decoding because admitted reads are bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("account read unexpectedly decoded a body")
    }

    /// Reject completion because admitted reads never construct a decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("account read unexpectedly completed a decoder")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Reject parsing because neither account read accepts JSON input.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("account read unexpectedly parsed JSON")
    }
}

/// Obtain one request through the actual ingress, body, origin and rate admission owners.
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("read requested a decoder") },
    ) else {
        panic!("account read did not complete body admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("account read did not preserve parser fallthrough"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.44").unwrap(),
                now_ms: 1_000,
                partition_digest: [0; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("normal account admission sampled overload status"),
        )
        .unwrap()
    else {
        panic!("account read was not admitted")
    };
    request
}

/// Poll only inert fixture futures that are deliberately ready.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit only bounded internal promise-observation yields
    for _ in 0..16 {
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("account fixture remained pending")
}

struct RequiredAuth;

impl AuthEffects for RequiredAuth {
    type Error = ();

    /// Return one validated subject only for the required current-user boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(input.authorization, Some("Bearer current-user"));
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.to_owned()),
            issued_at_seconds: Some(123.0),
            access_token: input.authorization,
        }))
    }

    /// Keep the synthetic required identity above the application watermark.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, 123.0);
        ready(Ok(false))
    }
}

/// Construct the opaque identity through the actual required-auth owner.
fn authorized_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("Bearer current-user"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "GET",
        request_url: "https://ferry.fyi/api/user",
    };
    match settle(authorize(AuthMode::Required, input, &mut RequiredAuth)).unwrap() {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("required fixture did not produce an authorized identity")
        }
    }
}

struct UserEffects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl UserReadEffects for UserEffects {
    type Error = ();

    /// Return one normalized settings row scoped to the verified subject.
    fn read_settings<'effect>(
        &'effect self,
        request: UserSettingsReadRequest<'effect>,
    ) -> impl Future<Output = Result<UserSettingsProjection, Self::Error>> + Send + 'effect {
        assert_eq!(request.subject, SUBJECT);
        assert_eq!(request.defaults.app_metadata, AppMetadata::default());
        assert!(request.defaults.favorite_route_ids.is_empty());
        self.trace.lock().unwrap().push("settings");
        ready(Ok(UserSettingsProjection {
            app_metadata_changed: false,
            favorite_route_ids: vec!["sea-bi".into(), "ana-sj".into(), "sea-bi".into()],
            normalized_app_metadata: UserReadNormalizedMetadata::from_parts(
                AppMetadata::default(),
                UserReadJson::Object(Vec::new()),
            ),
            subject: SUBJECT.to_owned(),
        }))
    }

    /// Preserve deterministic collation for the inert fixture routes.
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }

    /// Reject persistence because the fixture metadata is already normalized.
    async fn update_app_metadata<'effect>(
        &'effect self,
        _subject: &'effect str,
        _app_metadata: &'effect UserReadNormalizedMetadata,
    ) -> Result<(), Self::Error> {
        panic!("stable account fixture attempted metadata persistence")
    }

    /// Return the compact supporter projection after settings resolution.
    fn supporter_summary<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<SupporterSummary, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.lock().unwrap().push("supporter");
        ready(Ok(SupporterSummary {
            active: true,
            active_until: None,
            ads_enabled: false,
            lifecycle_state: SupporterLifecycleState::Grace,
            resolved: true,
            revision: "v1:2:3".into(),
        }))
    }
}

struct UserStatus {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl UserRouteStatusPort for UserStatus {
    /// Append the final source-status sample after account effects settle.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().unwrap().push("status");
        ready_status()
    }
}

/// Return one stable ordinary WSF status projection.
const fn ready_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// Execute the canonical current-user route with only inert account effects.
fn execute_user<'request>(
    method: &'request str,
    trace: Arc<Mutex<Vec<&'static str>>>,
) -> OrdinaryAccountReadResponse<'request> {
    let effects = UserEffects {
        trace: Arc::clone(&trace),
    };
    let mut status = UserStatus { trace };
    let user = authorized_user();
    let OrdinaryAccountRead::Response(response) = settle(execute_ordinary_current_user_read(
        admitted(method, "/api/user"),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        &effects,
        &mut status,
    ))
    .unwrap() else {
        panic!("canonical current-user route was not consumed")
    };
    response
}

#[derive(Clone, Copy)]
struct NeverTicketEffects;

impl TicketLookupUrlParser for NeverTicketEffects {
    /// Reject URL parsing because revoked auth must stop before lookup admission.
    fn parse_ticket_lookup_url(&self, _: &str) -> Option<TicketLookupUrl> {
        panic!("revoked ticket attempted lookup ID parsing")
    }
}

impl TicketLookupEffects for NeverTicketEffects {
    type CacheTransport = Self;
    type SettingsTransport = Self;

    /// Reject clocks because revoked auth cannot enter the lookup service.
    fn now_millis(&self) -> i64 {
        panic!("revoked ticket sampled lookup time")
    }

    /// Reject account-cache construction before any physical persistence exists.
    fn cache_transport(&self) -> Self::CacheTransport {
        panic!("revoked ticket constructed a cache transport")
    }

    /// Reject settings construction before any physical persistence exists.
    fn settings_transport(&self) -> Self::SettingsTransport {
        panic!("revoked ticket constructed a settings transport")
    }

    /// Reject provider work because revoked auth terminates at the route owner.
    fn fetch_ticket(
        &self,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<Option<Ticket>, TicketProviderFailure>> + Send {
        ready(Err(TicketProviderFailure::Other))
    }

    /// Reject diagnostics because no cache boundary can be reached.
    fn cache_diagnostic(&self, _: TicketCacheDiagnostic) {
        panic!("revoked ticket emitted a cache diagnostic")
    }
}

impl UserTicketCacheSqlTransport for NeverTicketEffects {
    type Error = ();

    /// Reject cache clocks because the transport itself is unreachable.
    fn now_millis(&mut self) -> i64 {
        panic!("revoked ticket sampled cache time")
    }

    /// Reject cache reads because revoked auth cannot reveal a subject to lookup.
    fn select<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<Option<UserTicketSqlRow>, Self::Error>> + Send + 'a {
        ready(Err(()))
    }

    /// Reject cache writes because this application slice is read-only and inert.
    fn execute<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        ready(Err(()))
    }
}

impl AdminTicketSettingsSqlTransport for NeverTicketEffects {
    type Error = ();
    type Transaction = ();

    /// Reject singleton transactions because revoked auth cannot enter lookup.
    fn begin_control(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }

    /// Reject singleton reads because the settings adapter is unreachable.
    fn select_control<'a>(
        &'a mut self,
        _: KeyedReadScope<'a, ()>,
        _: &'static str,
        _: &'static str,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a {
        ready(Err(()))
    }

    /// Reject creation clocks because no singleton creation is admitted.
    fn sample_create_millis(&mut self) -> i64 {
        panic!("revoked ticket sampled settings creation time")
    }

    /// Reject singleton creation because the lookup settings port is unreachable.
    fn insert_control<'a>(
        &'a mut self,
        _: &'a mut (),
        _: &'static str,
        _: &'static str,
        _: AdminTicketSettingsCreateBind,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a {
        ready(Err(()))
    }

    /// Reject singleton commits because no transaction can begin.
    fn commit_control(&mut self, _: ()) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }

    /// Reject update clocks because account reads never mutate lookup settings.
    fn sample_update_millis(&mut self) -> i64 {
        panic!("revoked ticket sampled settings update time")
    }

    /// Reject settings mutations because this application slice is read-only.
    fn update_control(
        &mut self,
        _: &'static str,
        _: &'static str,
        _: AdminTicketSettingsUpdateBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }
}

#[derive(Clone, Copy)]
struct NeverSpawner;

impl TicketTaskSpawner for NeverSpawner {
    /// Reject task custody because revoked auth must never start lookup work.
    fn spawn_ticket_task(&self, _: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        panic!("revoked ticket spawned lookup work")
    }
}

struct RevokedAuth {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl AuthEffects for RevokedAuth {
    type Error = ();

    /// Validate only the optional bearer path owned by the existing ticket route.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Optional);
        assert_eq!(input.authorization, Some("Bearer revoked"));
        assert!(matches!(input.method, "GET" | "HEAD"));
        assert_eq!(
            input.request_url,
            "https://ferry.fyi/api/tickets/fixture-ticket"
        );
        self.trace.lock().unwrap().push("validate");
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.to_owned()),
            issued_at_seconds: Some(456.0),
            access_token: input.authorization,
        }))
    }

    /// Preserve the existing terminal watermark guard before ticket lookup.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, 456.0);
        self.trace.lock().unwrap().push("revocation");
        ready(Ok(true))
    }
}

struct TicketStatus {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl TicketReadRouteStatusPort for TicketStatus {
    /// Append the existing final unauthorized response status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().unwrap().push("status");
        ready_status()
    }
}

/// Execute the canonical ticket route through its unchanged optional-auth owner.
fn execute_ticket<'request>(
    method: &'request str,
    trace: Arc<Mutex<Vec<&'static str>>>,
) -> OrdinaryAccountReadResponse<'request> {
    let service = Arc::new(TicketLookupService::new(NeverTicketEffects, NeverSpawner));
    let route = TicketReadRoute::new(service);
    let mut auth = RevokedAuth {
        trace: Arc::clone(&trace),
    };
    let mut status = TicketStatus { trace };
    let auth_input = AuthInput {
        authorization: Some("Bearer revoked"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method,
        request_url: "https://ferry.fyi/api/tickets/fixture-ticket",
    };
    let OrdinaryAccountRead::Response(response) = settle(execute_ordinary_ticket_read(
        admitted(method, "/api/tickets/fixture-ticket"),
        OrdinaryRuntimeEnvironment::Production,
        &route,
        auth_input,
        &mut auth,
        &mut status,
    ))
    .unwrap() else {
        panic!("canonical ticket route was not consumed")
    };
    response
}

/// Current-user GET retains the exact private owner, effects and admitted headers.
#[test]
fn current_user_get_retains_private_owner_and_outer_response() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let response = execute_user("GET", Arc::clone(&trace));
    let plan = response.plan(Freshness::default());
    assert_eq!(
        &*trace.lock().unwrap(),
        &["settings", "supporter", "status"]
    );
    assert_eq!(response.allow_origin, None);
    assert_eq!(response.vary_append, None);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    assert_eq!(response.rate, None);
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.robots, None);
    assert_eq!(plan.www_authenticate, None);
    assert!(plan.buffered.etag.is_some());
    assert!(plan.buffered.body.is_some());
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains(SUBJECT));
    assert!(body.contains("\"favoriteRouteIds\":[\"ana-sj\",\"sea-bi\"]"));
    assert!(body.contains("\"lifecycleState\":\"grace\""));
}

/// Current-user HEAD and conditional GET reuse the exact buffered sender.
#[test]
fn current_user_method_and_revalidation_are_preserved() {
    let head = execute_user("HEAD", Arc::new(Mutex::new(Vec::new())));
    let head_plan = head.plan(Freshness::default());
    assert_eq!(head_plan.buffered.status, 200);
    assert_eq!(head_plan.buffered.body, None);
    assert!(matches!(
        head_plan.buffered.content_length,
        ContentLengthPlan::Set(length) if length > 0
    ));
    let get = execute_user("GET", Arc::new(Mutex::new(Vec::new())));
    let tag = get
        .plan(Freshness::default())
        .buffered
        .etag
        .expect("current-user response generates a strong tag");
    let revalidated = get.plan(Freshness {
        if_none_match: Some(&tag),
        ..Freshness::default()
    });
    assert_eq!(revalidated.buffered.status, 304);
    assert_eq!(revalidated.buffered.body, None);
    assert_eq!(revalidated.content_type, None);
    assert_eq!(
        revalidated.buffered.content_length,
        ContentLengthPlan::Remove
    );
}

/// Revoked ticket GET stops at existing optional auth and preserves sensitive headers.
#[test]
fn ticket_get_preserves_optional_auth_terminal_guard() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let response = execute_ticket("GET", Arc::clone(&trace));
    let plan = response.plan(Freshness::default());
    assert_eq!(
        &*trace.lock().unwrap(),
        &["validate", "revocation", "status"]
    );
    assert_eq!(response.allow_origin, None);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    assert!(
        response
            .rate
            .as_ref()
            .is_some_and(|rate| rate.rate_limit.contains("sensitive-lookup"))
    );
    assert_eq!(plan.buffered.status, 401);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert_eq!(plan.www_authenticate, None);
    assert!(plan.buffered.body.is_some());
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("\"error\":\"unauthorized\"")
    );
}

/// Ticket HEAD retains unauthorized length metadata without transmitting private bytes.
#[test]
fn ticket_head_preserves_route_method() {
    let response = execute_ticket("HEAD", Arc::new(Mutex::new(Vec::new())));
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 401);
    assert_eq!(plan.buffered.body, None);
    assert!(matches!(
        plan.buffered.content_length,
        ContentLengthPlan::Set(length) if length > 0
    ));
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
}

/// Unrelated admitted routes stay with their original owner and start no account effects.
#[test]
fn unrelated_route_is_returned_unchanged() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = UserEffects {
        trace: Arc::clone(&trace),
    };
    let mut status = UserStatus {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let OrdinaryAccountRead::Other(request) = settle(execute_ordinary_current_user_read(
        admitted("GET", "/api/features"),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        &effects,
        &mut status,
    ))
    .unwrap() else {
        panic!("account owner consumed an unrelated public route")
    };
    assert_eq!(request.ingress().request().target, "/api/features");
    assert!(trace.lock().unwrap().is_empty());
}
