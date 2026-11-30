use super::*;
use crate::{
    api::supporter_management::{
        SupporterManagementApiEnvelope, SupporterManagementErrorBody,
        SupporterManagementProviderConfig, SupporterManagementProviderRequest,
        SupporterManagementResponseBody,
    },
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        buffered_response::ContentLengthPlan,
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
            RuntimeSubscription, ScopedRead,
        },
    },
};
use std::{
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const READY: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// build exact private metadata for direct wire fixtures.
fn metadata(
    status: u16,
    retry_after: Option<u32>,
    x_robots_tag: &'static str,
) -> SupporterManagementResponseMetadata {
    SupporterManagementResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        retry_after,
        status,
        surrogate_control: "no-store",
        www_authenticate: None,
        x_robots_tag,
    }
}

/// build one source-shaped successful management response.
fn success_response() -> SupporterManagementResponse {
    SupporterManagementResponse {
        envelope: SupporterManagementApiEnvelope::Route {
            wsf_status: READY,
            body: SupporterManagementResponseBody::Management(
                crate::contract::generated_supporter::SupporterManagementResult {
                    expires_at: None,
                    one_time: true,
                    url: "https://billing.example.invalid/one-\"time\"\n".into(),
                },
            ),
        },
        metadata: metadata(200, None, "noindex, noarchive, nofollow"),
    }
}

/// build one route-owned durable rate refusal.
fn rate_response() -> SupporterManagementResponse {
    SupporterManagementResponse {
        envelope: SupporterManagementApiEnvelope::Route {
            wsf_status: READY,
            body: SupporterManagementResponseBody::Error(SupporterManagementErrorBody::RateLimited),
        },
        metadata: metadata(429, Some(45), "noindex, noarchive"),
    }
}

/// build one shared error-handler response.
fn error_response() -> SupporterManagementResponse {
    SupporterManagementResponse {
        envelope: SupporterManagementApiEnvelope::ErrorHandler {
            body: SupporterManagementResponseBody::Error(
                SupporterManagementErrorBody::InternalError,
            ),
            wsf_status: READY,
        },
        metadata: metadata(500, None, "noindex, noarchive"),
    }
}

/// hex-encode exact response bytes without an external fixture dependency.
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
fn row(name: &str, response: &SupporterManagementWireResponse) -> String {
    let plan = response.plan_post(Freshness::default());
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
        response.metadata.x_robots_tag.into(),
        response
            .metadata
            .retry_after
            .map_or_else(|| "-".into(), |value| value.to_string()),
        response
            .metadata
            .www_authenticate
            .as_deref()
            .unwrap_or("-")
            .into(),
        content_length,
        plan.etag.as_deref().unwrap_or("-").into(),
        plan.body.map_or_else(String::new, hex),
    ]
    .join("\t")
}

#[test]
fn actual_controller_rows_preserve_bytes_order_and_metadata() {
    let fixtures = [
        ("success", success_response()),
        ("rate", rate_response()),
        ("error", error_response()),
    ];
    println!("supporter management route oracle begin");
    // emit each controller state in stable source order.
    for (name, response) in fixtures {
        let wire = encode_supporter_management_response(&response).unwrap();
        println!("{}", row(name, &wire));
    }
    println!("supporter management route oracle end");
}

/// represent one already-decoded provider JSON graph.
enum Item<'a> {
    Null,
    Boolean(bool),
    String(&'a str),
    Object(&'a [(&'a str, usize)]),
}

/// retain fixture nodes by stable numeric identity.
struct Graph<'a>(&'a [Item<'a>]);

impl Json for Graph<'_> {
    type Node = usize;

    /// classify one decoded provider value.
    fn kind(&self, node: usize) -> Kind<'_> {
        match self.0[node] {
            Item::Null => Kind::Null,
            Item::Boolean(value) => Kind::Bool(value),
            Item::String(value) => Kind::String(value),
            Item::Object(_) => Kind::Object,
        }
    }

    /// read one own provider response field.
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        match self.0[node] {
            Item::Object(fields) => fields
                .iter()
                .find_map(|(field, value)| (*field == name).then_some(*value)),
            Item::Null | Item::Boolean(_) | Item::String(_) => None,
        }
    }

    /// reject arrays from this object-only fixture graph.
    fn array_len(&self, _node: usize) -> Option<usize> {
        None
    }

    /// reject array access from this object-only fixture graph.
    fn array_item(&self, _node: usize, _index: usize) -> Option<usize> {
        None
    }
}

