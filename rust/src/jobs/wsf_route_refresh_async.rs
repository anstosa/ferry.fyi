//! Drive the route refresh worker pool through the shared endpoint-bound JSON provider.

use std::{future::Future, pin::Pin, task::Poll};

use super::{
    wsf_job_json_async_provider::{
        WsfJobJsonAsyncClient, WsfJobJsonAsyncLocalFailure, WsfJobJsonAsyncResult,
        WsfJobJsonAsyncSourceFailure, WsfJobJsonAsyncTransport,
    },
    wsf_job_json_provider::{
        WsfJobJsonCompletion, WsfJobJsonEndpoint, WsfJobJsonOutcome, WsfJobJsonValue,
    },
    wsf_json_provider::{WsfJsonStatus, WsfJsonTimeout},
    wsf_json_shape::WsfJsonShapeError,
    wsf_route_model_cache::{
        WsfRouteHandle, WsfRouteIdentityMismatch, WsfRouteModelCache, WsfRouteModelCacheUpdate,
    },
    wsf_route_refresh::{
        ROUTE_REFRESH_CONCURRENCY, RunningWsfRoutesRefresh, WsfRouteMate, WsfRoutePairToken,
        WsfRoutePoolEffects, WsfRoutePoolEvent, WsfRouteProjection, WsfRoutesRefreshEffects,
        WsfRoutesRefreshFinishError, WsfRoutesRefreshResult, WsfRoutesRefreshStart,
        start_wsf_routes_refresh,
    },
};

/// Own canonical static route data without embedding generated route facts in this bridge.
pub trait WsfRouteStaticDataAuthority {
    type StaticData;

    /// Return reviewed static data for the exact provider route ID.
    fn static_route_data(&mut self, route_id: &str) -> Self::StaticData;

    /// Merge the source's partial static object into an existing retained model.
    fn merge_existing_static_data(
        &self,
        previous: &Self::StaticData,
        incoming: Self::StaticData,
    ) -> Self::StaticData;
}

/// Sample the service date used by each source-defaulted route-details request.
pub trait WsfRouteDateAuthority {
    /// Return the current WSF service date at the exact physical pair-launch boundary.
    fn current_route_date(&mut self) -> String;
}

/// Name the exact physical request started by the async route actor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WsfRouteRefreshRequestEndpoint {
    TerminalsAndMates {
        date: String,
    },
    RouteDetails {
        date: String,
        departing_terminal_id: String,
        arriving_terminal_id: String,
    },
}

/// Preserve the common-provider phase that produced a source fallback.
pub type WsfRouteRefreshSourceFailure<E, D> = WsfJobJsonAsyncSourceFailure<E, D>;

/// Preserve definite local receipt failure from the sole shared provider lifecycle.
pub type WsfRouteRefreshLocalFailure = WsfJobJsonAsyncLocalFailure;

/// Preserve one endpoint's unavailable source evidence while applying its source fallback.
#[derive(Debug)]
pub struct WsfRouteRefreshFallback<F> {
    pub endpoint: WsfRouteRefreshRequestEndpoint,
    pub failure: F,
}

/// Name every failure that stops the Promise-all result from publishing purge and summary.
#[derive(Debug)]
pub enum WsfRouteRefreshAsyncFailure {
    Local {
        endpoint: WsfRouteRefreshRequestEndpoint,
        source: Box<WsfRouteRefreshLocalFailure>,
    },
    InvalidShape {
        endpoint: WsfRouteRefreshRequestEndpoint,
        status: WsfJsonStatus,
        source: WsfJsonShapeError,
    },
    Cache(WsfRouteIdentityMismatch),
    PoolState,
}

/// Retain provider health beside the first source-compatible rejection.
#[derive(Debug)]
pub struct WsfRouteRefreshAsyncError {
    pub provider_status: WsfJsonStatus,
    pub source: WsfRouteRefreshAsyncFailure,
}

/// Report the retained background worker outcomes after the first Promise-all rejection.
pub struct WsfRouteRefreshDrainResult<F> {
    pub provider_status: WsfJsonStatus,
    pub fallbacks: Vec<WsfRouteRefreshFallback<F>>,
    pub additional_failures: Vec<WsfRouteRefreshAsyncFailure>,
}

