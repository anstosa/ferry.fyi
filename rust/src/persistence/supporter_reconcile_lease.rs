//! Actual supporter reconcile lease admission, failure fencing and run sequencing.

use crate::contract::generated_supporter::SupporterEnvironment;
use std::future::Future;

pub const LEASE_MILLIS: i64 = 60_000;
pub const RETRY_MILLIS: i64 = 30_000;
/// Read the complete source model row on the caller-owned transaction.
pub const LOCK_WORK_SQL: &str = r#"SELECT "attemptCount", "claimedGeneration", "completedAt", "completedGeneration", "customerId", "environment", "errorCode", "leaseExpiresAt", "leaseToken", "nextAttemptAt", "providerProjectKey", "requestedAt", "requestedGeneration", "startedAt", "state", "createdAt", "updatedAt" FROM "SupporterReconcileWorks" AS "SupporterReconcileWork" WHERE "SupporterReconcileWork"."customerId" = $1 AND "SupporterReconcileWork"."environment" = $2 AND "SupporterReconcileWork"."providerProjectKey" = $3 FOR UPDATE;"#;
/// Clear only the failed runner's lease; an intervening claimant is never overwritten.
pub const FAIL_WORK_SQL: &str = r#"UPDATE "SupporterReconcileWorks" SET "errorCode"=$1,"leaseExpiresAt"=$2,"leaseToken"=$3,"nextAttemptAt"=$4,"state"=$5,"updatedAt"=$6 WHERE "customerId" = $7 AND "environment" = $8 AND "leaseToken" = $9 AND "providerProjectKey" = $10"#;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileLeaseKey {
    pub customer_id: String,
    pub environment: SupporterEnvironment,
    pub provider_project_key: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileLeaseRow {
    pub attempt_count: i32,
    pub claimed_generation: i64,
    pub completed_generation: i64,
    pub requested_generation: i64,
    pub lease_expires_at_ms: Option<i64>,
    pub lease_token: Option<String>,
    pub started_at_ms: Option<i64>,
    pub state: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileLease {
    pub generation: i64,
    pub lease_token: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LeaseBind {
    Integer(i64),
    Bigint(i64),
    DateMillis(i64),
    Text(String),
    Null,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LeaseUpdate {
    pub sql: String,
    pub binds: Vec<LeaseBind>,
}

/// Retain one current scope and source transaction through settlement.
pub trait ReconcileLeaseTransaction: Send {
    type Error: Send;

    /// Lock the exact requested composite key.
    fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        key: &'a ReconcileLeaseKey,
    ) -> impl Future<Output = Result<Option<ReconcileLeaseRow>, Self::Error>> + Send + 'a;

    /// Sample the source clock after completing the row read, even for a missing row.
    fn now_millis(&mut self) -> i64;

    /// Produce the held source random UUID v4 only when a claim succeeds the guard.
    fn random_uuid_v4(&mut self) -> Result<String, Self::Error>;

    /// Sample Sequelize model-managed time for the dirty update.
    fn model_timestamp_millis(&mut self) -> i64;

    /// Update only the locked source model's actual dirty fields.
    fn update_work(
        &mut self,
        update: LeaseUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Commit exactly once.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
    /// Retire the connection after ambiguous commit.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
    /// Roll back a failed callback.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
    /// Retire the connection after failed rollback.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

#[derive(Debug, PartialEq)]
pub enum LeaseCallbackError<E> {
    Lock(E),
    Random(E),
    InvalidDate,
    Update(E),
}

#[derive(Debug, PartialEq)]
pub enum LeaseRollback<E> {
    Complete,
    Failed { error: E, retirement: Result<(), E> },
}

#[derive(Debug, PartialEq)]
pub enum LeaseClaimError<E> {
    Begin(E),
    Callback {
        cause: LeaseCallbackError<E>,
        rollback: LeaseRollback<E>,
    },
    Commit {
        error: E,
        retirement: Result<(), E>,
    },
}

pub trait ReconcileLeaseStore: Send {
    type Error: Send;
    type Transaction: ReconcileLeaseTransaction<Error = Self::Error>;
    /// Open one source transaction, retiring failed begin state.
    fn begin_lease(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;
    /// Sample source Date.now for fixed retry.
    fn failure_now_millis(&mut self) -> i64;
    /// Sample the bulk-update model timestamp independently of source Date.now.
    fn failure_model_timestamp_millis(&mut self) -> i64;
    /// Run the exact scoped standalone bulk update and preserve its outcome.
    fn fail_work(
        &mut self,
        sql: &'static str,
        binds: Vec<LeaseBind>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Format closed dirty columns; all data remains bound.
fn claim_update(
    key: &ReconcileLeaseKey,
    row: &ReconcileLeaseRow,
    generation: i64,
    token: &str,
    now: i64,
    expires: i64,
    model_time: i64,
) -> LeaseUpdate {
    use std::fmt::Write;
    let mut sql = String::from(r#"UPDATE "SupporterReconcileWorks" SET "#);
    let mut binds = Vec::new();
    // append one source-ordered field and its typed value
    let mut field = |name: &str, value: LeaseBind| {
        // fixed fields are emitted in object insertion order
        if !binds.is_empty() {
            sql.push(',');
        }
        binds.push(value);
        write!(sql, r#""{name}"=${}"#, binds.len()).expect("String writes");
    };
    field(
        "attemptCount",
        LeaseBind::Integer(i64::from(row.attempt_count) + 1),
    );
    // retain Sequelize's unchanged-field omission, including already claimed generation
    if row.claimed_generation != generation {
        field("claimedGeneration", LeaseBind::Bigint(generation));
    }
    if row.lease_expires_at_ms != Some(expires) {
        field("leaseExpiresAt", LeaseBind::DateMillis(expires));
    }
    if row.lease_token.as_deref() != Some(token) {
        field("leaseToken", LeaseBind::Text(token.into()));
    }
    if row.started_at_ms != Some(now) {
        field("startedAt", LeaseBind::DateMillis(now));
    }
    if row.state != "running" {
        field("state", LeaseBind::Text("running".into()));
    }
    field("updatedAt", LeaseBind::DateMillis(model_time));
    let first = binds.len() + 1;
    write!(
        sql,
        r#" WHERE "customerId" = ${first} AND "environment" = ${} AND "providerProjectKey" = ${}"#,
        first + 1,
        first + 2
    )
    .expect("String writes");
    binds.extend([
        LeaseBind::Text(key.customer_id.clone()),
        LeaseBind::Text(key.environment.as_str().into()),
        LeaseBind::Text(key.provider_project_key.clone()),
    ]);
    LeaseUpdate { sql, binds }
}

/// Apply the source Date range and exact millisecond addition.
fn source_deadline(now: i64, delta: i64) -> Option<i64> {
    const MAX: i64 = 8_640_000_000_000_000;
    // the source Date must remain representable before its serialized bind
    if !(-MAX..=MAX).contains(&now) {
        return None;
    }
    now.checked_add(delta)
        .filter(|value| (-MAX..=MAX).contains(value))
}

/// Run the guarded source claim on a retained transaction.
async fn claim_callback<T: ReconcileLeaseTransaction>(
    tx: &mut T,
    key: &ReconcileLeaseKey,
) -> Result<Option<ReconcileLease>, LeaseCallbackError<T::Error>> {
    let row = tx
        .lock_work(LOCK_WORK_SQL, key)
        .await
        .map_err(LeaseCallbackError::Lock)?;
    let now = tx.now_millis();
    // the source always samples now before testing the missing/completed/active lease guard
    let Some(row) = row else {
        return Ok(None);
    };
    if row.completed_generation >= row.requested_generation
        || (row.state == "running" && row.lease_expires_at_ms.is_some_and(|until| until > now))
    {
        return Ok(None);
    }
    let lease_token = tx.random_uuid_v4().map_err(LeaseCallbackError::Random)?;
    let generation = row.requested_generation;
    let expires = source_deadline(now, LEASE_MILLIS).ok_or(LeaseCallbackError::InvalidDate)?;
    let model_time = tx.model_timestamp_millis();
    let update = claim_update(
        key,
        &row,
        generation,
        &lease_token,
        now,
        expires,
        model_time,
    );
    tx.update_work(update)
        .await
        .map_err(LeaseCallbackError::Update)?;
    Ok(Some(ReconcileLease {
        generation,
        lease_token,
    }))
}

/// Claim one lease and preserve transaction ambiguity independently of callback failure.
pub async fn claim_supporter_reconcile<T: ReconcileLeaseStore>(
    store: &mut T,
    key: &ReconcileLeaseKey,
) -> Result<Option<ReconcileLease>, LeaseClaimError<T::Error>> {
    let mut tx = store.begin_lease().await.map_err(LeaseClaimError::Begin)?;
    let result = match claim_callback(&mut tx, key).await {
        Ok(value) => value,
        Err(cause) => {
            let rollback = match tx.rollback().await {
                Ok(()) => LeaseRollback::Complete,
                Err(error) => LeaseRollback::Failed {
                    error,
                    retirement: tx.discard_failed_rollback().await,
                },
            };
            return Err(LeaseClaimError::Callback { cause, rollback });
        }
    };
    // do not turn ambiguous commit into an automatic replay
    if let Err(error) = tx.commit().await {
        return Err(LeaseClaimError::Commit {
            error,
            retirement: tx.discard_failed_commit().await,
        });
    }
    Ok(result)
}

#[derive(Debug, PartialEq)]
pub enum LeaseFailureError<E> {
    InvalidDate,
    Update(E),
}

/// Mark only the claimed runner's failed lease and schedule the original fixed retry.
pub async fn fail_supporter_reconcile<T: ReconcileLeaseStore>(
    store: &mut T,
    key: &ReconcileLeaseKey,
    lease: &ReconcileLease,
) -> Result<(), LeaseFailureError<T::Error>> {
    let now = store.failure_now_millis();
    let next = source_deadline(now, RETRY_MILLIS).ok_or(LeaseFailureError::InvalidDate)?;
    let model_time = store.failure_model_timestamp_millis();
    store
        .fail_work(
            FAIL_WORK_SQL,
            vec![
                LeaseBind::Text("provider_unavailable".into()),
                LeaseBind::Null,
                LeaseBind::Null,
                LeaseBind::DateMillis(next),
                LeaseBind::Text("failed".into()),
                LeaseBind::DateMillis(model_time),
                LeaseBind::Text(key.customer_id.clone()),
                LeaseBind::Text(key.environment.as_str().into()),
                LeaseBind::Text(lease.lease_token.clone()),
                LeaseBind::Text(key.provider_project_key.clone()),
            ],
        )
        .await
        .map_err(LeaseFailureError::Update)
}

/// The physical provider and fenced commit are separate held source owners.
pub trait ReconcileRunStore: ReconcileLeaseStore {
    type Subscriptions: Send;
    /// List subscriptions for the admitted customer and environment (not project override).
    fn list_subscriptions<'a>(
        &'a mut self,
        customer: &'a str,
        environment: SupporterEnvironment,
    ) -> impl Future<Output = Result<Self::Subscriptions, Self::Error>> + Send + 'a;
    /// Commit only the selected scope and exact admitted lease.
    fn commit_projection<'a>(
        &'a mut self,
        key: &'a ReconcileLeaseKey,
        lease: &'a ReconcileLease,
        subscriptions: Self::Subscriptions,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a;
}

#[derive(Debug, PartialEq)]
pub enum ReconcileRunCause<E> {
    Provider(E),
    Commit(E),
}
#[derive(Debug, PartialEq)]
pub enum ReconcileRunError<E> {
    Claim(LeaseClaimError<E>),
    Run(ReconcileRunCause<E>),
    /// source failure update supersedes the original throw; retain both for audit
    Failure {
        cause: ReconcileRunCause<E>,
        failure: LeaseFailureError<E>,
    },
}

/// Run the source provider/commit boundary once, recording failure only after a successful claim.
pub async fn run_supporter_reconcile<T: ReconcileRunStore>(
    store: &mut T,
    key: &ReconcileLeaseKey,
) -> Result<bool, ReconcileRunError<T::Error>> {
    let Some(lease) = claim_supporter_reconcile(store, key)
        .await
        .map_err(ReconcileRunError::Claim)?
    else {
        return Ok(false);
    };
    let result = match store
        .list_subscriptions(&key.customer_id, key.environment)
        .await
    {
        Ok(subscriptions) => store
            .commit_projection(key, &lease, subscriptions)
            .await
            .map_err(ReconcileRunCause::Commit),
        Err(error) => Err(ReconcileRunCause::Provider(error)),
    };
    match result {
        Ok(value) => Ok(value),
        Err(cause) => match fail_supporter_reconcile(store, key, &lease).await {
            Ok(()) => Err(ReconcileRunError::Run(cause)),
            Err(failure) => Err(ReconcileRunError::Failure { cause, failure }),
        },
    }
}

/// Retain the terminal result even after the originating response disappears.
pub trait ReconcileRunTerminal<E>: Send {
    /// Publish commit, failure, or uncertainty before releasing the admitted task.
    fn retain_terminal(&mut self, result: &Result<bool, ReconcileRunError<E>>);
}

pub trait ReconcileRunTaskOwner {
    type Store: ReconcileRunStore + 'static;
    type Terminal: ReconcileRunTerminal<<Self::Store as ReconcileLeaseStore>::Error> + 'static;
    type Receipt: Future<
            Output = Result<bool, ReconcileRunError<<Self::Store as ReconcileLeaseStore>::Error>>,
        > + Send;

    /// Acquire one held store without starting a provider call.
    fn store(&self) -> Self::Store;
    /// Reserve independent terminal custody.
    fn terminal(&self, key: &ReconcileLeaseKey) -> Self::Terminal;
    /// Keep the admitted operation alive until terminal, even after observer drop.
    fn issue(
        &self,
        operation: impl Future<
            Output = Result<bool, ReconcileRunError<<Self::Store as ReconcileLeaseStore>::Error>>,
        > + Send
        + 'static,
    ) -> Self::Receipt;
}

/// Transfer one requested reconcile operation into independent task custody.
pub fn start_supporter_reconcile_run<O: ReconcileRunTaskOwner>(
    owner: &O,
    key: ReconcileLeaseKey,
) -> O::Receipt {
    let mut store = owner.store();
    let mut terminal = owner.terminal(&key);
    owner.issue(async move {
        let result = run_supporter_reconcile(&mut store, &key).await;
        terminal.retain_terminal(&result);
        result
    })
}

#[cfg(test)]
#[path = "supporter_reconcile_lease_tests.rs"]
mod tests;
