//! Bind privacy-minimal Google provider usage accounting to physical PostgreSQL.

use super::postgres::{Lease, Pool, QueryFailure, ReadinessDatabase};
use ferry_application::{
    jobs::google_routes_usage_export::{GoogleRoutesSku, GoogleRoutesUsageRow},
    persistence::google_routes_usage::{
        GOOGLE_ROUTES_USAGE_COMPLETE_FAILURE_SQL, GOOGLE_ROUTES_USAGE_COMPLETE_SUCCESS_SQL,
        GOOGLE_ROUTES_USAGE_DELETE_SQL, GOOGLE_ROUTES_USAGE_INCREMENT_SQL,
        GOOGLE_ROUTES_USAGE_INSERT_SQL, GOOGLE_ROUTES_USAGE_LIST_SQL,
        GOOGLE_ROUTES_USAGE_THRESHOLDS_SQL, GoogleRoutesUsageAlert, GoogleRoutesUsageDatabase,
        GoogleRoutesUsageHandle, GoogleRoutesUsageOpenRow, GoogleRoutesUsageOutcome,
        GoogleRoutesUsageStore, GoogleRoutesUsageThreshold, GoogleRoutesUsageTransaction,
        complete_google_routes_usage, delete_expired_google_routes_usage, list_google_routes_usage,
        open_google_routes_usage,
    },
};
use std::{
    future::{Future, ready},
    io::Write,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{Instant, timeout_at};
use tokio_postgres::{Row, types::ToSql};

const OPERATION_LIMIT: Duration = Duration::from_secs(4);

/// Own a bounded physical pool and a privacy-safe threshold alert sink.
#[derive(Clone)]
pub(super) struct Database {
    pool: Arc<Pool>,
    fixture_alerts: Option<Arc<Mutex<Vec<GoogleRoutesUsageAlert>>>>,
}

/// Retain one checked-out session through its exact transaction terminal.
pub(super) struct Transaction {
    pool: Arc<Pool>,
    lease: Option<Lease>,
    deadline: Instant,
}

/// Classify adapter failures without retaining SQL, credentials, or provider input.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DatabaseError {
    Projection,
    Statement,
    Unavailable,
}

impl Database {
    /// Create only fixture-scoped physical effects over an already vetted endpoint.
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self {
            pool: Arc::new(database.pool(4)),
            fixture_alerts: Some(Arc::new(Mutex::new(Vec::new()))),
        }
    }

    /// Install production alert delivery without retaining each alert in memory.
    pub(super) fn production(database: &ReadinessDatabase) -> Self {
        Self {
            pool: Arc::new(database.pool(4)),
            fixture_alerts: None,
        }
    }

    /// Close every idle session after all one-shot operations have settled.
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }

    /// Acquire one session under a caller-shared absolute deadline.
    async fn checkout(&self, deadline: Instant) -> Result<Lease, DatabaseError> {
        timeout_at(deadline, self.pool.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(DatabaseError::Unavailable)
    }
}

impl GoogleRoutesUsageDatabase for Database {
    type Error = DatabaseError;
    type Transaction = Transaction;

    /// Begin exactly once without retrying an unavailable or ambiguous session.
    fn begin(&mut self) -> impl Future<Output = Result<Transaction, DatabaseError>> + Send {
        let database = self.clone();
        async move {
            let deadline = Instant::now() + OPERATION_LIMIT;
            let lease = database.checkout(deadline).await?;
            lease
                .bounded(deadline, lease.client().batch_execute("BEGIN"))
                .await
                .map_err(map_query_failure)?;
            Ok(Transaction {
                pool: Arc::clone(&database.pool),
                lease: Some(lease),
                deadline,
            })
        }
    }

    /// A failed begin has already retired its unpublishable physical session.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), DatabaseError>> + Send {
        ready(Ok(()))
    }

    /// Retain only fixed threshold, SKU, month, and aggregate count fields.
    fn emit_alert(
        &mut self,
        alert: GoogleRoutesUsageAlert,
    ) -> impl Future<Output = Result<(), DatabaseError>> + Send {
        let result = if let Some(alerts) = &self.fixture_alerts {
            alerts
                .lock()
                .map(|mut alerts| alerts.push(alert))
                .map_err(|_| DatabaseError::Unavailable)
        } else {
            // report typed aggregate thresholds without provider input or credentials
            let _ = writeln!(
                std::io::stdout().lock(),
                "{}",
                serde_json::json!({
                    "estimatedBillable": alert.estimated_billable,
                    "month": alert.month,
                    "sku": alert.sku.as_str(),
                    "threshold": alert.threshold.percentage(),
                })
            );
            Ok(())
        };
        ready(result)
    }
}

