use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use super::*;
use crate::{
    api::{
        ad_exposure_route::{AdExposure, AdExposureAuth, AdExposureOrigin, AdExposureSupporter},
        ad_mutation_route::ForwardedAdMeasurementEvent,
        admin_ad_configuration_routes::{
            AdminAdConfigurationMutationFailure, AdminAdConfigurationObject,
        },
        ordinary_ads_application::OrdinaryPublicAdsPorts,
    },
    contract::{
        WsfStatus,
        generated_ads::{AdCampaignCreative, AdConfiguration},
    },
    http::{
        admin_typed_confirmation::AdminConfirmationComparison,
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue},
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryRepresentation, OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder,
            OrdinaryJsonDecodeFailure, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because every fixture body is identity encoded.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected ads terminal codec")
    }

    /// Reject codec completion because identity bodies bypass a decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected ads terminal codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = usize;

    /// Return the stable graph root after the bounded body reader owns complete bytes.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        Ok(0)
    }
}

/// Complete real ordinary parsing and policy admission for one ads fixture.
fn parsed<'request>(
    method: &'request str,
    target: &'request str,
    body: Option<&'request [u8]>,
) -> OrdinaryParsedDispatch<'request, usize> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let preparation = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: body.is_some(),
            application_json: body.is_some(),
            charset: None,
            declared: body.map_or(DeclaredLength::Absent, |bytes| {
                DeclaredLength::Decimal(bytes.len() as u64)
            }),
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    );
    let representation: BoundOrdinaryRepresentation<'request> = match (preparation, body) {
        (OrdinaryBodyPreparation::Complete(representation), None) => representation,
        (OrdinaryBodyPreparation::Read(mut reader), Some(bytes)) => {
            reader.frame(RequestBodyFrame::Data(bytes)).unwrap();
            reader
                .end()
                .unwrap_or_else(|_| panic!("ordinary ads terminal body framing failed"))
        }
        _ => panic!("ordinary ads terminal body was not admitted"),
    };
    let decoded = representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("ordinary ads terminal body decoding failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.70").unwrap(),
                now_ms: 1_000,
                partition_digest: [7, 0, 7, 0, 7, 0],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

enum Item<'value> {
    String(&'value str),
    Object(&'value [(&'value str, usize)]),
}

struct Graph<'value>(&'value [Item<'value>]);

impl Json for Graph<'_> {
    type Node = usize;

    /// Classify one already-decoded ads body node.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match self.0[node] {
            Item::String(value) => Kind::String(value),
            Item::Object(_) => Kind::Object,
        }
    }

    /// Read one own body field without prototype traversal.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match self.0[node] {
            Item::Object(fields) => fields
                .iter()
                .find_map(|(field, value)| (*field == name).then_some(*value)),
            Item::String(_) => None,
        }
    }

    /// Reject arrays because the admitted normal fixtures contain none.
    fn array_len(&self, _: Self::Node) -> Option<usize> {
        None
    }

    /// Reject array traversal because the admitted normal fixtures contain none.
    fn array_item(&self, _: Self::Node, _: usize) -> Option<Self::Node> {
        None
    }
}

#[derive(Default)]
struct PublicEffects {
    trace: Mutex<Vec<String>>,
}

impl AdExposureEffects for PublicEffects {
    /// Return one inert supporter projection if optional authentication requests it.
    fn supporter<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AdExposureSupporter, ()>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("supporter:{subject}"));
        ready(Ok(AdExposureSupporter {
            active: false,
            ads_enabled: false,
        }))
    }

    /// Return one inert exposure after the existing placement validation.
    fn issue<'effect>(
        &'effect self,
        placement_key: &'effect str,
    ) -> impl Future<Output = Result<AdExposure, ()>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("issue:{placement_key}"));
        ready(Ok(AdExposure {
            creative: Some(AdCampaignCreative {
                advertiser_name: "Island Coffee".into(),
                body: "Open early".into(),
                campaign_id: "campaign-1".into(),
                headline: "Coffee nearby".into(),
                placement_key: placement_key.into(),
                target_url: "https://example.invalid/menu".into(),
            }),
            expires_at: Some("2027-01-20T12:00:00.000Z".into()),
            token: Some("token-1".into()),
        }))
    }
}

