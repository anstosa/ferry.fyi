//! Orchestrate one source-compatible WSF fare catalog or quote request.

use std::future::Future;

use crate::contract::{
    FareCatalog, FareCatalogKind, FareFreshness, FareLineItem, FareNoFare, FareNoFareKind,
    FareQuote, FareQuoteKind, FareQuoteRequest, FareTotal, FareTripRequest,
};

use super::{
    wsf_fare_endpoint::{
        WsfFareAdapterSourceValue, WsfFareEndpoint, WsfFareEndpointCompletion,
        WsfFareEndpointOutcome, WsfFareInvalidSource, WsfFareSourceFallback,
    },
    wsf_fare_policy::{
        DEFAULT_WSF_FARE_COLLECTION_POLICY, WsfFareCollectionPolicy, WsfFarePolicyEntry,
        WsfFarePolicyError, validate_wsf_fare_collection_policy,
    },
    wsf_fare_source::{
        WsfFareDateRange, fare_date_is_in_range, is_fare_date, normalize_fare_selections,
    },
};

/// Preserve the exact public calculator fallback exposed by the source adapter.
pub const WSDOT_FARE_CALCULATOR_URL: &str = "https://wsdot.wa.gov/ferries/fares/";

/// Preserve every internal source reason before the API layer narrows it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfFareUnavailableReason {
    GenerationRace,
    InvalidRequest,
    InvalidSource,
    Policy,
    UpstreamUnavailable,
}

impl WsfFareUnavailableReason {
    /// Return the exact TypeScript literal used by the source adapter.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GenerationRace => "generation-race",
            Self::InvalidRequest => "invalid-request",
            Self::InvalidSource => "invalid-source",
            Self::Policy => "policy",
            Self::UpstreamUnavailable => "upstream-unavailable",
        }
    }
}

/// Retain typed evidence without exposing it as a replacement fare result.
#[derive(Debug, PartialEq)]
pub enum WsfFareUnavailableEvidence<F> {
    SourceUnavailable {
        fallback: WsfFareSourceFallback,
        failure: Option<F>,
    },
    InvalidSource(WsfFareAdapterInvalidSource),
    Policy(WsfFarePolicyError),
}

/// Name adapter-level source validation failures in addition to decoded shape failures.
#[derive(Debug, PartialEq)]
pub enum WsfFareAdapterInvalidSource {
    Endpoint(WsfFareInvalidSource),
    TripDateOutsideRange,
    SelectionMissingFromCatalog { fare_line_item_id: f64 },
}

/// Preserve the original request and any typed upstream evidence for safe fallback.
#[derive(Debug, PartialEq)]
pub struct WsfFareUnavailable<R, F> {
    pub calculator_url: &'static str,
    pub evidence: Option<WsfFareUnavailableEvidence<F>>,
    pub reason: WsfFareUnavailableReason,
    pub request: R,
}

/// Retain the original request beside the canonical no-fare value.
#[derive(Debug, PartialEq)]
pub struct WsfFareNoFareResult<R> {
    pub no_fare: FareNoFare,
    pub original_request: R,
}

/// Return one canonical catalog/no-fare value or the source-compatible fallback.
#[derive(Debug, PartialEq)]
pub enum WsfFareAdapterCatalogResult<F> {
    Catalog(FareCatalog),
    NoFare(WsfFareNoFareResult<FareTripRequest>),
    Unavailable(WsfFareUnavailable<FareTripRequest, F>),
}

/// Return one canonical quote/no-fare value or the source-compatible fallback.
#[derive(Debug, PartialEq)]
pub enum WsfFareAdapterQuoteResult<F> {
    Quote(FareQuote),
    NoFare(WsfFareNoFareResult<FareQuoteRequest>),
    Unavailable(WsfFareUnavailable<FareQuoteRequest, F>),
}

/// Name the source value kind required at one closed endpoint.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfFareAdapterSourceKind {
    Generation,
    DateRange,
    Terminals,
    Mates,
    Combos,
    LineItems,
    Totals,
}

/// Separate local effect failures and endpoint mismatches from source unavailability.
#[derive(Debug, PartialEq)]
pub enum WsfFareAdapterError<L> {
    Local {
        endpoint: WsfFareEndpoint,
        source: L,
    },
    EndpointMismatch {
        expected: WsfFareEndpoint,
        actual: WsfFareEndpoint,
    },
    SourceValueMismatch {
        endpoint: WsfFareEndpoint,
        expected: WsfFareAdapterSourceKind,
        actual: WsfFareAdapterSourceKind,
    },
}

