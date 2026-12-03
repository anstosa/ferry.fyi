//! Own the actual public fare cache, provider, enrichment, and detached-work order.

use std::{future::Future, pin::pin, sync::Arc, task::Poll};

use crate::contract::{
    FareCatalog, FareDefaultRate, FareDefaultRateComparison, FareDefaultRateState,
    FareDefaultRates, FareLineItem, FareLineItemSelection, FareNoFare, FareQuote, FareQuoteRequest,
    FareTotalType, FareTripRequest,
};

use super::fares::{
    FARE_CACHE_FRESH_SECONDS, FARE_CACHE_STALE_SECONDS, FareCatalogFetchDecision,
    FareCatalogProviderOutcome, FareCatalogResult, FareProviderUnavailableReason,
    FareQuoteCandidate, FareQuoteFetchDecision, FareQuotePolicyDecision, FareQuoteProviderOutcome,
    PublicFareCatalogOutcome, PublicFareQuoteOutcome, canonical_fare_selections,
    complete_fare_catalog_fetch, complete_fare_quote_fetch, fare_quote_cache_lookup_required,
};
use super::public_fare_task_owner::{PublicFareTaskOwner, PublicFareTaskSpawner};

/// One sanitized diagnostic class emitted without provider or credential detail.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicFareDiagnosticKind {
    PassengerRate,
    ReverseCatalog,
    StandardVehicleRate,
}

/// Safe request context retained for an exceptional default-rate failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicFareDiagnostic {
    pub arriving_terminal_id: String,
    pub departing_terminal_id: String,
    pub kind: PublicFareDiagnosticKind,
    pub trip_date: String,
}

/// Normalize JavaScript JSON number identity for active-work coalescing.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PublicFareKeyNumber {
    Finite(u64),
    Null,
    Zero,
}

impl PublicFareKeyNumber {
    /// Match JSON.stringify for finite values, non-finite values, and signed zero.
    fn from_number(value: f64) -> Self {
        // JSON writes all non-finite numbers as null.
        if !value.is_finite() {
            return Self::Null;
        }
        // JSON erases the sign of zero.
        if value == 0.0 {
            return Self::Zero;
        }
        Self::Finite(value.to_bits())
    }
}

/// One canonical selection retained in an active default-rate task key.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PublicFareSelectionKey {
    pub fare_line_item_id: PublicFareKeyNumber,
    pub quantity: PublicFareKeyNumber,
}

/// Distinguish catalog and no-fare producer identity in coalescing keys.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PublicFareProducerKind {
    Catalog,
    NoFare,
}

/// Exact request and producer generation identity for one active enrichment.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PublicFareDefaultRateKey {
    pub input: FareRequestKey,
    pub kind: PublicFareProducerKind,
    pub passenger: Option<Vec<PublicFareSelectionKey>>,
    pub producer: FareRequestKey,
    pub producer_fetched_at: PublicFareKeyNumber,
    pub producer_policy_version: String,
    pub producer_source_cache_flush_date: Option<String>,
    pub producer_valid_from: String,
    pub producer_valid_through: String,
    pub standard_vehicle: Option<Vec<PublicFareSelectionKey>>,
}

/// Hashable request identity matching the source tuple order and values.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct FareRequestKey {
    pub arriving_terminal_id: String,
    pub departing_terminal_id: String,
    pub round_trip: bool,
    pub trip_date: String,
}

impl From<&FareTripRequest> for FareRequestKey {
    /// Retain the four exact source request fields without JSON allocation.
    fn from(value: &FareTripRequest) -> Self {
        Self {
            arriving_terminal_id: value.arriving_terminal_id.clone(),
            departing_terminal_id: value.departing_terminal_id.clone(),
            round_trip: value.round_trip,
            trip_date: value.trip_date.clone(),
        }
    }
}

/// Operational failures remain private while callers distinguish effect and adapter rejection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PublicFareServiceFailure<E> {
    Effect(E),
    ProviderFailed,
}

