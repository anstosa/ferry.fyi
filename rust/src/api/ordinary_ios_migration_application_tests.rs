use std::{
    future::{Future, ready},
    pin::{Pin, pin},
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use super::*;
use crate::{
    api::ios_migration::{
        AUTH0_GOOGLE_CONNECTION, IosMigrationLinkResponseStatus, IosMigrationProfile,
        IosMigrationProviderIdentity, IosMigrationTokenProfile, IosMigrationVerificationOutcome,
    },
    contract::WsfStatus,
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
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

const SUBJECT: &str = "google-oauth2|ordinary-ios";
const READY: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject decoding because typed migration input is supplied separately.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("iOS migration unexpectedly decoded a body")
    }

    /// reject completion because admitted fixtures never construct a decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("iOS migration unexpectedly completed a decoder")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject parsing because typed migration input is supplied separately.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("iOS migration unexpectedly parsed JSON")
    }
}

/// obtain one request through the actual ingress, body, origin and rate owners.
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("migration requested a decoder") },
    ) else {
        panic!("iOS migration did not complete body admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("iOS migration did not preserve parser fallthrough"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.91").unwrap(),
                now_ms: 1_000,
                partition_digest: [9; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("iOS migration admission sampled overload status"),
        )
        .unwrap()
    else {
        panic!("iOS migration was not admitted")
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
        // preserve one held provider-port turn before settlement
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
    // permit auth and held provider ports to advance without an executor
    for _ in 0..24 {
        // return the first controlled terminal value
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("iOS migration fixture remained pending")
}

struct RequiredAuth;

impl AuthEffects for RequiredAuth {
    type Error = ();

    /// return one validated fixture identity through required authentication.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(1_777_777_780.0),
            access_token: input.authorization,
        }))
    }

    /// keep the controlled fixture identity above the revocation watermark.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, 1_777_777_780.0);
        ready(Ok(false))
    }
}

/// obtain an unforgeable user from the shared required-auth boundary.
fn authorized_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer ios-migration-fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://ferry.fyi/api/ios-migration/verification-email",
        },
        &mut RequiredAuth,
    ))
    .expect("fixture authorization must succeed");
    // retain only an actual shared-boundary user decision
    match decision {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("fixture authorization did not admit a user")
        }
    }
}

/// return one trusted partition observation owned by ordinary admission.
fn migration_admission() -> IosMigrationAdmission {
    IosMigrationAdmission {
        trusted_partition: IpPartition::from_trusted_text("192.0.2.91").unwrap(),
        now_ms: 2_000,
    }
}

/// minimal decoded object view whose empty instance contains no credential field.
struct FixtureJson<'a>(&'a [(&'a str, &'a str)]);

impl Json for FixtureJson<'_> {
    type Node = usize;

    /// describe the root object and each string value.
    fn kind(&self, node: usize) -> Kind<'_> {
        // zero is the object root
        if node == 0 {
            Kind::Object
        } else {
            Kind::String(self.0[node - 1].1)
        }
    }

    /// resolve one own string field.
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        (node == 0)
            .then(|| self.0.iter().position(|(key, _)| *key == name))
            .flatten()
            .map(|index| index + 1)
    }

    /// report that this fixture contains no arrays.
    fn array_len(&self, _: usize) -> Option<usize> {
        None
    }

    /// keep array items unreachable in this object-only fixture.
    fn array_item(&self, _: usize, _: usize) -> Option<usize> {
        None
    }
}

impl IosMigrationRequestJson for FixtureJson<'_> {
    /// return the exact fixture own-key count.
    fn object_len(&self, node: usize) -> Option<usize> {
        (node == 0).then_some(self.0.len())
    }
}

struct Effects {
    google_profile: bool,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// construct one inert migration effect owner.
    const fn new(google_profile: bool) -> Self {
        Self {
            google_profile,
            trace: Mutex::new(Vec::new()),
        }
    }

    /// copy the current observable call order.
    fn trace(&self) -> Vec<String> {
        self.trace.lock().unwrap().clone()
    }
}

impl IosMigrationEffects for Effects {
    type Error = ();

    /// normalize only the controlled fixture email.
    fn normalize_email_en_us(&self, email: Option<&str>) -> Option<String> {
        email.map(|value| value.trim().to_lowercase())
    }

    /// return one held subject-bound profile without provider access.
    fn profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationProfile, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.lock().unwrap().push("profile".into());
        let identities = if self.google_profile {
            vec![IosMigrationProviderIdentity {
                connection: AUTH0_GOOGLE_CONNECTION.into(),
                provider: AUTH0_GOOGLE_CONNECTION.into(),
                user_id: "ordinary-ios".into(),
            }]
        } else {
            Vec::new()
        };
        HeldOnce::new(Ok(IosMigrationProfile {
            email: Some("RIDER@EXAMPLE.COM".into()),
            email_verified: true,
            identities,
            subject: subject.into(),
        }))
    }

    /// reject secondary-token resolution from these noncredential fixtures.
    fn token_profile<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationTokenProfile, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// retain exact verification parameters and return one held business outcome.
    fn send_verification<'effect>(
        &'effect self,
        connection: &'static str,
        email: &'effect str,
        provider: &'static str,
    ) -> impl Future<Output = Result<IosMigrationVerificationOutcome, Self::Error>> + Send + 'effect
    {
        self.trace
            .lock()
            .unwrap()
            .push(format!("verification:{connection}:{email}:{provider}"));
        HeldOnce::new(Ok(IosMigrationVerificationOutcome::UserNotFound))
    }

    /// reject identity linking from these noncredential fixtures.
    fn link_identity<'effect>(
        &'effect self,
        _: &'effect str,
        _: &'effect IosMigrationProviderIdentity,
    ) -> impl Future<Output = Result<IosMigrationLinkResponseStatus, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }
}

