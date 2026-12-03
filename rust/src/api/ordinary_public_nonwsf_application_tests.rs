use std::{
    future::{Future, ready},
    marker::PhantomData,
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use crate::{
    api::{
        fares::{
            FareCatalogProviderOutcome, FareCatalogResult, FareProviderUnavailableReason,
            FareQuoteCandidate, FareQuoteProviderOutcome, PublicFareCatalogOutcome,
        },
        public_content_read::StartedPublicRead,
        public_fare_catalog_service::{PublicFareDiagnostic, StartedPublicFareRead},
        public_fare_task_owner::PublicFareTaskSpawner,
        public_features::{FeatureFlagReadRequest, FeatureFlagRow},
    },
    contract::{FareQuote, FareQuoteRequest, FareTripRequest, WsfStatus},
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response::ContentLengthPlan,
        early_policy::PeerTransport,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            OrdinaryParsedDispatch, prepare_ordinary_request_body,
        },
    },
};

use super::*;

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Bodyless reads never need a codec.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec")
    }

    /// Bodyless reads never need codec completion.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Bodyless reads fall through the common parser.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected read parsing")
    }
}

/// Obtain one real admitted ordinary request without physical middleware effects.
fn admitted<'a>(method: &'a str, target: &'a str) -> BoundOrdinaryApplicationRequest<'a, ()> {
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("no codec") },
    ) else {
        panic!("read body ownership")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("read parser fallthrough"));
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
            || panic!("normal admission must not sample status"),
        )
        .unwrap()
    else {
        panic!("ordinary read admission")
    };
    request
}

/// Poll one fixture future whose held effect settles immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit the service's intentional JavaScript-promise observation yields
    for _ in 0..128 {
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("bounded fixture remained pending")
}

struct FareRead<T> {
    label: &'static str,
    result: Result<T, &'static str>,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl<T: Send> StartedPublicFareRead for FareRead<T> {
    type Error = &'static str;
    type Output = T;

    /// Settle one already-started inert fare result.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send {
        self.trace.lock().unwrap().push(self.label);
        ready(self.result)
    }
}

struct UnusedFareRead<T>(PhantomData<T>);

impl<T: Send> StartedPublicFareRead for UnusedFareRead<T> {
    type Error = &'static str;
    type Output = T;

    /// Reject every fare effect outside the catalog fixture path.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send {
        ready(Err("unexpected fare effect"))
    }
}

struct FareEffects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl PublicFareTaskSpawner for FareEffects {
    /// Reject enrichment tasks because an unavailable result has no default-rate key.
    fn spawn_public_fare_task(&self, _task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        panic!("unexpected fare enrichment task")
    }
}

impl PublicFareQueryEffects for FareEffects {
    type Error = &'static str;
    type CatalogRead = FareRead<Option<FareCatalogResult>>;
    type CatalogProviderRead = FareRead<FareCatalogProviderOutcome>;
    type QuoteRead = UnusedFareRead<Vec<FareQuoteCandidate>>;
    type QuoteProviderRead = UnusedFareRead<FareQuoteProviderOutcome>;
    type SaveRead = UnusedFareRead<()>;

    /// Reject clocks because an empty cache proceeds directly to the held provider.
    fn now_millis(&self) -> u64 {
        panic!("unexpected fare clock")
    }

    /// Start one inert cache miss under the actual service owner.
    fn find_catalog(&self, _request: &FareTripRequest) -> Self::CatalogRead {
        self.trace.lock().unwrap().push("catalog:start");
        FareRead {
            label: "catalog:settle",
            result: Ok(None),
            trace: Arc::clone(&self.trace),
        }
    }

    /// Reject warming because the cache fixture has no retained value.
    fn warm_catalog_in_background(&self, _request: FareTripRequest) {
        panic!("unexpected catalog warm")
    }

    /// Return one typed unavailable provider outcome without network traffic.
    fn fetch_catalog(&self, _request: &FareTripRequest) -> Self::CatalogProviderRead {
        self.trace.lock().unwrap().push("provider:start");
        FareRead {
            label: "provider:settle",
            result: Ok(FareCatalogProviderOutcome::Unavailable(
                FareProviderUnavailableReason::UpstreamUnavailable,
            )),
            trace: Arc::clone(&self.trace),
        }
    }

    /// Reject persistence because unavailable provider outcomes are not cacheable.
    fn save_catalog(&self, _outcome: &PublicFareCatalogOutcome) -> Self::SaveRead {
        panic!("unexpected catalog save")
    }

