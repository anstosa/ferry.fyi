//! Drive the held daily normal-route source through actual provider, cache and SQL ports.

use std::{cmp::Ordering, future::Future, pin::Pin, task::Poll};

use crate::persistence::normal_route_vessel_sql::{
    NormalRouteVesselSqlTransport, NormalVesselSqlError, persist_normal_route_assignments,
};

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
    wsf_normal_route_vessels::{
        NORMAL_ROUTE_REQUEST_CONCURRENCY, NORMAL_ROUTE_SAMPLE_DAYS, NormalRouteCapacity,
        NormalRoutePair, NormalRouteVesselAssignment, NormalRouteVesselObservation,
        NormalRouteVesselResult, WsfNormalRouteSchedule, calculate_normal_route_vessel_assignments,
        calculate_route_capacity, observations_from_schedule, select_representative_route_pairs,
    },
    wsf_route_model_cache::WsfRouteModelCache,
    wsf_route_refresh::WsfRouteMate,
    wsf_route_static_authority::WsfRouteStaticMetadata,
    wsf_vessel_model_cache::WsfVesselModelCache,
};

/// Supply the source-compatible sample dates, wall clock and installed label ordering.
pub trait WsfNormalRouteDailyAuthority {
    /// Project one calendar offset from the invocation's retained start date.
    fn sample_date(&mut self, offset_days: usize) -> String;

    /// Read the rounded current epoch second after every sample date is built.
    fn calculated_at_seconds(&mut self) -> i64;

    /// Compare vessel labels using the installed source locale.
    fn compare_vessel_names(&self, left: &str, right: &str) -> Ordering;
}

/// Name the physical source request whose result was observed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WsfNormalRouteDailyEndpoint {
    TerminalsAndMates {
        date: String,
    },
    RouteDetails {
        date: String,
        departing_terminal_id: String,
        arriving_terminal_id: String,
    },
    Schedule {
        date: String,
        departing_terminal_id: String,
        arriving_terminal_id: String,
    },
}

/// Retain unavailable-provider evidence while applying the source's null fallback.
#[derive(Debug)]
pub struct WsfNormalRouteDailyFallback<F> {
    pub endpoint: WsfNormalRouteDailyEndpoint,
    pub failure: F,
}

/// Name source-bound failures before persistence begins.
#[derive(Debug)]
pub enum WsfNormalRouteDailySourceFailure {
    Local {
        endpoint: WsfNormalRouteDailyEndpoint,
        source: Box<WsfJobJsonAsyncLocalFailure>,
    },
    InvalidShape {
        endpoint: WsfNormalRouteDailyEndpoint,
        status: WsfJsonStatus,
        source: WsfJsonShapeError,
    },
    UnexpectedCompletion,
}

/// Preserve the first rejecting source or accepted SQL phase.
#[derive(Debug)]
pub enum WsfNormalRouteDailyFailure<E> {
    Source(WsfNormalRouteDailySourceFailure),
    Sql(NormalVesselSqlError<E>),
}

/// Report the first rejection beside shared provider health.
#[derive(Debug)]
pub struct WsfNormalRouteDailyError<E> {
    pub provider_status: WsfJsonStatus,
    pub source: WsfNormalRouteDailyFailure<E>,
}

/// Return source summary and every non-rejecting provider fallback.
pub struct WsfNormalRouteDailyActualResult<F> {
    pub fallbacks: Vec<WsfNormalRouteDailyFallback<F>>,
    pub provider_status: WsfJsonStatus,
    pub summary: NormalRouteVesselResult,
}

/// Report retained survivor outcomes after the caller receives the first rejection.
pub struct WsfNormalRouteDailyDrainResult<F> {
    pub additional_failures: Vec<WsfNormalRouteDailySourceFailure>,
    pub fallbacks: Vec<WsfNormalRouteDailyFallback<F>>,
    pub provider_status: WsfJsonStatus,
}

/// Borrow the common provider lifecycle without duplicating transport or parser state.
pub struct WsfNormalRouteDailyProvider<'a, 'owner, T, P> {
    client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
    access_code: &'a str,
    timeout: WsfJsonTimeout,
}