/// One complete owned fare result ready for an API response or SSR callback.
#[derive(Clone, Debug, PartialEq)]
pub struct EnrichedPublicFareCatalog {
    pub default_rates: Arc<Option<FareDefaultRates>>,
    pub outcome: Arc<PublicFareCatalogOutcome>,
}

/// Concrete exact-key owner for active default-rate calculations.
pub type PublicFareDefaultRateTasks =
    PublicFareTaskOwner<PublicFareDefaultRateKey, Option<FareDefaultRates>>;

/// A source operation already started before its observer is awaited.
pub trait StartedPublicFareRead {
    type Error;
    type Output;

    /// Observe completion without transferring operation initiation into the future.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send;
}

/// Actual cache, WSF adapter, detached warming, persistence, and task-owner effects.
pub trait PublicFareQueryEffects: PublicFareTaskSpawner + Sync {
    type Error: Send;
    type CatalogRead: StartedPublicFareRead<Output = Option<FareCatalogResult>, Error = Self::Error>
        + Send;
    type CatalogProviderRead: StartedPublicFareRead<Output = FareCatalogProviderOutcome, Error = Self::Error>
        + Send;
    type QuoteRead: StartedPublicFareRead<Output = Vec<FareQuoteCandidate>, Error = Self::Error>
        + Send;
    type QuoteProviderRead: StartedPublicFareRead<Output = FareQuoteProviderOutcome, Error = Self::Error>
        + Send;
    type SaveRead: StartedPublicFareRead<Output = (), Error = Self::Error> + Send;

    /// Sample the service clock after a successful cache read.
    fn now_millis(&self) -> u64;

    /// Read one exact cached catalog or policy-declared no-fare value.
    fn find_catalog(&self, request: &FareTripRequest) -> Self::CatalogRead;

    /// Start an aged catalog refresh without joining it to the response.
    fn warm_catalog_in_background(&self, request: FareTripRequest);

    /// Execute one live official catalog lookup through the accepted WSF adapter.
    fn fetch_catalog(&self, request: &FareTripRequest) -> Self::CatalogProviderRead;

    /// Persist one current official catalog/no-fare value as a best-effort side effect.
    fn save_catalog(&self, outcome: &PublicFareCatalogOutcome) -> Self::SaveRead;

    /// Read exact quote candidates with their already-reviewed collection policy decision.
    fn find_quote_candidates(&self, request: &FareQuoteRequest) -> Self::QuoteRead;

    /// Start an aged exact quote refresh without joining it to the response.
    fn warm_quote_in_background(&self, request: FareQuoteRequest);

    /// Execute one live official quote lookup through the accepted WSF adapter.
    fn fetch_quote(&self, request: &FareQuoteRequest) -> Self::QuoteProviderRead;

    /// Persist one current official quote as a best-effort side effect.
    fn save_quote(&self, quote: &FareQuote) -> Self::SaveRead;

    /// Emit only inert request context for an exceptional enrichment failure.
    fn warn_default_rate_failure(&self, diagnostic: PublicFareDiagnostic);
}

/// Execute the source cache/provider/save order for one public catalog request.
pub async fn get_public_fare_catalog<E: PublicFareQueryEffects>(
    effects: &E,
    request: &FareTripRequest,
) -> Result<PublicFareCatalogOutcome, PublicFareServiceFailure<E::Error>> {
    // cache outages deliberately fall through to the live official source.
    let cached = settle_started(effects.find_catalog(request).settle())
        .await
        .unwrap_or_default();
    // a present cache value receives the source's separate eligibility observation.
    if let Some(result) = cached {
        let eligibility_now = effects.now_millis();
        // only usable cache truth receives the later warm-threshold observation.
        if cached_result_is_usable(result.fetched_at(), eligibility_now) {
            let warm_now = effects.now_millis();
            // usable aged cache truth returns immediately while warming detaches.
            if cache_age_seconds(result.fetched_at(), warm_now) >= FARE_CACHE_FRESH_SECONDS {
                effects.warm_catalog_in_background(request.clone());
            }
            return Ok(public_catalog_outcome(result));
        }
    }
    let provider = effects.fetch_catalog(request).settle();
    let provider = settle_started(provider)
        .await
        .map_err(PublicFareServiceFailure::Effect)?;
    match complete_fare_catalog_fetch(provider) {
        FareCatalogFetchDecision::Completed {
            outcome,
            should_persist,
        } => {
            // persistence cannot suppress a current official result.
            if should_persist {
                let _ = settle_started(effects.save_catalog(&outcome).settle()).await;
            }
            Ok(outcome)
        }
        FareCatalogFetchDecision::Failed => Err(PublicFareServiceFailure::ProviderFailed),
    }
}