    /// Reject quote reads outside the catalog route.
    fn find_quote_candidates(&self, _request: &FareQuoteRequest) -> Self::QuoteRead {
        panic!("unexpected quote read")
    }

    /// Reject quote warming outside the catalog route.
    fn warm_quote_in_background(&self, _request: FareQuoteRequest) {
        panic!("unexpected quote warm")
    }

    /// Reject quote providers outside the catalog route.
    fn fetch_quote(&self, _request: &FareQuoteRequest) -> Self::QuoteProviderRead {
        panic!("unexpected quote provider")
    }

    /// Reject quote persistence outside the catalog route.
    fn save_quote(&self, _quote: &FareQuote) -> Self::SaveRead {
        panic!("unexpected quote save")
    }

    /// Reject diagnostics because no default-rate task can start.
    fn warn_default_rate_failure(&self, _diagnostic: PublicFareDiagnostic) {
        panic!("unexpected fare diagnostic")
    }
}

struct Status {
    calls: usize,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl PublicFareRouteStatusPort for Status {
    /// Sample final WSF status only after route effects settle.
    fn wsf_status(&mut self) -> WsfStatus {
        self.calls += 1;
        self.trace.lock().unwrap().push("status");
        status()
    }
}

struct StartedFeature(FeatureFlagRow);

impl StartedPublicRead for StartedFeature {
    type Output = FeatureFlagRow;
    type Error = ();

    /// Return one already-started inert feature row.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send {
        ready(Ok(self.0))
    }
}

struct FeatureEffects {
    reads: usize,
}

impl PublicFeatureReadEffects for FeatureEffects {
    type Error = ();
    type Read = StartedFeature;

    /// Start both current global feature reads through the existing owner.
    fn start_public_flag(&mut self, request: FeatureFlagReadRequest) -> Self::Read {
        self.reads += 1;
        StartedFeature(FeatureFlagRow {
            enabled: request.name.as_str() == "leaderboards",
            kill_switch: false,
        })
    }
}

/// Return one stable WSF status projection for route response encoding.
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// Build the exact decoded fare query supplied after ordinary admission.
const fn fare_input() -> PublicNonWsfDispatchInput<'static> {
    PublicNonWsfDispatchInput {
        fare_catalog_query: super::super::public_fare_route::PublicFareCatalogQuery {
            arriving_terminal_id: Some("21"),
            departing_terminal_id: Some("16"),
            trip_date: Some("2027-01-20"),
        },
        leaderboard_period_query: super::super::leaderboards::PublicLeaderboardPeriodQuery::Missing,
    }
}

/// Execute one fare catalog request with real admission and held typed effects.
fn fare<'a>(
    method: &'a str,
    target: &'a str,
    effects: Arc<FareEffects>,
    status: &mut Status,
) -> OrdinaryPublicNonWsfReadResponse<'a> {
    let owner = PublicFareRoute::default();
    let result = settle(execute_ordinary_public_fare_catalog_read(
        admitted(method, target),
        OrdinaryRuntimeEnvironment::Production,
        fare_input(),
        OrdinaryPublicFareCatalogPorts {
            owner: &owner,
            effects,
            trusted_partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
            partition_digest: [0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc],
            now_ms: 1_000,
            status,
        },
    ))
    .expect("fare application wire");
    let OrdinaryPublicNonWsfRead::Response(response) = result else {
        panic!("fare route missing")
    };
    response
}

/// Fare GET retains nested limiter precedence, route metadata, and exact effect order.
#[test]
fn fare_catalog_executes_after_admission_with_final_headers() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Arc::new(FareEffects {
        trace: Arc::clone(&trace),
    });
    let mut fare_status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let response = fare(
        "GET",
        "/api/fares/catalog?departingTerminalId=16&arrivingTerminalId=21&tripDate=2027-01-20",
        effects,
        &mut fare_status,
    );
    let plan = response.plan(Freshness::default());

    assert_eq!(fare_status.calls, 1);
    assert_eq!(
        *trace.lock().unwrap(),
        [
            "catalog:start",
            "catalog:settle",
            "provider:start",
            "provider:settle",
            "status",
        ]
    );
    assert_eq!(response.allow_origin, Some("*"));
    assert_eq!(response.vary_append, None);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    let rate = response.rate.as_ref().expect("fare rate headers");
    assert!(rate.rate_limit.contains("\"fares\""));
    assert!(rate.policy.contains("pk=:MTIzNDU2Nzg5YWJj:"));
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.buffered.status, 200);
    assert!(plan.buffered.etag.is_some());
    assert!(plan.buffered.body.is_some());
}

