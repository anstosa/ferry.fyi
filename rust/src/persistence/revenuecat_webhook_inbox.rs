//! Exact durable RevenueCat webhook inbox transaction with retained custody.

use std::future::Future;

use super::supporter_reconcile_request::{
    SupporterReconcileRequestFailure, SupporterReconcileRequestTransaction,
    SupporterReconcileScope, request_supporter_reconcile_in_transaction,
};
use crate::{
    contract::generated_supporter::SupporterEnvironment,
    jobs::{
        revenuecat_event_reconciliation::REVENUECAT_PROVIDER_PROJECT_KEY,
        revenuecat_webhook_ingest::{ParsedRevenueCatAppUserId, RevenueCatWebhookBodyHash},
    },
};

/// Prepared equivalent of Sequelize's initial composite event lookup.
pub const REVENUECAT_WEBHOOK_EVENT_FIND_SQL: &str = r#"SELECT "appId", "attemptCount", "bodyHash", "environment", "errorCode", "eventId", "eventTimestamp", "eventType", "nextAttemptAt", "processedAt", "providerProjectKey", "status", "createdAt", "updatedAt" FROM "RevenueCatWebhookEvents" AS "RevenueCatWebhookEvent" WHERE "RevenueCatWebhookEvent"."eventId" = $1 AND "RevenueCatWebhookEvent"."providerProjectKey" = $2;"#;
/// Conflict-safe prepared equivalent of the pending event create attempt.
pub const REVENUECAT_WEBHOOK_EVENT_INSERT_SQL: &str = r#"INSERT INTO "RevenueCatWebhookEvents" ("appId","attemptCount","bodyHash","environment","eventId","eventTimestamp","eventType","nextAttemptAt","providerProjectKey","status","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) ON CONFLICT ("providerProjectKey","eventId") DO NOTHING;"#;
/// Conflict-safe prepared equivalent of the zero-target event create attempt.
pub const REVENUECAT_WEBHOOK_TERMINAL_EVENT_INSERT_SQL: &str = r#"INSERT INTO "RevenueCatWebhookEvents" ("appId","attemptCount","bodyHash","environment","eventId","eventTimestamp","eventType","nextAttemptAt","processedAt","providerProjectKey","status","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) ON CONFLICT ("providerProjectKey","eventId") DO NOTHING;"#;
/// Prepared equivalent of the source primary-key customer lookup.
pub const REVENUECAT_WEBHOOK_CUSTOMER_FIND_SQL: &str = r#"SELECT "adsEnabled", "detachedAt", "id", "runtimeProjectionGeneration", "subject", "createdAt", "updatedAt" FROM "SupporterCustomers" AS "SupporterCustomer" WHERE "SupporterCustomer"."id" = $1;"#;
/// Prepared equivalent of the source event-target create.
pub const REVENUECAT_WEBHOOK_TARGET_INSERT_SQL: &str = r#"INSERT INTO "RevenueCatWebhookEventTargets" ("customerId","environment","eventId","providerProjectKey","requiredGeneration","status","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING "completedAt","customerId","environment","errorCode","eventId","providerProjectKey","requiredGeneration","status","createdAt","updatedAt";"#;

/// Carry only the parser-approved fields persisted by the source inbox.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookInboxEnvelope {
    app_id: Option<String>,
    app_user_ids: Vec<ParsedRevenueCatAppUserId>,
    environment: SupporterEnvironment,
    event_id: String,
    event_timestamp_millis: i64,
    event_type: String,
}

impl RevenueCatWebhookInboxEnvelope {
    /// Project an approved parser envelope and preserve its sorted-set customer order.
    pub fn from_parser_boundary(
        app_id: Option<String>,
        mut app_user_ids: Vec<ParsedRevenueCatAppUserId>,
        environment: SupporterEnvironment,
        event_id: String,
        event_timestamp_millis: i64,
        event_type: String,
    ) -> Self {
        app_user_ids.sort();
        app_user_ids.dedup();
        Self {
            app_id,
            app_user_ids,
            environment,
            event_id,
            event_timestamp_millis,
            event_type,
        }
    }
}

/// Bind every event statement to the fixed source composite key.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookEventScope {
    pub event_id: String,
    pub provider_project_key: String,
}

/// Preserve every source default evaluated before Sequelize enters find-or-create.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookEventCreateBind {
    pub app_id: Option<String>,
    pub body_hash: String,
    pub environment: SupporterEnvironment,
    pub event_id: String,
    pub event_timestamp_millis: i64,
    pub event_type: String,
    pub next_attempt_at_millis: i64,
    pub processed_at_millis: Option<i64>,
    pub provider_project_key: String,
    pub status: RevenueCatWebhookEventStatus,
}

