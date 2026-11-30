use std::{
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        ios_migration::{
            IosMigrationLinkResponseStatus, IosMigrationProfile, IosMigrationProviderIdentity,
            IosMigrationTokenProfile, IosMigrationVerificationOutcome,
        },
        public_features::{FeatureFlagReadRequest, FeatureFlagRow},
        supporter_status_route::SupporterStatusEffectOutcome,
    },
    contract::WsfStatus,
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        early_policy::PeerTransport,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const SUBJECT: &str = "test-account-status-subject";
const ISSUED_AT_SECONDS: f64 = 1_777_777_777.0;

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because every fixture request is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected account-status terminal codec")
    }

    /// Reject codec completion because every fixture request is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected account-status terminal codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Reject JSON parsing because every fixture request is bodyless.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected account-status terminal parser")
    }
}

/// Run actual bodyless parsing and ordinary policy admission without transport effects.
fn parsed(method: &'static str, target: &'static str) -> OrdinaryParsedDispatch<'static, ()> {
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
        panic!("account-status read did not complete body admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("account-status parser fallthrough failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.47").unwrap(),
                now_ms: 1_000,
                partition_digest: [4, 7, 4, 7, 4, 7],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// Poll one deliberately ready application graph without an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit the existing bounded promise-observation yields
    for _ in 0..16 {
        // stop at the first completed held effect
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("inert account-status terminal fixture remained pending")
}

struct RequiredAuth;

impl AuthEffects for RequiredAuth {
    type Error = ();

    /// Return one already-validated synthetic identity through the required owner.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(ISSUED_AT_SECONDS),
            access_token: input.authorization,
        }))
    }

    /// Keep the synthetic identity above the inert revocation watermark.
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

/// Obtain the opaque identity only through the existing required-auth boundary.
fn authorized_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("Bearer inert-account-status"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "GET",
        request_url: "https://ferry.fyi/api/features/me",
    };
    // accept only the existing required-auth success variant
    match settle(authorize(AuthMode::Required, input, &mut RequiredAuth)).unwrap() {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("required fixture did not produce an authorized identity")
        }
    }
}

struct Effects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl FeatureMeEffects for Effects {
    type Error = ();

    /// Start both existing feature reads and return an inert private failure.
    fn read_flag(
        &self,
        request: FeatureFlagReadRequest,
    ) -> impl Future<Output = Result<FeatureFlagRow, Self::Error>> + Send {
        self.trace.lock().unwrap().push(request.name.as_str());
        ready(Err(()))
    }

    /// Reject allowlist access because failed feature reads stop before subject lookup.
    fn subject_allowlisted<'effect>(
        &'effect self,
        _: crate::api::public_features::FeatureFlagName,
        _: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        std::future::poll_fn(|_| panic!("failed feature reads reached allowlist"))
    }
}

impl SupporterStatusEffects for Effects {
    /// Return one terminal unauthorized projection after observing the opaque identity.
    fn get_status<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, ISSUED_AT_SECONDS);
        self.trace.lock().unwrap().push("supporter");
        ready(SupporterStatusEffectOutcome::Unauthorized)
    }

    /// Keep the mutation-only reconciliation effect inert.
    fn reconcile<'effect>(
        &'effect self,
        _: &'effect str,
        _: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        std::future::poll_fn(|_| panic!("status read reached supporter reconciliation"))
    }
}

impl IosMigrationEffects for Effects {
    type Error = ();

    /// Preserve the existing normalization boundary without external state.
    fn normalize_email_en_us(&self, email: Option<&str>) -> Option<String> {
        email.map(str::to_lowercase)
    }

    /// Return one inert private profile failure after observing the opaque identity.
    fn profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationProfile, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.lock().unwrap().push("ios-profile");
        ready(Err(()))
    }

    /// Keep the mutation-only secondary-profile effect inert.
    fn token_profile<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationTokenProfile, Self::Error>> + Send + 'effect {
        std::future::poll_fn(|_| panic!("status read reached secondary profile"))
    }

    /// Keep the mutation-only verification effect inert.
    fn send_verification<'effect>(
        &'effect self,
        _: &'static str,
        _: &'effect str,
        _: &'static str,
    ) -> impl Future<Output = Result<IosMigrationVerificationOutcome, Self::Error>> + Send + 'effect
    {
        std::future::poll_fn(|_| panic!("status read reached verification send"))
    }

    /// Keep the mutation-only identity-link effect inert.
    fn link_identity<'effect>(
        &'effect self,
        _: &'effect str,
        _: &'effect IosMigrationProviderIdentity,
    ) -> impl Future<Output = Result<IosMigrationLinkResponseStatus, Self::Error>> + Send + 'effect
    {
        std::future::poll_fn(|_| panic!("status read reached identity link"))
    }
}

struct SupporterStatus {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl SupporterStatusRouteStatusPort for SupporterStatus {
    /// Retain only the supporter owner's final status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().unwrap().push("supporter-status");
        status()
    }
}

