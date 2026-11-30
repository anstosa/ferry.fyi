use std::{
    collections::VecDeque,
    future::{Future, ready},
    pin::Pin,
    sync::{Arc, Mutex},
};

use super::super::fares::FareProviderUnavailableReason;
use super::*;
use crate::contract::{
    FareCatalogKind, FareFreshness, FareNoFareKind, FareQuoteKind, FareTotal, FareTotalType,
};

const NOW_MS: u64 = 1_768_824_000_000;

/// One already-started fixture operation with an immediately available observation.
struct Receipt<T>(Result<T, &'static str>);

impl<T: Send> StartedPublicFareRead for Receipt<T> {
    type Error = &'static str;
    type Output = T;

    /// Settle the result already captured when the effect method was called.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send {
        ready(self.0)
    }
}

/// Mutable inert effects retained behind the production shared-reference boundary.
#[derive(Default)]
struct State {
    catalog_cache: VecDeque<Result<Option<FareCatalogResult>, &'static str>>,
    catalog_provider: VecDeque<Result<FareCatalogProviderOutcome, &'static str>>,
    quote_cache: VecDeque<Result<Vec<FareQuoteCandidate>, &'static str>>,
    quote_provider: VecDeque<Result<FareQuoteProviderOutcome, &'static str>>,
    clocks: VecDeque<u64>,
    diagnostics: Vec<PublicFareDiagnostic>,
    spawned_tasks: usize,
    tasks: VecDeque<Pin<Box<dyn Future<Output = ()> + Send + 'static>>>,
    trace: Vec<String>,
}

struct Effects {
    state: Mutex<State>,
}

impl Effects {
    /// Construct one effect owner with explicit catalog source sequences.
    fn catalogs(
        cache: Vec<Result<Option<FareCatalogResult>, &'static str>>,
        provider: Vec<Result<FareCatalogProviderOutcome, &'static str>>,
    ) -> Self {
        Self {
            state: Mutex::new(State {
                catalog_cache: cache.into(),
                catalog_provider: provider.into(),
                ..State::default()
            }),
        }
    }

    /// Add exact quote store and provider results in invocation order.
    fn with_quotes(
        self,
        cache: Vec<Result<Vec<FareQuoteCandidate>, &'static str>>,
        provider: Vec<Result<FareQuoteProviderOutcome, &'static str>>,
    ) -> Self {
        {
            let mut state = self.state.lock().expect("fixture state");
            state.quote_cache = cache.into();
            state.quote_provider = provider.into();
        }
        self
    }

    /// Add exact clock observations in source invocation order.
    fn with_clocks(self, clocks: Vec<u64>) -> Self {
        self.state.lock().expect("fixture state").clocks = clocks.into();
        self
    }

    /// Copy the complete effect trace after one settled operation.
    fn trace(&self) -> Vec<String> {
        self.state.lock().expect("fixture state").trace.clone()
    }

    /// Remove one runtime-owned task for explicit executor polling.
    fn take_task(&self) -> Option<Pin<Box<dyn Future<Output = ()> + Send + 'static>>> {
        self.state.lock().expect("fixture state").tasks.pop_front()
    }
}

impl PublicFareTaskSpawner for Effects {
    /// Retain an owned task independently from every initiating observer.
    fn spawn_public_fare_task(&self, task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        let mut state = self.state.lock().expect("fixture state");
        state.spawned_tasks += 1;
        state.tasks.push_back(task);
    }
}

impl PublicFareQueryEffects for Effects {
    type Error = &'static str;
    type CatalogRead = Receipt<Option<FareCatalogResult>>;
    type CatalogProviderRead = Receipt<FareCatalogProviderOutcome>;
    type QuoteRead = Receipt<Vec<FareQuoteCandidate>>;
    type QuoteProviderRead = Receipt<FareQuoteProviderOutcome>;
    type SaveRead = Receipt<()>;

    /// Return the next exact observation clock or the fixed fixture fallback.
    fn now_millis(&self) -> u64 {
        let mut state = self.state.lock().expect("fixture state");
        state.trace.push("now".into());
        state.clocks.pop_front().unwrap_or(NOW_MS)
    }