/// Source event statuses selected during inbox creation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevenueCatWebhookEventStatus {
    Pending,
    Succeeded,
}

impl RevenueCatWebhookEventStatus {
    /// Return the exact database status literal.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Succeeded => "succeeded",
        }
    }
}

/// Preserve the stored collision identity returned by an existing event read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookExistingEvent {
    pub body_hash: String,
}

/// Distinguish initial discovery, insertion, and a composite unique race.
#[derive(Debug, PartialEq)]
pub enum RevenueCatWebhookEventFindOrCreate<E> {
    Found(RevenueCatWebhookExistingEvent),
    Inserted,
    KeyConflict(E),
}

/// Carry the source customer identity without unrelated account state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookKnownCustomer {
    pub customer_id: String,
}

/// Preserve the complete event-target insert including its model timestamp pair.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookTargetCreateBind {
    pub customer_id: String,
    pub environment: SupporterEnvironment,
    pub event_id: String,
    pub provider_project_key: String,
    pub required_generation: String,
    pub status: RevenueCatWebhookEventStatus,
    pub created_at_millis: i64,
    pub updated_at_millis: i64,
}

/// Extend the accepted reconcile owner so both operations share one transaction.
pub trait RevenueCatWebhookInboxTransaction: SupporterReconcileRequestTransaction {
    /// Preserve event find-or-create and expose only its composite unique race.
    fn find_or_create_event(
        &mut self,
        find_sql: &'static str,
        insert_sql: &'static str,
        scope: &RevenueCatWebhookEventScope,
        bind: RevenueCatWebhookEventCreateBind,
    ) -> impl Future<Output = Result<RevenueCatWebhookEventFindOrCreate<Self::Error>, Self::Error>> + Send;

