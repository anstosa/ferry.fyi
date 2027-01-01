//! Exercise every selected registration and actual handler through inert typed effects.

use std::{
    collections::BTreeSet,
    future::{Future, ready},
    marker::PhantomData,
    pin::{Pin, pin},
    sync::Arc,
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use super::*;
use crate::{
    api::{
        fares::{
            FareCatalogProviderOutcome, FareCatalogResult, FareQuoteCandidate,
            FareQuoteProviderOutcome, PublicFareCatalogOutcome,
        },
        leaderboards::{PublicLeaderboardProfile, PublicLeaderboardRow},
        public_content_read::StartedPublicRead,
        public_fare_catalog_service::{PublicFareDiagnostic, StartedPublicFareRead},
        public_fare_task_owner::PublicFareTaskSpawner,
        public_features::{FeatureFlagReadRequest, FeatureFlagRow},
        public_leaderboard_read::PublicLeaderboardRowsRead,
    },
    contract::{FareQuote, FareQuoteRequest, FareTripRequest, PUBLIC_API_OPERATIONS},
    http::{
        early_policy::PeerTransport,
        ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
    },
};

/// Construct one ordinary development ingress head.
fn bound<'request>(method: &'request str, target: &'request str) -> BoundIngress<'request> {
    dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
    })
}

/// Resolve one request through the canonical ordinary operation index.
fn resolve<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
) -> OrdinaryApiResolution<'head, 'request> {
    super::super::ordinary_api_dispatch::resolve_ordinary_api(
        ingress,
        super::super::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Development,
    )
}

/// Substitute inert identifiers for every canonical path parameter.
fn sample_path(template: &str) -> String {
    let mut sample = String::new();
    let mut remaining = template;
    // Replace every canonical component without changing surrounding literals.
    while let Some((prefix, parameter)) = remaining.split_once('{') {
        let (_, suffix) = parameter.split_once('}').expect("canonical parameter");
        sample.push_str(prefix);
        sample.push_str("fixture");
        remaining = suffix;
    }
    sample.push_str(remaining);
    sample
}

/// Map each selected operation to the existing route owner that implements it.
fn expected_family(operation_id: &str) -> PublicNonWsfRouteFamily {
    match operation_id {
        FARE_CATALOG => PublicNonWsfRouteFamily::FareCatalog,
        FARE_QUOTE => PublicNonWsfRouteFamily::FareQuote,
        PUBLIC_FEATURES => PublicNonWsfRouteFamily::Features,
        TERMINAL_LEADERBOARD => PublicNonWsfRouteFamily::TerminalLeaderboard,
        VESSEL_LEADERBOARD => PublicNonWsfRouteFamily::VesselLeaderboard,
        WEATHER_ADVISORIES => PublicNonWsfRouteFamily::WeatherAdvisories,
        _ => panic!("unexpected public operation {operation_id}"),
    }
}

/// Return whether one canonical operation belongs to this dispatcher.
fn selected(operation_id: &str) -> bool {
    matches!(
        operation_id,
        FARE_CATALOG | FARE_QUOTE | PUBLIC_FEATURES | TERMINAL_LEADERBOARD | VESSEL_LEADERBOARD
            | WEATHER_ADVISORIES
    )
}

// Every canonical GET, implicit HEAD, and quote POST reaches one existing route owner.
#[test]
fn covers_every_canonical_method() {
    let mut methods = 0;
    // Exercise the generated declarations rather than restating their path templates.
    for operation in PUBLIC_API_OPERATIONS
        .iter()
        .filter(|operation| selected(operation.operation_id))
    {
        assert_eq!(operation.auth, AuthClass::Public);
        assert_eq!(operation.rate, RateClass::AnonymousRead);
        let target = sample_path(operation.path);
        let admitted: &[&str] = match operation.method.as_str() {
            "GET" => &["GET", "HEAD"],
            "POST" => &["POST"],
            method => panic!("unexpected selected method {method}"),
        };
        // Cover implicit HEAD independently because its transport projection differs.
        for method in admitted {
            methods += 1;
            let ingress = bound(method, &target);
            let resolution = resolve(&ingress);
            let PublicNonWsfDispatch::Route(route) =
                dispatch_public_nonwsf(&resolution, PublicNonWsfDispatchInput::without_query())
            else {
                panic!("{method} {target} did not dispatch");
            };
            assert_eq!(route.operation().operation_id, operation.operation_id);
            assert_eq!(route.family(), expected_family(operation.operation_id));
            match (&route, *method) {
                (PublicNonWsfRoute::FareCatalog(route), "HEAD") => {
                    assert_eq!(route.method(), PublicFareReadMethod::Head);
                }
                (PublicNonWsfRoute::Features(route), "HEAD") => {
                    assert_eq!(route.method(), PublicFeatureReadMethod::Head);
                }
                (
                    PublicNonWsfRoute::TerminalLeaderboard(route)
                    | PublicNonWsfRoute::VesselLeaderboard(route),
                    "HEAD",
                ) => {
                    assert_eq!(route.method(), PublicLeaderboardReadMethod::Head);
                }
                (PublicNonWsfRoute::WeatherAdvisories(route), method) => {
                    assert_eq!(route.head, method == "HEAD");
                    assert_eq!(route.departing_id, "fixture");
                    assert_eq!(route.arriving_id, "fixture");
                }
                _ => {}
            }
        }
    }
    assert_eq!(methods, 11);
}

