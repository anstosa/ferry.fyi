//! Atomic monthly Google provider usage accounting over typed PostgreSQL effects.

use std::future::Future;

use crate::jobs::google_routes_usage_export::{
    GoogleRoutesSku, GoogleRoutesUsageRow, GoogleRoutesUsageSnapshot, google_routes_usage_snapshot,
};

pub const GOOGLE_ROUTES_USAGE_INSERT_SQL: &str = r#"INSERT INTO "GoogleRoutesUsageMonths" ("month","sku","attemptCount","successCount","knownFailureCount","reached80At","reached100At","createdAt","updatedAt") VALUES ($1,$2,0,0,0,NULL,NULL,$3,$3) ON CONFLICT ("month","sku") DO NOTHING"#;
pub const GOOGLE_ROUTES_USAGE_INCREMENT_SQL: &str = r#"UPDATE "GoogleRoutesUsageMonths" SET "attemptCount"="attemptCount"+1,"updatedAt"=$3 WHERE "month"=$1 AND "sku"=$2 RETURNING "attemptCount","knownFailureCount","month","reached100At","reached80At","sku","successCount""#;
pub const GOOGLE_ROUTES_USAGE_THRESHOLDS_SQL: &str = r#"UPDATE "GoogleRoutesUsageMonths" SET "reached100At"=$3,"reached80At"=$4,"updatedAt"=$5 WHERE "month"=$1 AND "sku"=$2"#;
pub const GOOGLE_ROUTES_USAGE_COMPLETE_SUCCESS_SQL: &str = r#"UPDATE "GoogleRoutesUsageMonths" SET "successCount"="successCount"+1,"updatedAt"=$3 WHERE "month"=$1 AND "sku"=$2"#;
pub const GOOGLE_ROUTES_USAGE_COMPLETE_FAILURE_SQL: &str = r#"UPDATE "GoogleRoutesUsageMonths" SET "knownFailureCount"="knownFailureCount"+1,"updatedAt"=$3 WHERE "month"=$1 AND "sku"=$2"#;
pub const GOOGLE_ROUTES_USAGE_LIST_SQL: &str = r#"SELECT "attemptCount","knownFailureCount","month","sku","successCount" FROM "GoogleRoutesUsageMonths" WHERE "month"=$1 ORDER BY "sku" ASC"#;
pub const GOOGLE_ROUTES_USAGE_DELETE_SQL: &str =
    r#"DELETE FROM "GoogleRoutesUsageMonths" WHERE "month" < $1"#;

/// Preserve the source's immutable month and SKU across provider completion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GoogleRoutesUsageHandle {
    pub month: String,
    pub sku: GoogleRoutesSku,
}

/// Classify only provider outcomes the source settles durably.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GoogleRoutesUsageOutcome {
    KnownFailure,
    Success,
}

/// Name the two one-shot origin-free usage alerts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GoogleRoutesUsageThreshold {
    Reached80,
    Reached100,
}

impl GoogleRoutesUsageThreshold {
    /// Return the exact source threshold percentage.
    pub const fn percentage(self) -> u8 {
        match self {
            Self::Reached80 => 80,
            Self::Reached100 => 100,
        }
    }
}

/// Carry one origin-free alert without request data.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GoogleRoutesUsageAlert {
    pub estimated_billable: i32,
    pub month: String,
    pub sku: GoogleRoutesSku,
    pub threshold: GoogleRoutesUsageThreshold,
}

/// Retain the timestamp-null facts needed to detect threshold transitions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GoogleRoutesUsageOpenRow {
    pub attempt_count: i32,
    pub known_failure_count: i32,
    pub month: String,
    pub reached_100_at_millis: Option<i64>,
    pub reached_80_at_millis: Option<i64>,
    pub sku: GoogleRoutesSku,
    pub success_count: i32,
}

/// Preserve the current source quotas for each separately billed SKU.
pub const fn google_routes_usage_limits(sku: GoogleRoutesSku) -> (i32, i32) {
    match sku {
        GoogleRoutesSku::AutocompleteRequests | GoogleRoutesSku::ComputeRoutesEssentials => {
            (8_000, 10_000)
        }
        GoogleRoutesSku::ComputeRoutesPro => (4_000, 5_000),
    }
}

