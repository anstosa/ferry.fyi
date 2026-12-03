use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::authenticated_leaderboard_route::{
        AuthenticatedLeaderboardPreferences, AuthenticatedLeaderboardPreferencesOutcome,
        AuthenticatedTerminalCheckinOutcome, AuthenticatedTerminalLocation,
        AuthenticatedTerminalPresenceOutcome, AuthenticatedVesselCheckin,
        AuthenticatedVesselCheckinOutcome,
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

const SUBJECT: &str = "auth0|leaderboard-account-read";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// bodyless reads never need a content decoder.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec")
    }

    /// bodyless reads never complete a content decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// bodyless reads never invoke the common JSON parser.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected read parser")
    }
}

/// obtain one real admitted ordinary request without a listener or external effect.
fn admitted<'a>(method: &'a str, target: &'a str) -> BoundOrdinaryApplicationRequest<'a, ()> {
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("no codec") },
    ) else {
        panic!("read body ownership")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("read parser fallthrough"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.11").unwrap(),
                now_ms: 1_000,
                partition_digest: [1; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("normal admission must not sample status"),
        )
        .unwrap()
    else {
        panic!("ordinary read admission")
    };
    request
}

/// poll one deliberately ready authenticated-read graph without an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // every inert read settles during its first poll
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert leaderboard fixture unexpectedly pending"),
    }
}

struct AuthFixture;

impl AuthEffects for AuthFixture {
    type Error = ();

    /// return one validated fixture identity through the actual required-auth boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(1_777_777_777.0),
            access_token: request.authorization,
        }))
    }

    /// keep the controlled fixture token above the revocation watermark.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, 1_777_777_777.0);
        ready(Ok(false))
    }
}

/// obtain an unforgeable authenticated user from the shared required-auth boundary.
fn authorized_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://fixture.invalid/api/leaderboards/preferences",
        },
        &mut AuthFixture,
    ))
    .expect("fixture authorization must succeed");
    match decision {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("fixture authorization did not admit a user")
        }
    }
}

/// return one exact preference projection for the existing route serializer.
fn preferences() -> AuthenticatedLeaderboardPreferences {
    AuthenticatedLeaderboardPreferences {
        automatic_checkins_enabled: true,
        display_name: "Ada Lovelace".into(),
        notifications_enabled: true,
        opted_out: false,
        supporter_badge_visible: false,
        use_full_name: true,
        verbose_notifications_enabled: false,
    }
}

struct Effects {
    enabled: bool,
    trace: Vec<String>,
}

impl Effects {
    /// construct one subject-sensitive in-memory account read fixture.
    const fn new(enabled: bool) -> Self {
        Self {
            enabled,
            trace: Vec::new(),
        }
    }
}

impl AuthenticatedLeaderboardEffects for Effects {
    type Error = ();

    /// preserve subject-scoped admission before every account read.
    fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.push("feature".into());
        ready(Ok(self.enabled))
    }

    /// reject account mutation from this read-only application fixture.
    fn delete_account<'effect>(
        &'effect mut self,
        _: &'effect str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// return only the established detail-free terminal participation bit.
    fn terminal_checkin_status<'effect>(
        &'effect mut self,
        subject: &'effect str,
        terminal_id: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        assert_eq!(terminal_id, "7");
        self.trace.push("terminal:7".into());
        ready(Ok(true))
    }

    /// return only the established detail-free vessel participation bit.
    fn vessel_checkin_status<'effect>(
        &'effect mut self,
        subject: &'effect str,
        vessel_id: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        assert_eq!(vessel_id, "12");
        self.trace.push("vessel:12".into());
        ready(Ok(false))
    }

    /// return the established subject-scoped preference projection.
    fn read_preferences<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferences, Self::Error>> + Send + 'effect
    {
        assert_eq!(subject, SUBJECT);
        self.trace.push("preferences".into());
        ready(Ok(preferences()))
    }

    /// reject preference mutation from this read-only application fixture.
    fn update_preferences<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: crate::api::authenticated_leaderboard_route::AuthenticatedLeaderboardPreferencesUpdate,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferencesOutcome, Self::Error>>
    + Send
    + 'effect {
        ready(Err(()))
    }

    /// reject vessel mutation from this read-only application fixture.
    fn checkin_vessel<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: AuthenticatedVesselCheckin,
    ) -> impl Future<Output = Result<AuthenticatedVesselCheckinOutcome, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// reject terminal mutation from this read-only application fixture.
    fn checkin_terminal<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: AuthenticatedTerminalLocation,
    ) -> impl Future<Output = Result<AuthenticatedTerminalCheckinOutcome, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// reject presence mutation from this read-only application fixture.
    fn record_terminal_presence<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: AuthenticatedTerminalLocation,
    ) -> impl Future<Output = Result<AuthenticatedTerminalPresenceOutcome, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }
}

