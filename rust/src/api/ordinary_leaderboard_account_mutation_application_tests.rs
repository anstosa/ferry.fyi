use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::api::leaderboard_ordinary_dispatch::LeaderboardOrdinaryDispatchBody;
use crate::{
    api::authenticated_leaderboard_route::{
        AuthenticatedLeaderboardPreferences, AuthenticatedLeaderboardPreferencesOutcome,
        AuthenticatedLeaderboardPreferencesUpdate, AuthenticatedTerminalCheckinOutcome,
        AuthenticatedTerminalCheckinReason, AuthenticatedTerminalLocation,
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
        buffered_response_writer::tests::{Event, Sink},
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryApplicationRequest, BoundOrdinaryRepresentation, OrdinaryBodyPreparation,
            OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure, OrdinaryParsedDispatch,
            prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const SUBJECT: &str = "auth0|leaderboard-account-mutation";
const TRUSTED_ORIGINS: &[&str] = &["https://ferry.fyi"];

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because fixture bodies are identity encoded.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected identity codec")
    }

    /// reject codec completion because identity bodies bypass a decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected identity codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// return one stable decoded root after bounded framing owns complete bytes.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        Ok(())
    }
}

/// complete ordinary framing and policy for one real registered request or preflight.
fn parsed<'request>(
    method: &'request str,
    target: &'request str,
    body: Option<&[u8]>,
    requested_method: Option<&'request str>,
) -> OrdinaryParsedDispatch<'request, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let meta = BodyMeta {
        has_body: body.is_some(),
        application_json: body.is_some(),
        charset: None,
        declared: body.map_or(DeclaredLength::Absent, |bytes| {
            DeclaredLength::Decimal(bytes.len() as u64)
        }),
        coding: ContentCoding::Identity,
    };
    let preparation =
        prepare_ordinary_request_body(ingress, meta, |_| -> Result<NoCodec, DecodeFailure> {
            panic!("unexpected codec construction")
        });
    let representation: BoundOrdinaryRepresentation<'request> = match (preparation, body) {
        (OrdinaryBodyPreparation::Complete(representation), None) => representation,
        (OrdinaryBodyPreparation::Read(mut reader), Some(bytes)) => {
            reader.frame(RequestBodyFrame::Data(bytes)).unwrap();
            reader
                .end()
                .unwrap_or_else(|_| panic!("ordinary mutation body framing failed"))
        }
        _ => panic!("ordinary mutation body was not admitted"),
    };
    let decoded = representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("ordinary mutation body decoding failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: requested_method.map(|_| "https://ferry.fyi"),
                requested_method,
                requested_headers: None,
                trusted_origins: TRUSTED_ORIGINS,
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.12").unwrap(),
                now_ms: 1_000,
                partition_digest: [2; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission must not sample status"),
        )
        .unwrap()
}

/// return only the admitted application request for existing mutation tests.
fn admitted<'request>(
    method: &'request str,
    target: &'request str,
    body: Option<&[u8]>,
) -> BoundOrdinaryApplicationRequest<'request, ()> {
    let OrdinaryParsedDispatch::Admitted(request) = parsed(method, target, body, None) else {
        panic!("ordinary mutation did not reach the application")
    };
    request
}

/// poll one deliberately ready mutation graph without an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // every inert mutation settles during its first poll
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

    /// return one validated fixture identity through the actual auth boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(1_777_777_778.0),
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
        assert_eq!(issued_at_seconds, 1_777_777_778.0);
        ready(Ok(false))
    }
}

/// obtain an unforgeable user from the shared required-auth boundary.
fn authorized_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "PUT",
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

/// return one exact stored preference projection.
fn preferences() -> AuthenticatedLeaderboardPreferences {
    AuthenticatedLeaderboardPreferences {
        automatic_checkins_enabled: true,
        display_name: "Grace Hopper".into(),
        notifications_enabled: false,
        opted_out: false,
        supporter_badge_visible: true,
        use_full_name: false,
        verbose_notifications_enabled: true,
    }
}