/// Inject one awaited endpoint request and the two source-ordered clock reads.
pub trait WsfFareAdapterEffects {
    type LocalFailure;
    type SourceFailure;
    type Request<'a>: Future<
        Output = Result<WsfFareEndpointCompletion<Self::SourceFailure>, Self::LocalFailure>,
    >
    where
        Self: 'a;

    /// Start and await one endpoint-bound source completion.
    fn request(&mut self, endpoint: WsfFareEndpoint) -> Self::Request<'_>;

    /// Read epoch milliseconds once at the exact source call position.
    fn now_epoch_millis(&mut self) -> i64;
}

/// Execute a catalog request with the generated audited default policy.
pub async fn get_default_wsf_fare_catalog<E: WsfFareAdapterEffects>(
    effects: &mut E,
    input: FareTripRequest,
) -> Result<WsfFareAdapterCatalogResult<E::SourceFailure>, WsfFareAdapterError<E::LocalFailure>> {
    get_wsf_fare_catalog(effects, DEFAULT_WSF_FARE_COLLECTION_POLICY, input).await
}

/// Execute a quote request with the generated audited default policy.
pub async fn get_default_wsf_fare_quote<E: WsfFareAdapterEffects>(
    effects: &mut E,
    input: FareQuoteRequest,
) -> Result<WsfFareAdapterQuoteResult<E::SourceFailure>, WsfFareAdapterError<E::LocalFailure>> {
    get_wsf_fare_quote(effects, DEFAULT_WSF_FARE_COLLECTION_POLICY, input).await
}

struct ValidatedContext {
    freshness: FareFreshness,
    policy: WsfFareCollectionPolicy,
}

struct AdapterFailure<F> {
    evidence: Option<WsfFareUnavailableEvidence<F>>,
    reason: WsfFareUnavailableReason,
}

enum AttemptResult<T> {
    GenerationChanged,
    Complete(T),
}

enum SourceRead<T, F> {
    Value(T),
    Unavailable {
        fallback: WsfFareSourceFallback,
        failure: Option<F>,
    },
    InvalidSource(WsfFareInvalidSource),
}

