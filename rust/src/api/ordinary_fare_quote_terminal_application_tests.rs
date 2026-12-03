use std::{
    future::Future,
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use super::*;
use crate::{
    api::{
        fares::{
            FareCatalogProviderOutcome, FareCatalogResult, FareProviderUnavailableReason,
            FareQuoteCandidate, FareQuoteProviderOutcome, PublicFareCatalogOutcome,
        },
        public_fare_catalog_service::{PublicFareDiagnostic, StartedPublicFareRead},
        public_fare_route::PublicFareRoute,
        public_fare_task_owner::PublicFareTaskSpawner,
    },
    contract::{FareQuote, FareQuoteRequest, FareTripRequest, WsfStatus},
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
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

const BODY: &[u8] = b"{\"fixture\":true}";
const PARTITION_DIGEST: [u8; 6] = [0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc];
const TRUSTED_ORIGINS: &[&str] = &["https://ferry.fyi"];

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because fixture bodies use identity transfer.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected fare terminal codec")
    }

    /// reject codec completion because fixture bodies use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected fare terminal codec completion")
    }
}

struct Parser {
    root: usize,
}

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = usize;

    /// return one stable node identity after observing the framed bytes.
    fn decode(&mut self, bytes: &[u8]) -> Result<usize, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(self.root)
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = usize;

    /// reject parsing because the preflight fixture is bodyless.
    fn decode(&mut self, _: &[u8]) -> Result<usize, OrdinaryJsonDecodeFailure> {
        panic!("unexpected fare preflight parsing")
    }
}

#[derive(Default)]
struct Sink {
    appended: Vec<BufferedHeaderName>,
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

    /// retain typed append-header ownership without formatting a header.
    fn append(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.appended.push(name);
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

    /// copy test-only representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// admit one decoded fare-shaped body through actual framing and ordinary policy.
fn body_dispatch(
    method: &'static str,
    target: &'static str,
    root: usize,
) -> OrdinaryParsedDispatch<'static, usize> {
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
        panic!("fare terminal body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("fare terminal framing failed"));
    let decoded = representation
        .decode(&mut Parser { root })
        .unwrap_or_else(|_| panic!("fare terminal parsing failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.88").unwrap(),
                now_ms: 1_000,
                partition_digest: [8, 8, 8, 8, 8, 8],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// admit one bodyless fare preflight through actual ordinary policy.
fn preflight_dispatch() -> OrdinaryParsedDispatch<'static, usize> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method: "OPTIONS",
        target: "/api/fares/quote",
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
        panic!("fare preflight body was not complete")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("fare preflight parser fallthrough failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: Some("https://ferry.fyi"),
                requested_method: Some("POST"),
                requested_headers: None,
                trusted_origins: TRUSTED_ORIGINS,
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.89").unwrap(),
                now_ms: 1_000,
                partition_digest: [8, 9, 8, 9, 8, 9],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("fare preflight admission sampled status"),
        )
        .unwrap()
}

/// one decoded JSON graph with stable numeric node identity.
enum Item<'value> {
    Number(f64),
    String(&'value str),
    Array(&'value [usize]),
    Object(&'value [(&'value str, usize)]),
}

struct Graph<'value>(&'value [Item<'value>]);

impl Json for Graph<'_> {
    type Node = usize;

    /// classify one already-decoded body node.
    fn kind(&self, node: usize) -> Kind<'_> {
        match self.0[node] {
            Item::Number(value) => Kind::Number(value),
            Item::String(value) => Kind::String(value),
            Item::Array(_) => Kind::Array,
            Item::Object(_) => Kind::Object,
        }
    }

    /// read one own object field without prototype traversal.
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        match self.0[node] {
            Item::Object(fields) => fields
                .iter()
                .find_map(|(field, value)| (*field == name).then_some(*value)),
            Item::Number(_) | Item::String(_) | Item::Array(_) => None,
        }
    }

