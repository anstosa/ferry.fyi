use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use crate::{
    api::{
        admin_feature_policy::{
            AdminFeaturePolicyEffects, AdminFeaturePolicyState, AdminFeaturePolicyUpdate,
        },
        admin_terminal_locations::{
            AdminTerminalLocationEffects, AdminTerminalLocationSaveFailure,
        },
        public_features::FeatureFlagName,
    },
    contract::{
        AdminTerminalLocation, AdminTerminalLocationsResponse, TerminalLocationPoints,
        TerminalPoint, WsfStatus,
    },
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
            BufferedHeaderName, BufferedHeaderValue,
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
        panic!("unexpected mutation codec")
    }

    /// Reject codec completion because fixture bodies use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected mutation codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// Observe the framed bytes while leaving typed value construction to the decoder fixture.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(())
    }
}

/// Complete actual ordinary ingress, body framing, parsing, and policy for one request.
fn parsed(
    method: &'static str,
    target: &'static str,
    origin_header: Option<&'static str>,
) -> OrdinaryParsedDispatch<'static, ()> {
    let limits = OrdinaryApiRateLimits::default();
    parsed_with_limits(method, target, origin_header, &limits)
}

/// Complete one request against a retained process-wide limiter fixture.
fn parsed_with_limits(
    method: &'static str,
    target: &'static str,
    origin_header: Option<&'static str>,
    limits: &OrdinaryApiRateLimits,
) -> OrdinaryParsedDispatch<'static, ()> {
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
        panic!("owner-admin mutation body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("owner-admin mutation framing failed"));
    let decoded = representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("owner-admin mutation parsing failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &["https://ferry.fyi"],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.62").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 2, 6, 2, 6, 2],
            },
            limits,
            || STATUS,
        )
        .unwrap()
}

/// Produce the actual second-hit ad-measurement quota terminal.
fn rate_limited_parsed() -> OrdinaryParsedDispatch<'static, ()> {
    let limits = OrdinaryApiRateLimits::new(OrdinaryApiLimitOverrides {
        ad_measurement: Some("1"),
        ..Default::default()
    });
    let first = parsed_with_limits("POST", "/api/ads/exposures", None, &limits);
    assert!(matches!(first, OrdinaryParsedDispatch::Admitted(_)));
    let terminal = parsed_with_limits("POST", "/api/ads/exposures", None, &limits);
    assert!(matches!(&terminal, OrdinaryParsedDispatch::Terminal { .. }));
    terminal
}

/// Require the actual ordinary policy to admit one body-bearing request.
fn admitted_with_method(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let OrdinaryParsedDispatch::Admitted(request) = parsed(method, target, None) else {
        panic!("owner-admin mutation did not reach the application")
    };
    request
}

/// Require the actual ordinary policy to admit one mutation PUT.
fn admitted(target: &'static str) -> BoundOrdinaryApplicationRequest<'static, ()> {
    admitted_with_method("PUT", target)
}

/// Complete bodyless parsing while retaining its pre-admission decoded request.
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
        panic!("bodyless owner-admin mutation did not complete admission")
    };
    body.decode(&mut Parser)
        .unwrap_or_else(|_| panic!("bodyless owner-admin mutation parsing failed"))
}

/// Complete bodyless ordinary parsing and retain its exact held policy outcome.
fn bodyless_parsed(
    method: &'static str,
    target: &'static str,
) -> OrdinaryParsedDispatch<'static, ()> {
    bodyless_decoded(method, target)
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.62").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 2, 6, 2, 6, 2],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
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
        Poll::Pending => panic!("owner-admin mutation fixture remained pending"),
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
            method: "PUT",
            request_url: "https://ferry.fyi/api/admin/features/leaderboards",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("owner fixture did not produce a verified user")
    };
    user
}

