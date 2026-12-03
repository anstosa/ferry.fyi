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

const SUBJECT: &str = "auth0|account-terminal";
const TRUSTED_ORIGINS: &[&str] = &["https://ferry.fyi"];

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because every private read fixture is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected account read terminal codec")
    }

    /// reject codec completion because every private read fixture is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected account read terminal codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject parsing because every private read fixture is bodyless.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected account read terminal parsing")
    }
}

#[derive(Default)]
struct Sink {
    bodies: Vec<Option<Vec<u8>>>,
    set: Vec<BufferedHeaderName>,
    statuses: Vec<u16>,
}

impl BufferedResponseSink for Sink {
    type Error = ();

    /// retain the selected status without transmitting it.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        self.statuses.push(status);
        Ok(())
    }

    /// retain typed set-header ownership without formatting a header.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.set.push(name);
        Ok(())
    }

    /// accept typed append-header ownership without a physical header.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept existing Vary tokens without a physical header.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept typed header removal without a physical response.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// copy test-only private representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// admit one bodyless private read or preflight through actual ordinary policy.
fn dispatch(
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
        panic!("private read terminal body was not complete")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("private read parser fallthrough failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: requested_method.map(|_| "https://ferry.fyi"),
                requested_method,
                requested_headers: None,
                trusted_origins: TRUSTED_ORIGINS,
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.90").unwrap(),
                now_ms: 1_000,
                partition_digest: [9, 0, 9, 0, 9, 0],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// poll only controlled fixture futures with bounded progress.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit only bounded internal promise-observation yields
    for _ in 0..32 {
        // return the first controlled terminal value
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("private account terminal fixture remained pending")
}

struct RequiredAuth;

impl AuthEffects for RequiredAuth {
    type Error = ();

    /// return one validated subject through the existing required-auth test boundary.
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

    /// keep the inert identity above the application revocation watermark.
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

/// obtain an opaque identity only through the existing required-auth owner.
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
            request_url: "https://ferry.fyi/api/user",
        },
        &mut RequiredAuth,
    ))
    .unwrap();
    match decision {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("required fixture did not produce an opaque user")
        }
    }
}

struct UserEffects {
    trace: Arc<Mutex<Vec<String>>>,
}

impl UserReadEffects for UserEffects {
    type Error = ();

    /// return one normalized settings projection scoped to the opaque subject.
    fn read_settings<'effect>(
        &'effect self,
        request: UserSettingsReadRequest<'effect>,
    ) -> impl Future<Output = Result<UserSettingsProjection, Self::Error>> + Send + 'effect {
        assert_eq!(request.subject, SUBJECT);
        self.trace.lock().unwrap().push("settings".into());
        ready(Ok(UserSettingsProjection {
            app_metadata_changed: false,
            favorite_route_ids: vec!["sea-bi".into(), "ana-sj".into()],
            normalized_app_metadata: UserReadNormalizedMetadata::from_parts(
                AppMetadata::default(),
                UserReadJson::Object(Vec::new()),
            ),
            subject: SUBJECT.to_owned(),
        }))
    }

    /// preserve deterministic collation for inert fixture route IDs.
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }

    /// reject persistence because fixture metadata is already normalized.
    fn update_app_metadata<'effect>(
        &'effect self,
        _: &'effect str,
        _: &'effect UserReadNormalizedMetadata,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// return the compact supporter projection after settings resolution.
    fn supporter_summary<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<SupporterSummary, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.lock().unwrap().push("supporter".into());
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

struct LeaderboardEffects {
    trace: Arc<Mutex<Vec<String>>>,
}

impl AuthenticatedLeaderboardEffects for LeaderboardEffects {
    type Error = ();

    /// preserve subject-scoped feature admission before each read.
    fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.lock().unwrap().push("feature".into());
        ready(Ok(true))
    }

    /// reject account mutation from this read-only fixture.
    fn delete_account<'effect>(
        &'effect mut self,
        _: &'effect str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// return only the detail-free terminal participation bit.
    fn terminal_checkin_status<'effect>(
        &'effect mut self,
        subject: &'effect str,
        terminal_id: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        assert_eq!(terminal_id, "7");
        self.trace.lock().unwrap().push("terminal:7".into());
        ready(Ok(true))
    }

    /// keep the unused vessel read inert.
    fn vessel_checkin_status<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// return one established subject-scoped preference projection.
    fn read_preferences<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferences, Self::Error>> + Send + 'effect
    {
        assert_eq!(subject, SUBJECT);
        self.trace.lock().unwrap().push("preferences".into());
        ready(Ok(AuthenticatedLeaderboardPreferences {
            automatic_checkins_enabled: true,
            display_name: "Ada Lovelace".into(),
            notifications_enabled: true,
            opted_out: false,
            supporter_badge_visible: false,
            use_full_name: true,
            verbose_notifications_enabled: false,
        }))
    }

    /// reject preference mutation from this read-only fixture.
    fn update_preferences<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: AuthenticatedLeaderboardPreferencesUpdate,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferencesOutcome, Self::Error>>
    + Send
    + 'effect {
        ready(Err(()))
    }

    /// reject vessel mutation from this read-only fixture.
    fn checkin_vessel<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: AuthenticatedVesselCheckin,
    ) -> impl Future<Output = Result<AuthenticatedVesselCheckinOutcome, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// reject terminal mutation from this read-only fixture.
    fn checkin_terminal<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: AuthenticatedTerminalLocation,
    ) -> impl Future<Output = Result<AuthenticatedTerminalCheckinOutcome, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// reject presence mutation from this read-only fixture.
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
    trace: Arc<Mutex<Vec<String>>>,
}

