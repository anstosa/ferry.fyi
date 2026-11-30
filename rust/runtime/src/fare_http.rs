//! Supervise physical fare queries, cache warming, and official WSF data reads.

use super::{fare_sql, postgres::ReadinessDatabase, wsf_https, wsf_json};
use ferry_application::{
    api::{
        fares::{
            FareCatalogProviderOutcome, FareProviderUnavailableReason, FareQuoteCandidate,
            FareQuoteProviderOutcome, PublicFareCatalogOutcome,
        },
        public_fare_catalog_service::{
            EnrichedPublicFareCatalog, PublicFareDefaultRateTasks, PublicFareDiagnostic,
            PublicFareQueryEffects, StartedPublicFareRead, get_enriched_public_fare_catalog,
        },
        public_fare_route::PublicFareRoute,
        public_fare_task_owner::PublicFareTaskSpawner,
    },
    contract::{FareCatalogResult, FareQuote, FareQuoteRequest, FareTripRequest},
    jobs::{
        fare_catalog_refresh::{
            FARE_CATALOG_DUE_AGE_SECONDS, FARE_CATALOG_DUE_LIMIT, FARE_CATALOG_TODAY_CONCURRENCY,
        },
        forecast_public_named_zone::{PublicForecastNamedZones, ReviewedPublicForecastNamedZones},
        wsf_fare_adapter::{
            WsfFareAdapterCatalogResult, WsfFareAdapterEffects, WsfFareAdapterQuoteResult,
            WsfFareUnavailableReason, get_default_wsf_fare_catalog, get_default_wsf_fare_quote,
        },
        wsf_fare_endpoint::{WsfFareEndpoint, WsfFareEndpointCompletion},
        wsf_fare_policy::{
            DEFAULT_WSF_FARE_COLLECTION_POLICY, default_wsf_fare_policy_reviewed_at_millis,
        },
        wsf_job_json_async_provider::{WsfJobJsonAsyncClient, WsfJobJsonAsyncSourceFailure},
        wsf_job_json_provider::{WsfJobJsonEndpoint, WsfJobJsonProvider},
        wsf_json_provider::WsfJsonTimeout,
    },
    js_json_text::{Json, Kind},
    persistence::public_fare_sql::{
        find_public_fare_catalog, find_public_fare_quote_candidates,
        find_public_fare_refresh_candidates, save_public_fare_catalog, save_public_fare_quote,
    },
    ssr::snapshot_scalars::ecmascript_iso,
};
use futures_util::{
    StreamExt,
    future::{Either, select},
    stream,
};
use serde_json::Value;
use std::{
    collections::HashSet,
    ffi::OsStr,
    future::Future,
    io,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinSet,
    time::timeout,
};

const PROVIDER_PARALLELISM: usize = 8;
const PROVIDER_QUEUE: usize = 32;
const WARM_LIMIT: usize = 64;

pub(super) const DEVELOPMENT_ENABLE: &str = "FERRY_LOCAL_ENABLE_FARES";
pub(super) const FIXTURE_ENABLE: &str = "FERRY_LOCAL_ENABLE_FARES_FIXTURE";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Configuration {
    Disabled,
    Deployed,
    Development,
    Fixture,
}