    /// Pop one catalog cache outcome and record its exact route.
    fn find_catalog(&self, request: &FareTripRequest) -> Self::CatalogRead {
        let mut state = self.state.lock().expect("fixture state");
        state.trace.push(format!(
            "catalog-cache:{}:{}",
            request.departing_terminal_id, request.arriving_terminal_id
        ));
        Receipt(state.catalog_cache.pop_front().unwrap_or(Ok(None)))
    }

    /// Record one detached catalog warming request.
    fn warm_catalog_in_background(&self, request: FareTripRequest) {
        self.state
            .lock()
            .expect("fixture state")
            .trace
            .push(format!("catalog-warm:{}", request.departing_terminal_id));
    }

    /// Pop one live catalog result.
    fn fetch_catalog(&self, request: &FareTripRequest) -> Self::CatalogProviderRead {
        let mut state = self.state.lock().expect("fixture state");
        state.trace.push(format!(
            "catalog-provider:{}:{}",
            request.departing_terminal_id, request.arriving_terminal_id
        ));
        Receipt(
            state
                .catalog_provider
                .pop_front()
                .unwrap_or(Err("missing catalog provider fixture")),
        )
    }

    /// Record best-effort catalog persistence.
    fn save_catalog(&self, _: &PublicFareCatalogOutcome) -> Self::SaveRead {
        self.state
            .lock()
            .expect("fixture state")
            .trace
            .push("catalog-save".into());
        Receipt(Err("ignored catalog save failure"))
    }

    /// Pop exact policy-projected quote candidates.
    fn find_quote_candidates(&self, request: &FareQuoteRequest) -> Self::QuoteRead {
        let id = request
            .line_items
            .first()
            .map_or(0.0, |selection| selection.fare_line_item_id);
        let mut state = self.state.lock().expect("fixture state");
        state.trace.push(format!("quote-cache:{id}"));
        Receipt(state.quote_cache.pop_front().unwrap_or(Ok(Vec::new())))
    }

    /// Record detached quote warming.
    fn warm_quote_in_background(&self, request: FareQuoteRequest) {
        self.state
            .lock()
            .expect("fixture state")
            .trace
            .push(format!(
                "quote-warm:{}",
                request.line_items[0].fare_line_item_id
            ));
    }

    /// Pop one provider quote result.
    fn fetch_quote(&self, request: &FareQuoteRequest) -> Self::QuoteProviderRead {
        let id = request
            .line_items
            .first()
            .map_or(0.0, |selection| selection.fare_line_item_id);
        let mut state = self.state.lock().expect("fixture state");
        state.trace.push(format!("quote-provider:{id}"));
        Receipt(
            state
                .quote_provider
                .pop_front()
                .unwrap_or(Err("missing quote provider fixture")),
        )
    }

    /// Record best-effort quote persistence.
    fn save_quote(&self, _: &FareQuote) -> Self::SaveRead {
        self.state
            .lock()
            .expect("fixture state")
            .trace
            .push("quote-save".into());
        Receipt(Err("ignored quote save failure"))
    }

    /// Retain only the already-sanitized diagnostic.
    fn warn_default_rate_failure(&self, diagnostic: PublicFareDiagnostic) {
        self.state
            .lock()
            .expect("fixture state")
            .diagnostics
            .push(diagnostic);
    }
}

/// Poll one fixture future that is fully inert and immediately settled.
fn run<T>(future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    // drain only the cooperative yields used to expose independently started effects.
    loop {
        match future
            .as_mut()
            .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
        {
            Poll::Ready(output) => return output,
            Poll::Pending => {}
        }
    }
}

/// Poll one observer while independently draining tasks retained by the fixture runtime.
fn run_with_tasks<T>(effects: &Effects, future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    // poll the observer and its separately owned work until the observer settles.
    loop {
        if let Poll::Ready(output) = future
            .as_mut()
            .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
        {
            return output;
        }
        // source receipts may cooperatively yield before enrichment issues its task.
        if let Some(task) = effects.take_task() {
            run(task);
        }
    }
}