/// return one already-decoded preference update.
fn preference_input() -> LeaderboardOrdinaryDispatchInput<'static> {
    LeaderboardOrdinaryDispatchInput {
        body:
            crate::api::leaderboard_ordinary_dispatch::LeaderboardOrdinaryDispatchBody::Preferences(
                AuthenticatedLeaderboardPreferencesUpdate {
                    automatic_checkins_enabled: Some(true),
                    display_name: Some("Grace Hopper".into()),
                    notifications_enabled: Some(false),
                    ..AuthenticatedLeaderboardPreferencesUpdate::default()
                },
            ),
    }
}

/// return one already-validated vessel check-in.
fn vessel_input() -> LeaderboardOrdinaryDispatchInput<'static> {
    LeaderboardOrdinaryDispatchInput {
        body: crate::api::leaderboard_ordinary_dispatch::LeaderboardOrdinaryDispatchBody::VesselCheckin(
            AuthenticatedVesselCheckin {
                accuracy_meters: 4.0,
                latitude: 47.2,
                longitude: -122.2,
                observed_at: "2026-11-26T16:00:00.000Z".into(),
                sailing_id: "sailing-12".into(),
                vessel_id: "12".into(),
            },
        ),
    }
}

/// return one already-validated terminal location for check-in or presence.
fn terminal_input() -> LeaderboardOrdinaryDispatchInput<'static> {
    LeaderboardOrdinaryDispatchInput {
        body: crate::api::leaderboard_ordinary_dispatch::LeaderboardOrdinaryDispatchBody::TerminalLocation(
            AuthenticatedTerminalLocation {
                accuracy_meters: 3.0,
                latitude: 47.1,
                longitude: -122.1,
                observed_at: "2026-11-26T16:00:00.000Z".into(),
                terminal_id: "7".into(),
            },
        ),
    }
}

struct Effects {
    healthy_enrollment_required: bool,
    trace: Vec<String>,
}

impl Effects {
    /// construct one subject-sensitive in-memory mutation fixture.
    const fn new(healthy_enrollment_required: bool) -> Self {
        Self {
            healthy_enrollment_required,
            trace: Vec::new(),
        }
    }
}

impl AuthenticatedLeaderboardEffects for Effects {
    type Error = ();