struct Effects {
    owner: bool,
    feature_update: Mutex<Option<(FeatureFlagName, AdminFeaturePolicyUpdate)>>,
    saved: Mutex<Option<(String, TerminalLocationPoints)>>,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// Build one isolated owner or nonowner mutation fixture.
    fn new(owner: bool) -> Self {
        Self {
            owner,
            feature_update: Mutex::new(None),
            saved: Mutex::new(None),
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// Freeze the owner-cache clock for deterministic mutations.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return the selected token-bound identity before every business effect.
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

impl AdminFeaturePolicyEffects for Effects {
    type FeatureError = ();

    /// Keep feature reads unreachable from this mutation-only composition.
    fn read_feature(
        &self,
        _: FeatureFlagName,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        ready(Err(()))
    }

    /// Retain one typed update and return the corresponding in-memory state.
    fn update_feature(
        &self,
        feature: FeatureFlagName,
        update: AdminFeaturePolicyUpdate,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        self.trace
            .lock()
            .unwrap()
            .push(format!("feature:{}", feature.as_str()));
        *self.feature_update.lock().unwrap() = Some((feature, update.clone()));
        // project only the typed update selected by the existing feature owner
        let (enabled, kill_switch, subjects) = match update {
            AdminFeaturePolicyUpdate::EnabledOnly { enabled } => (enabled, false, Vec::new()),
            AdminFeaturePolicyUpdate::EnabledSubjects { enabled, subjects } => {
                (enabled, false, subjects)
            }
            AdminFeaturePolicyUpdate::KillSwitch { enabled } => (false, enabled, Vec::new()),
        };
        ready(Ok(AdminFeaturePolicyState {
            enabled,
            kill_switch,
            name: feature,
            subjects,
        }))
    }
}

impl AdminTerminalLocationEffects for Effects {
    type ListError = ();

    /// Keep terminal reads unreachable from this mutation-only composition.
    fn list_locations(
        &self,
    ) -> impl Future<Output = Result<AdminTerminalLocationsResponse, Self::ListError>> + Send {
        ready(Err(()))
    }

    /// Retain one complete typed replacement without a database.
    fn save_locations<'effect>(
        &'effect self,
        terminal_id: &'effect str,
        points: TerminalLocationPoints,
    ) -> impl Future<Output = Result<AdminTerminalLocation, AdminTerminalLocationSaveFailure>>
    + Send
    + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("terminal:{terminal_id}"));
        *self.saved.lock().unwrap() = Some((terminal_id.into(), points.clone()));
        ready(Ok(AdminTerminalLocation {
            abbreviation: "SEA".into(),
            booth: points.booth,
            default_dock: None,
            dock: points.dock,
            name: "Seattle".into(),
            terminal_id: terminal_id.into(),
            updated_at: Some("2026-11-23T00:00:00.000Z".into()),
        }))
    }
}

/// Build one current feature settings body after common JSON decoding.
fn feature_settings_body() -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![
        ("enabled".into(), AdminConfirmationJsonValue::Bool(true)),
        (
            "subjects".into(),
            AdminConfirmationJsonValue::Array(vec![AdminConfirmationJsonValue::String(
                "auth0|pilot".into(),
            )]),
        ),
    ])
}

/// Build one exact feature kill-switch confirmation body.
fn feature_kill_switch_body(feature: FeatureFlagName) -> AdminTypedConfirmationBody {
    let target = format!("feature:{}:kill-switch", feature.as_str());
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String("set-feature-kill-switch".into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(format!("CONFIRM set-feature-kill-switch {target}")),
        ),
        ("enabled".into(), AdminConfirmationJsonValue::Bool(true)),
        ("target".into(), AdminConfirmationJsonValue::String(target)),
    ])
}

/// Build one exact terminal-location confirmation body.
fn terminal_body(terminal_id: &str) -> AdminTypedConfirmationBody {
    let target = format!("terminal:{terminal_id}");
    AdminTypedConfirmationBody::Object(vec![
        (
            "booth".into(),
            AdminConfirmationJsonValue::Object(vec![
                ("latitude".into(), AdminConfirmationJsonValue::Number(47.6)),
                (
                    "longitude".into(),
                    AdminConfirmationJsonValue::Number(-122.33),
                ),
            ]),
        ),
        (
            "action".into(),
            AdminConfirmationJsonValue::String("save-terminal-locations".into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(format!("CONFIRM save-terminal-locations {target}")),
        ),
        ("dock".into(), AdminConfirmationJsonValue::Null),
        ("target".into(), AdminConfirmationJsonValue::String(target)),
    ])
}

/// Build a semantically distinguishable non-clone sidecar for custody assertions.
fn custody_body(marker: &str) -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![(
        "custody".into(),
        AdminConfirmationJsonValue::String(marker.into()),
    )])
}