/// Construct one exact trip request.
fn trip(departing: &str, arriving: &str, round_trip: bool) -> FareTripRequest {
    FareTripRequest {
        arriving_terminal_id: arriving.into(),
        departing_terminal_id: departing.into(),
        round_trip,
        trip_date: "2026-01-20".into(),
    }
}

/// Construct source freshness relative to the fixed fixture clock.
fn freshness(age_seconds: f64) -> FareFreshness {
    FareFreshness {
        fetched_at: NOW_MS as f64 / 1_000.0 - age_seconds,
        policy_version: "policy-1".into(),
        source_cache_flush_date: Some("generation-1".into()),
        valid_from: "2026-01-01".into(),
        valid_through: "2026-12-31".into(),
    }
}

/// Construct a catalog with the two strict source labels.
fn catalog(request: FareTripRequest, age_seconds: f64) -> FareCatalog {
    FareCatalog {
        collection_description: None,
        fares: vec![
            FareLineItem {
                amount: 11.35,
                category: "Passenger".into(),
                direction_independent: false,
                id: 101.0,
                label: "Adult (age 19 – 64)".into(),
            },
            FareLineItem {
                amount: 40.5,
                category: "Vehicle".into(),
                direction_independent: false,
                id: 201.0,
                label: "Vehicle Under 22’ (standard veh) & Driver".into(),
            },
        ],
        freshness: freshness(age_seconds),
        kind: FareCatalogKind::Catalog,
        request,
    }
}

/// Construct one exact quote with explicit depart and total source evidence.
fn quote(request: FareQuoteRequest, age_seconds: f64) -> FareQuote {
    let vehicle = request.line_items[0].fare_line_item_id == 201.0;
    let one_way = if vehicle { 20.25 } else { 11.35 };
    let mut totals = vec![FareTotal {
        amount: one_way,
        brief_description: "Depart".into(),
        description: "Departure fare".into(),
        r#type: if request.round_trip {
            FareTotalType::Depart
        } else {
            FareTotalType::Total
        },
    }];
    // true-mode quotes retain one explicit total independently from departure.
    if request.round_trip {
        totals.push(FareTotal {
            amount: if vehicle { 40.5 } else { 11.35 },
            brief_description: "Total".into(),
            description: "Round-trip total".into(),
            r#type: FareTotalType::Total,
        });
    }
    FareQuote {
        freshness: freshness(age_seconds),
        kind: FareQuoteKind::Quote,
        request,
        totals,
    }
}

/// Construct one policy-eligible stored quote candidate.
fn candidate(quote: FareQuote) -> FareQuoteCandidate {
    FareQuoteCandidate {
        policy: super::super::fares::FareQuotePolicyDecision::Eligible {
            fare_collected: true,
            policy_version: quote.freshness.policy_version.clone(),
            round_trip: quote.request.round_trip,
        },
        quote: Box::new(quote),
    }
}

/// Execute one default-rate lookup through the concrete retained task owner.
fn run_default_rates(
    effects: Arc<Effects>,
    outcome: PublicFareCatalogOutcome,
    request: FareTripRequest,
) -> Arc<Option<FareDefaultRates>> {
    let tasks = Arc::new(PublicFareDefaultRateTasks::default());
    run_with_tasks(
        effects.as_ref(),
        get_public_fare_default_rates(
            tasks,
            Arc::clone(&effects),
            Arc::new(outcome),
            Arc::new(request),
        ),
    )
}

/// Fresh and aged cache values avoid blocking provider work and warm only when due.
#[test]
fn catalog_cache_preserves_immediate_serve_and_detached_warm() {
    let request = trip("16", "21", false);
    let effects = Effects::catalogs(
        vec![Ok(Some(FareCatalogResult::Catalog(Box::new(catalog(
            request.clone(),
            super::super::fares::FARE_CACHE_FRESH_SECONDS,
        )))))],
        Vec::new(),
    )
    .with_clocks(vec![NOW_MS - 1_000, NOW_MS]);
    let result = run(get_public_fare_catalog(&effects, &request)).expect("cached catalog");
    assert!(matches!(result, PublicFareCatalogOutcome::Catalog(_)));
    assert_eq!(
        effects.trace(),
        ["catalog-cache:16:21", "now", "now", "catalog-warm:16"]
    );
}