impl<'a, 'owner, T, P> WsfNormalRouteDailyProvider<'a, 'owner, T, P> {
    /// Bind the exact shared client and one invocation's request settings.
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
}

type SourceFailure<T, P> = WsfJobJsonAsyncSourceFailure<
    <T as WsfJobJsonAsyncTransport>::Error,
    <P as super::wsf_job_json_provider::WsfJobJsonParser>::Error,
>;
type RequestAttempt<'a, E, D> = Pin<Box<dyn Future<Output = WsfJobJsonAsyncResult<E, D>> + 'a>>;

#[derive(Clone)]
enum PoolRequest {
    RouteDetails { date: String, mate: WsfRouteMate },
    Schedule { date: String, pair: NormalRoutePair },
}

enum PoolValue {
    RoutePair(Option<NormalRoutePair>),
    Observations(Vec<NormalRouteVesselObservation>),
}

struct ActiveRequest<'a, E, D> {
    attempt: RequestAttempt<'a, E, D>,
    index: usize,
    request: PoolRequest,
}

struct RequestPool<'a, 'owner, T, P>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    access_code: &'a str,
    client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
    fallbacks: Vec<WsfNormalRouteDailyFallback<SourceFailure<T, P>>>,
    next_index: usize,
    requests: Vec<PoolRequest>,
    results: Vec<Option<PoolValue>>,
    tasks: [Option<ActiveRequest<'a, T::Error, P::Error>>; NORMAL_ROUTE_REQUEST_CONCURRENCY],
    timeout: WsfJsonTimeout,
}

/// Retain already-started workers and their remaining shared queue after first rejection.
pub struct WsfNormalRouteDailyDrain<'a, 'owner, T, P>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    pool: RequestPool<'a, 'owner, T, P>,
}

/// Distinguish a settled failure from one carrying admitted survivor custody.
pub enum WsfNormalRouteDailyRejection<'a, 'owner, T, P, E>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    Terminal {
        error: WsfNormalRouteDailyError<E>,
        fallbacks: Vec<WsfNormalRouteDailyFallback<SourceFailure<T, P>>>,
    },
    Draining {
        error: WsfNormalRouteDailyError<E>,
        drain: Box<WsfNormalRouteDailyDrain<'a, 'owner, T, P>>,
    },
}

struct PoolSuccess<T, P>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    fallbacks: Vec<WsfNormalRouteDailyFallback<SourceFailure<T, P>>>,
    values: Vec<PoolValue>,
}

enum PoolRejection<'a, 'owner, T, P>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    Terminal {
        source: WsfNormalRouteDailySourceFailure,
        fallbacks: Vec<WsfNormalRouteDailyFallback<SourceFailure<T, P>>>,
    },
    Draining {
        source: WsfNormalRouteDailySourceFailure,
        pool: Box<RequestPool<'a, 'owner, T, P>>,
    },
}