impl AdMutationEffects for PublicEffects {
    /// Return one inert supporter projection if optional authentication requests it.
    fn supporter<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AdExposureSupporter, ()>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("supporter:{subject}"));
        ready(Ok(AdExposureSupporter {
            active: false,
            ads_enabled: false,
        }))
    }

    /// Observe the validated measurement without external persistence.
    fn claim<'effect>(
        &'effect self,
        token: &'effect str,
        event: ForwardedAdMeasurementEvent,
    ) -> impl Future<Output = Result<(), ()>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("claim:{token}:{}", event.admitted_as().as_str()));
        ready(Ok(()))
    }

    /// Return one inert destination after the existing click validation.
    fn resolve_click<'effect>(
        &'effect self,
        campaign_id: &'effect str,
        token: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, ()>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("click:{campaign_id}:{token}"));
        ready(Ok(Some("https://example.invalid/menu".into())))
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// Return one validated owner fixture through the existing authentication boundary.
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

/// Obtain one verified owner without constructing private authentication fields.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "HEAD",
            request_url: "https://ferry.fyi/api/admin/ads",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("owner fixture did not produce a verified user")
    };
    user
}

#[derive(Default)]
struct AdminEffects {
    trace: Mutex<Vec<&'static str>>,
}

impl OwnerIdentityEffects for AdminEffects {
    type Error = ();

    /// Freeze the owner cache clock for one inert request.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return the configured owner identity for the verified access token.
    fn user_info<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("owner");
        ready(Ok(OwnerIdentity {
            email: Some("ANSTOSA@gmail.com".into()),
            subject: "auth0|owner".into(),
        }))
    }

    /// Keep the compatibility identity path unreachable for token-bound proof.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for AdminEffects {
    /// Reject confirmation because this terminal admits only the configuration read.
    fn timing_safe_equal(&self, _: &[u8], _: &[u8]) -> bool {
        panic!("unexpected confirmation comparison")
    }
}

impl AdminAdConfigurationEffects for AdminEffects {
    type ReadError = ();

    /// Reject placement validation because this terminal admits only the read.
    fn is_safe_placement_key(&self, _: &str) -> bool {
        panic!("unexpected placement validation")
    }

    /// Return one inert current configuration after owner authorization.
    fn get_admin_ads(
        &self,
    ) -> impl Future<Output = Result<AdConfiguration, Self::ReadError>> + Send {
        self.trace.lock().unwrap().push("read");
        ready(Ok(AdConfiguration {
            ads_enabled: true,
            placements: Vec::new(),
        }))
    }

    /// Reject global writes because this terminal exposes no configuration mutation.
    fn set_ads_enabled(
        &self,
        _: AdminAdConfigurationObject,
    ) -> impl Future<Output = Result<AdConfiguration, AdminAdConfigurationMutationFailure>> + Send
    {
        ready(Err(AdminAdConfigurationMutationFailure::NonError))
    }

    /// Reject placement writes because this terminal exposes no configuration mutation.
    fn save_ad_placement<'effect>(
        &'effect self,
        _: &'effect str,
        _: AdminAdConfigurationObject,
    ) -> impl Future<Output = Result<AdConfiguration, AdminAdConfigurationMutationFailure>>
    + Send
    + 'effect {
        ready(Err(AdminAdConfigurationMutationFailure::NonError))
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

    /// Retain the final status or inject one output-only failure.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        // fail before recording any physical response operation
        if self.fail_status {
            return Err("sink failure");
        }
        self.statuses.push(status);
        Ok(())
    }

    /// Retain only typed set-header ownership.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.headers.push(name);
        Ok(())
    }

    /// Retain only typed append-header ownership.
    fn append(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.headers.push(name);
        Ok(())
    }

    /// Accept existing Vary ownership without formatting a header.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept existing removal ownership without a physical response.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Copy the final representation instead of transmitting it.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// Poll one deliberately bounded in-memory application graph.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit only bounded yields from existing promise observation
    for _ in 0..128 {
        // stop when the selected inert owner completes
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("ordinary ads terminal fixture remained pending")
}

