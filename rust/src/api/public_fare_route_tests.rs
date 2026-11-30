use std::{
    future::Future,
    net::Ipv4Addr,
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use crate::{
    contract::{
        FareCatalog, FareCatalogKind, FareDefaultRate, FareDefaultRateComparison,
        FareDefaultRateState, FareDefaultRates, FareFreshness, FareLineItem, FareLineItemSelection,
        FareNoFare, FareNoFareKind, FareQuote, FareQuoteKind, FareQuoteRequest, FareTotal,
        FareTotalType, FareTripRequest, WsfStatus,
    },
    http::{
        buffered_response::ContentLengthPlan,
        freshness::Freshness,
        rate_limit::{IpPartition, LimitHit},
    },
};

use super::*;
use crate::api::{
    fares::{
        FareCatalogReadOutcome, FareProviderUnavailableReason, FareQuoteCandidate,
        FareQuoteProviderOutcome, FareQuoteReadOutcome, PublicFareCatalogOutcome,
        PublicFareQuoteOutcome, handle_get_fare_catalog, handle_post_fare_quote,
    },
    public_fare_catalog_service::{
        PublicFareDiagnostic, PublicFareQueryEffects, StartedPublicFareRead,
    },
    public_fare_route::{
        PUBLIC_FARE_RATE_LIMIT_POLICY, PublicFareCatalogQuery, PublicFareRoute,
        PublicFareRouteStatusPort, project_fare_quote_request,
    },
    public_fare_task_owner::PublicFareTaskSpawner,
};

const NOW_SECONDS: f64 = 1_800_000_000.0;
const NOW_MILLIS: u64 = 1_800_000_000_000;

/// Build the complete status object emitted by the TypeScript fixture.
const fn wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// Build one exact provider freshness object in constructor order.
fn freshness() -> FareFreshness {
    FareFreshness {
        fetched_at: NOW_SECONDS,
        source_cache_flush_date: Some("generation-wire-1".into()),
        valid_from: "2027-01-01".into(),
        valid_through: "2027-12-31".into(),
        policy_version: "wire-v1".into(),
    }
}

/// Build the policy-owned trip echo used by catalog and no-fare fixtures.
fn trip(round_trip: bool) -> FareTripRequest {
    FareTripRequest {
        arriving_terminal_id: "21".into(),
        departing_terminal_id: "16".into(),
        round_trip,
        trip_date: "2027-01-20".into(),
    }
}

/// Build the actual adapter's complete normalized catalog fixture.
fn catalog() -> FareCatalog {
    FareCatalog {
        collection_description: None,
        fares: vec![
            FareLineItem {
                amount: 10.25,
                category: "Passenger\n\"adult\"".into(),
                direction_independent: false,
                id: 101.0,
                label: "Adult (age 19 - 64)".into(),
            },
            FareLineItem {
                amount: 20.5,
                category: "Vehicle".into(),
                direction_independent: true,
                id: 202.0,
                label: "Vehicle Under 22' (standard veh) & Driver".into(),
            },
        ],
        freshness: freshness(),
        kind: FareCatalogKind::Catalog,
        request: trip(true),
    }
}

/// Build the actual adapter's complete normalized quote fixture.
fn quote() -> FareQuote {
    FareQuote {
        freshness: freshness(),
        kind: FareQuoteKind::Quote,
        request: FareQuoteRequest {
            arriving_terminal_id: "21".into(),
            departing_terminal_id: "16".into(),
            round_trip: true,
            trip_date: "2027-01-20".into(),
            line_items: vec![FareLineItemSelection {
                fare_line_item_id: 101.0,
                quantity: 1.0,
            }],
        },
        totals: vec![
            FareTotal {
                amount: 6.25,
                brief_description: "Depart".into(),
                description: "Departure fare".into(),
                r#type: FareTotalType::Depart,
            },
            FareTotal {
                amount: 16.5,
                brief_description: "Total".into(),
                description: "Official total".into(),
                r#type: FareTotalType::Total,
            },
        ],
    }
}

/// Build the actual adapter's complete policy-declared no-fare fixture.
fn no_fare() -> FareNoFare {
    FareNoFare {
        freshness: freshness(),
        kind: FareNoFareKind::NoFare,
        message: Some("No fare\n\"west\"".into()),
        request: trip(false),
        source_url: Some("https://example.invalid/no-fare".into()),
    }
}

/// Build actual default-rate helper output for a current round trip.
fn default_rates() -> FareDefaultRates {
    let comparison = FareDefaultRateComparison {
        one_way: Some(FareDefaultRate {
            amount: 6.25,
            freshness: freshness(),
            state: FareDefaultRateState::Current,
        }),
        round_trip: Some(FareDefaultRate {
            amount: 16.5,
            freshness: freshness(),
            state: FareDefaultRateState::Current,
        }),
    };
    FareDefaultRates {
        passenger: comparison.clone(),
        standard_vehicle: comparison,
    }
}

/// Build actual no-fare enrichment with required null reverse values.
fn no_fare_rates() -> FareDefaultRates {
    let comparison = FareDefaultRateComparison {
        one_way: Some(FareDefaultRate {
            amount: 0.0,
            freshness: freshness(),
            state: FareDefaultRateState::NoFare,
        }),
        round_trip: None,
    };
    FareDefaultRates {
        passenger: comparison.clone(),
        standard_vehicle: comparison,
    }
}

/// Return one fixed admitted limiter observation for direct wire fixtures.
const fn limit_metadata() -> PublicFareLimitMetadata {
    PublicFareLimitMetadata {
        hit: LimitHit {
            limit: 60,
            used: 1,
            reset_at_ms: NOW_MILLIS + 60_000,
        },
        observed_at_ms: NOW_MILLIS,
        policy: PUBLIC_FARE_RATE_LIMIT_POLICY,
    }
}

/// Encode bytes as lowercase hexadecimal for stable cross-language output.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    // Each response byte contributes exactly two ASCII digits.
    for byte in bytes {
        output.push(char::from(DIGITS[usize::from(byte >> 4)]));
        output.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    output
}

/// Print one exact buffered response row in the Node fixture protocol.
fn print_case(name: &str, response: &PublicFareWireResponse, method: Option<PublicFareReadMethod>) {
    let plan = match method {
        Some(method) => response.plan_read(method, Freshness::default()),
        None => response.plan_post(Freshness::default()),
    };
    let length = match plan.content_length {
        ContentLengthPlan::Set(length) => length,
        other => panic!("unexpected fare content length plan: {other:?}"),
    };
    let etag = plan.etag.as_deref().expect("generated strong etag");
    let x_robots_tag = response.metadata.x_robots_tag.unwrap_or("-");
    let body = plan.body.map_or_else(String::new, hex);
    println!(
        "{name}\t{}\t{length}\t{etag}\t{x_robots_tag}\t{body}",
        plan.status
    );
}

/// Compare complete Rust representations to the direct TypeScript controller protocol.
#[test]
fn actual_typescript_controller_wire_cases() {
    println!("public fare route oracle begin");
    let current_catalog = handle_get_fare_catalog(
        FareCatalogReadOutcome::Completed(PublicFareCatalogOutcome::Catalog(Box::new(catalog()))),
        Some(default_rates()),
        wsf_status(),
    );
    let current_catalog = encode_catalog_response(&current_catalog, Some(limit_metadata()))
        .expect("catalog response wire");
    print_case(
        "catalog-current",
        &current_catalog,
        Some(PublicFareReadMethod::Get),
    );
    print_case(
        "catalog-head",
        &current_catalog,
        Some(PublicFareReadMethod::Head),
    );

    let no_fare_catalog = handle_get_fare_catalog(
        FareCatalogReadOutcome::Completed(PublicFareCatalogOutcome::NoFare(Box::new(no_fare()))),
        Some(no_fare_rates()),
        wsf_status(),
    );
    print_case(
        "catalog-no-fare",
        &encode_catalog_response(&no_fare_catalog, Some(limit_metadata()))
            .expect("no fare catalog wire"),
        Some(PublicFareReadMethod::Get),
    );

    let invalid_catalog = handle_get_fare_catalog(
        FareCatalogReadOutcome::Completed(PublicFareCatalogOutcome::Unavailable(
            FareProviderUnavailableReason::InvalidRequest,
        )),
        None,
        wsf_status(),
    );
    print_case(
        "catalog-invalid",
        &encode_catalog_response(&invalid_catalog, Some(limit_metadata()))
            .expect("invalid catalog wire"),
        Some(PublicFareReadMethod::Get),
    );

    let current_quote = handle_post_fare_quote(
        FareQuoteReadOutcome::Completed(PublicFareQuoteOutcome::Current(Box::new(quote()))),
        wsf_status(),
    );
    print_case(
        "quote-current",
        &encode_quote_response(&current_quote, Some(limit_metadata())).expect("current quote wire"),
        None,
    );

    let quote_no_fare = handle_post_fare_quote(
        FareQuoteReadOutcome::Completed(PublicFareQuoteOutcome::NoFare(Box::new(no_fare()))),
        wsf_status(),
    );
    print_case(
        "quote-no-fare",
        &encode_quote_response(&quote_no_fare, Some(limit_metadata())).expect("quote no fare wire"),
        None,
    );

    let stale_quote = handle_post_fare_quote(
        FareQuoteReadOutcome::Completed(PublicFareQuoteOutcome::Stale {
            quote: Box::new(quote()),
            stale_at: NOW_SECONDS,
        }),
        wsf_status(),
    );
    print_case(
        "quote-stale",
        &encode_quote_response(&stale_quote, Some(limit_metadata())).expect("stale quote wire"),
        None,
    );

    let unavailable_quote = handle_post_fare_quote(
        FareQuoteReadOutcome::Completed(PublicFareQuoteOutcome::Unavailable(
            FareProviderUnavailableReason::Policy,
        )),
        wsf_status(),
    );
    print_case(
        "quote-unavailable",
        &encode_quote_response(&unavailable_quote, Some(limit_metadata()))
            .expect("unavailable quote wire"),
        None,
    );

    let internal_quote = handle_post_fare_quote(FareQuoteReadOutcome::Failed, wsf_status());
    print_case(
        "quote-internal",
        &encode_quote_response(&internal_quote, Some(limit_metadata()))
            .expect("internal quote wire"),
        None,
    );

    let limited = encode_rate_refusal(wsf_status(), limit_metadata()).expect("limited wire");
    print_case("fare-limited", &limited, Some(PublicFareReadMethod::Get));
    println!("public fare route oracle end");
}

/// One ordinary decoded JSON graph used to exercise controller body projection.
enum Item<'a> {
    Null,
    Number(f64),
    String(&'a str),
    Array(&'a [usize]),
    Object(&'a [(&'a str, usize)]),
}