#[test]
fn decoded_provider_fields_preserve_nullish_coalescing_inputs() {
    let graph = Graph(&[
        Item::Object(&[("url", 1), ("management_url", 2)]),
        Item::Null,
        Item::String("https://billing.example.invalid/fallback"),
        Item::Object(&[("url", 3), ("management_url", 2)]),
        Item::Boolean(false),
    ]);
    let fallback = decode_supporter_management_provider_body(&graph, Some(0));
    assert_eq!(fallback.url, SupporterManagementProviderField::Nullish);
    assert_eq!(
        fallback.management_url,
        SupporterManagementProviderField::String("https://billing.example.invalid/fallback".into())
    );
    let wrong_primary = decode_supporter_management_provider_body(&graph, Some(3));
    assert_eq!(wrong_primary.url, SupporterManagementProviderField::Other);
    assert_eq!(
        wrong_primary.management_url,
        SupporterManagementProviderField::String("https://billing.example.invalid/fallback".into())
    );
    let primitive = decode_supporter_management_provider_body(&graph, Some(4));
    assert_eq!(primitive.url, SupporterManagementProviderField::Other);
    assert_eq!(
        primitive.management_url,
        SupporterManagementProviderField::Other
    );
}

#[test]
fn post_plan_retains_strong_validator_and_complete_body() {
    let wire = encode_supporter_management_response(&success_response()).unwrap();
    let plan = wire.plan_post(Freshness::default());
    assert_eq!(
        plan.content_length,
        ContentLengthPlan::Set(wire.representation().len())
    );
    assert!(plan.etag.is_some());
    assert_eq!(plan.body, Some(wire.representation()));
}

/// poll only fixture futures that deliberately complete immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("management wire fixture remained pending"),
    }
}

struct AuthFixture;

impl AuthEffects for AuthFixture {
    type Error = ();

    /// return one verified management identity.
    fn validate<'request>(
        &mut self,
        _mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            subject: Some("auth0|management".into()),
            issued_at_seconds: Some(1_777_777_777.0),
            access_token: input.authorization,
        }))
    }

    /// keep the fixture identity admitted.
    fn revoked(
        &mut self,
        _subject: &str,
        _issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// obtain one unforgeable fixture identity through actual auth construction.
fn authorized_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            body_access_token: None,
            dpop_proof: None,
            form_encoded: false,
            method: "POST",
            query_access_token: None,
            request_url: "/api/supporter/management",
        },
        &mut AuthFixture,
    ))
    .unwrap();
    match decision {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("management auth fixture did not admit a user")
        }
    }
}

type Trace = Arc<Mutex<Vec<&'static str>>>;

struct FailedDriver {
    trace: Trace,
}

impl crate::persistence::supporter_runtime_read::SupporterRuntimeRead for FailedDriver {
    type Error = &'static str;

    /// fail the first customer read after recording it.
    fn customer<'a>(
        &'a mut self,
        _sql: &'static str,
        _subject: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send + 'a {
        self.trace.lock().unwrap().push("customer");
        ready(Err("customer-read"))
    }

    /// reject unreachable authority work.
    fn authority_policy(
        &mut self,
        _sql: &'static str,
        _id: &'static str,
    ) -> impl Future<Output = Result<Option<AuthorityPolicy>, Self::Error>> + Send {
        ready(Err("unexpected-authority"))
    }

    /// expose no unreachable sandbox switch.
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        None
    }

    /// reject unreachable allowlist work.
    fn sandbox_allowlist<'a>(
        &'a mut self,
        _sql: &'static str,
        _name: &'static str,
        _subject: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        ready(Err("unexpected-allowlist"))
    }

    /// reject unreachable serialized authority input.
    fn parse_serialized_authority(&mut self, _text: &str) -> Option<AuthorityJson> {
        None
    }

    /// return an unused deterministic clock.
    fn now_millis(&mut self) -> i64 {
        0
    }

    /// reject unreachable entitlement reads.
    fn entitlements<'a>(
        &'a mut self,
        _query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeEntitlement>, Self::Error>> + Send + 'a {
        ready(Err("unexpected-entitlements"))
    }

    /// reject unreachable subscription reads.
    fn subscriptions<'a>(
        &'a mut self,
        _query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeSubscription>, Self::Error>> + Send + 'a {
        ready(Err("unexpected-subscriptions"))
    }
}

