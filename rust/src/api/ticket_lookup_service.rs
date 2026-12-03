//! Actual layered ticket lookup with retained account SQL and serialized provider work.

use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::{
    ticket_lookup_ids::{TicketLookupUrlParser, get_ticket_lookup_id},
    tickets::{PublicTicketLookupRequest, Ticket, TicketLookupOutcome},
};
use crate::persistence::{
    admin_ticket_settings_sql::{
        AdminTicketSettingsSqlTransport, TICKET_LOOKUP_CACHE_TTL_SECONDS, read_ticket_user_agent,
    },
    user_ticket_cache_sql::{
        PersistedUserTicket, UserTicketCacheSqlError, UserTicketCacheSqlTransport,
        delete_user_ticket, read_user_ticket, write_user_ticket,
    },
};

const MAX_CACHED_TICKETS: usize = 250;
type Task = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// Only the source-classified upstream unavailability permits stale account recovery.
pub enum TicketProviderFailure {
    Unavailable {
        message: String,
        status: Option<f64>,
    },
    Other,
}

/// Safe diagnostic categories omit sensitive ticket identifiers and account data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TicketCacheDiagnostic {
    Read,
    Write,
}

/// Actual source boundaries not yet selected by the held physical runtime.
pub trait TicketLookupEffects: TicketLookupUrlParser + Send + Sync + 'static {
    type CacheTransport: UserTicketCacheSqlTransport;
    type SettingsTransport: AdminTicketSettingsSqlTransport;

    /// Sample the source process clock.
    fn now_millis(&self) -> i64;

    /// Create the account-scoped prepared persistence transport.
    fn cache_transport(&self) -> Self::CacheTransport;

    /// Create the prepared singleton settings transport.
    fn settings_transport(&self) -> Self::SettingsTransport;

    /// Fetch at most one ticket through the existing authorized provider boundary.
    fn fetch_ticket(
        &self,
        lookup_id: &str,
        user_agent: &str,
    ) -> impl Future<Output = Result<Option<Ticket>, TicketProviderFailure>> + Send;

    /// Record only the source failure category, without private account fields.
    fn cache_diagnostic(&self, diagnostic: TicketCacheDiagnostic);
}

/// Runtime custody independent of any HTTP response observer.
pub trait TicketTaskSpawner: Send + Sync + 'static {
    /// Admit owned work and retain custody until its terminal result.
    fn spawn_ticket_task(&self, task: Task);
}

#[derive(Default)]
struct Completion {
    outcome: Option<TicketLookupOutcome>,
    waker: Option<Waker>,
}

/// One noncanceling observer of a retained lookup.
pub struct TicketLookupReceipt {
    completion: Arc<Mutex<Completion>>,
}

impl Future for TicketLookupReceipt {
    type Output = TicketLookupOutcome;

    /// Observe the actual owned result without controlling task lifetime.
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut completion = self.completion.lock().expect("ticket lookup completion");
        // the observer consumes one settled result
        if let Some(outcome) = completion.outcome.take() {
            return Poll::Ready(outcome);
        }
        completion.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

/// Own an operation until it publishes its one result.
fn owned_operation(
    operation: impl Future<Output = TicketLookupOutcome> + Send + 'static,
) -> (TicketLookupReceipt, Task) {
    let completion = Arc::new(Mutex::new(Completion::default()));
    let observer = TicketLookupReceipt {
        completion: Arc::clone(&completion),
    };
    let task = Box::pin(async move {
        let outcome = operation.await;
        let waker = {
            let mut completion = completion.lock().expect("ticket lookup completion");
            completion.outcome = Some(outcome);
            completion.waker.take()
        };
        // wake outside the publication lock
        if let Some(waker) = waker {
            waker.wake();
        }
    });
    (observer, task)
}

#[derive(Default)]
struct SerialState {
    active: bool,
    queue: VecDeque<Task>,
}

/// One FIFO owner matches the source's process-global Promise tail.
#[derive(Default)]
struct SerialOwner {
    state: Mutex<SerialState>,
}

impl SerialOwner {
    /// Queue a retained operation, starting exactly one worker when idle.
    fn enqueue(
        self: &Arc<Self>,
        spawner: &impl TicketTaskSpawner,
        operation: impl Future<Output = TicketLookupOutcome> + Send + 'static,
    ) -> TicketLookupReceipt {
        let (receipt, task) = owned_operation(operation);
        let should_start = {
            let mut state = self.state.lock().expect("ticket lookup serial queue");
            state.queue.push_back(task);
            let idle = !state.active;
            state.active = true;
            idle
        };
        // no worker launch while the queue mutex is held
        if should_start {
            let owner = Arc::clone(self);
            spawner.spawn_ticket_task(Box::pin(async move { owner.drain().await }));
        }
        receipt
    }