/// Execute exact quote cache/provider/stale-fallback order for one quote request.
pub async fn get_public_fare_quote<E: PublicFareQueryEffects>(
    effects: &E,
    request: &FareQuoteRequest,
) -> Result<PublicFareQuoteOutcome, PublicFareServiceFailure<E::Error>> {
    let candidates = if fare_quote_cache_lookup_required(request) {
        // the first store outage falls through to the provider.
        settle_started(effects.find_quote_candidates(request).settle())
            .await
            .ok()
    } else {
        None
    };
    // preserve store order and each source clock observation while finding one usable quote.
    if let Some(candidates) = candidates {
        for candidate in candidates {
            let _eligibility_now = effects.now_millis();
            // source short-circuiting avoids a usability clock read for rejected candidates.
            if quote_candidate_is_exact_and_eligible(&candidate, request) {
                let usability_now = effects.now_millis();
                // only a usable candidate receives the distinct warm-threshold observation.
                if cached_result_is_usable(candidate.quote.freshness.fetched_at, usability_now) {
                    let warm_now = effects.now_millis();
                    let fetched_at = candidate.quote.freshness.fetched_at;
                    // warm aged usable quotes without joining response completion to the refresh.
                    if cache_age_seconds(fetched_at, warm_now) >= FARE_CACHE_FRESH_SECONDS {
                        effects.warm_quote_in_background(request.clone());
                        return Ok(PublicFareQuoteOutcome::Stale {
                            quote: candidate.quote,
                            stale_at: fetched_at,
                        });
                    }
                    return Ok(PublicFareQuoteOutcome::Current(candidate.quote));
                }
            }
        }
    }
    fetch_public_fare_quote(effects, request).await
}

/// Complete one live quote and, only for upstream unavailability, retry historical cache.
async fn fetch_public_fare_quote<E: PublicFareQueryEffects>(
    effects: &E,
    request: &FareQuoteRequest,
) -> Result<PublicFareQuoteOutcome, PublicFareServiceFailure<E::Error>> {
    let provider = effects.fetch_quote(request).settle();
    let provider = settle_started(provider)
        .await
        .map_err(PublicFareServiceFailure::Effect)?;
    match complete_fare_quote_fetch(provider) {
        FareQuoteFetchDecision::Completed {
            outcome,
            should_persist,
        } => {
            // only a current official quote is cacheable here.
            if should_persist && let PublicFareQuoteOutcome::Current(quote) = &outcome {
                let _ = settle_started(effects.save_quote(quote).settle()).await;
            }
            Ok(outcome)
        }
        FareQuoteFetchDecision::NeedsStaleFallback => {
            let candidates =
                match settle_started(effects.find_quote_candidates(request).settle()).await {
                    // a failed fallback store read remains typed upstream unavailability.
                    Ok(candidates) => candidates,
                    Err(_) => {
                        return Ok(PublicFareQuoteOutcome::Unavailable(
                            FareProviderUnavailableReason::UpstreamUnavailable,
                        ));
                    }
                };
            // historical fallback observes policy time once per candidate without an age limit.
            for candidate in candidates {
                let _eligibility_now = effects.now_millis();
                // the first exact reviewed-policy match retains store order.
                if quote_candidate_is_exact_and_eligible(&candidate, request) {
                    let stale_at = candidate.quote.freshness.fetched_at;
                    return Ok(PublicFareQuoteOutcome::Stale {
                        quote: candidate.quote,
                        stale_at,
                    });
                }
            }
            Ok(PublicFareQuoteOutcome::Unavailable(
                FareProviderUnavailableReason::UpstreamUnavailable,
            ))
        }
        FareQuoteFetchDecision::Failed => Err(PublicFareServiceFailure::ProviderFailed),
    }
}