    /// preserve subject-scoped admission before every mutation.
    fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.push("feature".into());
        ready(Ok(true))
    }

    /// reject account deletion from this selected mutation application.
    fn delete_account<'effect>(
        &'effect mut self,
        _: &'effect str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// reject status reads from this selected mutation application.
    fn terminal_checkin_status<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// reject status reads from this selected mutation application.
    fn vessel_checkin_status<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// reject preference reads from this selected mutation application.
    fn read_preferences<'effect>(
        &'effect mut self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferences, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// consume only submitted preference fields through the existing locked owner.
    fn update_preferences<'effect>(
        &'effect mut self,
        subject: &'effect str,
        update: AuthenticatedLeaderboardPreferencesUpdate,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferencesOutcome, Self::Error>>
    + Send
    + 'effect {
        assert_eq!(subject, SUBJECT);
        assert_eq!(update.automatic_checkins_enabled, Some(true));
        assert_eq!(update.display_name.as_deref(), Some("Grace Hopper"));
        assert_eq!(update.notifications_enabled, Some(false));
        assert_eq!(update.opted_out, None);
        self.trace.push("preferences".into());
        // preserve the locked enrollment-health business branch
        ready(Ok(if self.healthy_enrollment_required {
            AuthenticatedLeaderboardPreferencesOutcome::HealthyEnrollmentRequired
        } else {
            AuthenticatedLeaderboardPreferencesOutcome::Updated(preferences())
        }))
    }

    /// consume the validated vessel event without exposing its location in the response.
    fn checkin_vessel<'effect>(
        &'effect mut self,
        subject: &'effect str,
        checkin: AuthenticatedVesselCheckin,
    ) -> impl Future<Output = Result<AuthenticatedVesselCheckinOutcome, Self::Error>> + Send + 'effect
    {
        assert_eq!(subject, SUBJECT);
        assert_eq!(checkin.vessel_id, "12");
        assert_eq!(checkin.sailing_id, "sailing-12");
        assert_eq!(checkin.latitude, 47.2);
        self.trace.push("vessel".into());
        ready(Ok(AuthenticatedVesselCheckinOutcome::Credited {
            sailing_id: checkin.sailing_id,
        }))
    }

    /// consume the validated terminal event through the existing policy owner.
    fn checkin_terminal<'effect>(
        &'effect mut self,
        subject: &'effect str,
        location: AuthenticatedTerminalLocation,
    ) -> impl Future<Output = Result<AuthenticatedTerminalCheckinOutcome, Self::Error>> + Send + 'effect
    {
        assert_eq!(subject, SUBJECT);
        assert_eq!(location.terminal_id, "7");
        assert_eq!(location.longitude, -122.1);
        self.trace.push("terminal".into());
        ready(Ok(AuthenticatedTerminalCheckinOutcome::Denied {
            cooldown_ends_at: Some("2026-11-26T16:05:00.000Z".into()),
            reason: AuthenticatedTerminalCheckinReason::Cooldown,
        }))
    }

    /// consume the validated terminal exit through the existing presence owner.
    fn record_terminal_presence<'effect>(
        &'effect mut self,
        subject: &'effect str,
        location: AuthenticatedTerminalLocation,
    ) -> impl Future<Output = Result<AuthenticatedTerminalPresenceOutcome, Self::Error>> + Send + 'effect
    {
        assert_eq!(subject, SUBJECT);
        assert_eq!(location.terminal_id, "7");
        self.trace.push("presence".into());
        ready(Ok(AuthenticatedTerminalPresenceOutcome::Recorded))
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

/// execute one selected mutation and retain its existing response.
fn execute<'request>(
    method: &'request str,
    target: &'request str,
    input: LeaderboardOrdinaryDispatchInput<'static>,
    effects: &mut Effects,
    status: &mut Status,
) -> OrdinaryLeaderboardAccountMutationResponse<'request> {
    let user = authorized_user();
    let result = settle(execute_ordinary_leaderboard_account_mutation(
        admitted(method, target, Some(b"{}")),
        OrdinaryRuntimeEnvironment::Production,
        input,
        &user,
        effects,
        status,
    ))
    .unwrap();
    let OrdinaryLeaderboardAccountMutation::Response(response) = result else {
        panic!("canonical leaderboard account mutation was not consumed")
    };
    response
}

/// preference PUT preserves decoded fields, identity and the private response projection.
#[test]
fn preference_update_preserves_business_and_private_response() {
    let mut effects = Effects::new(false);
    let mut status = Status { calls: 0 };
    let response = execute(
        "PUT",
        "/api/leaderboards/preferences",
        preference_input(),
        &mut effects,
        &mut status,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(effects.trace, ["feature", "preferences"]);
    assert_eq!(status.calls, 1);
    assert_eq!(response.allow_origin, None);
    assert_eq!(response.vary_append, None);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.robots, None);
    let body = std::str::from_utf8(response.representation().unwrap()).unwrap();
    assert!(body.contains("\"displayName\":\"Grace Hopper\""));
    assert!(body.contains("\"verboseNotificationsEnabled\":true"));
    assert!(!body.contains(SUBJECT));
}