impl<'a, 'owner, T, P> RequestPool<'a, 'owner, T, P>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    /// Start the source worker count synchronously before observing any settlement.
    fn new(
        source: &'a WsfNormalRouteDailyProvider<'a, 'owner, T, P>,
        requests: Vec<PoolRequest>,
    ) -> Self {
        let result_count = requests.len();
        let mut pool = Self {
            access_code: source.access_code,
            client: source.client,
            fallbacks: Vec::new(),
            next_index: 0,
            requests,
            results: std::iter::repeat_with(|| None).take(result_count).collect(),
            tasks: std::array::from_fn(|_| None),
            timeout: source.timeout,
        };
        let worker_count = result_count.min(NORMAL_ROUTE_REQUEST_CONCURRENCY);
        // each worker claims its first source item before Promise-all observes results
        for worker_index in 0..worker_count {
            pool.start_next(worker_index);
        }
        pool
    }

    /// Claim the next item for one surviving worker and start its provider lifecycle.
    fn start_next(&mut self, worker_index: usize) {
        // an exhausted queue leaves this worker slot terminally empty
        if self.next_index >= self.requests.len() {
            return;
        }
        let index = self.next_index;
        self.next_index += 1;
        let request = self.requests[index].clone();
        let common = common_endpoint(&request);
        let attempt = Box::pin(self.client.start(common, self.access_code, self.timeout));
        self.tasks[worker_index] = Some(ActiveRequest {
            attempt,
            index,
            request,
        });
    }

    /// Report whether at least one worker still owns an accepted or locally settled attempt.
    fn has_active_tasks(&self) -> bool {
        self.tasks.iter().any(Option::is_some)
    }

    /// Await one ready worker in stable worker-index poll order.
    async fn settle_next(
        &mut self,
    ) -> (
        usize,
        usize,
        Result<PoolValue, WsfNormalRouteDailySourceFailure>,
    ) {
        std::future::poll_fn(|context| {
            // stable worker order preserves the source's shared next-index claim behavior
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
                // only a terminal attempt releases its worker slot
                if let Some(outcome) = ready {
                    let active = self.tasks[worker_index]
                        .take()
                        .expect("ready normal-route worker remains active");
                    let result = self.apply_completion(active.request, outcome);
                    return Poll::Ready((worker_index, active.index, result));
                }
            }
            Poll::Pending
        })
        .await
    }

    /// Apply endpoint-bound value narrowing and source fallback semantics.
    fn apply_completion(
        &mut self,
        request: PoolRequest,
        outcome: WsfJobJsonAsyncResult<T::Error, P::Error>,
    ) -> Result<PoolValue, WsfNormalRouteDailySourceFailure> {
        let endpoint = public_endpoint(&request);
        let completion = outcome.map_err(|source| WsfNormalRouteDailySourceFailure::Local {
            endpoint: endpoint.clone(),
            source: Box::new(source),
        })?;
        let status = self.client.status();
        match request {
            PoolRequest::RouteDetails { mate, .. } => {
                let route_id = match narrow_normal_route_id(completion) {
                    Ok(SourceValue::Value(value)) => value,
                    Ok(SourceValue::Unavailable { fallback, failure }) => {
                        self.fallbacks.push(WsfNormalRouteDailyFallback {
                            endpoint: endpoint.clone(),
                            failure,
                        });
                        fallback
                    }
                    Err(NarrowError::InvalidShape(source)) => {
                        return Err(WsfNormalRouteDailySourceFailure::InvalidShape {
                            endpoint,
                            status,
                            source,
                        });
                    }
                    Err(NarrowError::Unexpected) => {
                        return Err(WsfNormalRouteDailySourceFailure::UnexpectedCompletion);
                    }
                };
                Ok(PoolValue::RoutePair(route_id.map(|route_id| {
                    NormalRoutePair {
                        arriving_id: mate.arriving_terminal_id,
                        departing_id: mate.departing_terminal_id,
                        route_id,
                    }
                })))
            }
            PoolRequest::Schedule { date, pair } => {
                let schedule = match narrow_normal_schedule(completion) {
                    Ok(SourceValue::Value(value)) => value,
                    Ok(SourceValue::Unavailable { fallback, failure }) => {
                        self.fallbacks.push(WsfNormalRouteDailyFallback {
                            endpoint: endpoint.clone(),
                            failure,
                        });
                        fallback
                    }
                    Err(NarrowError::InvalidShape(source)) => {
                        return Err(WsfNormalRouteDailySourceFailure::InvalidShape {
                            endpoint,
                            status,
                            source,
                        });
                    }
                    Err(NarrowError::Unexpected) => {
                        return Err(WsfNormalRouteDailySourceFailure::UnexpectedCompletion);
                    }
                };
                Ok(PoolValue::Observations(observations_from_schedule(
                    &pair,
                    &date,
                    schedule.as_ref(),
                )))
            }
        }
    }

    /// Run until all workers succeed or the first worker rejects.
    async fn run(mut self) -> Result<PoolSuccess<T, P>, PoolRejection<'a, 'owner, T, P>> {
        // successful workers retain their slot and claim the next queued item
        while self.has_active_tasks() {
            let (worker_index, result_index, outcome) = self.settle_next().await;
            match outcome {
                Ok(value) => {
                    self.results[result_index] = Some(value);
                    self.start_next(worker_index);
                }
                Err(source) => {
                    // Promise-all rejects now while every other worker retains queue custody
                    if self.has_active_tasks() {
                        return Err(PoolRejection::Draining {
                            source,
                            pool: Box::new(self),
                        });
                    }
                    return Err(PoolRejection::Terminal {
                        source,
                        fallbacks: self.fallbacks,
                    });
                }
            }
        }
        let values = self
            .results
            .into_iter()
            .map(|value| value.expect("successful pool fills every claimed result"))
            .collect();
        Ok(PoolSuccess {
            fallbacks: self.fallbacks,
            values,
        })
    }
}