impl GoogleRoutesUsageTransaction for Transaction {
    type Error = DatabaseError;

    /// Sample the model timestamp at the exact source call site.
    fn model_timestamp_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Insert source defaults without replacing any existing aggregate.
    async fn insert_if_missing<'a>(
        &'a mut self,
        sql: &'static str,
        month: &'a str,
        sku: GoogleRoutesSku,
        model_timestamp_millis: i64,
    ) -> Result<(), DatabaseError> {
        require_statement(sql, GOOGLE_ROUTES_USAGE_INSERT_SQL)?;
        let timestamp = timestamp(model_timestamp_millis)?;
        let affected = self
            .execute(sql, &[&month, &sku.as_str(), &timestamp])
            .await?;
        // ON CONFLICT permits only an insert or the existing-row no-op.
        if affected > 1 {
            return Err(DatabaseError::Projection);
        }
        Ok(())
    }

    /// Increment and decode the locked row before any provider request may start.
    async fn increment_attempt<'a>(
        &'a mut self,
        sql: &'static str,
        month: &'a str,
        sku: GoogleRoutesSku,
        model_timestamp_millis: i64,
    ) -> Result<GoogleRoutesUsageOpenRow, DatabaseError> {
        require_statement(sql, GOOGLE_ROUTES_USAGE_INCREMENT_SQL)?;
        let timestamp = timestamp(model_timestamp_millis)?;
        let row = self
            .query_one(sql, &[&month, &sku.as_str(), &timestamp])
            .await?;
        project_open(row)
    }

    /// Persist both threshold markers in the typed source statement order.
    async fn save_thresholds<'a>(
        &'a mut self,
        sql: &'static str,
        row: &'a GoogleRoutesUsageOpenRow,
        model_timestamp_millis: i64,
    ) -> Result<(), DatabaseError> {
        require_statement(sql, GOOGLE_ROUTES_USAGE_THRESHOLDS_SQL)?;
        let reached_100 = optional_timestamp(row.reached_100_at_millis)?;
        let reached_80 = optional_timestamp(row.reached_80_at_millis)?;
        let updated = timestamp(model_timestamp_millis)?;
        let affected = self
            .execute(
                sql,
                &[
                    &row.month,
                    &row.sku.as_str(),
                    &reached_100,
                    &reached_80,
                    &updated,
                ],
            )
            .await?;
        // require the held aggregate to remain present
        if affected != 1 {
            return Err(DatabaseError::Projection);
        }
        Ok(())
    }

    /// Commit once and return only a server-confirmed successful session to the pool.
    async fn commit(&mut self) -> Result<(), DatabaseError> {
        self.finish("COMMIT").await
    }

    /// Roll back a known pre-commit failure without replaying its statements.
    async fn rollback(&mut self) -> Result<(), DatabaseError> {
        self.finish("ROLLBACK").await
    }

    /// Retire a session whose commit result cannot be proven.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), DatabaseError>> + Send {
        self.lease.take();
        ready(Ok(()))
    }

    /// Retire a session whose rollback result cannot be proven.
    fn discard_failed_rollback(
        &mut self,
    ) -> impl Future<Output = Result<(), DatabaseError>> + Send {
        self.lease.take();
        ready(Ok(()))
    }
}

impl Transaction {
    /// Lend the checked-out session only while its outcome remains publishable.
    fn lease(&self) -> Result<&Lease, DatabaseError> {
        self.lease.as_ref().ok_or(DatabaseError::Unavailable)
    }

    /// Execute one fixed statement within the transaction's shared deadline.
    async fn execute(
        &self,
        sql: &'static str,
        binds: &[&(dyn ToSql + Sync)],
    ) -> Result<u64, DatabaseError> {
        let lease = self.lease()?;
        lease
            .bounded(self.deadline, lease.client().execute(sql, binds))
            .await
            .map_err(map_query_failure)
    }

    /// Read the single row required by the source's RETURNING clause.
    async fn query_one(
        &self,
        sql: &'static str,
        binds: &[&(dyn ToSql + Sync)],
    ) -> Result<Row, DatabaseError> {
        let lease = self.lease()?;
        lease
            .bounded(self.deadline, lease.client().query_one(sql, binds))
            .await
            .map_err(map_query_failure)
    }