/// Validate the trusted Pacific month projection before it reaches SQL.
pub fn is_google_routes_usage_month(value: &str) -> bool {
    let bytes = value.as_bytes();
    // accept only the source's fixed `YYYY-MM` projection.
    if bytes.len() != 7
        || !bytes[..4].iter().all(u8::is_ascii_digit)
        || bytes[4] != b'-'
        || !bytes[5..].iter().all(u8::is_ascii_digit)
    {
        return false;
    }
    let month = u16::from(bytes[5] - b'0') * 10 + u16::from(bytes[6] - b'0');
    (1..=12).contains(&month)
}

/// Execute the exact SQL owned by one managed usage-open transaction.
pub trait GoogleRoutesUsageTransaction {
    type Error;

    /// Capture the same execution-time model timestamp Sequelize writes automatically.
    fn model_timestamp_millis(&mut self) -> i64;

    /// Insert source defaults without replacing an existing aggregate.
    fn insert_if_missing<'a>(
        &'a mut self,
        sql: &'static str,
        month: &'a str,
        sku: GoogleRoutesSku,
        model_timestamp_millis: i64,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a;

    /// Increment before provider I/O and return the held row state.
    fn increment_attempt<'a>(
        &'a mut self,
        sql: &'static str,
        month: &'a str,
        sku: GoogleRoutesSku,
        model_timestamp_millis: i64,
    ) -> impl Future<Output = Result<GoogleRoutesUsageOpenRow, Self::Error>> + Send + 'a;

    /// Persist both one-shot threshold timestamps after alert callbacks succeed.
    fn save_thresholds<'a>(
        &'a mut self,
        sql: &'static str,
        row: &'a GoogleRoutesUsageOpenRow,
        model_timestamp_millis: i64,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a;

    /// Commit only after the complete open callback succeeds.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Roll back known pre-commit failures without replaying provider work.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Retire an uncertain failed-commit connection.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Retire an unusable connection after rollback failure.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Start one transaction and emit source-ordered origin-free alerts.
pub trait GoogleRoutesUsageDatabase {
    type Error;
    type Transaction: GoogleRoutesUsageTransaction<Error = Self::Error>;

    /// Begin one non-retrying managed transaction.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// Retire failed begin state without attempting rollback.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Emit the existing privacy-safe alert while the transaction remains held.
    fn emit_alert(
        &mut self,
        alert: GoogleRoutesUsageAlert,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Expose non-transactional list, settle, and retention statements.
pub trait GoogleRoutesUsageStore {
    type Error;

    /// Increment exactly one completion counter for the immutable handle.
    fn complete<'a>(
        &'a mut self,
        sql: &'static str,
        handle: &'a GoogleRoutesUsageHandle,
        at_millis: i64,
    ) -> impl Future<Output = Result<u64, Self::Error>> + Send + 'a;

    /// Decode current-month aggregate rows in SKU order.
    fn list<'a>(
        &'a mut self,
        sql: &'static str,
        month: &'a str,
    ) -> impl Future<Output = Result<Vec<GoogleRoutesUsageRow>, Self::Error>> + Send + 'a;

    /// Delete only months lexically older than the trusted cutoff month.
    fn delete_older_than<'a>(
        &'a mut self,
        sql: &'static str,
        cutoff_month: &'a str,
    ) -> impl Future<Output = Result<u64, Self::Error>> + Send + 'a;
}

/// Name source and lifecycle failures without retaining request data.
#[derive(Debug, Eq, PartialEq)]
pub enum GoogleRoutesUsageError<E> {
    InvalidMonth,
    InvalidRow,
    UnexpectedAffectedRows(u64),
    Begin {
        source: E,
        discard_failure: Option<E>,
    },
    Transaction {
        source: E,
        rollback_failure: Option<E>,
        discard_failure: Option<E>,
    },
    CommitUnknown {
        source: E,
        discard_failure: Option<E>,
    },
    Store(E),
}

