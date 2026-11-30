use std::{
    cmp::Ordering,
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        authenticated_leaderboard_route::{
            AuthenticatedLeaderboardPreferences, AuthenticatedLeaderboardPreferencesOutcome,
            AuthenticatedLeaderboardPreferencesUpdate, AuthenticatedTerminalCheckinOutcome,
            AuthenticatedTerminalLocation, AuthenticatedTerminalPresenceOutcome,
            AuthenticatedVesselCheckin, AuthenticatedVesselCheckinOutcome,
        },
        ios_migration::{
            IosMigrationLinkResponseStatus, IosMigrationProfile, IosMigrationProviderIdentity,
            IosMigrationTokenProfile, IosMigrationVerificationOutcome,
        },
        public_features::{FeatureFlagReadRequest, FeatureFlagRow},
        supporter_status_route::SupporterStatusEffectOutcome,
        user_read::{UserReadNormalizedMetadata, UserSettingsProjection, UserSettingsReadRequest},
    },
    contract::{WsfStatus, generated_supporter::SupporterSummary},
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

const SUBJECT: &str = "auth0|authenticated-read-terminal";
const TRUSTED_ORIGINS: &[&str] = &["https://ferry.fyi"];

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because every authenticated read fixture is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected authenticated-read codec")
    }

    /// Reject codec completion because every authenticated read fixture is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected authenticated-read codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Reject JSON parsing because every authenticated read fixture is bodyless.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected authenticated-read JSON")
    }
}

/// Parse and admit one bodyless request through the actual ordinary ingress owners.
fn parsed(
    method: &'static str,
    target: &'static str,
    requested_method: Option<&'static str>,
) -> OrdinaryParsedDispatch<'static, ()> {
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
        panic!("authenticated read did not complete body admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("authenticated-read parser fallthrough failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: requested_method.map(|_| "https://ferry.fyi"),
                requested_method,
                requested_headers: None,
                trusted_origins: TRUSTED_ORIGINS,
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.96").unwrap(),
                now_ms: 1_000,
                partition_digest: [9, 6, 9, 6, 9, 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// Poll only deliberately ready fixture futures with bounded progress.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit the existing bounded promise-observation yields
    for _ in 0..32 {
        // return the first completed terminal value
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("authenticated-read fixture remained pending")
}

struct RequiredAuth;

impl AuthEffects for RequiredAuth {
    type Error = ();

    /// Return one validated subject through the required-auth boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.to_owned()),
            issued_at_seconds: Some(123.0),
            access_token: input.authorization,
        }))
    }

    /// Keep the validated subject above the inert revocation watermark.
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

struct RefusedAuth;

impl AuthEffects for RefusedAuth {
    type Error = ();

    /// Preserve a required verifier refusal as claims without a subject.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: None,
            issued_at_seconds: None,
            access_token: input.authorization,
        }))
    }

    /// Reject any accidental watermark lookup for subject-free claims.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        std::future::poll_fn(|_| panic!("subject-free refusal reached revocation"))
    }
}

/// Obtain the opaque identity only through the existing required-auth owner.
fn authorized_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer authenticated-read-fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://ferry.fyi/api/user",
        },
        &mut RequiredAuth,
    ))
    .unwrap();
    // accept only the trusted required-auth success carrier
    match decision {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("required fixture did not produce an authorized user")
        }
    }
}

struct UserEffects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl UserReadEffects for UserEffects {
    type Error = ();

