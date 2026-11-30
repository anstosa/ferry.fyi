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
        user_update::{
            AppMetadata, UserUpdateNormalizedMetadata, UserUpdateSettingsRequest,
            UserUpdateSettingsState,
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
        admin_ticket_settings_sql::{
            AdminTicketSettingsCreateBind, AdminTicketSettingsSqlTransport,
            AdminTicketSettingsUpdateBind, TicketLookupControlRow,
        },
        keyed_find_or_create::KeyedReadScope,
        user_ticket_cache_sql::{
            USER_TICKET_DELETE_SQL, UserTicketBind, UserTicketCacheSqlTransport, UserTicketSqlRow,
        },
    },
};

use super::*;

const USER_SUBJECT: &str = "auth0|ordinary-user-mutation";
const TICKET_SUBJECT: &str = "auth0|ordinary-ticket-mutation";
const ISSUED_AT_SECONDS: f64 = 1_777_777_777.0;
const READY_STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject decoding because typed mutation input is supplied separately.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("account mutation unexpectedly decoded a body")
    }

    /// reject completion because admitted fixtures never construct a decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("account mutation unexpectedly completed a decoder")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject parsing because typed mutation input is supplied separately.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("account mutation unexpectedly parsed JSON")
    }
}

/// obtain one request through the actual ingress, body, origin, and rate owners.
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("mutation requested a decoder") },
    ) else {
        panic!("account mutation did not complete body admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("account mutation did not preserve parser fallthrough"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.66").unwrap(),
                now_ms: 1_000,
                partition_digest: [0; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("account mutation admission sampled overload status"),
        )
        .unwrap()
    else {
        panic!("account mutation was not admitted")
    };
    request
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
        // preserve one held persistence turn before settlement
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
    // permit auth and held persistence to advance without an executor
    for _ in 0..24 {
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("account mutation fixture remained pending")
}

struct RequiredUserAuth;

impl AuthEffects for RequiredUserAuth {
    type Error = ();

    /// return one validated subject only for the required user boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(input.authorization, Some("Bearer user-mutation"));
        ready(Ok(ValidatedJwt {
            subject: Some(USER_SUBJECT.into()),
            issued_at_seconds: Some(ISSUED_AT_SECONDS),
            access_token: input.authorization,
        }))
    }

    /// keep the synthetic user identity above the revocation watermark.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, USER_SUBJECT);
        assert_eq!(issued_at_seconds, ISSUED_AT_SECONDS);
        ready(Ok(false))
    }
}

/// construct an opaque user through the actual required-auth owner.
fn authorized_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("Bearer user-mutation"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "POST",
        request_url: "https://ferry.fyi/api/user",
    };
    match settle(authorize(AuthMode::Required, input, &mut RequiredUserAuth)).unwrap() {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("required fixture did not produce an authorized user")
        }
    }
}

struct UserEffects {
    fail_update: bool,
    trace: Arc<Mutex<Vec<String>>>,
}

impl UserUpdateEffects for UserEffects {
    type Error = ();

    /// return one held account-scoped settings projection.
    fn find_or_create_settings<'effect>(
        &'effect self,
        request: UserUpdateSettingsRequest<'effect>,
    ) -> impl Future<Output = Result<UserUpdateSettingsState, Self::Error>> + Send + 'effect {
        assert_eq!(request.subject, USER_SUBJECT);
        assert_eq!(request.defaults.app_metadata, AppMetadata::default());
        assert!(request.defaults.favorite_route_ids.is_empty());
        self.trace.lock().unwrap().push("find".into());
        ready(Ok(UserUpdateSettingsState {
            app_metadata: UserUpdateNormalizedMetadata::from_parts(
                AppMetadata::default(),
                UserUpdateJson::Object(Vec::new()),
            ),
            favorite_route_ids: vec!["sea-bi".into()],
            subject: USER_SUBJECT.into(),
        }))
    }

    /// preserve deterministic route collation for the controlled fixture.
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }

    /// normalize only the already-held empty metadata object.
    fn normalize_app_metadata(
        &self,
        input: &UserUpdateJson,
    ) -> Option<UserUpdateNormalizedMetadata> {
        matches!(input, UserUpdateJson::Object(fields) if fields.is_empty()).then(|| {
            UserUpdateNormalizedMetadata::from_parts(AppMetadata::default(), input.clone())
        })
    }

    /// reject ticket lookup projection because this fixture submits no tickets.
    fn saved_ticket_lookup_id(&self, _: &str) -> String {
        panic!("settings fixture unexpectedly projected a ticket")
    }

    /// hold and then settle the exact subject-scoped settings persistence effect.
    fn update_settings<'effect>(
        &'effect self,
        subject: &'effect str,
        app_metadata: &'effect UserUpdateNormalizedMetadata,
        favorite_route_ids: Option<&'effect [String]>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        assert_eq!(subject, USER_SUBJECT);
        assert_eq!(app_metadata.known(), &AppMetadata::default());
        assert_eq!(
            favorite_route_ids,
            Some(["ana-sj".to_owned(), "sea-bi".to_owned()].as_slice())
        );
        self.trace.lock().unwrap().push("update".into());
        HeldOnce::new(if self.fail_update { Err(()) } else { Ok(()) })
    }

    /// reject ticket pruning because the fixture submits no ticket metadata.
    fn delete_unsaved_user_tickets<'effect>(
        &'effect self,
        _: &'effect str,
        _: &'effect [String],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// return one compact supporter projection after settings persistence.
    fn supporter_summary<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<SupporterSummary, Self::Error>> + Send + 'effect {
        assert_eq!(subject, USER_SUBJECT);
        self.trace.lock().unwrap().push("supporter".into());
        ready(Ok(SupporterSummary {
            active: true,
            active_until: None,
            ads_enabled: false,
            lifecycle_state: SupporterLifecycleState::Active,
            resolved: true,
            revision: "v1:1:1".into(),
        }))
    }
}

