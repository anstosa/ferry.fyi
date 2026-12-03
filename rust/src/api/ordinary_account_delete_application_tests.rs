use std::{
    cell::RefCell,
    future::{Future, ready},
    pin::{Pin, pin},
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
        user_delete::{
            ACCOUNT_DELETION_CONFIRMATION, UserDeleteAcknowledgement, UserDeleteConfirmation,
            UserDeleteEffectOutcome,
        },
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

const SUBJECT: &str = "auth0|ordinary-account-delete";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject decoding because typed delete input is supplied separately.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("account delete unexpectedly decoded a body")
    }

    /// reject completion because admitted fixtures never construct a decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("account delete unexpectedly completed a decoder")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject parsing because typed delete input is supplied separately.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("account delete unexpectedly parsed JSON")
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("delete requested a decoder") },
    ) else {
        panic!("account delete did not complete body admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("account delete did not preserve parser fallthrough"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.81").unwrap(),
                now_ms: 1_000,
                partition_digest: [8; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("account delete admission sampled overload status"),
        )
        .unwrap()
    else {
        panic!("account delete was not admitted")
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
        // return the first controlled terminal value
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("account delete fixture remained pending")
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
            issued_at_seconds: Some(1_777_777_779.0),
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
        assert_eq!(issued_at_seconds, 1_777_777_779.0);
        ready(Ok(false))
    }
}

/// obtain an unforgeable user from the shared required-auth boundary.
fn authorized_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer account-delete"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "DELETE",
            request_url: "https://ferry.fyi/api/user",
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

struct UserDeleteFixture {
    outcome: UserDeleteEffectOutcome,
    trace: RefCell<Vec<String>>,
}

impl UserDeleteFixture {
    /// construct one inert destructive-effect fixture.
    const fn new(outcome: UserDeleteEffectOutcome) -> Self {
        Self {
            outcome,
            trace: RefCell::new(Vec::new()),
        }
    }
}

impl UserDeleteEffects for UserDeleteFixture {
    /// retain the verified subject and acknowledgement without deleting anything.
    fn delete_account<'effect>(
        &'effect self,
        subject: &'effect str,
        continuing_billing_acknowledged: bool,
    ) -> impl Future<Output = UserDeleteEffectOutcome> + Send + 'effect {
        self.trace
            .borrow_mut()
            .push(format!("{subject}:{continuing_billing_acknowledged}"));
        HeldOnce::new(self.outcome)
    }
}

struct LeaderboardDeleteFixture {
    enabled: bool,
    trace: Vec<String>,
}

impl LeaderboardDeleteFixture {
    /// construct one inert leaderboard deletion fixture.
    const fn new(enabled: bool) -> Self {
        Self {
            enabled,
            trace: Vec::new(),
        }
    }
}

impl AuthenticatedLeaderboardEffects for LeaderboardDeleteFixture {
    type Error = ();

    /// preserve subject-scoped feature admission before the account effect.
    fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.push("feature".into());
        HeldOnce::new(Ok(self.enabled))
    }

    /// retain the admitted subject and return a controlled failure without deletion.
    fn delete_account<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.push("delete-held".into());
        HeldOnce::new(Err(()))
    }

    /// reject terminal status reads from this deletion fixture.
    fn terminal_checkin_status<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// reject vessel status reads from this deletion fixture.
    fn vessel_checkin_status<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// reject preference reads from this deletion fixture.
    fn read_preferences<'effect>(
        &'effect mut self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferences, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// reject preference writes from this deletion fixture.
    fn update_preferences<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: AuthenticatedLeaderboardPreferencesUpdate,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferencesOutcome, Self::Error>>
    + Send
    + 'effect {
        ready(Err(()))
    }

    /// reject vessel check-ins from this deletion fixture.
    fn checkin_vessel<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: AuthenticatedVesselCheckin,
    ) -> impl Future<Output = Result<AuthenticatedVesselCheckinOutcome, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// reject terminal check-ins from this deletion fixture.
    fn checkin_terminal<'effect>(
        &'effect mut self,
        _: &'effect str,
        _: AuthenticatedTerminalLocation,
    ) -> impl Future<Output = Result<AuthenticatedTerminalCheckinOutcome, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// reject terminal presence writes from this deletion fixture.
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