    /// Select the current-user owner and return one inert private failure.
    fn read_settings<'effect>(
        &'effect self,
        request: UserSettingsReadRequest<'effect>,
    ) -> impl Future<Output = Result<UserSettingsProjection, Self::Error>> + Send + 'effect {
        assert_eq!(request.subject, SUBJECT);
        self.trace.lock().unwrap().push("current-user");
        ready(Err(()))
    }

    /// Preserve deterministic ordering for the unreachable success path.
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }

    /// Keep normalization persistence unreachable after the inert read failure.
    fn update_app_metadata<'effect>(
        &'effect self,
        _: &'effect str,
        _: &'effect UserReadNormalizedMetadata,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        std::future::poll_fn(|_| panic!("failed user read reached metadata update"))
    }

    /// Keep supporter projection unreachable after the inert read failure.
    fn supporter_summary<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<SupporterSummary, Self::Error>> + Send + 'effect {
        std::future::poll_fn(|_| panic!("failed user read reached supporter summary"))
    }
}

struct LeaderboardEffects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl AuthenticatedLeaderboardEffects for LeaderboardEffects {
    type Error = ();

    /// Select the leaderboard owner and return one inert private failure.
    fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.lock().unwrap().push("leaderboard");
        ready(Err(()))
    }

    /// Keep account deletion unreachable from the read-only composition.
    fn delete_account<'effect>(
        &'effect mut self,
        _: &'effect str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// Keep terminal check-in reads unreachable after feature failure.
    fn terminal_checkin_status<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// Keep vessel check-in reads unreachable after feature failure.
    fn vessel_checkin_status<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// Keep preference reads unreachable after feature failure.
    fn read_preferences<'effect>(
        &'effect mut self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferences, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// Keep preference mutations unreachable from the read-only composition.
    fn update_preferences<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: AuthenticatedLeaderboardPreferencesUpdate,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferencesOutcome, Self::Error>>
    + Send
    + 'effect {
        ready(Err(()))
    }

    /// Keep vessel mutations unreachable from the read-only composition.
    fn checkin_vessel<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: AuthenticatedVesselCheckin,
    ) -> impl Future<Output = Result<AuthenticatedVesselCheckinOutcome, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// Keep terminal mutations unreachable from the read-only composition.
    fn checkin_terminal<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: AuthenticatedTerminalLocation,
    ) -> impl Future<Output = Result<AuthenticatedTerminalCheckinOutcome, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// Keep presence mutations unreachable from the read-only composition.
    fn record_terminal_presence<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: AuthenticatedTerminalLocation,
    ) -> impl Future<Output = Result<AuthenticatedTerminalPresenceOutcome, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }
}

struct StatusEffects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl FeatureMeEffects for StatusEffects {
    type Error = ();

    /// Retain each selected feature read before returning an inert failure.
    fn read_flag(
        &self,
        request: FeatureFlagReadRequest,
    ) -> impl Future<Output = Result<FeatureFlagRow, Self::Error>> + Send {
        self.trace.lock().unwrap().push(request.name.as_str());
        ready(Err(()))
    }

    /// Keep allowlist lookup unreachable after feature failures.
    fn subject_allowlisted<'effect>(
        &'effect self,
        _: crate::api::public_features::FeatureFlagName,
        _: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        std::future::poll_fn(|_| panic!("failed feature read reached allowlist"))
    }
}

impl SupporterStatusEffects for StatusEffects {
    /// Select the supporter owner and return its established unauthorized projection.
    fn get_status<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, 123.0);
        self.trace.lock().unwrap().push("supporter");
        ready(SupporterStatusEffectOutcome::Unauthorized)
    }

    /// Keep mutation-only reconciliation unreachable from the read composition.
    fn reconcile<'effect>(
        &'effect self,
        _: &'effect str,
        _: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        std::future::poll_fn(|_| panic!("supporter read reached reconciliation"))
    }
}

impl IosMigrationEffects for StatusEffects {
    type Error = ();

    /// Preserve the existing inert email normalization boundary.
    fn normalize_email_en_us(&self, email: Option<&str>) -> Option<String> {
        email.map(str::to_lowercase)
    }