/// Execute one anonymous public terminal fixture without constructing owner identity context.
fn execute_public<'request>(
    dispatch: OrdinaryParsedDispatch<'request, usize>,
    graph: &Graph<'_>,
    public_effects: &PublicEffects,
    sink: &mut Sink,
) -> (
    Result<Option<OrdinaryParsedDispatch<'request, usize>>, OrdinaryTerminalError<&'static str>>,
    usize,
) {
    let auth = AuthDecision::Anonymous;
    let mut status_calls = 0;
    let mut status = || {
        status_calls += 1;
        STATUS
    };
    let result = settle(execute_ordinary_public_ads_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        graph,
        OrdinaryPublicAdsPorts {
            auth: AdExposureAuth::Decision(&auth),
            origin: AdExposureOrigin {
                configured_origins: &[],
                origin: None,
                production: true,
                request_origin: "https://ferry.fyi",
            },
            exposure_effects: public_effects,
            mutation_effects: public_effects,
            status: &mut status,
        },
        Freshness::default(),
        sink,
    ));
    (result, status_calls)
}

/// Execute one separately authenticated owner configuration fixture.
fn execute_admin<'request>(
    dispatch: OrdinaryParsedDispatch<'request, usize>,
    admin_effects: &AdminEffects,
    sink: &mut Sink,
) -> (
    Result<Option<OrdinaryParsedDispatch<'request, usize>>, OrdinaryTerminalError<&'static str>>,
    usize,
) {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status_calls = 0;
    let mut status = || {
        status_calls += 1;
        STATUS
    };
    let result = settle(execute_ordinary_admin_ad_configuration_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAdminAdConfigurationTerminalPorts {
            authorizer: &authorizer,
            user: &user,
            effects: admin_effects,
            status: &mut status,
        },
        Freshness::default(),
        sink,
    ));
    (result, status_calls)
}

