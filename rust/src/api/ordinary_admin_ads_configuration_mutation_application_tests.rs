use std::{
    cell::Cell,
    future::{Future, ready},
    pin::{Pin, pin},
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::admin_ad_configuration_routes::{
        AdminAdConfigurationMutationFailure, AdminAdConfigurationObject,
    },
    contract::{generated_admin::AdminConfirmationAction, generated_ads::AdConfiguration},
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
const PLACEMENT_KEY: &str = "schedule--3--7";
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because fixture bodies use identity transfer.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected configuration mutation codec")
    }

    /// reject codec completion because fixture bodies use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected configuration mutation codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// observe framed bytes while typed body construction remains outside the application.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(())
    }
}

/// complete ordinary ingress and parsing before admission.
fn decoded(method: &'static str, target: &'static str) -> BoundOrdinaryDecoded<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let has_body = matches!(method, "POST" | "PUT");
    let preparation = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body,
            application_json: has_body,
            charset: None,
            // retain the original write body length while OPTIONS remains bodyless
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
                .unwrap_or_else(|_| panic!("configuration mutation framing failed"))
        }
        _ => panic!("configuration mutation did not reach an ordinary body state"),
    };
    // parse only write representations and leave preflight body ownership untouched
    if has_body {
        representation
            .decode(&mut Parser)
            .unwrap_or_else(|_| panic!("configuration mutation parsing failed"))
    } else {
        struct Bodyless;

        impl OrdinaryCommonJsonDecoder for Bodyless {
            type Decoded = ();

            /// reject JSON parsing for the bodyless preflight.
            fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
                panic!("bodyless configuration preflight parsed JSON")
            }
        }

        representation
            .decode(&mut Bodyless)
            .unwrap_or_else(|_| panic!("bodyless configuration decoding failed"))
    }
}

/// admit one parsed request with stable ordinary policy inputs.
pub(in crate::api) fn parsed(
    method: &'static str,
    target: &'static str,
) -> OrdinaryParsedDispatch<'static, ()> {
    decoded(method, target)
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.73").unwrap(),
                now_ms: 1_000,
                partition_digest: [7, 3, 7, 3, 7, 3],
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
        partition: IpPartition::from_trusted_text("192.0.2.73").unwrap(),
        now_ms: 1_000,
        partition_digest: [7, 3, 7, 3, 7, 3],
    };
    let first = decoded("POST", "/api/ads/exposures")
        .admit(origin, rate(), &limits, || STATUS)
        .unwrap();
    assert!(matches!(first, OrdinaryParsedDispatch::Admitted(_)));
    decoded("POST", "/api/ads/exposures")
        .admit(origin, rate(), &limits, || STATUS)
        .unwrap()
}