/// Fare HEAD and conditional GET retain representation metadata without body transmission.
#[test]
fn fare_catalog_preserves_head_and_freshness() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Arc::new(FareEffects {
        trace: Arc::clone(&trace),
    });
    let mut fare_status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let response = fare("HEAD", "/api/fares/catalog", effects, &mut fare_status);
    let head = response.plan(Freshness::default());
    assert!(head.buffered.body.is_none());
    assert!(matches!(
        head.buffered.content_length,
        ContentLengthPlan::Set(length) if length > 0
    ));
    let etag = head.buffered.etag.as_deref().expect("fare etag");
    let conditional = response.plan(Freshness {
        if_none_match: Some(etag),
        ..Default::default()
    });
    assert_eq!(conditional.buffered.status, 304);
    assert_eq!(conditional.content_type, None);
    assert_eq!(
        conditional.buffered.content_length,
        ContentLengthPlan::Remove
    );
}

/// Feature GET retains outer admission fields and starts both existing feature reads.
#[test]
fn public_features_execute_after_admission_with_final_headers() {
    let mut effects = FeatureEffects { reads: 0 };
    let mut status_calls = 0;
    let result = settle(execute_ordinary_public_feature_read(
        admitted("GET", "/api/features"),
        OrdinaryRuntimeEnvironment::Production,
        PublicNonWsfDispatchInput::without_query(),
        &mut effects,
        || {
            status_calls += 1;
            status()
        },
    ));
    let OrdinaryPublicNonWsfRead::Response(response) = result else {
        panic!("feature route missing")
    };
    let plan = response.plan(Freshness::default());

    assert_eq!(effects.reads, 2);
    assert_eq!(status_calls, 1);
    assert_eq!(response.allow_origin, Some("*"));
    assert_eq!(response.vary_append, None);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert!(
        response
            .rate
            .as_ref()
            .expect("outer rate headers")
            .rate_limit
            .contains("anonymous-read")
    );
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert!(plan.buffered.body.is_some());
}

/// Feature HEAD preserves content length and conditional-read behavior.
#[test]
fn public_features_preserve_head_and_freshness() {
    let mut effects = FeatureEffects { reads: 0 };
    let result = settle(execute_ordinary_public_feature_read(
        admitted("HEAD", "/api/features"),
        OrdinaryRuntimeEnvironment::Production,
        PublicNonWsfDispatchInput::without_query(),
        &mut effects,
        status,
    ));
    let OrdinaryPublicNonWsfRead::Response(response) = result else {
        panic!("feature route missing")
    };
    let head = response.plan(Freshness::default());
    assert!(head.buffered.body.is_none());
    assert!(matches!(
        head.buffered.content_length,
        ContentLengthPlan::Set(length) if length > 0
    ));
    let conditional = response.plan(Freshness {
        if_none_match: head.buffered.etag.as_deref(),
        ..Default::default()
    });
    assert_eq!(conditional.buffered.status, 304);
    assert_eq!(conditional.content_type, None);
}

/// Each owner returns unrelated admitted requests without starting its effects.
#[test]
fn unrelated_public_nonwsf_paths_remain_owned() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Arc::new(FareEffects {
        trace: Arc::clone(&trace),
    });
    let mut fare_status = Status {
        calls: 0,
        trace: Arc::clone(&trace),
    };
    let result = settle(execute_ordinary_public_fare_catalog_read(
        admitted("GET", "/api/features"),
        OrdinaryRuntimeEnvironment::Production,
        PublicNonWsfDispatchInput::without_query(),
        OrdinaryPublicFareCatalogPorts {
            owner: &PublicFareRoute::default(),
            effects,
            trusted_partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
            partition_digest: [0; 6],
            now_ms: 1_000,
            status: &mut fare_status,
        },
    ))
    .expect("other fare owner");
    let OrdinaryPublicNonWsfRead::Other(request) = result else {
        panic!("fare owner consumed features")
    };
    assert_eq!(request.ingress().request().target, "/api/features");
    assert!(trace.lock().unwrap().is_empty());

    let mut features = FeatureEffects { reads: 0 };
    let result = settle(execute_ordinary_public_feature_read(
        admitted("GET", "/api/leaderboards/vessels/1"),
        OrdinaryRuntimeEnvironment::Production,
        PublicNonWsfDispatchInput::without_query(),
        &mut features,
        || panic!("unrelated route status"),
    ));
    let OrdinaryPublicNonWsfRead::Other(request) = result else {
        panic!("feature owner consumed leaderboard")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/leaderboards/vessels/1"
    );
    assert_eq!(features.reads, 0);
}
