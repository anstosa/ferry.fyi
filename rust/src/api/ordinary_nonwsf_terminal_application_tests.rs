use std::{
    collections::BTreeSet,
    future::{Future, ready},
    marker::PhantomData,
    pin::{Pin, pin},
    sync::Arc,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        fares::{
            FareCatalogProviderOutcome, FareCatalogResult, FareQuoteCandidate,
            FareQuoteProviderOutcome, PublicFareCatalogOutcome,
        },
        leaderboards::{PublicLeaderboardKind, PublicLeaderboardProfile, PublicLeaderboardRow},
        public_content_read::StartedPublicRead,
        public_fare_catalog_service::{PublicFareDiagnostic, StartedPublicFareRead},
        public_fare_task_owner::PublicFareTaskSpawner,
        public_features::{FeatureFlagName, FeatureFlagReadRequest, FeatureFlagRow},
        public_leaderboard_read::PublicLeaderboardRowsRead,
    },
    contract::{FareQuote, FareQuoteRequest, FareTripRequest, LeaderboardPeriod, WsfStatus},
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        early_policy::PeerTransport,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            prepare_ordinary_request_body,
        },
    },
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because every fixture request is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected non-WSF terminal codec")
    }

    /// Reject codec completion because every fixture request is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected non-WSF terminal codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Reject JSON parsing because every fixture request is bodyless.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected non-WSF terminal JSON parser")
    }
}

/// Run the real ordinary body and anonymous-read admission boundaries without transport effects.
fn admitted(method: &'static str, target: &'static str) -> OrdinaryParsedDispatch<'static, ()> {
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
        panic!("non-WSF read body was not complete")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("non-WSF read parser fallthrough failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.46").unwrap(),
                now_ms: 1_000,
                partition_digest: [4, 6, 4, 6, 4, 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("normal admission sampled status"),
        )
        .unwrap()
}

/// Poll one deliberately ready application graph without an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit only the existing bounded promise-observation yields
    for _ in 0..128 {
        // stop at the first completed held effect
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("inert non-WSF terminal fixture remained pending")
}

struct NeverFareRead<T>(PhantomData<T>);

impl<T: Send> StartedPublicFareRead for NeverFareRead<T> {
    type Error = &'static str;
    type Output = T;

    /// Return an inert failure if an invalid catalog unexpectedly reaches a fare effect.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send {
        ready(Err("unexpected fare effect"))
    }
}

struct FareEffects;

impl PublicFareTaskSpawner for FareEffects {
    /// Reject detached work because invalid catalog input cannot start enrichment.
    fn spawn_public_fare_task(&self, _: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        panic!("unexpected fare task")
    }
}

impl PublicFareQueryEffects for FareEffects {
    type Error = &'static str;
    type CatalogRead = NeverFareRead<Option<FareCatalogResult>>;
    type CatalogProviderRead = NeverFareRead<FareCatalogProviderOutcome>;
    type QuoteRead = NeverFareRead<Vec<FareQuoteCandidate>>;
    type QuoteProviderRead = NeverFareRead<FareQuoteProviderOutcome>;
    type SaveRead = NeverFareRead<()>;

    /// Reject clocks because invalid catalog input never consults cache freshness.
    fn now_millis(&self) -> u64 {
        panic!("unexpected fare clock")
    }

    /// Reject cache reads because invalid catalog input stops before effects.
    fn find_catalog(&self, _: &FareTripRequest) -> Self::CatalogRead {
        panic!("unexpected fare catalog read")
    }

    /// Reject warming because invalid catalog input stops before effects.
    fn warm_catalog_in_background(&self, _: FareTripRequest) {
        panic!("unexpected fare catalog warm")
    }

    /// Reject provider reads because invalid catalog input stops before effects.
    fn fetch_catalog(&self, _: &FareTripRequest) -> Self::CatalogProviderRead {
        panic!("unexpected fare catalog provider")
    }

    /// Reject persistence because invalid catalog input stops before effects.
    fn save_catalog(&self, _: &PublicFareCatalogOutcome) -> Self::SaveRead {
        panic!("unexpected fare catalog save")
    }

    /// Reject quote reads because this terminal does not execute the quote family.
    fn find_quote_candidates(&self, _: &FareQuoteRequest) -> Self::QuoteRead {
        panic!("unexpected fare quote read")
    }

    /// Reject quote warming because this terminal does not execute the quote family.
    fn warm_quote_in_background(&self, _: FareQuoteRequest) {
        panic!("unexpected fare quote warm")
    }

    /// Reject quote providers because this terminal does not execute the quote family.
    fn fetch_quote(&self, _: &FareQuoteRequest) -> Self::QuoteProviderRead {
        panic!("unexpected fare quote provider")
    }

