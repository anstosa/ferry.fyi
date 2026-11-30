use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use crate::{
    api::{
        admin_business_ordinary_dispatch::AdminBusinessDispatchBody,
        admin_content_policy::{
            AdminAnnouncement, AdminContent, AdminContentMutationFailure, AdminContentObject,
            AdminContentPolicyEffects, CrawlerAccess, CrawlerPolicy, LeaderboardDiscovery,
            MaintenanceBanner, SiteSettings,
        },
    },
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::{
            AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
        },
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt, authorize,
        },
        application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{
            BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink,
            tests::{Event, Sink},
        },
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        freshness::Freshness,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiLimitOverrides, OrdinaryApiOriginInput, OrdinaryApiRateInput,
            OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryApplicationRequest, BoundOrdinaryDecoded, OrdinaryBodyPreparation,
            OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure, OrdinaryParsedDispatch,
            prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

use super::*;

const BODY: &[u8] = br#"{"decoded":"outside-application"}"#;
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because fixture bodies use identity transfer.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected content codec")
    }

    /// Reject codec completion because fixture bodies use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected content codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// Observe framed bytes while typed content decoding remains outside this application.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(())
    }
}

/// Complete outer admission shared by bodyless and already-decoded content requests.
fn finish_admission(
    decoded: BoundOrdinaryDecoded<'static, ()>,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.63").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 3, 6, 3, 6, 3],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("owner-admin content did not reach the application")
    };
    request
}

/// Complete actual ordinary ingress and admission for one bodyless content read.
fn admitted_read(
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
        panic!("content read did not select bodyless admission")
    };
    let decoded = body
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("content read decoding failed"));
    finish_admission(decoded)
}

/// Complete actual body framing, parsing, and admission for one content mutation.
fn admitted_mutation(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    finish_admission(decoded_mutation(method, target))
}

/// Complete actual mutation framing and parsing before shared admission runs.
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
        panic!("content mutation body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("content mutation framing failed"));
    representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("content mutation parsing failed"))
}

/// Complete bodyless parsing while retaining the pre-admission decoded request.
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
        panic!("bodyless content request did not complete parsing")
    };
    body.decode(&mut Parser)
        .unwrap_or_else(|_| panic!("bodyless content parsing failed"))
}

/// Produce one actual preflight or terminal parser outcome without entering the application.
fn bodyless_outcome(
    method: &'static str,
    target: &'static str,
    origin: Option<&'static str>,
) -> OrdinaryParsedDispatch<'static, ()> {
    bodyless_decoded(method, target)
        .admit(
            OrdinaryApiOriginInput {
                origin_header: origin,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.63").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 3, 6, 3, 6, 3],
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

/// Poll one source-only future whose in-memory effects settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("owner-admin content fixture remained pending"),
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// Return one validated subject through the existing authentication boundary.
    fn validate<'request>(
        &mut self,
        _: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(100.0),
            subject: Some("auth0|owner".into()),
        }))
    }

    /// Keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// Obtain an unforgeable verified user without constructing private auth fields.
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
            request_url: "https://ferry.fyi/api/admin/content",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("owner fixture did not produce a verified user")
    };
    user
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CallKind {
    CreateAnnouncement,
    SaveAnnouncement,
    Maintenance,
    SiteSettings,
    CrawlerPolicy,
    LeaderboardDiscovery,
}

#[derive(Debug, Eq, PartialEq)]
struct RecordedCall {
    id: Option<String>,
    keys: Vec<String>,
    kind: CallKind,
}

struct Effects {
    owner: bool,
    calls: Mutex<Vec<RecordedCall>>,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// Build one isolated owner or nonowner content fixture.
    fn new(owner: bool) -> Self {
        Self {
            owner,
            calls: Mutex::new(Vec::new()),
            trace: Mutex::new(Vec::new()),
        }
    }