/// Refuse the first physical output operation and reject every attempted replay.
struct RejectOutput {
    status_calls: usize,
}

impl BufferedResponseSink for RejectOutput {
    type Error = &'static str;

    /// Fail the first output operation after retaining its single attempt.
    fn status(&mut self, _: u16) -> Result<(), Self::Error> {
        self.status_calls += 1;
        Err("sink refusal")
    }

    /// No field write may follow the rejected status.
    fn set(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("field write followed rejected status")
    }

    /// No appended field may follow the rejected status.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("field append followed rejected status")
    }

    /// No variance update may follow the rejected status.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        panic!("variance update followed rejected status")
    }

    /// No entity removal may follow the rejected status.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        panic!("entity removal followed rejected status")
    }

    /// No terminal body may follow the rejected status.
    fn end(&mut self, _: Option<&[u8]>) -> Result<(), Self::Error> {
        panic!("body write followed rejected status")
    }
}

/// Execute one admitted mutation through the actual dispatcher and existing route owner.
fn execute(
    target: &'static str,
    body: AdminTypedConfirmationBody,
    effects: &Effects,
) -> OrdinaryAdminMutationResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status = || STATUS;
    let result = settle(execute_ordinary_admin_mutation(
        admitted(target),
        OrdinaryRuntimeEnvironment::Production,
        body,
        OrdinaryAdminMutationPorts {
            authorizer: &authorizer,
            user: &user,
            feature_effects: effects,
            terminal_effects: effects,
            status: &mut status,
        },
    ))
    .expect("ordinary admin mutation wire");
    let OrdinaryAdminMutationApplication::Response(response) = result else {
        panic!("owner-admin mutation was not selected")
    };
    response
}

/// Feature settings PUT preserves typed input and exact outer response policy.
#[test]
fn feature_settings_executes_existing_owner() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/features/leaderboards",
        feature_settings_body(),
        &effects,
    );
    assert_eq!(response.kind, OrdinaryAdminMutationKind::FeatureSettings);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert!(response.rate.is_none());
    assert!(response.strict_transport_security.is_some());
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 200);
    assert!(plan.buffered.body.is_some());
    assert_eq!(
        *effects.feature_update.lock().unwrap(),
        Some((
            FeatureFlagName::Leaderboards,
            AdminFeaturePolicyUpdate::EnabledSubjects {
                enabled: true,
                subjects: vec!["auth0|pilot".into()],
            }
        ))
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "feature:leaderboards"]
    );
}

/// Feature kill-switch PUT retains route-owned confirmation and mutation semantics.
#[test]
fn feature_kill_switch_executes_existing_owner() {
    let effects = Effects::new(true);
    let feature = FeatureFlagName::AutomaticLeaderboardCheckins;
    let response = execute(
        "/api/admin/features/automaticLeaderboardCheckins/kill-switch",
        feature_kill_switch_body(feature),
        &effects,
    );
    assert_eq!(response.kind, OrdinaryAdminMutationKind::FeatureKillSwitch);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 200);
    assert_eq!(
        *effects.feature_update.lock().unwrap(),
        Some((
            feature,
            AdminFeaturePolicyUpdate::KillSwitch { enabled: true }
        ))
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "compare", "feature:automaticLeaderboardCheckins"]
    );
}

/// Terminal PUT preserves decoded path identity and the complete typed point replacement.
#[test]
fn terminal_location_executes_existing_owner() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/terminal-locations/%37",
        terminal_body("7"),
        &effects,
    );
    assert_eq!(response.kind, OrdinaryAdminMutationKind::TerminalLocation);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 200);
    assert!(String::from_utf8_lossy(response.representation()).contains("Seattle"));
    assert_eq!(
        *effects.saved.lock().unwrap(),
        Some((
            "7".into(),
            TerminalLocationPoints {
                booth: Some(TerminalPoint {
                    latitude: 47.6,
                    longitude: -122.33,
                }),
                dock: None,
            }
        ))
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "compare", "terminal:7"]
    );
}

/// A nonowner is rejected before settings validation or a feature mutation.
#[test]
fn owner_denial_remains_inside_existing_route() {
    let effects = Effects::new(false);
    let response = execute(
        "/api/admin/features/leaderboards",
        feature_settings_body(),
        &effects,
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 403);
    assert!(effects.feature_update.lock().unwrap().is_none());
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["owner"]);
}