/// Return either the absent-mates source no-op or the successful post-purge summary.
pub enum WsfRouteRefreshAsyncResult<F> {
    SkippedNoMates {
        provider_status: WsfJsonStatus,
        fallback: Option<WsfRouteRefreshFallback<F>>,
    },
    Refreshed {
        provider_status: WsfJsonStatus,
        fallbacks: Vec<WsfRouteRefreshFallback<F>>,
        summary: WsfRoutesRefreshResult,
    },
}

/// Carry a route ID beside its actual same-object cache handle for summary borrowing.
pub struct WsfRouteRefreshRoute<S> {
    id: String,
    pub route: WsfRouteHandle<S>,
}

/// Borrow the one shared client used by every WSF refresh.
pub struct WsfRouteRefreshProvider<'a, 'owner, T, P> {
    client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
    access_code: &'a str,
    timeout: WsfJsonTimeout,
}

impl<'a, 'owner, T, P> WsfRouteRefreshProvider<'a, 'owner, T, P> {
    /// Bind the same client without duplicating provider, parser or transport state.
    pub const fn new(
        client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
        access_code: &'a str,
        timeout: WsfJsonTimeout,
    ) -> Self {
        Self {
            client,
            access_code,
            timeout,
        }
    }

    /// Borrow current shared-provider status.
    pub fn status(&self) -> WsfJsonStatus {
        self.client.status()
    }
}

type WsfRouteRequestOutcome<E, D> = WsfJobJsonAsyncResult<E, D>;
type WsfRouteRequestAttempt<'a, E, D> =
    Pin<Box<dyn Future<Output = WsfRouteRequestOutcome<E, D>> + 'a>>;

struct ActivePair<'a, E, D> {
    attempt: WsfRouteRequestAttempt<'a, E, D>,
    endpoint: WsfRouteRefreshRequestEndpoint,
    mate: WsfRouteMate,
    token: WsfRoutePairToken,
}