    /// Retain only observable content field scope and route identity.
    fn record(&self, kind: CallKind, id: Option<String>, body: AdminContentObject) {
        self.trace.lock().unwrap().push("mutation".into());
        self.calls.lock().unwrap().push(RecordedCall {
            id,
            keys: body.into_iter().map(|(key, _)| key).collect(),
            kind,
        });
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// Freeze the owner-cache clock for deterministic content requests.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return the selected token-bound identity before private content effects.
    fn user_info<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("owner".into());
        // select only the fixture identity returned through the existing owner boundary
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|owner".into(),
        }))
    }

    /// Keep compatibility lookup unreachable after an authoritative identity response.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// Compare every confirmation byte through the existing required port.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        assert_eq!(provided.len(), expected.len());
        self.trace.lock().unwrap().push("compare".into());
        let mut difference = 0_u8;
        // visit every byte through one fixed iteration count
        for (provided, expected) in provided.iter().zip(expected) {
            difference |= provided ^ expected;
        }
        difference == 0
    }
}

impl AdminContentPolicyEffects for Effects {
    type ReadError = ();

    /// Return one private owner projection without storage.
    fn get_admin_content(
        &self,
    ) -> impl Future<Output = Result<AdminContent, Self::ReadError>> + Send {
        self.trace.lock().unwrap().push("read".into());
        ready(Ok(content()))
    }