/// Cache and persistence failures cannot suppress a current provider catalog.
#[test]
fn catalog_cache_and_save_failures_fall_through_without_masking() {
    let request = trip("16", "21", false);
    let effects = Effects::catalogs(
        vec![Err("cache secret")],
        vec![Ok(FareCatalogProviderOutcome::Catalog(Box::new(catalog(
            request.clone(),
            0.0,
        ))))],
    );
    let result = run(get_public_fare_catalog(&effects, &request)).expect("provider catalog");
    assert!(matches!(result, PublicFareCatalogOutcome::Catalog(_)));
    assert_eq!(
        effects.trace(),
        [
            "catalog-cache:16:21",
            "catalog-provider:16:21",
            "catalog-save",
        ]
    );
}

/// Quote selection and warming use three distinct source clock observations.
#[test]
fn quote_cache_crosses_fresh_threshold_only_at_warm_observation() {
    let request = FareQuoteRequest {
        arriving_terminal_id: "21".into(),
        departing_terminal_id: "16".into(),
        line_items: vec![FareLineItemSelection {
            fare_line_item_id: 101.0,
            quantity: 1.0,
        }],
        round_trip: false,
        trip_date: "2026-01-20".into(),
    };
    let cached = candidate(quote(
        request.clone(),
        super::super::fares::FARE_CACHE_FRESH_SECONDS,
    ));
    let effects = Effects::catalogs(Vec::new(), Vec::new())
        .with_quotes(vec![Ok(vec![cached])], Vec::new())
        .with_clocks(vec![NOW_MS - 2_000, NOW_MS - 1_000, NOW_MS]);
    let result = run(get_public_fare_quote(&effects, &request)).expect("cached quote");
    assert!(matches!(result, PublicFareQuoteOutcome::Stale { .. }));
    assert_eq!(
        effects.trace(),
        ["quote-cache:101", "now", "now", "now", "quote-warm:101"]
    );
}

/// Only upstream unavailability performs the second historical quote read.
#[test]
fn quote_provider_upstream_failure_uses_exact_stale_fallback() {
    let request = FareQuoteRequest {
        arriving_terminal_id: "21".into(),
        departing_terminal_id: "16".into(),
        line_items: vec![FareLineItemSelection {
            fare_line_item_id: 101.0,
            quantity: 1.0,
        }],
        round_trip: true,
        trip_date: "2026-01-20".into(),
    };
    let stale = quote(request.clone(), 8.0 * 24.0 * 60.0 * 60.0);
    let effects = Effects::catalogs(Vec::new(), Vec::new()).with_quotes(
        vec![Ok(Vec::new()), Ok(vec![candidate(stale.clone())])],
        vec![Ok(FareQuoteProviderOutcome::Unavailable(
            FareProviderUnavailableReason::UpstreamUnavailable,
        ))],
    );
    let result = run(get_public_fare_quote(&effects, &request)).expect("stale quote");
    let PublicFareQuoteOutcome::Stale { quote, stale_at } = result else {
        panic!("expected stale fallback");
    };
    assert_eq!(stale_at, stale.freshness.fetched_at);
    assert_eq!(quote.request, request);
    assert_eq!(
        effects.trace(),
        [
            "quote-cache:101",
            "quote-provider:101",
            "quote-cache:101",
            "now"
        ]
    );
}