    /// Select the iOS migration status owner and return one inert private failure.
    fn profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationProfile, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.lock().unwrap().push("ios-status");
        ready(Err(()))
    }

    /// Keep secondary-token lookup unreachable from the status read.
    fn token_profile<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationTokenProfile, Self::Error>> + Send + 'effect {
        std::future::poll_fn(|_| panic!("status read reached secondary token"))
    }

    /// Keep verification mutation unreachable from the status read.
    fn send_verification<'effect>(
        &'effect self,
        _: &'static str,
        _: &'effect str,
        _: &'static str,
    ) -> impl Future<Output = Result<IosMigrationVerificationOutcome, Self::Error>> + Send + 'effect
    {
        std::future::poll_fn(|_| panic!("status read reached verification send"))
    }

    /// Keep identity-link mutation unreachable from the status read.
    fn link_identity<'effect>(
        &'effect self,
        _: &'effect str,
        _: &'effect IosMigrationProviderIdentity,
    ) -> impl Future<Output = Result<IosMigrationLinkResponseStatus, Self::Error>> + Send + 'effect
    {
        std::future::poll_fn(|_| panic!("status read reached identity link"))
    }
}

struct CurrentUserStatus {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl UserRouteStatusPort for CurrentUserStatus {
    /// Retain only the current-user owner's final status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().unwrap().push("current-user-status");
        status()
    }
}

struct LeaderboardStatus {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl AuthenticatedLeaderboardStatusPort for LeaderboardStatus {
    /// Retain only the leaderboard owner's final status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().unwrap().push("leaderboard-status");
        status()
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
    bodies: Vec<Option<Vec<u8>>>,
}

impl BufferedResponseSink for Sink {
    type Error = ();

    /// Retain final response status without physical transmission.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        self.statuses.push(status);
        Ok(())
    }

    /// Accept typed set-header ownership without formatting a header.
    fn set(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept typed append-header ownership without formatting a header.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept the existing Vary token without formatting a header.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept typed header removal without a physical response.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Copy final representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// Return one stable status projection for every selected read owner.
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// Execute the composed terminal with separate inert effect carriers and one trusted identity.
fn execute(
    dispatch: OrdinaryParsedDispatch<'static, ()>,
    trace: &Arc<Mutex<Vec<&'static str>>>,
    sink: &mut Sink,
) -> Result<
    Option<OrdinaryParsedDispatch<'static, ()>>,
    OrdinaryTerminalError<(), IosMigrationRouteError>,
> {
    let user = authorized_user();
    let user_effects = UserEffects {
        trace: Arc::clone(trace),
    };
    let mut leaderboard_effects = LeaderboardEffects {
        trace: Arc::clone(trace),
    };
    let status_effects = StatusEffects {
        trace: Arc::clone(trace),
    };
    let mut current_user_status = CurrentUserStatus {
        trace: Arc::clone(trace),
    };
    let mut leaderboard_status = LeaderboardStatus {
        trace: Arc::clone(trace),
    };
    let mut supporter_status = SupporterStatus {
        trace: Arc::clone(trace),
    };
    let ios_route = IosMigrationRoute::default();
    let mut account_status = || {
        trace.lock().unwrap().push("account-status");
        status()
    };
    settle(execute_ordinary_authenticated_read_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAuthenticatedReadTerminalPorts {
            user: &user,
            current_user_effects: &user_effects,
            current_user_status: &mut current_user_status,
            leaderboard_effects: &mut leaderboard_effects,
            leaderboard_status: &mut leaderboard_status,
            feature_effects: &status_effects,
            supporter_effects: &status_effects,
            supporter_status: &mut supporter_status,
            ios_route: &ios_route,
            ios_effects: &status_effects,
            account_status: &mut account_status,
        },
        Freshness::default(),
        sink,
    ))
}

/// Current-user reads stop before every later authenticated read owner.
#[test]
fn current_user_family_executes_from_parsed_dispatch() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut sink = Sink::default();
    let remaining = execute(parsed("GET", "/api/user", None), &trace, &mut sink).unwrap();

