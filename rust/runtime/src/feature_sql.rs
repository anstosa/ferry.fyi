//! Bind the existing feature SQL owner to physical PostgreSQL sessions.

use super::postgres::{Lease, Pool, ReadinessDatabase};
use ferry_application::{
    api::{
        feature_me::FeatureMeEffects,
        public_content_read::StartedPublicRead,
        public_feature_read::PublicFeatureReadEffects,
        public_features::{FeatureFlagName, FeatureFlagReadRequest, FeatureFlagRow},
    },
    persistence::{
        keyed_find_or_create::KeyedReadScope,
        public_feature_sql::{
            PublicFeatureCreateBind, PublicFeatureSqlEffects, PublicFeatureSqlError,
            PublicFeatureSqlTaskOwner, PublicFeatureSqlTransport,
        },
        supporter_runtime_read::ALLOWLIST_SQL,
    },
};
use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::{Semaphore, oneshot},
    task::JoinSet,
    time::{Instant, timeout, timeout_at},
};
use tokio_postgres::{Client, Row};

const OPERATION_LIMIT: Duration = Duration::from_millis(2500);
type FlagResult = Result<FeatureFlagRow, PublicFeatureSqlError<DatabaseError>>;

pub(super) struct Database {
    transactions: Pool,
    conflicts: Pool,
    allowlists: Pool,
    admission: Arc<Semaphore>,
    tasks: Mutex<JoinSet<()>>,
}

impl Database {
    /// Reserve independent capacity for the source's outside-transaction reread.
    pub(super) fn new(database: &ReadinessDatabase) -> Arc<Self> {
        Arc::new(Self {
            transactions: database.pool(2),
            conflicts: database.pool(2),
            allowlists: database.pool(2),
            admission: Arc::new(Semaphore::new(32)),
            tasks: Mutex::new(JoinSet::new()),
        })
    }

    /// Give a request only the exact public-feature effect surface.
    pub(super) fn effects(self: &Arc<Self>) -> PublicFeatureSqlEffects<Owner> {
        PublicFeatureSqlEffects::new(Owner(Arc::clone(self)))
    }

    /// Give the authenticated route its private allowlist-capable effect adapter.
    pub(super) fn feature_me_effects(self: &Arc<Self>) -> FeatureMeDatabase {
        FeatureMeDatabase(Arc::clone(self))
    }

    /// Drain admitted operations before closing both private pools.
    pub(super) async fn close(&self) {
        self.admission.close();
        let mut tasks = std::mem::take(&mut *self.tasks.lock().expect("feature tasks"));
        if timeout(OPERATION_LIMIT, async {
            while tasks.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            tasks.shutdown().await;
        }
        futures_util::future::join3(
            self.transactions.close(),
            self.conflicts.close(),
            self.allowlists.close(),
        )
        .await;
    }
}

/// Keep canonical flag reads distinct from private membership failures.
#[derive(Debug)]
pub(super) enum FeatureMeDatabaseError {
    Flag,
    Allowlist,
}

pub(super) struct FeatureMeDatabase(Arc<Database>);

impl FeatureMeEffects for FeatureMeDatabase {
    type Error = FeatureMeDatabaseError;

    /// Start the existing detached find-or-create owner for one canonical flag.
    fn read_flag(
        &self,
        request: FeatureFlagReadRequest,
    ) -> impl Future<Output = Result<FeatureFlagRow, Self::Error>> + Send {
        let mut effects = self.0.effects();
        async move {
            effects
                .start_public_flag(request)
                .settle()
                .await
                .map_err(|_| FeatureMeDatabaseError::Flag)
        }
    }

    /// Read the exact persisted subject membership after global policy evaluation.
    fn subject_allowlisted<'effect>(
        &'effect self,
        name: FeatureFlagName,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        async move {
            let deadline = Instant::now() + OPERATION_LIMIT;
            let lease = timeout_at(deadline, self.0.allowlists.checkout())
                .await
                .ok()
                .flatten()
                .ok_or(FeatureMeDatabaseError::Allowlist)?;
            let row = lease
                .bounded(
                    deadline,
                    lease
                        .client()
                        .query_opt(ALLOWLIST_SQL, &[&name.as_str(), &subject]),
                )
                .await
                .map_err(|_| FeatureMeDatabaseError::Allowlist)?;
            self.0.allowlists.release(lease);
            Ok(row.is_some())
        }
    }
}

pub(super) struct Owner(Arc<Database>);

#[derive(Debug)]
pub(super) struct DatabaseError;

pub(super) struct Started(oneshot::Receiver<FlagResult>);

impl StartedPublicRead for Started {
    type Output = FeatureFlagRow;
    type Error = PublicFeatureSqlError<DatabaseError>;

    /// Await a driver result without tying the database effect to HTTP lifetime.
    async fn settle(self) -> FlagResult {
        self.0
            .await
            .unwrap_or(Err(PublicFeatureSqlError::ExecutionUnavailable))
    }
}

impl PublicFeatureSqlTaskOwner for Owner {
    type Transport = Transport;
    type Read = Started;

    /// Share only the selected physical feature pools.
    fn transport(&mut self, _: FeatureFlagName) -> Transport {
        Transport(Arc::clone(&self.0))
    }

