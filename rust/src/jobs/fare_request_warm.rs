//! Request-triggered fare catalog and quote cache warming.

use std::collections::HashMap;

use super::fare_catalog_refresh::{
    FareCatalogRefreshEffects, FareCatalogRequest, FareCatalogWarmAdmission, FareCatalogWarmState,
};

/// Preserve the two canonical request-warm job contracts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FareRequestWarmJob {
    pub job_id: &'static str,
    pub lease: &'static str,
    pub notifications: &'static str,
    pub retry: &'static str,
    pub shutdown: &'static str,
    pub source: &'static str,
}

pub const REQUEST_FARE_CATALOG_WARM: FareRequestWarmJob = FareRequestWarmJob {
    job_id: "job.request-fare-catalog-warm",
    lease: "process-local key coalescing",
    notifications: "none",
    retry: "best effort; failure swallowed while cached data remains usable",
    shutdown: "untracked fire-and-forget promise",
    source: "server/services/public/fares.ts:getCatalog",
};

pub const REQUEST_FARE_QUOTE_WARM: FareRequestWarmJob = FareRequestWarmJob {
    job_id: "job.request-fare-quote-warm",
    lease: "process-local key coalescing",
    notifications: "none",
    retry: "best effort; failure swallowed while cached data remains usable",
    shutdown: "untracked fire-and-forget promise",
    source: "server/services/public/fares.ts:getQuote",
};

/// Reuse the existing executable catalog warmer for an aged request hit.
pub fn start_request_fare_catalog_warm<E: FareCatalogRefreshEffects>(
    state: &mut FareCatalogWarmState,
    effects: &mut E,
    request: &FareCatalogRequest,
) -> FareCatalogWarmAdmission {
    state.start(request, effects)
}

/// Carry one validated public fare line-item selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FareQuoteWarmSelection {
    pub fare_line_item_id: u64,
    pub quantity: u64,
}

/// Carry the exact trip and raw validated selections sent to WSDOT.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FareQuoteWarmRequest {
    pub line_items: Vec<FareQuoteWarmSelection>,
    pub trip: FareCatalogRequest,
}

impl FareQuoteWarmRequest {
    /// Match the source key, including raw sorted selections and omitted round trip.
    pub fn warm_key(&self) -> String {
        let mut selections = self
            .line_items
            .iter()
            .map(|selection| format!("{}x{}", selection.fare_line_item_id, selection.quantity))
            .collect::<Vec<_>>();
        selections.sort();
        format!(
            "quote:{}:{}:{}:{}",
            self.trip.departing_terminal_id,
            self.trip.arriving_terminal_id,
            self.trip.trip_date,
            selections.join(",")
        )
    }
}

/// Fence provider and store callbacks to one admitted quote-key owner.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FareQuoteWarmToken(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FareQuoteWarmStage {
    Provider,
    Store,
}

#[derive(Debug)]
struct ActiveFareQuoteWarm {
    key: String,
    stage: FareQuoteWarmStage,
}

/// Track every process-local in-flight quote key and exact callback token.
pub struct FareQuoteWarmState {
    active_by_token: HashMap<FareQuoteWarmToken, ActiveFareQuoteWarm>,
    key_owners: HashMap<String, FareQuoteWarmToken>,
    next_token: u64,
}

impl FareQuoteWarmState {
    /// Construct empty process-local warm state with a nonzero first token.
    pub fn new() -> Self {
        Self {
            active_by_token: HashMap::new(),
            key_owners: HashMap::new(),
            next_token: 1,
        }
    }

    /// Report whether one exact trip-and-selection key is already admitted.
    pub fn is_in_flight(&self, request: &FareQuoteWarmRequest) -> bool {
        self.key_owners.contains_key(&request.warm_key())
    }