struct RouteBridge<'a, 'owner, T, P, A>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
    A: WsfRouteStaticDataAuthority,
{
    access_code: &'a str,
    cache: &'a mut WsfRouteModelCache<A::StaticData>,
    fallbacks: Vec<WsfRouteRefreshFallback<WsfRouteRefreshSourceFailure<T::Error, P::Error>>>,
    mates: Option<Vec<WsfRouteMate>>,
    client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
    route_dates: &'a mut dyn WsfRouteDateAuthority,
    static_data: &'a mut A,
    tasks: [Option<ActivePair<'a, T::Error, P::Error>>; ROUTE_REFRESH_CONCURRENCY],
    timeout: WsfJsonTimeout,
}

/// Retain admitted worker futures after the caller observes the first pool rejection.
pub struct WsfRouteRefreshDrain<'a, 'owner, T, P, A>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
    A: WsfRouteStaticDataAuthority,
{
    bridge: RouteBridge<'a, 'owner, T, P, A>,
    running: RunningWsfRoutesRefresh<WsfRouteRefreshRoute<A::StaticData>>,
}

/// Distinguish a settled rejection from one whose admitted workers still need supervision.
pub enum WsfRouteRefreshAsyncRejection<'a, 'owner, T, P, A>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
    A: WsfRouteStaticDataAuthority,
{
    Terminal {
        error: WsfRouteRefreshAsyncError,
        fallbacks: Vec<WsfRouteRefreshFallback<WsfRouteRefreshSourceFailure<T::Error, P::Error>>>,
    },
    Draining {
        error: WsfRouteRefreshAsyncError,
        drain: Box<WsfRouteRefreshDrain<'a, 'owner, T, P, A>>,
    },
}

impl<'a, 'owner, T, P, A> RouteBridge<'a, 'owner, T, P, A>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
    A: WsfRouteStaticDataAuthority,
{
    /// Admit a physical request synchronously and retain its one common settlement future.
    fn start_attempt(
        &self,
        common: WsfJobJsonEndpoint,
    ) -> WsfRouteRequestAttempt<'a, T::Error, P::Error> {
        Box::pin(self.client.start(common, self.access_code, self.timeout))
    }

    /// Preserve all previously observed typed fallbacks on a settled pool rejection.
    fn terminal_rejection(
        &mut self,
        source: WsfRouteRefreshAsyncFailure,
    ) -> WsfRouteRefreshAsyncRejection<'a, 'owner, T, P, A> {
        WsfRouteRefreshAsyncRejection::Terminal {
            error: WsfRouteRefreshAsyncError {
                provider_status: self.client.status(),
                source,
            },
            fallbacks: std::mem::take(&mut self.fallbacks),
        }
    }

    /// Await any active worker in deterministic poll order while all remain in custody.
    async fn settle_next_pair(
        &mut self,
    ) -> (
        WsfRoutePairToken,
        Result<Option<WsfRouteRefreshRoute<A::StaticData>>, WsfRouteRefreshAsyncFailure>,
    ) {
        std::future::poll_fn(|context| {
            // worker-index poll order cannot change shared queue claim semantics
            for worker_index in 0..self.tasks.len() {
                let ready = {
                    let Some(active) = self.tasks[worker_index].as_mut() else {
                        continue;
                    };
                    match active.attempt.as_mut().poll(context) {
                        Poll::Ready(outcome) => Some(outcome),
                        Poll::Pending => None,
                    }
                };
                // only a settled task releases its worker slot
                if let Some(outcome) = ready {
                    let active = self.tasks[worker_index]
                        .take()
                        .expect("ready worker remains active");
                    let result = self.apply_pair_completion(active.endpoint, active.mate, outcome);
                    return Poll::Ready((active.token, result));
                }
            }
            Poll::Pending
        })
        .await
    }

    /// Report whether the accepted pool admitted at least one physical route request.
    fn has_active_tasks(&self) -> bool {
        self.tasks.iter().any(Option::is_some)
    }

    /// Apply one route-details completion and mutate cache in physical completion order.
    fn apply_pair_completion(
        &mut self,
        endpoint: WsfRouteRefreshRequestEndpoint,
        mate: WsfRouteMate,
        outcome: WsfRouteRequestOutcome<T::Error, P::Error>,
    ) -> Result<Option<WsfRouteRefreshRoute<A::StaticData>>, WsfRouteRefreshAsyncFailure> {
        let completion = outcome.map_err(|source| WsfRouteRefreshAsyncFailure::Local {
            endpoint: endpoint.clone(),
            source: Box::new(source),
        })?;
        let status = self.client.status();
        let details = match narrow_route_details(completion) {
            Ok(WsfRouteValue::Value(value)) => value,
            Ok(WsfRouteValue::Unavailable { fallback, failure }) => {
                self.fallbacks.push(WsfRouteRefreshFallback {
                    endpoint: endpoint.clone(),
                    failure,
                });
                fallback
            }
            Err(WsfRouteNarrowError::InvalidShape(source)) => {
                return Err(WsfRouteRefreshAsyncFailure::InvalidShape {
                    endpoint,
                    status,
                    source,
                });
            }
            Err(WsfRouteNarrowError::Unexpected) => {
                return Err(WsfRouteRefreshAsyncFailure::PoolState);
            }
        };
        let Some(details) = details else {
            return Ok(None);
        };
        let route_id = details.route_id.clone();
        let mut projection = WsfRouteProjection {
            static_data: self.static_data.static_route_data(&route_id),
            details,
        };
        let route = match self.cache.get(&route_id) {
            Some(route) => {
                // CacheableModel.update assigns only own fields present in the incoming object
                projection.static_data = self.static_data.merge_existing_static_data(
                    &route.publication().projection.static_data,
                    projection.static_data,
                );
                self.cache
                    .update_pair(
                        &route,
                        projection,
                        &mate.departing_terminal_id,
                        &mate.arriving_terminal_id,
                    )
                    .map_err(WsfRouteRefreshAsyncFailure::Cache)?;
                self.cache.save(&route);
                route
            }
            None => {
                let WsfRouteModelCacheUpdate { route, .. } = self.cache.get_or_create(
                    projection,
                    vec![mate.departing_terminal_id, mate.arriving_terminal_id],
                );
                // created routes receive the shared explicit save after getOrCreate's save
                self.cache.save(&route);
                route
            }
        };
        Ok(Some(WsfRouteRefreshRoute {
            id: route_id,
            route,
        }))
    }
}