/// Retain fixture nodes by stable numeric identity.
struct Graph<'a>(&'a [Item<'a>]);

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

/// Preserve permissive unknown fields while rejecting wrong line-item types.
#[test]
fn projects_the_actual_quote_controller_shape() {
    let graph = Graph(&[
        Item::Object(&[
            ("arrivingTerminalId", 1),
            ("departingTerminalId", 2),
            ("tripDate", 3),
            ("lineItems", 4),
            ("ignored", 8),
        ]),
        Item::String("21"),
        Item::String("16"),
        Item::String("2027-02-30"),
        Item::Array(&[5]),
        Item::Object(&[("fareLineItemId", 6), ("quantity", 7), ("extra", 8)]),
        Item::Number(f64::NAN),
        Item::Number(2.0),
        Item::Null,
    ]);
    let projected = project_fare_quote_request(&graph, Some(0)).expect("projected quote request");
    assert_eq!(projected.arriving_terminal_id, "21");
    assert_eq!(projected.departing_terminal_id, "16");
    assert!(!projected.round_trip);
    assert_eq!(projected.trip_date, "2027-02-30");
    assert_eq!(projected.line_items.len(), 1);
    assert!(projected.line_items[0].fare_line_item_id.is_nan());
    assert_eq!(projected.line_items[0].quantity, 2.0);
    let wrong_items = Graph(&[
        Item::Object(&[
            ("arrivingTerminalId", 1),
            ("departingTerminalId", 2),
            ("tripDate", 3),
            ("lineItems", 4),
        ]),
        Item::String("21"),
        Item::String("16"),
        Item::String("2027-01-20"),
        Item::Array(&[5]),
        Item::String("not-an-object"),
    ]);
    assert_eq!(project_fare_quote_request(&wrong_items, Some(0)), None);
    assert_eq!(project_fare_quote_request(&wrong_items, None), None);
}

/// One immediately settling source operation with ordered lifecycle evidence.
struct Ready<T> {
    label: &'static str,
    output: Result<T, &'static str>,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl<T: Send> StartedPublicFareRead for Ready<T> {
    type Error = &'static str;
    type Output = T;

    /// Observe the already-started result without changing its source identity.
    async fn settle(self) -> Result<T, &'static str> {
        self.trace.lock().expect("fixture trace").push(self.label);
        self.output
    }
}

