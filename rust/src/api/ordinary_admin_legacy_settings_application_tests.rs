use std::{
    cell::Cell,
    future::{Future, ready},
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        admin_feature_policy::{AdminFeaturePolicyState, AdminFeaturePolicyUpdate},
        admin_ticket_settings::{AdminTicketLookupSettings, AdminTicketSettingsMutationFailure},
        public_content_read::StartedPublicRead,
        public_features::{FeatureFlagName, FeatureFlagReadRequest, FeatureFlagRow},
    },
    http::{
        admin_typed_confirmation::{AdminConfirmationComparison, AdminConfirmationJsonValue},
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiLimitOverrides, OrdinaryApiOriginInput, OrdinaryApiRateInput,
            OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryDecoded, OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder,
            OrdinaryJsonDecodeFailure, OrdinaryParsedDispatch, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const BODY: &[u8] = br#"{"decoded":"outside-application"}"#;
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because fixture bodies use identity transfer.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected legacy settings codec")
    }

    /// reject codec completion because fixture bodies use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected legacy settings codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// observe framed bytes while typed input construction remains outside the application.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(())
    }
}

/// complete actual ordinary framing and common decoding before admission.
fn decoded(method: &'static str, target: &'static str) -> BoundOrdinaryDecoded<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let has_body = matches!(method, "PUT" | "POST");
    let preparation = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body,
            application_json: has_body,
            charset: None,
            declared: if has_body {
                DeclaredLength::Decimal(BODY.len() as u64)
            } else {
                DeclaredLength::Absent
            },
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    );
    let representation = match preparation {
        OrdinaryBodyPreparation::Complete(representation) => representation,
        OrdinaryBodyPreparation::Read(mut reader) => {
            reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
            reader
                .end()
                .unwrap_or_else(|_| panic!("legacy settings framing failed"))
        }
        _ => panic!("legacy settings did not reach an ordinary body state"),
    };
    if has_body {
        representation
            .decode(&mut Parser)
            .unwrap_or_else(|_| panic!("legacy settings parsing failed"))
    } else {
        struct Bodyless;

        impl OrdinaryCommonJsonDecoder for Bodyless {
            type Decoded = ();

            /// reject JSON parsing for bodyless read routes.
            fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
                panic!("bodyless legacy settings route parsed JSON")
            }
        }

        representation
            .decode(&mut Bodyless)
            .unwrap_or_else(|_| panic!("bodyless legacy settings decoding failed"))
    }
}

/// complete actual ordinary ingress and admission for one settings route or held preflight.
fn parsed(method: &'static str, target: &'static str) -> OrdinaryParsedDispatch<'static, ()> {
    decoded(method, target)
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.82").unwrap(),
                now_ms: 1_000,
                partition_digest: [8, 2, 8, 2, 8, 2],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// produce the exact second-request ordinary quota terminal used by parser tests.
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
    let first = decoded("POST", "/api/ads/exposures")
        .admit(origin, rate(), &limits, || STATUS)
        .unwrap();
    assert!(matches!(first, OrdinaryParsedDispatch::Admitted(_)));
    decoded("POST", "/api/ads/exposures")
        .admit(origin, rate(), &limits, || STATUS)
        .unwrap()
}

/// Extract one admitted request for the existing direct application fixtures.
fn admitted(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let OrdinaryParsedDispatch::Admitted(request) = parsed(method, target) else {
        panic!("legacy settings route did not reach the application")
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
        // preserve one held owner or persistence turn before settlement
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
    // permit auth and held ports to advance without an executor
    for _ in 0..32 {
        // return the first controlled terminal value
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("legacy settings fixture remained pending")
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// return one validated owner subject through the existing auth boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(100.0),
            subject: Some("auth0|owner".into()),
        }))
    }

    /// keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// obtain one verified user without constructing private auth fields.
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
            request_url: "https://ferry.fyi/api/admin/features",
        },
        &mut Proof,
    ))
    .unwrap();
    // retain only an actual verified user decision
    match decision {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("owner fixture did not produce a verified user")
        }
    }
}