    /// Finish the transaction and recycle only a confirmed healthy session.
    async fn finish(&mut self, statement: &'static str) -> Result<(), DatabaseError> {
        let lease = self.lease.take().ok_or(DatabaseError::Unavailable)?;
        lease
            .bounded(self.deadline, lease.client().batch_execute(statement))
            .await
            .map_err(map_query_failure)?;
        self.pool.release(lease);
        Ok(())
    }
}

impl GoogleRoutesUsageStore for Database {
    type Error = DatabaseError;

    /// Complete only one already committed handle and never replay it.
    async fn complete<'a>(
        &'a mut self,
        sql: &'static str,
        handle: &'a GoogleRoutesUsageHandle,
        at_millis: i64,
    ) -> Result<u64, DatabaseError> {
        // refuse statements outside the two typed completion outcomes
        if sql != GOOGLE_ROUTES_USAGE_COMPLETE_SUCCESS_SQL
            && sql != GOOGLE_ROUTES_USAGE_COMPLETE_FAILURE_SQL
        {
            return Err(DatabaseError::Statement);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let timestamp = timestamp(at_millis)?;
        let lease = self.checkout(deadline).await?;
        let result = lease
            .bounded(
                deadline,
                lease
                    .client()
                    .execute(sql, &[&handle.month, &handle.sku.as_str(), &timestamp]),
            )
            .await
            .map_err(map_query_failure);
        // only a confirmed statement result permits session reuse.
        if result.is_ok() {
            self.pool.release(lease);
        }
        result
    }

    /// Decode only privacy-safe monthly aggregate fields in database order.
    async fn list<'a>(
        &'a mut self,
        sql: &'static str,
        month: &'a str,
    ) -> Result<Vec<GoogleRoutesUsageRow>, DatabaseError> {
        require_statement(sql, GOOGLE_ROUTES_USAGE_LIST_SQL)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.checkout(deadline).await?;
        let result = lease
            .bounded(deadline, lease.client().query(sql, &[&month]))
            .await
            .map_err(map_query_failure)
            .and_then(|rows| rows.into_iter().map(project_usage).collect());
        if result.is_ok() {
            self.pool.release(lease);
        }
        result
    }

    /// Delete only rows older than the already validated lexical month cutoff.
    async fn delete_older_than<'a>(
        &'a mut self,
        sql: &'static str,
        cutoff_month: &'a str,
    ) -> Result<u64, DatabaseError> {
        require_statement(sql, GOOGLE_ROUTES_USAGE_DELETE_SQL)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.checkout(deadline).await?;
        let result = lease
            .bounded(deadline, lease.client().execute(sql, &[&cutoff_month]))
            .await
            .map_err(map_query_failure);
        if result.is_ok() {
            self.pool.release(lease);
        }
        result
    }
}

/// Decode the complete row returned by the atomic attempt increment.
fn project_open(row: Row) -> Result<GoogleRoutesUsageOpenRow, DatabaseError> {
    Ok(GoogleRoutesUsageOpenRow {
        attempt_count: row
            .try_get("attemptCount")
            .map_err(|_| DatabaseError::Projection)?,
        known_failure_count: row
            .try_get("knownFailureCount")
            .map_err(|_| DatabaseError::Projection)?,
        month: row
            .try_get("month")
            .map_err(|_| DatabaseError::Projection)?,
        reached_100_at_millis: optional_epoch_millis(
            row.try_get("reached100At")
                .map_err(|_| DatabaseError::Projection)?,
        )?,
        reached_80_at_millis: optional_epoch_millis(
            row.try_get("reached80At")
                .map_err(|_| DatabaseError::Projection)?,
        )?,
        sku: parse_sku(row.try_get("sku").map_err(|_| DatabaseError::Projection)?)?,
        success_count: row
            .try_get("successCount")
            .map_err(|_| DatabaseError::Projection)?,
    })
}