/// Inert service effects with exact cache/provider/save observations.
struct Effects {
    catalog_provider_calls: Mutex<usize>,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl Effects {
    /// Construct one empty effect trace.
    fn new() -> Self {
        Self {
            catalog_provider_calls: Mutex::new(0),
            trace: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Return one controlled ready operation over the shared trace.
    fn ready<T>(&self, label: &'static str, output: T) -> Ready<T> {
        Ready {
            label,
            output: Ok(output),
            trace: Arc::clone(&self.trace),
        }
    }
}

impl PublicFareTaskSpawner for Effects {
    /// Default-rate work is unreachable for the unavailable catalog fixture.
    fn spawn_public_fare_task(&self, _task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        panic!("unexpected fare enrichment task")
    }
}

impl PublicFareQueryEffects for Effects {
    type Error = &'static str;
    type CatalogRead = Ready<Option<crate::api::fares::FareCatalogResult>>;
    type CatalogProviderRead = Ready<crate::api::fares::FareCatalogProviderOutcome>;
    type QuoteRead = Ready<Vec<FareQuoteCandidate>>;
    type QuoteProviderRead = Ready<FareQuoteProviderOutcome>;
    type SaveRead = Ready<()>;

    /// Return a stable service clock.
    fn now_millis(&self) -> u64 {
        NOW_MILLIS
    }

    /// Start one exact cache miss.
    fn find_catalog(&self, _request: &FareTripRequest) -> Self::CatalogRead {
        self.trace
            .lock()
            .expect("fixture trace")
            .push("catalog:start");
        self.ready("catalog:settle", None)
    }

    /// Reject unexpected warming for a cold miss.
    fn warm_catalog_in_background(&self, _request: FareTripRequest) {
        panic!("unexpected catalog warm")
    }

    /// Start one policy-unavailable provider result.
    fn fetch_catalog(&self, _request: &FareTripRequest) -> Self::CatalogProviderRead {
        *self
            .catalog_provider_calls
            .lock()
            .expect("catalog provider calls") += 1;
        self.trace
            .lock()
            .expect("fixture trace")
            .push("catalog-provider:start");
        self.ready(
            "catalog-provider:settle",
            crate::api::fares::FareCatalogProviderOutcome::Unavailable(
                FareProviderUnavailableReason::Policy,
            ),
        )
    }

    /// Reject persistence for an unavailable catalog.
    fn save_catalog(&self, _outcome: &PublicFareCatalogOutcome) -> Self::SaveRead {
        panic!("unexpected catalog save")
    }

    /// Start one empty exact quote-cache read.
    fn find_quote_candidates(&self, _request: &FareQuoteRequest) -> Self::QuoteRead {
        self.trace
            .lock()
            .expect("fixture trace")
            .push("quote:start");
        self.ready("quote:settle", Vec::new())
    }

    /// Reject unexpected warming for a cold quote miss.
    fn warm_quote_in_background(&self, _request: FareQuoteRequest) {
        panic!("unexpected quote warm")
    }

    /// Start one current official quote result.
    fn fetch_quote(&self, _request: &FareQuoteRequest) -> Self::QuoteProviderRead {
        self.trace
            .lock()
            .expect("fixture trace")
            .push("quote-provider:start");
        self.ready(
            "quote-provider:settle",
            FareQuoteProviderOutcome::Quote(Box::new(quote())),
        )
    }

    /// Start one best-effort quote save.
    fn save_quote(&self, _quote: &FareQuote) -> Self::SaveRead {
        self.trace
            .lock()
            .expect("fixture trace")
            .push("quote-save:start");
        self.ready("quote-save:settle", ())
    }

    /// Reject diagnostics in successful controlled effects.
    fn warn_default_rate_failure(&self, _diagnostic: PublicFareDiagnostic) {
        panic!("unexpected fare diagnostic")
    }
}

/// Final status source that records its exact sampling position.
struct Status {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl PublicFareRouteStatusPort for Status {
    /// Record the final status sample after all service effects.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().expect("fixture trace").push("status");
        wsf_status()
    }
}

/// Poll one route future that is expected to settle without an executor.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // Started source promises deliberately yield once before each settlement.
    for _ in 0..32 {
        match future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(output) => return output,
            Poll::Pending => {}
        }
    }
    panic!("fare route fixture remained pending")
}

/// Prove the nested limiter precedes work and status is sampled after awaited effects.
#[test]
fn route_applies_nested_limit_and_samples_final_status_lazily() {
    let route = PublicFareRoute::with_test_limit(1);
    let effects = Arc::new(Effects::new());
    let mut status = Status {
        trace: Arc::clone(&effects.trace),
    };
    let query = PublicFareCatalogQuery {
        arriving_terminal_id: Some("21"),
        departing_terminal_id: Some("16"),
        trip_date: Some("2027-01-20"),
    };
    let partition = IpPartition::V4(Ipv4Addr::new(127, 0, 0, 1));

    let first = settle(route.read_catalog(
        Arc::clone(&effects),
        query,
        partition,
        NOW_MILLIS,
        &mut status,
    ))
    .expect("first fare route response");
    assert_eq!(first.metadata.status, 200);
    assert_eq!(
        effects.trace.lock().expect("fixture trace").as_slice(),
        [
            "catalog:start",
            "catalog:settle",
            "catalog-provider:start",
            "catalog-provider:settle",
            "status",
        ]
    );

    let second = settle(route.read_catalog(
        Arc::clone(&effects),
        query,
        partition,
        NOW_MILLIS + 1,
        &mut status,
    ))
    .expect("limited fare route response");
    assert_eq!(second.metadata.status, 429);
    assert_eq!(
        *effects
            .catalog_provider_calls
            .lock()
            .expect("catalog provider calls"),
        1
    );
    assert_eq!(
        effects.trace.lock().expect("fixture trace").last(),
        Some(&"status")
    );
    let metadata = second.rate_limit.expect("limited metadata");
    assert_eq!(metadata.policy, PUBLIC_FARE_RATE_LIMIT_POLICY);
    assert!(metadata.hit.is_blocked());
    let headers = metadata.draft8_headers([0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc]);
    assert_eq!(headers.rate_limit, "\"fares\"; r=0; t=60");
    assert_eq!(
        headers.policy,
        "\"fares\"; q=1; w=60; pk=:MTIzNDU2Nzg5YWJj:"
    );
    assert_eq!(headers.retry_after, Some(60));
}

/// Prove a valid decoded quote reaches service before the final status sample.
#[test]
fn quote_route_projects_body_and_awaits_save_before_status() {
    let graph = Graph(&[
        Item::Object(&[
            ("arrivingTerminalId", 1),
            ("departingTerminalId", 2),
            ("tripDate", 3),
            ("lineItems", 4),
        ]),
        Item::String("21"),
        Item::String("16"),
        Item::String("2027-01-20"),
        Item::Array(&[5]),
        Item::Object(&[("fareLineItemId", 6), ("quantity", 7)]),
        Item::Number(101.0),
        Item::Number(1.0),
    ]);
    let route = PublicFareRoute::default();
    let effects = Arc::new(Effects::new());
    let mut status = Status {
        trace: Arc::clone(&effects.trace),
    };
    let response = settle(route.quote(
        Arc::clone(&effects),
        &graph,
        Some(0),
        IpPartition::V4(Ipv4Addr::new(192, 0, 2, 1)),
        NOW_MILLIS,
        &mut status,
    ))
    .expect("quote route response");
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        effects.trace.lock().expect("fixture trace").as_slice(),
        [
            "quote:start",
            "quote:settle",
            "quote-provider:start",
            "quote-provider:settle",
            "quote-save:start",
            "quote-save:settle",
            "status",
        ]
    );
}

/// Keep generated field order tied to the current TypeScript constructor graph.
#[test]
fn generated_wire_schema_is_complete() {
    assert_eq!(PUBLIC_FARE_WIRE_SOURCE_SHA256.len(), 64);
    assert_eq!(
        generated::CURRENT_CATALOG_FIELDS,
        ["catalog", "defaultRates", "state"]
    );
    assert_eq!(
        generated::FRESHNESS_FIELDS,
        [
            "fetchedAt",
            "policyVersion",
            "sourceCacheFlushDate",
            "validFrom",
            "validThrough",
        ]
    );
    assert_eq!(generated::ERROR_ENVELOPE_FIELDS, ["body", "wsfStatus"]);
    assert_eq!(
        generated::DEFAULT_RATES_FIELDS,
        ["passenger", "standardVehicle"]
    );
    assert_eq!(
        generated::LINE_ITEM_SELECTION_FIELDS,
        ["fareLineItemId", "quantity"]
    );
}
