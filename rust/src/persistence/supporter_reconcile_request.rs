//! Exact durable supporter reconcile request coordination with retained transaction custody.

use std::future::Future;

use crate::contract::generated_supporter::SupporterEnvironment;

/// Prepared equivalent of Sequelize's initial composite `findOrCreate` read.
pub const SUPPORTER_RECONCILE_FIND_SQL: &str = r#"SELECT "attemptCount", "claimedGeneration", "completedAt", "completedGeneration", "customerId", "environment", "errorCode", "leaseExpiresAt", "leaseToken", "nextAttemptAt", "providerProjectKey", "requestedAt", "requestedGeneration", "startedAt", "state", "createdAt", "updatedAt" FROM "SupporterReconcileWorks" AS "SupporterReconcileWork" WHERE "SupporterReconcileWork"."customerId" = $1 AND "SupporterReconcileWork"."environment" = $2 AND "SupporterReconcileWork"."providerProjectKey" = $3;"#;
/// Conflict-safe prepared equivalent of Sequelize's composite create attempt.
pub const SUPPORTER_RECONCILE_INSERT_SQL: &str = r#"INSERT INTO "SupporterReconcileWorks" ("attemptCount","claimedGeneration","completedGeneration","customerId","environment","nextAttemptAt","providerProjectKey","requestedGeneration","state","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) ON CONFLICT ("customerId","providerProjectKey","environment") DO NOTHING;"#;
/// Exact locked composite read after the source `findOrCreate` completes.
pub const SUPPORTER_RECONCILE_LOCK_SQL: &str = r#"SELECT "attemptCount", "claimedGeneration", "completedAt", "completedGeneration", "customerId", "environment", "errorCode", "leaseExpiresAt", "leaseToken", "nextAttemptAt", "providerProjectKey", "requestedAt", "requestedGeneration", "startedAt", "state", "createdAt", "updatedAt" FROM "SupporterReconcileWorks" AS "SupporterReconcileWork" WHERE "SupporterReconcileWork"."customerId" = $1 AND "SupporterReconcileWork"."environment" = $2 AND "SupporterReconcileWork"."providerProjectKey" = $3 FOR UPDATE;"#;

/// Source states admitted by the database constraint.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterReconcileState {
    Idle,
    Pending,
    Running,
    Failed,
}

impl SupporterReconcileState {
    /// Return the canonical database literal.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Failed => "failed",
        }
    }
}

/// Composite request scope shared by every statement in one transaction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterReconcileScope {
    pub customer_id: String,
    pub environment: SupporterEnvironment,
    pub provider_project_key: String,
}

/// Source defaults supplied to `findOrCreate` before its model timestamps exist.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterReconcileCreateBind {
    pub customer_id: String,
    pub environment: SupporterEnvironment,
    pub next_attempt_at_millis: i64,
    pub provider_project_key: String,
}

/// Locked fields required to reproduce source lease and Sequelize dirty tracking.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterReconcileWork {
    pub customer_id: String,
    pub environment: SupporterEnvironment,
    pub error_code: Option<String>,
    pub lease_expires_at_millis: Option<i64>,
    pub next_attempt_at_millis: i64,
    pub provider_project_key: String,
    pub requested_at_millis: Option<i64>,
    pub requested_generation: i64,
    pub state: SupporterReconcileState,
}

/// One typed PostgreSQL bind retained in exact statement order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SupporterReconcileBind {
    BigInt(i64),
    NullableText(Option<String>),
    Text(String),
    TimestampMillis(i64),
}

/// One dynamic Sequelize-compatible dirty-field update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterReconcileUpdate {
    pub sql: String,
    pub binds: Vec<SupporterReconcileBind>,
}

/// Preserve the source distinction between discovery, insertion, and a unique race.
#[derive(Debug, PartialEq)]
pub enum SupporterReconcileFindOrCreate<E> {
    Found,
    Inserted,
    KeyConflict(E),
}

/// Transaction effects used by caller-owned and managed request paths.
pub trait SupporterReconcileRequestTransaction: Send {
    type Error: Send;