impl<T, P> WsfNormalRouteDailyDrain<'_, '_, T, P>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    /// Drain every surviving worker and replacement claim without publishing source results.
    pub async fn settle(
        mut self: Box<Self>,
    ) -> WsfNormalRouteDailyDrainResult<SourceFailure<T, P>> {
        let mut additional_failures = Vec::new();
        // only workers that have not rejected may continue claiming the shared queue
        while self.pool.has_active_tasks() {
            let (worker_index, _, outcome) = self.pool.settle_next().await;
            match outcome {
                Ok(_) => self.pool.start_next(worker_index),
                Err(source) => additional_failures.push(source),
            }
        }
        WsfNormalRouteDailyDrainResult {
            additional_failures,
            fallbacks: self.pool.fallbacks,
            provider_status: self.pool.client.status(),
        }
    }
}

/// Run the exact held daily source graph without changing cadence or scheduler ownership.
pub async fn refresh_wsf_normal_route_daily_actual<'call, 'source, 'owner, T, P, S, A>(
    source: &'call WsfNormalRouteDailyProvider<'source, 'owner, T, P>,
    route_cache: &mut WsfRouteModelCache<WsfRouteStaticMetadata>,
    vessel_cache: &WsfVesselModelCache,
    sql: &mut S,
    authority: &mut A,
) -> Result<
    WsfNormalRouteDailyActualResult<SourceFailure<T, P>>,
    WsfNormalRouteDailyRejection<'call, 'owner, T, P, S::Error>,