struct Effects {
    trace: Arc<Mutex<Vec<String>>>,
}

impl Effects {
    /// construct one isolated held settings fixture.
    fn new() -> Self {
        Self {
            trace: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// copy the current observable call order.
    fn trace(&self) -> Vec<String> {
        self.trace.lock().unwrap().clone()
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// freeze the owner-cache clock for deterministic routes.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return one held token-bound owner identity.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace.lock().unwrap().push("owner".into());
        HeldOnce::new(Ok(OwnerIdentity {
            email: Some("ANSTOSA@gmail.com".into()),
            subject: "auth0|owner".into(),
        }))
    }

    /// keep compatibility lookup unreachable after authoritative identity.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// compare only controlled fixture bytes through the required confirmation port.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirmation".into());
        provided == expected
    }
}

impl AdminFeaturePolicyEffects for Effects {
    type FeatureError = ();

    /// reject current feature reads from this legacy-only fixture.
    fn read_feature(
        &self,
        _: FeatureFlagName,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        ready(Err(()))
    }

    /// retain the parent-only legacy update and return a held persistence failure.
    fn update_feature(
        &self,
        feature: FeatureFlagName,
        update: AdminFeaturePolicyUpdate,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        assert_eq!(feature, FeatureFlagName::Leaderboards);
        assert_eq!(
            update,
            AdminFeaturePolicyUpdate::EnabledOnly { enabled: true }
        );
        self.trace.lock().unwrap().push("feature-update".into());
        HeldOnce::new(Err(()))
    }
}

impl AdminTicketSettingsEffects for Effects {
    type ReadError = ();

    /// return one held read failure without storage access.
    fn read_settings(
        &self,
    ) -> impl Future<Output = Result<AdminTicketLookupSettings, Self::ReadError>> + Send {
        self.trace.lock().unwrap().push("ticket-read".into());
        HeldOnce::new(Err(()))
    }

    /// retain phrase-free fields and return one held save failure.
    fn save_settings(
        &self,
        safe_body: Vec<(String, AdminConfirmationJsonValue)>,
    ) -> impl Future<Output = Result<AdminTicketLookupSettings, AdminTicketSettingsMutationFailure>> + Send
    {
        let keys = safe_body
            .into_iter()
            .map(|(key, _)| key)
            .collect::<Vec<_>>()
            .join(",");
        self.trace
            .lock()
            .unwrap()
            .push(format!("ticket-save:{keys}"));
        HeldOnce::new(Err(AdminTicketSettingsMutationFailure::NonError))
    }

    /// reject runtime reset because held saves never succeed.
    fn reset_lookup_runtime(&self) -> Result<(), AdminTicketSettingsMutationFailure> {
        self.trace.lock().unwrap().push("ticket-reset".into());
        Err(AdminTicketSettingsMutationFailure::NonError)
    }
}

struct PublicRead {
    trace: Arc<Mutex<Vec<String>>>,
}

impl StartedPublicRead for PublicRead {
    type Output = FeatureFlagRow;
    type Error = ();

    /// return one held public flag row after both reads have started.
    fn settle(self) -> impl Future<Output = Result<FeatureFlagRow, Self::Error>> + Send {
        self.trace.lock().unwrap().push("feature-settle".into());
        HeldOnce::new(Ok(FeatureFlagRow {
            enabled: true,
            kill_switch: false,
        }))
    }
}

struct PublicReads {
    trace: Arc<Mutex<Vec<String>>>,
}

impl PublicFeatureReadEffects for PublicReads {
    type Error = ();
    type Read = PublicRead;

    /// start one existing global feature read under held custody.
    fn start_public_flag(&mut self, request: FeatureFlagReadRequest) -> Self::Read {
        self.trace
            .lock()
            .unwrap()
            .push(format!("feature-start:{}", request.name.as_str()));
        PublicRead {
            trace: Arc::clone(&self.trace),
        }
    }
}

/// build one exact confirmed ticket-settings request body.
fn confirmed_ticket_body() -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String("save-ticket-lookup-settings".into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(
                "CONFIRM save-ticket-lookup-settings ticket-lookup:settings".into(),
            ),
        ),
        (
            "selectedUserAgentProfile".into(),
            AdminConfirmationJsonValue::String("identified-contact".into()),
        ),
        (
            "target".into(),
            AdminConfirmationJsonValue::String("ticket-lookup:settings".into()),
        ),
    ])
}