    /// Retain create field scope without generating or storing an identifier.
    fn create_announcement(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send {
        self.record(CallKind::CreateAnnouncement, None, body);
        ready(Ok(announcement()))
    }

    /// Retain the decoded route identifier and preserved update field scope.
    fn save_announcement<'effect>(
        &'effect self,
        id: &'effect str,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send + 'effect
    {
        self.record(CallKind::SaveAnnouncement, Some(id.into()), body);
        ready(Ok(announcement()))
    }

    /// Retain maintenance field scope without persistence.
    fn set_maintenance(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<MaintenanceBanner, AdminContentMutationFailure>> + Send {
        self.record(CallKind::Maintenance, None, body);
        ready(Ok(settings().maintenance))
    }

    /// Retain combined settings field scope without persistence.
    fn save_site_settings(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<SiteSettings, AdminContentMutationFailure>> + Send {
        self.record(CallKind::SiteSettings, None, body);
        ready(Ok(settings()))
    }

    /// Retain crawler field scope without persistence.
    fn set_crawler_policy(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<CrawlerPolicy, AdminContentMutationFailure>> + Send {
        self.record(CallKind::CrawlerPolicy, None, body);
        ready(Ok(settings().crawler_policy))
    }

    /// Retain discovery field scope without persistence.
    fn set_leaderboard_discovery(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<LeaderboardDiscovery, AdminContentMutationFailure>> + Send
    {
        self.record(CallKind::LeaderboardDiscovery, None, body);
        ready(Ok(LeaderboardDiscovery {
            indexing_enabled: false,
            sharing_enabled: true,
        }))
    }
}

/// Build one owner-visible announcement fixture.
fn announcement() -> AdminAnnouncement {
    AdminAnnouncement {
        body: "Body".into(),
        id: "00000000-0000-4000-8000-000000000001".into(),
        published: false,
        title: "Notice".into(),
    }
}

/// Build one combined settings fixture.
fn settings() -> SiteSettings {
    SiteSettings {
        crawler_policy: CrawlerPolicy {
            ai_crawlers: CrawlerAccess::Disallow,
            disallow_paths: vec!["/account".into()],
        },
        leaderboard_indexing_enabled: true,
        leaderboard_sharing_enabled: false,
        maintenance: MaintenanceBanner {
            enabled: true,
            message: "Brief notice".into(),
        },
    }
}

/// Build one complete private content projection.
fn content() -> AdminContent {
    let settings = settings();
    AdminContent {
        announcements: vec![announcement()],
        crawler_policy: settings.crawler_policy,
        leaderboard_indexing_enabled: settings.leaderboard_indexing_enabled,
        leaderboard_sharing_enabled: settings.leaderboard_sharing_enabled,
        maintenance: settings.maintenance,
    }
}

/// Build one exact typed confirmation body with route-specific fields.
fn confirmed_body(
    action: &str,
    target: &str,
    fields: Vec<(String, AdminConfirmationJsonValue)>,
) -> AdminTypedConfirmationBody {
    let mut body = vec![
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
    ];
    body.extend(fields);
    AdminTypedConfirmationBody::Object(body)
}

/// Build the minimal announcement fields observed by the typed service owner.
fn announcement_fields() -> Vec<(String, AdminConfirmationJsonValue)> {
    vec![
        (
            "title".into(),
            AdminConfirmationJsonValue::String("Notice".into()),
        ),
        (
            "body".into(),
            AdminConfirmationJsonValue::String("Body".into()),
        ),
        ("published".into(), AdminConfirmationJsonValue::Bool(false)),
    ]
}

/// Wrap one typed decoded mutation body in the existing dispatcher input.
fn mutation_input(body: AdminTypedConfirmationBody) -> AdminBusinessDispatchInput {
    let mut input = AdminBusinessDispatchInput::without_body();
    input.body = AdminBusinessDispatchBody::AdminConfirmation(body);
    input
}

/// Build one semantically unique non-clone business-admin sidecar for custody assertions.
fn custody_input(marker: &str) -> AdminBusinessDispatchInput {
    mutation_input(AdminTypedConfirmationBody::Object(vec![(
        "custody".into(),
        AdminConfirmationJsonValue::String(marker.into()),
    )]))
}

/// Assert and consume one exact custody marker without cloning its decoded body.
fn assert_custody_marker(input: AdminBusinessDispatchInput, expected: &str) {
    let AdminBusinessDispatchBody::AdminConfirmation(AdminTypedConfirmationBody::Object(fields)) =
        input.body
    else {
        panic!("content handoff changed its input profile")
    };
    let [(key, value)] = fields.as_slice() else {
        panic!("content handoff changed its custody field count")
    };
    assert_eq!(key, "custody");
    assert!(*value == AdminConfirmationJsonValue::String(expected.into()));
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

    /// Reject body completion after the terminal status refusal.
    fn end(&mut self, _: Option<&[u8]>) -> Result<(), Self::Error> {
        panic!("body write followed rejected status")
    }
}

/// Execute one admitted content request through the actual dispatcher and route owner.
fn execute(
    request: BoundOrdinaryApplicationRequest<'static, ()>,
    input: AdminBusinessDispatchInput,
    effects: &Effects,
) -> OrdinaryAdminContentResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let result = settle(execute_ordinary_admin_content(
        request,
        OrdinaryRuntimeEnvironment::Production,
        input,
        OrdinaryAdminContentPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: || STATUS,
        },
    ))
    .expect("ordinary admin content wire");
    let OrdinaryAdminContentApplication::Response(response) = result else {
        panic!("owner-admin content route was not selected")
    };
    response
}

/// Content GET retains private policy, outer headers, and owner-first execution.
#[test]
fn content_get_executes_existing_owner() {
    let effects = Effects::new(true);
    let response = execute(
        admitted_read("GET", "/api/admin/content"),
        AdminBusinessDispatchInput::without_body(),
        &effects,
    );
    assert_eq!(response.method, AdminBusinessMethod::Get);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert!(response.rate.is_none());
    assert!(response.strict_transport_security.is_some());
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 200);
    assert!(plan.buffered.body.is_some());
    assert!(String::from_utf8_lossy(response.representation()).contains("/account"));
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["owner", "read"]);
}

/// Content HEAD preserves the complete representation while suppressing transmission.
#[test]
fn content_head_preserves_selected_method() {
    let effects = Effects::new(true);
    let response = execute(
        admitted_read("HEAD", "/api/admin/content"),
        AdminBusinessDispatchInput::without_body(),
        &effects,
    );
    assert_eq!(response.method, AdminBusinessMethod::Head);
    assert!(response.plan(Freshness::default()).buffered.body.is_none());
    assert!(!response.representation().is_empty());
}

/// Content reads return a mismatched non-clone body sidecar without owner or read effects.
#[test]
fn content_read_preserves_wrong_sidecar_profile() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let result = settle(execute_ordinary_admin_content(
        admitted_read("GET", "/api/admin/content"),
        OrdinaryRuntimeEnvironment::Production,
        custody_input("read-wrong-profile"),
        OrdinaryAdminContentPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: || STATUS,
        },
    ))
    .unwrap();
    let OrdinaryAdminContentApplication::Other { request, input } = result else {
        panic!("content read consumed a mismatched body profile")
    };

    assert_eq!(request.ingress().request().target, "/api/admin/content");
    assert_custody_marker(input, "read-wrong-profile");
    assert!(effects.trace.lock().unwrap().is_empty());
    assert!(effects.calls.lock().unwrap().is_empty());
}