>
where
    'source: 'call,
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
    S: NormalRouteVesselSqlTransport,
    A: WsfNormalRouteDailyAuthority,
{
    let sample_dates = (0..NORMAL_ROUTE_SAMPLE_DAYS)
        .map(|offset| authority.sample_date(offset))
        .collect::<Vec<_>>();
    let calculated_at = authority.calculated_at_seconds();
    let mut fallbacks = Vec::new();
    let first_date = sample_dates
        .first()
        .expect("normal-route sample window is nonempty")
        .clone();
    let mates_endpoint = WsfNormalRouteDailyEndpoint::TerminalsAndMates {
        date: first_date.clone(),
    };
    let mates_completion = match source
        .client
        .start(
            WsfJobJsonEndpoint::TerminalsAndMates {
                date: first_date.clone(),
            },
            source.access_code,
            source.timeout,
        )
        .await
    {
        Ok(completion) => completion,
        Err(failure) => {
            return Err(terminal_source_rejection(
                source,
                WsfNormalRouteDailySourceFailure::Local {
                    endpoint: mates_endpoint.clone(),
                    source: Box::new(failure),
                },
                fallbacks,
            ));
        }
    };
    let status = source.client.status();
    let mates = match narrow_mates(mates_completion) {
        Ok(SourceValue::Value(value)) => value,
        Ok(SourceValue::Unavailable { fallback, failure }) => {
            fallbacks.push(WsfNormalRouteDailyFallback {
                endpoint: mates_endpoint.clone(),
                failure,
            });
            fallback
        }
        Err(NarrowError::InvalidShape(shape)) => {
            return Err(terminal_source_rejection(
                source,
                WsfNormalRouteDailySourceFailure::InvalidShape {
                    endpoint: mates_endpoint,
                    status,
                    source: shape,
                },
                fallbacks,
            ));
        }
        Err(NarrowError::Unexpected) => {
            return Err(terminal_source_rejection(
                source,
                WsfNormalRouteDailySourceFailure::UnexpectedCompletion,
                fallbacks,
            ));
        }
    };
    let route_pairs = match mates {
        Some(mates) => {
            let requests = mates
                .into_iter()
                .map(|mate| PoolRequest::RouteDetails {
                    date: first_date.clone(),
                    mate,
                })
                .collect();
            let success = match run_pool(source, requests).await {
                Ok(success) => success,
                Err(rejection) => {
                    return Err(map_pool_rejection(source, fallbacks, rejection));
                }
            };
            fallbacks.extend(success.fallbacks);
            select_representative_route_pairs(
                success
                    .values
                    .into_iter()
                    .map(|value| match value {
                        PoolValue::RoutePair(pair) => pair,
                        PoolValue::Observations(_) => {
                            unreachable!("route discovery emits only route-pair values")
                        }
                    })
                    .collect(),
            )
        }
        None => Vec::new(),
    };
    let route_ids = route_pairs
        .iter()
        .map(|pair| pair.route_id.clone())
        .collect::<Vec<_>>();
    let known_route_ids = route_cache
        .ordered_handles()
        .into_iter()
        .map(|route| route.id())
        .collect::<std::collections::HashSet<_>>();
    let mut normal_assignments = 0;
    let mut processed_routes = 0;
    let mut skipped_routes = 0;
    // sorted representative routes are fully processed one at a time
    for pair in &route_pairs {
        // an empty route cache intentionally disables unknown-route filtering
        if !known_route_ids.is_empty() && !known_route_ids.contains(&pair.route_id) {
            skipped_routes += 1;
            continue;
        }
        let requests = sample_dates
            .iter()
            .cloned()
            .map(|date| PoolRequest::Schedule {
                date,
                pair: pair.clone(),
            })
            .collect();
        let success = match run_pool(source, requests).await {
            Ok(success) => success,
            Err(rejection) => {
                return Err(map_pool_rejection(source, fallbacks, rejection));
            }
        };
        fallbacks.extend(success.fallbacks);
        let observations = success
            .values
            .into_iter()
            .flat_map(|value| match value {
                PoolValue::Observations(observations) => observations,
                PoolValue::RoutePair(_) => {
                    unreachable!("schedule collection emits only observation values")
                }
            })
            .collect::<Vec<_>>();
        let assignments = calculate_normal_route_vessel_assignments(
            &pair.route_id,
            &observations,
            &sample_dates,
            calculated_at,
            |left, right| authority.compare_vessel_names(left, right),
        );
        normal_assignments += assignments
            .iter()
            .filter(|assignment| assignment.is_normal)
            .count();
        publish_normal_capacity(route_cache, vessel_cache, &pair.route_id, &assignments);
        // the accepted adapter retains the source's detached first update before awaited save
        if let Err(failure) =
            persist_normal_route_assignments(sql, &pair.route_id, &assignments).await
        {
            return Err(WsfNormalRouteDailyRejection::Terminal {
                error: WsfNormalRouteDailyError {
                    provider_status: source.client.status(),
                    source: WsfNormalRouteDailyFailure::Sql(failure),
                },
                fallbacks,
            });
        }
        processed_routes += 1;
    }
    Ok(WsfNormalRouteDailyActualResult {
        provider_status: source.client.status(),
        fallbacks,
        summary: NormalRouteVesselResult {
            normal_assignments,
            processed_routes,
            route_ids,
            routes_discovered: route_pairs.len(),
            skipped_routes,
        },
    })
}

/// Run one source pool and preserve its retained rejection state.
async fn run_pool<'a, 'owner, T, P>(
    source: &'a WsfNormalRouteDailyProvider<'a, 'owner, T, P>,
    requests: Vec<PoolRequest>,
) -> Result<PoolSuccess<T, P>, PoolRejection<'a, 'owner, T, P>>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    RequestPool::new(source, requests).run().await
}