/// Atomically open one immutable billing handle before provider I/O.
pub async fn open_google_routes_usage<D: GoogleRoutesUsageDatabase>(
    database: &mut D,
    month: &str,
    sku: GoogleRoutesSku,
    at_millis: i64,
) -> Result<GoogleRoutesUsageHandle, GoogleRoutesUsageError<D::Error>> {
    // reject an untrusted time-zone projection before opening a transaction.
    if !is_google_routes_usage_month(month) {
        return Err(GoogleRoutesUsageError::InvalidMonth);
    }
    let mut transaction = match database.begin().await {
        Ok(transaction) => transaction,
        Err(source) => {
            return Err(GoogleRoutesUsageError::Begin {
                source,
                discard_failure: database.discard_failed_begin().await.err(),
            });
        }
    };
    let opened = async {
        let insert_timestamp = transaction.model_timestamp_millis();
        transaction
            .insert_if_missing(GOOGLE_ROUTES_USAGE_INSERT_SQL, month, sku, insert_timestamp)
            .await?;
        let increment_timestamp = transaction.model_timestamp_millis();
        let mut row = transaction
            .increment_attempt(
                GOOGLE_ROUTES_USAGE_INCREMENT_SQL,
                month,
                sku,
                increment_timestamp,
            )
            .await?;
        if !valid_open_row(&row, month, sku) {
            return Ok::<_, D::Error>(None);
        }
        let (reached_80, reached_100) = google_routes_usage_limits(sku);
        let mut threshold_changed = false;
        // emit the source's 80 percent transition before the 100 percent transition.
        if row.attempt_count >= reached_80 && row.reached_80_at_millis.is_none() {
            database
                .emit_alert(GoogleRoutesUsageAlert {
                    estimated_billable: row.attempt_count,
                    month: row.month.clone(),
                    sku,
                    threshold: GoogleRoutesUsageThreshold::Reached80,
                })
                .await?;
            row.reached_80_at_millis = Some(at_millis);
            threshold_changed = true;
        }
        if row.attempt_count >= reached_100 && row.reached_100_at_millis.is_none() {
            database
                .emit_alert(GoogleRoutesUsageAlert {
                    estimated_billable: row.attempt_count,
                    month: row.month.clone(),
                    sku,
                    threshold: GoogleRoutesUsageThreshold::Reached100,
                })
                .await?;
            row.reached_100_at_millis = Some(at_millis);
            threshold_changed = true;
        }
        // Sequelize's unchanged `save` resolves without issuing a redundant UPDATE.
        if threshold_changed {
            let save_timestamp = transaction.model_timestamp_millis();
            transaction
                .save_thresholds(GOOGLE_ROUTES_USAGE_THRESHOLDS_SQL, &row, save_timestamp)
                .await?;
        }
        Ok(Some(row))
    }
    .await;
    let row = match opened {
        Ok(Some(row)) => row,
        Ok(None) => {
            return Err(rollback_invalid_row(&mut transaction).await);
        }
        Err(source) => {
            return Err(rollback_transaction(&mut transaction, source).await);
        }
    };
    // a failed commit is ambiguous and must not be retried automatically.
    if let Err(source) = transaction.commit().await {
        return Err(GoogleRoutesUsageError::CommitUnknown {
            source,
            discard_failure: transaction.discard_failed_commit().await.err(),
        });
    }
    Ok(GoogleRoutesUsageHandle {
        month: row.month,
        sku: row.sku,
    })
}

