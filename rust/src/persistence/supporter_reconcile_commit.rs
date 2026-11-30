//! Fenced supporter source replacement and entitlement commit from the actual source owner.

use crate::contract::generated_supporter::{
    SUPPORTER_ENTITLEMENT_IDENTIFIER, SupporterAccessState, SupporterLifecycleState, SupporterStore,
};
use crate::persistence::supporter_reconcile_lease::{
    LOCK_WORK_SQL, ReconcileLease, ReconcileLeaseKey,
};
use crate::persistence::supporter_reconcile_projection::{
    ReconcileEntitlementProjection, ReconcileProjectionError, ReconcileStoredSubscription,
    ReconcileSubscription, entitlement_projection, projection_changed,
};
use std::{cmp::Ordering, fmt::Write, future::Future};

const MAX_JS_DATE_MILLIS: i64 = 8_640_000_000_000_000;
const POSTGRES_MAX_BIND_PARAMETERS: usize = 65_535;
const SUBSCRIPTION_BINDS_PER_ROW: usize = 17;
const MAX_SUBSCRIPTIONS_PER_INSERT: usize =
    POSTGRES_MAX_BIND_PARAMETERS / SUBSCRIPTION_BINDS_PER_ROW;

/// Lock the complete current customer row by its actual primary key.
pub const LOCK_CUSTOMER_SQL: &str = r#"SELECT "adsEnabled", "detachedAt", "id", "runtimeProjectionGeneration", "subject", "createdAt", "updatedAt" FROM "SupporterCustomers" AS "SupporterCustomer" WHERE "SupporterCustomer"."id" = $1 FOR UPDATE;"#;
/// Lock every persisted source in the exact provider scope.
pub const LOCK_SUBSCRIPTIONS_SQL: &str = r#"SELECT "billingIssueAt", "currentPeriodEndsAt", "customerId", "environment", "lifecycleState", "planInterval", "productIdentifier", "providerProjectKey", "providerSubscriptionId", "providerUpdatedAt", "refundedAt", "revokedAt", "startsAt", "store", "willRenew", "createdAt", "updatedAt" FROM "SupporterSubscriptions" AS "SupporterSubscription" WHERE "SupporterSubscription"."customerId" = $1 AND "SupporterSubscription"."environment" = $2 AND "SupporterSubscription"."providerProjectKey" = $3 FOR UPDATE;"#;
/// Delete the entire locked source scope before recreating the provider snapshot.
pub const DELETE_SUBSCRIPTIONS_SQL: &str = r#"DELETE FROM "SupporterSubscriptions" WHERE "customerId" = $1 AND "environment" = $2 AND "providerProjectKey" = $3"#;
/// Lock the one actual entitlement composite key.
pub const LOCK_ENTITLEMENT_SQL: &str = r#"SELECT "accessState", "activeUntil", "customerId", "entitlementIdentifier", "environment", "lastProviderEventAt", "lastReconciledAt", "lastVerifiedAt", "lifecycleState", "primaryStore", "providerProjectKey", "reconcileGeneration", "sourceCount", "createdAt", "updatedAt" FROM "SupporterEntitlements" AS "SupporterEntitlement" WHERE "SupporterEntitlement"."customerId" = $1 AND "SupporterEntitlement"."entitlementIdentifier" = $2 AND "SupporterEntitlement"."environment" = $3 AND "SupporterEntitlement"."providerProjectKey" = $4 FOR UPDATE;"#;
/// Preserve the installed Sequelize upsert columns and conflict update order.
pub const UPSERT_ENTITLEMENT_SQL: &str = r#"INSERT INTO "SupporterEntitlements" ("accessState","activeUntil","customerId","entitlementIdentifier","environment","lastReconciledAt","lastVerifiedAt","lifecycleState","primaryStore","providerProjectKey","reconcileGeneration","sourceCount","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14) ON CONFLICT ("customerId","entitlementIdentifier","environment","providerProjectKey") DO UPDATE SET "accessState"=EXCLUDED."accessState","activeUntil"=EXCLUDED."activeUntil","lifecycleState"=EXCLUDED."lifecycleState","primaryStore"=EXCLUDED."primaryStore","sourceCount"=EXCLUDED."sourceCount","customerId"=EXCLUDED."customerId","entitlementIdentifier"=EXCLUDED."entitlementIdentifier","environment"=EXCLUDED."environment","lastReconciledAt"=EXCLUDED."lastReconciledAt","lastVerifiedAt"=EXCLUDED."lastVerifiedAt","providerProjectKey"=EXCLUDED."providerProjectKey","reconcileGeneration"=EXCLUDED."reconcileGeneration","updatedAt"=EXCLUDED."updatedAt" RETURNING "accessState","activeUntil","customerId","entitlementIdentifier","environment","lastProviderEventAt","lastReconciledAt","lastVerifiedAt","lifecycleState","primaryStore","providerProjectKey","reconcileGeneration","sourceCount","createdAt","updatedAt";"#;
/// Advance only the locked customer's precise runtime projection revision.
pub const UPDATE_CUSTOMER_REVISION_SQL: &str = r#"UPDATE "SupporterCustomers" SET "runtimeProjectionGeneration"=$1,"updatedAt"=$2 WHERE "id" = $3"#;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReconcileCommitBind {
    Bigint(i64),
    Boolean(bool),
    DateMillis(i64),
    Integer(i64),
    Null,
    Text(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileCommitStatement {
    pub sql: String,
    pub binds: Vec<ReconcileCommitBind>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileCommitCustomer {
    pub runtime_projection_generation: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileCommitWork {
    pub claimed_generation: i64,
    pub completed_at_ms: Option<i64>,
    pub completed_generation: i64,
    pub error_code: Option<String>,
    pub lease_expires_at_ms: Option<i64>,
    pub lease_token: Option<String>,
    pub requested_generation: i64,
    pub state: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileCommitEntitlement {
    pub access_state: SupporterAccessState,
    pub active_until_ms: Option<i64>,
    pub lifecycle_state: SupporterLifecycleState,
    pub primary_store: Option<SupporterStore>,
    pub source_count: usize,
}

/// Retain one transaction from both fence locks through its unambiguous terminal.
pub trait SupporterReconcileCommitTransaction: Send {
    type Error: Send;

    /// Lock the customer even when the subsequent work fence is absent.
    fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        customer_id: &'a str,
    ) -> impl Future<Output = Result<Option<ReconcileCommitCustomer>, Self::Error>> + Send + 'a;

    /// Lock the full work row using the accepted shared statement.
    fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        key: &'a ReconcileLeaseKey,
    ) -> impl Future<Output = Result<Option<ReconcileCommitWork>, Self::Error>> + Send + 'a;

    /// Read all locked source values needed by the frozen projection comparison.
    fn lock_subscriptions<'a>(
        &'a mut self,
        sql: &'static str,
        key: &'a ReconcileLeaseKey,
    ) -> impl Future<Output = Result<Vec<ReconcileStoredSubscription>, Self::Error>> + Send + 'a;

    /// Reproduce the source runtime's locale comparison for provider identifiers.
    fn locale_compare(&mut self, left: &str, right: &str) -> Ordering;

    /// Execute one prepared mutation without implicit retries.
    fn execute(
        &mut self,
        statement: ReconcileCommitStatement,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Sample one Sequelize-managed model timestamp per source model operation.
    fn model_timestamp_millis(&mut self) -> i64;

    /// Sample the source Date after replacement and before entitlement locking.
    fn source_now_millis(&mut self) -> i64;

    /// Lock the one entitlement after the source clock is sampled.
    fn lock_entitlement<'a>(
        &'a mut self,
        sql: &'static str,
        key: &'a ReconcileLeaseKey,
        entitlement_identifier: &'static str,
    ) -> impl Future<Output = Result<Option<ReconcileCommitEntitlement>, Self::Error>> + Send + 'a;

    /// Commit exactly once.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Retire ambiguous commit state without a blind rollback.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Roll back one failed callback.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Retire the connection after rollback itself fails.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

pub trait SupporterReconcileCommitStore: Send {
    type Error: Send;
    type Transaction: SupporterReconcileCommitTransaction<Error = Self::Error>;

    /// Begin one retained commit transaction.
    fn begin_commit(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;
}

#[derive(Debug, PartialEq)]
pub enum ReconcileCommitCallbackError<E> {
    CustomerLock(E),
    WorkLock(E),
    SourcesLock(E),
    Projection(ReconcileProjectionError),
    Delete(E),
    Bulk(E),
    EntitlementLock(E),
    Upsert(E),
    RevisionExhausted,
    Revision(E),
    Complete(E),
}

#[derive(Debug, PartialEq)]
pub enum ReconcileCommitRollback<E> {
    Complete,
    Failed { error: E, retirement: Result<(), E> },
}

#[derive(Debug, PartialEq)]
pub enum ReconcileCommitError<E> {
    Begin(E),
    Callback {
        cause: ReconcileCommitCallbackError<E>,
        rollback: ReconcileCommitRollback<E>,
    },
    Commit {
        error: E,
        retirement: Result<(), E>,
    },
}

/// Accept only values that the source Date can serialize into a SQL bind.
fn valid_date(value: i64) -> Result<i64, ReconcileProjectionError> {
    // reject values outside ECMAScript TimeClip bounds
    if !(-MAX_JS_DATE_MILLIS..=MAX_JS_DATE_MILLIS).contains(&value) {
        return Err(ReconcileProjectionError::InvalidDate);
    }
    Ok(value)
}

/// Convert one nullable source Date without losing null identity.
fn date_bind(value: Option<i64>) -> Result<ReconcileCommitBind, ReconcileProjectionError> {
    value
        .map(|item| valid_date(item).map(ReconcileCommitBind::DateMillis))
        .transpose()
        .map(|item| item.unwrap_or(ReconcileCommitBind::Null))
}

/// Bind the common provider scope in its source predicate order.
fn scope_binds(key: &ReconcileLeaseKey) -> Vec<ReconcileCommitBind> {
    vec![
        ReconcileCommitBind::Text(key.customer_id.clone()),
        ReconcileCommitBind::Text(key.environment.as_str().into()),
        ReconcileCommitBind::Text(key.provider_project_key.clone()),
    ]
}

/// Build the prepared bulk insert with rows and binds in provider source order.
fn bulk_statement(
    key: &ReconcileLeaseKey,
    subscriptions: &[ReconcileSubscription],
    model_time: i64,
) -> Result<ReconcileCommitStatement, ReconcileProjectionError> {
    let model_time = valid_date(model_time)?;
    let mut sql = String::from(
        r#"INSERT INTO "SupporterSubscriptions" ("billingIssueAt","currentPeriodEndsAt","customerId","environment","lifecycleState","planInterval","productIdentifier","providerProjectKey","providerSubscriptionId","providerUpdatedAt","refundedAt","revokedAt","startsAt","store","willRenew","createdAt","updatedAt") VALUES "#,
    );
    let mut binds = Vec::with_capacity(subscriptions.len() * SUBSCRIPTION_BINDS_PER_ROW);
    // retain provider order rather than the comparison's sorted copies
    for (row_index, row) in subscriptions.iter().enumerate() {
        // separate each prepared value tuple
        if row_index > 0 {
            sql.push(',');
        }
        sql.push('(');
        let values = [
            date_bind(row.billing_issue_at_ms)?,
            date_bind(row.active_until_ms)?,
            ReconcileCommitBind::Text(key.customer_id.clone()),
            ReconcileCommitBind::Text(key.environment.as_str().into()),
            ReconcileCommitBind::Text(row.lifecycle_state.as_str().into()),
            ReconcileCommitBind::Text(row.plan_interval.as_str().into()),
            ReconcileCommitBind::Text(row.product_identifier.clone()),
            ReconcileCommitBind::Text(key.provider_project_key.clone()),
            ReconcileCommitBind::Text(row.id.clone()),
            date_bind(row.provider_updated_at_ms)?,
            date_bind(row.refunded_at_ms)?,
            date_bind(row.revoked_at_ms)?,
            date_bind(row.starts_at_ms)?,
            ReconcileCommitBind::Text(row.store.as_str().into()),
            ReconcileCommitBind::Boolean(row.will_renew),
            ReconcileCommitBind::DateMillis(model_time),
            ReconcileCommitBind::DateMillis(model_time),
        ];
        // append placeholders in the exact model attribute order
        for (value_index, value) in values.into_iter().enumerate() {
            // separate tuple placeholders
            if value_index > 0 {
                sql.push(',');
            }
            binds.push(value);
            write!(sql, "${}", binds.len()).expect("String writes");
        }
        sql.push(')');
    }
    sql.push_str(
        r#" RETURNING "billingIssueAt","currentPeriodEndsAt","customerId","environment","lifecycleState","planInterval","productIdentifier","providerProjectKey","providerSubscriptionId","providerUpdatedAt","refundedAt","revokedAt","startsAt","store","willRenew","createdAt","updatedAt";"#,
    );
    Ok(ReconcileCommitStatement { sql, binds })
}

/// Compare only the entitlement fields used by the actual revision guard.
fn entitlement_changed(
    existing: Option<&ReconcileCommitEntitlement>,
    next: &ReconcileEntitlementProjection,
) -> Result<bool, ReconcileProjectionError> {
    // validate the stored Date before reproducing toISOString equality
    if let Some(value) = existing.and_then(|row| row.active_until_ms) {
        valid_date(value)?;
    }
    Ok(existing.is_none_or(|row| {
        row.access_state != next.access_state
            || row.active_until_ms != next.active_until_ms
            || row.lifecycle_state != next.lifecycle_state
            || row.primary_store != next.primary_store
            || row.source_count != next.source_count
    }))
}

/// Build the always-issued entitlement upsert with one independently sampled model time.
fn entitlement_statement(
    key: &ReconcileLeaseKey,
    lease: &ReconcileLease,
    projection: &ReconcileEntitlementProjection,
    now: i64,
    model_time: i64,
) -> Result<ReconcileCommitStatement, ReconcileProjectionError> {
    let now = valid_date(now)?;
    let model_time = valid_date(model_time)?;
    Ok(ReconcileCommitStatement {
        sql: UPSERT_ENTITLEMENT_SQL.into(),
        binds: vec![
            ReconcileCommitBind::Text(projection.access_state.as_str().into()),
            date_bind(projection.active_until_ms)?,
            ReconcileCommitBind::Text(key.customer_id.clone()),
            ReconcileCommitBind::Text(SUPPORTER_ENTITLEMENT_IDENTIFIER.into()),
            ReconcileCommitBind::Text(key.environment.as_str().into()),
            ReconcileCommitBind::DateMillis(now),
            ReconcileCommitBind::DateMillis(now),
            ReconcileCommitBind::Text(projection.lifecycle_state.as_str().into()),
            projection
                .primary_store
                .map_or(ReconcileCommitBind::Null, |store| {
                    ReconcileCommitBind::Text(store.as_str().into())
                }),
            ReconcileCommitBind::Text(key.provider_project_key.clone()),
            ReconcileCommitBind::Bigint(lease.generation),
            ReconcileCommitBind::Integer(projection.source_count as i64),
            ReconcileCommitBind::DateMillis(model_time),
            ReconcileCommitBind::DateMillis(model_time),
        ],
    })
}

/// Reproduce Sequelize's dirty-field omission for work completion.
fn completion_statement(
    key: &ReconcileLeaseKey,
    lease: &ReconcileLease,
    work: &ReconcileCommitWork,
    now: i64,
    model_time: i64,
) -> Result<ReconcileCommitStatement, ReconcileProjectionError> {
    let now = valid_date(now)?;
    let model_time = valid_date(model_time)?;
    // later requested work remains pending after this generation completes
    let state = if work.requested_generation > lease.generation {
        "pending"
    } else {
        "idle"
    };
    let mut sql = String::from(r#"UPDATE "SupporterReconcileWorks" SET "#);
    let mut binds = Vec::new();
    // append one source-ordered dirty field
    let mut field = |name: &str, value: ReconcileCommitBind| {
        // separate assigned fields
        if !binds.is_empty() {
            sql.push(',');
        }
        binds.push(value);
        write!(sql, r#""{name}"=${}"#, binds.len()).expect("String writes");
    };
    // preserve Sequelize's individual dirty checks
    if work.completed_at_ms != Some(now) {
        field("completedAt", ReconcileCommitBind::DateMillis(now));
    }
    // preserve precise BIGINT equality
    if work.completed_generation != lease.generation {
        field(
            "completedGeneration",
            ReconcileCommitBind::Bigint(lease.generation),
        );
    }
    // clear only a present error
    if work.error_code.is_some() {
        field("errorCode", ReconcileCommitBind::Null);
    }
    // clear only a present expiry
    if work.lease_expires_at_ms.is_some() {
        field("leaseExpiresAt", ReconcileCommitBind::Null);
    }
    // the successful fence always clears its matching token
    if work.lease_token.is_some() {
        field("leaseToken", ReconcileCommitBind::Null);
    }
    // choose pending only for a later requested generation
    if work.state != state {
        field("state", ReconcileCommitBind::Text(state.into()));
    }
    field("updatedAt", ReconcileCommitBind::DateMillis(model_time));
    let first = binds.len() + 1;
    write!(
        sql,
        r#" WHERE "customerId" = ${first} AND "environment" = ${} AND "providerProjectKey" = ${}"#,
        first + 1,
        first + 2
    )
    .expect("String writes");
    binds.extend(scope_binds(key));
    Ok(ReconcileCommitStatement { sql, binds })
}

/// Apply the complete fenced callback without settling its transaction.
async fn commit_callback<T: SupporterReconcileCommitTransaction>(
    transaction: &mut T,
    key: &ReconcileLeaseKey,
    lease: &ReconcileLease,
    subscriptions: &[ReconcileSubscription],
) -> Result<bool, ReconcileCommitCallbackError<T::Error>> {
    let customer = transaction
        .lock_customer(LOCK_CUSTOMER_SQL, &key.customer_id)
        .await
        .map_err(ReconcileCommitCallbackError::CustomerLock)?;
    let work = transaction
        .lock_work(LOCK_WORK_SQL, key)
        .await
        .map_err(ReconcileCommitCallbackError::WorkLock)?;
    // both rows and the exact lease fence are required before source reads
    let (Some(customer), Some(work)) = (customer, work) else {
        return Ok(false);
    };
    // stale runners commit their read-only locks rather than reporting failure
    if work.lease_token.as_deref() != Some(&lease.lease_token)
        || work.claimed_generation != lease.generation
    {
        return Ok(false);
    }
    let existing = transaction
        .lock_subscriptions(LOCK_SUBSCRIPTIONS_SQL, key)
        .await
        .map_err(ReconcileCommitCallbackError::SourcesLock)?;
    let next = subscriptions
        .iter()
        .map(ReconcileSubscription::stored)
        .collect::<Vec<_>>();
    let projection_changed = projection_changed(&existing, &next, |left, right| {
        transaction.locale_compare(left, right)
    })
    .map_err(ReconcileCommitCallbackError::Projection)?;
    transaction
        .execute(ReconcileCommitStatement {
            sql: DELETE_SUBSCRIPTIONS_SQL.into(),
            binds: scope_binds(key),
        })
        .await
        .map_err(ReconcileCommitCallbackError::Delete)?;
    // empty snapshots skip bulkCreate and its model clock
    if !subscriptions.is_empty() {
        let model_time = transaction.model_timestamp_millis();
        // the migration adds row constraints and no custom subscription trigger, so ordered chunks retain the ignored RETURNING result and one atomic transaction while avoiding the protocol limit
        for rows in subscriptions.chunks(MAX_SUBSCRIPTIONS_PER_INSERT) {
            let statement = bulk_statement(key, rows, model_time)
                .map_err(ReconcileCommitCallbackError::Projection)?;
            transaction
                .execute(statement)
                .await
                .map_err(ReconcileCommitCallbackError::Bulk)?;
        }
    }
    let now = transaction.source_now_millis();
    let entitlement_projection = entitlement_projection(subscriptions, now)
        .map_err(ReconcileCommitCallbackError::Projection)?;
    let existing_entitlement = transaction
        .lock_entitlement(LOCK_ENTITLEMENT_SQL, key, SUPPORTER_ENTITLEMENT_IDENTIFIER)
        .await
        .map_err(ReconcileCommitCallbackError::EntitlementLock)?;
    let entitlement_changed =
        entitlement_changed(existing_entitlement.as_ref(), &entitlement_projection)
            .map_err(ReconcileCommitCallbackError::Projection)?;
    let model_time = transaction.model_timestamp_millis();
    let statement = entitlement_statement(key, lease, &entitlement_projection, now, model_time)
        .map_err(ReconcileCommitCallbackError::Projection)?;
    transaction
        .execute(statement)
        .await
        .map_err(ReconcileCommitCallbackError::Upsert)?;
    // revision changes only for the compared source or entitlement projection
    if projection_changed || entitlement_changed {
        let generation = customer
            .runtime_projection_generation
            .checked_add(1)
            .ok_or(ReconcileCommitCallbackError::RevisionExhausted)?;
        let model_time = transaction.model_timestamp_millis();
        let model_time =
            valid_date(model_time).map_err(ReconcileCommitCallbackError::Projection)?;
        let statement = ReconcileCommitStatement {
            sql: UPDATE_CUSTOMER_REVISION_SQL.into(),
            binds: vec![
                ReconcileCommitBind::Bigint(generation),
                ReconcileCommitBind::DateMillis(model_time),
                ReconcileCommitBind::Text(key.customer_id.clone()),
            ],
        };
        transaction
            .execute(statement)
            .await
            .map_err(ReconcileCommitCallbackError::Revision)?;
    }
    let model_time = transaction.model_timestamp_millis();
    let statement = completion_statement(key, lease, &work, now, model_time)
        .map_err(ReconcileCommitCallbackError::Projection)?;
    transaction
        .execute(statement)
        .await
        .map_err(ReconcileCommitCallbackError::Complete)?;
    Ok(true)
}

/// Run one fenced commit transaction with explicit ambiguous-terminal handling.
pub async fn commit_supporter_reconcile<T: SupporterReconcileCommitStore>(
    store: &mut T,
    key: &ReconcileLeaseKey,
    lease: &ReconcileLease,
    subscriptions: &[ReconcileSubscription],
) -> Result<bool, ReconcileCommitError<T::Error>> {
    let mut transaction = store
        .begin_commit()
        .await
        .map_err(ReconcileCommitError::Begin)?;
    let result = commit_callback(&mut transaction, key, lease, subscriptions).await;
    // callback failures roll back once and retain rollback terminal evidence
    let value = match result {
        Ok(value) => value,
        Err(cause) => {
            let rollback = match transaction.rollback().await {
                Ok(()) => ReconcileCommitRollback::Complete,
                Err(error) => ReconcileCommitRollback::Failed {
                    error,
                    retirement: transaction.discard_failed_rollback().await,
                },
            };
            return Err(ReconcileCommitError::Callback { cause, rollback });
        }
    };
    // a failed commit is ambiguous and must never be replayed
    if let Err(error) = transaction.commit().await {
        let retirement = transaction.discard_failed_commit().await;
        return Err(ReconcileCommitError::Commit { error, retirement });
    }
    Ok(value)
}

/// Retain the terminal commit result independently of its request observer.
pub trait SupporterReconcileCommitTerminal<E>: Send {
    /// Observe only the local terminal state.
    fn retain_terminal(&mut self, result: &Result<bool, ReconcileCommitError<E>>);
}

/// Own the commit task until terminal instead of tying it to a response future.
pub trait SupporterReconcileCommitTaskOwner {
    type Store: SupporterReconcileCommitStore + 'static;
    type Terminal: SupporterReconcileCommitTerminal<<Self::Store as SupporterReconcileCommitStore>::Error>
        + 'static;
    type Receipt: Future<
            Output = Result<
                bool,
                ReconcileCommitError<<Self::Store as SupporterReconcileCommitStore>::Error>,
            >,
        > + Send;

    /// Obtain the retained store without performing effects.
    fn store(&self) -> Self::Store;

    /// Reserve one terminal sink for the exact scope.
    fn terminal(&self, key: &ReconcileLeaseKey) -> Self::Terminal;

    /// Start retained work and expose only its observer receipt.
    fn issue(
        &self,
        operation: impl Future<
            Output = Result<
                bool,
                ReconcileCommitError<<Self::Store as SupporterReconcileCommitStore>::Error>,
            >,
        > + Send
        + 'static,
    ) -> Self::Receipt;
}

/// Transfer one verified snapshot into runtime-owned commit custody.
pub fn start_supporter_reconcile_commit<O: SupporterReconcileCommitTaskOwner>(
    owner: &O,
    key: ReconcileLeaseKey,
    lease: ReconcileLease,
    subscriptions: Vec<ReconcileSubscription>,
) -> O::Receipt {
    let mut store = owner.store();
    let mut terminal = owner.terminal(&key);
    owner.issue(async move {
        let result = commit_supporter_reconcile(&mut store, &key, &lease, &subscriptions).await;
        terminal.retain_terminal(&result);
        result
    })
}

#[cfg(test)]
#[path = "supporter_reconcile_commit_tests.rs"]
mod tests;