/// retain one unique marker inside an otherwise unselected ticket body.
fn custody_input(marker: &str) -> OrdinaryAdminLegacySettingsInput {
    OrdinaryAdminLegacySettingsInput::TicketSettings(AdminTypedConfirmationBody::Object(vec![(
        "custody".into(),
        AdminConfirmationJsonValue::String(marker.into()),
    )]))
}

/// require the exact typed ticket body supplied before an unselected handoff.
fn assert_custody(input: OrdinaryAdminLegacySettingsInput, marker: &str) {
    // reject any variant or field mutation across the reversible dispatcher projection
    match input {
        OrdinaryAdminLegacySettingsInput::TicketSettings(AdminTypedConfirmationBody::Object(
            fields,
        )) => assert!(
            fields
                == vec![(
                    "custody".into(),
                    AdminConfirmationJsonValue::String(marker.into()),
                )],
            "legacy settings body fields changed"
        ),
        OrdinaryAdminLegacySettingsInput::None
        | OrdinaryAdminLegacySettingsInput::LegacyFeature(_)
        | OrdinaryAdminLegacySettingsInput::TicketSettings(AdminTypedConfirmationBody::Other) => {
            panic!("legacy settings input custody changed")
        }
    }
}

/// execute one selected settings route through inert held ports.
fn execute(
    method: &'static str,
    target: &'static str,
    input: OrdinaryAdminLegacySettingsInput,
    effects: &Effects,
    reads: &mut PublicReads,
) -> OrdinaryAdminLegacySettingsApplication<'static, ()> {
    let user = verified_user();
    let authorizer = OwnerAuthorizer::new();
    let status_calls = Cell::new(0);
    let mut status = || {
        status_calls.set(status_calls.get() + 1);
        STATUS
    };
    let result = settle(execute_ordinary_admin_legacy_settings(
        admitted(method, target),
        OrdinaryRuntimeEnvironment::Production,
        input,
        OrdinaryAdminLegacySettingsPorts {
            authorizer: &authorizer,
            user: &user,
            identity: effects,
            feature_effects: effects,
            feature_reads: reads,
            ticket_effects: effects,
            status: &mut status,
        },
    ))
    .unwrap();
    assert_eq!(status_calls.get(), 1);
    result
}

/// legacy GET retains owner-first two-start global feature reads.
#[test]
fn legacy_feature_read_preserves_owner_and_global_reads() {
    let effects = Effects::new();
    let mut reads = PublicReads {
        trace: Arc::clone(&effects.trace),
    };
    let result = execute(
        "GET",
        "/api/admin/features",
        OrdinaryAdminLegacySettingsInput::None,
        &effects,
        &mut reads,
    );
    let OrdinaryAdminLegacySettingsApplication::Response(response) = result else {
        panic!("legacy feature read was not consumed")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(
        response.kind,
        OrdinaryAdminLegacySettingsKind::LegacyFeatureRead
    );
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(effects.trace()[0], "owner");
    assert_eq!(
        effects
            .trace()
            .iter()
            .filter(|value| value.starts_with("feature-start:"))
            .count(),
        2
    );
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("leaderboardsEnabled")
    );

    let head_effects = Effects::new();
    let mut head_reads = PublicReads {
        trace: Arc::clone(&head_effects.trace),
    };
    let head = execute(
        "HEAD",
        "/api/admin/features",
        OrdinaryAdminLegacySettingsInput::None,
        &head_effects,
        &mut head_reads,
    );
    let OrdinaryAdminLegacySettingsApplication::Response(head) = head else {
        panic!("legacy feature HEAD was not consumed")
    };
    assert!(head.plan(Freshness::default()).buffered.body.is_none());
}