impl Configuration {
    /// Admit live fare reads on the opted-in dev host without turning fixtures into live clients.
    pub(super) fn select(
        deployed: bool,
        development_host: bool,
        development_flag: Option<&OsStr>,
        fixture_flag: Option<&OsStr>,
    ) -> io::Result<Self> {
        // reject invalid, non-dev, or simultaneous live and fixture opt-ins
        if let Some(flag) = development_flag {
            return if flag == "1" && !deployed && development_host && fixture_flag.is_none() {
                Ok(Self::Development)
            } else {
                Err(io::Error::other(
                    "live local fares require the development HTTPS origin without a fare fixture",
                ))
            };
        }
        // preserve the deployed fare owner and its existing fixture isolation
        if deployed {
            return Ok(Self::Deployed);
        }
        match fixture_flag {
            None => Ok(Self::Disabled),
            Some(flag) if flag == "1" => Ok(Self::Fixture),
            _ => Err(io::Error::other(
                "FERRY_LOCAL_ENABLE_FARES_FIXTURE must be 1 or unset",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keep live fares off ordinary local launches and incompatible with fixtures.
    #[test]
    fn dev_fares_require_exact_https_opt_in_without_a_fixture() {
        let on = Some(OsStr::new("1"));
        assert_eq!(
            Configuration::select(false, true, None, None).unwrap(),
            Configuration::Disabled
        );
        assert_eq!(
            Configuration::select(false, true, on, None).unwrap(),
            Configuration::Development
        );
        assert_eq!(
            Configuration::select(false, true, None, on).unwrap(),
            Configuration::Fixture
        );
        assert_eq!(
            Configuration::select(true, false, None, None).unwrap(),
            Configuration::Deployed
        );
        assert!(Configuration::select(false, false, on, None).is_err());
        assert!(Configuration::select(false, true, on, on).is_err());
        assert!(Configuration::select(false, true, Some(OsStr::new("0")), None).is_err());
        assert!(Configuration::select(true, true, on, None).is_err());
    }
}

#[derive(Clone, Copy)]
pub(super) enum Clock {
    System,
    Fixture(i64),
}

impl Clock {
    /// Keep isolated tests inside the current audit window without using wall time.
    pub(super) fn fixture() -> io::Result<Self> {
        default_wsf_fare_policy_reviewed_at_millis()
            .map(Self::Fixture)
            .ok_or_else(|| io::Error::other("invalid compiled fare policy audit time"))
    }

    /// use real wall time for production and hold an audited instant only in fixtures
    fn now_millis(self) -> i64 {
        match self {
            Self::System => fare_sql::unix_micros() / 1000,
            Self::Fixture(audit_millis) => audit_millis,
        }
    }
}

pub(super) struct Fares {
    pub(super) owner: PublicFareRoute,
    pub(super) effects: Arc<Effects>,
    snapshot: Snapshot,
    rotation: Mutex<u64>,
}

impl Fares {
    /// join one physical cache owner to the existing process-wide fare limiter
    pub(super) fn new(
        database: &ReadinessDatabase,
        provider: Option<(wsf_https::Transport, String, WsfJsonTimeout)>,
        clock: Clock,
    ) -> io::Result<Self> {
        let provider = provider
            .map(|(transport, key, timeout)| Provider::start(transport, key, timeout, clock))
            .transpose()?;
        let effects = Arc::new(Effects {
            database: fare_sql::Database::new(database),
            clock,
            provider,
            tasks: Arc::new(Mutex::new(Some(JoinSet::new()))),
            warm: Arc::new(Mutex::new(HashSet::new())),
        });
        let default_rate_tasks = Arc::new(PublicFareDefaultRateTasks::default());
        Ok(Self {
            owner: PublicFareRoute::new(Arc::clone(&default_rate_tasks)),
            rotation: Mutex::new(0),
            effects: Arc::clone(&effects),
            snapshot: Snapshot {
                default_rate_tasks,
                effects,
            },
        })
    }

    /// close background admission and release connections only after tasks settle
    pub(super) async fn close(&self) {
        let tasks = self.effects.tasks.lock().expect("fare tasks").take();
        // canceled upstream reads have no side effects and must not block shutdown
        if let Some(provider) = &self.effects.provider {
            provider.close().await;
        }
        // drain admitted SQL after all provider observers have been released
        if let Some(mut tasks) = tasks {
            let settled = timeout(Duration::from_secs(5), async {
                while tasks.join_next().await.is_some() {}
            })
            .await;
            // retired query sessions cannot return to the pool on forced drain
            if settled.is_err() {
                tasks.shutdown().await;
            }
        }
        self.effects.database.close().await;
    }

    /// retire idle limiter generation keys without adding a scheduler effect
    pub(super) fn rotate(&self, now_ms: u64) {
        let Ok(mut prior) = self.rotation.lock() else {
            return;
        };
        let current = now_ms / 60_000;
        // only the current and immediately previous periods can still hold active budgets
        for _ in 0..current.saturating_sub(*prior).min(2) {
            let _ = self.owner.rotate_limiter();
        }
        *prior = (*prior).max(current);
    }

    /// lend one cloneable fare owner to retained browser snapshot work
    pub(super) fn snapshot(&self) -> Snapshot {
        self.snapshot.clone()
    }
}

/// retain the process-wide fare task registry and physical effects for browser reads
#[derive(Clone)]
pub(super) struct Snapshot {
    default_rate_tasks: Arc<PublicFareDefaultRateTasks>,
    effects: Arc<Effects>,
}

impl Snapshot {
    /// execute the same enriched fare service used by the ordinary API owner
    pub(super) async fn read_enriched_catalog(
        &self,
        request: Arc<FareTripRequest>,
    ) -> Result<EnrichedPublicFareCatalog, ()> {
        get_enriched_public_fare_catalog(
            Arc::clone(&self.default_rate_tasks),
            Arc::clone(&self.effects),
            request,
        )
        .await
        .map_err(|_| ())
    }
}

type Registry = Arc<Mutex<Option<JoinSet<()>>>>;

pub(super) struct Effects {
    clock: Clock,
    database: fare_sql::Database,
    provider: Option<Provider>,
    tasks: Registry,
    warm: Arc<Mutex<HashSet<String>>>,
}

#[derive(Debug)]
pub(super) enum EffectError {
    Storage,
    Closed,
}

pub(super) struct Started<T>(oneshot::Receiver<Result<T, EffectError>>);

impl<T: Send> StartedPublicFareRead for Started<T> {
    type Output = T;
    type Error = EffectError;

    /// observe the result without transferring execution into the requester
    async fn settle(self) -> Result<T, EffectError> {
        self.0.await.unwrap_or(Err(EffectError::Closed))
    }
}

/// start one operation before returning its independent observer
fn start<T: Send + 'static>(
    tasks: &Registry,
    work: impl Future<Output = Result<T, EffectError>> + Send + 'static,
) -> Started<T> {
    let (output, receiver) = oneshot::channel();
    spawn(tasks, async move {
        let _ = output.send(work.await);
    });
    Started(receiver)
}

/// retain tasks under one application lifetime and reap task records opportunistically
fn spawn(tasks: &Registry, work: impl Future<Output = ()> + Send + 'static) {
    let mut registry = tasks.lock().expect("fare tasks");
    // reject admission after the HTTP drain has closed this application owner
    if let Some(tasks) = registry.as_mut() {
        while tasks.try_join_next().is_some() {}
        tasks.spawn(work);
    }
}

impl PublicFareTaskSpawner for Effects {
    /// retain the existing enrichment owner's task through its shared settlement
    fn spawn_public_fare_task(&self, task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        spawn(&self.tasks, task);
    }
}

impl PublicFareQueryEffects for Effects {
    type Error = EffectError;
    type CatalogRead = Started<Option<FareCatalogResult>>;
    type CatalogProviderRead = Started<FareCatalogProviderOutcome>;
    type QuoteRead = Started<Vec<FareQuoteCandidate>>;
    type QuoteProviderRead = Started<FareQuoteProviderOutcome>;
    type SaveRead = Started<()>;

    /// capture the installed wall-clock age policy in milliseconds
    fn now_millis(&self) -> u64 {
        self.clock.now_millis() as u64
    }

    /// fetch one exact catalog and reject mixed-generation request echoes
    fn find_catalog(&self, request: &FareTripRequest) -> Self::CatalogRead {
        let mut database = self.database.clone();
        let request = request.clone();
        start(&self.tasks, async move {
            find_public_fare_catalog(&mut database, &request)
                .await
                .map_err(|_| EffectError::Storage)
        })
    }

    /// refresh an aged catalog without blocking a usable cached response
    fn warm_catalog_in_background(&self, request: FareTripRequest) {
        let Some(guard) = self.admit_warm(format!(
            "catalog:{}:{}:{}",
            request.departing_terminal_id, request.arriving_terminal_id, request.trip_date
        )) else {
            return;
        };
        let ticket = self.fetch_catalog(&request);
        let mut database = self.database.clone();
        spawn(&self.tasks, async move {
            let _guard = guard;
            let result = match ticket.settle().await {
                Ok(FareCatalogProviderOutcome::Catalog(result)) => {
                    FareCatalogResult::Catalog(result)
                }
                Ok(FareCatalogProviderOutcome::NoFare(result)) => FareCatalogResult::NoFare(result),
                _ => return,
            };
            let _ = save_public_fare_catalog(&mut database, &result).await;
        });
    }

    /// start one official catalog sequence in its held provider lane
    fn fetch_catalog(&self, request: &FareTripRequest) -> Self::CatalogProviderRead {
        let (reply, receiver) = oneshot::channel();
        let job = ProviderJob::Catalog(request.clone(), None, reply);
        self.send(job);
        Started(receiver)
    }

    /// persist only a confirmed typed catalog or no-fare result
    fn save_catalog(&self, outcome: &PublicFareCatalogOutcome) -> Self::SaveRead {
        let mut database = self.database.clone();
        let value = match outcome {
            PublicFareCatalogOutcome::Catalog(value) => {
                Some(FareCatalogResult::Catalog(value.clone()))
            }
            PublicFareCatalogOutcome::NoFare(value) => {
                Some(FareCatalogResult::NoFare(value.clone()))
            }
            PublicFareCatalogOutcome::Unavailable(_) => None,
        };
        start(&self.tasks, async move {
            // an unavailable provider result cannot overwrite cached public data
            if let Some(value) = value {
                save_public_fare_catalog(&mut database, &value)
                    .await
                    .map_err(|_| EffectError::Storage)?;
            }
            Ok(())
        })
    }

    /// retain the indexed quote order and attach current policy evidence per row
    fn find_quote_candidates(&self, request: &FareQuoteRequest) -> Self::QuoteRead {
        let mut database = self.database.clone();
        let request = request.clone();
        let clock = self.clock;
        start(&self.tasks, async move {
            let mut policy = fare_sql::PolicyProjector(clock.now_millis());
            find_public_fare_quote_candidates(&mut database, &mut policy, &request)
                .await
                .map_err(|_| EffectError::Storage)
        })
    }

    /// coalesce exact raw selections before warming an aged historical quote
    fn warm_quote_in_background(&self, request: FareQuoteRequest) {
        let mut selections: Vec<_> = request
            .line_items
            .iter()
            .map(|item| format!("{}x{}", item.fare_line_item_id, item.quantity))
            .collect();
        selections.sort();
        let key = format!(
            "quote:{}:{}:{}:{}",
            request.departing_terminal_id,
            request.arriving_terminal_id,
            request.trip_date,
            selections.join(",")
        );
        let Some(guard) = self.admit_warm(key) else {
            return;
        };
        let ticket = self.fetch_quote(&request);
        let mut database = self.database.clone();
        spawn(&self.tasks, async move {
            let _guard = guard;
            // no-fare and unavailable values cannot populate an exact quote row
            if let Ok(FareQuoteProviderOutcome::Quote(value)) = ticket.settle().await {
                let _ = save_public_fare_quote(&mut database, &value).await;
            }
        });
    }

    /// start one official quote sequence with the validated request
    fn fetch_quote(&self, request: &FareQuoteRequest) -> Self::QuoteProviderRead {
        let (reply, receiver) = oneshot::channel();
        self.send(ProviderJob::Quote(request.clone(), reply));
        Started(receiver)
    }

    /// save a validated quote with the installed exact-generation SQL key
    fn save_quote(&self, quote: &FareQuote) -> Self::SaveRead {
        let mut database = self.database.clone();
        let quote = quote.clone();
        start(&self.tasks, async move {
            save_public_fare_quote(&mut database, &quote)
                .await
                .map_err(|_| EffectError::Storage)?;
            Ok(())
        })
    }

    /// log only a fixed failure category without arbitrary public query values
    fn warn_default_rate_failure(&self, _diagnostic: PublicFareDiagnostic) {
        eprintln!("public fare default rate unavailable");
    }
}

impl Effects {
    /// warm today's audited directions, then the source-ordered due batch under leased custody
    pub(super) async fn refresh_catalogs(
        &self,
        fence: Arc<AtomicBool>,
    ) -> Result<usize, EffectError> {
        // a scheduler without a provider cannot acknowledge an executed refresh
        if self.provider.is_none() || !fence.load(Ordering::Acquire) {
            return Err(EffectError::Closed);
        }
        let started_at = self.clock.now_millis();
        let offset = ReviewedPublicForecastNamedZones
            .offset_seconds("America/Los_Angeles", started_at)
            .ok()
            .flatten()
            .ok_or(EffectError::Storage)?;
        let local_date = ecmascript_iso(started_at + i64::from(offset) * 1000)
            .and_then(|value| value.get(..10).map(str::to_owned))
            .ok_or(EffectError::Storage)?;
        let today = DEFAULT_WSF_FARE_COLLECTION_POLICY
            .iter()
            .filter(|policy| policy.fare_collected)
            .map(|policy| FareTripRequest {
                departing_terminal_id: policy.departing_terminal_id.to_owned(),
                arriving_terminal_id: policy.arriving_terminal_id.to_owned(),
                round_trip: policy.round_trip,
                trip_date: local_date.clone(),
            });
        let mut changed = 0;
        // preserve the source's group-of-three admission for today's directions
        let requests: Vec<_> = today.collect();
        for group in requests.chunks(FARE_CATALOG_TODAY_CONCURRENCY) {
            let operations = group
                .iter()
                .map(|item| self.warm_scheduled(item.clone(), &fence));
            for value in futures_util::future::join_all(operations).await {
                changed += value?;
            }
        }
        // choose due rows using the database query's UTC date and source age
        if !fence.load(Ordering::Acquire) {
            return Err(EffectError::Closed);
        }
        let at = self.clock.now_millis();
        let mut database = self.database.clone();
        let due = find_public_fare_refresh_candidates(
            &mut database,
            (at.div_euclid(1000) - FARE_CATALOG_DUE_AGE_SECONDS) as f64,
            FARE_CATALOG_DUE_LIMIT as f64,
            at,
        )
        .await
        .map_err(|_| EffectError::Storage)?;
        // keep due work supervised until its last provider and store outcome is known
        for value in futures_util::future::join_all(
            due.into_iter()
                .map(|item| self.warm_scheduled(item, &fence)),
        )
        .await
        {
            changed += value?;
        }
        Ok(changed)
    }

    /// run one coalesced background warm without writing after owner loss
    async fn warm_scheduled(
        &self,
        request: FareTripRequest,
        fence: &Arc<AtomicBool>,
    ) -> Result<usize, EffectError> {
        // reject revoked work before acquiring a process-local warming key
        if !fence.load(Ordering::Acquire) {
            return Err(EffectError::Closed);
        }
        let key = format!(
            "catalog:{}:{}:{}",
            request.departing_terminal_id, request.arriving_terminal_id, request.trip_date
        );
        let Some(_guard) = self.admit_warm(key) else {
            return Ok(0);
        };
        let (reply, receiver) = oneshot::channel();
        self.send(ProviderJob::Catalog(
            request,
            Some(Arc::clone(fence)),
            reply,
        ));
        let result = match Started(receiver).settle().await {
            Ok(FareCatalogProviderOutcome::Catalog(value)) => FareCatalogResult::Catalog(value),
            Ok(FareCatalogProviderOutcome::NoFare(value)) => FareCatalogResult::NoFare(value),
            _ => return Ok(0),
        };
        // do not start storage after a lost operation epoch
        if !fence.load(Ordering::Acquire) {
            return Err(EffectError::Closed);
        }
        let mut database = self.database.clone();
        let result = save_public_fare_catalog(&mut database, &result).await;
        // never report a stale success after a handed-off write completes
        if !fence.load(Ordering::Acquire) {
            return Err(EffectError::Closed);
        }
        Ok(usize::from(result.is_ok()))
    }

    /// return a typed unavailable response if provider work is disabled or saturated
    fn send(&self, job: ProviderJob) {
        match &self.provider {
            Some(provider) => {
                // never queue unbounded request-driven work against the provider
                if let Err(error) = provider.sender.try_send(job) {
                    error.into_inner().unavailable();
                }
            }
            None => job.unavailable(),
        }
    }

    /// retain an exact in-flight warming key until its provider and SQL work settle
    fn admit_warm(&self, key: String) -> Option<WarmGuard> {
        let mut keys = self.warm.lock().expect("fare warm keys");
        // bound best-effort warming without blocking a usable stored response
        if keys.len() >= WARM_LIMIT || !keys.insert(key.clone()) {
            return None;
        }
        Some(WarmGuard {
            key,
            keys: Arc::clone(&self.warm),
        })
    }
}

struct WarmGuard {
    key: String,
    keys: Arc<Mutex<HashSet<String>>>,
}

impl Drop for WarmGuard {
    /// release only the generation owned by this detached task
    fn drop(&mut self) {
        self.keys.lock().expect("fare warm keys").remove(&self.key);
    }
}

enum ProviderJob {
    Catalog(
        FareTripRequest,
        Option<Arc<AtomicBool>>,
        oneshot::Sender<Result<FareCatalogProviderOutcome, EffectError>>,
    ),
    Quote(
        FareQuoteRequest,
        oneshot::Sender<Result<FareQuoteProviderOutcome, EffectError>>,
    ),
}

impl ProviderJob {
    /// reduce refusal to the same supported upstream unavailable outcome
    fn unavailable(self) {
        let reason = FareProviderUnavailableReason::UpstreamUnavailable;
        match self {
            Self::Catalog(_, _, reply) => {
                let _ = reply.send(Ok(FareCatalogProviderOutcome::Unavailable(reason)));
            }
            Self::Quote(_, reply) => {
                let _ = reply.send(Ok(FareQuoteProviderOutcome::Unavailable(reason)));
            }
        }
    }

    /// run the installed endpoint sequence using scoped JSON receipts
    async fn run(
        self,
        transport: &wsf_https::Transport,
        key: &str,
        timeout: WsfJsonTimeout,
        clock: Clock,
    ) {
        let fence = match &self {
            Self::Catalog(_, fence, _) => fence.clone(),
            Self::Quote(_, _) => None,
        };
        let mut provider = WsfJobJsonProvider::new();
        let mut parser = wsf_json::Parser;
        let mut transport = transport.clone();
        let mut effects = Source {
            client: WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser),
            key,
            timeout,
            clock,
            fence,
        };
        match self {
            Self::Catalog(request, _, reply) => {
                let value = match get_default_wsf_fare_catalog(&mut effects, request).await {
                    Ok(WsfFareAdapterCatalogResult::Catalog(value)) => {
                        FareCatalogProviderOutcome::Catalog(Box::new(value))
                    }
                    Ok(WsfFareAdapterCatalogResult::NoFare(value)) => {
                        FareCatalogProviderOutcome::NoFare(Box::new(value.no_fare))
                    }
                    Ok(WsfFareAdapterCatalogResult::Unavailable(value)) => {
                        FareCatalogProviderOutcome::Unavailable(unavailable(value.reason))
                    }
                    Err(_) => FareCatalogProviderOutcome::Failed,
                };
                let _ = reply.send(Ok(value));
            }
            Self::Quote(request, reply) => {
                let value = match get_default_wsf_fare_quote(&mut effects, request).await {
                    Ok(WsfFareAdapterQuoteResult::Quote(value)) => {
                        FareQuoteProviderOutcome::Quote(Box::new(value))
                    }
                    Ok(WsfFareAdapterQuoteResult::NoFare(value)) => {
                        FareQuoteProviderOutcome::NoFare(Box::new(value.no_fare))
                    }
                    Ok(WsfFareAdapterQuoteResult::Unavailable(value)) => {
                        FareQuoteProviderOutcome::Unavailable(unavailable(value.reason))
                    }
                    Err(_) => FareQuoteProviderOutcome::Failed,
                };
                let _ = reply.send(Ok(value));
            }
        }
    }
}

/// retain all public unavailable categories without provider diagnostic details
fn unavailable(reason: WsfFareUnavailableReason) -> FareProviderUnavailableReason {
    match reason {
        WsfFareUnavailableReason::GenerationRace => FareProviderUnavailableReason::GenerationRace,
        WsfFareUnavailableReason::InvalidRequest => FareProviderUnavailableReason::InvalidRequest,
        WsfFareUnavailableReason::InvalidSource => FareProviderUnavailableReason::InvalidSource,
        WsfFareUnavailableReason::Policy => FareProviderUnavailableReason::Policy,
        WsfFareUnavailableReason::UpstreamUnavailable => {
            FareProviderUnavailableReason::UpstreamUnavailable
        }
    }
}

struct Provider {
    sender: mpsc::Sender<ProviderJob>,
    stop: Mutex<Option<oneshot::Sender<()>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Provider {
    /// run non-send provider receipt owners on a single bounded local async lane
    fn start(
        transport: wsf_https::Transport,
        key: String,
        timeout: WsfJsonTimeout,
        clock: Clock,
    ) -> io::Result<Self> {
        let (sender, requests) = mpsc::channel::<ProviderJob>(PROVIDER_QUEUE);
        let (stop, stopped) = oneshot::channel();
        let executor = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let thread = thread::Builder::new()
            .name("ferry-fare-provider".to_owned())
            .spawn(move || {
                executor.block_on(async move {
                    let requests = stream::unfold(requests, |mut owner| async move {
                        owner.recv().await.map(|job| (job, owner))
                    });
                    let work = requests.for_each_concurrent(PROVIDER_PARALLELISM, |job| {
                        job.run(&transport, &key, timeout, clock)
                    });
                    // network work is read-only and abandoning its owner drops its held receipts
                    match select(std::pin::pin!(stopped), std::pin::pin!(work)).await {
                        Either::Left(_) | Either::Right(_) => {}
                    }
                });
            })?;
        Ok(Self {
            sender,
            stop: Mutex::new(Some(stop)),
            thread: Mutex::new(Some(thread)),
        })
    }

    /// retire the provider transport before the runtime closes the physical cache
    async fn close(&self) {
        if let Some(stop) = self.stop.lock().expect("fare stop").take() {
            let _ = stop.send(());
        }
        let thread = self.thread.lock().expect("fare thread").take();
        // never block an async worker while joining the owning provider thread
        if let Some(thread) = thread {
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
    }
}

struct Source<'a> {
    client: WsfJobJsonAsyncClient<'a, wsf_https::Transport, wsf_json::Parser>,
    key: &'a str,
    timeout: WsfJsonTimeout,
    clock: Clock,
    fence: Option<Arc<AtomicBool>>,
}

impl WsfFareAdapterEffects for Source<'_> {
    type LocalFailure = ();
    type SourceFailure = WsfJobJsonAsyncSourceFailure<wsf_https::WsfHttpError, ()>;
    type Request<'a>
        = Pin<
        Box<dyn Future<Output = Result<WsfFareEndpointCompletion<Self::SourceFailure>, ()>> + 'a>,
    >
    where
        Self: 'a;

    /// fetch one sealed fare endpoint and retain its exact discriminated response
    fn request(&mut self, endpoint: WsfFareEndpoint) -> Self::Request<'_> {
        Box::pin(async move {
            // recheck scheduled operation custody before every physical endpoint start
            if self
                .fence
                .as_ref()
                .is_some_and(|fence| !fence.load(Ordering::Acquire))
            {
                return Err(());
            }
            self.client
                .fetch(WsfJobJsonEndpoint::fare(endpoint), self.key, self.timeout)
                .await
                .map_err(|_| ())?
                .into_fare()
                .map_err(|_| ())
        })
    }

    /// preserve the source adapter's clock sampling order
    fn now_epoch_millis(&mut self) -> i64 {
        self.clock.now_millis()
    }
}

/// lend the admitted request body to the application JSON projection
pub(super) struct QuoteJson<'a>(pub(super) Option<&'a Value>);

impl<'a> Json for QuoteJson<'a> {
    type Node = &'a Value;

    /// project JSON scalars without parsing or coercing them again
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match node {
            Value::Null => Kind::Null,
            Value::Bool(value) => Kind::Bool(*value),
            Value::Number(value) => Kind::Number(value.as_f64().unwrap_or(f64::NAN)),
            Value::String(value) => Kind::String(value),
            Value::Array(_) => Kind::Array,
            Value::Object(_) => Kind::Object,
        }
    }

    /// resolve object fields only within the admitted representation
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        self.0?;
        node.get(name)
    }

    /// expose the exact array size
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        node.as_array().map(Vec::len)
    }

    /// select a live member of the original array
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        node.get(index)
    }
}