struct UserStatus {
    trace: Arc<Mutex<Vec<String>>>,
}

impl UserRouteStatusPort for UserStatus {
    /// record final status sampling after the held settings effect settles.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().unwrap().push("status".into());
        READY_STATUS
    }
}

/// construct one decoded settings update without retaining raw request bytes.
fn settings_input() -> UserUpdateJson {
    UserUpdateJson::Object(vec![(
        "favoriteRouteIds".into(),
        UserUpdateJson::Array(vec![
            UserUpdateJson::String("sea-bi".into()),
            UserUpdateJson::String("ana-sj".into()),
            UserUpdateJson::String("sea-bi".into()),
        ]),
    )])
}

#[derive(Default)]
struct TicketState {
    fail_delete: bool,
    trace: Vec<String>,
}

#[derive(Clone, Default)]
struct TicketEffects(Arc<Mutex<TicketState>>);

impl TicketLookupUrlParser for TicketEffects {
    /// retain the controlled raw ticket ID as its canonical lookup key.
    fn parse_ticket_lookup_url(&self, _: &str) -> Option<TicketLookupUrl> {
        None
    }
}

impl TicketLookupEffects for TicketEffects {
    type CacheTransport = Self;
    type SettingsTransport = Self;

    /// reject clocks because deletion does not sample lookup time.
    fn now_millis(&self) -> i64 {
        panic!("ticket deletion unexpectedly sampled lookup time")
    }

    /// clone the inert held account-cache transport.
    fn cache_transport(&self) -> Self::CacheTransport {
        self.clone()
    }

    /// reject settings construction because deletion bypasses lookup settings.
    fn settings_transport(&self) -> Self::SettingsTransport {
        panic!("ticket deletion unexpectedly constructed settings")
    }

    /// reject providers because deletion is persistence-only.
    fn fetch_ticket(
        &self,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<Option<Ticket>, TicketProviderFailure>> + Send {
        ready(Err(TicketProviderFailure::Other))
    }

    /// reject lookup diagnostics because deletion has its own terminal response.
    fn cache_diagnostic(&self, _: TicketCacheDiagnostic) {
        panic!("ticket deletion unexpectedly emitted a cache diagnostic")
    }
}

impl UserTicketCacheSqlTransport for TicketEffects {
    type Error = ();

    /// reject clocks because the delete statement carries no timestamp.
    fn now_millis(&mut self) -> i64 {
        panic!("ticket deletion unexpectedly sampled a persistence clock")
    }

    /// reject reads because the exact delete owner performs no cache lookup.
    fn select<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<Option<UserTicketSqlRow>, Self::Error>> + Send + 'a {
        ready(Err(()))
    }

    /// hold the exact bound subject/ticket deletion without physical persistence.
    fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        assert_eq!(sql, USER_TICKET_DELETE_SQL);
        assert_eq!(binds[0], UserTicketBind::Text(TICKET_SUBJECT));
        assert_eq!(binds[1], UserTicketBind::Text("fixture-ticket"));
        let mut state = self.0.lock().unwrap();
        state.trace.push("delete".into());
        let result = if state.fail_delete { Err(()) } else { Ok(()) };
        drop(state);
        HeldOnce::new(result)
    }
}

impl AdminTicketSettingsSqlTransport for TicketEffects {
    type Error = ();
    type Transaction = ();

    /// keep the unreachable lookup-settings transaction inert.
    fn begin_control(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }

    /// keep the unreachable lookup-settings read inert.
    fn select_control<'a>(
        &'a mut self,
        _: KeyedReadScope<'a, ()>,
        _: &'static str,
        _: &'static str,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a {
        ready(Err(()))
    }

    /// reject unreachable singleton creation clocks.
    fn sample_create_millis(&mut self) -> i64 {
        panic!("ticket deletion unexpectedly sampled settings creation time")
    }

    /// keep the unreachable lookup-settings creation inert.
    fn insert_control<'a>(
        &'a mut self,
        _: &'a mut (),
        _: &'static str,
        _: &'static str,
        _: AdminTicketSettingsCreateBind,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a {
        ready(Err(()))
    }

    /// keep the unreachable lookup-settings commit inert.
    fn commit_control(&mut self, _: ()) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }

    /// reject unreachable singleton update clocks.
    fn sample_update_millis(&mut self) -> i64 {
        panic!("ticket deletion unexpectedly sampled settings update time")
    }

    /// keep the unreachable lookup-settings update inert.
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
    /// reject task custody because scoped deletion runs directly.
    fn spawn_ticket_task(&self, _: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        panic!("ticket deletion unexpectedly spawned lookup work")
    }
}

struct TicketAuth {
    state: Arc<Mutex<TicketState>>,
}

impl AuthEffects for TicketAuth {
    type Error = ();

    /// validate one bearer only through the route's existing optional-auth owner.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Optional);
        assert_eq!(input.authorization, Some("Bearer ticket-mutation"));
        self.state.lock().unwrap().trace.push("validate".into());
        ready(Ok(ValidatedJwt {
            subject: Some(TICKET_SUBJECT.into()),
            issued_at_seconds: Some(ISSUED_AT_SECONDS),
            access_token: input.authorization,
        }))
    }

    /// retain the route's revocation-watermark check before persistence.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, TICKET_SUBJECT);
        assert_eq!(issued_at_seconds, ISSUED_AT_SECONDS);
        self.state.lock().unwrap().trace.push("revoked".into());
        ready(Ok(false))
    }
}

struct TicketStatus {
    state: Arc<Mutex<TicketState>>,
}

impl TicketReadRouteStatusPort for TicketStatus {
    /// record status only when the existing delete owner emits JSON.
    fn wsf_status(&mut self) -> WsfStatus {
        self.state.lock().unwrap().trace.push("status".into());
        READY_STATUS
    }
}

/// construct the route-owned optional-auth input for one ticket deletion.
fn ticket_auth_input() -> AuthInput<'static> {
    AuthInput {
        authorization: Some("Bearer ticket-mutation"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "DELETE",
        request_url: "https://ferry.fyi/api/tickets/fixture-ticket",
    }
}

/// execute one ticket mutation through its held lookup-service owner.
fn execute_ticket(
    fail_delete: bool,
) -> (
    OrdinaryAccountMutationResponse<'static>,
    Arc<Mutex<TicketState>>,
) {
    let state = Arc::new(Mutex::new(TicketState {
        fail_delete,
        trace: Vec::new(),
    }));
    let effects = TicketEffects(Arc::clone(&state));
    let service = Arc::new(TicketLookupService::new(effects, NeverSpawner));
    let route = TicketReadRoute::new(service);
    let mut auth = TicketAuth {
        state: Arc::clone(&state),
    };
    let mut status = TicketStatus {
        state: Arc::clone(&state),
    };
    let OrdinaryAccountMutation::Response(response) = settle(execute_ordinary_ticket_delete(
        admitted("DELETE", "/api/tickets/fixture-ticket"),
        OrdinaryRuntimeEnvironment::Production,
        &route,
        ticket_auth_input(),
        &mut auth,
        &mut status,
    ))
    .unwrap() else {
        panic!("canonical ticket deletion was not consumed")
    };
    (response, state)
}

/// user update preserves typed identity, held persistence order, and response bytes.
#[test]
fn user_settings_update_preserves_typed_owner_and_held_effects() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = UserEffects {
        fail_update: false,
        trace: Arc::clone(&trace),
    };
    let mut status = UserStatus {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let OrdinaryAccountMutation::Response(response) =
        settle(execute_ordinary_user_settings_update(
            admitted("POST", "/api/user"),
            OrdinaryRuntimeEnvironment::Production,
            &user,
            &settings_input(),
            &effects,
            &mut status,
        ))
        .unwrap()
    else {
        panic!("canonical user settings update was not consumed")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(
        response.kind,
        OrdinaryAccountMutationKind::UserSettingsUpdate
    );
    assert_eq!(
        &*trace.lock().unwrap(),
        &["find", "update", "supporter", "status"]
    );
    assert_eq!(response.allow_origin, None);
    assert_eq!(response.vary_append, None);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.robots, None);
    assert_eq!(plan.www_authenticate, None);
    assert!(plan.buffered.body.is_some());
    let body = std::str::from_utf8(response.representation().unwrap()).unwrap();
    assert!(body.contains(USER_SUBJECT));
    assert!(body.contains("\"favoriteRouteIds\":[\"ana-sj\",\"sea-bi\"]"));
}