    /// Admit one detached provider fetch or return immediate coalesced success.
    pub fn start<E: FareQuoteWarmEffects>(
        &mut self,
        request: &FareQuoteWarmRequest,
        effects: &mut E,
    ) -> FareQuoteWarmAdmission {
        let key = request.warm_key();
        // a busy key resolves immediately without joining or starting provider work
        if self.key_owners.contains_key(&key) {
            return FareQuoteWarmAdmission::Coalesced;
        }
        let token = FareQuoteWarmToken(self.next_token);
        self.next_token = self
            .next_token
            .checked_add(1)
            .expect("fare quote warm token space exhausted");
        self.key_owners.insert(key.clone(), token);
        self.active_by_token.insert(
            token,
            ActiveFareQuoteWarm {
                key,
                stage: FareQuoteWarmStage::Provider,
            },
        );
        effects.start_quote_provider(request, token);
        FareQuoteWarmAdmission::Started(token)
    }

    /// Accept a provider callback and save only an official quote result.
    pub fn complete_provider<E: FareQuoteWarmEffects>(
        &mut self,
        token: FareQuoteWarmToken,
        outcome: Result<FareQuoteProviderResult<E::Quote>, E::Error>,
        effects: &mut E,
    ) -> FareQuoteWarmEvent {
        let Some(active) = self.active_by_token.get_mut(&token) else {
            return FareQuoteWarmEvent::Ignored;
        };
        // duplicated or stale provider callbacks cannot cross the store boundary
        if active.stage != FareQuoteWarmStage::Provider {
            return FareQuoteWarmEvent::Ignored;
        }
        // only quote results are persisted by the current source
        match outcome {
            Ok(FareQuoteProviderResult::Quote(quote)) => {
                active.stage = FareQuoteWarmStage::Store;
                effects.start_quote_store(quote, token);
                FareQuoteWarmEvent::Saving { token }
            }
            Ok(FareQuoteProviderResult::NotQuote) => {
                self.release(token);
                FareQuoteWarmEvent::Finished {
                    outcome: FareQuoteWarmOutcome::NotQuote,
                    token,
                }
            }
            Err(_) => {
                self.release(token);
                FareQuoteWarmEvent::Finished {
                    outcome: FareQuoteWarmOutcome::ProviderFailed,
                    token,
                }
            }
        }
    }

    /// Accept the exact save callback and swallow either outcome after cleanup.
    pub fn complete_store<E>(
        &mut self,
        token: FareQuoteWarmToken,
        outcome: Result<(), E>,
    ) -> FareQuoteWarmEvent {
        let Some(active) = self.active_by_token.get(&token) else {
            return FareQuoteWarmEvent::Ignored;
        };
        // provider-stage or stale callbacks cannot release the active fetch owner
        if active.stage != FareQuoteWarmStage::Store {
            return FareQuoteWarmEvent::Ignored;
        }
        self.release(token);
        FareQuoteWarmEvent::Finished {
            // both save outcomes resolve the detached best-effort warm
            outcome: if outcome.is_ok() {
                FareQuoteWarmOutcome::Stored
            } else {
                FareQuoteWarmOutcome::StoreFailed
            },
            token,
        }
    }

    /// Release only the exact callback-token owner from both indexes.
    fn release(&mut self, token: FareQuoteWarmToken) {
        let Some(active) = self.active_by_token.remove(&token) else {
            return;
        };
        // stale cleanup cannot delete a later owner of the same key
        if self.key_owners.get(&active.key) == Some(&token) {
            self.key_owners.remove(&active.key);
        }
    }
}

impl Default for FareQuoteWarmState {
    /// Preserve the same nonzero first token as explicit construction.
    fn default() -> Self {
        Self::new()
    }
}

/// Keep provider and store initiation inert and independently injectable.
pub trait FareQuoteWarmEffects {
    type Error;
    type Quote;

    /// Initiate the provider promise without joining it to the request response.
    fn start_quote_provider(&mut self, request: &FareQuoteWarmRequest, token: FareQuoteWarmToken);

    /// Initiate persistence only after the provider returns an official quote.
    fn start_quote_store(&mut self, quote: Self::Quote, token: FareQuoteWarmToken);
}

/// Distinguish a cacheable quote from no-fare and unavailable results.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FareQuoteProviderResult<Q> {
    Quote(Q),
    NotQuote,
}

/// Report whether detached work started or coalesced immediately.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FareQuoteWarmAdmission {
    Coalesced,
    Started(FareQuoteWarmToken),
}

