use std::{
    future::{Future, ready},
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use crate::{
    api::{
        fares::{
            FareCatalogProviderOutcome, FareCatalogResult, FareProviderUnavailableReason,
            FareQuoteCandidate, FareQuoteProviderOutcome, PublicFareCatalogOutcome,
        },
        public_fare_catalog_service::{PublicFareDiagnostic, StartedPublicFareRead},
        public_fare_task_owner::PublicFareTaskSpawner,
    },
    contract::{FareQuote, FareQuoteRequest, FareTripRequest, WsfStatus},
    http::{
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
            BoundOrdinaryApplicationRequest, OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder,
            OrdinaryJsonDecodeFailure, OrdinaryParsedDispatch, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

use super::*;

const BODY: &[u8] = b"{\"fixture\":true}";
const PARTITION_DIGEST: [u8; 6] = [0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc];

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Identity bodies never construct a content codec.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected identity codec")
    }

    /// Identity bodies finish through their bounded representation.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected identity codec")
    }
}

struct Parser {
    root: usize,
}

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = usize;

    /// Return one stable node identity after observing the actual framed bytes.
    fn decode(&mut self, bytes: &[u8]) -> Result<usize, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(self.root)
    }
}

/// Obtain one real admitted ordinary request with a typed decoded body root.
fn admitted<'request>(
    method: &'request str,
    target: &'request str,
    root: usize,
) -> BoundOrdinaryApplicationRequest<'request, usize> {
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
        panic!("ordinary body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("ordinary body framing failed"));
    let decoded = representation
        .decode(&mut Parser { root })
        .unwrap_or_else(|_| panic!("ordinary body decoding failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
                now_ms: 1_000,
                partition_digest: [0; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("ordinary request did not reach the application")
    };
    request
}

/// One decoded JSON graph with stable numeric node identity.
enum Item<'value> {
    Null,
    Number(f64),
    String(&'value str),
    Array(&'value [usize]),
    Object(&'value [(&'value str, usize)]),
}

struct Graph<'value>(&'value [Item<'value>]);

impl Json for Graph<'_> {
    type Node = usize;

    /// Classify one already-decoded body node.
    fn kind(&self, node: usize) -> Kind<'_> {
        match self.0[node] {
            Item::Null => Kind::Null,
            Item::Number(value) => Kind::Number(value),
            Item::String(value) => Kind::String(value),
            Item::Array(_) => Kind::Array,
            Item::Object(_) => Kind::Object,
        }
    }

    /// Read one own object field without prototype traversal.
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        match self.0[node] {
            Item::Object(fields) => fields
                .iter()
                .find_map(|(field, value)| (*field == name).then_some(*value)),
            _ => None,
        }
    }

    /// Return a length only for dense arrays.
    fn array_len(&self, node: usize) -> Option<usize> {
        match self.0[node] {
            Item::Array(items) => Some(items.len()),
            _ => None,
        }
    }

    /// Return one dense array element in its source position.
    fn array_item(&self, node: usize, index: usize) -> Option<usize> {
        match self.0[node] {
            Item::Array(items) => items.get(index).copied(),
            _ => None,
        }
    }
}

/// One immediately settling source operation with ordered lifecycle evidence.
struct Ready<T> {
    label: &'static str,
    result: Result<T, &'static str>,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl<T: Send> StartedPublicFareRead for Ready<T> {
    type Error = &'static str;
    type Output = T;

    /// Observe the already-started result without changing its source identity.
    fn settle(self) -> impl Future<Output = Result<T, &'static str>> + Send {
        self.trace.lock().unwrap().push(self.label);
        ready(self.result)
    }
}

struct Effects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl Effects {
    /// Return one controlled ready operation over the shared trace.
    fn ready<T>(&self, label: &'static str, result: T) -> Ready<T> {
        Ready {
            label,
            result: Ok(result),
            trace: Arc::clone(&self.trace),
        }
    }
}

impl PublicFareTaskSpawner for Effects {
    /// Quote requests never start catalog default-rate work.
    fn spawn_public_fare_task(&self, _: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        panic!("unexpected default-rate task")
    }
}

impl PublicFareQueryEffects for Effects {
    type Error = &'static str;
    type CatalogRead = Ready<Option<FareCatalogResult>>;
    type CatalogProviderRead = Ready<FareCatalogProviderOutcome>;
    type QuoteRead = Ready<Vec<FareQuoteCandidate>>;
    type QuoteProviderRead = Ready<FareQuoteProviderOutcome>;
    type SaveRead = Ready<()>;

    /// Reject clocks because empty cache candidates do not need eligibility checks.
    fn now_millis(&self) -> u64 {
        panic!("unexpected fare clock")
    }

    /// Reject catalog reads outside the quote path.
    fn find_catalog(&self, _: &FareTripRequest) -> Self::CatalogRead {
        panic!("unexpected catalog read")
    }

    /// Reject catalog warming outside the quote path.
    fn warm_catalog_in_background(&self, _: FareTripRequest) {
        panic!("unexpected catalog warm")
    }

    /// Reject catalog providers outside the quote path.
    fn fetch_catalog(&self, _: &FareTripRequest) -> Self::CatalogProviderRead {
        panic!("unexpected catalog provider")
    }

    /// Reject catalog persistence outside the quote path.
    fn save_catalog(&self, _: &PublicFareCatalogOutcome) -> Self::SaveRead {
        panic!("unexpected catalog save")
    }

    /// Start one empty exact quote-cache read.
    fn find_quote_candidates(&self, _: &FareQuoteRequest) -> Self::QuoteRead {
        self.trace.lock().unwrap().push("quote:start");
        self.ready("quote:settle", Vec::new())
    }

    /// Reject warming because no cached candidate exists.
    fn warm_quote_in_background(&self, _: FareQuoteRequest) {
        panic!("unexpected quote warm")
    }