    /// Repeat the unlocked composite read after a unique insert race.
    fn read_event_after_key_conflict<'a>(
        &'a mut self,
        sql: &'static str,
        scope: &'a RevenueCatWebhookEventScope,
    ) -> impl Future<Output = Result<Option<RevenueCatWebhookExistingEvent>, Self::Error>> + Send + 'a;

    /// Execute the source primary-key customer lookup.
    fn find_customer<'a>(
        &'a mut self,
        sql: &'static str,
        app_user_id: &'a ParsedRevenueCatAppUserId,
    ) -> impl Future<Output = Result<Option<RevenueCatWebhookKnownCustomer>, Self::Error>> + Send + 'a;

    /// Insert one target after its reconcile generation exists.
    fn insert_target(
        &mut self,
        sql: &'static str,
        bind: RevenueCatWebhookTargetCreateBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Owner for one non-retrying managed inbox transaction.
pub trait RevenueCatWebhookInboxDatabase: Send {
    type Error: Send;
    type Transaction: RevenueCatWebhookInboxTransaction<Error = Self::Error>;

    /// Begin exactly one transaction.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// Retire state associated with a failed begin.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Name the original inbox failure before transaction cleanup.
#[derive(Debug, PartialEq)]
pub enum RevenueCatWebhookInboxFailure<E> {
    Begin(E),
    EventFindOrCreate(E),
    EventConflictRecovery(E),
    BodyHashCollision,
    CustomerRead(E),
    Reconcile(SupporterReconcileRequestFailure<E>),
    TargetInsert(E),
    Commit(E),
}

/// Retain the certain or uncertain terminal reached by the transaction.
#[derive(Debug, PartialEq)]
pub enum RevenueCatWebhookInboxTerminal<E> {
    StartFailed {
        retirement_error: Option<E>,
    },
    RolledBack,
    RollbackUncertain {
        rollback_error: E,
        retirement_error: Option<E>,
    },
    CommitUncertain {
        retirement_error: Option<E>,
    },
}

/// Preserve the triggering failure and terminal custody evidence together.
#[derive(Debug, PartialEq)]
pub struct RevenueCatWebhookInboxError<E> {
    pub failure: RevenueCatWebhookInboxFailure<E>,
    pub terminal: RevenueCatWebhookInboxTerminal<E>,
}

/// Return only the source response fields after durable commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookInboxIngested {
    pub duplicate: bool,
    pub event_id: String,
}

/// Execute the source callback inside one caller-owned transaction.
pub async fn ingest_revenuecat_webhook_in_transaction<T: RevenueCatWebhookInboxTransaction>(
    transaction: &mut T,
    envelope: &RevenueCatWebhookInboxEnvelope,
    body_hash: &RevenueCatWebhookBodyHash,
) -> Result<RevenueCatWebhookInboxIngested, RevenueCatWebhookInboxFailure<T::Error>> {
    let next_attempt_at_millis = transaction.source_now_millis();
    // zero-target events evaluate their second explicit date before findorcreate
    let processed_at_millis = if envelope.app_user_ids.is_empty() {
        Some(transaction.source_now_millis())
    } else {
        None
    };
    let status = if envelope.app_user_ids.is_empty() {
        RevenueCatWebhookEventStatus::Succeeded
    } else {
        RevenueCatWebhookEventStatus::Pending
    };
    let insert_sql = if processed_at_millis.is_some() {
        REVENUECAT_WEBHOOK_TERMINAL_EVENT_INSERT_SQL
    } else {
        REVENUECAT_WEBHOOK_EVENT_INSERT_SQL
    };
    let scope = RevenueCatWebhookEventScope {
        event_id: envelope.event_id.clone(),
        provider_project_key: REVENUECAT_PROVIDER_PROJECT_KEY.to_owned(),
    };
    let outcome = transaction
        .find_or_create_event(
            REVENUECAT_WEBHOOK_EVENT_FIND_SQL,
            insert_sql,
            &scope,
            RevenueCatWebhookEventCreateBind {
                app_id: envelope.app_id.clone(),
                body_hash: body_hash.as_str().to_owned(),
                environment: envelope.environment,
                event_id: envelope.event_id.clone(),
                event_timestamp_millis: envelope.event_timestamp_millis,
                event_type: envelope.event_type.clone(),
                next_attempt_at_millis,
                processed_at_millis,
                provider_project_key: REVENUECAT_PROVIDER_PROJECT_KEY.to_owned(),
                status,
            },
        )
        .await
        .map_err(RevenueCatWebhookInboxFailure::EventFindOrCreate)?;
    let existing = match outcome {
        RevenueCatWebhookEventFindOrCreate::Found(event) => Some(event),
        RevenueCatWebhookEventFindOrCreate::Inserted => None,
        RevenueCatWebhookEventFindOrCreate::KeyConflict(conflict) => {
            let recovered = transaction
                .read_event_after_key_conflict(REVENUECAT_WEBHOOK_EVENT_FIND_SQL, &scope)
                .await
                .map_err(RevenueCatWebhookInboxFailure::EventConflictRecovery)?;
            // preserve the original conflict when the source recovery row is absent
            match recovered {
                Some(event) => Some(event),
                None => return Err(RevenueCatWebhookInboxFailure::EventFindOrCreate(conflict)),
            }
        }
    };
    // duplicate and collision decisions precede every customer lookup
    if let Some(event) = existing {
        if event.body_hash != body_hash.as_str() {
            return Err(RevenueCatWebhookInboxFailure::BodyHashCollision);
        }
        return Ok(RevenueCatWebhookInboxIngested {
            duplicate: true,
            event_id: envelope.event_id.clone(),
        });
    }
    // parser-approved ids remain sorted and each known customer is awaited serially
    for app_user_id in &envelope.app_user_ids {
        let Some(customer) = transaction
            .find_customer(REVENUECAT_WEBHOOK_CUSTOMER_FIND_SQL, app_user_id)
            .await
            .map_err(RevenueCatWebhookInboxFailure::CustomerRead)?
        else {
            continue;
        };
        let reconcile_scope = SupporterReconcileScope {
            customer_id: customer.customer_id.clone(),
            environment: envelope.environment,
            provider_project_key: REVENUECAT_PROVIDER_PROJECT_KEY.to_owned(),
        };
        let required_generation =
            request_supporter_reconcile_in_transaction(transaction, &reconcile_scope)
                .await
                .map_err(RevenueCatWebhookInboxFailure::Reconcile)?;
        let model_timestamp_millis = transaction.model_timestamp_millis();
        transaction
            .insert_target(
                REVENUECAT_WEBHOOK_TARGET_INSERT_SQL,
                RevenueCatWebhookTargetCreateBind {
                    customer_id: customer.customer_id,
                    environment: envelope.environment,
                    event_id: envelope.event_id.clone(),
                    provider_project_key: REVENUECAT_PROVIDER_PROJECT_KEY.to_owned(),
                    required_generation,
                    status: RevenueCatWebhookEventStatus::Pending,
                    created_at_millis: model_timestamp_millis,
                    updated_at_millis: model_timestamp_millis,
                },
            )
            .await
            .map_err(RevenueCatWebhookInboxFailure::TargetInsert)?;
    }
    Ok(RevenueCatWebhookInboxIngested {
        duplicate: false,
        event_id: envelope.event_id.clone(),
    })
}

/// Run one managed inbox transaction without automatic replay.
pub async fn ingest_revenuecat_webhook<D: RevenueCatWebhookInboxDatabase>(
    database: &mut D,
    envelope: &RevenueCatWebhookInboxEnvelope,
    body_hash: &RevenueCatWebhookBodyHash,
) -> Result<RevenueCatWebhookInboxIngested, RevenueCatWebhookInboxError<D::Error>> {
    // retain failed-begin retirement without starting another transaction
    let mut transaction = match database.begin().await {
        Ok(transaction) => transaction,
        Err(error) => {
            let retirement_error = database.discard_failed_begin().await.err();
            return Err(RevenueCatWebhookInboxError {
                failure: RevenueCatWebhookInboxFailure::Begin(error),
                terminal: RevenueCatWebhookInboxTerminal::StartFailed { retirement_error },
            });
        }
    };
    let ingested =
        match ingest_revenuecat_webhook_in_transaction(&mut transaction, envelope, body_hash).await
        {
            Ok(ingested) => ingested,
            Err(failure) => {
                // every callback failure reaches rollback before becoming observable
                let terminal = match transaction.rollback().await {
                    Ok(()) => RevenueCatWebhookInboxTerminal::RolledBack,
                    Err(rollback_error) => {
                        let retirement_error = transaction.discard_failed_rollback().await.err();
                        RevenueCatWebhookInboxTerminal::RollbackUncertain {
                            rollback_error,
                            retirement_error,
                        }
                    }
                };
                return Err(RevenueCatWebhookInboxError { failure, terminal });
            }
        };
    // failed commit state is ambiguous and must not be rolled back or replayed
    if let Err(error) = transaction.commit().await {
        let retirement_error = transaction.discard_failed_commit().await.err();
        return Err(RevenueCatWebhookInboxError {
            failure: RevenueCatWebhookInboxFailure::Commit(error),
            terminal: RevenueCatWebhookInboxTerminal::CommitUncertain { retirement_error },
        });
    }
    Ok(ingested)
}

/// Terminal evidence retained independently from the response observer.
pub trait RevenueCatWebhookInboxTerminalSink<E>: Send + 'static {
    /// Publish the complete result before resolving the observer.
    fn retain_terminal(
        &mut self,
        result: &Result<RevenueCatWebhookInboxIngested, RevenueCatWebhookInboxError<E>>,
    );
}