/// user persistence failure samples status only after the held effect settles.
#[test]
fn user_settings_failure_preserves_terminal_status_order() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = UserEffects {
        fail_update: true,
        trace: Arc::clone(&trace),
    };
    let mut status = UserStatus {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let OrdinaryAccountMutation::Response(response) =
        settle(execute_ordinary_user_settings_update(
            admitted("POST", "/api/user"),
            OrdinaryRuntimeEnvironment::Production,
            &user,
            &settings_input(),
            &effects,
            &mut status,
        ))
        .unwrap()
    else {
        panic!("failed user settings update was not consumed")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(&*trace.lock().unwrap(), &["find", "update", "status"]);
    assert_eq!(plan.buffered.status, 500);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert!(
        std::str::from_utf8(response.representation().unwrap())
            .unwrap()
            .contains("\"error\":\"internal_error\"")
    );
}

/// successful ticket deletion retains optional auth and exact bodyless 204 semantics.
#[test]
fn ticket_delete_preserves_held_scoped_persistence_and_no_body() {
    let (response, state) = execute_ticket(false);
    let plan = response.plan(Freshness::default());
    assert_eq!(response.kind, OrdinaryAccountMutationKind::TicketDelete);
    assert_eq!(
        &state.lock().unwrap().trace,
        &["validate", "revoked", "delete"]
    );
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(plan.buffered.status, 204);
    assert_eq!(plan.buffered.body, None);
    assert_eq!(plan.content_type, None);
    assert_eq!(plan.robots, None);
    assert_eq!(plan.www_authenticate, None);
    assert_eq!(plan.buffered.content_length, ContentLengthPlan::Remove);
    assert_eq!(response.representation(), None);
}

/// failed ticket persistence samples terminal status after the held driver result.
#[test]
fn ticket_delete_failure_preserves_terminal_error_response() {
    let (response, state) = execute_ticket(true);
    let plan = response.plan(Freshness::default());
    assert_eq!(
        &state.lock().unwrap().trace,
        &["validate", "revoked", "delete", "status"]
    );
    assert_eq!(plan.buffered.status, 500);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert!(plan.buffered.body.is_some());
    assert!(
        std::str::from_utf8(response.representation().unwrap())
            .unwrap()
            .contains("\"error\":\"internal_error\"")
    );
}

/// unrelated admitted routes return unchanged without starting mutation effects.
#[test]
fn unrelated_route_returns_without_user_mutation_effects() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = UserEffects {
        fail_update: false,
        trace: Arc::clone(&trace),
    };
    let mut status = UserStatus {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let OrdinaryAccountMutation::Other(request) = settle(execute_ordinary_user_settings_update(
        admitted("POST", "/api/supporter/reconcile"),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        &settings_input(),
        &effects,
        &mut status,
    ))
    .unwrap() else {
        panic!("mutation owner consumed an unrelated route")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/supporter/reconcile"
    );
    assert!(trace.lock().unwrap().is_empty());
}

/// admitted settings update terminates through the existing shared private writer.
#[test]
fn user_settings_terminal_executes_and_writes_existing_response() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = UserEffects {
        fail_update: false,
        trace: Arc::clone(&trace),
    };
    let mut status = UserStatus {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let input = settings_input();
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_user_settings_update_terminal(
        OrdinaryParsedDispatch::Admitted(admitted("POST", "/api/user")),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryUserSettingsUpdateTerminalPorts {
            user: &user,
            input: &input,
            effects: &effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(
        &*trace.lock().unwrap(),
        &["find", "update", "supporter", "status"]
    );
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert!(matches!(sink.events.last(), Some(Event::End(Some(_)))));
}

/// unrelated admitted route keeps its owner without settings effects or output.
#[test]
fn user_settings_terminal_preserves_unrelated_dispatch() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = UserEffects {
        fail_update: false,
        trace: Arc::clone(&trace),
    };
    let mut status = UserStatus {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let input = settings_input();
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_user_settings_update_terminal(
        OrdinaryParsedDispatch::Admitted(admitted("POST", "/api/features")),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryUserSettingsUpdateTerminalPorts {
            user: &user,
            input: &input,
            effects: &effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap()
    .expect("unrelated settings dispatch lost its owner");
    let OrdinaryParsedDispatch::Admitted(request) = remaining else {
        panic!("unrelated settings dispatch changed ownership")
    };
    assert_eq!(request.ingress().request().target, "/api/features");
    assert!(trace.lock().unwrap().is_empty());
    assert!(sink.events.is_empty());
}