/// Catalog enrichment starts both category reads and publishes only explicit totals.
#[test]
fn enriched_catalog_owns_exact_default_rates_and_task_identity() {
    let request = trip("16", "21", true);
    let producer = catalog(request.clone(), 0.0);
    let passenger_request = FareQuoteRequest {
        arriving_terminal_id: "21".into(),
        departing_terminal_id: "16".into(),
        line_items: vec![FareLineItemSelection {
            fare_line_item_id: 101.0,
            quantity: 1.0,
        }],
        round_trip: true,
        trip_date: request.trip_date.clone(),
    };
    let vehicle_request = FareQuoteRequest {
        line_items: vec![FareLineItemSelection {
            fare_line_item_id: 201.0,
            quantity: 1.0,
        }],
        ..passenger_request.clone()
    };
    let effects = Arc::new(
        Effects::catalogs(
            vec![Ok(Some(FareCatalogResult::Catalog(Box::new(producer))))],
            Vec::new(),
        )
        .with_quotes(
            vec![Ok(Vec::new()), Ok(Vec::new())],
            vec![
                Ok(FareQuoteProviderOutcome::Quote(Box::new(quote(
                    passenger_request,
                    0.0,
                )))),
                Ok(FareQuoteProviderOutcome::Quote(Box::new(quote(
                    vehicle_request,
                    0.0,
                )))),
            ],
        ),
    );
    let tasks = Arc::new(PublicFareDefaultRateTasks::default());
    let enriched = run_with_tasks(
        &effects,
        get_enriched_public_fare_catalog(tasks, Arc::clone(&effects), Arc::new(request.clone())),
    )
    .expect("enriched catalog");
    let rates = enriched
        .default_rates
        .as_ref()
        .as_ref()
        .expect("published rates");
    assert_eq!(
        rates.passenger.one_way.as_ref().expect("passenger").amount,
        11.35
    );
    assert_eq!(
        rates
            .standard_vehicle
            .round_trip
            .as_ref()
            .expect("vehicle total")
            .amount,
        40.5
    );
    let key = default_rate_key(enriched.outcome.as_ref(), &request).expect("task key");
    assert_eq!(key.input, FareRequestKey::from(&request));
    let state = effects.state.lock().expect("fixture state");
    assert_eq!(state.spawned_tasks, 1);
    assert_eq!(
        state.trace,
        [
            "catalog-cache:16:21",
            "now",
            "now",
            "quote-cache:101",
            "quote-cache:201",
            "quote-provider:101",
            "quote-provider:201",
            "quote-save",
            "quote-save",
        ]
    );
}

/// Active work survives its initiating observer, coalesces, cleans up, and can run again.
#[test]
fn retained_task_owner_survives_cancellation_and_releases_settled_key() {
    let request = trip("16", "21", false);
    let passenger_request = FareQuoteRequest {
        arriving_terminal_id: "21".into(),
        departing_terminal_id: "16".into(),
        line_items: vec![FareLineItemSelection {
            fare_line_item_id: 101.0,
            quantity: 1.0,
        }],
        round_trip: false,
        trip_date: request.trip_date.clone(),
    };
    let vehicle_request = FareQuoteRequest {
        line_items: vec![FareLineItemSelection {
            fare_line_item_id: 201.0,
            quantity: 1.0,
        }],
        ..passenger_request.clone()
    };
    let effects = Arc::new(Effects::catalogs(Vec::new(), Vec::new()).with_quotes(
        vec![
            Ok(Vec::new()),
            Ok(Vec::new()),
            Ok(Vec::new()),
            Ok(Vec::new()),
        ],
        vec![
            Ok(FareQuoteProviderOutcome::Quote(Box::new(quote(
                passenger_request.clone(),
                0.0,
            )))),
            Ok(FareQuoteProviderOutcome::Quote(Box::new(quote(
                vehicle_request.clone(),
                0.0,
            )))),
            Ok(FareQuoteProviderOutcome::Quote(Box::new(quote(
                passenger_request,
                0.0,
            )))),
            Ok(FareQuoteProviderOutcome::Quote(Box::new(quote(
                vehicle_request,
                0.0,
            )))),
        ],
    ));
    let tasks = Arc::new(PublicFareDefaultRateTasks::default());
    let outcome = Arc::new(PublicFareCatalogOutcome::Catalog(Box::new(catalog(
        request.clone(),
        0.0,
    ))));
    let request = Arc::new(request);
    let mut initiating = Box::pin(get_public_fare_default_rates(
        Arc::clone(&tasks),
        Arc::clone(&effects),
        Arc::clone(&outcome),
        Arc::clone(&request),
    ));
    assert!(matches!(
        initiating
            .as_mut()
            .poll(&mut std::task::Context::from_waker(std::task::Waker::noop())),
        Poll::Pending
    ));
    drop(initiating);

    let mut joined = Box::pin(get_public_fare_default_rates(
        Arc::clone(&tasks),
        Arc::clone(&effects),
        Arc::clone(&outcome),
        Arc::clone(&request),
    ));
    assert!(matches!(
        joined
            .as_mut()
            .poll(&mut std::task::Context::from_waker(std::task::Waker::noop())),
        Poll::Pending
    ));
    assert_eq!(
        effects.state.lock().expect("fixture state").spawned_tasks,
        1
    );
    run(effects.take_task().expect("retained first task"));
    let first = run(joined);
    assert!(first.as_ref().is_some());

    let mut fresh = Box::pin(get_public_fare_default_rates(
        tasks,
        Arc::clone(&effects),
        outcome,
        request,
    ));
    assert!(matches!(
        fresh
            .as_mut()
            .poll(&mut std::task::Context::from_waker(std::task::Waker::noop())),
        Poll::Pending
    ));
    assert_eq!(
        effects.state.lock().expect("fixture state").spawned_tasks,
        2
    );
    run(effects.take_task().expect("retained fresh task"));
    let second = run(fresh);
    assert!(second.as_ref().is_some());
    assert_eq!(
        effects.trace(),
        [
            "quote-cache:101",
            "quote-cache:201",
            "quote-provider:101",
            "quote-provider:201",
            "quote-save",
            "quote-save",
            "quote-cache:101",
            "quote-cache:201",
            "quote-provider:101",
            "quote-provider:201",
            "quote-save",
            "quote-save",
        ]
    );
}