// Decoded identifiers are owned before dispatch returns to an async handler.
#[test]
fn decodes_leaderboard_entity_identifiers() {
    let ingress = bound(
        "GET",
        "/api/leaderboards/terminals/terminal%20fixture%2Fwest",
    );
    let resolution = resolve(&ingress);
    let PublicNonWsfDispatch::Route(PublicNonWsfRoute::TerminalLeaderboard(route)) =
        dispatch_public_nonwsf(&resolution, PublicNonWsfDispatchInput::without_query())
    else {
        panic!("missing terminal leaderboard dispatch");
    };
    assert_eq!(route.entity_id, "terminal fixture/west");
}

// Malformed components stay owned by the installed ordinary decoder boundary.
#[test]
fn malformed_parameter_is_a_nonterminal_handoff() {
    let ingress = bound("GET", "/api/leaderboards/vessels/vessel%ZZ");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_public_nonwsf(&resolution, PublicNonWsfDispatchInput::without_query()),
        PublicNonWsfDispatch::Handoff(PublicNonWsfDispatchHandoff::RouteParameters(
            RouteParameterDecodeError::InvalidEscape
        ))
    ));
}

// Preflight and unrelated public operations remain with their existing outer owners.
#[test]
fn hands_off_ordinary_and_unrelated_conditions() {
    let ingress = bound("OPTIONS", "/api/features");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_public_nonwsf(&resolution, PublicNonWsfDispatchInput::without_query()),
        PublicNonWsfDispatch::Handoff(PublicNonWsfDispatchHandoff::OrdinaryMiddleware)
    ));
    let ingress = bound("GET", "/api/terminals");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_public_nonwsf(&resolution, PublicNonWsfDispatchInput::without_query()),
        PublicNonWsfDispatch::Handoff(PublicNonWsfDispatchHandoff::NotPublicNonWsf)
    ));
}

// Existing typed query shapes cross dispatch unchanged and remain handler-owned.
#[test]
fn retains_existing_query_inputs() {
    let input = PublicNonWsfDispatchInput {
        fare_catalog_query: PublicFareCatalogQuery {
            arriving_terminal_id: Some("21"),
            departing_terminal_id: Some("16"),
            trip_date: Some("2027-01-20"),
        },
        leaderboard_period_query: PublicLeaderboardPeriodQuery::Scalar("week"),
    };
    let ingress = bound("GET", "/api/fares/catalog");
    let resolution = resolve(&ingress);
    let PublicNonWsfDispatch::Route(PublicNonWsfRoute::FareCatalog(route)) =
        dispatch_public_nonwsf(&resolution, input)
    else {
        panic!("missing fare catalog dispatch");
    };
    assert_eq!(route.query, input.fare_catalog_query);

    let ingress = bound("GET", "/api/leaderboards/vessels/1");
    let resolution = resolve(&ingress);
    let PublicNonWsfDispatch::Route(PublicNonWsfRoute::VesselLeaderboard(route)) =
        dispatch_public_nonwsf(&resolution, input)
    else {
        panic!("missing vessel leaderboard dispatch");
    };
    assert_eq!(route.period_query, input.leaderboard_period_query);
}

/// A fare operation that must remain unreachable for invalid request fixtures.
struct UnusedFareRead<T>(PhantomData<T>);

impl<T: Send> StartedPublicFareRead for UnusedFareRead<T> {
    type Error = &'static str;
    type Output = T;

    /// Fail closed if an invalid fixture unexpectedly reaches a physical effect.
    async fn settle(self) -> Result<Self::Output, Self::Error> {
        panic!("unexpected fare effect settlement")
    }
}

/// Inert fare capability whose methods must not run for invalid typed inputs.
struct FareEffects;

impl PublicFareTaskSpawner for FareEffects {
    /// Reject detached work in a source-only dispatcher fixture.
    fn spawn_public_fare_task(&self, _task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        panic!("unexpected fare task")
    }
}