/// invalid primary identity stops before the held verification effect.
#[test]
fn verification_preserves_primary_identity_policy() {
    let user = authorized_user();
    let effects = Effects::new(false);
    let route = IosMigrationRoute::default();
    let result = settle(execute_ordinary_ios_migration_verification(
        admitted("POST", "/api/ios-migration/verification-email"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryIosMigrationExecution {
            route: &route,
            user: &user,
            admission: migration_admission(),
        },
        || READY,
        &effects,
    ))
    .unwrap();
    let OrdinaryIosMigration::Response(response) = result else {
        panic!("canonical verification route was not consumed")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(response.kind, OrdinaryIosMigrationKind::VerificationEmail);
    assert_eq!(effects.trace(), ["profile"]);
    assert_eq!(plan.buffered.status, 409);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("google_identity_required")
    );
}

/// verified primary identity reaches only the held verification owner.
#[test]
fn verification_preserves_business_outcome_and_nested_limit() {
    let user = authorized_user();
    let effects = Effects::new(true);
    let route = IosMigrationRoute::default();
    let result = settle(execute_ordinary_ios_migration_verification(
        admitted("POST", "/api/ios-migration/verification-email"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryIosMigrationExecution {
            route: &route,
            user: &user,
            admission: migration_admission(),
        },
        || READY,
        &effects,
    ))
    .unwrap();
    let OrdinaryIosMigration::Response(response) = result else {
        panic!("canonical verification route was not consumed")
    };
    let nested = response
        .nested_rate_limit
        .expect("verification must retain its nested limit")
        .draft8_headers([9; 6]);
    assert_eq!(
        effects.trace(),
        [
            "profile",
            "verification:Username-Password-Authentication:rider@example.com:auth0"
        ]
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 409);
    assert!(nested.policy.contains("q=5"));
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
}

/// missing link input remains within the existing decoder and business owner.
#[test]
fn link_preserves_existing_invalid_request_policy_without_effects() {
    let user = authorized_user();
    let effects = Effects::new(true);
    let route = IosMigrationRoute::default();
    let json = FixtureJson(&[]);
    let result = settle(execute_ordinary_ios_migration_link(
        admitted("POST", "/api/ios-migration/link"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryIosMigrationExecution {
            route: &route,
            user: &user,
            admission: migration_admission(),
        },
        IosMigrationLinkInput {
            json: &json,
            root: Some(0),
        },
        || READY,
        &effects,
    ))
    .unwrap();
    let OrdinaryIosMigration::Response(response) = result else {
        panic!("canonical link route was not consumed")
    };
    assert_eq!(response.kind, OrdinaryIosMigrationKind::IdentityLink);
    assert!(effects.trace().is_empty());
    assert_eq!(response.plan(Freshness::default()).buffered.status, 400);
    assert!(response.nested_rate_limit.is_some());
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("invalid_request")
    );
}

/// verification selection returns the link route unchanged.
#[test]
fn verification_returns_link_route_unchanged() {
    let user = authorized_user();
    let effects = Effects::new(true);
    let route = IosMigrationRoute::default();
    let result = settle(execute_ordinary_ios_migration_verification(
        admitted("POST", "/api/ios-migration/link"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryIosMigrationExecution {
            route: &route,
            user: &user,
            admission: migration_admission(),
        },
        || panic!("handoff sampled status"),
        &effects,
    ))
    .unwrap();
    let OrdinaryIosMigration::Other(request) = result else {
        panic!("verification application consumed the link route")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/ios-migration/link"
    );
    assert!(effects.trace().is_empty());
}

/// link selection returns the verification route unchanged.
#[test]
fn link_returns_verification_route_unchanged() {
    let user = authorized_user();
    let effects = Effects::new(true);
    let route = IosMigrationRoute::default();
    let json = FixtureJson(&[]);
    let result = settle(execute_ordinary_ios_migration_link(
        admitted("POST", "/api/ios-migration/verification-email"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryIosMigrationExecution {
            route: &route,
            user: &user,
            admission: migration_admission(),
        },
        IosMigrationLinkInput {
            json: &json,
            root: None,
        },
        || panic!("handoff sampled status"),
        &effects,
    ))
    .unwrap();
    let OrdinaryIosMigration::Other(request) = result else {
        panic!("link application consumed the verification route")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/ios-migration/verification-email"
    );
    assert!(effects.trace().is_empty());
}