impl SupporterManagementSubscriptionSqlTransport for FailedDriver {
    /// reject unreachable management subscription reads.
    fn management_subscriptions(
        &mut self,
        _read: SupporterManagementPreparedRead,
    ) -> impl Future<Output = Result<Vec<SupporterManagementSubscriptionRow>, Self::Error>> + Send
    {
        ready(Err("unexpected-management-subscriptions"))
    }
}

struct UnusedAdmission;

impl SupporterManagementAdmissionDatabase for UnusedAdmission {
    type Error = &'static str;

    /// reject unreachable transaction start.
    fn begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(Err("unexpected-begin"))
    }

    /// reject unreachable failed-begin cleanup.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(Err("unexpected-discard-begin"))
    }

    /// reject unreachable window mutation.
    fn upsert_window<'a>(
        &'a mut self,
        _sql: &'static str,
        _params: SupporterManagementWindowParams<'a>,
    ) -> impl Future<Output = Result<SupporterManagementWindowResult, Self::Error>> + 'a {
        ready(Err("unexpected-upsert"))
    }

    /// reject unreachable commit.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(Err("unexpected-commit"))
    }

    /// reject unreachable failed-commit cleanup.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(Err("unexpected-discard-commit"))
    }

    /// reject unreachable rollback.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(Err("unexpected-rollback"))
    }

    /// reject unreachable failed-rollback cleanup.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(Err("unexpected-discard-rollback"))
    }
}

struct UnusedSecrets;

impl SupporterManagementIpSecretSource for UnusedSecrets {
    /// expose no unreachable primary secret.
    fn supporter_action_hmac_secret(&mut self) -> Option<String> {
        None
    }

    /// expose no unreachable fallback secret.
    fn auth0_server_secret(&mut self) -> Option<String> {
        None
    }
}

struct UnusedHasher;

impl SupporterManagementIpHasher for UnusedHasher {
    type Error = &'static str;

    /// reject unreachable hashing.
    fn hmac_sha256_hex(
        &mut self,
        _secret: &SupporterManagementHmacSecret,
        _message: &str,
    ) -> Result<String, Self::Error> {
        Err("unexpected-hash")
    }
}

struct UnusedProvider;

impl SupporterManagementProviderConfig for UnusedProvider {
    /// expose no unreachable project configuration.
    fn project_id(&mut self) -> Option<String> {
        None
    }

    /// expose no unreachable provider secret.
    fn secret_api_key(&mut self) -> Option<String> {
        None
    }
}

impl SupporterManagementProviderPort for UnusedProvider {
    type Error = &'static str;

    /// reject unreachable provider custody.
    fn start_management_url(
        &mut self,
        _request: SupporterManagementProviderRequest,
        _receipt: SupporterManagementProviderReceipt,
    ) -> Result<(), Self::Error> {
        Err("unexpected-provider")
    }
}

struct TraceStatus {
    trace: Trace,
}

impl SupporterManagementRouteStatusPort for TraceStatus {
    /// record the final response status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().unwrap().push("status");
        READY
    }
}

#[test]
fn actual_application_failure_samples_status_after_the_awaited_read() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut application = SupporterManagementApplication::new();
    let mut driver = FailedDriver {
        trace: Arc::clone(&trace),
    };
    let mut admission = UnusedAdmission;
    let mut secrets = UnusedSecrets;
    let mut hasher = UnusedHasher;
    let mut provider = UnusedProvider;
    let mut status = TraceStatus {
        trace: Arc::clone(&trace),
    };
    let start = settle(start_supporter_management_wire(
        &mut application,
        &authorized_user(),
        None,
        SupporterManagementApplicationPorts {
            transport: &mut driver,
            admission: &mut admission,
            secrets: &mut secrets,
            hasher: &mut hasher,
            provider: &mut provider,
        },
        &mut status,
    ))
    .unwrap();
    let SupporterManagementWireStart::Complete(completion) = start else {
        panic!("failed management read became a provider operation")
    };
    assert_eq!(completion.response.metadata.status, 500);
    assert!(matches!(
        completion.failure,
        Some(crate::api::supporter_management::SupporterManagementStartFailure::Preparation(_))
    ));
    assert_eq!(*trace.lock().unwrap(), ["customer", "status"]);
    assert_eq!(application.pending_requests(), 0);
}