impl PublicFareQueryEffects for FareEffects {
    type Error = &'static str;
    type CatalogRead = UnusedFareRead<Option<FareCatalogResult>>;
    type CatalogProviderRead = UnusedFareRead<FareCatalogProviderOutcome>;
    type QuoteRead = UnusedFareRead<Vec<FareQuoteCandidate>>;
    type QuoteProviderRead = UnusedFareRead<FareQuoteProviderOutcome>;
    type SaveRead = UnusedFareRead<()>;

    /// Reject service clocks before an invalid input is admitted.
    fn now_millis(&self) -> u64 {
        panic!("unexpected fare clock")
    }

    /// Reject cache reads before an invalid input is admitted.
    fn find_catalog(&self, _request: &FareTripRequest) -> Self::CatalogRead {
        panic!("unexpected catalog read")
    }

    /// Reject detached catalog warming in the inert fixture.
    fn warm_catalog_in_background(&self, _request: FareTripRequest) {
        panic!("unexpected catalog warm")
    }

    /// Reject provider reads before an invalid input is admitted.
    fn fetch_catalog(&self, _request: &FareTripRequest) -> Self::CatalogProviderRead {
        panic!("unexpected catalog provider")
    }

    /// Reject persistence before an invalid input is admitted.
    fn save_catalog(&self, _outcome: &PublicFareCatalogOutcome) -> Self::SaveRead {
        panic!("unexpected catalog save")
    }

    /// Reject quote cache reads before an invalid body is admitted.
    fn find_quote_candidates(&self, _request: &FareQuoteRequest) -> Self::QuoteRead {
        panic!("unexpected quote read")
    }

    /// Reject detached quote warming in the inert fixture.
    fn warm_quote_in_background(&self, _request: FareQuoteRequest) {
        panic!("unexpected quote warm")
    }

    /// Reject quote providers before an invalid body is admitted.
    fn fetch_quote(&self, _request: &FareQuoteRequest) -> Self::QuoteProviderRead {
        panic!("unexpected quote provider")
    }

    /// Reject quote persistence before an invalid body is admitted.
    fn save_quote(&self, _quote: &FareQuote) -> Self::SaveRead {
        panic!("unexpected quote save")
    }

    /// Reject diagnostics because no enrichment task may start.
    fn warn_default_rate_failure(&self, _diagnostic: PublicFareDiagnostic) {
        panic!("unexpected fare diagnostic")
    }
}

/// A decoded JSON graph whose absent root short-circuits before access.
struct EmptyJson;

impl Json for EmptyJson {
    type Node = usize;

    /// Reject JSON classification after an absent root.
    fn kind(&self, _node: Self::Node) -> Kind<'_> {
        panic!("unexpected JSON kind")
    }

    /// Reject JSON field reads after an absent root.
    fn field(&self, _node: Self::Node, _name: &str) -> Option<Self::Node> {
        panic!("unexpected JSON field")
    }

    /// Reject JSON array reads after an absent root.
    fn array_len(&self, _node: Self::Node) -> Option<usize> {
        panic!("unexpected JSON array length")
    }

    /// Reject JSON item reads after an absent root.
    fn array_item(&self, _node: Self::Node, _index: usize) -> Option<Self::Node> {
        panic!("unexpected JSON array item")
    }
}

/// Final fare status source used only after route-local admission completes.
struct FareStatus;

impl PublicFareRouteStatusPort for FareStatus {
    /// Return one inert complete status object.
    fn wsf_status(&mut self) -> WsfStatus {
        status()
    }
}

/// One immediately settled public feature row.
struct StartedFeature;

impl StartedPublicRead for StartedFeature {
    type Output = FeatureFlagRow;
    type Error = &'static str;

    /// Return one disabled row without starting an external operation.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send {
        ready(Ok(FeatureFlagRow {
            enabled: false,
            kill_switch: false,
        }))
    }
}

/// Inert public effects that disable leaderboards before ranking reads.
struct PublicEffects {
    feature_reads: usize,
}

impl PublicFeatureReadEffects for PublicEffects {
    type Error = &'static str;
    type Read = StartedFeature;

    /// Retain evidence that the real feature route started its typed reads.
    fn start_public_flag(&mut self, _request: FeatureFlagReadRequest) -> Self::Read {
        self.feature_reads += 1;
        StartedFeature
    }
}

impl PublicLeaderboardReadEffects for PublicEffects {
    type Error = &'static str;

    /// Reject ranking clocks because the disabled feature must short-circuit first.
    fn sample_period_now_millis(&mut self) -> i64 {
        panic!("unexpected leaderboard clock")
    }