/// legacy PUT reaches only the held parent-feature update owner.
#[test]
fn legacy_feature_update_preserves_parent_only_business_policy() {
    let effects = Effects::new();
    let mut reads = PublicReads {
        trace: Arc::clone(&effects.trace),
    };
    let result = execute(
        "PUT",
        "/api/admin/features",
        OrdinaryAdminLegacySettingsInput::LegacyFeature(OwnerAdminLegacyFeatureInput::Enabled(
            true,
        )),
        &effects,
        &mut reads,
    );
    let OrdinaryAdminLegacySettingsApplication::Response(response) = result else {
        panic!("legacy feature update was not consumed")
    };
    assert_eq!(
        response.kind,
        OrdinaryAdminLegacySettingsKind::LegacyFeatureUpdate
    );
    assert_eq!(effects.trace(), ["owner", "feature-update"]);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 500);
    assert_eq!(response.cache.cache_control, Some("no-store"));
}

/// ticket GET preserves owner-first held settings access.
#[test]
fn ticket_settings_read_preserves_owner_and_failure_policy() {
    let effects = Effects::new();
    let mut reads = PublicReads {
        trace: Arc::clone(&effects.trace),
    };
    let result = execute(
        "GET",
        "/api/admin/tickets",
        OrdinaryAdminLegacySettingsInput::None,
        &effects,
        &mut reads,
    );
    let OrdinaryAdminLegacySettingsApplication::Response(response) = result else {
        panic!("ticket settings read was not consumed")
    };
    assert_eq!(
        response.kind,
        OrdinaryAdminLegacySettingsKind::TicketSettingsRead
    );
    assert_eq!(effects.trace(), ["owner", "ticket-read"]);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 500);

    let head_effects = Effects::new();
    let mut head_reads = PublicReads {
        trace: Arc::clone(&head_effects.trace),
    };
    let head = execute(
        "HEAD",
        "/api/admin/tickets",
        OrdinaryAdminLegacySettingsInput::None,
        &head_effects,
        &mut head_reads,
    );
    let OrdinaryAdminLegacySettingsApplication::Response(head) = head else {
        panic!("ticket settings HEAD was not consumed")
    };
    assert!(head.plan(Freshness::default()).buffered.body.is_none());
}

/// invalid ticket confirmation stops before held persistence.
#[test]
fn ticket_settings_update_rejects_invalid_confirmation_before_save() {
    let effects = Effects::new();
    let mut reads = PublicReads {
        trace: Arc::clone(&effects.trace),
    };
    let result = execute(
        "PUT",
        "/api/admin/tickets/settings",
        OrdinaryAdminLegacySettingsInput::TicketSettings(AdminTypedConfirmationBody::Other),
        &effects,
        &mut reads,
    );
    let OrdinaryAdminLegacySettingsApplication::Response(response) = result else {
        panic!("ticket settings update was not consumed")
    };
    assert_eq!(effects.trace(), ["owner"]);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 400);
}

/// confirmed ticket update reaches only the held phrase-free save owner.
#[test]
fn ticket_settings_update_preserves_confirmation_and_phrase_free_body() {
    let effects = Effects::new();
    let mut reads = PublicReads {
        trace: Arc::clone(&effects.trace),
    };
    let result = execute(
        "PUT",
        "/api/admin/tickets/settings",
        OrdinaryAdminLegacySettingsInput::TicketSettings(confirmed_ticket_body()),
        &effects,
        &mut reads,
    );
    let OrdinaryAdminLegacySettingsApplication::Response(response) = result else {
        panic!("ticket settings update was not consumed")
    };
    assert_eq!(
        response.kind,
        OrdinaryAdminLegacySettingsKind::TicketSettingsUpdate
    );
    assert_eq!(
        effects.trace(),
        [
            "owner",
            "confirmation",
            "ticket-save:action,selectedUserAgentProfile,target"
        ]
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 400);
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
}

