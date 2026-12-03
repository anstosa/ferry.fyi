use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use crate::{
    api::{
        ad_exposure_route::{AdExposure, AdExposureSupporter},
        ad_mutation_route::ForwardedAdMeasurementEvent,
        admin_ad_configuration_routes::{
            AdminAdConfigurationMutationFailure, AdminAdConfigurationObject,
        },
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
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        freshness::Freshness,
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

use super::*;

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because every fixture body is identity encoded.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected identity codec")
    }

    /// Reject codec completion because identity bodies bypass a decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected identity codec")
    }
}

struct Parser {
    root: usize,
}

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = usize;

    /// Return one stable decoded root after the bounded parser owns complete bytes.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        Ok(self.root)
    }
}

/// Complete ordinary framing and admission for one real registered ads request.
fn admitted<'request>(
    method: &'request str,
    target: &'request str,
    body: Option<&[u8]>,
) -> BoundOrdinaryApplicationRequest<'request, usize> {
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
                .unwrap_or_else(|_| panic!("ordinary ads body framing failed"))
        }
        _ => panic!("ordinary ads body was not admitted"),
    };
    let decoded = representation
        .decode(&mut Parser { root: 0 })
        .unwrap_or_else(|_| panic!("ordinary ads body decoding failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.44").unwrap(),
                now_ms: 1_000,
                partition_digest: [1, 2, 3, 4, 5, 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("ordinary ads request did not reach the application")
    };
    request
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

    /// Read one own field without prototype traversal.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match self.0[node] {
            Item::Object(fields) => fields
                .iter()
                .find_map(|(field, value)| (*field == name).then_some(*value)),
            Item::String(_) => None,
        }
    }

    /// Reject arrays because these normal fixtures contain none.
    fn array_len(&self, _: Self::Node) -> Option<usize> {
        None
    }

    /// Reject array traversal because these normal fixtures contain none.
    fn array_item(&self, _: Self::Node, _: usize) -> Option<Self::Node> {
        None
    }
}

#[derive(Default)]
struct PublicEffects {
    trace: Mutex<Vec<String>>,
}

impl AdExposureEffects for PublicEffects {
    /// Retain supporter reads only when the existing optional-auth owner requests one.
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

    /// Return one inert issued exposure for the already-validated placement.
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
    /// Retain supporter reads only when the existing optional-auth owner requests one.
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

    /// Record the exact event admitted by the existing mutation owner.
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

    /// Return one inert persisted click destination after existing validation.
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

/// Poll one source-only future whose inert effects settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("ordinary ads fixture remained pending"),
    }
}

/// Construct the source origin inputs without applying policy in the application layer.
fn origin(value: Option<&str>) -> AdExposureOrigin<'_> {
    AdExposureOrigin {
        configured_origins: &[],
        origin: value,
        production: true,
        request_origin: "https://ferry.fyi",
    }
}

/// Execute one anonymous public ads request through the admitted application boundary.
fn execute_public<'request>(
    request: BoundOrdinaryApplicationRequest<'request, usize>,
    graph: &Graph<'_>,
    origin: AdExposureOrigin<'_>,
    effects: &PublicEffects,
) -> OrdinaryPublicAdsApplication<'request, usize> {
    let auth = AuthDecision::Anonymous;
    let mut status = || STATUS;
    settle(execute_ordinary_public_ads(
        request,
        OrdinaryRuntimeEnvironment::Production,
        graph,
        OrdinaryPublicAdsPorts {
            auth: AdExposureAuth::Decision(&auth),
            origin,
            exposure_effects: effects,
            mutation_effects: effects,
            status: &mut status,
        },
    ))
    .expect("ordinary public ads wire")
}