    /// return a length only for dense arrays.
    fn array_len(&self, node: usize) -> Option<usize> {
        match self.0[node] {
            Item::Array(items) => Some(items.len()),
            Item::Number(_) | Item::String(_) | Item::Object(_) => None,
        }
    }

    /// return one dense array element in its source position.
    fn array_item(&self, node: usize, index: usize) -> Option<usize> {
        match self.0[node] {
            Item::Array(items) => items.get(index).copied(),
            Item::Number(_) | Item::String(_) | Item::Object(_) => None,
        }
    }
}

/// retain one inert effect result for a poll before settlement.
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
        // preserve one held cache or provider observation before settlement
        if !self.yielded {
            self.yielded = true;
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        Poll::Ready(self.value.take().expect("held result already consumed"))
    }
}

struct Read<T> {
    label: &'static str,
    result: Result<T, &'static str>,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl<T: Send + Unpin> StartedPublicFareRead for Read<T> {
    type Error = &'static str;
    type Output = T;

    /// observe the already-started inert result through one held poll.
    fn settle(self) -> impl Future<Output = Result<T, &'static str>> + Send {
        self.trace.lock().unwrap().push(self.label);
        HeldOnce::new(self.result)
    }
}

struct Effects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl Effects {
    /// construct one controlled held read over the shared trace.
    fn held<T>(&self, label: &'static str, result: T) -> Read<T> {
        Read {
            label,
            result: Ok(result),
            trace: Arc::clone(&self.trace),
        }
    }
}

impl PublicFareTaskSpawner for Effects {
    /// reject detached work because this fixture never has a warm cache value.
    fn spawn_public_fare_task(&self, _: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        panic!("unexpected fare background task")
    }
}

impl PublicFareQueryEffects for Effects {
    type Error = &'static str;
    type CatalogRead = Read<Option<FareCatalogResult>>;
    type CatalogProviderRead = Read<FareCatalogProviderOutcome>;
    type QuoteRead = Read<Vec<FareQuoteCandidate>>;
    type QuoteProviderRead = Read<FareQuoteProviderOutcome>;
    type SaveRead = Read<()>;

    /// reject clocks because no cached candidate exists.
    fn now_millis(&self) -> u64 {
        panic!("unexpected fare clock")
    }

    /// reject catalog reads outside the quote path.
    fn find_catalog(&self, _: &FareTripRequest) -> Self::CatalogRead {
        panic!("unexpected catalog read")
    }

    /// reject catalog warming outside the quote path.
    fn warm_catalog_in_background(&self, _: FareTripRequest) {
        panic!("unexpected catalog warm")
    }

    /// reject catalog providers outside the quote path.
    fn fetch_catalog(&self, _: &FareTripRequest) -> Self::CatalogProviderRead {
        panic!("unexpected catalog provider")
    }

    /// reject catalog persistence outside the quote path.
    fn save_catalog(&self, _: &PublicFareCatalogOutcome) -> Self::SaveRead {
        panic!("unexpected catalog save")
    }

    /// start one empty exact quote-cache read.
    fn find_quote_candidates(&self, _: &FareQuoteRequest) -> Self::QuoteRead {
        self.trace.lock().unwrap().push("quote:start");
        self.held("quote:settle", Vec::new())
    }

    /// reject warming because no cached candidate exists.
    fn warm_quote_in_background(&self, _: FareQuoteRequest) {
        panic!("unexpected quote warm")
    }

    /// return only a typed policy-unavailable result without provider traffic.
    fn fetch_quote(&self, _: &FareQuoteRequest) -> Self::QuoteProviderRead {
        self.trace.lock().unwrap().push("provider:start");
        self.held(
            "provider:settle",
            FareQuoteProviderOutcome::Unavailable(FareProviderUnavailableReason::Policy),
        )
    }

    /// reject persistence because unavailable outcomes are not cacheable.
    fn save_quote(&self, _: &FareQuote) -> Self::SaveRead {
        panic!("unexpected quote save")
    }