/// Execute the full catalog sequence and retry once only for a changed generation.
pub async fn get_wsf_fare_catalog<E: WsfFareAdapterEffects>(
    effects: &mut E,
    policy_entries: &[WsfFarePolicyEntry<'_>],
    input: FareTripRequest,
) -> Result<WsfFareAdapterCatalogResult<E::SourceFailure>, WsfFareAdapterError<E::LocalFailure>> {
    // malformed public trip inputs return before any clock or source effect
    if !valid_trip_request(&input) {
        return Ok(WsfFareAdapterCatalogResult::Unavailable(unavailable(
            input,
            adapter_failure(WsfFareUnavailableReason::InvalidRequest),
        )));
    }
    // the source retries the whole operation exactly once only after a generation change
    for _ in 0..2 {
        match attempt_catalog(effects, policy_entries, &input).await? {
            AttemptResult::Complete(result) => return Ok(result),
            AttemptResult::GenerationChanged => {}
        }
    }
    Ok(WsfFareAdapterCatalogResult::Unavailable(unavailable(
        input,
        adapter_failure(WsfFareUnavailableReason::GenerationRace),
    )))
}

/// Execute the full quote sequence and retry once only for a changed generation.
pub async fn get_wsf_fare_quote<E: WsfFareAdapterEffects>(
    effects: &mut E,
    policy_entries: &[WsfFarePolicyEntry<'_>],
    input: FareQuoteRequest,
) -> Result<WsfFareAdapterQuoteResult<E::SourceFailure>, WsfFareAdapterError<E::LocalFailure>> {
    // quote validation initially checks only the shared trip fields, like the source
    if !valid_quote_trip_request(&input) {
        return Ok(WsfFareAdapterQuoteResult::Unavailable(unavailable(
            input,
            adapter_failure(WsfFareUnavailableReason::InvalidRequest),
        )));
    }
    // the source retries the whole operation exactly once only after a generation change
    for _ in 0..2 {
        match attempt_quote(effects, policy_entries, &input).await? {
            AttemptResult::Complete(result) => return Ok(result),
            AttemptResult::GenerationChanged => {}
        }
    }
    Ok(WsfFareAdapterQuoteResult::Unavailable(unavailable(
        input,
        adapter_failure(WsfFareUnavailableReason::GenerationRace),
    )))
}

/// Execute one generation-fenced catalog attempt.
async fn attempt_catalog<E: WsfFareAdapterEffects>(
    effects: &mut E,
    policy_entries: &[WsfFarePolicyEntry<'_>],
    input: &FareTripRequest,
) -> Result<
    AttemptResult<WsfFareAdapterCatalogResult<E::SourceFailure>>,
    WsfFareAdapterError<E::LocalFailure>,
> {
    let generation = match read_generation(effects).await? {
        SourceRead::Value(value) => value,
        source => {
            return Ok(AttemptResult::Complete(
                WsfFareAdapterCatalogResult::Unavailable(unavailable(
                    input.clone(),
                    failure_from_source(source),
                )),
            ));
        }
    };
    let context = match fetch_context(effects, policy_entries, input, &generation).await? {
        Ok(context) => context,
        Err(failure) => {
            return Ok(AttemptResult::Complete(
                WsfFareAdapterCatalogResult::Unavailable(unavailable(input.clone(), failure)),
            ));
        }
    };
    // policy no-fare skips item projection but remains fenced by the final generation read
    if !context.policy.fare_collected {
        let final_generation = match read_generation(effects).await? {
            SourceRead::Value(value) => value,
            source => {
                return Ok(AttemptResult::Complete(
                    WsfFareAdapterCatalogResult::Unavailable(unavailable(
                        input.clone(),
                        failure_from_source(source),
                    )),
                ));
            }
        };
        // only an observed nonempty changed generation requests a full retry
        if final_generation != generation {
            return Ok(AttemptResult::GenerationChanged);
        }
        let no_fare = make_no_fare(input, &context);
        return Ok(AttemptResult::Complete(
            WsfFareAdapterCatalogResult::NoFare(WsfFareNoFareResult {
                no_fare,
                original_request: input.clone(),
            }),
        ));
    }
    let items = match read_line_items(effects, input, context.policy.round_trip).await? {
        SourceRead::Value(value) => value,
        source => {
            return Ok(AttemptResult::Complete(
                WsfFareAdapterCatalogResult::Unavailable(unavailable(
                    input.clone(),
                    failure_from_source(source),
                )),
            ));
        }
    };
    let final_generation = match read_generation(effects).await? {
        SourceRead::Value(value) => value,
        source => {
            return Ok(AttemptResult::Complete(
                WsfFareAdapterCatalogResult::Unavailable(unavailable(
                    input.clone(),
                    failure_from_source(source),
                )),
            ));
        }
    };
    // the source discards every value from a changed generation
    if final_generation != generation {
        return Ok(AttemptResult::GenerationChanged);
    }
    Ok(AttemptResult::Complete(
        WsfFareAdapterCatalogResult::Catalog(FareCatalog {
            collection_description: None,
            fares: items,
            freshness: context.freshness,
            kind: FareCatalogKind::Catalog,
            request: policy_trip_request(input, context.policy.round_trip),
        }),
    ))
}

/// Execute one generation-fenced quote attempt.
async fn attempt_quote<E: WsfFareAdapterEffects>(
    effects: &mut E,
    policy_entries: &[WsfFarePolicyEntry<'_>],
    input: &FareQuoteRequest,
) -> Result<
    AttemptResult<WsfFareAdapterQuoteResult<E::SourceFailure>>,
    WsfFareAdapterError<E::LocalFailure>,
> {
    let generation = match read_generation(effects).await? {
        SourceRead::Value(value) => value,
        source => {
            return Ok(AttemptResult::Complete(
                WsfFareAdapterQuoteResult::Unavailable(unavailable(
                    input.clone(),
                    failure_from_source(source),
                )),
            ));
        }
    };
    let trip = quote_trip_request(input);
    let context = match fetch_context(effects, policy_entries, &trip, &generation).await? {
        Ok(context) => context,
        Err(failure) => {
            return Ok(AttemptResult::Complete(
                WsfFareAdapterQuoteResult::Unavailable(unavailable(input.clone(), failure)),
            ));
        }
    };
    // policy no-fare skips normalization, item lookup and totals but still reads g2
    if !context.policy.fare_collected {
        let final_generation = match read_generation(effects).await? {
            SourceRead::Value(value) => value,
            source => {
                return Ok(AttemptResult::Complete(
                    WsfFareAdapterQuoteResult::Unavailable(unavailable(
                        input.clone(),
                        failure_from_source(source),
                    )),
                ));
            }
        };
        // only a changed generation restarts the whole quote attempt
        if final_generation != generation {
            return Ok(AttemptResult::GenerationChanged);
        }
        let no_fare = make_no_fare(&trip, &context);
        return Ok(AttemptResult::Complete(WsfFareAdapterQuoteResult::NoFare(
            WsfFareNoFareResult {
                no_fare,
                original_request: input.clone(),
            },
        )));
    }
    let Ok(normalized) = normalize_fare_selections(&input.line_items) else {
        return Ok(AttemptResult::Complete(
            WsfFareAdapterQuoteResult::Unavailable(unavailable(
                input.clone(),
                adapter_failure(WsfFareUnavailableReason::InvalidRequest),
            )),
        ));
    };
    // an empty normalized selection set is an invalid request before item lookup
    if normalized.is_empty() {
        return Ok(AttemptResult::Complete(
            WsfFareAdapterQuoteResult::Unavailable(unavailable(
                input.clone(),
                adapter_failure(WsfFareUnavailableReason::InvalidRequest),
            )),
        ));
    }
    let catalog = match read_line_items(effects, &trip, context.policy.round_trip).await? {
        SourceRead::Value(value) => value,
        source => {
            return Ok(AttemptResult::Complete(
                WsfFareAdapterQuoteResult::Unavailable(unavailable(
                    input.clone(),
                    failure_from_source(source),
                )),
            ));
        }
    };
    // every normalized selection must exist in the concurrently fetched catalog
    if let Some(selection) = normalized.iter().find(|selection| {
        !catalog
            .iter()
            .any(|fare| fare.id == selection.fare_line_item_id)
    }) {
        return Ok(AttemptResult::Complete(
            WsfFareAdapterQuoteResult::Unavailable(unavailable(
                input.clone(),
                AdapterFailure {
                    evidence: Some(WsfFareUnavailableEvidence::InvalidSource(
                        WsfFareAdapterInvalidSource::SelectionMissingFromCatalog {
                            fare_line_item_id: selection.fare_line_item_id,
                        },
                    )),
                    reason: WsfFareUnavailableReason::InvalidSource,
                },
            )),
        ));
    }
    let totals = match read_totals(effects, input, context.policy.round_trip).await? {
        SourceRead::Value(value) => value,
        source => {
            return Ok(AttemptResult::Complete(
                WsfFareAdapterQuoteResult::Unavailable(unavailable(
                    input.clone(),
                    failure_from_source(source),
                )),
            ));
        }
    };
    let final_generation = match read_generation(effects).await? {
        SourceRead::Value(value) => value,
        source => {
            return Ok(AttemptResult::Complete(
                WsfFareAdapterQuoteResult::Unavailable(unavailable(
                    input.clone(),
                    failure_from_source(source),
                )),
            ));
        }
    };
    // the source discards every value from a changed generation
    if final_generation != generation {
        return Ok(AttemptResult::GenerationChanged);
    }
    Ok(AttemptResult::Complete(WsfFareAdapterQuoteResult::Quote(
        FareQuote {
            freshness: context.freshness,
            kind: FareQuoteKind::Quote,
            request: FareQuoteRequest {
                arriving_terminal_id: input.arriving_terminal_id.clone(),
                departing_terminal_id: input.departing_terminal_id.clone(),
                line_items: normalized,
                round_trip: context.policy.round_trip,
                trip_date: input.trip_date.clone(),
            },
            totals,
        },
    )))
}

/// Fetch and validate every route, date and audited policy context source in order.
async fn fetch_context<E: WsfFareAdapterEffects>(
    effects: &mut E,
    policy_entries: &[WsfFarePolicyEntry<'_>],
    input: &FareTripRequest,
    generation: &str,
) -> Result<
    Result<ValidatedContext, AdapterFailure<E::SourceFailure>>,
    WsfFareAdapterError<E::LocalFailure>,
> {
    let range = match read_date_range(effects).await? {
        SourceRead::Value(value) => value,
        source => return Ok(Err(failure_from_source(source))),
    };
    // the projected range can be valid while excluding the requested trip date
    if !fare_date_is_in_range(&input.trip_date, &range) {
        return Ok(Err(AdapterFailure {
            evidence: Some(WsfFareUnavailableEvidence::InvalidSource(
                WsfFareAdapterInvalidSource::TripDateOutsideRange,
            )),
            reason: WsfFareUnavailableReason::InvalidSource,
        }));
    }
    match read_terminals(effects, input).await? {
        SourceRead::Value(()) => {}
        source => return Ok(Err(failure_from_source(source))),
    }
    match read_mates(effects, input).await? {
        SourceRead::Value(()) => {}
        source => return Ok(Err(failure_from_source(source))),
    }
    match read_combos(effects, input).await? {
        SourceRead::Value(()) => {}
        source => return Ok(Err(failure_from_source(source))),
    }
    let policy_now = effects.now_epoch_millis();
    let policy = match validate_wsf_fare_collection_policy(
        policy_entries,
        &input.departing_terminal_id,
        &input.arriving_terminal_id,
        generation,
        policy_now,
    ) {
        Ok(value) => value,
        Err(source) => {
            return Ok(Err(AdapterFailure {
                evidence: Some(WsfFareUnavailableEvidence::Policy(source)),
                reason: WsfFareUnavailableReason::Policy,
            }));
        }
    };
    // the source reads the clock again only after policy validation succeeds
    let fetched_at = effects.now_epoch_millis().div_euclid(1_000) as f64;
    Ok(Ok(ValidatedContext {
        freshness: FareFreshness {
            fetched_at,
            policy_version: policy.policy_version.clone(),
            source_cache_flush_date: Some(generation.to_owned()),
            valid_from: range.start,
            valid_through: range.end,
        },
        policy,
    }))
}

/// Request one generation and reject endpoint/value contract mismatches locally.
async fn read_generation<E: WsfFareAdapterEffects>(
    effects: &mut E,
) -> Result<SourceRead<String, E::SourceFailure>, WsfFareAdapterError<E::LocalFailure>> {
    let endpoint = WsfFareEndpoint::Generation;
    match request_endpoint(effects, endpoint).await? {
        WsfFareEndpointOutcome::Value(WsfFareAdapterSourceValue::Generation(value)) => {
            Ok(SourceRead::Value(value))
        }
        WsfFareEndpointOutcome::Value(value) => Err(value_mismatch(
            WsfFareEndpoint::Generation,
            WsfFareAdapterSourceKind::Generation,
            value,
        )),
        WsfFareEndpointOutcome::Unavailable { fallback, failure } => {
            Ok(SourceRead::Unavailable { fallback, failure })
        }
        WsfFareEndpointOutcome::InvalidSource(source) => Ok(SourceRead::InvalidSource(source)),
    }
}

/// Request the provider's normalized inclusive fare-date range.
async fn read_date_range<E: WsfFareAdapterEffects>(
    effects: &mut E,
) -> Result<SourceRead<WsfFareDateRange, E::SourceFailure>, WsfFareAdapterError<E::LocalFailure>> {
    let endpoint = WsfFareEndpoint::DateRange;
    match request_endpoint(effects, endpoint).await? {
        WsfFareEndpointOutcome::Value(WsfFareAdapterSourceValue::DateRange(value)) => {
            Ok(SourceRead::Value(value))
        }
        WsfFareEndpointOutcome::Value(value) => Err(value_mismatch(
            WsfFareEndpoint::DateRange,
            WsfFareAdapterSourceKind::DateRange,
            value,
        )),
        WsfFareEndpointOutcome::Unavailable { fallback, failure } => {
            Ok(SourceRead::Unavailable { fallback, failure })
        }
        WsfFareEndpointOutcome::InvalidSource(source) => Ok(SourceRead::InvalidSource(source)),
    }
}

/// Request proof that both exact terminal identifiers are present.
async fn read_terminals<E: WsfFareAdapterEffects>(
    effects: &mut E,
    input: &FareTripRequest,
) -> Result<SourceRead<(), E::SourceFailure>, WsfFareAdapterError<E::LocalFailure>> {
    let endpoint = trip_endpoint(input, WsfFareAdapterSourceKind::Terminals);
    match request_endpoint(effects, endpoint).await? {
        WsfFareEndpointOutcome::Value(WsfFareAdapterSourceValue::Terminals(_)) => {
            Ok(SourceRead::Value(()))
        }
        WsfFareEndpointOutcome::Value(value) => Err(value_mismatch(
            trip_endpoint(input, WsfFareAdapterSourceKind::Terminals),
            WsfFareAdapterSourceKind::Terminals,
            value,
        )),
        WsfFareEndpointOutcome::Unavailable { fallback, failure } => {
            Ok(SourceRead::Unavailable { fallback, failure })
        }
        WsfFareEndpointOutcome::InvalidSource(source) => Ok(SourceRead::InvalidSource(source)),
    }
}

/// Request proof that the exact arrival is a mate of the departure terminal.
async fn read_mates<E: WsfFareAdapterEffects>(
    effects: &mut E,
    input: &FareTripRequest,
) -> Result<SourceRead<(), E::SourceFailure>, WsfFareAdapterError<E::LocalFailure>> {
    let endpoint = trip_endpoint(input, WsfFareAdapterSourceKind::Mates);
    match request_endpoint(effects, endpoint).await? {
        WsfFareEndpointOutcome::Value(WsfFareAdapterSourceValue::Mates(_)) => {
            Ok(SourceRead::Value(()))
        }
        WsfFareEndpointOutcome::Value(value) => Err(value_mismatch(
            trip_endpoint(input, WsfFareAdapterSourceKind::Mates),
            WsfFareAdapterSourceKind::Mates,
            value,
        )),
        WsfFareEndpointOutcome::Unavailable { fallback, failure } => {
            Ok(SourceRead::Unavailable { fallback, failure })
        }
        WsfFareEndpointOutcome::InvalidSource(source) => Ok(SourceRead::InvalidSource(source)),
    }
}

/// Request proof that one verbose terminal combination has the exact pair.
async fn read_combos<E: WsfFareAdapterEffects>(
    effects: &mut E,
    input: &FareTripRequest,
) -> Result<SourceRead<(), E::SourceFailure>, WsfFareAdapterError<E::LocalFailure>> {
    let endpoint = trip_endpoint(input, WsfFareAdapterSourceKind::Combos);
    match request_endpoint(effects, endpoint).await? {
        WsfFareEndpointOutcome::Value(WsfFareAdapterSourceValue::Combos(_)) => {
            Ok(SourceRead::Value(()))
        }
        WsfFareEndpointOutcome::Value(value) => Err(value_mismatch(
            trip_endpoint(input, WsfFareAdapterSourceKind::Combos),
            WsfFareAdapterSourceKind::Combos,
            value,
        )),
        WsfFareEndpointOutcome::Unavailable { fallback, failure } => {
            Ok(SourceRead::Unavailable { fallback, failure })
        }
        WsfFareEndpointOutcome::InvalidSource(source) => Ok(SourceRead::InvalidSource(source)),
    }
}

/// Request and project the fare catalog for the policy-selected round-trip mode.
async fn read_line_items<E: WsfFareAdapterEffects>(
    effects: &mut E,
    input: &FareTripRequest,
    round_trip: bool,
) -> Result<SourceRead<Vec<FareLineItem>, E::SourceFailure>, WsfFareAdapterError<E::LocalFailure>> {
    let endpoint = WsfFareEndpoint::LineItems {
        trip_date: input.trip_date.clone(),
        departing_terminal_id: input.departing_terminal_id.clone(),
        arriving_terminal_id: input.arriving_terminal_id.clone(),
        round_trip,
    };
    match request_endpoint(effects, endpoint).await? {
        WsfFareEndpointOutcome::Value(WsfFareAdapterSourceValue::LineItems(value)) => {
            Ok(SourceRead::Value(value))
        }
        WsfFareEndpointOutcome::Value(value) => Err(value_mismatch(
            WsfFareEndpoint::LineItems {
                trip_date: input.trip_date.clone(),
                departing_terminal_id: input.departing_terminal_id.clone(),
                arriving_terminal_id: input.arriving_terminal_id.clone(),
                round_trip,
            },
            WsfFareAdapterSourceKind::LineItems,
            value,
        )),
        WsfFareEndpointOutcome::Unavailable { fallback, failure } => {
            Ok(SourceRead::Unavailable { fallback, failure })
        }
        WsfFareEndpointOutcome::InvalidSource(source) => Ok(SourceRead::InvalidSource(source)),
    }
}

/// Request totals using the original selections after their separate validation.
async fn read_totals<E: WsfFareAdapterEffects>(
    effects: &mut E,
    input: &FareQuoteRequest,
    round_trip: bool,
) -> Result<SourceRead<Vec<FareTotal>, E::SourceFailure>, WsfFareAdapterError<E::LocalFailure>> {
    let endpoint = WsfFareEndpoint::Totals {
        trip_date: input.trip_date.clone(),
        departing_terminal_id: input.departing_terminal_id.clone(),
        arriving_terminal_id: input.arriving_terminal_id.clone(),
        round_trip,
        selections: input.line_items.clone(),
    };
    match request_endpoint(effects, endpoint).await? {
        WsfFareEndpointOutcome::Value(WsfFareAdapterSourceValue::Totals(value)) => {
            Ok(SourceRead::Value(value))
        }
        WsfFareEndpointOutcome::Value(value) => Err(value_mismatch(
            WsfFareEndpoint::Totals {
                trip_date: input.trip_date.clone(),
                departing_terminal_id: input.departing_terminal_id.clone(),
                arriving_terminal_id: input.arriving_terminal_id.clone(),
                round_trip,
                selections: input.line_items.clone(),
            },
            WsfFareAdapterSourceKind::Totals,
            value,
        )),
        WsfFareEndpointOutcome::Unavailable { fallback, failure } => {
            Ok(SourceRead::Unavailable { fallback, failure })
        }
        WsfFareEndpointOutcome::InvalidSource(source) => Ok(SourceRead::InvalidSource(source)),
    }
}

/// Await one source effect and verify its immutable endpoint association.
async fn request_endpoint<E: WsfFareAdapterEffects>(
    effects: &mut E,
    endpoint: WsfFareEndpoint,
) -> Result<WsfFareEndpointOutcome<E::SourceFailure>, WsfFareAdapterError<E::LocalFailure>> {
    let expected = endpoint.clone();
    let completion =
        effects
            .request(endpoint)
            .await
            .map_err(|source| WsfFareAdapterError::Local {
                endpoint: expected.clone(),
                source,
            })?;
    let (actual, outcome) = completion.into_parts();
    // a completion for another physical request cannot be reinterpreted
    if actual != expected {
        return Err(WsfFareAdapterError::EndpointMismatch { expected, actual });
    }
    Ok(outcome)
}

/// Construct the exact endpoint variant used by one context validation stage.
fn trip_endpoint(input: &FareTripRequest, kind: WsfFareAdapterSourceKind) -> WsfFareEndpoint {
    match kind {
        WsfFareAdapterSourceKind::Terminals => WsfFareEndpoint::Terminals {
            trip_date: input.trip_date.clone(),
            departing_terminal_id: input.departing_terminal_id.clone(),
            arriving_terminal_id: input.arriving_terminal_id.clone(),
        },
        WsfFareAdapterSourceKind::Mates => WsfFareEndpoint::Mates {
            trip_date: input.trip_date.clone(),
            departing_terminal_id: input.departing_terminal_id.clone(),
            arriving_terminal_id: input.arriving_terminal_id.clone(),
        },
        WsfFareAdapterSourceKind::Combos => WsfFareEndpoint::Combos {
            trip_date: input.trip_date.clone(),
            departing_terminal_id: input.departing_terminal_id.clone(),
            arriving_terminal_id: input.arriving_terminal_id.clone(),
        },
        _ => unreachable!("trip endpoint helper is limited to context validation"),
    }
}

/// Report a value variant mismatch without retaining or reinterpreting its data.
fn value_mismatch<L>(
    endpoint: WsfFareEndpoint,
    expected: WsfFareAdapterSourceKind,
    actual: WsfFareAdapterSourceValue,
) -> WsfFareAdapterError<L> {
    WsfFareAdapterError::SourceValueMismatch {
        endpoint,
        expected,
        actual: source_value_kind(&actual),
    }
}

/// Name one source value variant for integration diagnostics.
const fn source_value_kind(value: &WsfFareAdapterSourceValue) -> WsfFareAdapterSourceKind {
    match value {
        WsfFareAdapterSourceValue::Generation(_) => WsfFareAdapterSourceKind::Generation,
        WsfFareAdapterSourceValue::DateRange(_) => WsfFareAdapterSourceKind::DateRange,
        WsfFareAdapterSourceValue::Terminals(_) => WsfFareAdapterSourceKind::Terminals,
        WsfFareAdapterSourceValue::Mates(_) => WsfFareAdapterSourceKind::Mates,
        WsfFareAdapterSourceValue::Combos(_) => WsfFareAdapterSourceKind::Combos,
        WsfFareAdapterSourceValue::LineItems(_) => WsfFareAdapterSourceKind::LineItems,
        WsfFareAdapterSourceValue::Totals(_) => WsfFareAdapterSourceKind::Totals,
    }
}

/// Convert one source completion category into the adapter's public fallback reason.
fn failure_from_source<T, F>(source: SourceRead<T, F>) -> AdapterFailure<F> {
    match source {
        SourceRead::Unavailable { fallback, failure } => AdapterFailure {
            evidence: Some(WsfFareUnavailableEvidence::SourceUnavailable { fallback, failure }),
            reason: WsfFareUnavailableReason::UpstreamUnavailable,
        },
        SourceRead::InvalidSource(source) => AdapterFailure {
            evidence: Some(WsfFareUnavailableEvidence::InvalidSource(
                WsfFareAdapterInvalidSource::Endpoint(source),
            )),
            reason: WsfFareUnavailableReason::InvalidSource,
        },
        SourceRead::Value(_) => unreachable!("successful source values are handled by callers"),
    }
}

/// Construct a fallback reason that has no upstream evidence.
const fn adapter_failure<F>(reason: WsfFareUnavailableReason) -> AdapterFailure<F> {
    AdapterFailure {
        evidence: None,
        reason,
    }
}

/// Preserve the source calculator URL, exact input and typed failure evidence.
fn unavailable<R, F>(request: R, failure: AdapterFailure<F>) -> WsfFareUnavailable<R, F> {
    WsfFareUnavailable {
        calculator_url: WSDOT_FARE_CALCULATOR_URL,
        evidence: failure.evidence,
        reason: failure.reason,
        request,
    }
}

/// Apply the source's initial trip request validation without trimming identifiers.
fn valid_trip_request(input: &FareTripRequest) -> bool {
    is_fare_date(&input.trip_date)
        && !input.departing_terminal_id.is_empty()
        && !input.arriving_terminal_id.is_empty()
}

/// Apply the shared trip validation to a quote while retaining its selections.
fn valid_quote_trip_request(input: &FareQuoteRequest) -> bool {
    is_fare_date(&input.trip_date)
        && !input.departing_terminal_id.is_empty()
        && !input.arriving_terminal_id.is_empty()
}

/// Drop quote-only fields for the shared context and canonical no-fare request.
fn quote_trip_request(input: &FareQuoteRequest) -> FareTripRequest {
    FareTripRequest {
        arriving_terminal_id: input.arriving_terminal_id.clone(),
        departing_terminal_id: input.departing_terminal_id.clone(),
        round_trip: input.round_trip,
        trip_date: input.trip_date.clone(),
    }
}

/// Override caller round-trip input only after audited policy validation.
fn policy_trip_request(input: &FareTripRequest, round_trip: bool) -> FareTripRequest {
    FareTripRequest {
        arriving_terminal_id: input.arriving_terminal_id.clone(),
        departing_terminal_id: input.departing_terminal_id.clone(),
        round_trip,
        trip_date: input.trip_date.clone(),
    }
}

/// Build the canonical no-fare value from validated policy and context only.
fn make_no_fare(input: &FareTripRequest, context: &ValidatedContext) -> FareNoFare {
    FareNoFare {
        freshness: context.freshness.clone(),
        kind: FareNoFareKind::NoFare,
        message: context.policy.no_fare_message.clone(),
        request: policy_trip_request(input, context.policy.round_trip),
        source_url: context.policy.no_fare_source_url.clone(),
    }
}