/// Invalid terminal confirmation cannot reach the save effect.
#[test]
fn invalid_terminal_confirmation_stays_fail_closed() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/terminal-locations/7",
        terminal_body("3"),
        &effects,
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 400);
    assert!(effects.saved.lock().unwrap().is_none());
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["owner"]);
}

/// An unrelated owner-admin mutation returns without authorization or business effects.
#[test]
fn unrelated_mutation_returns_to_original_owner() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status = || STATUS;
    let result = settle(execute_ordinary_admin_mutation(
        admitted("/api/admin/tickets/settings"),
        OrdinaryRuntimeEnvironment::Production,
        custody_body("ordinary-application"),
        OrdinaryAdminMutationPorts {
            authorizer: &authorizer,
            user: &user,
            feature_effects: &effects,
            terminal_effects: &effects,
            status: &mut status,
        },
    ))
    .expect("unrelated ordinary admin mutation");
    let OrdinaryAdminMutationApplication::Other { request, body } = result else {
        panic!("unrelated ordinary mutation was consumed")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/tickets/settings"
    );
    assert!(body == custody_body("ordinary-application"));
    assert!(effects.trace.lock().unwrap().is_empty());
}

/// The mutation terminal selects all five exact registrations and writes finalized responses.
#[test]
fn admin_mutation_terminal_executes_exact_owners_and_writes() {
    // exercise both feature identities, both shapes and the decoded terminal registration
    for (target, body, expected_effect) in [
        (
            "/api/admin/features/leaderboards",
            feature_settings_body(),
            "feature:leaderboards",
        ),
        (
            "/api/admin/features/automaticLeaderboardCheckins",
            feature_settings_body(),
            "feature:automaticLeaderboardCheckins",
        ),
        (
            "/api/admin/features/leaderboards/kill-switch",
            feature_kill_switch_body(FeatureFlagName::Leaderboards),
            "feature:leaderboards",
        ),
        (
            "/api/admin/features/automaticLeaderboardCheckins/kill-switch",
            feature_kill_switch_body(FeatureFlagName::AutomaticLeaderboardCheckins),
            "feature:automaticLeaderboardCheckins",
        ),
        (
            "/api/admin/terminal-locations/%37",
            terminal_body("7"),
            "terminal:7",
        ),
    ] {
        let effects = Effects::new(true);
        let authorizer = OwnerAuthorizer::new();
        let user = verified_user();
        let mut status = || STATUS;
        let mut sink = Sink::default();
        let remaining = settle(execute_ordinary_admin_mutation_terminal(
            OrdinaryParsedDispatch::Admitted(admitted(target)),
            OrdinaryRuntimeEnvironment::Production,
            body,
            OrdinaryAdminMutationPorts {
                authorizer: &authorizer,
                user: &user,
                feature_effects: &effects,
                terminal_effects: &effects,
                status: &mut status,
            },
            Freshness::default(),
            &mut sink,
        ))
        .unwrap();

        assert!(remaining.is_none());
        assert!(sink.events.contains(&Event::Status(200)));
        assert!(matches!(sink.events.last(), Some(Event::End(Some(_)))));
        assert!(
            effects
                .trace
                .lock()
                .unwrap()
                .iter()
                .any(|event| event == expected_effect)
        );
    }
}