impl UserRouteStatusPort for Status {
    /// return one stable status after user deletion validation or effect settlement.
    fn wsf_status(&mut self) -> WsfStatus {
        self.calls += 1;
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

impl AuthenticatedLeaderboardStatusPort for Status {
    /// return one stable status after leaderboard admission or effect settlement.
    fn wsf_status(&mut self) -> WsfStatus {
        self.calls += 1;
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// invalid confirmation stops before the destructive effect owner.
#[test]
fn user_delete_rejects_invalid_confirmation_before_effect() {
    let user = authorized_user();
    let effects = UserDeleteFixture::new(UserDeleteEffectOutcome::Failed);
    let mut status = Status { calls: 0 };
    let result = settle(execute_ordinary_user_account_delete(
        admitted("DELETE", "/api/user"),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        UserDeleteInput {
            confirmation: UserDeleteConfirmation::String("delete"),
            continuing_billing_acknowledged: UserDeleteAcknowledgement::Boolean(true),
        },
        &effects,
        &mut status,
    ))
    .unwrap();
    let OrdinaryAccountDelete::Response(response) = result else {
        panic!("canonical user deletion was not consumed")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(response.kind, OrdinaryAccountDeleteKind::UserAccount);
    assert_eq!(plan.buffered.status, 400);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert!(effects.trace.borrow().is_empty());
    assert_eq!(status.calls, 1);
    assert!(
        std::str::from_utf8(response.representation().unwrap())
            .unwrap()
            .contains("confirmation_required")
    );
}

/// exact confirmation and acknowledgement reach only the held inert user effect.
#[test]
fn user_delete_preserves_confirmation_and_acknowledgement() {
    let user = authorized_user();
    let effects =
        UserDeleteFixture::new(UserDeleteEffectOutcome::ContinuingBillingAcknowledgementRequired);
    let mut status = Status { calls: 0 };
    let result = settle(execute_ordinary_user_account_delete(
        admitted("DELETE", "/api/user"),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        UserDeleteInput {
            confirmation: UserDeleteConfirmation::String(ACCOUNT_DELETION_CONFIRMATION),
            continuing_billing_acknowledged: UserDeleteAcknowledgement::Boolean(true),
        },
        &effects,
        &mut status,
    ))
    .unwrap();
    let OrdinaryAccountDelete::Response(response) = result else {
        panic!("canonical user deletion was not consumed")
    };
    assert_eq!(response.plan(Freshness::default()).buffered.status, 409);
    assert_eq!(
        effects.trace.borrow().as_slice(),
        [format!("{SUBJECT}:true")]
    );
    assert_eq!(status.calls, 1);
}

/// user mutation routes remain with their distinct application owners.
#[test]
fn user_delete_returns_unrelated_account_route_unchanged() {
    let user = authorized_user();
    let effects = UserDeleteFixture::new(UserDeleteEffectOutcome::Failed);
    let mut status = Status { calls: 0 };
    let result = settle(execute_ordinary_user_account_delete(
        admitted("POST", "/api/user"),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        UserDeleteInput {
            confirmation: UserDeleteConfirmation::Missing,
            continuing_billing_acknowledged: UserDeleteAcknowledgement::Missing,
        },
        &effects,
        &mut status,
    ))
    .unwrap();
    let OrdinaryAccountDelete::Other(request) = result else {
        panic!("user delete application consumed a settings update")
    };
    assert_eq!(request.ingress().request().target, "/api/user");
    assert!(effects.trace.borrow().is_empty());
    assert_eq!(status.calls, 0);
}

/// feature-disabled leaderboard deletion stops before the held account effect.
#[test]
fn leaderboard_delete_preserves_feature_admission() {
    let user = authorized_user();
    let mut effects = LeaderboardDeleteFixture::new(false);
    let mut status = Status { calls: 0 };
    let result = settle(execute_ordinary_leaderboard_account_delete(
        admitted("DELETE", "/api/leaderboards/account"),
        OrdinaryRuntimeEnvironment::Production,
        LeaderboardOrdinaryDispatchInput::without_body(),
        &user,
        &mut effects,
        &mut status,
    ))
    .unwrap();
    let OrdinaryAccountDelete::Response(response) = result else {
        panic!("canonical leaderboard deletion was not consumed")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(response.kind, OrdinaryAccountDeleteKind::LeaderboardAccount);
    assert_eq!(effects.trace, ["feature"]);
    assert_eq!(status.calls, 1);
    assert_eq!(plan.buffered.status, 404);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
}

/// admitted leaderboard deletion reaches only the held failing effect owner.
#[test]
fn leaderboard_delete_preserves_subject_and_failure_response() {
    let user = authorized_user();
    let mut effects = LeaderboardDeleteFixture::new(true);
    let mut status = Status { calls: 0 };
    let result = settle(execute_ordinary_leaderboard_account_delete(
        admitted("DELETE", "/api/leaderboards/account"),
        OrdinaryRuntimeEnvironment::Production,
        LeaderboardOrdinaryDispatchInput::without_body(),
        &user,
        &mut effects,
        &mut status,
    ))
    .unwrap();
    let OrdinaryAccountDelete::Response(response) = result else {
        panic!("canonical leaderboard deletion was not consumed")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(effects.trace, ["feature", "delete-held"]);
    assert_eq!(status.calls, 1);
    assert_eq!(plan.buffered.status, 500);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    assert!(response.representation().is_some());
}

/// leaderboard reads remain with their distinct application owners.
#[test]
fn leaderboard_delete_returns_unrelated_route_unchanged() {
    let user = authorized_user();
    let mut effects = LeaderboardDeleteFixture::new(true);
    let mut status = Status { calls: 0 };
    let result = settle(execute_ordinary_leaderboard_account_delete(
        admitted("GET", "/api/leaderboards/preferences"),
        OrdinaryRuntimeEnvironment::Production,
        LeaderboardOrdinaryDispatchInput::without_body(),
        &user,
        &mut effects,
        &mut status,
    ))
    .unwrap();
    let OrdinaryAccountDelete::Other(request) = result else {
        panic!("leaderboard delete application consumed a preference read")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/leaderboards/preferences"
    );
    assert!(effects.trace.is_empty());
    assert_eq!(status.calls, 0);
}

/// write the existing confirmation refusal without entering the held deletion owner.
#[test]
fn admitted_user_delete_terminal_writes_refusal_without_effect() {
    use crate::http::buffered_response_writer::tests::{Event, Sink};
    let user = authorized_user();
    let effects = UserDeleteFixture::new(UserDeleteEffectOutcome::Failed);
    let mut status = Status { calls: 0 };
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_user_account_delete_terminal(
        OrdinaryParsedDispatch::Admitted(admitted("DELETE", "/api/user")),
        OrdinaryRuntimeEnvironment::Production,
        UserDeleteInput {
            confirmation: UserDeleteConfirmation::String("delete"),
            continuing_billing_acknowledged: UserDeleteAcknowledgement::Boolean(true),
        },
        OrdinaryUserDeleteTerminalPorts {
            user: &user,
            effects: &effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    assert!(effects.trace.borrow().is_empty());
    assert_eq!(sink.events.first(), Some(&Event::Status(400)));
    assert!(
        matches!(sink.events.last(), Some(Event::End(Some(body))) if std::str::from_utf8(body).unwrap().contains("confirmation_required"))
    );
}

/// retain feature admission before the existing leaderboard deletion effect.
#[test]
fn admitted_leaderboard_delete_terminal_writes_feature_refusal() {
    use crate::http::buffered_response_writer::tests::{Event, Sink};
    let user = authorized_user();
    let mut effects = LeaderboardDeleteFixture::new(false);
    let mut status = Status { calls: 0 };
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_leaderboard_account_delete_terminal(
        OrdinaryParsedDispatch::Admitted(admitted("DELETE", "/api/leaderboards/account")),
        OrdinaryRuntimeEnvironment::Production,
        LeaderboardOrdinaryDispatchInput::without_body(),
        OrdinaryLeaderboardDeleteTerminalPorts {
            user: &user,
            effects: &mut effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(effects.trace, ["feature"]);
    assert_eq!(sink.events.first(), Some(&Event::Status(404)));
    assert!(matches!(sink.events.last(), Some(Event::End(Some(_)))));
}