impl UserRouteStatusPort for Status {
    /// append one final current-user status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        self.calls += 1;
        self.trace.lock().unwrap().push("status".into());
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

impl AuthenticatedLeaderboardStatusPort for Status {
    /// append one final leaderboard status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        self.calls += 1;
        self.trace.lock().unwrap().push("status".into());
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// current-user read preserves its exact private business owner and shared output.
#[test]
fn current_user_read_executes_and_writes() {
    let user = authorized_user();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = UserEffects {
        trace: Arc::clone(&trace),
    };
    let mut status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_current_user_read_terminal(
        dispatch("GET", "/api/user", None),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        &effects,
        &mut status,
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(*trace.lock().unwrap(), ["settings", "supporter", "status"]);
    assert_eq!(status.calls, 1);
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies.len(), 1);
    assert!(sink.bodies[0].is_some());
    assert!(sink.set.contains(&BufferedHeaderName::ContentType));
}

/// authenticated terminal check-in status retains its detail-free read projection.
#[test]
fn leaderboard_checkin_status_executes_and_writes() {
    let user = authorized_user();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut effects = LeaderboardEffects {
        trace: Arc::clone(&trace),
    };
    let mut status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_leaderboard_account_read_terminal(
        dispatch("GET", "/api/leaderboards/checkins/terminals/7/status", None),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        &mut effects,
        &mut status,
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(*trace.lock().unwrap(), ["feature", "terminal:7", "status"]);
    assert_eq!(status.calls, 1);
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies.len(), 1);
    let body = sink.bodies[0].as_deref().expect("check-in status body");
    assert!(
        body.windows(16)
            .any(|window| window == b"\"checkedIn\":true")
    );
    assert!(
        !body
            .windows(SUBJECT.len())
            .any(|window| window == SUBJECT.as_bytes())
    );
}

/// authenticated leaderboard preferences retain their private subject-scoped projection.
#[test]
fn leaderboard_preferences_executes_and_writes() {
    let user = authorized_user();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut effects = LeaderboardEffects {
        trace: Arc::clone(&trace),
    };
    let mut status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_leaderboard_account_read_terminal(
        dispatch("GET", "/api/leaderboards/preferences", None),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        &mut effects,
        &mut status,
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(*trace.lock().unwrap(), ["feature", "preferences", "status"]);
    assert_eq!(sink.statuses, [200]);
    let body = sink.bodies[0].as_deref().expect("preference body");
    assert!(body.windows(12).any(|window| window == b"Ada Lovelace"));
    assert!(
        !body
            .windows(SUBJECT.len())
            .any(|window| window == SUBJECT.as_bytes())
    );
}

/// unrelated and held preflight dispatches retain ownership without effects or output.
#[test]
fn unrelated_and_preflight_dispatches_remain_owned() {
    let user = authorized_user();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = UserEffects {
        trace: Arc::clone(&trace),
    };
    let mut status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let mut sink = Sink::default();
    let unrelated = settle(execute_ordinary_current_user_read_terminal(
        dispatch("GET", "/api/features", None),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        &effects,
        &mut status,
        Freshness::default(),
        &mut sink,
    ))
    .unwrap()
    .expect("unrelated account dispatch lost its owner");
    let OrdinaryParsedDispatch::Admitted(request) = unrelated else {
        panic!("unrelated account dispatch changed ownership")
    };
    assert_eq!(request.ingress().request().target, "/api/features");
    assert!(trace.lock().unwrap().is_empty());
    assert_eq!(status.calls, 0);
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());

    let mut leaderboard_effects = LeaderboardEffects {
        trace: Arc::clone(&trace),
    };
    let preflight = settle(execute_ordinary_leaderboard_account_read_terminal(
        dispatch("OPTIONS", "/api/leaderboards/preferences", Some("GET")),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        &mut leaderboard_effects,
        &mut status,
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(
        preflight,
        Some(OrdinaryParsedDispatch::PreflightHeld { .. })
    ));
    assert!(trace.lock().unwrap().is_empty());
    assert_eq!(status.calls, 0);
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}
