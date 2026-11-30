//! Actual asynchronous RevenueCat webhook-event processor and detached terminal custody.

use super::supporter_reconcile_lease::{
    ReconcileLeaseKey, ReconcileRunStore, run_supporter_reconcile,
};
use crate::contract::generated_supporter::SupporterEnvironment;
use std::future::Future;

pub const REVENUECAT_PROVIDER_PROJECT_KEY: &str = "revenuecat-primary";
pub const REVENUECAT_EVENT_RETRY_MILLIS: i64 = 30_000;
pub const FIND_EVENT_SQL: &str = r#"SELECT "appId", "attemptCount", "bodyHash", "environment", "errorCode", "eventId", "eventTimestamp", "eventType", "nextAttemptAt", "processedAt", "providerProjectKey", "status", "createdAt", "updatedAt" FROM "RevenueCatWebhookEvents" AS "RevenueCatWebhookEvent" WHERE "RevenueCatWebhookEvent"."eventId" = $1 AND "RevenueCatWebhookEvent"."providerProjectKey" = $2;"#;
pub const FIND_TARGETS_SQL: &str = r#"SELECT "completedAt", "customerId", "environment", "errorCode", "eventId", "providerProjectKey", "requiredGeneration", "status", "createdAt", "updatedAt" FROM "RevenueCatWebhookEventTargets" AS "RevenueCatWebhookEventTarget" WHERE "RevenueCatWebhookEventTarget"."eventId" = $1 AND "RevenueCatWebhookEventTarget"."providerProjectKey" = $2 AND "RevenueCatWebhookEventTarget"."status" != $3;"#;
pub const FIND_WORK_SQL: &str = r#"SELECT "attemptCount", "claimedGeneration", "completedAt", "completedGeneration", "customerId", "environment", "errorCode", "leaseExpiresAt", "leaseToken", "nextAttemptAt", "providerProjectKey", "requestedAt", "requestedGeneration", "startedAt", "state", "createdAt", "updatedAt" FROM "SupporterReconcileWorks" AS "SupporterReconcileWork" WHERE "SupporterReconcileWork"."customerId" = $1 AND "SupporterReconcileWork"."environment" = $2 AND "SupporterReconcileWork"."providerProjectKey" = $3;"#;
pub const COUNT_TARGETS_SQL: &str = r#"SELECT count(*) AS "count" FROM "RevenueCatWebhookEventTargets" AS "RevenueCatWebhookEventTarget" WHERE "RevenueCatWebhookEventTarget"."eventId" = $1 AND "RevenueCatWebhookEventTarget"."providerProjectKey" = $2 AND "RevenueCatWebhookEventTarget"."status" != $3;"#;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RevenueCatProcessorBind {
    Integer(i64),
    DateMillis(i64),
    Text(String),
    Null,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevenueCatProcessorStatement {
    pub sql: String,
    pub binds: Vec<RevenueCatProcessorBind>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevenueCatWebhookStatus {
    Failed,
    Pending,
    Processing,
    Succeeded,
}

impl RevenueCatWebhookStatus {
    /// Return the exact persisted TypeScript literal.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Failed => "failed",
            Self::Pending => "pending",
            Self::Processing => "processing",
            Self::Succeeded => "succeeded",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookEvent {
    pub attempt_count: i32,
    pub error_code: Option<String>,
    pub next_attempt_at_millis: i64,
    pub processed_at_millis: Option<i64>,
    pub status: RevenueCatWebhookStatus,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookTarget {
    pub completed_at_millis: Option<i64>,
    pub customer_id: String,
    pub environment: SupporterEnvironment,
    pub error_code: Option<String>,
    pub event_id: String,
    pub provider_project_key: String,
    pub required_generation: String,
    pub status: RevenueCatWebhookStatus,
}

/// Keep every actual SQL boundary and each JavaScript clock independently observable.
pub trait RevenueCatWebhookProcessorStore: Send {
    type Error: Send;
    type RunStore: ReconcileRunStore;

    /// Read one event with the exact fixed provider scope.
    fn find_event(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> impl Future<Output = Result<Option<RevenueCatWebhookEvent>, Self::Error>> + Send;
    /// Apply one actual dirty event-instance update.
    fn update_event(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    /// Return targets in the database-provided source order without re-sorting.
    fn find_targets(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> impl Future<Output = Result<Vec<RevenueCatWebhookTarget>, Self::Error>> + Send;
    /// Supply one typed actual reconcile runner for the selected target.
    fn reconcile_store(&mut self, target: &RevenueCatWebhookTarget) -> Self::RunStore;
    /// Reload the scoped work generation after the reconcile runner settles.
    fn find_completed_generation(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send;
    /// Apply one actual dirty target-instance update.
    fn update_target(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    /// Count authoritative remaining targets after serial target processing.
    fn count_targets(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> impl Future<Output = Result<u64, Self::Error>> + Send;
    /// Sample a no-argument source `new Date()` independently.
    fn source_now_millis(&mut self) -> i64;
    /// Sample source `Date.now()` only for the retry expression.
    fn source_date_now_millis(&mut self) -> i64;
    /// Sample Sequelize's model-managed timestamp for every instance update call.
    fn model_timestamp_millis(&mut self) -> i64;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevenueCatWebhookProcessorPhase {
    FindEvent,
    MarkEventProcessing,
    FindTargets,
    FindWork,
    MarkTargetFailed,
    CountTargets,
    MarkEventSucceeded,
    MarkEventFailed,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RevenueCatWebhookProcessorReport {
    pub remaining_targets: u64,
    pub targets_failed: usize,
    pub targets_pending: usize,
    pub targets_selected: usize,
    pub targets_succeeded: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevenueCatWebhookProcessorResult {
    Missing,
    AlreadySucceeded,
    Processed(RevenueCatWebhookProcessorReport),
}

#[derive(Debug, PartialEq)]
pub enum RevenueCatWebhookProcessorError<E> {
    Store {
        phase: RevenueCatWebhookProcessorPhase,
        source: E,
        progress: RevenueCatWebhookProcessorReport,
    },
    InvalidSourceDate {
        phase: RevenueCatWebhookProcessorPhase,
        progress: RevenueCatWebhookProcessorReport,
    },
}

#[derive(Clone)]
struct EventState {
    current: RevenueCatWebhookEvent,
    current_attempt_count: i64,
    previous: RevenueCatWebhookEvent,
    previous_attempt_count: i64,
}

impl EventState {
    /// Retain both Sequelize current and last-persisted event values.
    fn new(event: RevenueCatWebhookEvent) -> Self {
        let attempt_count = i64::from(event.attempt_count);
        Self {
            previous: event.clone(),
            current: event,
            current_attempt_count: attempt_count,
            previous_attempt_count: attempt_count,
        }
    }

    /// Commit only the fields selected by the successful processing update.
    fn commit_processing(&mut self) {
        self.previous_attempt_count = self.current_attempt_count;
        self.previous.status = self.current.status;
    }
}

#[derive(Clone)]
struct TargetState {
    current: RevenueCatWebhookTarget,
    previous: RevenueCatWebhookTarget,
}

impl TargetState {
    /// Retain failed-save dirty values exactly like one Sequelize instance.
    fn new(target: RevenueCatWebhookTarget) -> Self {
        Self {
            previous: target.clone(),
            current: target,
        }
    }
}

/// Add one source-ordered dirty field and its prepared bind.
fn push_field(
    sql: &mut String,
    binds: &mut Vec<RevenueCatProcessorBind>,
    name: &str,
    bind: RevenueCatProcessorBind,
) {
    use std::fmt::Write;
    // separate source fields without introducing a trailing delimiter
    if !binds.is_empty() {
        sql.push(',');
    }
    binds.push(bind);
    write!(sql, r#""{name}"=${}"#, binds.len()).expect("String writes");
}

/// Finish one event update with the installed composite primary-key order.
fn finish_event_update(
    mut sql: String,
    mut binds: Vec<RevenueCatProcessorBind>,
    event_id: &str,
) -> RevenueCatProcessorStatement {
    use std::fmt::Write;
    let first = binds.len() + 1;
    write!(
        sql,
        r#" WHERE "eventId" = ${first} AND "providerProjectKey" = ${}"#,
        first + 1
    )
    .expect("String writes");
    binds.extend([
        RevenueCatProcessorBind::Text(event_id.into()),
        RevenueCatProcessorBind::Text(REVENUECAT_PROVIDER_PROJECT_KEY.into()),
    ]);
    RevenueCatProcessorStatement { sql, binds }
}

/// Finish one target update with the installed four-column primary-key order.
fn finish_target_update(
    mut sql: String,
    mut binds: Vec<RevenueCatProcessorBind>,
    target: &RevenueCatWebhookTarget,
) -> RevenueCatProcessorStatement {
    use std::fmt::Write;
    let first = binds.len() + 1;
    write!(
        sql,
        r#" WHERE "customerId" = ${first} AND "environment" = ${} AND "eventId" = ${} AND "providerProjectKey" = ${}"#,
        first + 1,
        first + 2,
        first + 3
    )
    .expect("String writes");
    binds.extend([
        RevenueCatProcessorBind::Text(target.customer_id.clone()),
        RevenueCatProcessorBind::Text(target.environment.as_str().into()),
        RevenueCatProcessorBind::Text(target.event_id.clone()),
        RevenueCatProcessorBind::Text(target.provider_project_key.clone()),
    ]);
    RevenueCatProcessorStatement { sql, binds }
}

/// Build the first instance update after mutating the in-memory event.
fn processing_update(
    state: &mut EventState,
    event_id: &str,
    model_time: i64,
) -> RevenueCatProcessorStatement {
    let mut sql = String::from(r#"UPDATE "RevenueCatWebhookEvents" SET "#);
    let mut binds = Vec::new();
    state.current_attempt_count += 1;
    state.current.status = RevenueCatWebhookStatus::Processing;
    // attemptCount always uses the source object's first insertion position
    if state.current_attempt_count != state.previous_attempt_count {
        push_field(
            &mut sql,
            &mut binds,
            "attemptCount",
            RevenueCatProcessorBind::Integer(state.current_attempt_count),
        );
    }
    // unchanged processing status is omitted by Sequelize
    if state.current.status != state.previous.status {
        push_field(
            &mut sql,
            &mut binds,
            "status",
            RevenueCatProcessorBind::Text(state.current.status.as_str().into()),
        );
    }
    push_field(
        &mut sql,
        &mut binds,
        "updatedAt",
        RevenueCatProcessorBind::DateMillis(model_time),
    );
    finish_event_update(sql, binds, event_id)
}

/// Build the source success update and retain its pre-save in-memory mutations.
fn target_success_update(
    state: &mut TargetState,
    completed_at: i64,
    model_time: i64,
) -> Option<RevenueCatProcessorStatement> {
    let mut sql = String::from(r#"UPDATE "RevenueCatWebhookEventTargets" SET "#);
    let mut binds = Vec::new();
    state.current.completed_at_millis = Some(completed_at);
    state.current.error_code = None;
    state.current.status = RevenueCatWebhookStatus::Succeeded;
    // retain object insertion order while omitting unchanged values
    if state.current.completed_at_millis != state.previous.completed_at_millis {
        push_field(
            &mut sql,
            &mut binds,
            "completedAt",
            RevenueCatProcessorBind::DateMillis(completed_at),
        );
    }
    if state.current.error_code != state.previous.error_code {
        push_field(
            &mut sql,
            &mut binds,
            "errorCode",
            RevenueCatProcessorBind::Null,
        );
    }
    if state.current.status != state.previous.status {
        push_field(
            &mut sql,
            &mut binds,
            "status",
            RevenueCatProcessorBind::Text("succeeded".into()),
        );
    }
    // Sequelize skips SQL only when every requested source field is unchanged
    if binds.is_empty() {
        return None;
    }
    push_field(
        &mut sql,
        &mut binds,
        "updatedAt",
        RevenueCatProcessorBind::DateMillis(model_time),
    );
    Some(finish_target_update(sql, binds, &state.current))
}

/// Build the catch-handler update from the same possibly dirty target instance.
fn target_failure_update(
    state: &mut TargetState,
    model_time: i64,
) -> Option<RevenueCatProcessorStatement> {
    let mut sql = String::from(r#"UPDATE "RevenueCatWebhookEventTargets" SET "#);
    let mut binds = Vec::new();
    state.current.error_code = Some("reconcile_failed".into());
    state.current.status = RevenueCatWebhookStatus::Failed;
    // the catch object contains errorCode before status
    if state.current.error_code != state.previous.error_code {
        push_field(
            &mut sql,
            &mut binds,
            "errorCode",
            RevenueCatProcessorBind::Text("reconcile_failed".into()),
        );
    }
    if state.current.status != state.previous.status {
        push_field(
            &mut sql,
            &mut binds,
            "status",
            RevenueCatProcessorBind::Text("failed".into()),
        );
    }
    // a repeated source failure update samples model time but emits no SQL
    if binds.is_empty() {
        return None;
    }
    push_field(
        &mut sql,
        &mut binds,
        "updatedAt",
        RevenueCatProcessorBind::DateMillis(model_time),
    );
    Some(finish_target_update(sql, binds, &state.current))
}

/// Build the final success or retry update from the already persisted processing state.
fn final_event_update(
    state: &mut EventState,
    event_id: &str,
    remaining: u64,
    source_time: i64,
    model_time: i64,
) -> RevenueCatProcessorStatement {
    let mut sql = String::from(r#"UPDATE "RevenueCatWebhookEvents" SET "#);
    let mut binds = Vec::new();
    // source terminal branches have distinct field insertion orders
    if remaining == 0 {
        state.current.error_code = None;
        state.current.processed_at_millis = Some(source_time);
        state.current.status = RevenueCatWebhookStatus::Succeeded;
        if state.current.error_code != state.previous.error_code {
            push_field(
                &mut sql,
                &mut binds,
                "errorCode",
                RevenueCatProcessorBind::Null,
            );
        }
        if state.current.processed_at_millis != state.previous.processed_at_millis {
            push_field(
                &mut sql,
                &mut binds,
                "processedAt",
                RevenueCatProcessorBind::DateMillis(source_time),
            );
        }
        if state.current.status != state.previous.status {
            push_field(
                &mut sql,
                &mut binds,
                "status",
                RevenueCatProcessorBind::Text("succeeded".into()),
            );
        }
    } else {
        state.current.error_code = Some("target_pending".into());
        state.current.next_attempt_at_millis = source_time;
        state.current.status = RevenueCatWebhookStatus::Failed;
        if state.current.error_code != state.previous.error_code {
            push_field(
                &mut sql,
                &mut binds,
                "errorCode",
                RevenueCatProcessorBind::Text("target_pending".into()),
            );
        }
        if state.current.next_attempt_at_millis != state.previous.next_attempt_at_millis {
            push_field(
                &mut sql,
                &mut binds,
                "nextAttemptAt",
                RevenueCatProcessorBind::DateMillis(source_time),
            );
        }
        if state.current.status != state.previous.status {
            push_field(
                &mut sql,
                &mut binds,
                "status",
                RevenueCatProcessorBind::Text("failed".into()),
            );
        }
    }
    push_field(
        &mut sql,
        &mut binds,
        "updatedAt",
        RevenueCatProcessorBind::DateMillis(model_time),
    );
    finish_event_update(sql, binds, event_id)
}

/// Construct one fixed SQL statement from exact ordered binds.
fn statement(
    sql: &'static str,
    binds: Vec<RevenueCatProcessorBind>,
) -> RevenueCatProcessorStatement {
    RevenueCatProcessorStatement {
        sql: sql.into(),
        binds,
    }
}

/// Enforce the JavaScript Date range and checked fixed retry addition.
fn source_date(value: i64, addition: i64) -> Option<i64> {
    const MAX: i64 = 8_640_000_000_000_000;
    // reject a source clock that cannot produce a valid JavaScript Date
    if !(-MAX..=MAX).contains(&value) {
        return None;
    }
    value
        .checked_add(addition)
        .filter(|result| (-MAX..=MAX).contains(result))
}

/// Process one durable event with exact serial target isolation and dirty model writes.
pub async fn process_revenuecat_webhook_event<T: RevenueCatWebhookProcessorStore>(
    store: &mut T,
    event_id: &str,
) -> Result<RevenueCatWebhookProcessorResult, RevenueCatWebhookProcessorError<T::Error>> {
    let event_statement = statement(
        FIND_EVENT_SQL,
        vec![
            RevenueCatProcessorBind::Text(event_id.into()),
            RevenueCatProcessorBind::Text(REVENUECAT_PROVIDER_PROJECT_KEY.into()),
        ],
    );
    let Some(event) = store.find_event(event_statement).await.map_err(|source| {
        RevenueCatWebhookProcessorError::Store {
            phase: RevenueCatWebhookProcessorPhase::FindEvent,
            source,
            progress: RevenueCatWebhookProcessorReport::default(),
        }
    })?
    else {
        return Ok(RevenueCatWebhookProcessorResult::Missing);
    };
    // completed events are source idempotent no-ops
    if event.status == RevenueCatWebhookStatus::Succeeded {
        return Ok(RevenueCatWebhookProcessorResult::AlreadySucceeded);
    }
    let mut event = EventState::new(event);
    let model_time = store.model_timestamp_millis();
    let update = processing_update(&mut event, event_id, model_time);
    store
        .update_event(update)
        .await
        .map_err(|source| RevenueCatWebhookProcessorError::Store {
            phase: RevenueCatWebhookProcessorPhase::MarkEventProcessing,
            source,
            progress: RevenueCatWebhookProcessorReport::default(),
        })?;
    event.commit_processing();
    let targets_statement = statement(
        FIND_TARGETS_SQL,
        vec![
            RevenueCatProcessorBind::Text(event_id.into()),
            RevenueCatProcessorBind::Text(REVENUECAT_PROVIDER_PROJECT_KEY.into()),
            RevenueCatProcessorBind::Text("succeeded".into()),
        ],
    );
    let targets = store
        .find_targets(targets_statement)
        .await
        .map_err(|source| RevenueCatWebhookProcessorError::Store {
            phase: RevenueCatWebhookProcessorPhase::FindTargets,
            source,
            progress: RevenueCatWebhookProcessorReport::default(),
        })?;
    let mut report = RevenueCatWebhookProcessorReport {
        targets_selected: targets.len(),
        ..RevenueCatWebhookProcessorReport::default()
    };
    // source awaits the returned database order and isolates each target body
    for target in targets {
        let mut target = TargetState::new(target);
        let key = ReconcileLeaseKey {
            customer_id: target.current.customer_id.clone(),
            environment: target.current.environment,
            provider_project_key: target.current.provider_project_key.clone(),
        };
        let mut run_store = store.reconcile_store(&target.current);
        let mut isolated_failure = run_supporter_reconcile(&mut run_store, &key).await.is_err();
        let mut generation_ready = false;
        // source reads work after both claimed and unclaimed successful runner results
        if !isolated_failure {
            let work_statement = statement(
                FIND_WORK_SQL,
                vec![
                    RevenueCatProcessorBind::Text(target.current.customer_id.clone()),
                    RevenueCatProcessorBind::Text(target.current.environment.as_str().into()),
                    RevenueCatProcessorBind::Text(target.current.provider_project_key.clone()),
                ],
            );
            match store.find_completed_generation(work_statement).await {
                Ok(Some(completed)) => {
                    // PostgreSQL BIGINT values retain exact JavaScript BigInt comparison
                    generation_ready = match (
                        completed.parse::<i64>(),
                        target.current.required_generation.parse::<i64>(),
                    ) {
                        (Ok(completed), Ok(required)) => completed >= required,
                        _ => {
                            isolated_failure = true;
                            false
                        }
                    };
                }
                Ok(None) => {}
                Err(_) => isolated_failure = true,
            }
        }
        // a generation-satisfied target first attempts the source success mutation
        if generation_ready {
            let completed_at = store.source_now_millis();
            let model_time = store.model_timestamp_millis();
            // invalid source Dates fail instance validation inside the caught target body
            if let Some(completed_at) = source_date(completed_at, 0) {
                let update = target_success_update(&mut target, completed_at, model_time);
                // target success persistence failures enter the same source catch branch
                if let Some(update) = update {
                    if store.update_target(update).await.is_err() {
                        isolated_failure = true;
                    } else {
                        report.targets_succeeded += 1;
                    }
                } else {
                    report.targets_succeeded += 1;
                }
            } else {
                target.current.completed_at_millis = Some(completed_at);
                target.current.error_code = None;
                target.current.status = RevenueCatWebhookStatus::Succeeded;
                isolated_failure = true;
            }
        }
        // the awaited catch update itself is outside the caught body and can abort processing
        if isolated_failure {
            let model_time = store.model_timestamp_millis();
            if let Some(update) = target_failure_update(&mut target, model_time) {
                store.update_target(update).await.map_err(|source| {
                    RevenueCatWebhookProcessorError::Store {
                        phase: RevenueCatWebhookProcessorPhase::MarkTargetFailed,
                        source,
                        progress: report,
                    }
                })?;
            }
            report.targets_failed += 1;
        } else if !generation_ready {
            report.targets_pending += 1;
        }
    }
    let count_statement = statement(
        COUNT_TARGETS_SQL,
        vec![
            RevenueCatProcessorBind::Text(event_id.into()),
            RevenueCatProcessorBind::Text(REVENUECAT_PROVIDER_PROJECT_KEY.into()),
            RevenueCatProcessorBind::Text("succeeded".into()),
        ],
    );
    let remaining = store
        .count_targets(count_statement)
        .await
        .map_err(|source| RevenueCatWebhookProcessorError::Store {
            phase: RevenueCatWebhookProcessorPhase::CountTargets,
            source,
            progress: report,
        })?;
    report.remaining_targets = remaining;
    let (phase, raw_source_time, addition) = if remaining == 0 {
        (
            RevenueCatWebhookProcessorPhase::MarkEventSucceeded,
            store.source_now_millis(),
            0,
        )
    } else {
        (
            RevenueCatWebhookProcessorPhase::MarkEventFailed,
            store.source_date_now_millis(),
            REVENUECAT_EVENT_RETRY_MILLIS,
        )
    };
    let model_time = store.model_timestamp_millis();
    let source_time = source_date(raw_source_time, addition).ok_or(
        RevenueCatWebhookProcessorError::InvalidSourceDate {
            phase,
            progress: report,
        },
    )?;
    let update = final_event_update(&mut event, event_id, remaining, source_time, model_time);
    store
        .update_event(update)
        .await
        .map_err(|source| RevenueCatWebhookProcessorError::Store {
            phase,
            source,
            progress: report,
        })?;
    Ok(RevenueCatWebhookProcessorResult::Processed(report))
}

/// Retain the detached processor's terminal result after its caller disappears.
pub trait RevenueCatWebhookProcessorTerminal<E>: Send {
    /// Publish success, explicit failure or ambiguity before releasing task custody.
    fn retain_terminal(
        &mut self,
        result: &Result<RevenueCatWebhookProcessorResult, RevenueCatWebhookProcessorError<E>>,
    );
}

pub trait RevenueCatWebhookProcessorTaskOwner {
    type Store: RevenueCatWebhookProcessorStore + 'static;
    type Terminal: RevenueCatWebhookProcessorTerminal<<Self::Store as RevenueCatWebhookProcessorStore>::Error>
        + 'static;
    type Receipt: Future<
            Output = Result<
                RevenueCatWebhookProcessorResult,
                RevenueCatWebhookProcessorError<
                    <Self::Store as RevenueCatWebhookProcessorStore>::Error,
                >,
            >,
        > + Send;

    /// Acquire one held processor store without initiating source effects.
    fn store(&self) -> Self::Store;
    /// Reserve terminal custody before the detached operation starts.
    fn terminal(&self, event_id: &str) -> Self::Terminal;
    /// Keep one operation alive to terminal without replaying unknown effects.
    fn issue(
        &self,
        operation: impl Future<
            Output = Result<
                RevenueCatWebhookProcessorResult,
                RevenueCatWebhookProcessorError<
                    <Self::Store as RevenueCatWebhookProcessorStore>::Error,
                >,
            >,
        > + Send
        + 'static,
    ) -> Self::Receipt;
}

/// Transfer one event processor into detached custody with terminal retention.
pub fn start_revenuecat_webhook_processor<O: RevenueCatWebhookProcessorTaskOwner>(
    owner: &O,
    event_id: String,
) -> O::Receipt {
    let mut store = owner.store();
    let mut terminal = owner.terminal(&event_id);
    owner.issue(async move {
        let result = process_revenuecat_webhook_event(&mut store, &event_id).await;
        terminal.retain_terminal(&result);
        result
    })
}

#[cfg(test)]
#[path = "revenuecat_webhook_processor_tests.rs"]
mod tests;