    assert!(remaining.is_none());
    assert_eq!(
        *trace.lock().unwrap(),
        ["current-user", "current-user-status"]
    );
    assert_eq!(sink.statuses, [500]);
    assert_eq!(sink.bodies.len(), 1);
}

/// Leaderboard reads stop before every account-status read owner.
#[test]
fn leaderboard_family_executes_from_parsed_dispatch() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut sink = Sink::default();
    let remaining = execute(
        parsed("GET", "/api/leaderboards/preferences", None),
        &trace,
        &mut sink,
    )
    .unwrap();

    assert!(remaining.is_none());
    assert_eq!(
        *trace.lock().unwrap(),
        ["leaderboard", "leaderboard-status"]
    );
    assert_eq!(sink.statuses, [500]);
    assert_eq!(sink.bodies.len(), 1);
}

/// Feature-me reads retain their existing status owner after both earlier handoffs.
#[test]
fn feature_me_family_executes_from_parsed_dispatch() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut sink = Sink::default();
    let remaining = execute(parsed("GET", "/api/features/me", None), &trace, &mut sink).unwrap();

    assert!(remaining.is_none());
    assert_eq!(
        *trace.lock().unwrap(),
        [
            "leaderboards",
            "automaticLeaderboardCheckins",
            "account-status"
        ]
    );
    assert_eq!(sink.statuses, [500]);
    assert_eq!(sink.bodies.len(), 1);
}

/// Supporter reads retain token-time identity and their dedicated status carrier.
#[test]
fn supporter_family_executes_from_parsed_dispatch() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut sink = Sink::default();
    let remaining = execute(parsed("GET", "/api/supporter", None), &trace, &mut sink).unwrap();

    assert!(remaining.is_none());
    assert_eq!(*trace.lock().unwrap(), ["supporter", "supporter-status"]);
    assert_eq!(sink.statuses, [401]);
    assert_eq!(sink.bodies.len(), 1);
}

/// iOS migration status reads retain their typed status owner and route-error carrier.
#[test]
fn ios_status_family_executes_from_parsed_dispatch() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut sink = Sink::default();
    let remaining = execute(
        parsed("GET", "/api/ios-migration/status", None),
        &trace,
        &mut sink,
    )
    .unwrap();

    assert!(remaining.is_none());
    assert_eq!(*trace.lock().unwrap(), ["ios-status", "account-status"]);
    assert_eq!(sink.statuses, [500]);
    assert_eq!(sink.bodies.len(), 1);
}

/// Required-auth refusal cannot mint the identity required by the composed terminal.
#[test]
fn required_auth_refusal_never_enters_composition() {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer refused"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://ferry.fyi/api/user",
        },
        &mut RefusedAuth,
    ))
    .unwrap();

    assert!(matches!(decision, AuthDecision::Unauthorized));
}

/// Unselected admitted and held-preflight dispatches retain exact parser custody.
#[test]
fn unselected_and_held_dispatches_remain_untouched() {
    for dispatch in [
        parsed("GET", "/api/features", None),
        parsed("OPTIONS", "/api/features/me", Some("GET")),
    ] {
        let trace = Arc::new(Mutex::new(Vec::new()));
        let mut sink = Sink::default();
        let remaining = execute(dispatch, &trace, &mut sink)
            .unwrap()
            .expect("unselected authenticated-read dispatch disappeared");

        // preserve the exact admitted or parser-held variant without effects
        match remaining {
            OrdinaryParsedDispatch::Admitted(request) => {
                assert_eq!(request.ingress().request().target, "/api/features");
            }
            OrdinaryParsedDispatch::PreflightHeld { .. } => {}
            OrdinaryParsedDispatch::Terminal { .. }
            | OrdinaryParsedDispatch::InconsistentSelection(_) => {
                panic!("unselected dispatch changed parser custody")
            }
        }
        assert!(trace.lock().unwrap().is_empty());
        assert!(sink.statuses.is_empty());
        assert!(sink.bodies.is_empty());
    }
}