    /// Own every admitted operation even if another promise rejects first.
    fn issue(&mut self, operation: impl Future<Output = FlagResult> + Send + 'static) -> Started {
        let (sender, receiver) = oneshot::channel();
        // detached work is bounded even if clients repeatedly disconnect
        let Ok(permit) = Arc::clone(&self.0.admission).try_acquire_owned() else {
            let _ = sender.send(Err(PublicFeatureSqlError::ExecutionUnavailable));
            return Started(receiver);
        };
        let mut tasks = self.0.tasks.lock().expect("feature tasks");
        // completed background work never grows the retained task roster
        while tasks.try_join_next().is_some() {}
        tasks.spawn(async move {
            let _permit = permit;
            let result = timeout(OPERATION_LIMIT, operation)
                .await
                .unwrap_or(Err(PublicFeatureSqlError::ExecutionUnavailable));
            let _ = sender.send(result);
        });
        Started(receiver)
    }
}

pub(super) struct Transport(Arc<Database>);

pub(super) struct Transaction {
    lease: Lease,
    failed: bool,
}

impl PublicFeatureSqlTransport for Transport {
    type Error = DatabaseError;
    type Transaction = Transaction;

    /// Open a transaction on one retained, exclusively owned session.
    async fn begin_feature_flag(&mut self) -> Result<Transaction, DatabaseError> {
        let lease = self.0.transactions.checkout().await.ok_or(DatabaseError)?;
        lease
            .client()
            .batch_execute("BEGIN")
            .await
            .map_err(|_| DatabaseError)?;
        Ok(Transaction {
            lease,
            failed: false,
        })
    }

    /// Read from the transaction or an independently reserved conflict connection.
    async fn select_feature_flag<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Transaction>,
        sql: &'static str,
        request: FeatureFlagReadRequest,
    ) -> Result<Option<FeatureFlagRow>, DatabaseError> {
        match scope {
            KeyedReadScope::Inside(transaction) => {
                let result = select(transaction.lease.client(), sql, request.name).await;
                transaction.failed |= result.is_err();
                result
            }
            KeyedReadScope::Outside => {
                let lease = self.0.conflicts.checkout().await.ok_or(DatabaseError)?;
                let result = select(lease.client(), sql, request.name).await;
                // never add a partially observed outside read to the idle pool
                if result.is_ok() {
                    self.0.conflicts.release(lease);
                }
                result
            }
        }
    }

    /// Sample the model-managed creation clock only on the missing-row branch.
    fn sample_feature_flag_create_millis(&mut self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| elapsed.as_millis().try_into().ok())
            .unwrap_or(-1)
    }

    /// Use the existing named conflict and bound model defaults.
    async fn insert_feature_flag<'a>(
        &'a mut self,
        transaction: &'a mut Transaction,
        sql: &'static str,
        bind: PublicFeatureCreateBind,
    ) -> Result<Option<FeatureFlagRow>, DatabaseError> {
        let result = insert(transaction.lease.client(), sql, bind).await;
        transaction.failed |= result.is_err();
        result
    }

    /// Observe the existing finally-commit semantics and retire failed leases.
    async fn commit_feature_flag(&mut self, transaction: Transaction) -> Result<(), DatabaseError> {
        transaction
            .lease
            .client()
            .batch_execute("COMMIT")
            .await
            .map_err(|_| DatabaseError)?;
        // a failed or timed-out operation must never be silently retried or recycled
        if !transaction.failed {
            self.0.transactions.release(transaction.lease);
        }
        Ok(())
    }
}

/// Bind the exact inventoried name as a parameter, never as SQL text.
async fn select(
    client: &Client,
    sql: &'static str,
    name: FeatureFlagName,
) -> Result<Option<FeatureFlagRow>, DatabaseError> {
    let result = client
        .query_opt(sql, &[&name.as_str()])
        .await
        .map_err(|_| DatabaseError)?;
    result.map(|row| project(row, name)).transpose()
}

/// Fit the model's defaults and timestamp into their native PostgreSQL types.
async fn insert(
    client: &Client,
    sql: &'static str,
    bind: PublicFeatureCreateBind,
) -> Result<Option<FeatureFlagRow>, DatabaseError> {
    let row = bind.request;
    let millis = u64::try_from(bind.created_updated_at_millis).map_err(|_| DatabaseError)?;
    let timestamp = UNIX_EPOCH
        .checked_add(Duration::from_millis(millis))
        .ok_or(DatabaseError)?;
    let generation =
        i64::try_from(row.default_server_policy_generation).map_err(|_| DatabaseError)?;
    let result = client
        .query_opt(
            sql,
            &[
                &row.name.as_str(),
                &row.default_enabled,
                &row.default_kill_switch,
                &generation,
                &timestamp,
            ],
        )
        .await
        .map_err(|_| DatabaseError)?;
    result.map(|value| project(value, row.name)).transpose()
}

/// Accept only the exact returned feature and omit all private fields.
fn project(row: Row, name: FeatureFlagName) -> Result<FeatureFlagRow, DatabaseError> {
    if row.try_get::<_, &str>(2).map_err(|_| DatabaseError)? != name.as_str() {
        return Err(DatabaseError);
    }
    Ok(FeatureFlagRow {
        enabled: row.try_get(0).map_err(|_| DatabaseError)?,
        kill_switch: row.try_get(1).map_err(|_| DatabaseError)?,
    })
}