    /// Drain each source task through settlement before advancing its successor.
    async fn drain(&self) {
        loop {
            let next = {
                let mut state = self.state.lock().expect("ticket lookup serial queue");
                let next = state.queue.pop_front();
                // observe idle and release worker ownership in the same lock
                if next.is_none() {
                    state.active = false;
                }
                next
            };
            // the worker never holds the queue lock during provider or persistence work
            let Some(task) = next else { return };
            task.await;
        }
    }
}

#[derive(Clone)]
struct CachedTicket {
    expires_at: i64,
    source_updated_at: f64,
    ticket: Ticket,
}

#[derive(Default)]
struct TicketMemoryCache {
    entries: HashMap<String, CachedTicket>,
    order: VecDeque<String>,
}

impl TicketMemoryCache {
    /// Preserve strict expiry and remove expired entries without reordering hits.
    fn read(&mut self, lookup_id: &str, now: i64) -> Option<CachedTicket> {
        // an expired entry is removed from both indices
        if self.entries.get(lookup_id)?.expires_at <= now {
            self.entries.remove(lookup_id);
            self.order.retain(|key| key != lookup_id);
            return None;
        }
        self.entries.get(lookup_id).cloned()
    }

    /// Retain source FIFO capacity eviction and the queued-start timestamp.
    fn write(&mut self, lookup_id: String, ticket: Ticket, now: i64) -> CachedTicket {
        // the source evicts the oldest key when at capacity even before replacement
        if self.entries.len() >= MAX_CACHED_TICKETS
            && let Some(oldest) = self.order.pop_front()
        {
            self.entries.remove(&oldest);
        }
        let cached = CachedTicket {
            expires_at: now + (TICKET_LOOKUP_CACHE_TTL_SECONDS * 1_000.0) as i64,
            source_updated_at: now as f64 / 1_000.0,
            ticket,
        };
        // Map.set does not reorder an already-present key
        if !self.entries.contains_key(&lookup_id) {
            self.order.push_back(lookup_id.clone());
        }
        self.entries.insert(lookup_id, cached.clone());
        cached
    }
}

impl CachedTicket {
    /// Return exactly the lookup-layer time and ticket to the route.
    fn into_outcome(self) -> TicketLookupOutcome {
        TicketLookupOutcome::Completed {
            source_updated_at: self.source_updated_at,
            ticket: Some(self.ticket),
        }
    }
}

/// Process-local cache, retained queue, and actual SQL source composition.
pub struct TicketLookupService<E, S> {
    effects: E,
    spawner: S,
    memory: Mutex<TicketMemoryCache>,
    serial: Arc<SerialOwner>,
}

impl<E: TicketLookupEffects, S: TicketTaskSpawner> TicketLookupService<E, S> {
    /// Construct one process-wide service owner.
    pub fn new(effects: E, spawner: S) -> Self {
        Self {
            effects,
            spawner,
            memory: Mutex::new(TicketMemoryCache::default()),
            serial: Arc::new(SerialOwner::default()),
        }
    }

    /// Start the actual lookup as retained work before exposing its response receipt.
    pub fn start(self: &Arc<Self>, request: PublicTicketLookupRequest) -> TicketLookupReceipt {
        let lookup_id = get_ticket_lookup_id(&request.ticket_id, &self.effects);
        let owner = Arc::clone(self);
        // anonymous calls reach the memory check and FIFO admission synchronously
        let Some(subject) = request.subject.filter(|value| !value.is_empty()) else {
            if let Some(cached) = self.read_memory(&lookup_id, self.effects.now_millis()) {
                return TicketLookupReceipt {
                    completion: Arc::new(Mutex::new(Completion {
                        outcome: Some(cached.into_outcome()),
                        waker: None,
                    })),
                };
            }
            return self.serial.enqueue(&self.spawner, async move {
                owner.queued_lookup(lookup_id, None).await
            });
        };
        let (receipt, task) =
            owned_operation(async move { owner.lookup(lookup_id, subject).await });
        self.spawner.spawn_ticket_task(task);
        receipt
    }