/// Announcement POST strips confirmation metadata before the create effect.
#[test]
fn announcement_create_preserves_privacy_boundary() {
    let effects = Effects::new(true);
    let response = execute(
        admitted_mutation("POST", "/api/admin/content/announcements"),
        mutation_input(confirmed_body(
            "publish-announcement",
            "announcement:new",
            announcement_fields(),
        )),
        &effects,
    );
    assert_eq!(response.method, AdminBusinessMethod::Post);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 201);
    assert_eq!(
        effects.calls.lock().unwrap().as_slice(),
        [RecordedCall {
            id: None,
            keys: vec!["title".into(), "body".into(), "published".into()],
            kind: CallKind::CreateAnnouncement,
        }]
    );
}

/// Announcement PUT retains decoded route identity and allowed post-confirmation metadata.
#[test]
fn announcement_update_preserves_typed_route_owner() {
    let effects = Effects::new(true);
    let id = "00000000-0000-4ABC-8DEF-000000000001";
    let response = execute(
        admitted_mutation(
            "PUT",
            "/api/admin/content/announcements/00000000-0000-4%41BC-8DEF-000000000001",
        ),
        mutation_input(confirmed_body(
            "publish-announcement",
            &format!("announcement:{id}"),
            announcement_fields(),
        )),
        &effects,
    );
    assert_eq!(response.method, AdminBusinessMethod::Put);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 200);
    assert_eq!(
        effects.calls.lock().unwrap().as_slice(),
        [RecordedCall {
            id: Some(id.into()),
            keys: vec![
                "action".into(),
                "target".into(),
                "title".into(),
                "body".into(),
                "published".into(),
            ],
            kind: CallKind::SaveAnnouncement,
        }]
    );
}

/// Maintenance PUT preserves its explicit content fields through confirmation.
#[test]
fn maintenance_update_executes_existing_owner() {
    let effects = Effects::new(true);
    let response = execute(
        admitted_mutation("PUT", "/api/admin/content/maintenance"),
        mutation_input(confirmed_body(
            "set-maintenance-banner",
            "site:maintenance",
            vec![
                ("enabled".into(), AdminConfirmationJsonValue::Bool(true)),
                (
                    "message".into(),
                    AdminConfirmationJsonValue::String("Brief notice".into()),
                ),
            ],
        )),
        &effects,
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 200);
    assert_eq!(
        effects.calls.lock().unwrap()[0].keys,
        ["action", "target", "enabled", "message"]
    );
}

/// A nonowner is rejected before the private content read effect.
#[test]
fn owner_denial_remains_inside_existing_route() {
    let effects = Effects::new(false);
    let response = execute(
        admitted_read("GET", "/api/admin/content"),
        AdminBusinessDispatchInput::without_body(),
        &effects,
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 403);
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["owner"]);
}

/// An unrelated business-admin route returns without owner or content effects.
#[test]
fn unrelated_route_returns_to_original_owner() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let result = settle(execute_ordinary_admin_content(
        admitted_mutation("POST", "/api/admin/notifications/pause"),
        OrdinaryRuntimeEnvironment::Production,
        mutation_input(AdminTypedConfirmationBody::Other),
        OrdinaryAdminContentPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: || STATUS,
        },
    ))
    .expect("unrelated ordinary admin content route");
    let OrdinaryAdminContentApplication::Other { request, input } = result else {
        panic!("unrelated content route changed application ownership")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/notifications/pause"
    );
    assert!(matches!(
        input.body,
        AdminBusinessDispatchBody::AdminConfirmation(AdminTypedConfirmationBody::Other)
    ));
    assert!(effects.trace.lock().unwrap().is_empty());
}