    /// Preserve `findOrCreate`, including its internal model timestamp and unique-race recovery.
    fn find_or_create(
        &mut self,
        find_sql: &'static str,
        insert_sql: &'static str,
        bind: SupporterReconcileCreateBind,
    ) -> impl Future<Output = Result<SupporterReconcileFindOrCreate<Self::Error>, Self::Error>> + Send;

    /// Repeat the unlocked composite read after a unique conflict in caller scope.
    fn read_after_key_conflict<'a>(
        &'a mut self,
        sql: &'static str,
        scope: &'a SupporterReconcileScope,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a;

    /// Lock the exact composite work row after creation or discovery.
    fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        scope: &'a SupporterReconcileScope,
    ) -> impl Future<Output = Result<Option<SupporterReconcileWork>, Self::Error>> + Send + 'a;

    /// Sample one explicit source `new Date()` at its original call site.
    fn source_now_millis(&mut self) -> i64;

    /// Sample the Sequelize `updatedAt` timestamp after all explicit dates.
    fn model_timestamp_millis(&mut self) -> i64;

    /// Apply the exact dirty fields and typed binds without replay.
    fn update_work(
        &mut self,
        update: SupporterReconcileUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Commit one managed callback result.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Retire ambiguous state after a failed commit without blind rollback.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Roll back one callback failure before commit.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Retire unusable state after rollback itself fails.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Owner for one non-retrying managed transaction.
pub trait SupporterReconcileRequestDatabase: Send {
    type Error: Send;
    type Transaction: SupporterReconcileRequestTransaction<Error = Self::Error>;

    /// Begin exactly one transaction.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// Retire state associated with a failed begin.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Name the source operation that failed before transaction cleanup.
#[derive(Debug, PartialEq)]
pub enum SupporterReconcileRequestFailure<E> {
    Begin(E),
    FindOrCreate(E),
    ConflictRecovery(E),
    WorkRead(E),
    WorkUnavailable,
    IncoherentWork,
    GenerationOverflow,
    Update(E),
    Commit(E),
}

/// Retain the certain or uncertain terminal reached by a managed transaction.
#[derive(Debug, PartialEq)]
pub enum SupporterReconcileRequestTerminal<E> {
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

/// Preserve both the triggering failure and terminal custody evidence.
#[derive(Debug, PartialEq)]
pub struct SupporterReconcileRequestError<E> {
    pub failure: SupporterReconcileRequestFailure<E>,
    pub terminal: SupporterReconcileRequestTerminal<E>,
}

/// Append one changed update column and its typed bind.
fn push_changed(
    columns: &mut Vec<&'static str>,
    binds: &mut Vec<SupporterReconcileBind>,
    column: &'static str,
    bind: SupporterReconcileBind,
) {
    columns.push(column);
    binds.push(bind);
}

/// Reproduce Sequelize instance dirty tracking and composite primary-key order.
fn build_update(
    work: &SupporterReconcileWork,
    next_attempt_at_millis: i64,
    requested_at_millis: i64,
    requested_generation: i64,
    next_state: SupporterReconcileState,
    model_timestamp_millis: i64,
) -> SupporterReconcileUpdate {
    let mut columns = Vec::with_capacity(6);
    let mut binds = Vec::with_capacity(9);
    // null assignment is dirty only when the locked row has an error
    if work.error_code.is_some() {
        push_changed(
            &mut columns,
            &mut binds,
            "\"errorCode\"",
            SupporterReconcileBind::NullableText(None),
        );
    }
    // date equality suppresses a redundant Sequelize field
    if work.next_attempt_at_millis != next_attempt_at_millis {
        push_changed(
            &mut columns,
            &mut binds,
            "\"nextAttemptAt\"",
            SupporterReconcileBind::TimestampMillis(next_attempt_at_millis),
        );
    }
    // nullable date equality follows Sequelize DATE semantics
    if work.requested_at_millis != Some(requested_at_millis) {
        push_changed(
            &mut columns,
            &mut binds,
            "\"requestedAt\"",
            SupporterReconcileBind::TimestampMillis(requested_at_millis),
        );
    }
    push_changed(
        &mut columns,
        &mut binds,
        "\"requestedGeneration\"",
        SupporterReconcileBind::BigInt(requested_generation),
    );
    // preserve an active running state without marking it dirty
    if work.state != next_state {
        push_changed(
            &mut columns,
            &mut binds,
            "\"state\"",
            SupporterReconcileBind::Text(next_state.as_str().to_owned()),
        );
    }
    push_changed(
        &mut columns,
        &mut binds,
        "\"updatedAt\"",
        SupporterReconcileBind::TimestampMillis(model_timestamp_millis),
    );
    let assignments = columns
        .iter()
        .enumerate()
        .map(|(index, column)| format!("{column}=${}", index + 1))
        .collect::<Vec<_>>()
        .join(",");
    let first_key = binds.len() + 1;
    binds.extend([
        SupporterReconcileBind::Text(work.customer_id.clone()),
        SupporterReconcileBind::Text(work.environment.as_str().to_owned()),
        SupporterReconcileBind::Text(work.provider_project_key.clone()),
    ]);
    SupporterReconcileUpdate {
        sql: format!(
            "UPDATE \"SupporterReconcileWorks\" SET {assignments} WHERE \"customerId\" = ${first_key} AND \"environment\" = ${} AND \"providerProjectKey\" = ${}",
            first_key + 1,
            first_key + 2
        ),
        binds,
    }
}

/// Execute the source callback body inside a caller-owned transaction.
pub async fn request_supporter_reconcile_in_transaction<T: SupporterReconcileRequestTransaction>(
    transaction: &mut T,
    scope: &SupporterReconcileScope,
) -> Result<String, SupporterReconcileRequestFailure<T::Error>> {
    let default_next_attempt_at_millis = transaction.source_now_millis();
    let find_or_create = transaction
        .find_or_create(
            SUPPORTER_RECONCILE_FIND_SQL,
            SUPPORTER_RECONCILE_INSERT_SQL,
            SupporterReconcileCreateBind {
                customer_id: scope.customer_id.clone(),
                environment: scope.environment,
                next_attempt_at_millis: default_next_attempt_at_millis,
                provider_project_key: scope.provider_project_key.clone(),
            },
        )
        .await
        .map_err(SupporterReconcileRequestFailure::FindOrCreate)?;
    // source findorcreate repeats its unlocked read after a unique insert race
    if let SupporterReconcileFindOrCreate::KeyConflict(conflict) = find_or_create {
        let recovered = transaction
            .read_after_key_conflict(SUPPORTER_RECONCILE_FIND_SQL, scope)
            .await
            .map_err(SupporterReconcileRequestFailure::ConflictRecovery)?;
        // preserve the original unique conflict when its recovery read is absent
        if !recovered {
            return Err(SupporterReconcileRequestFailure::FindOrCreate(conflict));
        }
    }
    let work = transaction
        .lock_work(SUPPORTER_RECONCILE_LOCK_SQL, scope)
        .await
        .map_err(SupporterReconcileRequestFailure::WorkRead)?
        .ok_or(SupporterReconcileRequestFailure::WorkUnavailable)?;
    // fail closed if a physical adapter returns another composite row
    if work.customer_id != scope.customer_id
        || work.environment != scope.environment
        || work.provider_project_key != scope.provider_project_key
        || work.requested_generation < 0
    {
        return Err(SupporterReconcileRequestFailure::IncoherentWork);
    }
    let requested_generation = work
        .requested_generation
        .checked_add(1)
        .ok_or(SupporterReconcileRequestFailure::GenerationOverflow)?;
    // the source samples its lease clock only after both short-circuit guards pass
    let lease_is_active = if work.state == SupporterReconcileState::Running {
        match work.lease_expires_at_millis {
            Some(lease_expires_at_millis) => {
                lease_expires_at_millis > transaction.source_now_millis()
            }
            None => false,
        }
    } else {
        false
    };
    let next_attempt_at_millis = transaction.source_now_millis();
    let requested_at_millis = transaction.source_now_millis();
    let model_timestamp_millis = transaction.model_timestamp_millis();
    let next_state = if lease_is_active {
        SupporterReconcileState::Running
    } else {
        SupporterReconcileState::Pending
    };
    let update = build_update(
        &work,
        next_attempt_at_millis,
        requested_at_millis,
        requested_generation,
        next_state,
        model_timestamp_millis,
    );
    transaction
        .update_work(update)
        .await
        .map_err(SupporterReconcileRequestFailure::Update)?;
    Ok(requested_generation.to_string())
}

/// Run one managed source request with no automatic transaction replay.
pub async fn request_supporter_reconcile<D: SupporterReconcileRequestDatabase>(
    database: &mut D,
    scope: &SupporterReconcileScope,
) -> Result<String, SupporterReconcileRequestError<D::Error>> {
    // retain failed-begin retirement without starting another transaction
    let mut transaction = match database.begin().await {
        Ok(transaction) => transaction,
        Err(error) => {
            let retirement_error = database.discard_failed_begin().await.err();
            return Err(SupporterReconcileRequestError {
                failure: SupporterReconcileRequestFailure::Begin(error),
                terminal: SupporterReconcileRequestTerminal::StartFailed { retirement_error },
            });
        }
    };
    // every callback failure reaches rollback before becoming observable
    let generation = match request_supporter_reconcile_in_transaction(&mut transaction, scope).await
    {
        Ok(generation) => generation,
        Err(failure) => {
            // preserve rollback uncertainty and retire unusable state
            let terminal = match transaction.rollback().await {
                Ok(()) => SupporterReconcileRequestTerminal::RolledBack,
                Err(rollback_error) => {
                    let retirement_error = transaction.discard_failed_rollback().await.err();
                    SupporterReconcileRequestTerminal::RollbackUncertain {
                        rollback_error,
                        retirement_error,
                    }
                }
            };
            return Err(SupporterReconcileRequestError { failure, terminal });
        }
    };
    // a failed commit is ambiguous and must not be retried or rolled back
    if let Err(error) = transaction.commit().await {
        let retirement_error = transaction.discard_failed_commit().await.err();
        return Err(SupporterReconcileRequestError {
            failure: SupporterReconcileRequestFailure::Commit(error),
            terminal: SupporterReconcileRequestTerminal::CommitUncertain { retirement_error },
        });
    }
    Ok(generation)
}

/// Terminal evidence retained independently from the response observer.
pub trait SupporterReconcileRequestTerminalSink<E>: Send + 'static {
    /// Publish the complete result before resolving the observer.
    fn retain_terminal(&mut self, result: &Result<String, SupporterReconcileRequestError<E>>);
}

/// Runtime custody for one managed reconcile request.
pub trait SupporterReconcileRequestTaskOwner: Sync {
    type Database: SupporterReconcileRequestDatabase + 'static;
    type Receipt: Future<
            Output = Result<
                String,
                SupporterReconcileRequestError<
                    <Self::Database as SupporterReconcileRequestDatabase>::Error,
                >,
            >,
        > + Send;
    type TerminalSink: SupporterReconcileRequestTerminalSink<
        <Self::Database as SupporterReconcileRequestDatabase>::Error,
    >;

    /// Obtain one inert database capability before task admission.
    fn database(&self) -> Self::Database;

    /// Reserve terminal evidence for the exact composite scope.
    fn terminal_sink(&self, scope: &SupporterReconcileScope) -> Self::TerminalSink;

    /// Admit owned work before returning its observer.
    fn issue(
        &self,
        task: impl Future<
            Output = Result<
                String,
                SupporterReconcileRequestError<
                    <Self::Database as SupporterReconcileRequestDatabase>::Error,
                >,
            >,
        > + Send
        + 'static,
    ) -> Self::Receipt;
}

/// Transfer one complete managed request into retained runtime custody.
pub fn start_supporter_reconcile_request<O: SupporterReconcileRequestTaskOwner>(
    owner: &O,
    scope: SupporterReconcileScope,
) -> O::Receipt {
    let mut database = owner.database();
    let mut terminal = owner.terminal_sink(&scope);
    owner.issue(async move {
        let result = request_supporter_reconcile(&mut database, &scope).await;
        // retain terminal evidence before response observation
        terminal.retain_terminal(&result);
        result
    })
}

#[cfg(test)]
#[path = "supporter_reconcile_request_tests.rs"]
mod tests;