/// One failed category leaves independent published evidence and only safe diagnostics.
#[test]
fn category_failure_is_sanitized_without_erasing_other_rates() {
    let request = trip("16", "21", true);
    let producer = catalog(request.clone(), 0.0);
    let vehicle_request = FareQuoteRequest {
        arriving_terminal_id: "21".into(),
        departing_terminal_id: "16".into(),
        line_items: vec![FareLineItemSelection {
            fare_line_item_id: 201.0,
            quantity: 1.0,
        }],
        round_trip: true,
        trip_date: request.trip_date.clone(),
    };
    let effects = Arc::new(Effects::catalogs(Vec::new(), Vec::new()).with_quotes(
        vec![Ok(Vec::new()), Ok(Vec::new())],
        vec![
            Err("apiaccesscode=secret"),
            Ok(FareQuoteProviderOutcome::Quote(Box::new(quote(
                vehicle_request,
                0.0,
            )))),
        ],
    ));
    let rates = run_default_rates(
        Arc::clone(&effects),
        PublicFareCatalogOutcome::Catalog(Box::new(producer)),
        request,
    );
    let rates = rates.as_ref().as_ref().expect("remaining vehicle rates");
    assert!(rates.passenger.one_way.is_none());
    assert_eq!(
        rates
            .standard_vehicle
            .round_trip
            .as_ref()
            .expect("vehicle")
            .amount,
        40.5
    );
    let state = effects.state.lock().expect("fixture state");
    assert_eq!(state.diagnostics.len(), 1);
    assert_eq!(
        state.diagnostics[0].kind,
        PublicFareDiagnosticKind::PassengerRate
    );
    assert!(!format!("{:?}", state.diagnostics).contains("secret"));
}

/// Explicit no-fare zero remains even when reverse pricing is unavailable.
#[test]
fn no_fare_outbound_zero_survives_reverse_policy_gap() {
    let request = trip("21", "16", true);
    let no_fare = FareNoFare {
        freshness: freshness(60.0),
        kind: FareNoFareKind::NoFare,
        message: Some("No fare".into()),
        request: request.clone(),
        source_url: None,
    };
    let effects = Arc::new(Effects::catalogs(
        vec![Ok(None)],
        vec![Ok(FareCatalogProviderOutcome::Unavailable(
            FareProviderUnavailableReason::Policy,
        ))],
    ));
    let rates = run_default_rates(
        Arc::clone(&effects),
        PublicFareCatalogOutcome::NoFare(Box::new(no_fare)),
        request,
    );
    let rates = rates.as_ref().as_ref().expect("explicit no-fare rates");
    assert_eq!(rates.passenger.one_way.as_ref().expect("zero").amount, 0.0);
    assert!(rates.passenger.round_trip.is_none());
    assert_eq!(
        effects.trace(),
        ["catalog-cache:16:21", "catalog-provider:16:21"]
    );
}