impl<T, P, A> WsfRouteRefreshDrain<'_, '_, T, P, A>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
    A: WsfRouteStaticDataAuthority,
{
    /// Preserve immediate outer-finally warming publication before background drain settlement.
    pub fn set_warming(&mut self, warming: bool) {
        self.bridge.client.set_warming(warming);
    }

    /// Borrow shared-provider status while the drain receipt owns its admitted workers.
    pub fn provider_status(&self) -> WsfJsonStatus {
        self.bridge.client.status()
    }

    /// Sample outstanding receipts on the shared provider, including any other admitted jobs.
    pub fn pending_requests(&self) -> usize {
        self.bridge.client.pending_requests()
    }

    /// Drain every admitted survivor and its replacement work without publishing purge or summary.
    pub async fn settle(
        mut self: Box<Self>,
    ) -> WsfRouteRefreshDrainResult<WsfRouteRefreshSourceFailure<T::Error, P::Error>> {
        let mut additional_failures = Vec::new();
        // surviving workers retain the source queue after the first rejected worker exits
        while self.bridge.has_active_tasks() {
            let (token, outcome) = self.bridge.settle_next_pair().await;
            match self.running.complete_pair(token, outcome, &mut self.bridge) {
                WsfRoutePoolEvent::Ignored => {
                    unreachable!("sealed drain token belongs to one retained route worker")
                }
                WsfRoutePoolEvent::Failure { source, .. } => {
                    additional_failures.push(source);
                }
                WsfRoutePoolEvent::Running | WsfRoutePoolEvent::SettledAfterFailure => {}
                WsfRoutePoolEvent::Succeeded => {
                    unreachable!("drain begins only after the pool barrier rejects")
                }
            }
        }
        WsfRouteRefreshDrainResult {
            provider_status: self.bridge.client.status(),
            fallbacks: self.bridge.fallbacks,
            additional_failures,
        }
    }
}

impl<T, P, A> WsfRoutePoolEffects for RouteBridge<'_, '_, T, P, A>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
    A: WsfRouteStaticDataAuthority,
{
    /// Start the exact date/pair endpoint in the worker slot selected by the accepted pool.
    fn start_route_pair(
        &mut self,
        worker_index: usize,
        _pair_index: usize,
        mate: &WsfRouteMate,
        token: WsfRoutePairToken,
    ) {
        let date = self.route_dates.current_route_date();
        let endpoint = WsfRouteRefreshRequestEndpoint::RouteDetails {
            date: date.clone(),
            departing_terminal_id: mate.departing_terminal_id.clone(),
            arriving_terminal_id: mate.arriving_terminal_id.clone(),
        };
        let common = WsfJobJsonEndpoint::RouteDetails {
            date,
            departing_terminal_id: mate.departing_terminal_id.clone(),
            arriving_terminal_id: mate.arriving_terminal_id.clone(),
        };
        let attempt = self.start_attempt(common);
        self.tasks[worker_index] = Some(ActivePair {
            attempt,
            endpoint,
            mate: mate.clone(),
            token,
        });
    }
}

impl<T, P, A> WsfRoutesRefreshEffects for RouteBridge<'_, '_, T, P, A>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
    A: WsfRouteStaticDataAuthority,
{
    type Error = WsfRouteRefreshAsyncFailure;
    type Route = WsfRouteRefreshRoute<A::StaticData>;

    /// Return the already-settled mates response exactly once before worker launch.
    fn fetch_mates(&mut self, _date: &str) -> Result<Option<Vec<WsfRouteMate>>, Self::Error> {
        Ok(self.mates.take())
    }

    /// Purge removed-terminal routes only after the complete pool succeeds.
    fn purge_removed_terminal_data(&mut self) -> Result<(), Self::Error> {
        self.cache.purge_removed();
        Ok(())
    }

    /// Borrow the stable route ID retained beside the cache handle.
    fn route_id<'a>(&self, route: &'a Self::Route) -> &'a str {
        &route.id
    }

    /// Return the post-purge route cache size.
    fn cached_route_count(&mut self) -> usize {
        self.cache.len()
    }
}