/// The content terminal selects one canonical write owner and emits its finalized response.
#[test]
fn content_mutation_terminal_executes_and_writes() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_admin_content_mutation_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_mutation(
            "POST",
            "/api/admin/content/announcements",
        )),
        OrdinaryRuntimeEnvironment::Production,
        mutation_input(confirmed_body(
            "publish-announcement",
            "announcement:new",
            announcement_fields(),
        )),
        OrdinaryAdminContentPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: || STATUS,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();

    assert!(remaining.is_none());
    assert!(sink.events.contains(&Event::Status(201)));
    assert!(matches!(sink.events.last(), Some(Event::End(Some(_)))));
    assert_eq!(effects.calls.lock().unwrap().len(), 1);
}

/// Content reads retain their independent terminal without effects or output.
#[test]
fn content_mutation_terminal_preserves_read_owner() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_admin_content_mutation_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_read("GET", "/api/admin/content")),
        OrdinaryRuntimeEnvironment::Production,
        AdminBusinessDispatchInput::without_body(),
        OrdinaryAdminContentPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: || STATUS,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap()
    .expect("content read lost its terminal owner");

    assert!(matches!(
        remaining.input.body,
        AdminBusinessDispatchBody::None
    ));
    let OrdinaryParsedDispatch::Admitted(request) = remaining.dispatch else {
        panic!("content read changed parser ownership")
    };
    assert_eq!(request.ingress().request().target, "/api/admin/content");
    assert!(effects.trace.lock().unwrap().is_empty());
    assert!(sink.events.is_empty());
}

/// Every canonical content mutation reaches exactly one current route owner and output.
#[test]
fn content_terminal_covers_all_six_write_registrations() {
    let id = "00000000-0000-4ABC-8DEF-000000000001";
    // exercise every exact content write registration with a valid route-owned body
    for (method, target, body, expected) in [
        (
            "POST",
            "/api/admin/content/announcements",
            confirmed_body(
                "publish-announcement",
                "announcement:new",
                announcement_fields(),
            ),
            CallKind::CreateAnnouncement,
        ),
        (
            "PUT",
            "/api/admin/content/announcements/00000000-0000-4%41BC-8DEF-000000000001",
            confirmed_body(
                "publish-announcement",
                &format!("announcement:{id}"),
                announcement_fields(),
            ),
            CallKind::SaveAnnouncement,
        ),
        (
            "PUT",
            "/api/admin/content/maintenance",
            confirmed_body(
                "set-maintenance-banner",
                "site:maintenance",
                vec![
                    ("enabled".into(), AdminConfirmationJsonValue::Bool(true)),
                    (
                        "message".into(),
                        AdminConfirmationJsonValue::String("Brief notice".into()),
                    ),
                ],
            ),
            CallKind::Maintenance,
        ),
        (
            "PUT",
            "/api/admin/content/settings",
            confirmed_body(
                "save-site-settings",
                "site:settings",
                vec![(
                    "leaderboardIndexingEnabled".into(),
                    AdminConfirmationJsonValue::Bool(true),
                )],
            ),
            CallKind::SiteSettings,
        ),
        (
            "PUT",
            "/api/admin/content/crawler-policy",
            confirmed_body(
                "update-crawler-policy",
                "site:crawler-policy",
                vec![(
                    "aiCrawlers".into(),
                    AdminConfirmationJsonValue::String("disallow".into()),
                )],
            ),
            CallKind::CrawlerPolicy,
        ),
        (
            "PUT",
            "/api/admin/content/leaderboard-discovery",
            confirmed_body(
                "update-crawler-policy",
                "site:leaderboard-discovery",
                vec![(
                    "indexingEnabled".into(),
                    AdminConfirmationJsonValue::Bool(false),
                )],
            ),
            CallKind::LeaderboardDiscovery,
        ),
    ] {
        let effects = Effects::new(true);
        let authorizer = OwnerAuthorizer::new();
        let user = verified_user();
        let mut sink = Sink::default();
        let remaining = settle(execute_ordinary_admin_content_mutation_terminal(
            OrdinaryParsedDispatch::Admitted(admitted_mutation(method, target)),
            OrdinaryRuntimeEnvironment::Production,
            mutation_input(body),
            OrdinaryAdminContentPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &effects,
                status: || STATUS,
            },
            Freshness::default(),
            &mut sink,
        ))
        .unwrap();

        assert!(remaining.is_none());
        assert_eq!(effects.calls.lock().unwrap().as_slice()[0].kind, expected);
        assert_eq!(effects.calls.lock().unwrap().len(), 1);
        assert!(matches!(sink.events.last(), Some(Event::End(Some(_)))));
    }
}