/// Exposure issuance reaches its actual owner and preserves outer no-store POST fields.
#[test]
fn admitted_exposure_executes_actual_owner() {
    let graph = Graph(&[
        Item::Object(&[("placementKey", 1)]),
        Item::String("schedule--3--7"),
    ]);
    let effects = PublicEffects::default();
    let OrdinaryPublicAdsApplication::Response(response) = execute_public(
        admitted(
            "POST",
            "/api/ads/exposures",
            Some(br#"{"placementKey":"schedule--3--7"}"#),
        ),
        &graph,
        origin(None),
        &effects,
    ) else {
        panic!("exposure route was not selected")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert!(response.rate.is_some());
    assert!(String::from_utf8_lossy(response.representation().unwrap()).contains("token-1"));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["issue:schedule--3--7"]
    );
}

/// Measurement keeps token and event validation in the actual body owner before claiming.
#[test]
fn admitted_measure_executes_bodyless_claim() {
    let graph = Graph(&[
        Item::Object(&[("event", 1), ("token", 2)]),
        Item::String("viewable"),
        Item::String("token-2"),
    ]);
    let effects = PublicEffects::default();
    let OrdinaryPublicAdsApplication::Response(response) = execute_public(
        admitted(
            "POST",
            "/api/ads/measure",
            Some(br#"{"event":"viewable","token":"token-2"}"#),
        ),
        &graph,
        origin(None),
        &effects,
    ) else {
        panic!("measure route was not selected")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 204);
    assert!(plan.buffered.body.is_none());
    assert!(plan.content_type.is_none());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["claim:token-2:viewable"]
    );
}

/// Click resolution preserves the validated campaign and token passed to the real owner.
#[test]
fn admitted_click_executes_destination_owner() {
    let graph = Graph(&[
        Item::Object(&[("campaignId", 1), ("token", 2)]),
        Item::String("campaign-2"),
        Item::String("token-3"),
    ]);
    let effects = PublicEffects::default();
    let OrdinaryPublicAdsApplication::Response(response) = execute_public(
        admitted(
            "POST",
            "/api/ads/click",
            Some(br#"{"campaignId":"campaign-2","token":"token-3"}"#),
        ),
        &graph,
        origin(None),
        &effects,
    ) else {
        panic!("click route was not selected")
    };
    assert!(
        String::from_utf8_lossy(response.representation().unwrap())
            .contains("https://example.invalid/menu")
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["click:campaign-2:token-3"]
    );
}

/// Origin refusal stays inside the existing route owner and precedes all business effects.
#[test]
fn untrusted_origin_stops_before_measurement_effects() {
    let graph = Graph(&[
        Item::Object(&[("event", 1), ("token", 2)]),
        Item::String("served"),
        Item::String("token-4"),
    ]);
    let effects = PublicEffects::default();
    let OrdinaryPublicAdsApplication::Response(response) = execute_public(
        admitted(
            "POST",
            "/api/ads/measure",
            Some(br#"{"event":"served","token":"token-4"}"#),
        ),
        &graph,
        origin(Some("https://other.invalid")),
        &effects,
    ) else {
        panic!("measure route was not selected")
    };
    assert_eq!(response.plan(Freshness::default()).buffered.status, 403);
    assert!(effects.trace.lock().unwrap().is_empty());
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// Return one validated user supplied by the existing authentication boundary.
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

/// Obtain one verified user without minting private application-auth fields.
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

    /// Freeze the owner-cache clock for one inert request.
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
    /// Reject confirmation use because this application exposes only a read.
    fn timing_safe_equal(&self, _: &[u8], _: &[u8]) -> bool {
        panic!("unexpected confirmation comparison")
    }
}

impl AdminAdConfigurationEffects for AdminEffects {
    type ReadError = ();

    /// Reject placement validation because this application exposes only a read.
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

    /// Reject global writes because this application exposes only a read.
    fn set_ads_enabled(
        &self,
        _: AdminAdConfigurationObject,
    ) -> impl Future<Output = Result<AdConfiguration, AdminAdConfigurationMutationFailure>> + Send
    {
        ready(Err(AdminAdConfigurationMutationFailure::NonError))
    }

    /// Reject placement writes because this application exposes only a read.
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

/// Owner configuration HEAD uses existing authorization and exact read sender semantics.
#[test]
fn admitted_admin_configuration_head_executes_owner_read() {
    let request = admitted("HEAD", "/api/admin/ads", None);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let effects = AdminEffects::default();
    let mut status = || STATUS;
    let OrdinaryAdminAdConfigurationApplication::Response(response) =
        settle(execute_ordinary_admin_ad_configuration_read(
            request,
            OrdinaryRuntimeEnvironment::Production,
            &authorizer,
            &user,
            &effects,
            &mut status,
        ))
        .expect("ordinary admin ads wire")
    else {
        panic!("admin configuration route was not selected")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 200);
    assert!(plan.buffered.body.is_none());
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert!(response.representation().starts_with(b"{\"wsfStatus\":"));
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["owner", "read"]);
}
