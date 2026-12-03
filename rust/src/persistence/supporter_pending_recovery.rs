//! Actual bounded supporter work recovery; the physical scheduler and database remain held.

use super::{
    revenuecat_webhook_processor::{
        RevenueCatWebhookProcessorError, RevenueCatWebhookProcessorResult,
        RevenueCatWebhookProcessorStore, process_revenuecat_webhook_event,
    },
    supporter_reconcile_lease::{
        ReconcileLeaseKey, ReconcileRunError, ReconcileRunStore, run_supporter_reconcile,
    },
};
use std::future::Future;

/// Select the source's bounded work batch with both uses of the original clock bound.
pub const DUE_RECONCILE_WORK_SQL: &str = r#"SELECT "attemptCount", "claimedGeneration", "completedAt", "completedGeneration", "customerId", "environment", "errorCode", "leaseExpiresAt", "leaseToken", "nextAttemptAt", "providerProjectKey", "requestedAt", "requestedGeneration", "startedAt", "state", "createdAt", "updatedAt" FROM "SupporterReconcileWorks" AS "SupporterReconcileWork" WHERE ("SupporterReconcileWork"."state" IN ('pending', 'failed') OR ("SupporterReconcileWork"."leaseExpiresAt" <= $1 AND "SupporterReconcileWork"."state" = 'running')) AND "SupporterReconcileWork"."nextAttemptAt" <= $2 ORDER BY "SupporterReconcileWork"."nextAttemptAt" ASC LIMIT 20;"#;
/// Independently select the source's pending and failed webhook events after the work batch.
pub const DUE_WEBHOOK_EVENT_SQL: &str = r#"SELECT "appId", "attemptCount", "bodyHash", "environment", "errorCode", "eventId", "eventTimestamp", "eventType", "nextAttemptAt", "processedAt", "providerProjectKey", "status", "createdAt", "updatedAt" FROM "RevenueCatWebhookEvents" AS "RevenueCatWebhookEvent" WHERE "RevenueCatWebhookEvent"."nextAttemptAt" <= $1 AND "RevenueCatWebhookEvent"."status" IN ('pending', 'failed') ORDER BY "RevenueCatWebhookEvent"."nextAttemptAt" ASC LIMIT 20;"#;

/// Supply only the two bounded queries and the established source operation owners.
pub trait PendingSupporterRecoveryStore: Send {
    type Error: Send;
    type RunStore: ReconcileRunStore<Error = Self::Error>;
    type EventStore: RevenueCatWebhookProcessorStore<Error = Self::Error>;

    /// Sample the single source Date before either selection.
    fn source_now_millis(&mut self) -> i64;
    /// Bind the same source Date twice and preserve database row order.
    fn find_due_work(
        &mut self,
        sql: &'static str,
        date_binds_ms: [i64; 2],
    ) -> impl Future<Output = Result<Vec<ReconcileLeaseKey>, Self::Error>> + Send;
    /// Select events in returned order without adding a project filter.
    fn find_due_events(
        &mut self,
        sql: &'static str,
        date_bind_ms: i64,
    ) -> impl Future<Output = Result<Vec<String>, Self::Error>> + Send;
    /// Supply the actual reconcile store for this key.
    fn run_store(&mut self, key: &ReconcileLeaseKey) -> Self::RunStore;
    /// Supply the actual webhook processing store for this event.
    fn event_store(&mut self, event_id: &str) -> Self::EventStore;
}

/// Keep observed outcomes internally even where the source returns void.
#[derive(Debug, PartialEq)]
pub struct PendingRecoveryProgress<E> {
    pub selected_work: usize,
    pub work_outcomes: Vec<Result<bool, ReconcileRunError<E>>>,
    pub selected_events: usize,
    pub event_outcomes: Vec<RevenueCatWebhookProcessorResult>,
}

impl<E> Default for PendingRecoveryProgress<E> {
    /// Start before either source selection has succeeded.
    fn default() -> Self {
        Self {
            selected_work: 0,
            work_outcomes: Vec::new(),
            selected_events: 0,
            event_outcomes: Vec::new(),
        }
    }
}