/// Reduce swallowed provider and store failures to fixed internal outcomes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FareQuoteWarmOutcome {
    Stored,
    NotQuote,
    ProviderFailed,
    StoreFailed,
}

/// Report one detached callback without exposing provider or store errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FareQuoteWarmEvent {
    Ignored,
    Saving {
        token: FareQuoteWarmToken,
    },
    Finished {
        outcome: FareQuoteWarmOutcome,
        token: FareQuoteWarmToken,
    },
}

/// Start one request-triggered quote warm without awaiting provider or store work.
pub fn start_request_fare_quote_warm<E: FareQuoteWarmEffects>(
    state: &mut FareQuoteWarmState,
    effects: &mut E,
    request: &FareQuoteWarmRequest,
) -> FareQuoteWarmAdmission {
    state.start(request, effects)
}

#[cfg(test)]
mod tests {
    use super::super::fare_catalog_refresh::{
        FareCatalogProviderResult, FareCatalogWarmEvent, FareCatalogWarmOutcome,
        FareCatalogWarmToken,
    };
    use super::*;

    const CONTRACT_SOURCE: &str = include_str!("../../../shared/contracts/backendOperations.ts");
    const FARE_CACHE_SOURCE: &str = include_str!("../../../server/lib/fareCache.ts");
    const PUBLIC_FARES_SOURCE: &str = include_str!("../../../server/services/public/fares.ts");

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        CatalogProvider(String),
        QuoteProvider(String),
        QuoteStore(&'static str),
    }

    struct Effects {
        calls: Vec<Call>,
        cached_quote: &'static str,
    }

    impl Effects {
        /// Construct one stale-record fixture with no initiated effects.
        fn new() -> Self {
            Self {
                calls: vec![],
                cached_quote: "stale-quote",
            }
        }
    }

    impl FareCatalogRefreshEffects for Effects {
        type Catalog = &'static str;
        type Error = &'static str;

        /// Reject unused scheduled-refresh clock access.
        fn current_pacific_trip_date(&mut self) -> String {
            panic!("request warm does not read the Pacific clock")
        }

        /// Capture the existing catalog provider initiation.
        fn start_catalog_provider(
            &mut self,
            request: &FareCatalogRequest,
            _token: FareCatalogWarmToken,
        ) {
            self.calls.push(Call::CatalogProvider(request.warm_key()));
        }

        /// Reject catalog-store work before its provider callback.
        fn start_catalog_store(&mut self, _catalog: Self::Catalog, _token: FareCatalogWarmToken) {
            panic!("provider callback owns catalog-store initiation")
        }

        /// Reject unused due-refresh clock access.
        fn now_epoch_milliseconds(&mut self) -> i64 {
            panic!("request warm does not read the due-refresh clock")
        }

        /// Reject unused due-candidate selection.
        fn find_refresh_candidates(
            &mut self,
            _before_epoch_seconds: i64,
            _limit: usize,
        ) -> Result<Vec<FareCatalogRequest>, Self::Error> {
            panic!("request warm does not select due entries")
        }
    }

    impl FareQuoteWarmEffects for Effects {
        type Error = &'static str;
        type Quote = &'static str;

        /// Capture one detached provider initiation and its exact key.
        fn start_quote_provider(
            &mut self,
            request: &FareQuoteWarmRequest,
            _token: FareQuoteWarmToken,
        ) {
            self.calls.push(Call::QuoteProvider(request.warm_key()));
        }

        /// Capture one quote-store initiation without mutating the stale fixture.
        fn start_quote_store(&mut self, quote: Self::Quote, _token: FareQuoteWarmToken) {
            self.calls.push(Call::QuoteStore(quote));
        }
    }

    /// Construct one directional trip fixture.
    fn trip(round_trip: bool) -> FareCatalogRequest {
        FareCatalogRequest {
            arriving_terminal_id: "21".to_owned(),
            departing_terminal_id: "16".to_owned(),
            round_trip,
            trip_date: "2026-07-20".to_owned(),
        }
    }