    /// Start one typed policy-unavailable provider result without network traffic.
    fn fetch_quote(&self, _: &FareQuoteRequest) -> Self::QuoteProviderRead {
        self.trace.lock().unwrap().push("provider:start");
        self.ready(
            "provider:settle",
            FareQuoteProviderOutcome::Unavailable(FareProviderUnavailableReason::Policy),
        )
    }

    /// Reject persistence because unavailable quote outcomes are not cacheable.
    fn save_quote(&self, _: &FareQuote) -> Self::SaveRead {
        panic!("unexpected quote save")
    }

    /// Reject catalog enrichment diagnostics outside the catalog path.
    fn warn_default_rate_failure(&self, _: PublicFareDiagnostic) {
        panic!("unexpected default-rate diagnostic")
    }
}

struct Status {
    calls: usize,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl PublicFareRouteStatusPort for Status {
    /// Record the final WSF status sample after quote effects settle.
    fn wsf_status(&mut self) -> WsfStatus {
        self.calls += 1;
        self.trace.lock().unwrap().push("status");
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// Poll one source-only future whose held effects settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit each deliberate JavaScript-promise observation yield
    for _ in 0..128 {
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("bounded quote fixture remained pending")
}

/// Execute one quote application with its held route effects.
fn quote<'request>(
    request: BoundOrdinaryApplicationRequest<'request, usize>,
    graph: &Graph<'_>,
    effects: Arc<Effects>,
    status: &mut Status,
) -> OrdinaryFareQuoteApplication<'request, usize> {
    let owner = PublicFareRoute::default();
    settle(execute_ordinary_fare_quote(
        request,
        OrdinaryRuntimeEnvironment::Production,
        PublicNonWsfDispatchInput::without_query(),
        graph,
        OrdinaryFareQuotePorts {
            owner: &owner,
            effects,
            trusted_partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
            partition_digest: PARTITION_DIGEST,
            now_ms: 1_000,
            status,
        },
    ))
    .expect("fare quote application wire")
}

/// Typed decoded roots reach the actual quote owner and retain all final POST policy.
#[test]
fn admitted_quote_executes_with_nested_headers_and_post_sender() {
    let graph = Graph(&[
        Item::Object(&[
            ("departingTerminalId", 1),
            ("arrivingTerminalId", 2),
            ("tripDate", 3),
            ("lineItems", 4),
        ]),
        Item::String("16"),
        Item::String("21"),
        Item::String("2027-01-20"),
        Item::Array(&[5]),
        Item::Object(&[("fareLineItemId", 6), ("quantity", 7)]),
        Item::Number(1.0),
        Item::Number(2.0),
    ]);
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Arc::new(Effects {
        trace: Arc::clone(&trace),
    });
    let mut status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let result = quote(
        admitted("POST", "/api/fares/quote", 0),
        &graph,
        effects,
        &mut status,
    );
    let OrdinaryFareQuoteApplication::Response(response) = result else {
        panic!("fare quote route missing")
    };
    let initial = response.plan(Freshness::default());
    let etag = initial
        .buffered
        .etag
        .as_deref()
        .expect("quote etag")
        .to_owned();
    let conditional = response.plan(Freshness {
        if_none_match: Some(&etag),
        ..Default::default()
    });

    assert_eq!(
        *trace.lock().unwrap(),
        [
            "quote:start",
            "quote:settle",
            "provider:start",
            "provider:settle",
            "status",
        ]
    );
    assert_eq!(status.calls, 1);
    assert_eq!(response.allow_origin, Some("*"));
    assert_eq!(response.vary_append, None);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    let rate = response.rate.as_ref().expect("fare rate headers");
    assert!(rate.rate_limit.contains("\"fares\""));
    assert!(rate.policy.contains("pk=:MTIzNDU2Nzg5YWJj:"));
    assert_eq!(conditional.buffered.status, 200);
    assert!(conditional.buffered.body.is_some());
    assert_eq!(
        conditional.content_type,
        Some("application/json; charset=utf-8")
    );
}

/// Invalid decoded shapes remain typed responses and start no provider effects.
#[test]
fn malformed_decoded_quote_stays_inside_existing_route_policy() {
    let graph = Graph(&[Item::Null]);
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Arc::new(Effects {
        trace: Arc::clone(&trace),
    });
    let mut status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let result = quote(
        admitted("POST", "/api/fares/quote", 0),
        &graph,
        effects,
        &mut status,
    );
    let OrdinaryFareQuoteApplication::Response(response) = result else {
        panic!("fare quote route missing")
    };
    let plan = response.plan(Freshness::default());

    assert_eq!(*trace.lock().unwrap(), ["status"]);
    assert_eq!(status.calls, 1);
    assert_eq!(plan.buffered.status, 200);
    assert!(plan.buffered.body.is_some());
    assert!(
        response
            .rate
            .as_ref()
            .expect("fare rate headers")
            .rate_limit
            .contains("\"fares\"")
    );
}

/// Unrelated admitted requests return with their typed body and effects untouched.
#[test]
fn unrelated_admitted_body_remains_owned() {
    let graph = Graph(&[Item::Null]);
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Arc::new(Effects {
        trace: Arc::clone(&trace),
    });
    let mut status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let result = quote(
        admitted("POST", "/api/ads/exposures", 0),
        &graph,
        effects,
        &mut status,
    );
    let OrdinaryFareQuoteApplication::Other(request) = result else {
        panic!("fare quote consumed an unrelated owner")
    };

    assert_eq!(request.ingress().request().target, "/api/ads/exposures");
    assert_eq!(request.body(), Some(&0));
    assert!(trace.lock().unwrap().is_empty());
    assert_eq!(status.calls, 0);
}
