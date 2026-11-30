use std::{
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use crate::{
    api::{
        ios_migration::{
            AUTH0_GOOGLE_CONNECTION, IosMigrationLinkResponseStatus, IosMigrationProfile,
            IosMigrationProviderIdentity, IosMigrationTokenProfile,
            IosMigrationVerificationOutcome,
        },
        public_features::{FeatureFlagName, FeatureFlagReadRequest, FeatureFlagRow},
        supporter_status_route::SupporterStatusEffectOutcome,
    },
    contract::WsfStatus,
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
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

use super::*;

const SUBJECT: &str = "google-oauth2|ordinary-account-status";
const ISSUED_AT_SECONDS: f64 = 1_777_777_777.0;
const READY: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject decoding because admitted reads are bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("account status read unexpectedly decoded a body")
    }

    /// reject completion because admitted reads never construct a decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("account status read unexpectedly completed a decoder")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject parsing because account status reads have no JSON input.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("account status read unexpectedly parsed JSON")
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("read requested a decoder") },
    ) else {
        panic!("account status read did not complete body admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("account status read did not preserve parser fallthrough"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.55").unwrap(),
                now_ms: 1_000,
                partition_digest: [0; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("account status admission sampled overload status"),
        )
        .unwrap()
    else {
        panic!("account status read was not admitted")
    };
    request
}

/// poll only inert fixture futures that are deliberately ready.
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
    panic!("account status fixture remained pending")
}

struct RequiredAuth;

impl AuthEffects for RequiredAuth {
    type Error = ();

    /// return one validated subject only for the required outer boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(input.authorization, Some("Bearer account-status"));
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.to_owned()),
            issued_at_seconds: Some(ISSUED_AT_SECONDS),
            access_token: input.authorization,
        }))
    }

    /// keep the synthetic required identity above the revocation watermark.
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
        authorization: Some("Bearer account-status"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "GET",
        request_url: "https://ferry.fyi/api/features/me",
    };
    match settle(authorize(AuthMode::Required, input, &mut RequiredAuth)).unwrap() {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("required fixture did not produce an authorized identity")
        }
    }
}

struct FeatureEffects {
    trace: Arc<Mutex<Vec<String>>>,
}

impl FeatureMeEffects for FeatureEffects {
    type Error = ();

    /// return disabled rows so the verified subject reaches both allowlist reads.
    fn read_flag(
        &self,
        request: FeatureFlagReadRequest,
    ) -> impl Future<Output = Result<FeatureFlagRow, Self::Error>> + Send {
        self.trace
            .lock()
            .unwrap()
            .push(format!("read:{}", request.name.as_str()));
        ready(Ok(FeatureFlagRow {
            enabled: false,
            kill_switch: false,
        }))
    }

    /// admit the exact verified subject without any physical allowlist access.
    fn subject_allowlisted<'effect>(
        &'effect self,
        name: FeatureFlagName,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace
            .lock()
            .unwrap()
            .push(format!("allow:{}", name.as_str()));
        ready(Ok(true))
    }
}

struct SupporterEffects {
    trace: Arc<Mutex<Vec<String>>>,
}

impl SupporterStatusEffects for SupporterEffects {
    /// return a terminal authorization outcome after observing the exact token fields.
    fn get_status<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, ISSUED_AT_SECONDS);
        self.trace.lock().unwrap().push("get".into());
        ready(SupporterStatusEffectOutcome::Unauthorized)
    }

    /// keep the unrelated reconciliation effect inert.
    fn reconcile<'effect>(
        &'effect self,
        _: &'effect str,
        _: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        ready(SupporterStatusEffectOutcome::Failed)
    }
}

struct SupporterStatus {
    trace: Arc<Mutex<Vec<String>>>,
}

impl SupporterStatusRouteStatusPort for SupporterStatus {
    /// record the final WSF sample after the supporter effect settles.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().unwrap().push("status".into());
        READY
    }
}

struct IosEffects {
    trace: Arc<Mutex<Vec<String>>>,
}

impl IosMigrationEffects for IosEffects {
    type Error = ();