/// Preserve the terminal error and all preceding source outcomes without replay.
#[derive(Debug, PartialEq)]
pub enum PendingRecoveryError<E> {
    WorkSelection(E),
    EventSelection {
        error: E,
        progress: Box<PendingRecoveryProgress<E>>,
    },
    Event {
        index: usize,
        error: RevenueCatWebhookProcessorError<E>,
        progress: Box<PendingRecoveryProgress<E>>,
    },
}

/// Preserve one complete recovery terminal across the task owner and its receipt.
pub type PendingRecoveryResult<E> = Result<PendingRecoveryProgress<E>, PendingRecoveryError<E>>;

/// Run the two bounded source batches sequentially using the same original clock.
pub async fn process_pending_supporter_work<T: PendingSupporterRecoveryStore>(
    store: &mut T,
) -> PendingRecoveryResult<T::Error> {
    let now = store.source_now_millis();
    let works = store
        .find_due_work(DUE_RECONCILE_WORK_SQL, [now, now])
        .await
        .map_err(PendingRecoveryError::WorkSelection)?;
    let mut progress = PendingRecoveryProgress {
        selected_work: works.len(),
        work_outcomes: Vec::with_capacity(works.len()),
        ..Default::default()
    };
    // the source catches each run rejection and continues without retrying it
    for key in works {
        let mut runner = store.run_store(&key);
        progress
            .work_outcomes
            .push(run_supporter_reconcile(&mut runner, &key).await);
    }
    let events = match store.find_due_events(DUE_WEBHOOK_EVENT_SQL, now).await {
        Ok(events) => events,
        Err(error) => {
            return Err(PendingRecoveryError::EventSelection {
                error,
                progress: Box::new(progress),
            });
        }
    };
    progress.selected_events = events.len();
    // unlike the work batch, a rejected event ends the operation immediately
    for (index, event_id) in events.iter().enumerate() {
        let mut processor = store.event_store(event_id);
        match process_revenuecat_webhook_event(&mut processor, event_id).await {
            Ok(result) => progress.event_outcomes.push(result),
            Err(error) => {
                return Err(PendingRecoveryError::Event {
                    index,
                    error,
                    progress: Box::new(progress),
                });
            }
        }
    }
    Ok(progress)
}

pub trait PendingRecoveryTerminal<E>: Send {
    /// Retain source terminal results independently of the observing scheduler.
    fn retain_terminal(&mut self, result: &PendingRecoveryResult<E>);
}

/// Own an admitted recovery operation until settlement without observer-driven replay.
pub trait PendingRecoveryTaskOwner {
    type Store: PendingSupporterRecoveryStore + 'static;
    type Terminal: PendingRecoveryTerminal<<Self::Store as PendingSupporterRecoveryStore>::Error>
        + 'static;
    type Receipt: Future<
            Output = PendingRecoveryResult<<Self::Store as PendingSupporterRecoveryStore>::Error>,
        > + Send;

    /// Obtain the held capability before performing the source calls.
    fn store(&self) -> Self::Store;
    /// Reserve terminal evidence for this admitted run.
    fn terminal(&self) -> Self::Terminal;
    /// Admit this operation in independent custody.
    fn issue(
        &self,
        operation: impl Future<
            Output = PendingRecoveryResult<<Self::Store as PendingSupporterRecoveryStore>::Error>,
        > + Send
        + 'static,
    ) -> Self::Receipt;
}

/// Transfer one recovery run to the established task owner.
pub fn start_pending_supporter_recovery<O: PendingRecoveryTaskOwner>(owner: &O) -> O::Receipt {
    let mut store = owner.store();
    let mut terminal = owner.terminal();
    owner.issue(async move {
        let result = process_pending_supporter_work(&mut store).await;
        terminal.retain_terminal(&result);
        result
    })
}

#[cfg(test)]
#[path = "supporter_pending_recovery_tests.rs"]
mod tests;