/// Enrich one catalog outcome using exact active-work identity and source calculations.
pub async fn get_public_fare_default_rates<E>(
    tasks: Arc<PublicFareDefaultRateTasks>,
    effects: Arc<E>,
    outcome: Arc<PublicFareCatalogOutcome>,
    request: Arc<FareTripRequest>,
) -> Arc<Option<FareDefaultRates>>
where
    E: PublicFareQueryEffects + Send + 'static,
{
    let Some(key) = default_rate_key(&outcome, &request) else {
        return Arc::new(None);
    };
    let task_effects = Arc::clone(&effects);
    tasks
        .join_or_issue(effects.as_ref(), key, async move {
            calculate_default_rates(task_effects.as_ref(), outcome.as_ref(), request.as_ref()).await
        })
        .await
}

/// Return one owned catalog plus enrichment without cloning its producer value.
pub async fn get_enriched_public_fare_catalog<E>(
    tasks: Arc<PublicFareDefaultRateTasks>,
    effects: Arc<E>,
    request: Arc<FareTripRequest>,
) -> Result<EnrichedPublicFareCatalog, PublicFareServiceFailure<E::Error>>
where
    E: PublicFareQueryEffects + Send + 'static,
{
    let outcome = Arc::new(get_public_fare_catalog(effects.as_ref(), request.as_ref()).await?);
    let default_rates =
        get_public_fare_default_rates(tasks, Arc::clone(&effects), Arc::clone(&outcome), request)
            .await;
    Ok(EnrichedPublicFareCatalog {
        default_rates,
        outcome,
    })
}

/// Calculate catalog rates or explicit no-fare zero plus reverse totals.
async fn calculate_default_rates<E: PublicFareQueryEffects>(
    effects: &E,
    outcome: &PublicFareCatalogOutcome,
    input: &FareTripRequest,
) -> Option<FareDefaultRates> {
    match outcome {
        PublicFareCatalogOutcome::Catalog(catalog) => {
            let rates = catalog_default_rates(effects, catalog).await;
            has_published_rate(&rates).then_some(rates)
        }
        PublicFareCatalogOutcome::NoFare(no_fare) => {
            Some(no_fare_default_rates(effects, no_fare, input).await)
        }
        PublicFareCatalogOutcome::Unavailable(_) => None,
    }
}

/// Start both public default quote categories before awaiting either result.
async fn catalog_default_rates<E: PublicFareQueryEffects>(
    effects: &E,
    catalog: &FareCatalog,
) -> FareDefaultRates {
    let passenger =
        catalog_rate_comparison(effects, catalog, PublicFareDiagnosticKind::PassengerRate);
    let vehicle = catalog_rate_comparison(
        effects,
        catalog,
        PublicFareDiagnosticKind::StandardVehicleRate,
    );
    let (passenger, standard_vehicle) = join_two(passenger, vehicle).await;
    FareDefaultRates {
        passenger,
        standard_vehicle,
    }
}

/// Price one exact category while degrading only that category on failure.
async fn catalog_rate_comparison<E: PublicFareQueryEffects>(
    effects: &E,
    catalog: &FareCatalog,
    kind: PublicFareDiagnosticKind,
) -> FareDefaultRateComparison {
    let Some(selections) = default_selections(&catalog.fares, kind) else {
        return unavailable_rate_comparison();
    };
    // selected ids must remain members of the exact producer catalog.
    if !selections_match_catalog(catalog, &selections) {
        return unavailable_rate_comparison();
    }
    let request = FareQuoteRequest {
        arriving_terminal_id: catalog.request.arriving_terminal_id.clone(),
        departing_terminal_id: catalog.request.departing_terminal_id.clone(),
        line_items: selections.clone(),
        round_trip: catalog.request.round_trip,
        trip_date: catalog.request.trip_date.clone(),
    };
    let outcome = match get_public_fare_quote(effects, &request).await {
        Ok(value) => value,
        Err(_) => {
            effects.warn_default_rate_failure(diagnostic(&catalog.request, kind));
            return unavailable_rate_comparison();
        }
    };
    rates_from_quote(outcome, catalog, &selections)
}