#[derive(Default)]
struct Sink {
    statuses: Vec<u16>,
    set: Vec<BufferedHeaderName>,
    appended: Vec<BufferedHeaderName>,
    bodies: Vec<Option<Vec<u8>>>,
}

impl BufferedResponseSink for Sink {
    type Error = ();

    /// Retain final status selection without physical transmission.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        self.statuses.push(status);
        Ok(())
    }

    /// Retain only typed set-header ownership.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.set.push(name);
        Ok(())
    }

    /// Retain only typed append-header ownership.
    fn append(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.appended.push(name);
        Ok(())
    }

    /// Accept the existing Vary append without formatting a header.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept existing header removal without a physical response.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Copy final representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// Return one stable final status projection for each selected read owner.
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// Execute one terminal fixture with shared inert effects and no physical output.
fn execute(
    dispatch: OrdinaryParsedDispatch<'static, ()>,
    effects: &Effects,
    trace: &Arc<Mutex<Vec<&'static str>>>,
    sink: &mut Sink,
) -> Result<
    Option<OrdinaryParsedDispatch<'static, ()>>,
    OrdinaryTerminalError<(), IosMigrationRouteError>,
> {
    let user = authorized_user();
    let ios_route = IosMigrationRoute::default();
    let mut supporter_status = SupporterStatus {
        trace: Arc::clone(trace),
    };
    settle(execute_ordinary_account_status_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAccountStatusTerminalPorts {
            user: &user,
            feature_effects: effects,
            supporter_effects: effects,
            supporter_status: &mut supporter_status,
            ios_route: &ios_route,
            ios_effects: effects,
            status: &mut || {
                trace.lock().unwrap().push("status");
                status()
            },
        },
        Freshness::default(),
        sink,
    ))
}

/// Feature-me selects only its existing private owner and writes one finalized response.
#[test]
fn feature_me_executes_exact_owner_and_writes() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Effects {
        trace: Arc::clone(&trace),
    };
    let mut sink = Sink::default();
    let remaining = execute(
        parsed("GET", "/api/features/me"),
        &effects,
        &trace,
        &mut sink,
    )
    .unwrap();

    assert!(remaining.is_none());
    assert_eq!(
        *trace.lock().unwrap(),
        ["leaderboards", "automaticLeaderboardCheckins", "status"]
    );
    assert_eq!(sink.statuses, [500]);
    assert!(sink.set.contains(&BufferedHeaderName::ContentType));
    // the canonical authenticated API class does not consume an ordinary limiter
    assert!(!sink.appended.contains(&BufferedHeaderName::RateLimit));
    assert_eq!(sink.bodies.len(), 1);
}

/// Supporter status selects only its token-time-aware owner and writes once.
#[test]
fn supporter_status_executes_exact_owner_and_writes() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Effects {
        trace: Arc::clone(&trace),
    };
    let mut sink = Sink::default();
    let remaining = execute(parsed("GET", "/api/supporter"), &effects, &trace, &mut sink).unwrap();

    assert!(remaining.is_none());
    assert_eq!(*trace.lock().unwrap(), ["supporter", "supporter-status"]);
    assert_eq!(sink.statuses, [401]);
    assert_eq!(sink.bodies.len(), 1);
}

/// iOS migration status selects only its read owner and writes one private response.
#[test]
fn ios_status_executes_exact_owner_and_writes() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Effects {
        trace: Arc::clone(&trace),
    };
    let mut sink = Sink::default();
    let remaining = execute(
        parsed("GET", "/api/ios-migration/status"),
        &effects,
        &trace,
        &mut sink,
    )
    .unwrap();

    assert!(remaining.is_none());
    assert_eq!(*trace.lock().unwrap(), ["ios-profile", "status"]);
    assert_eq!(sink.statuses, [500]);
    assert_eq!(sink.bodies.len(), 1);
}

/// Unrelated admitted and held-preflight dispatches retain their original owners.
#[test]
fn unrelated_and_preflight_dispatches_remain_intact() {
    // exercise both an admitted account owner and a parser-held preflight
    for (method, target) in [("GET", "/api/user"), ("OPTIONS", "/api/features/me")] {
        let trace = Arc::new(Mutex::new(Vec::new()));
        let effects = Effects {
            trace: Arc::clone(&trace),
        };
        let mut sink = Sink::default();
        let remaining = execute(parsed(method, target), &effects, &trace, &mut sink)
            .unwrap()
            .expect("unselected account-status dispatch disappeared");

        // the original admitted or preflight parser variant remains distinguishable
        match remaining {
            OrdinaryParsedDispatch::Admitted(request) => {
                assert_eq!(request.ingress().request().target, target);
            }
            OrdinaryParsedDispatch::PreflightHeld { .. } => assert_eq!(method, "OPTIONS"),
            OrdinaryParsedDispatch::Terminal { .. }
            | OrdinaryParsedDispatch::InconsistentSelection(_) => {
                panic!("unselected dispatch changed ownership")
            }
        }
        assert!(trace.lock().unwrap().is_empty());
        assert!(sink.statuses.is_empty());
        assert!(sink.bodies.is_empty());
    }
}