    /// Construct one quote fixture from ordered selection pairs.
    fn quote_request(round_trip: bool, selections: &[(u64, u64)]) -> FareQuoteWarmRequest {
        FareQuoteWarmRequest {
            line_items: selections
                .iter()
                .map(|(fare_line_item_id, quantity)| FareQuoteWarmSelection {
                    fare_line_item_id: *fare_line_item_id,
                    quantity: *quantity,
                })
                .collect(),
            trip: trip(round_trip),
        }
    }

    /// Bind both jobs and aged-hit callsites to their canonical sources.
    #[test]
    fn metadata_and_request_callers_match_sources() {
        assert_eq!(
            REQUEST_FARE_CATALOG_WARM.job_id,
            "job.request-fare-catalog-warm"
        );
        assert_eq!(
            REQUEST_FARE_QUOTE_WARM.job_id,
            "job.request-fare-quote-warm"
        );
        assert!(CONTRACT_SOURCE.contains("lease: \"process-local key coalescing\""));
        assert!(CONTRACT_SOURCE.contains("shutdown: \"untracked fire-and-forget promise\""));
        assert!(
            PUBLIC_FARES_SOURCE
                .contains("warmFareCatalogInBackground(adapter, catalogStore, input);")
        );
        assert!(
            PUBLIC_FARES_SOURCE.contains("warmFareQuoteInBackground(adapter, quoteStore, input);")
        );
        assert!(PUBLIC_FARES_SOURCE.contains("kind: \"stale\","));
        assert!(FARE_CACHE_SOURCE.contains("if (inFlight.has(key))"));
        assert!(FARE_CACHE_SOURCE.contains(".finally(() => inFlight.delete(key))"));
    }

    /// Delegate catalog request warming to the existing tested state machine.
    #[test]
    fn catalog_request_path_reuses_existing_coalescing_and_cleanup() {
        let request = trip(true);
        let mut state = FareCatalogWarmState::new();
        let mut effects = Effects::new();
        let FareCatalogWarmAdmission::Started(token) =
            start_request_fare_catalog_warm(&mut state, &mut effects, &request)
        else {
            panic!("first catalog warm must start");
        };
        assert_eq!(
            start_request_fare_catalog_warm(&mut state, &mut effects, &request),
            FareCatalogWarmAdmission::Coalesced
        );
        assert_eq!(
            state.complete_provider(
                token,
                Ok::<_, &'static str>(FareCatalogProviderResult::Unavailable),
                &mut effects,
            ),
            FareCatalogWarmEvent::Finished {
                outcome: FareCatalogWarmOutcome::Unavailable,
                token,
            }
        );
        assert_eq!(
            effects.calls,
            vec![Call::CatalogProvider("catalog:16:21:2026-07-20".to_owned())]
        );
    }

    /// Match raw lexical selection sorting and the source's omitted round-trip bit.
    #[test]
    fn quote_key_matches_source_without_canonicalizing_selections() {
        let first = quote_request(true, &[(2, 10), (10, 2), (10, 1), (10, 1)]);
        let reordered = quote_request(false, &[(10, 1), (2, 10), (10, 1), (10, 2)]);
        assert_eq!(
            first.warm_key(),
            "quote:16:21:2026-07-20:10x1,10x1,10x2,2x10"
        );
        assert_eq!(first.warm_key(), reordered.warm_key());
        assert!(
            FARE_CACHE_SOURCE.contains(
                ".map(({ fareLineItemId, quantity }) => `${fareLineItemId}x${quantity}`)"
            )
        );
        assert!(FARE_CACHE_SOURCE.contains(".sort()"));
    }