/// Combine explicit outbound no-fare zero with priced reverse round-trip evidence.
async fn no_fare_default_rates<E: PublicFareQueryEffects>(
    effects: &E,
    no_fare: &FareNoFare,
    input: &FareTripRequest,
) -> FareDefaultRates {
    let reverse_request = FareTripRequest {
        arriving_terminal_id: input.departing_terminal_id.clone(),
        departing_terminal_id: input.arriving_terminal_id.clone(),
        round_trip: false,
        trip_date: input.trip_date.clone(),
    };
    let reverse_rates = match get_public_fare_catalog(effects, &reverse_request).await {
        Ok(PublicFareCatalogOutcome::Catalog(catalog)) => {
            Some(catalog_default_rates(effects, &catalog).await)
        }
        Ok(PublicFareCatalogOutcome::NoFare(_) | PublicFareCatalogOutcome::Unavailable(_)) => None,
        Err(_) => {
            effects.warn_default_rate_failure(diagnostic(
                &reverse_request,
                PublicFareDiagnosticKind::ReverseCatalog,
            ));
            None
        }
    };
    let no_fare_rate = FareDefaultRate {
        amount: 0.0,
        freshness: no_fare.freshness.clone(),
        state: FareDefaultRateState::NoFare,
    };
    FareDefaultRates {
        passenger: FareDefaultRateComparison {
            one_way: Some(no_fare_rate.clone()),
            round_trip: reverse_rates
                .as_ref()
                .and_then(|rates| rates.passenger.round_trip.clone()),
        },
        standard_vehicle: FareDefaultRateComparison {
            one_way: Some(no_fare_rate),
            round_trip: reverse_rates
                .as_ref()
                .and_then(|rates| rates.standard_vehicle.round_trip.clone()),
        },
    }
}

/// Match the source's integer-second cache age calculation.
fn cache_age_seconds(fetched_at: f64, now_millis: u64) -> f64 {
    (now_millis / 1_000) as f64 - fetched_at
}

/// Apply the source finite, nonfuture, and seven-day cache eligibility boundary.
fn cached_result_is_usable(fetched_at: f64, now_millis: u64) -> bool {
    let age = cache_age_seconds(fetched_at, now_millis);
    fetched_at.is_finite() && (0.0..=FARE_CACHE_STALE_SECONDS).contains(&age)
}

/// Require exact route, selection, validity, source, and reviewed policy identity.
fn quote_candidate_is_exact_and_eligible(
    candidate: &FareQuoteCandidate,
    request: &FareQuoteRequest,
) -> bool {
    let quote = &candidate.quote;
    let freshness = &quote.freshness;
    let candidate_selections = canonical_fare_selections(&quote.request.line_items);
    let requested_selections = canonical_fare_selections(&request.line_items);
    // reject every source mismatch before relying on the reviewed policy result.
    if quote.request.departing_terminal_id != request.departing_terminal_id
        || quote.request.arriving_terminal_id != request.arriving_terminal_id
        || quote.request.trip_date != request.trip_date
        || candidate_selections.is_none()
        || candidate_selections != requested_selections
        || request.trip_date < freshness.valid_from
        || request.trip_date > freshness.valid_through
        || freshness.source_cache_flush_date.is_none()
        || !freshness.fetched_at.is_finite()
    {
        return false;
    }
    let FareQuotePolicyDecision::Eligible {
        fare_collected,
        policy_version,
        round_trip,
    } = &candidate.policy
    else {
        return false;
    };
    *fare_collected
        && *round_trip == quote.request.round_trip
        && *policy_version == freshness.policy_version
}

/// Preserve exact cached union ownership while exposing the public discriminant.
fn public_catalog_outcome(result: FareCatalogResult) -> PublicFareCatalogOutcome {
    match result {
        FareCatalogResult::Catalog(catalog) => PublicFareCatalogOutcome::Catalog(catalog),
        FareCatalogResult::NoFare(no_fare) => PublicFareCatalogOutcome::NoFare(no_fare),
    }
}