/// Decode one exporter row without exposing any provider request details.
fn project_usage(row: Row) -> Result<GoogleRoutesUsageRow, DatabaseError> {
    Ok(GoogleRoutesUsageRow {
        attempt_count: row
            .try_get("attemptCount")
            .map_err(|_| DatabaseError::Projection)?,
        known_failure_count: row
            .try_get("knownFailureCount")
            .map_err(|_| DatabaseError::Projection)?,
        month: row
            .try_get("month")
            .map_err(|_| DatabaseError::Projection)?,
        sku: parse_sku(row.try_get("sku").map_err(|_| DatabaseError::Projection)?)?,
        success_count: row
            .try_get("successCount")
            .map_err(|_| DatabaseError::Projection)?,
    })
}

/// Accept only the three schema-authorized persisted SKU values.
fn parse_sku(value: &str) -> Result<GoogleRoutesSku, DatabaseError> {
    // accept only the migration-owned discriminator set
    match value {
        "autocomplete_requests" => Ok(GoogleRoutesSku::AutocompleteRequests),
        "compute_routes_essentials" => Ok(GoogleRoutesSku::ComputeRoutesEssentials),
        "compute_routes_pro" => Ok(GoogleRoutesSku::ComputeRoutesPro),
        _ => Err(DatabaseError::Projection),
    }
}

/// Reject any statement not owned by the selected typed operation.
fn require_statement(actual: &str, expected: &str) -> Result<(), DatabaseError> {
    // prevent a caller from selecting arbitrary SQL text
    if actual == expected {
        Ok(())
    } else {
        Err(DatabaseError::Statement)
    }
}

/// Keep query cancellation and unknown outcomes out of automatic retry paths.
fn map_query_failure(_: QueryFailure) -> DatabaseError {
    DatabaseError::Unavailable
}

/// Convert an application millisecond instant to PostgreSQL's typed timestamptz bind.
fn timestamp(millis: i64) -> Result<SystemTime, DatabaseError> {
    let duration = Duration::from_millis(millis.unsigned_abs());
    // retain signed instants on both sides of the epoch
    if millis < 0 {
        UNIX_EPOCH.checked_sub(duration)
    } else {
        UNIX_EPOCH.checked_add(duration)
    }
    .ok_or(DatabaseError::Projection)
}

/// Bind one nullable threshold timestamp without substituting a default value.
fn optional_timestamp(value: Option<i64>) -> Result<Option<SystemTime>, DatabaseError> {
    value.map(timestamp).transpose()
}

/// Project PostgreSQL timestamps to exact signed JavaScript milliseconds.
fn epoch_millis(value: SystemTime) -> Result<i64, DatabaseError> {
    let millis = match value.duration_since(UNIX_EPOCH) {
        Ok(duration) => {
            i128::try_from(duration.as_millis()).map_err(|_| DatabaseError::Projection)?
        }
        Err(error) => {
            -i128::try_from(error.duration().as_millis()).map_err(|_| DatabaseError::Projection)?
        }
    };
    i64::try_from(millis).map_err(|_| DatabaseError::Projection)
}

/// Preserve null threshold fields while decoding the physical driver row.
fn optional_epoch_millis(value: Option<SystemTime>) -> Result<Option<i64>, DatabaseError> {
    value.map(epoch_millis).transpose()
}