/// current feature policy routes remain with their distinct application owner.
#[test]
fn unrelated_current_feature_route_is_returned_unchanged() {
    let effects = Effects::new();
    let mut reads = PublicReads {
        trace: Arc::clone(&effects.trace),
    };
    let user = verified_user();
    let authorizer = OwnerAuthorizer::new();
    let mut status = || panic!("unrelated handoff sampled status");
    let result = settle(execute_ordinary_admin_legacy_settings(
        admitted("GET", "/api/admin/features/leaderboards"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAdminLegacySettingsInput::None,
        OrdinaryAdminLegacySettingsPorts {
            authorizer: &authorizer,
            user: &user,
            identity: &effects,
            feature_effects: &effects,
            feature_reads: &mut reads,
            ticket_effects: &effects,
            status: &mut status,
        },
    ))
    .unwrap();
    let OrdinaryAdminLegacySettingsApplication::Other { request, input } = result else {
        panic!("legacy settings application consumed current feature route")
    };
    assert!(matches!(input, OrdinaryAdminLegacySettingsInput::None));
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/features/leaderboards"
    );
    assert!(effects.trace().is_empty());
}

/// public handoffs preserve exact input across wrong-profile, malformed, and unselected routes.
#[test]
fn public_handoff_preserves_all_unselected_input_custody() {
    // exercise each admitted selection mismatch with a distinct non-clone body marker
    for (marker, target) in [
        ("wrong-profile", "/api/admin/tickets"),
        ("malformed", "/api/admin/tickets/%ZZ"),
        ("unselected", "/api/admin/features/leaderboards"),
    ] {
        let effects = Effects::new();
        let mut reads = PublicReads {
            trace: Arc::clone(&effects.trace),
        };
        let user = verified_user();
        let authorizer = OwnerAuthorizer::new();
        let mut status = || panic!("public settings handoff sampled status");
        let result = settle(execute_ordinary_admin_legacy_settings(
            admitted("GET", target),
            OrdinaryRuntimeEnvironment::Production,
            custody_input(marker),
            OrdinaryAdminLegacySettingsPorts {
                authorizer: &authorizer,
                user: &user,
                identity: &effects,
                feature_effects: &effects,
                feature_reads: &mut reads,
                ticket_effects: &effects,
                status: &mut status,
            },
        ))
        .unwrap();
        let OrdinaryAdminLegacySettingsApplication::Other { request, input } = result else {
            panic!("unselected public settings route consumed input")
        };
        assert_eq!(request.ingress().request().target, target);
        assert_custody(input, marker);
        assert!(effects.trace().is_empty());
    }
}

#[derive(Default)]
struct Sink {
    fail_status: bool,
    statuses: Vec<u16>,
    headers: Vec<BufferedHeaderName>,
    bodies: Vec<Option<Vec<u8>>>,
}

impl BufferedResponseSink for Sink {
    type Error = &'static str;

    /// retain final status selection or inject one output-only refusal.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        // fail before recording any physical response operation
        if self.fail_status {
            return Err("sink failure");
        }
        self.statuses.push(status);
        Ok(())
    }

    /// retain only typed set-header ownership.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.headers.push(name);
        Ok(())
    }

    /// retain only typed append-header ownership.
    fn append(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.headers.push(name);
        Ok(())
    }

    /// accept the existing Vary append without formatting a header.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept existing removal ownership without a physical response.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// copy final representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// admitted settings responses write once and preserve typed output failures.