/// Unselected, malformed, and non-admitted requests retain their exact non-clone sidecar.
#[test]
fn content_terminal_preserves_all_unselected_custody() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let preflight = bodyless_outcome(
        "OPTIONS",
        "/api/admin/content/announcements",
        Some("https://ferry.fyi"),
    );
    let terminal = quota_terminal();
    let inconsistent = OrdinaryParsedDispatch::InconsistentSelection(bodyless_decoded(
        "GET",
        "/api/admin/content",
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
            "unrelated",
            OrdinaryParsedDispatch::Admitted(admitted_mutation(
                "POST",
                "/api/admin/notifications/pause",
            )),
        ),
        (
            "malformed",
            OrdinaryParsedDispatch::Admitted(admitted_mutation(
                "PUT",
                "/api/admin/content/announcements/00000000%ZZ",
            )),
        ),
        ("preflight", preflight),
        ("terminal", terminal),
        ("inconsistent", inconsistent),
    ] {
        let mut sink = Sink::default();
        let handoff = settle(execute_ordinary_admin_content_mutation_terminal(
            dispatch,
            OrdinaryRuntimeEnvironment::Production,
            custody_input(marker),
            OrdinaryAdminContentPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &effects,
                status: || STATUS,
            },
            Freshness::default(),
            &mut sink,
        ))
        .unwrap()
        .expect("unselected content mutation lost custody");

        assert_custody_marker(handoff.input, marker);
        assert!(sink.events.is_empty());
    }
    assert!(effects.trace.lock().unwrap().is_empty());
    assert!(effects.calls.lock().unwrap().is_empty());
}

/// An exact content write with the wrong body profile returns the complete original input.
#[test]
fn content_terminal_preserves_wrong_body_profile() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut sink = Sink::default();
    let handoff = settle(execute_ordinary_admin_content_mutation_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_mutation(
            "POST",
            "/api/admin/content/announcements",
        )),
        OrdinaryRuntimeEnvironment::Production,
        AdminBusinessDispatchInput::without_body(),
        OrdinaryAdminContentPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: || STATUS,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap()
    .expect("wrong content body profile lost custody");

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

/// A selected owner refusal is terminal and never reaches the content mutation effect.
#[test]
fn content_terminal_security_refusal_does_not_fall_through() {
    let effects = Effects::new(false);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_admin_content_mutation_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_mutation(
            "POST",
            "/api/admin/content/announcements",
        )),
        OrdinaryRuntimeEnvironment::Production,
        mutation_input(confirmed_body(
            "publish-announcement",
            "announcement:new",
            announcement_fields(),
        )),
        OrdinaryAdminContentPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: || STATUS,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();

    assert!(remaining.is_none());
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["owner"]);
    assert!(effects.calls.lock().unwrap().is_empty());
    assert_eq!(sink.events.first(), Some(&Event::Status(403)));
}

/// A selected output refusal surfaces once without replaying its completed mutation.
#[test]
fn content_terminal_output_refusal_never_replays() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut sink = RejectOutput { status_calls: 0 };
    let result = settle(execute_ordinary_admin_content_mutation_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_mutation(
            "POST",
            "/api/admin/content/announcements",
        )),
        OrdinaryRuntimeEnvironment::Production,
        mutation_input(confirmed_body(
            "publish-announcement",
            "announcement:new",
            announcement_fields(),
        )),
        OrdinaryAdminContentPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: || STATUS,
        },
        Freshness::default(),
        &mut sink,
    ));

    assert!(matches!(
        result,
        Err(OrdinaryTerminalError::Output("sink refusal"))
    ));
    assert_eq!(effects.calls.lock().unwrap().len(), 1);
    assert_eq!(sink.status_calls, 1);
}