/// extract one admitted request for the direct application fixtures.
fn admitted(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let OrdinaryParsedDispatch::Admitted(request) = parsed(method, target) else {
        panic!("configuration mutation did not reach the application")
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
pub(in crate::api) fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit auth, owner and held persistence ports to advance without an executor
    for _ in 0..24 {
        // return the first controlled terminal value
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("configuration mutation fixture remained pending")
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
pub(in crate::api) fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "PUT",
            request_url: "https://ferry.fyi/api/admin/ads/global",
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

pub(in crate::api) struct Effects {
    owner: bool,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// build one isolated owner or nonowner mutation fixture.
    pub(in crate::api) const fn new(owner: bool) -> Self {
        Self {
            owner,
            trace: Mutex::new(Vec::new()),
        }
    }

    /// copy the current observable call order.
    pub(in crate::api) fn trace(&self) -> Vec<String> {
        self.trace.lock().unwrap().clone()
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// freeze the owner-cache clock for deterministic mutations.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return one held token-bound owner or nonowner identity.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace.lock().unwrap().push("owner".into());
        // select the controlled identity without weakening the owner boundary
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        HeldOnce::new(Ok(OwnerIdentity {
            email: Some(email.into()),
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

impl AdminAdConfigurationEffects for Effects {
    type ReadError = ();

    /// admit only the canonical synthetic placement fixture.
    fn is_safe_placement_key(&self, placement_key: &str) -> bool {
        self.trace.lock().unwrap().push("placement-key".into());
        placement_key == PLACEMENT_KEY
    }

    /// reject configuration reads from this mutation-only fixture.
    fn get_admin_ads(
        &self,
    ) -> impl Future<Output = Result<AdConfiguration, Self::ReadError>> + Send {
        ready(Err(()))
    }

    /// retain phrase-free global fields and return a held persistence failure.
    fn set_ads_enabled(
        &self,
        body: AdminAdConfigurationObject,
    ) -> impl Future<Output = Result<AdConfiguration, AdminAdConfigurationMutationFailure>> + Send
    {
        let keys = body
            .into_iter()
            .map(|(key, _)| key)
            .collect::<Vec<_>>()
            .join(",");
        self.trace.lock().unwrap().push(format!("global:{keys}"));
        HeldOnce::new(Err(AdminAdConfigurationMutationFailure::NonError))
    }

    /// retain the decoded placement key and phrase-free fields before a held failure.
    fn save_ad_placement<'effect>(
        &'effect self,
        placement_key: &'effect str,
        body: AdminAdConfigurationObject,
    ) -> impl Future<Output = Result<AdConfiguration, AdminAdConfigurationMutationFailure>>
    + Send
    + 'effect {
        let keys = body
            .into_iter()
            .map(|(key, _)| key)
            .collect::<Vec<_>>()
            .join(",");
        self.trace
            .lock()
            .unwrap()
            .push(format!("placement:{placement_key}:{keys}"));
        HeldOnce::new(Err(AdminAdConfigurationMutationFailure::NonError))
    }
}

/// build one exact confirmed body while retaining source field order.
pub(in crate::api) fn confirmed_body(target: &str, field: &str) -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![
        (
            field.into(),
            AdminConfirmationJsonValue::String("fixture".into()),
        ),
        (
            "action".into(),
            AdminConfirmationJsonValue::String(
                AdminConfirmationAction::SaveAdSettings.as_str().into(),
            ),
        ),
        (
            "target".into(),
            AdminConfirmationJsonValue::String(target.into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(format!(
                "CONFIRM {} {target}",
                AdminConfirmationAction::SaveAdSettings.as_str()
            )),
        ),
    ])
}

/// build one distinguishable body for custody assertions.
pub(in crate::api) fn custody_body(marker: &str) -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![(
        "custody".into(),
        AdminConfirmationJsonValue::String(marker.into()),
    )])
}

/// execute one selected route with inert ports and a stable final status.
fn execute(
    target: &'static str,
    body: AdminTypedConfirmationBody,
    effects: &Effects,
) -> OrdinaryAdminAdsConfigurationMutationApplication<'static, ()> {
    let user = verified_user();
    let authorizer = OwnerAuthorizer::new();
    let status_calls = Cell::new(0);
    let mut status = || {
        status_calls.set(status_calls.get() + 1);
        STATUS
    };
    let result = settle(execute_ordinary_admin_ads_configuration_mutation(
        admitted("PUT", target),
        OrdinaryRuntimeEnvironment::Production,
        body,
        OrdinaryAdminAdsConfigurationMutationPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: &mut status,
        },
    ))
    .unwrap();
    assert_eq!(status_calls.get(), 1);
    result
}

/// both configuration registrations reach only their existing confirmed effects.
#[test]
fn global_and_placement_preserve_route_owned_inputs() {
    let global_effects = Effects::new(true);
    let global = execute(
        "/api/admin/ads/global",
        confirmed_body("ads:global", "adsEnabled"),
        &global_effects,
    );
    let OrdinaryAdminAdsConfigurationMutationApplication::Response(global) = global else {
        panic!("canonical global replacement was not consumed")
    };
    assert_eq!(
        global.kind,
        OrdinaryAdminAdsConfigurationMutationKind::Global
    );
    assert_eq!(
        global_effects.trace(),
        ["owner", "confirmation", "global:adsEnabled,action,target"]
    );
    assert_eq!(global.plan(Freshness::default()).buffered.status, 400);
    assert_eq!(global.cache.cache_control, Some("no-store"));
    assert_eq!(global.strict_transport_security, Some("max-age=15552000"));

    let placement_effects = Effects::new(true);
    let placement = execute(
        "/api/admin/ads/placements/schedule--3--7",
        confirmed_body("ad:schedule--3--7", "headline"),
        &placement_effects,
    );
    let OrdinaryAdminAdsConfigurationMutationApplication::Response(placement) = placement else {
        panic!("canonical placement replacement was not consumed")
    };
    assert_eq!(
        placement.kind,
        OrdinaryAdminAdsConfigurationMutationKind::Placement
    );
    assert_eq!(
        placement_effects.trace(),
        [
            "owner",
            "placement-key",
            "confirmation",
            "placement:schedule--3--7:headline,action,target"
        ]
    );
    assert_eq!(placement.plan(Freshness::default()).buffered.status, 400);
    assert!(
        std::str::from_utf8(placement.representation())
            .unwrap()
            .contains("Invalid ad placement")
    );
}

/// nonowner identity stops before target resolution, confirmation and persistence.
#[test]
fn nonowner_stops_before_configuration_effects() {
    let effects = Effects::new(false);
    let result = execute(
        "/api/admin/ads/placements/schedule--3--7",
        confirmed_body("ad:schedule--3--7", "headline"),
        &effects,
    );
    let OrdinaryAdminAdsConfigurationMutationApplication::Response(response) = result else {
        panic!("canonical placement replacement was not consumed")
    };
    assert_eq!(effects.trace(), ["owner"]);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 403);
}