    /// Reject grouped reads because the disabled feature must short-circuit first.
    fn read_grouped_rows<'a>(
        &'a mut self,
        _read: &'a PublicLeaderboardRowsRead,
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardRow>, Self::Error>> + 'a {
        ready(Err("unexpected leaderboard rows"))
    }

    /// Reject profile reads because the disabled feature must short-circuit first.
    fn read_profiles<'a>(
        &'a mut self,
        _subjects: &'a [String],
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardProfile>, Self::Error>> + 'a {
        ready(Err("unexpected leaderboard profiles"))
    }

    /// Reject supporter reads because the disabled feature must short-circuit first.
    fn read_active_supporter_subjects<'a>(
        &'a mut self,
        _subjects: &'a [String],
    ) -> impl Future<Output = Result<BTreeSet<String>, Self::Error>> + 'a {
        ready(Err("unexpected leaderboard supporters"))
    }
}

/// Return one deterministic ordinary response status.
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// Poll one inert future without selecting an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert dispatcher future must settle"),
    }
}

// Every dispatched family invokes its existing route function with inert capabilities only.
#[test]
fn dispatched_routes_execute_existing_handlers() {
    let fare_owner = PublicFareRoute::default();
    let fare_effects = Arc::new(FareEffects);
    let partition = IpPartition::from_trusted_text("127.0.0.1").expect("trusted partition");
    let mut fare_status = FareStatus;

    let ingress = bound("GET", "/api/fares/catalog");
    let resolution = resolve(&ingress);
    let PublicNonWsfDispatch::Route(PublicNonWsfRoute::FareCatalog(route)) =
        dispatch_public_nonwsf(&resolution, PublicNonWsfDispatchInput::without_query())
    else {
        panic!("missing fare catalog dispatch");
    };
    let response = settle(route.execute(PublicFareExecution {
        owner: &fare_owner,
        effects: Arc::clone(&fare_effects),
        trusted_partition: partition,
        now_ms: 1_000,
        status: &mut fare_status,
    }))
    .expect("fare catalog response");
    assert_eq!(response.metadata.status, 200);

    let ingress = bound("POST", "/api/fares/quote");
    let resolution = resolve(&ingress);
    let PublicNonWsfDispatch::Route(PublicNonWsfRoute::FareQuote(route)) =
        dispatch_public_nonwsf(&resolution, PublicNonWsfDispatchInput::without_query())
    else {
        panic!("missing fare quote dispatch");
    };
    let response = settle(route.execute(
        PublicFareExecution {
            owner: &fare_owner,
            effects: Arc::clone(&fare_effects),
            trusted_partition: partition,
            now_ms: 1_001,
            status: &mut fare_status,
        },
        &EmptyJson,
        None,
    ))
    .expect("fare quote response");
    assert_eq!(response.metadata.status, 200);

    let mut public_effects = PublicEffects { feature_reads: 0 };
    let ingress = bound("GET", "/api/features");
    let resolution = resolve(&ingress);
    let PublicNonWsfDispatch::Route(PublicNonWsfRoute::Features(route)) =
        dispatch_public_nonwsf(&resolution, PublicNonWsfDispatchInput::without_query())
    else {
        panic!("missing public feature dispatch");
    };
    let response = settle(route.execute(&mut public_effects, status));
    assert_eq!(response.response().status, 200);
    assert_eq!(public_effects.feature_reads, 2);

    let ingress = bound("GET", "/api/leaderboards/terminals/14");
    let resolution = resolve(&ingress);
    let PublicNonWsfDispatch::Route(PublicNonWsfRoute::TerminalLeaderboard(route)) =
        dispatch_public_nonwsf(&resolution, PublicNonWsfDispatchInput::without_query())
    else {
        panic!("missing terminal leaderboard dispatch");
    };
    let response =
        settle(route.execute(&mut public_effects, status)).expect("terminal leaderboard response");
    assert_eq!(response.metadata.status, 404);

    let ingress = bound("HEAD", "/api/leaderboards/vessels/1");
    let resolution = resolve(&ingress);
    let PublicNonWsfDispatch::Route(PublicNonWsfRoute::VesselLeaderboard(route)) =
        dispatch_public_nonwsf(&resolution, PublicNonWsfDispatchInput::without_query())
    else {
        panic!("missing vessel leaderboard dispatch");
    };
    assert_eq!(route.method(), PublicLeaderboardReadMethod::Head);
    let response =
        settle(route.execute(&mut public_effects, status)).expect("vessel leaderboard response");
    assert_eq!(response.metadata.status, 404);
    assert_eq!(public_effects.feature_reads, 4);
}