/// Fetch mates, run four physical workers, and publish purge and summary only after success.
///
/// A first pair failure is returned immediately. When other workers remain admitted, the
/// rejection carries a drain receipt that must be supervised to settlement. Dropping that receipt
/// requires retiring the shared provider actor rather than synthesizing a cancellation response.
pub async fn refresh_wsf_routes_async<'call, 'source, 'owner, T, P, A>(
    source: &'call WsfRouteRefreshProvider<'source, 'owner, T, P>,
    cache: &'call mut WsfRouteModelCache<A::StaticData>,
    static_data: &'call mut A,
    route_dates: &'call mut dyn WsfRouteDateAuthority,
    date: &str,
) -> Result<
    WsfRouteRefreshAsyncResult<WsfRouteRefreshSourceFailure<T::Error, P::Error>>,
    WsfRouteRefreshAsyncRejection<'call, 'owner, T, P, A>,
>
where
    'source: 'call,
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
    A: WsfRouteStaticDataAuthority,
{
    let mut bridge = RouteBridge {
        access_code: source.access_code,
        cache,
        fallbacks: Vec::new(),
        mates: None,
        client: source.client,
        route_dates,
        static_data,
        tasks: std::array::from_fn(|_| None),
        timeout: source.timeout,
    };
    let mates_endpoint = WsfRouteRefreshRequestEndpoint::TerminalsAndMates {
        date: date.to_owned(),
    };
    let mates_attempt = bridge.start_attempt(WsfJobJsonEndpoint::TerminalsAndMates {
        date: date.to_owned(),
    });
    let mates_completion = mates_attempt.await.map_err(|source| {
        bridge.terminal_rejection(WsfRouteRefreshAsyncFailure::Local {
            endpoint: mates_endpoint.clone(),
            source: Box::new(source),
        })
    })?;
    let status = bridge.client.status();
    let (mates, fallback) = match narrow_mates(mates_completion) {
        Ok(WsfRouteValue::Value(value)) => (value, None),
        Ok(WsfRouteValue::Unavailable { fallback, failure }) => (
            fallback,
            Some(WsfRouteRefreshFallback {
                endpoint: mates_endpoint.clone(),
                failure,
            }),
        ),
        Err(WsfRouteNarrowError::InvalidShape(source)) => {
            return Err(
                bridge.terminal_rejection(WsfRouteRefreshAsyncFailure::InvalidShape {
                    endpoint: mates_endpoint,
                    status,
                    source,
                }),
            );
        }
        Err(WsfRouteNarrowError::Unexpected) => {
            return Err(bridge.terminal_rejection(WsfRouteRefreshAsyncFailure::PoolState));
        }
    };
    let Some(mates) = mates else {
        return Ok(WsfRouteRefreshAsyncResult::SkippedNoMates {
            provider_status: status,
            fallback,
        });
    };
    // the accepted actor owns retired-terminal filtering before worker admission
    bridge.mates = Some(mates);
    let running = start_wsf_routes_refresh(date, &mut bridge)
        .map_err(|source| bridge.terminal_rejection(source))?;
    let WsfRoutesRefreshStart::Running(mut running) = running else {
        return Ok(WsfRouteRefreshAsyncResult::SkippedNoMates {
            provider_status: bridge.client.status(),
            fallback,
        });
    };
    // an all-retired mates response succeeds without admitting a route-detail request
    if !bridge.has_active_tasks() {
        let summary = running.finish(&mut bridge).map_err(|source| {
            bridge.terminal_rejection(match source {
                WsfRoutesRefreshFinishError::PoolNotSuccessful => {
                    WsfRouteRefreshAsyncFailure::PoolState
                }
                WsfRoutesRefreshFinishError::Purge(source) => source,
            })
        })?;
        return Ok(WsfRouteRefreshAsyncResult::Refreshed {
            provider_status: bridge.client.status(),
            fallbacks: bridge.fallbacks,
            summary,
        });
    }
    // the first rejected pair returns immediately while successful workers keep queue custody
    loop {
        let (token, outcome) = bridge.settle_next_pair().await;
        match running.complete_pair(token, outcome, &mut bridge) {
            WsfRoutePoolEvent::Ignored => {
                unreachable!("sealed completion token belongs to one active route worker")
            }
            WsfRoutePoolEvent::Running => {}
            WsfRoutePoolEvent::Succeeded => break,
            WsfRoutePoolEvent::SettledAfterFailure => {
                unreachable!("the first pool failure transfers a drain receipt immediately")
            }
            WsfRoutePoolEvent::Failure {
                background_settled,
                source,
                ..
            } => {
                let error = WsfRouteRefreshAsyncError {
                    provider_status: bridge.client.status(),
                    source,
                };
                // no drain receipt is needed when the rejecting worker closes the whole pool
                if background_settled {
                    return Err(WsfRouteRefreshAsyncRejection::Terminal {
                        error,
                        fallbacks: bridge.fallbacks,
                    });
                }
                return Err(WsfRouteRefreshAsyncRejection::Draining {
                    error,
                    drain: Box::new(WsfRouteRefreshDrain { bridge, running }),
                });
            }
        }
    }
    let summary = running.finish(&mut bridge).map_err(|source| {
        bridge.terminal_rejection(match source {
            WsfRoutesRefreshFinishError::PoolNotSuccessful => {
                WsfRouteRefreshAsyncFailure::PoolState
            }
            WsfRoutesRefreshFinishError::Purge(source) => source,
        })
    })?;
    // the mates fallback is impossible on the running branch but preserve the invariant explicitly
    if let Some(fallback) = fallback {
        bridge.fallbacks.push(fallback);
    }
    Ok(WsfRouteRefreshAsyncResult::Refreshed {
        provider_status: bridge.client.status(),
        fallbacks: bridge.fallbacks,
        summary,
    })
}