/// Convert one source pool rejection without discarding admitted workers.
fn map_pool_rejection<'a, 'owner, T, P, E>(
    source: &WsfNormalRouteDailyProvider<'a, 'owner, T, P>,
    mut prior_fallbacks: Vec<WsfNormalRouteDailyFallback<SourceFailure<T, P>>>,
    rejection: PoolRejection<'a, 'owner, T, P>,
) -> WsfNormalRouteDailyRejection<'a, 'owner, T, P, E>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    match rejection {
        PoolRejection::Terminal {
            source: failure,
            fallbacks,
        } => {
            prior_fallbacks.extend(fallbacks);
            terminal_source_rejection(source, failure, prior_fallbacks)
        }
        PoolRejection::Draining {
            source: failure,
            mut pool,
        } => {
            prior_fallbacks.append(&mut pool.fallbacks);
            pool.fallbacks = prior_fallbacks;
            WsfNormalRouteDailyRejection::Draining {
                error: WsfNormalRouteDailyError {
                    provider_status: source.client.status(),
                    source: WsfNormalRouteDailyFailure::Source(failure),
                },
                drain: Box::new(WsfNormalRouteDailyDrain { pool: *pool }),
            }
        }
    }
}

/// Construct one settled source rejection with all prior fallback evidence.
fn terminal_source_rejection<'a, 'owner, T, P, E>(
    source: &WsfNormalRouteDailyProvider<'a, 'owner, T, P>,
    failure: WsfNormalRouteDailySourceFailure,
    fallbacks: Vec<WsfNormalRouteDailyFallback<SourceFailure<T, P>>>,
) -> WsfNormalRouteDailyRejection<'a, 'owner, T, P, E>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    WsfNormalRouteDailyRejection::Terminal {
        error: WsfNormalRouteDailyError {
            provider_status: source.client.status(),
            source: WsfNormalRouteDailyFailure::Source(failure),
        },
        fallbacks,
    }
}

/// Publish inferred fields through the actual retained route model before SQL work.
fn publish_normal_capacity(
    route_cache: &mut WsfRouteModelCache<WsfRouteStaticMetadata>,
    vessel_cache: &WsfVesselModelCache,
    route_id: &str,
    assignments: &[NormalRouteVesselAssignment],
) {
    let capacities = assignments
        .iter()
        .filter(|assignment| assignment.is_normal)
        .filter_map(|assignment| vessel_cache.get(&assignment.vessel_id))
        .map(|vessel| vessel.publication().metadata.vehicle_capacity)
        .filter(|capacity| *capacity != 0.0 && !capacity.is_nan())
        .collect::<Vec<_>>();
    let Some(route) = route_cache.get(route_id) else {
        return;
    };
    let mut static_data = route.publication().projection.static_data;
    // undefined source fields explicitly clear the previous inferred capacity
    match calculate_route_capacity(&capacities) {
        NormalRouteCapacity::Unset => {
            static_data.normal_vehicle_capacity = None;
            static_data.normal_vehicle_max_capacity = None;
        }
        NormalRouteCapacity::Known { average, maximum } => {
            static_data.normal_vehicle_capacity = Some(average);
            static_data.normal_vehicle_max_capacity = Some(maximum);
        }
    }
    route_cache.update_static_data(&route, static_data);
    route_cache.save(&route);
}

/// Build the exact common-provider endpoint for one queued source item.
fn common_endpoint(request: &PoolRequest) -> WsfJobJsonEndpoint {
    match request {
        PoolRequest::RouteDetails { date, mate } => WsfJobJsonEndpoint::NormalRouteId {
            date: date.clone(),
            departing_terminal_id: mate.departing_terminal_id.clone(),
            arriving_terminal_id: mate.arriving_terminal_id.clone(),
        },
        PoolRequest::Schedule { date, pair } => WsfJobJsonEndpoint::NormalRouteSchedule {
            date: date.clone(),
            departing_terminal_id: pair.departing_id.clone(),
            arriving_terminal_id: pair.arriving_id.clone(),
            route_id: pair
                .route_id
                .parse()
                .expect("projected normal-route IDs retain finite number text"),
        },
    }
}