/// enrollment-health policy remains in the existing preference owner and error metadata.
#[test]
fn preference_update_retains_healthy_enrollment_policy() {
    let mut effects = Effects::new(true);
    let mut status = Status { calls: 0 };
    let response = execute(
        "PUT",
        "/api/leaderboards/preferences",
        preference_input(),
        &mut effects,
        &mut status,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(effects.trace, ["feature", "preferences"]);
    assert_eq!(plan.buffered.status, 400);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    let body = std::str::from_utf8(response.representation().unwrap()).unwrap();
    assert!(body.contains("Automatic check-ins require a healthy native enrollment"));
    assert!(!body.contains(SUBJECT));
}

/// vessel POST preserves credit semantics while omitting subject and location details.
#[test]
fn vessel_checkin_preserves_credit_and_privacy() {
    let mut effects = Effects::new(false);
    let mut status = Status { calls: 0 };
    let response = execute(
        "POST",
        "/api/leaderboards/checkins/vessels",
        vessel_input(),
        &mut effects,
        &mut status,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(effects.trace, ["feature", "vessel"]);
    assert_eq!(plan.buffered.status, 201);
    let body = std::str::from_utf8(response.representation().unwrap()).unwrap();
    assert!(body.contains("\"credited\":true"));
    assert!(body.contains("\"sailingId\":\"sailing-12\""));
    assert!(!body.contains(SUBJECT));
    assert!(!body.contains("latitude"));
    assert!(!body.contains("longitude"));
}

/// terminal POST retains cooldown business semantics from the existing route owner.
#[test]
fn terminal_checkin_preserves_cooldown_policy() {
    let mut effects = Effects::new(false);
    let mut status = Status { calls: 0 };
    let response = execute(
        "POST",
        "/api/leaderboards/checkins/terminals",
        terminal_input(),
        &mut effects,
        &mut status,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(effects.trace, ["feature", "terminal"]);
    assert_eq!(plan.buffered.status, 200);
    let body = std::str::from_utf8(response.representation().unwrap()).unwrap();
    assert!(body.contains("\"cooldownEndsAt\":\"2026-11-26T16:05:00.000Z\""));
    assert!(body.contains("\"credited\":false"));
    assert!(body.contains("\"reason\":\"COOLDOWN\""));
    assert!(!body.contains(SUBJECT));
}

/// terminal presence POST retains only the established recorded projection.
#[test]
fn terminal_presence_preserves_recorded_projection() {
    let mut effects = Effects::new(false);
    let mut status = Status { calls: 0 };
    let response = execute(
        "POST",
        "/api/leaderboards/presence/terminals",
        terminal_input(),
        &mut effects,
        &mut status,
    );
    assert_eq!(effects.trace, ["feature", "presence"]);
    let body = std::str::from_utf8(response.representation().unwrap()).unwrap();
    assert!(body.contains("\"recorded\":true"));
    assert!(!body.contains(SUBJECT));
    assert!(!body.contains("terminalId"));
}

/// account deletion remains with its distinct application owner and starts no effects.
#[test]
fn account_deletion_is_returned_unchanged() {
    let user = authorized_user();
    let mut effects = Effects::new(false);
    let mut status = Status { calls: 0 };
    let result = settle(execute_ordinary_leaderboard_account_mutation(
        admitted("DELETE", "/api/leaderboards/account", None),
        OrdinaryRuntimeEnvironment::Production,
        LeaderboardOrdinaryDispatchInput::without_body(),
        &user,
        &mut effects,
        &mut status,
    ))
    .unwrap();
    let OrdinaryLeaderboardAccountMutation::Other { request, input } = result else {
        panic!("selected mutation application consumed account deletion")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/leaderboards/account"
    );
    assert!(matches!(input.body, LeaderboardOrdinaryDispatchBody::None));
    assert!(effects.trace.is_empty());
    assert_eq!(status.calls, 0);
}

/// execute one exact admitted leaderboard mutation through the shared private writer.
fn execute_terminal(
    method: &'static str,
    target: &'static str,
    input: LeaderboardOrdinaryDispatchInput<'static>,
) -> (Effects, Status, Sink) {
    let user = authorized_user();
    let mut effects = Effects::new(false);
    let mut status = Status { calls: 0 };
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_leaderboard_account_mutation_terminal(
        parsed(method, target, Some(b"{}"), None),
        OrdinaryRuntimeEnvironment::Production,
        input,
        OrdinaryLeaderboardAccountMutationTerminalPorts {
            user: &user,
            effects: &mut effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    (effects, status, sink)
}

/// preference, check-in and presence variants all terminate through their existing owners.
#[test]
fn mutation_terminal_writes_every_selected_business_family() {
    let (preferences, preference_status, preference_sink) =
        execute_terminal("PUT", "/api/leaderboards/preferences", preference_input());
    assert_eq!(preferences.trace, ["feature", "preferences"]);
    assert_eq!(preference_status.calls, 1);
    assert_eq!(preference_sink.events.first(), Some(&Event::Status(200)));

    let (vessel, vessel_status, vessel_sink) =
        execute_terminal("POST", "/api/leaderboards/checkins/vessels", vessel_input());
    assert_eq!(vessel.trace, ["feature", "vessel"]);
    assert_eq!(vessel_status.calls, 1);
    assert_eq!(vessel_sink.events.first(), Some(&Event::Status(201)));

    let (terminal, terminal_status, terminal_sink) = execute_terminal(
        "POST",
        "/api/leaderboards/checkins/terminals",
        terminal_input(),
    );
    assert_eq!(terminal.trace, ["feature", "terminal"]);
    assert_eq!(terminal_status.calls, 1);
    assert_eq!(terminal_sink.events.first(), Some(&Event::Status(200)));

    let (presence, presence_status, presence_sink) = execute_terminal(
        "POST",
        "/api/leaderboards/presence/terminals",
        terminal_input(),
    );
    assert_eq!(presence.trace, ["feature", "presence"]);
    assert_eq!(presence_status.calls, 1);
    assert_eq!(presence_sink.events.first(), Some(&Event::Status(200)));
    assert!(matches!(
        presence_sink.events.last(),
        Some(Event::End(Some(_)))
    ));
}

/// account deletion and held preflight retain ownership without effects or output.
#[test]
fn mutation_terminal_preserves_unrelated_and_preflight_dispatches() {
    let user = authorized_user();
    let mut effects = Effects::new(false);
    let mut status = Status { calls: 0 };
    let mut sink = Sink::default();
    let unrelated = settle(execute_ordinary_leaderboard_account_mutation_terminal(
        parsed("DELETE", "/api/leaderboards/account", None, None),
        OrdinaryRuntimeEnvironment::Production,
        LeaderboardOrdinaryDispatchInput::without_body(),
        OrdinaryLeaderboardAccountMutationTerminalPorts {
            user: &user,
            effects: &mut effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap()
    .expect("account deletion lost its distinct owner");
    let OrdinaryParsedDispatch::Admitted(request) = unrelated.dispatch else {
        panic!("account deletion changed dispatch ownership")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/leaderboards/account"
    );
    assert!(matches!(
        unrelated.input.body,
        LeaderboardOrdinaryDispatchBody::None
    ));
    assert!(effects.trace.is_empty());
    assert_eq!(status.calls, 0);
    assert!(sink.events.is_empty());

    let preflight = settle(execute_ordinary_leaderboard_account_mutation_terminal(
        parsed(
            "OPTIONS",
            "/api/leaderboards/preferences",
            None,
            Some("PUT"),
        ),
        OrdinaryRuntimeEnvironment::Production,
        preference_input(),
        OrdinaryLeaderboardAccountMutationTerminalPorts {
            user: &user,
            effects: &mut effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(
        preflight,
        Some(OrdinaryLeaderboardAccountMutationTerminalHandoff {
            dispatch: OrdinaryParsedDispatch::PreflightHeld { .. },
            input: LeaderboardOrdinaryDispatchInput {
                body: LeaderboardOrdinaryDispatchBody::Preferences(_),
            },
        })
    ));
    assert!(effects.trace.is_empty());
    assert_eq!(status.calls, 0);
    assert!(sink.events.is_empty());
}

/// preserve an exact preference request when its decoder supplied another typed body profile.
#[test]
fn mutation_terminal_preserves_exact_route_body_mismatch() {
    let user = authorized_user();
    let mut effects = Effects::new(false);
    let mut status = Status { calls: 0 };
    let mut sink = Sink::default();
    let handoff = settle(execute_ordinary_leaderboard_account_mutation_terminal(
        parsed("PUT", "/api/leaderboards/preferences", Some(b"{}"), None),
        OrdinaryRuntimeEnvironment::Production,
        terminal_input(),
        OrdinaryLeaderboardAccountMutationTerminalPorts {
            user: &user,
            effects: &mut effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap()
    .expect("body mismatch lost its exact decoder input");
    let OrdinaryParsedDispatch::Admitted(request) = handoff.dispatch else {
        panic!("body mismatch changed parser ownership")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/leaderboards/preferences"
    );
    let LeaderboardOrdinaryDispatchBody::TerminalLocation(location) = handoff.input.body else {
        panic!("body mismatch changed the decoded input profile")
    };
    assert_eq!(location.terminal_id, "7");
    assert!(effects.trace.is_empty());
    assert_eq!(status.calls, 0);
    assert!(sink.events.is_empty());
}