/// Settle one opened usage handle after a received provider result.
pub async fn complete_google_routes_usage<S: GoogleRoutesUsageStore>(
    store: &mut S,
    handle: &GoogleRoutesUsageHandle,
    outcome: GoogleRoutesUsageOutcome,
    at_millis: i64,
) -> Result<(), GoogleRoutesUsageError<S::Error>> {
    let sql = match outcome {
        GoogleRoutesUsageOutcome::KnownFailure => GOOGLE_ROUTES_USAGE_COMPLETE_FAILURE_SQL,
        GoogleRoutesUsageOutcome::Success => GOOGLE_ROUTES_USAGE_COMPLETE_SUCCESS_SQL,
    };
    let affected = store
        .complete(sql, handle, at_millis)
        .await
        .map_err(GoogleRoutesUsageError::Store)?;
    // the handle was opened durably, so a missing or duplicate row fails closed.
    if affected != 1 {
        return Err(GoogleRoutesUsageError::UnexpectedAffectedRows(affected));
    }
    Ok(())
}

/// Read the source exporter projection for one validated Pacific month.
pub async fn list_google_routes_usage<S: GoogleRoutesUsageStore>(
    store: &mut S,
    month: &str,
) -> Result<Vec<GoogleRoutesUsageSnapshot>, GoogleRoutesUsageError<S::Error>> {
    if !is_google_routes_usage_month(month) {
        return Err(GoogleRoutesUsageError::InvalidMonth);
    }
    let rows = store
        .list(GOOGLE_ROUTES_USAGE_LIST_SQL, month)
        .await
        .map_err(GoogleRoutesUsageError::Store)?;
    // reject impossible decoded counters before publishing billing estimates.
    if rows.iter().any(|row| !valid_usage_row(row, month)) {
        return Err(GoogleRoutesUsageError::InvalidRow);
    }
    Ok(rows.iter().map(google_routes_usage_snapshot).collect())
}

/// Delete only aggregate months older than a validated cutoff.
pub async fn delete_expired_google_routes_usage<S: GoogleRoutesUsageStore>(
    store: &mut S,
    cutoff_month: &str,
) -> Result<u64, GoogleRoutesUsageError<S::Error>> {
    if !is_google_routes_usage_month(cutoff_month) {
        return Err(GoogleRoutesUsageError::InvalidMonth);
    }
    store
        .delete_older_than(GOOGLE_ROUTES_USAGE_DELETE_SQL, cutoff_month)
        .await
        .map_err(GoogleRoutesUsageError::Store)
}

/// Check one held row against the opened identity and schema invariant.
fn valid_open_row(row: &GoogleRoutesUsageOpenRow, month: &str, sku: GoogleRoutesSku) -> bool {
    let Some(settled) = row.success_count.checked_add(row.known_failure_count) else {
        return false;
    };
    row.month == month
        && row.sku == sku
        && row.attempt_count > 0
        && row.known_failure_count >= 0
        && row.success_count >= 0
        && settled <= row.attempt_count
}

/// Check one exporter row against the same database constraint.
fn valid_usage_row(row: &GoogleRoutesUsageRow, month: &str) -> bool {
    let Some(settled) = row.success_count.checked_add(row.known_failure_count) else {
        return false;
    };
    row.month == month
        && row.attempt_count >= 0
        && row.known_failure_count >= 0
        && row.success_count >= 0
        && settled <= row.attempt_count
}

/// Roll back one driver or alert failure and preserve cleanup evidence.
async fn rollback_transaction<T: GoogleRoutesUsageTransaction>(
    transaction: &mut T,
    source: T::Error,
) -> GoogleRoutesUsageError<T::Error> {
    let rollback_failure = transaction.rollback().await.err();
    let discard_failure = if rollback_failure.is_some() {
        transaction.discard_failed_rollback().await.err()
    } else {
        None
    };
    GoogleRoutesUsageError::Transaction {
        source,
        rollback_failure,
        discard_failure,
    }
}

/// Roll back a decoded-row policy failure without inventing a driver error.
async fn rollback_invalid_row<T: GoogleRoutesUsageTransaction>(
    transaction: &mut T,
) -> GoogleRoutesUsageError<T::Error> {
    let rollback_failure = transaction.rollback().await.err();
    // retire the connection only when rollback itself fails.
    if rollback_failure.is_some() {
        let _ = transaction.discard_failed_rollback().await;
    }
    GoogleRoutesUsageError::InvalidRow
}

#[cfg(test)]
#[path = "google_routes_usage_tests.rs"]
mod tests;