    /// reject catalog enrichment diagnostics outside the catalog path.
    fn warn_default_rate_failure(&self, _: PublicFareDiagnostic) {
        panic!("unexpected default-rate diagnostic")
    }
}

struct Status {
    calls: usize,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl PublicFareRouteStatusPort for Status {
    /// record one final WSF status sample after the held effects settle.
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

/// poll one source-only future with bounded held-effect progress.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit deliberate cache and provider yields without an executor
    for _ in 0..128 {
        // return the first controlled terminal value
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("bounded fare terminal fixture remained pending")
}

/// build the exact decoded quote graph used by the existing business owner.
fn quote_graph() -> Graph<'static> {
    Graph(&[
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
    ])
}

/// exact admitted quote runs held business effects and writes through the shared sink.
#[test]
fn admitted_quote_executes_existing_owner_and_writes() {
    let graph = quote_graph();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Arc::new(Effects {
        trace: Arc::clone(&trace),
    });
    let owner = PublicFareRoute::default();
    let mut status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_fare_quote_terminal(
        body_dispatch("POST", "/api/fares/quote", 0),
        OrdinaryRuntimeEnvironment::Production,
        PublicNonWsfDispatchInput::without_query(),
        &graph,
        OrdinaryFareQuotePorts {
            owner: &owner,
            effects,
            trusted_partition: IpPartition::from_trusted_text("192.0.2.88").unwrap(),
            partition_digest: PARTITION_DIGEST,
            now_ms: 1_000,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(
        *trace.lock().unwrap(),
        [
            "quote:start",
            "quote:settle",
            "provider:start",
            "provider:settle",
            "status"
        ]
    );
    assert_eq!(status.calls, 1);
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies.len(), 1);
    assert!(sink.bodies[0].is_some());
    assert!(sink.set.contains(&BufferedHeaderName::ContentType));
    assert!(sink.appended.contains(&BufferedHeaderName::RateLimit));
}

/// unrelated admitted input retains its decoded body without effects or output.
#[test]
fn unrelated_admitted_dispatch_remains_owned() {
    let graph = quote_graph();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Arc::new(Effects {
        trace: Arc::clone(&trace),
    });
    let owner = PublicFareRoute::default();
    let mut status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_fare_quote_terminal(
        body_dispatch("POST", "/api/ads/exposures", 0),
        OrdinaryRuntimeEnvironment::Production,
        PublicNonWsfDispatchInput::without_query(),
        &graph,
        OrdinaryFareQuotePorts {
            owner: &owner,
            effects,
            trusted_partition: IpPartition::from_trusted_text("192.0.2.88").unwrap(),
            partition_digest: PARTITION_DIGEST,
            now_ms: 1_000,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap()
    .expect("unrelated fare dispatch lost its owner");
    let OrdinaryParsedDispatch::Admitted(request) = remaining else {
        panic!("unrelated fare dispatch changed ownership")
    };
    assert_eq!(request.ingress().request().target, "/api/ads/exposures");
    assert_eq!(request.body(), Some(&0));
    assert!(trace.lock().unwrap().is_empty());
    assert_eq!(status.calls, 0);
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}

/// held fare preflight ownership crosses without effects or output.
#[test]
fn preflight_dispatch_remains_held() {
    let graph = quote_graph();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Arc::new(Effects {
        trace: Arc::clone(&trace),
    });
    let owner = PublicFareRoute::default();
    let mut status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_fare_quote_terminal(
        preflight_dispatch(),
        OrdinaryRuntimeEnvironment::Production,
        PublicNonWsfDispatchInput::without_query(),
        &graph,
        OrdinaryFareQuotePorts {
            owner: &owner,
            effects,
            trusted_partition: IpPartition::from_trusted_text("192.0.2.89").unwrap(),
            partition_digest: PARTITION_DIGEST,
            now_ms: 1_000,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(
        remaining,
        Some(OrdinaryParsedDispatch::PreflightHeld { .. })
    ));
    assert!(trace.lock().unwrap().is_empty());
    assert_eq!(status.calls, 0);
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}