    /// normalize the controlled fixture email without provider access.
    fn normalize_email_en_us(&self, email: Option<&str>) -> Option<String> {
        email.map(|value| value.trim().to_lowercase())
    }

    /// return one verified Google profile for the exact authorized subject.
    fn profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationProfile, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.lock().unwrap().push("profile".into());
        ready(Ok(IosMigrationProfile {
            email: Some("RIDER@EXAMPLE.COM".into()),
            email_verified: true,
            identities: vec![IosMigrationProviderIdentity {
                connection: AUTH0_GOOGLE_CONNECTION.into(),
                provider: "google-oauth2".into(),
                user_id: "ordinary-account-status".into(),
            }],
            subject: subject.into(),
        }))
    }

    /// keep the unrelated secondary-token effect inert.
    fn token_profile<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationTokenProfile, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// keep the unrelated verification-email effect inert.
    fn send_verification<'effect>(
        &'effect self,
        _: &'static str,
        _: &'effect str,
        _: &'static str,
    ) -> impl Future<Output = Result<IosMigrationVerificationOutcome, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// keep the unrelated identity-link effect inert.
    fn link_identity<'effect>(
        &'effect self,
        _: &'effect str,
        _: &'effect IosMigrationProviderIdentity,
    ) -> impl Future<Output = Result<IosMigrationLinkResponseStatus, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }
}

/// execute the canonical feature-me route with inert typed effects.
fn execute_feature<'request>(
    method: &'request str,
    trace: Arc<Mutex<Vec<String>>>,
) -> OrdinaryAccountStatusReadResponse<'request> {
    let effects = FeatureEffects {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let OrdinaryAccountStatusRead::Response(response) = settle(execute_ordinary_feature_me_read(
        admitted(method, "/api/features/me"),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        || {
            trace.lock().unwrap().push("status".into());
            READY
        },
        &effects,
    )) else {
        panic!("canonical feature-me route was not consumed")
    };
    response
}

/// execute the canonical supporter status route with inert typed effects.
fn execute_supporter<'request>(
    method: &'request str,
    trace: Arc<Mutex<Vec<String>>>,
) -> OrdinaryAccountStatusReadResponse<'request> {
    let effects = SupporterEffects {
        trace: Arc::clone(&trace),
    };
    let mut status = SupporterStatus { trace };
    let user = authorized_user();
    let OrdinaryAccountStatusRead::Response(response) =
        settle(execute_ordinary_supporter_status_read(
            admitted(method, "/api/supporter"),
            OrdinaryRuntimeEnvironment::Production,
            &user,
            &effects,
            &mut status,
        ))
        .unwrap()
    else {
        panic!("canonical supporter status route was not consumed")
    };
    response
}

/// execute the canonical iOS migration status route with inert typed effects.
fn execute_ios<'request>(
    method: &'request str,
    trace: Arc<Mutex<Vec<String>>>,
) -> OrdinaryAccountStatusReadResponse<'request> {
    let effects = IosEffects {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let OrdinaryAccountStatusRead::Response(response) =
        settle(execute_ordinary_ios_migration_status_read(
            admitted(method, "/api/ios-migration/status"),
            OrdinaryRuntimeEnvironment::Production,
            &IosMigrationRoute::default(),
            &user,
            || {
                trace.lock().unwrap().push("status".into());
                READY
            },
            &effects,
        ))
        .unwrap()
    else {
        panic!("canonical iOS migration status route was not consumed")
    };
    response
}

/// feature-me GET preserves typed subject decisions and admitted response fields.
#[test]
fn feature_me_get_preserves_existing_owner_and_outer_response() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let response = execute_feature("GET", Arc::clone(&trace));
    let plan = response.plan(Freshness::default());
    assert_eq!(response.kind, OrdinaryAccountStatusReadKind::FeatureMe);
    assert_eq!(
        &*trace.lock().unwrap(),
        &[
            "read:leaderboards",
            "read:automaticLeaderboardCheckins",
            "allow:leaderboards",
            "allow:automaticLeaderboardCheckins",
            "status",
        ]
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
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("\"automaticLeaderboardCheckinsEnabled\":true")
    );
}