/// Exposure dispatch invokes only the existing exposure owner and writes once.
#[test]
fn exposure_owner_writes_exact_response() {
    let graph = Graph(&[
        Item::Object(&[("placementKey", 1)]),
        Item::String("schedule--3--7"),
    ]);
    let public_effects = PublicEffects::default();
    let mut sink = Sink::default();
    let (remaining, status_calls) = execute_public(
        parsed(
            "POST",
            "/api/ads/exposures",
            Some(br#"{"placementKey":"schedule--3--7"}"#),
        ),
        &graph,
        &public_effects,
        &mut sink,
    );

    assert!(remaining.unwrap().is_none());
    assert_eq!(status_calls, 1);
    assert_eq!(
        public_effects.trace.lock().unwrap().as_slice(),
        ["issue:schedule--3--7"]
    );
    assert_eq!(sink.statuses, [200]);
    assert!(String::from_utf8_lossy(sink.bodies[0].as_deref().unwrap()).contains("token-1"));
}

/// Measurement dispatch invokes only the existing claim owner and preserves the bodyless 204.
#[test]
fn measure_owner_writes_bodyless_response() {
    let graph = Graph(&[
        Item::Object(&[("event", 1), ("token", 2)]),
        Item::String("viewable"),
        Item::String("token-2"),
    ]);
    let public_effects = PublicEffects::default();
    let mut sink = Sink::default();
    let (remaining, status_calls) = execute_public(
        parsed(
            "POST",
            "/api/ads/measure",
            Some(br#"{"event":"viewable","token":"token-2"}"#),
        ),
        &graph,
        &public_effects,
        &mut sink,
    );

    assert!(remaining.unwrap().is_none());
    assert_eq!(status_calls, 0);
    assert_eq!(
        public_effects.trace.lock().unwrap().as_slice(),
        ["claim:token-2:viewable"]
    );
    assert_eq!(sink.statuses, [204]);
    assert_eq!(sink.bodies, [None]);
}

/// Click dispatch invokes only the existing destination owner and writes its response.
#[test]
fn click_owner_writes_destination_response() {
    let graph = Graph(&[
        Item::Object(&[("campaignId", 1), ("token", 2)]),
        Item::String("campaign-2"),
        Item::String("token-3"),
    ]);
    let public_effects = PublicEffects::default();
    let mut sink = Sink::default();
    let (remaining, status_calls) = execute_public(
        parsed(
            "POST",
            "/api/ads/click",
            Some(br#"{"campaignId":"campaign-2","token":"token-3"}"#),
        ),
        &graph,
        &public_effects,
        &mut sink,
    );

    assert!(remaining.unwrap().is_none());
    assert_eq!(status_calls, 1);
    assert_eq!(
        public_effects.trace.lock().unwrap().as_slice(),
        ["click:campaign-2:token-3"]
    );
    assert_eq!(sink.statuses, [200]);
    assert!(
        String::from_utf8_lossy(sink.bodies[0].as_deref().unwrap())
            .contains("https://example.invalid/menu")
    );
}

/// Owner configuration HEAD retains authorization and suppresses only transmitted bytes.
#[test]
fn admin_configuration_head_writes_authorized_read() {
    let admin_effects = AdminEffects::default();
    let mut sink = Sink::default();
    let (remaining, status_calls) = execute_admin(
        parsed("HEAD", "/api/admin/ads", None),
        &admin_effects,
        &mut sink,
    );

    assert!(remaining.unwrap().is_none());
    assert_eq!(status_calls, 1);
    assert_eq!(
        admin_effects.trace.lock().unwrap().as_slice(),
        ["owner", "read"]
    );
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies, [None]);
}

/// An unrelated admitted request retains its exact owner without effects or output.
#[test]
fn unrelated_admitted_request_is_preserved() {
    let graph = Graph(&[]);
    let public_effects = PublicEffects::default();
    let mut sink = Sink::default();
    let (remaining, status_calls) = execute_public(
        parsed("GET", "/api/vessels", None),
        &graph,
        &public_effects,
        &mut sink,
    );
    let Some(OrdinaryParsedDispatch::Admitted(request)) = remaining.unwrap() else {
        panic!("unrelated admitted request changed ownership")
    };

    assert_eq!(request.ingress().request().target, "/api/vessels");
    assert_eq!(status_calls, 0);
    assert!(public_effects.trace.lock().unwrap().is_empty());
    assert!(sink.statuses.is_empty());
}

/// A held preflight retains the parser-owned variant without route effects or output.
#[test]
fn held_preflight_is_preserved() {
    let graph = Graph(&[]);
    let public_effects = PublicEffects::default();
    let mut sink = Sink::default();
    let (remaining, status_calls) = execute_public(
        parsed("OPTIONS", "/api/ads/exposures", None),
        &graph,
        &public_effects,
        &mut sink,
    );

    assert!(matches!(
        remaining.unwrap(),
        Some(OrdinaryParsedDispatch::PreflightHeld { .. })
    ));
    assert_eq!(status_calls, 0);
    assert!(public_effects.trace.lock().unwrap().is_empty());
    assert!(sink.statuses.is_empty());
}

/// A held sink refusal returns through the common output error without route fallback.
#[test]
fn sink_error_is_typed() {
    let graph = Graph(&[
        Item::Object(&[("placementKey", 1)]),
        Item::String("schedule--3--7"),
    ]);
    let public_effects = PublicEffects::default();
    let mut sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let (result, status_calls) = execute_public(
        parsed(
            "POST",
            "/api/ads/exposures",
            Some(br#"{"placementKey":"schedule--3--7"}"#),
        ),
        &graph,
        &public_effects,
        &mut sink,
    );
    let error = match result {
        Ok(_) => panic!("sink refusal unexpectedly succeeded"),
        Err(error) => error,
    };

    assert!(matches!(
        error,
        OrdinaryTerminalError::Output("sink failure")
    ));
    assert_eq!(status_calls, 1);
    assert_eq!(
        public_effects.trace.lock().unwrap().as_slice(),
        ["issue:schedule--3--7"]
    );
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}