enum WsfRouteValue<T, F> {
    Value(T),
    Unavailable { fallback: T, failure: F },
}

enum WsfRouteNarrowError {
    InvalidShape(WsfJsonShapeError),
    Unexpected,
}

/// Narrow the mates endpoint without replacing its typed source fallback.
fn narrow_mates<F>(
    completion: WsfJobJsonCompletion<F>,
) -> Result<WsfRouteValue<Option<Vec<WsfRouteMate>>, F>, WsfRouteNarrowError> {
    let (endpoint, outcome) = completion.into_parts();
    // a sealed completion must retain both endpoint and matching value variant
    if !matches!(endpoint, WsfJobJsonEndpoint::TerminalsAndMates { .. }) {
        return Err(WsfRouteNarrowError::Unexpected);
    }
    match outcome {
        WsfJobJsonOutcome::Value(WsfJobJsonValue::TerminalsAndMates(value)) => {
            Ok(WsfRouteValue::Value(value))
        }
        WsfJobJsonOutcome::Unavailable {
            fallback: WsfJobJsonValue::TerminalsAndMates(None),
            failure,
        } => Ok(WsfRouteValue::Unavailable {
            fallback: None,
            failure,
        }),
        WsfJobJsonOutcome::InvalidShape(source) => Err(WsfRouteNarrowError::InvalidShape(source)),
        _ => Err(WsfRouteNarrowError::Unexpected),
    }
}

/// Narrow one route-details endpoint without replacing its typed source fallback.
fn narrow_route_details<F>(
    completion: WsfJobJsonCompletion<F>,
) -> Result<WsfRouteValue<Option<super::wsf_route_refresh::WsfRouteDetails>, F>, WsfRouteNarrowError>
{
    let (endpoint, outcome) = completion.into_parts();
    // a sealed completion must retain both endpoint and matching value variant
    if !matches!(endpoint, WsfJobJsonEndpoint::RouteDetails { .. }) {
        return Err(WsfRouteNarrowError::Unexpected);
    }
    match outcome {
        WsfJobJsonOutcome::Value(WsfJobJsonValue::RouteDetails(value)) => {
            Ok(WsfRouteValue::Value(value))
        }
        WsfJobJsonOutcome::Unavailable {
            fallback: WsfJobJsonValue::RouteDetails(None),
            failure,
        } => Ok(WsfRouteValue::Unavailable {
            fallback: None,
            failure,
        }),
        WsfJobJsonOutcome::InvalidShape(source) => Err(WsfRouteNarrowError::InvalidShape(source)),
        _ => Err(WsfRouteNarrowError::Unexpected),
    }
}

#[cfg(test)]
#[path = "wsf_route_refresh_async_tests.rs"]
mod tests;