/// Build the exact active calculation key or skip unavailable outcomes.
fn default_rate_key(
    outcome: &PublicFareCatalogOutcome,
    input: &FareTripRequest,
) -> Option<PublicFareDefaultRateKey> {
    let (kind, producer, passenger, standard_vehicle) = match outcome {
        PublicFareCatalogOutcome::Catalog(catalog) => (
            PublicFareProducerKind::Catalog,
            &catalog.request,
            canonical_selection_key(default_selections(
                &catalog.fares,
                PublicFareDiagnosticKind::PassengerRate,
            )),
            canonical_selection_key(default_selections(
                &catalog.fares,
                PublicFareDiagnosticKind::StandardVehicleRate,
            )),
        ),
        PublicFareCatalogOutcome::NoFare(no_fare) => {
            (PublicFareProducerKind::NoFare, &no_fare.request, None, None)
        }
        PublicFareCatalogOutcome::Unavailable(_) => return None,
    };
    let freshness = match outcome {
        PublicFareCatalogOutcome::Catalog(catalog) => &catalog.freshness,
        PublicFareCatalogOutcome::NoFare(no_fare) => &no_fare.freshness,
        PublicFareCatalogOutcome::Unavailable(_) => return None,
    };
    Some(PublicFareDefaultRateKey {
        input: input.into(),
        kind,
        passenger,
        producer: producer.into(),
        producer_fetched_at: PublicFareKeyNumber::from_number(freshness.fetched_at),
        producer_policy_version: freshness.policy_version.clone(),
        producer_source_cache_flush_date: freshness.source_cache_flush_date.clone(),
        producer_valid_from: freshness.valid_from.clone(),
        producer_valid_through: freshness.valid_through.clone(),
        standard_vehicle,
    })
}

/// Convert one canonical selection list into non-floating hash identity.
fn canonical_selection_key(
    selections: Option<Vec<FareLineItemSelection>>,
) -> Option<Vec<PublicFareSelectionKey>> {
    let canonical = canonical_fare_selections(&selections?)?;
    Some(
        canonical
            .iter()
            .map(|selection| PublicFareSelectionKey {
                fare_line_item_id: PublicFareKeyNumber::from_number(selection.fare_line_item_id),
                quantity: PublicFareKeyNumber::from_number(selection.quantity),
            })
            .collect(),
    )
}

/// Select one unambiguous strict public fare label and positive integer id.
fn default_selections(
    fares: &[FareLineItem],
    kind: PublicFareDiagnosticKind,
) -> Option<Vec<FareLineItemSelection>> {
    let mut selected = None;
    // discounts, passes, and ambiguous duplicate matches remain unavailable.
    for fare in fares {
        let matches = match kind {
            PublicFareDiagnosticKind::PassengerRate => adult_label(&fare.label),
            PublicFareDiagnosticKind::StandardVehicleRate => vehicle_label(&fare.label),
            PublicFareDiagnosticKind::ReverseCatalog => false,
        };
        // only matching labels participate in the uniqueness check.
        if matches {
            // a second match is ambiguous regardless of id validity.
            if selected.is_some() {
                return None;
            }
            selected = Some(fare);
        }
    }
    let fare = selected?;
    // JavaScript Number.isInteger and the source positive-id guard are both required.
    if !fare.id.is_finite() || fare.id.fract() != 0.0 || fare.id <= 0.0 {
        return None;
    }
    Some(vec![FareLineItemSelection {
        fare_line_item_id: fare.id,
        quantity: 1.0,
    }])
}