struct Status {
    calls: usize,
}

impl AuthenticatedLeaderboardStatusPort for Status {
    /// return one stable final ordinary status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        self.calls += 1;
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// execute one selected account read and retain its existing outer response.
fn execute<'request>(
    method: &'request str,
    target: &'request str,
    effects: &mut Effects,
    status: &mut Status,
) -> OrdinaryLeaderboardAccountReadResponse<'request> {
    let user = authorized_user();
    let result = settle(execute_ordinary_leaderboard_account_read(
        admitted(method, target),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        effects,
        status,
    ))
    .unwrap();
    let OrdinaryLeaderboardAccountRead::Response(response) = result else {
        panic!("canonical leaderboard account read was not consumed")
    };
    response
}

/// terminal GET preserves identity, detail-free projection and admitted response fields.
#[test]
fn terminal_get_retains_identity_privacy_and_outer_headers() {
    let mut effects = Effects::new(true);
    let mut status = Status { calls: 0 };
    let response = execute(
        "GET",
        "/api/leaderboards/checkins/terminals/7/status",
        &mut effects,
        &mut status,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(effects.trace, ["feature", "terminal:7"]);
    assert_eq!(status.calls, 1);
    assert_eq!(response.allow_origin, None);
    assert_eq!(response.vary_append, None);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    assert!(response.rate.is_none());
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.robots, None);
    assert!(plan.buffered.etag.is_some());
    let body = std::str::from_utf8(response.representation().unwrap()).unwrap();
    assert!(body.contains("\"checkedIn\":true"));
    assert!(!body.contains(SUBJECT));
    assert!(!body.contains("terminalId"));
    assert!(!body.contains("location"));
}

/// vessel HEAD preserves the decoded entity while suppressing only transmission bytes.
#[test]
fn vessel_head_preserves_identity_and_suppresses_body() {
    let mut effects = Effects::new(true);
    let mut status = Status { calls: 0 };
    let response = execute(
        "HEAD",
        "/api/leaderboards/checkins/vessels/12/status",
        &mut effects,
        &mut status,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(effects.trace, ["feature", "vessel:12"]);
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.buffered.body, None);
    assert!(matches!(
        plan.buffered.content_length,
        ContentLengthPlan::Set(length) if length > 0
    ));
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    let body = std::str::from_utf8(response.representation().unwrap()).unwrap();
    assert!(body.contains("\"checkedIn\":false"));
    assert!(!body.contains(SUBJECT));
}

/// preference GET retains the exact private projection without exposing its storage identity.
#[test]
fn preference_get_retains_subject_scoped_projection() {
    let mut effects = Effects::new(true);
    let mut status = Status { calls: 0 };
    let response = execute(
        "GET",
        "/api/leaderboards/preferences",
        &mut effects,
        &mut status,
    );
    assert_eq!(effects.trace, ["feature", "preferences"]);
    let body = std::str::from_utf8(response.representation().unwrap()).unwrap();
    assert!(body.contains("\"displayName\":\"Ada Lovelace\""));
    assert!(body.contains("\"automaticCheckinsEnabled\":true"));
    assert!(body.contains("\"useFullName\":true"));
    assert!(!body.contains(SUBJECT));
}

/// disabled admission masks the resource before any subject-owned read occurs.
#[test]
fn disabled_feature_preserves_masking_and_stops_read() {
    let mut effects = Effects::new(false);
    let mut status = Status { calls: 0 };
    let response = execute(
        "GET",
        "/api/leaderboards/checkins/terminals/7/status",
        &mut effects,
        &mut status,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(effects.trace, ["feature"]);
    assert_eq!(status.calls, 1);
    assert_eq!(plan.buffered.status, 404);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    let body = std::str::from_utf8(response.representation().unwrap()).unwrap();
    assert!(body.contains("resource_not_found"));
    assert!(!body.contains("checkedIn"));
    assert!(!body.contains(SUBJECT));
}

/// public leaderboard reads remain with the public privacy-projection application owner.
#[test]
fn public_leaderboard_route_is_returned_unchanged() {
    let user = authorized_user();
    let mut effects = Effects::new(true);
    let mut status = Status { calls: 0 };
    let result = settle(execute_ordinary_leaderboard_account_read(
        admitted("GET", "/api/leaderboards/terminals/7"),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        &mut effects,
        &mut status,
    ))
    .unwrap();
    let OrdinaryLeaderboardAccountRead::Other(request) = result else {
        panic!("authenticated account reader consumed a public leaderboard route")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/leaderboards/terminals/7"
    );
    assert!(effects.trace.is_empty());
    assert_eq!(status.calls, 0);
}