/// unrelated and malformed routes retain the exact non-clone typed body.
#[test]
fn unrelated_and_malformed_routes_return_body_custody() {
    // exercise route and decoder handoffs without sampling any selected ports
    for (marker, method, target) in [
        ("campaign", "POST", "/api/admin/ads/campaigns"),
        ("malformed-global", "PUT", "/api/admin/ads/global%ZZ"),
        ("malformed", "PUT", "/api/admin/ads/placements/schedule%ZZ"),
    ] {
        let effects = Effects::new(true);
        let user = verified_user();
        let authorizer = OwnerAuthorizer::new();
        let mut status = || panic!("configuration handoff sampled status");
        let result = settle(execute_ordinary_admin_ads_configuration_mutation(
            admitted(method, target),
            OrdinaryRuntimeEnvironment::Production,
            custody_body(marker),
            OrdinaryAdminAdsConfigurationMutationPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &effects,
                status: &mut status,
            },
        ))
        .unwrap();
        let OrdinaryAdminAdsConfigurationMutationApplication::Other { request, body } = result
        else {
            panic!("configuration application consumed an unselected route")
        };
        assert_eq!(request.ingress().request().target, target);
        assert!(body == custody_body(marker));
        assert!(effects.trace().is_empty());
    }
}

#[derive(Default)]
pub(in crate::api) struct Sink {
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

impl Sink {
    /// lend the selected statuses retained instead of physical output.
    pub(in crate::api) fn statuses(&self) -> &[u16] {
        &self.statuses
    }

    /// report how many final body writes the selected sender attempted.
    pub(in crate::api) fn body_count(&self) -> usize {
        self.bodies.len()
    }
}

/// execute one parsed configuration terminal with existing inert ports.
fn execute_terminal(
    dispatch: OrdinaryParsedDispatch<'static, ()>,
    body: AdminTypedConfirmationBody,
    effects: &Effects,
    sink: &mut Sink,
) -> Result<
    Option<OrdinaryAdminAdsConfigurationMutationHandoff<'static, ()>>,
    OrdinaryTerminalError<&'static str>,
> {
    let user = verified_user();
    let authorizer = OwnerAuthorizer::new();
    let mut status = || STATUS;
    settle(execute_ordinary_admin_ads_configuration_mutation_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        body,
        OrdinaryAdminAdsConfigurationMutationPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: &mut status,
        },
        Freshness::default(),
        sink,
    ))
}

/// selected global and placement routes write exactly one existing response each.
#[test]
fn terminal_writes_both_configuration_responses() {
    // exercise both selected routes through their final shared sender
    for (target, body, expected) in [
        (
            "/api/admin/ads/global",
            confirmed_body("ads:global", "adsEnabled"),
            "global:adsEnabled,action,target",
        ),
        (
            "/api/admin/ads/placements/schedule--3--7",
            confirmed_body("ad:schedule--3--7", "headline"),
            "placement:schedule--3--7:headline,action,target",
        ),
    ] {
        let effects = Effects::new(true);
        let mut sink = Sink::default();
        let remaining = execute_terminal(parsed("PUT", target), body, &effects, &mut sink).unwrap();
        assert!(remaining.is_none());
        assert_eq!(effects.trace().last().map(String::as_str), Some(expected));
        assert_eq!(sink.statuses, [400]);
        assert_eq!(sink.bodies.len(), 1);
    }
}

/// parser-owned, malformed and unrelated outcomes retain custody without effects or output.
#[test]
fn terminal_preserves_every_unselected_outcome() {
    let cases = [
        ("unrelated", parsed("POST", "/api/admin/ads/campaigns")),
        (
            "malformed",
            parsed("PUT", "/api/admin/ads/placements/schedule%ZZ"),
        ),
        ("preflight", parsed("OPTIONS", "/api/admin/ads/global")),
        ("terminal", quota_terminal()),
        (
            "inconsistent",
            OrdinaryParsedDispatch::InconsistentSelection(decoded("GET", "/api/admin/ads")),
        ),
    ];
    // exercise every parser and route-selection handoff independently
    for (marker, dispatch) in cases {
        let effects = Effects::new(true);
        let mut sink = Sink::default();
        let remaining = execute_terminal(dispatch, custody_body(marker), &effects, &mut sink)
            .unwrap()
            .expect("unselected configuration dispatch disappeared");
        assert!(remaining.body == custody_body(marker));
        assert!(effects.trace().is_empty());
        assert!(sink.statuses.is_empty());
    }
}

/// a held sink refusal remains typed and never replays the selected mutation.
#[test]
fn terminal_types_output_failure_without_replay() {
    let effects = Effects::new(true);
    let mut sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let failure = execute_terminal(
        parsed("PUT", "/api/admin/ads/global"),
        confirmed_body("ads:global", "adsEnabled"),
        &effects,
        &mut sink,
    );
    assert!(matches!(
        failure,
        Err(OrdinaryTerminalError::Output("sink failure"))
    ));
    assert_eq!(
        effects.trace(),
        ["owner", "confirmation", "global:adsEnabled,action,target"]
    );
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}