/// Unrelated, malformed and held requests retain dispatch plus non-clone body custody.
#[test]
fn admin_mutation_terminal_preserves_unrelated_owner() {
    // cover neighboring body owners, malformed decoding and policy-held parser variants
    for (marker, dispatch, expected_target, expected_variant) in [
        (
            "tickets",
            OrdinaryParsedDispatch::Admitted(admitted("/api/admin/tickets/settings")),
            "/api/admin/tickets/settings",
            "admitted",
        ),
        (
            "operation",
            OrdinaryParsedDispatch::Admitted(admitted_with_method(
                "POST",
                "/api/admin/operations/refresh-vessels/run",
            )),
            "/api/admin/operations/refresh-vessels/run",
            "admitted",
        ),
        (
            "method",
            OrdinaryParsedDispatch::Admitted(admitted_with_method(
                "POST",
                "/api/admin/features/leaderboards",
            )),
            "/api/admin/features/leaderboards",
            "admitted",
        ),
        (
            "malformed",
            OrdinaryParsedDispatch::Admitted(admitted("/api/admin/terminal-locations/%ZZ")),
            "/api/admin/terminal-locations/%ZZ",
            "admitted",
        ),
        (
            "preflight",
            bodyless_parsed("OPTIONS", "/api/admin/features/leaderboards"),
            "/api/admin/features/leaderboards",
            "preflight",
        ),
        (
            "terminal",
            rate_limited_parsed(),
            "/api/ads/exposures",
            "terminal",
        ),
        (
            "inconsistent",
            OrdinaryParsedDispatch::InconsistentSelection(bodyless_decoded(
                "GET",
                "/api/admin/content",
            )),
            "/api/admin/content",
            "inconsistent",
        ),
    ] {
        let effects = Effects::new(true);
        let authorizer = OwnerAuthorizer::new();
        let user = verified_user();
        let mut status = || STATUS;
        let mut sink = Sink::default();
        let handoff = settle(execute_ordinary_admin_mutation_terminal(
            dispatch,
            OrdinaryRuntimeEnvironment::Production,
            custody_body(marker),
            OrdinaryAdminMutationPorts {
                authorizer: &authorizer,
                user: &user,
                feature_effects: &effects,
                terminal_effects: &effects,
                status: &mut status,
            },
            Freshness::default(),
            &mut sink,
        ))
        .unwrap()
        .unwrap_or_else(|| panic!("{marker} mutation lost its terminal owner"));

        assert!(handoff.body == custody_body(marker));
        // distinguish every safely constructible parser owner after the handoff
        match handoff.dispatch {
            OrdinaryParsedDispatch::Admitted(request) => {
                assert_eq!(expected_variant, "admitted");
                assert_eq!(request.ingress().request().target, expected_target);
            }
            OrdinaryParsedDispatch::PreflightHeld { .. } => {
                assert_eq!(expected_variant, "preflight");
            }
            OrdinaryParsedDispatch::Terminal { ingress, .. } => {
                assert_eq!(expected_variant, "terminal");
                assert_eq!(ingress.request().target, expected_target);
            }
            OrdinaryParsedDispatch::InconsistentSelection(_) => {
                assert_eq!(expected_variant, "inconsistent");
            }
        }
        assert!(effects.trace.lock().unwrap().is_empty());
        assert!(sink.events.is_empty());
    }
}

/// A selected owner refusal is terminal and cannot reach either mutation effect.
#[test]
fn admin_mutation_terminal_keeps_security_refusal_terminal() {
    let effects = Effects::new(false);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status = || STATUS;
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_admin_mutation_terminal(
        OrdinaryParsedDispatch::Admitted(admitted("/api/admin/features/leaderboards")),
        OrdinaryRuntimeEnvironment::Production,
        feature_settings_body(),
        OrdinaryAdminMutationPorts {
            authorizer: &authorizer,
            user: &user,
            feature_effects: &effects,
            terminal_effects: &effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();

    assert!(remaining.is_none());
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["owner"]);
    assert!(effects.feature_update.lock().unwrap().is_none());
    assert!(effects.saved.lock().unwrap().is_none());
    assert_eq!(sink.events.first(), Some(&Event::Status(403)));
    assert!(matches!(sink.events.last(), Some(Event::End(Some(_)))));
}

/// A sink refusal surfaces once without replaying the completed business effect.
#[test]
fn admin_mutation_terminal_output_refusal_never_replays() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status = || STATUS;
    let mut sink = RejectOutput { status_calls: 0 };
    let result = settle(execute_ordinary_admin_mutation_terminal(
        OrdinaryParsedDispatch::Admitted(admitted("/api/admin/features/leaderboards")),
        OrdinaryRuntimeEnvironment::Production,
        feature_settings_body(),
        OrdinaryAdminMutationPorts {
            authorizer: &authorizer,
            user: &user,
            feature_effects: &effects,
            terminal_effects: &effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ));

    assert!(matches!(
        result,
        Err(OrdinaryTerminalError::Output("sink refusal"))
    ));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "feature:leaderboards"]
    );
    assert!(effects.feature_update.lock().unwrap().is_some());
    assert!(effects.saved.lock().unwrap().is_none());
    assert_eq!(sink.status_calls, 1);
}