/// A priced reverse catalog contributes only its explicit round-trip totals.
#[test]
fn no_fare_outbound_combines_zero_with_reverse_totals() {
    let outbound = trip("21", "16", true);
    let reverse_trip = trip("16", "21", true);
    let reverse_catalog = catalog(reverse_trip.clone(), 0.0);
    let passenger = FareQuoteRequest {
        arriving_terminal_id: "21".into(),
        departing_terminal_id: "16".into(),
        line_items: vec![FareLineItemSelection {
            fare_line_item_id: 101.0,
            quantity: 1.0,
        }],
        round_trip: true,
        trip_date: reverse_trip.trip_date.clone(),
    };
    let vehicle = FareQuoteRequest {
        line_items: vec![FareLineItemSelection {
            fare_line_item_id: 201.0,
            quantity: 1.0,
        }],
        ..passenger.clone()
    };
    let effects = Arc::new(
        Effects::catalogs(
            vec![Ok(Some(FareCatalogResult::Catalog(Box::new(
                reverse_catalog,
            ))))],
            Vec::new(),
        )
        .with_quotes(
            vec![Ok(Vec::new()), Ok(Vec::new())],
            vec![
                Ok(FareQuoteProviderOutcome::Quote(Box::new(quote(
                    passenger, 0.0,
                )))),
                Ok(FareQuoteProviderOutcome::Quote(Box::new(quote(
                    vehicle, 0.0,
                )))),
            ],
        ),
    );
    let no_fare = FareNoFare {
        freshness: freshness(60.0),
        kind: FareNoFareKind::NoFare,
        message: Some("No fare".into()),
        request: outbound.clone(),
        source_url: None,
    };
    let rates = run_default_rates(
        Arc::clone(&effects),
        PublicFareCatalogOutcome::NoFare(Box::new(no_fare)),
        outbound,
    );
    let rates = rates.as_ref().as_ref().expect("reverse rates");
    assert_eq!(rates.passenger.one_way.as_ref().expect("zero").amount, 0.0);
    assert_eq!(
        rates
            .standard_vehicle
            .round_trip
            .as_ref()
            .expect("reverse total")
            .amount,
        40.5
    );
    assert_eq!(
        effects.trace(),
        [
            "catalog-cache:16:21",
            "now",
            "now",
            "quote-cache:101",
            "quote-cache:201",
            "quote-provider:101",
            "quote-provider:201",
            "quote-save",
            "quote-save",
        ]
    );
}

/// Duplicate strict labels and invalid ids never start quote effects.
#[test]
fn ambiguous_or_invalid_defaults_remain_unpublished() {
    let request = trip("16", "21", false);
    let mut producer = catalog(request.clone(), 0.0);
    producer.fares.push(producer.fares[0].clone());
    producer.fares[1].id = -1.0;
    let effects = Arc::new(Effects::catalogs(Vec::new(), Vec::new()));
    let rates = run_default_rates(
        Arc::clone(&effects),
        PublicFareCatalogOutcome::Catalog(Box::new(producer)),
        request,
    );
    assert!(rates.as_ref().is_none());
    assert!(effects.trace().is_empty());
}

/// Unavailable outcomes never allocate or join enrichment work.
#[test]
fn unavailable_catalog_skips_default_rate_task_owner() {
    let effects = Arc::new(Effects::catalogs(Vec::new(), Vec::new()));
    let rates = run_default_rates(
        Arc::clone(&effects),
        PublicFareCatalogOutcome::Unavailable(FareProviderUnavailableReason::InvalidSource),
        trip("16", "21", false),
    );
    assert!(rates.as_ref().is_none());
    assert_eq!(
        effects.state.lock().expect("fixture state").spawned_tasks,
        0
    );
}