/// Match the exact adult source expression after JavaScript trim.
fn adult_label(label: &str) -> bool {
    let mut value = trim_js(label);
    // every accepted label begins with the exact case-insensitive base token.
    if !take_ascii_case_insensitive(&mut value, "Adult") {
        return false;
    }
    consume_js_whitespace(&mut value);
    // the short label is independently accepted.
    if value.is_empty() {
        return true;
    }
    if !take_ascii_case_insensitive(&mut value, "(age") {
        return false;
    }
    consume_js_whitespace(&mut value);
    if !take_ascii_case_insensitive(&mut value, "19") {
        return false;
    }
    consume_js_whitespace(&mut value);
    // the source accepts only ASCII hyphen or Unicode en dash.
    if let Some(rest) = value.strip_prefix('-').or_else(|| value.strip_prefix('–')) {
        value = rest;
    } else {
        return false;
    }
    consume_js_whitespace(&mut value);
    take_ascii_case_insensitive(&mut value, "64)") && value.is_empty()
}

/// Match the exact standard vehicle and driver source expression.
fn vehicle_label(label: &str) -> bool {
    let mut value = trim_js(label);
    if !take_ascii_case_insensitive(&mut value, "Vehicle Under 22") {
        return false;
    }
    // both source apostrophe spellings are accepted.
    if let Some(rest) = value.strip_prefix('\'').or_else(|| value.strip_prefix('’')) {
        value = rest;
    } else {
        return false;
    }
    consume_js_whitespace(&mut value);
    // the parenthetical standard-vehicle marker is optional.
    if starts_ascii_case_insensitive(value, "(standard veh)") {
        let length = "(standard veh)".len();
        value = &value[length..];
        consume_js_whitespace(&mut value);
    }
    // ampersand and surrounding source whitespace are exact.
    if let Some(rest) = value.strip_prefix('&') {
        value = rest;
    } else {
        return false;
    }
    consume_js_whitespace(&mut value);
    take_ascii_case_insensitive(&mut value, "Driver") && value.is_empty()
}

/// Remove the exact ECMAScript trim set from both edges.
fn trim_js(value: &str) -> &str {
    value.trim_matches(is_js_whitespace)
}

/// Consume the regular-expression whitespace class at the current cursor.
fn consume_js_whitespace(value: &mut &str) {
    let length = value
        .char_indices()
        .take_while(|(_, character)| is_js_whitespace(*character))
        .map(|(index, character)| index + character.len_utf8())
        .last()
        .unwrap_or(0);
    *value = &value[length..];
}