    /// Account cache precedes shared memory, followed by queued work and typed stale recovery.
    async fn lookup(self: Arc<Self>, lookup_id: String, subject: String) -> TicketLookupOutcome {
        let mut transport = self.effects.cache_transport();
        let stale = match read_user_ticket(
            &mut transport,
            &subject,
            &lookup_id,
            TICKET_LOOKUP_CACHE_TTL_SECONDS,
        )
        .await
        {
            Ok(Some(entry)) => {
                let outcome = TicketLookupOutcome::Completed {
                    source_updated_at: entry.persisted.source_updated_at,
                    ticket: Some(entry.persisted.ticket),
                };
                // fresh persisted tickets bypass shared memory and serialized work
                if entry.fresh {
                    return outcome;
                }
                Some(outcome)
            }
            Ok(None) => None,
            Err(_) => {
                self.effects.cache_diagnostic(TicketCacheDiagnostic::Read);
                None
            }
        };
        drop(transport);
        let now = self.effects.now_millis();
        // shared cache hits outside the provider tail still persist to the selected account
        if let Some(cached) = self.read_memory(&lookup_id, now) {
            return self
                .persist(Some(&subject), &lookup_id, cached.into_outcome())
                .await;
        }
        let owner = Arc::clone(&self);
        let receipt = self.serial.enqueue(&self.spawner, async move {
            owner.queued_lookup(lookup_id, Some(subject)).await
        });
        let outcome = receipt.await;
        // only an actual unavailable upstream may use the previously selected stale row
        match outcome {
            TicketLookupOutcome::Unavailable { .. } => stale.unwrap_or(outcome),
            other => other,
        }
    }

    /// Execute one queued attempt, retaining timestamp and persistence inside the tail.
    async fn queued_lookup(
        &self,
        lookup_id: String,
        subject: Option<String>,
    ) -> TicketLookupOutcome {
        let now = self.effects.now_millis();
        // the queue rechecks shared memory before settings or provider effects
        if let Some(cached) = self.read_memory(&lookup_id, now) {
            return self
                .persist(subject.as_deref(), &lookup_id, cached.into_outcome())
                .await;
        }
        let mut settings = self.effects.settings_transport();
        let Ok(user_agent) = read_ticket_user_agent(&mut settings).await else {
            return TicketLookupOutcome::Failed;
        };
        match self.effects.fetch_ticket(&lookup_id, user_agent).await {
            Ok(Some(ticket)) => {
                let cached = self.memory.lock().expect("ticket memory cache").write(
                    lookup_id.clone(),
                    ticket,
                    now,
                );
                self.persist(subject.as_deref(), &lookup_id, cached.into_outcome())
                    .await
            }
            Ok(None) => TicketLookupOutcome::Completed {
                source_updated_at: now as f64 / 1_000.0,
                ticket: None,
            },
            Err(TicketProviderFailure::Unavailable { message, status }) => {
                TicketLookupOutcome::Unavailable { message, status }
            }
            Err(TicketProviderFailure::Other) => TicketLookupOutcome::Failed,
        }
    }

    /// Take a short cache lock and never retain it across a source effect.
    fn read_memory(&self, lookup_id: &str, now: i64) -> Option<CachedTicket> {
        self.memory
            .lock()
            .expect("ticket memory cache")
            .read(lookup_id, now)
    }

    /// Account persistence failure is nonfatal exactly as in the source owner.
    async fn persist(
        &self,
        subject: Option<&str>,
        lookup_id: &str,
        outcome: TicketLookupOutcome,
    ) -> TicketLookupOutcome {
        // a positive signed-in result alone creates a persistent cache row
        if let (
            Some(subject),
            TicketLookupOutcome::Completed {
                source_updated_at,
                ticket: Some(ticket),
            },
        ) = (subject, &outcome)
        {
            let result = PersistedUserTicket {
                source_updated_at: *source_updated_at,
                ticket: ticket.clone(),
            };
            let mut transport = self.effects.cache_transport();
            // the source logs cache write failure and returns the same result
            if write_user_ticket(&mut transport, subject, lookup_id, &result)
                .await
                .is_err()
            {
                self.effects.cache_diagnostic(TicketCacheDiagnostic::Write);
            }
        }
        outcome
    }

    /// Forget only the selected account's persisted cache entry; memory is unchanged.
    pub async fn forget(
        &self,
        subject: &str,
        raw_id: &str,
    ) -> Result<
        (),
        UserTicketCacheSqlError<<E::CacheTransport as UserTicketCacheSqlTransport>::Error>,
    > {
        let lookup_id = get_ticket_lookup_id(raw_id, &self.effects);
        delete_user_ticket(&mut self.effects.cache_transport(), subject, &lookup_id).await
    }

    /// A successful settings save clears the memory cache without resetting pending work.
    pub fn reset_lookup_runtime(&self) {
        *self.memory.lock().expect("ticket memory cache") = TicketMemoryCache::default();
    }
}

#[cfg(test)]
#[path = "ticket_lookup_service_tests.rs"]
mod tests;