/// Runtime custody for one complete managed inbox transaction.
pub trait RevenueCatWebhookInboxTaskOwner: Sync {
    type Database: RevenueCatWebhookInboxDatabase + 'static;
    type Receipt: Future<
            Output = Result<
                RevenueCatWebhookInboxIngested,
                RevenueCatWebhookInboxError<
                    <Self::Database as RevenueCatWebhookInboxDatabase>::Error,
                >,
            >,
        > + Send;
    type TerminalSink: RevenueCatWebhookInboxTerminalSink<
        <Self::Database as RevenueCatWebhookInboxDatabase>::Error,
    >;

    /// Obtain one inert database capability before task admission.
    fn database(&self) -> Self::Database;

    /// Reserve terminal evidence for this exact event.
    fn terminal_sink(&self, event_id: &str) -> Self::TerminalSink;

    /// Admit owned work before returning its observer.
    fn issue(
        &self,
        task: impl Future<
            Output = Result<
                RevenueCatWebhookInboxIngested,
                RevenueCatWebhookInboxError<
                    <Self::Database as RevenueCatWebhookInboxDatabase>::Error,
                >,
            >,
        > + Send
        + 'static,
    ) -> Self::Receipt;
}

/// Transfer one complete inbox transaction into retained runtime custody.
pub fn start_revenuecat_webhook_ingest<O: RevenueCatWebhookInboxTaskOwner>(
    owner: &O,
    envelope: RevenueCatWebhookInboxEnvelope,
    body_hash: RevenueCatWebhookBodyHash,
) -> O::Receipt {
    let mut database = owner.database();
    let mut terminal = owner.terminal_sink(&envelope.event_id);
    owner.issue(async move {
        let result = ingest_revenuecat_webhook(&mut database, &envelope, &body_hash).await;
        // retain terminal evidence before response observation
        terminal.retain_terminal(&result);
        result
    })
}

#[cfg(test)]
#[path = "revenuecat_webhook_inbox_tests.rs"]
mod tests;