/// Match the ECMAScript WhiteSpace and LineTerminator character set.
const fn is_js_whitespace(value: char) -> bool {
    matches!(
        value,
        '\u{0009}'..='\u{000d}' | '\u{0020}' | '\u{00a0}' | '\u{1680}'
            | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}'
            | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// Consume one fixed ASCII token under JavaScript's case-insensitive source patterns.
fn take_ascii_case_insensitive(value: &mut &str, expected: &str) -> bool {
    let Some(prefix) = value.get(..expected.len()) else {
        return false;
    };
    // these reviewed source tokens are ASCII-only.
    if !prefix.eq_ignore_ascii_case(expected) {
        return false;
    }
    *value = &value[expected.len()..];
    true
}

/// Test one fixed ASCII prefix without moving the caller's cursor.
fn starts_ascii_case_insensitive(value: &str, expected: &str) -> bool {
    value
        .get(..expected.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(expected))
}

/// Require every selected id to remain present in the producer catalog.
fn selections_match_catalog(catalog: &FareCatalog, selections: &[FareLineItemSelection]) -> bool {
    canonical_fare_selections(selections).is_some()
        && selections.iter().all(|selection| {
            catalog
                .fares
                .iter()
                .any(|fare| fare.id == selection.fare_line_item_id)
        })
}

/// Publish quote totals only when request echo and canonical selection identity match.
fn rates_from_quote(
    outcome: PublicFareQuoteOutcome,
    catalog: &FareCatalog,
    selections: &[FareLineItemSelection],
) -> FareDefaultRateComparison {
    let (quote, state) = match outcome {
        PublicFareQuoteOutcome::Current(quote) => (quote, FareDefaultRateState::Current),
        PublicFareQuoteOutcome::Stale { quote, .. } => (quote, FareDefaultRateState::Stale),
        PublicFareQuoteOutcome::NoFare(_) | PublicFareQuoteOutcome::Unavailable(_) => {
            return unavailable_rate_comparison();
        }
    };
    let expected = canonical_fare_selections(selections);
    let actual = canonical_fare_selections(&quote.request.line_items);
    // provider echoes must match the catalog route, mode, date, and exact selections.
    if expected.is_none()
        || expected != actual
        || quote.request.arriving_terminal_id != catalog.request.arriving_terminal_id
        || quote.request.departing_terminal_id != catalog.request.departing_terminal_id
        || quote.request.round_trip != catalog.request.round_trip
        || quote.request.trip_date != catalog.request.trip_date
    {
        return unavailable_rate_comparison();
    }
    quoted_rates(&quote, state)
}

/// Use unique explicit source totals rather than catalog arithmetic.
fn quoted_rates(quote: &FareQuote, state: FareDefaultRateState) -> FareDefaultRateComparison {
    let one_way_type = if quote.request.round_trip {
        FareTotalType::Depart
    } else {
        FareTotalType::Total
    };
    FareDefaultRateComparison {
        one_way: unique_rate(quote, one_way_type, state),
        round_trip: quote
            .request
            .round_trip
            .then(|| unique_rate(quote, FareTotalType::Total, state))
            .flatten(),
    }
}

/// Return one nonnegative finite total only when its source row is unique.
fn unique_rate(
    quote: &FareQuote,
    kind: FareTotalType,
    state: FareDefaultRateState,
) -> Option<FareDefaultRate> {
    let mut rows = quote.totals.iter().filter(|total| total.r#type == kind);
    let row = rows.next()?;
    // duplicates and malformed amounts remain unavailable.
    if rows.next().is_some() || !row.amount.is_finite() || row.amount < 0.0 {
        return None;
    }
    Some(FareDefaultRate {
        amount: row.amount,
        freshness: quote.freshness.clone(),
        state,
    })
}

/// Return true when either category has one evidence-backed published rate.
fn has_published_rate(rates: &FareDefaultRates) -> bool {
    rates.passenger.one_way.is_some()
        || rates.passenger.round_trip.is_some()
        || rates.standard_vehicle.one_way.is_some()
        || rates.standard_vehicle.round_trip.is_some()
}

/// Construct one category with no published evidence.
const fn unavailable_rate_comparison() -> FareDefaultRateComparison {
    FareDefaultRateComparison {
        one_way: None,
        round_trip: None,
    }
}

/// Retain only the request fields allowed in source-compatible diagnostics.
fn diagnostic(request: &FareTripRequest, kind: PublicFareDiagnosticKind) -> PublicFareDiagnostic {
    PublicFareDiagnostic {
        arriving_terminal_id: request.arriving_terminal_id.clone(),
        departing_terminal_id: request.departing_terminal_id.clone(),
        kind,
        trip_date: request.trip_date.clone(),
    }
}

/// Poll two independent futures concurrently without adding an executor package.
async fn join_two<A: Future, B: Future>(left: A, right: B) -> (A::Output, B::Output) {
    let mut left = pin!(left);
    let mut right = pin!(right);
    let mut left_output = None;
    let mut right_output = None;
    std::future::poll_fn(move |context| {
        // each side is polled until its output is retained.
        if left_output.is_none()
            && let Poll::Ready(output) = left.as_mut().poll(context)
        {
            left_output = Some(output);
        }
        if right_output.is_none()
            && let Poll::Ready(output) = right.as_mut().poll(context)
        {
            right_output = Some(output);
        }
        // settle only after both independently started operations complete.
        match (left_output.take(), right_output.take()) {
            (Some(left), Some(right)) => Poll::Ready((left, right)),
            (left, right) => {
                left_output = left;
                right_output = right;
                Poll::Pending
            }
        }
    })
    .await
}

/// Let independently started source promises become observable before settlement.
async fn settle_started<F: Future>(future: F) -> F::Output {
    let mut yielded = false;
    // JavaScript async effects always yield even when an inert fixture resolves immediately.
    std::future::poll_fn(|context| {
        if yielded {
            Poll::Ready(())
        } else {
            yielded = true;
            context.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await;
    future.await
}

#[cfg(test)]
#[path = "public_fare_catalog_service_tests.rs"]
mod tests;