/// Preserve a sanitized public endpoint beside each source outcome.
fn public_endpoint(request: &PoolRequest) -> WsfNormalRouteDailyEndpoint {
    match request {
        PoolRequest::RouteDetails { date, mate } => WsfNormalRouteDailyEndpoint::RouteDetails {
            date: date.clone(),
            departing_terminal_id: mate.departing_terminal_id.clone(),
            arriving_terminal_id: mate.arriving_terminal_id.clone(),
        },
        PoolRequest::Schedule { date, pair } => WsfNormalRouteDailyEndpoint::Schedule {
            date: date.clone(),
            departing_terminal_id: pair.departing_id.clone(),
            arriving_terminal_id: pair.arriving_id.clone(),
        },
    }
}

enum SourceValue<T, F> {
    Value(T),
    Unavailable { fallback: T, failure: F },
}

enum NarrowError {
    InvalidShape(WsfJsonShapeError),
    Unexpected,
}

/// Narrow the mates response without hiding its unavailable fallback.
fn narrow_mates<F>(
    completion: WsfJobJsonCompletion<F>,
) -> Result<SourceValue<Option<Vec<WsfRouteMate>>, F>, NarrowError> {
    let (endpoint, outcome) = completion.into_parts();
    // endpoint identity remains coupled to the projected value
    if !matches!(endpoint, WsfJobJsonEndpoint::TerminalsAndMates { .. }) {
        return Err(NarrowError::Unexpected);
    }
    match outcome {
        WsfJobJsonOutcome::Value(WsfJobJsonValue::TerminalsAndMates(value)) => {
            Ok(SourceValue::Value(value))
        }
        WsfJobJsonOutcome::Unavailable {
            fallback: WsfJobJsonValue::TerminalsAndMates(None),
            failure,
        } => Ok(SourceValue::Unavailable {
            fallback: None,
            failure,
        }),
        WsfJobJsonOutcome::InvalidShape(source) => Err(NarrowError::InvalidShape(source)),
        _ => Err(NarrowError::Unexpected),
    }
}

/// Narrow a normal-route ID response without accepting the full route projection.
fn narrow_normal_route_id<F>(
    completion: WsfJobJsonCompletion<F>,
) -> Result<SourceValue<Option<String>, F>, NarrowError> {
    let (endpoint, outcome) = completion.into_parts();
    // endpoint identity remains coupled to the projected value
    if !matches!(endpoint, WsfJobJsonEndpoint::NormalRouteId { .. }) {
        return Err(NarrowError::Unexpected);
    }
    match outcome {
        WsfJobJsonOutcome::Value(WsfJobJsonValue::NormalRouteId(value)) => {
            Ok(SourceValue::Value(value))
        }
        WsfJobJsonOutcome::Unavailable {
            fallback: WsfJobJsonValue::NormalRouteId(None),
            failure,
        } => Ok(SourceValue::Unavailable {
            fallback: None,
            failure,
        }),
        WsfJobJsonOutcome::InvalidShape(source) => Err(NarrowError::InvalidShape(source)),
        _ => Err(NarrowError::Unexpected),
    }
}

/// Narrow only the distinct normal-route schedule response.
fn narrow_normal_schedule<F>(
    completion: WsfJobJsonCompletion<F>,
) -> Result<SourceValue<Option<WsfNormalRouteSchedule>, F>, NarrowError> {
    let (endpoint, outcome) = completion.into_parts();
    // a regular schedule-pair response lacks route membership and is never interchangeable
    if !matches!(endpoint, WsfJobJsonEndpoint::NormalRouteSchedule { .. }) {
        return Err(NarrowError::Unexpected);
    }
    match outcome {
        WsfJobJsonOutcome::Value(WsfJobJsonValue::NormalRouteSchedule(value)) => {
            Ok(SourceValue::Value(value))
        }
        WsfJobJsonOutcome::Unavailable {
            fallback: WsfJobJsonValue::NormalRouteSchedule(None),
            failure,
        } => Ok(SourceValue::Unavailable {
            fallback: None,
            failure,
        }),
        WsfJobJsonOutcome::InvalidShape(source) => Err(NarrowError::InvalidShape(source)),
        _ => Err(NarrowError::Unexpected),
    }
}

#[cfg(test)]
#[path = "wsf_normal_route_daily_actual_tests.rs"]
mod tests;