    /// Coalesce equivalent quote keys and return before detached work settles.
    #[test]
    fn quote_request_warm_is_fire_and_forget_and_key_coalesced() {
        let first = quote_request(true, &[(101, 1), (201, 2)]);
        let equivalent = quote_request(true, &[(201, 2), (101, 1)]);
        let mut state = FareQuoteWarmState::new();
        let mut effects = Effects::new();
        let FareQuoteWarmAdmission::Started(token) =
            start_request_fare_quote_warm(&mut state, &mut effects, &first)
        else {
            panic!("first quote warm must start");
        };
        assert_eq!(
            start_request_fare_quote_warm(&mut state, &mut effects, &equivalent),
            FareQuoteWarmAdmission::Coalesced
        );
        assert!(state.is_in_flight(&first));
        assert_eq!(
            effects.calls,
            vec![Call::QuoteProvider(
                "quote:16:21:2026-07-20:101x1,201x2".to_owned()
            )]
        );
        assert_eq!(
            state.complete_provider(
                token,
                Ok::<_, &'static str>(FareQuoteProviderResult::NotQuote),
                &mut effects,
            ),
            FareQuoteWarmEvent::Finished {
                outcome: FareQuoteWarmOutcome::NotQuote,
                token,
            }
        );
        assert!(!state.is_in_flight(&first));
    }

    /// Swallow provider failure, preserve stale data, and permit a later retry.
    #[test]
    fn provider_failure_releases_key_without_touching_stale_record() {
        let request = quote_request(true, &[(101, 1)]);
        let mut state = FareQuoteWarmState::new();
        let mut effects = Effects::new();
        let FareQuoteWarmAdmission::Started(first) = state.start(&request, &mut effects) else {
            panic!("first quote warm must start");
        };
        assert_eq!(
            state.complete_provider::<Effects>(first, Err("provider failed"), &mut effects),
            FareQuoteWarmEvent::Finished {
                outcome: FareQuoteWarmOutcome::ProviderFailed,
                token: first,
            }
        );
        assert_eq!(effects.cached_quote, "stale-quote");
        let FareQuoteWarmAdmission::Started(_) = state.start(&request, &mut effects) else {
            panic!("provider failure cleanup must permit retry");
        };
    }

    /// Hold the key through save and retain stale data when persistence fails.
    #[test]
    fn store_failure_is_swallowed_after_exact_cleanup() {
        let request = quote_request(true, &[(101, 1)]);
        let mut state = FareQuoteWarmState::new();
        let mut effects = Effects::new();
        let FareQuoteWarmAdmission::Started(token) = state.start(&request, &mut effects) else {
            panic!("quote warm must start");
        };
        assert_eq!(
            state.complete_provider(
                token,
                Ok::<_, &'static str>(FareQuoteProviderResult::Quote("fresh-quote")),
                &mut effects,
            ),
            FareQuoteWarmEvent::Saving { token }
        );
        assert!(state.is_in_flight(&request));
        assert_eq!(effects.cached_quote, "stale-quote");
        assert_eq!(
            state.complete_store(token, Err("store failed")),
            FareQuoteWarmEvent::Finished {
                outcome: FareQuoteWarmOutcome::StoreFailed,
                token,
            }
        );
        assert!(!state.is_in_flight(&request));
        assert_eq!(effects.cached_quote, "stale-quote");
        assert_eq!(effects.calls.last(), Some(&Call::QuoteStore("fresh-quote")));
    }

    /// Ignore callbacks that do not own the current provider or store stage.
    #[test]
    fn stale_callbacks_cannot_release_or_duplicate_active_work() {
        let request = quote_request(true, &[(101, 1)]);
        let mut state = FareQuoteWarmState::new();
        let mut effects = Effects::new();
        let FareQuoteWarmAdmission::Started(token) = state.start(&request, &mut effects) else {
            panic!("quote warm must start");
        };
        assert_eq!(
            state.complete_store::<&'static str>(token, Ok(())),
            FareQuoteWarmEvent::Ignored
        );
        assert!(state.is_in_flight(&request));
        assert_eq!(
            state.complete_provider(
                token,
                Ok::<_, &'static str>(FareQuoteProviderResult::Quote("fresh-quote")),
                &mut effects,
            ),
            FareQuoteWarmEvent::Saving { token }
        );
        assert_eq!(
            state.complete_provider(
                token,
                Ok::<_, &'static str>(FareQuoteProviderResult::Quote("duplicate")),
                &mut effects,
            ),
            FareQuoteWarmEvent::Ignored
        );
        assert_eq!(effects.calls.last(), Some(&Call::QuoteStore("fresh-quote")));
        assert!(state.is_in_flight(&request));
    }
}