#[test]
fn terminal_writes_selected_settings_and_types_sink_failure() {
    let effects = Effects::new();
    let mut reads = PublicReads {
        trace: Arc::clone(&effects.trace),
    };
    let user = verified_user();
    let authorizer = OwnerAuthorizer::new();
    let mut status = || STATUS;
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_admin_legacy_settings_terminal(
        parsed("GET", "/api/admin/tickets"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAdminLegacySettingsInput::None,
        OrdinaryAdminLegacySettingsPorts {
            authorizer: &authorizer,
            user: &user,
            identity: &effects,
            feature_effects: &effects,
            feature_reads: &mut reads,
            ticket_effects: &effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(effects.trace(), ["owner", "ticket-read"]);
    assert_eq!(sink.statuses, [500]);
    assert_eq!(sink.bodies.len(), 1);

    let failure_effects = Effects::new();
    let mut failure_reads = PublicReads {
        trace: Arc::clone(&failure_effects.trace),
    };
    let failure_user = verified_user();
    let failure_authorizer = OwnerAuthorizer::new();
    let mut failure_status = || STATUS;
    let mut failing_sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let failure = settle(execute_ordinary_admin_legacy_settings_terminal(
        parsed("GET", "/api/admin/tickets"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAdminLegacySettingsInput::None,
        OrdinaryAdminLegacySettingsPorts {
            authorizer: &failure_authorizer,
            user: &failure_user,
            identity: &failure_effects,
            feature_effects: &failure_effects,
            feature_reads: &mut failure_reads,
            ticket_effects: &failure_effects,
            status: &mut failure_status,
        },
        Freshness::default(),
        &mut failing_sink,
    ));
    assert!(matches!(
        failure,
        Err(OrdinaryTerminalError::Output("sink failure"))
    ));
    assert_eq!(failure_effects.trace(), ["owner", "ticket-read"]);
    assert!(failing_sink.statuses.is_empty());
}

/// unrelated settings and held preflight dispatches retain their original owners.
#[test]
fn terminal_preserves_unrelated_and_preflight_dispatches() {
    let preflight = parsed("OPTIONS", "/api/admin/tickets");
    let terminal = quota_terminal();
    let inconsistent =
        OrdinaryParsedDispatch::InconsistentSelection(decoded("GET", "/api/admin/tickets"));
    assert!(matches!(
        &preflight,
        OrdinaryParsedDispatch::PreflightHeld { .. }
    ));
    assert!(matches!(&terminal, OrdinaryParsedDispatch::Terminal { .. }));
    assert!(matches!(
        &inconsistent,
        OrdinaryParsedDispatch::InconsistentSelection(_)
    ));
    // exercise route, profile, and every parser-owned handoff independently
    for (marker, dispatch) in [
        (
            "unselected",
            parsed("GET", "/api/admin/features/leaderboards"),
        ),
        ("malformed", parsed("GET", "/api/admin/tickets/%ZZ")),
        ("wrong-profile", parsed("GET", "/api/admin/tickets")),
        ("preflight", preflight),
        ("terminal", terminal),
        ("inconsistent", inconsistent),
    ] {
        let effects = Effects::new();
        let mut reads = PublicReads {
            trace: Arc::clone(&effects.trace),
        };
        let user = verified_user();
        let authorizer = OwnerAuthorizer::new();
        let mut status = || panic!("unselected settings terminal sampled status");
        let mut sink = Sink::default();
        let remaining = settle(execute_ordinary_admin_legacy_settings_terminal(
            dispatch,
            OrdinaryRuntimeEnvironment::Production,
            custody_input(marker),
            OrdinaryAdminLegacySettingsPorts {
                authorizer: &authorizer,
                user: &user,
                identity: &effects,
                feature_effects: &effects,
                feature_reads: &mut reads,
                ticket_effects: &effects,
                status: &mut status,
            },
            Freshness::default(),
            &mut sink,
        ))
        .unwrap()
        .expect("unselected settings dispatch disappeared");
        assert_custody(remaining.input, marker);
        // retain the exact admitted or parser-owned dispatch variant beside its sidecar
        match (marker, remaining.dispatch) {
            ("unselected" | "malformed" | "wrong-profile", OrdinaryParsedDispatch::Admitted(_))
            | ("preflight", OrdinaryParsedDispatch::PreflightHeld { .. })
            | ("terminal", OrdinaryParsedDispatch::Terminal { .. })
            | ("inconsistent", OrdinaryParsedDispatch::InconsistentSelection(_)) => {}
            _ => panic!("unselected settings dispatch changed ownership"),
        }
        assert!(effects.trace().is_empty());
        assert!(sink.statuses.is_empty());
    }
}