    /// Reject quote persistence because this terminal does not execute the quote family.
    fn save_quote(&self, _: &FareQuote) -> Self::SaveRead {
        panic!("unexpected fare quote save")
    }

    /// Reject diagnostics because invalid catalog input cannot start enrichment.
    fn warn_default_rate_failure(&self, _: PublicFareDiagnostic) {
        panic!("unexpected fare diagnostic")
    }
}

#[derive(Default)]
struct FareStatus(usize);

impl PublicFareRouteStatusPort for FareStatus {
    /// Count only fare-owner status samples.
    fn wsf_status(&mut self) -> WsfStatus {
        self.0 += 1;
        status()
    }
}

struct StartedFeature(FeatureFlagRow);

impl StartedPublicRead for StartedFeature {
    type Error = &'static str;
    type Output = FeatureFlagRow;

    /// Return one already-started in-memory feature observation.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send {
        ready(Ok(self.0))
    }
}

#[derive(Default)]
struct PublicEffects {
    flags: Vec<FeatureFlagName>,
    leaderboard_reads: Vec<(PublicLeaderboardKind, String, LeaderboardPeriod)>,
}

impl PublicFeatureReadEffects for PublicEffects {
    type Error = &'static str;
    type Read = StartedFeature;

    /// Retain exact feature ownership and enable both public routes in memory.
    fn start_public_flag(&mut self, request: FeatureFlagReadRequest) -> Self::Read {
        self.flags.push(request.name);
        StartedFeature(FeatureFlagRow {
            enabled: true,
            kill_switch: false,
        })
    }
}

impl PublicLeaderboardReadEffects for PublicEffects {
    type Error = &'static str;

    /// Return one reviewed in-memory clock for the existing period owner.
    fn sample_period_now_millis(&mut self) -> i64 {
        1_795_637_700_000
    }

    /// Retain the selected entity family and return one inert grouped row.
    fn read_grouped_rows<'a>(
        &'a mut self,
        read: &'a PublicLeaderboardRowsRead,
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardRow>, Self::Error>> + 'a {
        self.leaderboard_reads.push((
            read.request.kind,
            read.request.entity_id.clone(),
            read.request.period,
        ));
        ready(Ok(vec![PublicLeaderboardRow {
            score: 2.0,
            subject: "subject-public".into(),
        }]))
    }

    /// Return only the public projection fields for the inert ranked subject.
    fn read_profiles<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardProfile>, Self::Error>> + 'a {
        assert_eq!(subjects, ["subject-public"]);
        ready(Ok(vec![PublicLeaderboardProfile {
            display_name: "Public Rider".into(),
            opted_out: false,
            subject: "subject-public".into(),
            supporter_badge_preference_set: true,
            supporter_badge_visible: false,
        }]))
    }

    /// Return no supporter authority for the inert public projection.
    fn read_active_supporter_subjects<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<BTreeSet<String>, Self::Error>> + 'a {
        assert!(subjects.is_empty());
        ready(Ok(BTreeSet::new()))
    }
}

#[derive(Default)]
struct Sink {
    fail_status: bool,
    statuses: Vec<u16>,
    set: Vec<BufferedHeaderName>,
    appended: Vec<BufferedHeaderName>,
    bodies: Vec<Option<Vec<u8>>>,
}

impl BufferedResponseSink for Sink {
    type Error = &'static str;

    /// Retain final status selection or inject one output-only failure.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        // fail before any physical response operation when requested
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
        self.set.push(name);
        Ok(())
    }

    /// Retain only typed append-header ownership.
    fn append(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.appended.push(name);
        Ok(())
    }

    /// Accept existing Vary ownership without formatting a header.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept existing header removal without a physical response.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Copy final representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// Return one stable final status projection for every selected owner.
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// Execute one source-only terminal fixture with shared inert ports.
fn execute(
    dispatch: OrdinaryParsedDispatch<'static, ()>,
    input: PublicNonWsfDispatchInput<'static>,
    fare_status: &mut FareStatus,
    public_effects: &mut PublicEffects,
    status_calls: &mut usize,
    sink: &mut Sink,
) -> Result<Option<OrdinaryParsedDispatch<'static, ()>>, OrdinaryTerminalError<&'static str>> {
    let fare_owner = PublicFareRoute::default();
    settle(execute_ordinary_nonwsf_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        input,
        OrdinaryNonWsfTerminalPorts {
            fare_owner: &fare_owner,
            fare_effects: Arc::new(FareEffects),
            fare_status,
            public_effects,
            status: &mut || {
                *status_calls += 1;
                status()
            },
            trusted_partition: IpPartition::from_trusted_text("192.0.2.46").unwrap(),
            partition_digest: [4, 6, 4, 6, 4, 6],
            now_ms: 1_000,
        },
        Freshness::default(),
        sink,
    ))
}