/// Sample one non-panicking wall clock value at a model-managed write boundary.
fn now_millis() -> i64 {
    // preserve signed drift rather than panicking
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_millis()).unwrap_or(i64::MAX),
        Err(error) => -i64::try_from(error.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

/// Exercise commit-before-provider, one-shot thresholds, contention, and retention.
pub(super) async fn verify_disposable(readiness: &ReadinessDatabase) -> Result<(), DatabaseError> {
    readiness
        .require_fixture()
        .map_err(|_| DatabaseError::Unavailable)?;
    let mut database = Database::new(readiness);
    // invalid months must fail before any transaction or physical statement.
    if open_google_routes_usage(
        &mut database,
        "2026-13",
        GoogleRoutesSku::AutocompleteRequests,
        1_800_000_000_000,
    )
    .await
    .is_ok()
    {
        return Err(DatabaseError::Projection);
    }

    // each returned handle proves its attempt committed before provider settlement.
    let essentials = open_google_routes_usage(
        &mut database,
        "2026-11",
        GoogleRoutesSku::ComputeRoutesEssentials,
        1_800_000_000_111,
    )
    .await
    .map_err(|_| DatabaseError::Unavailable)?;
    let essentials_second = open_google_routes_usage(
        &mut database,
        "2026-11",
        GoogleRoutesSku::ComputeRoutesEssentials,
        1_800_000_000_222,
    )
    .await
    .map_err(|_| DatabaseError::Unavailable)?;
    complete_google_routes_usage(
        &mut database,
        &essentials_second,
        GoogleRoutesUsageOutcome::Success,
        1_800_000_000_333,
    )
    .await
    .map_err(|_| DatabaseError::Unavailable)?;

    // crossing both thresholds in one attempt must retain alert order and markers once.
    let pro = open_google_routes_usage(
        &mut database,
        "2026-11",
        GoogleRoutesSku::ComputeRoutesPro,
        1_800_000_000_444,
    )
    .await
    .map_err(|_| DatabaseError::Unavailable)?;
    complete_google_routes_usage(
        &mut database,
        &pro,
        GoogleRoutesUsageOutcome::KnownFailure,
        1_800_000_000_555,
    )
    .await
    .map_err(|_| DatabaseError::Unavailable)?;

    // independent owners contend safely on one initially missing composite key.
    let mut left = database.clone();
    let mut right = database.clone();
    let (left, right) = futures_util::future::join(
        open_google_routes_usage(
            &mut left,
            "2026-11",
            GoogleRoutesSku::AutocompleteRequests,
            1_800_000_000_666,
        ),
        open_google_routes_usage(
            &mut right,
            "2026-11",
            GoogleRoutesSku::AutocompleteRequests,
            1_800_000_000_777,
        ),
    )
    .await;
    let left = left.map_err(|_| DatabaseError::Unavailable)?;
    right.map_err(|_| DatabaseError::Unavailable)?;
    complete_google_routes_usage(
        &mut database,
        &left,
        GoogleRoutesUsageOutcome::Success,
        1_800_000_000_888,
    )
    .await
    .map_err(|_| DatabaseError::Unavailable)?;

    // list the actual physical rows before pruning one pre-seeded old month.
    let snapshots = list_google_routes_usage(&mut database, "2026-11")
        .await
        .map_err(|_| DatabaseError::Unavailable)?;
    if snapshots.len() != 3
        || snapshots
            .iter()
            .find(|snapshot| snapshot.sku == GoogleRoutesSku::ComputeRoutesEssentials)
            .is_none_or(|snapshot| {
                snapshot.attempt_count != 8_001
                    || snapshot.success_count != 7_999
                    || snapshot.known_failure_count != 1
                    || snapshot.unresolved_count != 1
            })
        || snapshots
            .iter()
            .find(|snapshot| snapshot.sku == GoogleRoutesSku::ComputeRoutesPro)
            .is_none_or(|snapshot| {
                snapshot.attempt_count != 5_000
                    || snapshot.success_count != 4_998
                    || snapshot.known_failure_count != 1
            })
        || snapshots
            .iter()
            .find(|snapshot| snapshot.sku == GoogleRoutesSku::AutocompleteRequests)
            .is_none_or(|snapshot| {
                snapshot.attempt_count != 2
                    || snapshot.success_count != 1
                    || snapshot.unresolved_count != 1
            })
    {
        return Err(DatabaseError::Projection);
    }
    if delete_expired_google_routes_usage(&mut database, "2026-01")
        .await
        .map_err(|_| DatabaseError::Unavailable)?
        != 1
    {
        return Err(DatabaseError::Projection);
    }
    drop(essentials);

    {
        let alerts = database
            .fixture_alerts
            .as_ref()
            .expect("disposable threshold sink")
            .lock()
            .map_err(|_| DatabaseError::Unavailable)?;
        let expected = [
            (
                GoogleRoutesSku::ComputeRoutesEssentials,
                GoogleRoutesUsageThreshold::Reached80,
                8_000,
            ),
            (
                GoogleRoutesSku::ComputeRoutesPro,
                GoogleRoutesUsageThreshold::Reached80,
                5_000,
            ),
            (
                GoogleRoutesSku::ComputeRoutesPro,
                GoogleRoutesUsageThreshold::Reached100,
                5_000,
            ),
        ];
        // require exact source order and no duplicate threshold delivery
        if alerts.len() != expected.len()
            || alerts
                .iter()
                .zip(expected)
                .any(|(alert, (sku, threshold, count))| {
                    alert.month != "2026-11"
                        || alert.sku != sku
                        || alert.threshold != threshold
                        || alert.estimated_billable != count
                })
        {
            return Err(DatabaseError::Projection);
        }
    }
    database.close().await;
    Ok(())
}