/// feature-me HEAD and conditional GET retain the existing buffered sender.
#[test]
fn feature_me_method_and_revalidation_are_preserved() {
    let head = execute_feature("HEAD", Arc::new(Mutex::new(Vec::new())));
    let head_plan = head.plan(Freshness::default());
    assert_eq!(head_plan.buffered.body, None);
    assert!(matches!(
        head_plan.buffered.content_length,
        ContentLengthPlan::Set(length) if length > 0
    ));
    let get = execute_feature("GET", Arc::new(Mutex::new(Vec::new())));
    let tag = get
        .plan(Freshness::default())
        .buffered
        .etag
        .expect("feature-me response generates a strong tag");
    let revalidated = get.plan(Freshness {
        if_none_match: Some(&tag),
        ..Freshness::default()
    });
    assert_eq!(revalidated.buffered.status, 304);
    assert_eq!(revalidated.buffered.body, None);
    assert_eq!(revalidated.content_type, None);
}

/// supporter GET preserves token time and the existing terminal response metadata.
#[test]
fn supporter_get_preserves_token_time_and_terminal_response() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let response = execute_supporter("GET", Arc::clone(&trace));
    let plan = response.plan(Freshness::default());
    assert_eq!(
        response.kind,
        OrdinaryAccountStatusReadKind::SupporterStatus
    );
    assert_eq!(&*trace.lock().unwrap(), &["get", "status"]);
    assert_eq!(response.cache.cache_control, Some("no-store"));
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

/// supporter HEAD suppresses only transmission and retains semantic length.
#[test]
fn supporter_head_preserves_existing_read_method() {
    let response = execute_supporter("HEAD", Arc::new(Mutex::new(Vec::new())));
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 401);
    assert_eq!(plan.buffered.body, None);
    assert!(matches!(
        plan.buffered.content_length,
        ContentLengthPlan::Set(length) if length > 0
    ));
    assert_eq!(plan.robots, Some("noindex, noarchive"));
}

/// iOS status GET preserves the route owner, verified profile, and private bytes.
#[test]
fn ios_status_get_preserves_existing_owner_and_profile_projection() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let response = execute_ios("GET", Arc::clone(&trace));
    let plan = response.plan(Freshness::default());
    assert_eq!(
        response.kind,
        OrdinaryAccountStatusReadKind::IosMigrationStatus
    );
    assert_eq!(&*trace.lock().unwrap(), &["profile", "status"]);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.robots, None);
    assert_eq!(plan.www_authenticate, None);
    assert!(plan.buffered.body.is_some());
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"email\":\"rider@example.com\""));
    assert!(body.contains("\"state\":\"eligible\""));
}

/// iOS status HEAD and conditional GET retain the existing buffered sender.
#[test]
fn ios_status_method_and_revalidation_are_preserved() {
    let head = execute_ios("HEAD", Arc::new(Mutex::new(Vec::new())));
    let head_plan = head.plan(Freshness::default());
    assert_eq!(head_plan.buffered.body, None);
    assert!(matches!(
        head_plan.buffered.content_length,
        ContentLengthPlan::Set(length) if length > 0
    ));
    let get = execute_ios("GET", Arc::new(Mutex::new(Vec::new())));
    let tag = get
        .plan(Freshness::default())
        .buffered
        .etag
        .expect("iOS status response generates a strong tag");
    let revalidated = get.plan(Freshness {
        if_none_match: Some(&tag),
        ..Freshness::default()
    });
    assert_eq!(revalidated.buffered.status, 304);
    assert_eq!(revalidated.buffered.body, None);
    assert_eq!(revalidated.content_type, None);
}

/// unrelated admitted routes return unchanged without starting private effects.
#[test]
fn unrelated_route_is_returned_without_account_status_effects() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = FeatureEffects {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let OrdinaryAccountStatusRead::Other(request) = settle(execute_ordinary_feature_me_read(
        admitted("GET", "/api/user"),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        || panic!("unrelated route sampled status"),
        &effects,
    )) else {
        panic!("account status owner consumed an unrelated route")
    };
    assert_eq!(request.ingress().request().target, "/api/user");
    assert!(trace.lock().unwrap().is_empty());
}