/// The admitted fare catalog reaches only its owner and writes its finalized response.
#[test]
fn fare_catalog_executes_one_owner_and_writes() {
    let mut fare_status = FareStatus::default();
    let mut public_effects = PublicEffects::default();
    let mut status_calls = 0;
    let mut sink = Sink::default();
    let remaining = execute(
        admitted("GET", "/api/fares/catalog"),
        PublicNonWsfDispatchInput::without_query(),
        &mut fare_status,
        &mut public_effects,
        &mut status_calls,
        &mut sink,
    )
    .unwrap();

    assert!(remaining.is_none());
    assert_eq!(fare_status.0, 1);
    assert_eq!(status_calls, 0);
    assert!(public_effects.flags.is_empty());
    assert_eq!(sink.statuses, [200]);
    assert!(sink.set.contains(&BufferedHeaderName::ContentType));
    assert!(sink.appended.contains(&BufferedHeaderName::RateLimit));
    assert_eq!(sink.bodies.len(), 1);
}

/// The admitted feature endpoint starts only both existing flag reads and writes once.
#[test]
fn features_execute_one_owner_and_write() {
    let mut fare_status = FareStatus::default();
    let mut public_effects = PublicEffects::default();
    let mut status_calls = 0;
    let mut sink = Sink::default();
    let remaining = execute(
        admitted("GET", "/api/features"),
        PublicNonWsfDispatchInput::without_query(),
        &mut fare_status,
        &mut public_effects,
        &mut status_calls,
        &mut sink,
    )
    .unwrap();

    assert!(remaining.is_none());
    assert_eq!(fare_status.0, 0);
    assert_eq!(status_calls, 1);
    assert_eq!(
        public_effects.flags,
        [
            FeatureFlagName::Leaderboards,
            FeatureFlagName::AutomaticLeaderboardCheckins,
        ]
    );
    assert!(public_effects.leaderboard_reads.is_empty());
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies.len(), 1);

    let mut failing_sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let failure = execute(
        admitted("GET", "/api/features"),
        PublicNonWsfDispatchInput::without_query(),
        &mut fare_status,
        &mut public_effects,
        &mut status_calls,
        &mut failing_sink,
    );
    assert!(matches!(
        failure,
        Err(OrdinaryTerminalError::Output("sink failure"))
    ));
    assert!(failing_sink.statuses.is_empty());
}

/// Each admitted leaderboard endpoint retains its exact typed entity family and writes once.
#[test]
fn leaderboards_select_exact_family_and_write() {
    let cases = [
        (
            "/api/leaderboards/terminals/7",
            PublicLeaderboardKind::Terminal,
            "7",
        ),
        (
            "/api/leaderboards/vessels/144",
            PublicLeaderboardKind::Vessel,
            "144",
        ),
    ];
    // exercise both canonical route families independently
    for (target, expected_kind, expected_entity) in cases {
        let mut fare_status = FareStatus::default();
        let mut public_effects = PublicEffects::default();
        let mut status_calls = 0;
        let mut sink = Sink::default();
        let remaining = execute(
            admitted("GET", target),
            PublicNonWsfDispatchInput::without_query(),
            &mut fare_status,
            &mut public_effects,
            &mut status_calls,
            &mut sink,
        )
        .unwrap();

        assert!(remaining.is_none());
        assert_eq!(fare_status.0, 0);
        assert_eq!(status_calls, 1);
        assert_eq!(public_effects.flags, [FeatureFlagName::Leaderboards]);
        assert_eq!(
            public_effects.leaderboard_reads,
            [(
                expected_kind,
                expected_entity.into(),
                LeaderboardPeriod::All
            )]
        );
        assert_eq!(sink.statuses, [200]);
        assert_eq!(sink.bodies.len(), 1);
    }
}

/// Fare quote and unrelated admitted requests retain their original dispatch without effects.
#[test]
fn unselected_admitted_routes_remain_intact() {
    // neither the body-owned fare quote nor an unrelated WSF read belongs to this terminal
    for (method, target) in [("POST", "/api/fares/quote"), ("GET", "/api/vessels")] {
        let mut fare_status = FareStatus::default();
        let mut public_effects = PublicEffects::default();
        let mut status_calls = 0;
        let mut sink = Sink::default();
        let remaining = execute(
            admitted(method, target),
            PublicNonWsfDispatchInput::without_query(),
            &mut fare_status,
            &mut public_effects,
            &mut status_calls,
            &mut sink,
        )
        .unwrap()
        .expect("unselected route lost its dispatch");
        let OrdinaryParsedDispatch::Admitted(request) = remaining else {
            panic!("unselected route changed parser ownership")
        };

        assert_eq!(request.ingress().request().target, target);
        assert_eq!(fare_status.0, 0);
        assert_eq!(status_calls, 0);
        assert!(public_effects.flags.is_empty());
        assert!(sink.statuses.is_empty());
    }
}
