//! Typed SQL persistence for retained leaderboard vessel verification snapshots.

use std::{future::Future, pin::Pin};

use crate::jobs::{
    leaderboard_vessel_snapshot_ingestion::{
        LeaderboardVesselSailingCoverage, LeaderboardVesselSnapshotCoverage,
        LeaderboardVesselSnapshotPersistence, LeaderboardVesselSnapshotPersistenceErrorKind,
        LeaderboardVesselSnapshotUpsertOutcome,
    },
    leaderboard_vessel_snapshot_row::LeaderboardVesselSnapshotRow,
};

pub const LEADERBOARD_VESSEL_SNAPSHOT_DEPLOYMENT_SQL: &str =
    r#"SELECT to_regclass('"LeaderboardVesselVerificationSnapshots"') AS "tableName""#;

pub const LEADERBOARD_VESSEL_SNAPSHOT_PRUNE_SQL: &str = r#"
DELETE FROM "LeaderboardVesselVerificationSnapshots"
WHERE "retainUntilMs" <= $1
"#;

pub const LEADERBOARD_VESSEL_SNAPSHOT_UPSERT_SQL: &str = r#"
INSERT INTO "LeaderboardVesselVerificationSnapshots" (
  "vesselId",
  "sailingId",
  "minuteBucketStartMs",
  "sourceObservedAtMs",
  "receivedAtMs",
  "retainUntilMs",
  "latitude",
  "longitude",
  "isAtDock",
  "inService",
  "inMaintenance",
  "departingTerminalId",
  "arrivingTerminalId",
  "departedAtSeconds",
  "speedKnots",
  "headingDegrees"
) VALUES (
  $1, $2, $3, $4, $5, $6, $7, $8,
  $9, $10, $11, $12, $13, $14, $15, $16
)
ON CONFLICT ("vesselId", "minuteBucketStartMs") DO UPDATE SET
  "sailingId" = EXCLUDED."sailingId",
  "sourceObservedAtMs" = EXCLUDED."sourceObservedAtMs",
  "receivedAtMs" = EXCLUDED."receivedAtMs",
  "retainUntilMs" = greatest(
    "LeaderboardVesselVerificationSnapshots"."retainUntilMs",
    EXCLUDED."retainUntilMs"
  ),
  "latitude" = EXCLUDED."latitude",
  "longitude" = EXCLUDED."longitude",
  "isAtDock" = EXCLUDED."isAtDock",
  "inService" = EXCLUDED."inService",
  "inMaintenance" = EXCLUDED."inMaintenance",
  "departingTerminalId" = EXCLUDED."departingTerminalId",
  "arrivingTerminalId" = EXCLUDED."arrivingTerminalId",
  "departedAtSeconds" = EXCLUDED."departedAtSeconds",
  "speedKnots" = EXCLUDED."speedKnots",
  "headingDegrees" = EXCLUDED."headingDegrees"
WHERE EXCLUDED."sourceObservedAtMs" >
  "LeaderboardVesselVerificationSnapshots"."sourceObservedAtMs"
RETURNING "id"
"#;

pub const LEADERBOARD_VESSEL_SNAPSHOT_GLOBAL_COVERAGE_SQL: &str = r#"
WITH source_times AS (
  SELECT DISTINCT "sourceObservedAtMs"
  FROM "LeaderboardVesselVerificationSnapshots"
), ordered_source_times AS (
  SELECT
    "sourceObservedAtMs",
    lag("sourceObservedAtMs") OVER (ORDER BY "sourceObservedAtMs") AS previous_source_ms
  FROM source_times
), global_gaps AS (
  SELECT max("sourceObservedAtMs" - previous_source_ms) AS max_gap_ms
  FROM ordered_source_times
)
SELECT
  min(s."sourceObservedAtMs") AS earliest_source_ms,
  max(s."sourceObservedAtMs") AS latest_source_ms,
  max(s."receivedAtMs" - s."sourceObservedAtMs") AS max_source_lag_ms,
  count(*) AS total_rows,
  (SELECT max_gap_ms FROM global_gaps) AS max_gap_ms
FROM "LeaderboardVesselVerificationSnapshots" s
"#;

pub const LEADERBOARD_VESSEL_SNAPSHOT_SAILING_COVERAGE_SQL: &str = r#"
WITH ordered AS (
  SELECT
    "sailingId",
    "sourceObservedAtMs",
    lag("sourceObservedAtMs") OVER (
      PARTITION BY "sailingId"
      ORDER BY "sourceObservedAtMs"
    ) AS previous_source_ms
  FROM "LeaderboardVesselVerificationSnapshots"
  WHERE "sailingId" IS NOT NULL
)
SELECT
  "sailingId" AS sailing_id,
  count(*) AS row_count,
  coalesce(max("sourceObservedAtMs" - previous_source_ms), 0) AS max_gap_ms
FROM ordered
GROUP BY "sailingId"
"#;

/// Preserve the Postgres scalar forms returned by aggregate queries.
#[derive(Clone, Debug, PartialEq)]
pub enum LeaderboardVesselSnapshotSqlNumber {
    Null,
    Integer(i64),
    Number(f64),
    DecimalText(String),
}

/// Bind all sixteen retained public fields in insert-column order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeaderboardVesselSnapshotSqlUpsertParams<'a> {
    pub vessel_id: &'a str,
    pub sailing_id: Option<&'a str>,
    pub minute_bucket_start_ms: i64,
    pub source_observed_at_ms: i64,
    pub received_at_ms: i64,
    pub retain_until_ms: i64,
    pub latitude: f64,
    pub longitude: f64,
    pub is_at_dock: bool,
    pub in_service: bool,
    pub in_maintenance: bool,
    pub departing_terminal_id: i64,
    pub arriving_terminal_id: Option<i64>,
    pub departed_at_seconds: Option<i64>,
    pub speed_knots: f64,
    pub heading_degrees: f64,
}

/// Preserve one typed positional bind without allocating or erasing nulls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LeaderboardVesselSnapshotSqlBind<'a> {
    Text(&'a str),
    NullableText(Option<&'a str>),
    Integer(i64),
    NullableInteger(Option<i64>),
    Number(f64),
    Boolean(bool),
}

impl<'a> LeaderboardVesselSnapshotSqlUpsertParams<'a> {
    /// Return the exact `$1` through `$16` bind sequence.
    pub const fn ordered_binds(&self) -> [LeaderboardVesselSnapshotSqlBind<'a>; 16] {
        [
            LeaderboardVesselSnapshotSqlBind::Text(self.vessel_id),
            LeaderboardVesselSnapshotSqlBind::NullableText(self.sailing_id),
            LeaderboardVesselSnapshotSqlBind::Integer(self.minute_bucket_start_ms),
            LeaderboardVesselSnapshotSqlBind::Integer(self.source_observed_at_ms),
            LeaderboardVesselSnapshotSqlBind::Integer(self.received_at_ms),
            LeaderboardVesselSnapshotSqlBind::Integer(self.retain_until_ms),
            LeaderboardVesselSnapshotSqlBind::Number(self.latitude),
            LeaderboardVesselSnapshotSqlBind::Number(self.longitude),
            LeaderboardVesselSnapshotSqlBind::Boolean(self.is_at_dock),
            LeaderboardVesselSnapshotSqlBind::Boolean(self.in_service),
            LeaderboardVesselSnapshotSqlBind::Boolean(self.in_maintenance),
            LeaderboardVesselSnapshotSqlBind::Integer(self.departing_terminal_id),
            LeaderboardVesselSnapshotSqlBind::NullableInteger(self.arriving_terminal_id),
            LeaderboardVesselSnapshotSqlBind::NullableInteger(self.departed_at_seconds),
            LeaderboardVesselSnapshotSqlBind::Number(self.speed_knots),
            LeaderboardVesselSnapshotSqlBind::Number(self.heading_degrees),
        ]
    }
}

impl<'a> From<&'a LeaderboardVesselSnapshotRow> for LeaderboardVesselSnapshotSqlUpsertParams<'a> {
    /// Borrow one validated row without normalizing any persisted value.
    fn from(row: &'a LeaderboardVesselSnapshotRow) -> Self {
        Self {
            vessel_id: &row.vessel_id,
            sailing_id: row.sailing_id.as_deref(),
            minute_bucket_start_ms: row.minute_bucket_start_ms,
            source_observed_at_ms: row.source_observed_at_ms,
            received_at_ms: row.received_at_ms,
            retain_until_ms: row.retain_until_ms,
            latitude: row.latitude,
            longitude: row.longitude,
            is_at_dock: row.is_at_dock,
            in_service: row.in_service,
            in_maintenance: row.in_maintenance,
            departing_terminal_id: row.departing_terminal_id,
            arriving_terminal_id: row.arriving_terminal_id,
            departed_at_seconds: row.departed_at_seconds,
            speed_knots: row.speed_knots,
            heading_degrees: row.heading_degrees,
        }
    }
}

/// Carry the one deployment-probe field consumed by the source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LeaderboardVesselSnapshotDeploymentRow {
    pub table_name: Option<String>,
}

/// Classify an upsert solely by whether `RETURNING id` produced a row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeaderboardVesselSnapshotUpsertResult {
    pub returned_rows: usize,
}

/// Preserve driver command metadata without coercing it into aggregate semantics.
#[derive(Clone, Debug, PartialEq)]
pub struct LeaderboardVesselSnapshotCommandResult {
    pub row_count: LeaderboardVesselSnapshotSqlNumber,
}

/// Carry the nullable global aggregate row exactly as returned by Postgres.
#[derive(Clone, Debug, PartialEq)]
pub struct LeaderboardVesselSnapshotGlobalSqlRow {
    pub earliest_source_ms: LeaderboardVesselSnapshotSqlNumber,
    pub latest_source_ms: LeaderboardVesselSnapshotSqlNumber,
    pub max_source_lag_ms: LeaderboardVesselSnapshotSqlNumber,
    pub total_rows: LeaderboardVesselSnapshotSqlNumber,
    pub max_gap_ms: LeaderboardVesselSnapshotSqlNumber,
}

/// Carry one per-sailing aggregate row without reordering query results.
#[derive(Clone, Debug, PartialEq)]
pub struct LeaderboardVesselSnapshotSailingSqlRow {
    pub sailing_id: String,
    pub row_count: LeaderboardVesselSnapshotSqlNumber,
    pub max_gap_ms: LeaderboardVesselSnapshotSqlNumber,
}

/// Distinguish the one missing-migration SQLSTATE used by the actor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardVesselSnapshotSqlTransportErrorKind {
    MissingRelation,
    Other,
}

/// Preserve transport failures and unsafe aggregate values separately.
#[derive(Debug, Eq, PartialEq)]
pub enum LeaderboardVesselSnapshotSqlError<E> {
    Transport(E),
    InvalidAggregate {
        field: LeaderboardVesselSnapshotAggregateField,
    },
}

/// Name the aggregate field whose database value was not a safe integer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardVesselSnapshotAggregateField {
    EarliestSourceObservedAtMs,
    LatestSourceObservedAtMs,
    MaxGapMs,
    MaxSourceLagMs,
    TotalRows,
    SailingMaxGapMs,
    SailingRowCount,
}

/// Inject only typed SQL execution; this module owns every query and bind position.
pub trait LeaderboardVesselSnapshotSqlTransport {
    type Error;
    type DeploymentFuture<'a>: Future<Output = Result<Vec<LeaderboardVesselSnapshotDeploymentRow>, Self::Error>>
        + 'a
    where
        Self: 'a;
    type UpsertFuture<'a>: Future<Output = Result<LeaderboardVesselSnapshotUpsertResult, Self::Error>>
        + 'a
    where
        Self: 'a;
    type PruneFuture<'a>: Future<Output = Result<LeaderboardVesselSnapshotCommandResult, Self::Error>>
        + 'a
    where
        Self: 'a;
    type GlobalCoverageFuture<'a>: Future<Output = Result<Vec<LeaderboardVesselSnapshotGlobalSqlRow>, Self::Error>>
        + 'a
    where
        Self: 'a;
    type SailingCoverageFuture<'a>: Future<Output = Result<Vec<LeaderboardVesselSnapshotSailingSqlRow>, Self::Error>>
        + 'a
    where
        Self: 'a;

    /// Execute the exact migration deployment probe.
    fn query_deployment<'a>(&'a mut self, sql: &'static str) -> Self::DeploymentFuture<'a>;

    /// Execute one strict-newest upsert with all sixteen ordered bind values.
    fn upsert<'a>(
        &'a mut self,
        sql: &'static str,
        params: LeaderboardVesselSnapshotSqlUpsertParams<'a>,
    ) -> Self::UpsertFuture<'a>;

    /// Delete rows whose retention boundary is equal to or before the supplied time.
    fn prune<'a>(&'a mut self, sql: &'static str, now_ms: i64) -> Self::PruneFuture<'a>;

    /// Read the single global coverage aggregate.
    fn query_global_coverage<'a>(&'a mut self, sql: &'static str)
    -> Self::GlobalCoverageFuture<'a>;

    /// Read per-sailing aggregate rows in database result order.
    fn query_sailing_coverage<'a>(
        &'a mut self,
        sql: &'static str,
    ) -> Self::SailingCoverageFuture<'a>;

    /// Classify SQLSTATE `42P01` without exposing transport details to the actor.
    fn classify_error(&self, error: &Self::Error)
    -> LeaderboardVesselSnapshotSqlTransportErrorKind;
}

/// Own one injected transport behind the actor's persistence contract.
pub struct LeaderboardVesselSnapshotSql<T> {
    transport: T,
}

impl<T> LeaderboardVesselSnapshotSql<T> {
    /// Construct inert typed persistence without opening a database connection.
    pub const fn new(transport: T) -> Self {
        Self { transport }
    }

    /// Return transport ownership for runtime assembly or focused verification.
    pub fn into_inner(self) -> T {
        self.transport
    }
}

impl<T: LeaderboardVesselSnapshotSqlTransport> LeaderboardVesselSnapshotPersistence
    for LeaderboardVesselSnapshotSql<T>
{
    type Error = LeaderboardVesselSnapshotSqlError<T::Error>;
    type DeploymentFuture<'a>
        = Pin<Box<dyn Future<Output = Result<bool, Self::Error>> + 'a>>
    where
        Self: 'a;
    type UpsertFuture<'a>
        = Pin<
        Box<dyn Future<Output = Result<LeaderboardVesselSnapshotUpsertOutcome, Self::Error>> + 'a>,
    >
    where
        Self: 'a;
    type PruneFuture<'a>
        = Pin<Box<dyn Future<Output = Result<u64, Self::Error>> + 'a>>
    where
        Self: 'a;
    type CoverageFuture<'a>
        = Pin<Box<dyn Future<Output = Result<LeaderboardVesselSnapshotCoverage, Self::Error>> + 'a>>
    where
        Self: 'a;

    /// Probe deployment through the exact `to_regclass` query.
    fn is_deployed(&mut self) -> Self::DeploymentFuture<'_> {
        Box::pin(async move {
            self.transport
                .query_deployment(LEADERBOARD_VESSEL_SNAPSHOT_DEPLOYMENT_SQL)
                .await
                .map(|rows| rows.first().is_some_and(|row| row.table_name.is_some()))
                .map_err(LeaderboardVesselSnapshotSqlError::Transport)
        })
    }

    /// Store only a strictly newer source observation for one vessel-minute key.
    fn upsert_newest<'a>(
        &'a mut self,
        row: &'a LeaderboardVesselSnapshotRow,
    ) -> Self::UpsertFuture<'a> {
        Box::pin(async move {
            self.transport
                .upsert(
                    LEADERBOARD_VESSEL_SNAPSHOT_UPSERT_SQL,
                    LeaderboardVesselSnapshotSqlUpsertParams::from(row),
                )
                .await
                .map(|result| {
                    // a conditional conflict no-op returns no row
                    if result.returned_rows > 0 {
                        LeaderboardVesselSnapshotUpsertOutcome::Stored
                    } else {
                        LeaderboardVesselSnapshotUpsertOutcome::OlderSourceIgnored
                    }
                })
                .map_err(LeaderboardVesselSnapshotSqlError::Transport)
        })
    }

    /// Prune the inclusive elapsed-retention boundary and normalize metadata count.
    fn prune(&mut self, now_ms: i64) -> Self::PruneFuture<'_> {
        Box::pin(async move {
            self.transport
                .prune(LEADERBOARD_VESSEL_SNAPSHOT_PRUNE_SQL, now_ms)
                .await
                .map(|result| safe_command_count(&result.row_count))
                .map_err(LeaderboardVesselSnapshotSqlError::Transport)
        })
    }

    /// Read global then per-sailing coverage with safe aggregate normalization.
    fn read_coverage(&mut self) -> Self::CoverageFuture<'_> {
        Box::pin(async move {
            let global_rows = self
                .transport
                .query_global_coverage(LEADERBOARD_VESSEL_SNAPSHOT_GLOBAL_COVERAGE_SQL)
                .await
                .map_err(LeaderboardVesselSnapshotSqlError::Transport)?;
            let sailing_rows = self
                .transport
                .query_sailing_coverage(LEADERBOARD_VESSEL_SNAPSHOT_SAILING_COVERAGE_SQL)
                .await
                .map_err(LeaderboardVesselSnapshotSqlError::Transport)?;
            project_coverage(global_rows.first(), sailing_rows)
        })
    }

    /// Map only missing relation SQLSTATE to migration-missing actor behavior.
    fn classify_error(&self, error: &Self::Error) -> LeaderboardVesselSnapshotPersistenceErrorKind {
        match error {
            LeaderboardVesselSnapshotSqlError::Transport(error)
                if self.transport.classify_error(error)
                    == LeaderboardVesselSnapshotSqlTransportErrorKind::MissingRelation =>
            {
                LeaderboardVesselSnapshotPersistenceErrorKind::MigrationMissing
            }
            LeaderboardVesselSnapshotSqlError::Transport(_)
            | LeaderboardVesselSnapshotSqlError::InvalidAggregate { .. } => {
                LeaderboardVesselSnapshotPersistenceErrorKind::Other
            }
        }
    }
}

/// Convert aggregate query rows into the actor's public coverage evidence.
fn project_coverage<E>(
    global: Option<&LeaderboardVesselSnapshotGlobalSqlRow>,
    sailing_rows: Vec<LeaderboardVesselSnapshotSailingSqlRow>,
) -> Result<LeaderboardVesselSnapshotCoverage, LeaderboardVesselSnapshotSqlError<E>> {
    let earliest_source_observed_at_ms = aggregate_or_null(
        global.map(|row| &row.earliest_source_ms),
        LeaderboardVesselSnapshotAggregateField::EarliestSourceObservedAtMs,
    )?;
    let latest_source_observed_at_ms = aggregate_or_null(
        global.map(|row| &row.latest_source_ms),
        LeaderboardVesselSnapshotAggregateField::LatestSourceObservedAtMs,
    )?;
    let max_gap_ms = aggregate_or_null(
        global.map(|row| &row.max_gap_ms),
        LeaderboardVesselSnapshotAggregateField::MaxGapMs,
    )?;
    let max_source_lag_ms = aggregate_or_null(
        global.map(|row| &row.max_source_lag_ms),
        LeaderboardVesselSnapshotAggregateField::MaxSourceLagMs,
    )?;
    let total_rows = aggregate_or_null(
        global.map(|row| &row.total_rows),
        LeaderboardVesselSnapshotAggregateField::TotalRows,
    )?
    .unwrap_or(0);
    let mut sailings = Vec::with_capacity(sailing_rows.len());
    // preserve database result order without inventing a query ordering
    for row in sailing_rows {
        let max_gap_ms = safe_aggregate_number(
            &row.max_gap_ms,
            LeaderboardVesselSnapshotAggregateField::SailingMaxGapMs,
        )?
        .unwrap_or(0);
        let row_count = safe_aggregate_number(
            &row.row_count,
            LeaderboardVesselSnapshotAggregateField::SailingRowCount,
        )?
        .unwrap_or(0);
        sailings.push(LeaderboardVesselSailingCoverage {
            max_gap_ms,
            row_count,
            sailing_id: row.sailing_id,
        });
    }
    Ok(LeaderboardVesselSnapshotCoverage {
        earliest_source_observed_at_ms,
        latest_source_observed_at_ms,
        max_gap_ms,
        max_source_lag_ms,
        sailings,
        total_rows,
    })
}

/// Normalize an absent global row as the source's empty object.
fn aggregate_or_null<E>(
    value: Option<&LeaderboardVesselSnapshotSqlNumber>,
    field: LeaderboardVesselSnapshotAggregateField,
) -> Result<Option<i64>, LeaderboardVesselSnapshotSqlError<E>> {
    match value {
        Some(value) => safe_aggregate_number(value, field),
        None => Ok(None),
    }
}

/// Reproduce safe integer aggregate normalization for number and decimal text rows.
fn safe_aggregate_number<E>(
    value: &LeaderboardVesselSnapshotSqlNumber,
    field: LeaderboardVesselSnapshotAggregateField,
) -> Result<Option<i64>, LeaderboardVesselSnapshotSqlError<E>> {
    const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
    let normalized = match value {
        LeaderboardVesselSnapshotSqlNumber::Null => return Ok(None),
        LeaderboardVesselSnapshotSqlNumber::Integer(value) => Some(*value),
        LeaderboardVesselSnapshotSqlNumber::Number(value)
            if value.is_finite()
                && value.fract() == 0.0
                && value.abs() <= MAX_SAFE_INTEGER as f64 =>
        {
            Some(*value as i64)
        }
        LeaderboardVesselSnapshotSqlNumber::DecimalText(value) => parse_safe_decimal_integer(value),
        LeaderboardVesselSnapshotSqlNumber::Number(_) => None,
    };
    // unsafe or malformed database aggregates reject the coverage read
    match normalized.filter(|value| value.unsigned_abs() <= MAX_SAFE_INTEGER as u64) {
        Some(value) => Ok(Some(value)),
        None => Err(LeaderboardVesselSnapshotSqlError::InvalidAggregate { field }),
    }
}

/// Parse the decimal integer text emitted by Postgres bigint aggregates.
fn parse_safe_decimal_integer(value: &str) -> Option<i64> {
    // the driver contract excludes whitespace, fractions, and alternate radices
    if value.is_empty()
        || value == "-"
        || !value
            .strip_prefix('-')
            .unwrap_or(value)
            .bytes()
            .all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    value.parse().ok()
}

/// Match `Number.isSafeInteger(metadata.rowCount) ? rowCount : 0`.
fn safe_command_count(value: &LeaderboardVesselSnapshotSqlNumber) -> u64 {
    const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
    match value {
        LeaderboardVesselSnapshotSqlNumber::Integer(value)
            if (0..=MAX_SAFE_INTEGER).contains(value) =>
        {
            *value as u64
        }
        LeaderboardVesselSnapshotSqlNumber::Number(value)
            if value.is_finite()
                && value.fract() == 0.0
                && *value >= 0.0
                && *value <= MAX_SAFE_INTEGER as f64 =>
        {
            *value as u64
        }
        LeaderboardVesselSnapshotSqlNumber::Null
        | LeaderboardVesselSnapshotSqlNumber::Integer(_)
        | LeaderboardVesselSnapshotSqlNumber::Number(_)
        | LeaderboardVesselSnapshotSqlNumber::DecimalText(_) => 0,
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        future::{Ready, ready},
        task::{Context, Poll, Waker},
    };

    use super::*;

    /// Prove exact SQL clauses and the complete nullable bind order.
    #[test]
    fn statements_and_sixteen_binds_preserve_source_contract() {
        assert!(
            LEADERBOARD_VESSEL_SNAPSHOT_UPSERT_SQL.contains(
                "WHERE EXCLUDED.\"sourceObservedAtMs\" >\n  \"LeaderboardVesselVerificationSnapshots\".\"sourceObservedAtMs\""
            )
        );
        assert!(LEADERBOARD_VESSEL_SNAPSHOT_UPSERT_SQL.contains("greatest("));
        assert!(LEADERBOARD_VESSEL_SNAPSHOT_UPSERT_SQL.contains("$15, $16"));
        assert!(LEADERBOARD_VESSEL_SNAPSHOT_PRUNE_SQL.contains("\"retainUntilMs\" <= $1"));
        assert!(
            LEADERBOARD_VESSEL_SNAPSHOT_GLOBAL_COVERAGE_SQL
                .contains("SELECT DISTINCT \"sourceObservedAtMs\"")
        );
        assert!(
            LEADERBOARD_VESSEL_SNAPSHOT_SAILING_COVERAGE_SQL.contains("PARTITION BY \"sailingId\"")
        );
        let row = snapshot_row();
        let binds = LeaderboardVesselSnapshotSqlUpsertParams::from(&row).ordered_binds();
        assert_eq!(binds.len(), 16);
        assert_eq!(binds[0], LeaderboardVesselSnapshotSqlBind::Text("vessel-1"));
        assert_eq!(
            binds[1],
            LeaderboardVesselSnapshotSqlBind::NullableText(None)
        );
        assert_eq!(binds[2], LeaderboardVesselSnapshotSqlBind::Integer(60_000));
        assert_eq!(
            binds[12],
            LeaderboardVesselSnapshotSqlBind::NullableInteger(None)
        );
        assert_eq!(
            binds[13],
            LeaderboardVesselSnapshotSqlBind::NullableInteger(None)
        );
        assert_eq!(binds[14], LeaderboardVesselSnapshotSqlBind::Number(12.5));
        assert_eq!(binds[15], LeaderboardVesselSnapshotSqlBind::Number(270.0));
    }

    /// Prove deployment, strict-newest classification, and inclusive prune metadata.
    #[test]
    fn deployment_upsert_and_prune_outcomes_remain_typed() {
        let mut adapter = LeaderboardVesselSnapshotSql::new(FakeTransport::default());
        adapter
            .transport
            .deployments
            .push_back(Ok(vec![LeaderboardVesselSnapshotDeploymentRow {
                table_name: Some("LeaderboardVesselVerificationSnapshots".to_owned()),
            }]));
        assert_eq!(settle(adapter.is_deployed()), Ok(true));
        adapter
            .transport
            .upserts
            .push_back(Ok(LeaderboardVesselSnapshotUpsertResult {
                returned_rows: 1,
            }));
        assert_eq!(
            settle(adapter.upsert_newest(&snapshot_row())),
            Ok(LeaderboardVesselSnapshotUpsertOutcome::Stored)
        );
        adapter
            .transport
            .upserts
            .push_back(Ok(LeaderboardVesselSnapshotUpsertResult {
                returned_rows: 0,
            }));
        assert_eq!(
            settle(adapter.upsert_newest(&snapshot_row())),
            Ok(LeaderboardVesselSnapshotUpsertOutcome::OlderSourceIgnored)
        );
        adapter
            .transport
            .prunes
            .push_back(Ok(LeaderboardVesselSnapshotCommandResult {
                row_count: LeaderboardVesselSnapshotSqlNumber::Integer(3),
            }));
        assert_eq!(settle(adapter.prune(90_000)), Ok(3));
        adapter
            .transport
            .prunes
            .push_back(Ok(LeaderboardVesselSnapshotCommandResult {
                row_count: LeaderboardVesselSnapshotSqlNumber::DecimalText("3".to_owned()),
            }));
        assert_eq!(settle(adapter.prune(90_000)), Ok(0));
        assert_eq!(
            adapter.into_inner().calls,
            vec![
                Call::Deployment,
                Call::Upsert,
                Call::Upsert,
                Call::Prune(90_000),
                Call::Prune(90_000),
            ]
        );
    }

    /// Prove global then sailing reads and safe nullable aggregate normalization.
    #[test]
    fn coverage_preserves_query_order_and_safe_numbers() {
        let mut transport = FakeTransport::default();
        transport
            .globals
            .push_back(Ok(vec![LeaderboardVesselSnapshotGlobalSqlRow {
                earliest_source_ms: LeaderboardVesselSnapshotSqlNumber::DecimalText(
                    "1000".to_owned(),
                ),
                latest_source_ms: LeaderboardVesselSnapshotSqlNumber::Number(3_000.0),
                max_source_lag_ms: LeaderboardVesselSnapshotSqlNumber::Null,
                total_rows: LeaderboardVesselSnapshotSqlNumber::DecimalText("2".to_owned()),
                max_gap_ms: LeaderboardVesselSnapshotSqlNumber::Integer(2_000),
            }]));
        transport.sailings.push_back(Ok(vec![
            LeaderboardVesselSnapshotSailingSqlRow {
                sailing_id: "sailing-b".to_owned(),
                row_count: LeaderboardVesselSnapshotSqlNumber::DecimalText("2".to_owned()),
                max_gap_ms: LeaderboardVesselSnapshotSqlNumber::Null,
            },
            LeaderboardVesselSnapshotSailingSqlRow {
                sailing_id: "sailing-a".to_owned(),
                row_count: LeaderboardVesselSnapshotSqlNumber::Integer(1),
                max_gap_ms: LeaderboardVesselSnapshotSqlNumber::Number(500.0),
            },
        ]));
        let mut adapter = LeaderboardVesselSnapshotSql::new(transport);
        assert_eq!(
            settle(adapter.read_coverage()),
            Ok(LeaderboardVesselSnapshotCoverage {
                earliest_source_observed_at_ms: Some(1_000),
                latest_source_observed_at_ms: Some(3_000),
                max_gap_ms: Some(2_000),
                max_source_lag_ms: None,
                sailings: vec![
                    LeaderboardVesselSailingCoverage {
                        max_gap_ms: 0,
                        row_count: 2,
                        sailing_id: "sailing-b".to_owned(),
                    },
                    LeaderboardVesselSailingCoverage {
                        max_gap_ms: 500,
                        row_count: 1,
                        sailing_id: "sailing-a".to_owned(),
                    },
                ],
                total_rows: 2,
            })
        );
        assert_eq!(
            adapter.into_inner().calls,
            vec![Call::Global, Call::Sailing]
        );
    }

    /// Prove unsafe aggregates fail after both source queries and classify locally.
    #[test]
    fn unsafe_coverage_and_missing_relation_remain_distinct() {
        let mut transport = FakeTransport::default();
        transport
            .globals
            .push_back(Ok(vec![LeaderboardVesselSnapshotGlobalSqlRow {
                earliest_source_ms: LeaderboardVesselSnapshotSqlNumber::Integer(1),
                latest_source_ms: LeaderboardVesselSnapshotSqlNumber::Integer(2),
                max_source_lag_ms: LeaderboardVesselSnapshotSqlNumber::Integer(0),
                total_rows: LeaderboardVesselSnapshotSqlNumber::DecimalText(
                    "9007199254740992".to_owned(),
                ),
                max_gap_ms: LeaderboardVesselSnapshotSqlNumber::Integer(1),
            }]));
        transport.sailings.push_back(Ok(Vec::new()));
        let mut adapter = LeaderboardVesselSnapshotSql::new(transport);
        assert_eq!(
            settle(adapter.read_coverage()),
            Err(LeaderboardVesselSnapshotSqlError::InvalidAggregate {
                field: LeaderboardVesselSnapshotAggregateField::TotalRows,
            })
        );
        assert_eq!(adapter.transport.calls, vec![Call::Global, Call::Sailing]);
        let missing = LeaderboardVesselSnapshotSqlError::Transport(FakeError::MissingRelation);
        assert_eq!(
            adapter.classify_error(&missing),
            LeaderboardVesselSnapshotPersistenceErrorKind::MigrationMissing
        );
        assert_eq!(
            adapter.classify_error(&LeaderboardVesselSnapshotSqlError::Transport(
                FakeError::Other,
            )),
            LeaderboardVesselSnapshotPersistenceErrorKind::Other
        );
    }

    /// Construct one row containing both nullable SQL fields.
    fn snapshot_row() -> LeaderboardVesselSnapshotRow {
        LeaderboardVesselSnapshotRow {
            arriving_terminal_id: None,
            departed_at_seconds: None,
            departing_terminal_id: 1,
            heading_degrees: 270.0,
            in_maintenance: false,
            in_service: false,
            is_at_dock: true,
            latitude: 47.6,
            longitude: -122.4,
            minute_bucket_start_ms: 60_000,
            received_at_ms: 65_000,
            retain_until_ms: 90_000,
            sailing_id: None,
            source_observed_at_ms: 61_000,
            speed_knots: 12.5,
            vessel_id: "vessel-1".to_owned(),
        }
    }

    /// Poll one ready or boxed adapter future without an async runtime.
    fn settle<F: Future>(future: F) -> F::Output {
        let mut future = Box::pin(future);
        let mut context = Context::from_waker(Waker::noop());
        loop {
            // adapter tests use ready transport futures only
            match future.as_mut().poll(&mut context) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum FakeError {
        MissingRelation,
        Other,
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Call {
        Deployment,
        Upsert,
        Prune(i64),
        Global,
        Sailing,
    }

    #[derive(Default)]
    struct FakeTransport {
        calls: Vec<Call>,
        deployments: VecDeque<Result<Vec<LeaderboardVesselSnapshotDeploymentRow>, FakeError>>,
        upserts: VecDeque<Result<LeaderboardVesselSnapshotUpsertResult, FakeError>>,
        prunes: VecDeque<Result<LeaderboardVesselSnapshotCommandResult, FakeError>>,
        globals: VecDeque<Result<Vec<LeaderboardVesselSnapshotGlobalSqlRow>, FakeError>>,
        sailings: VecDeque<Result<Vec<LeaderboardVesselSnapshotSailingSqlRow>, FakeError>>,
    }

    impl LeaderboardVesselSnapshotSqlTransport for FakeTransport {
        type Error = FakeError;
        type DeploymentFuture<'a> =
            Ready<Result<Vec<LeaderboardVesselSnapshotDeploymentRow>, Self::Error>>;
        type UpsertFuture<'a> = Ready<Result<LeaderboardVesselSnapshotUpsertResult, Self::Error>>;
        type PruneFuture<'a> = Ready<Result<LeaderboardVesselSnapshotCommandResult, Self::Error>>;
        type GlobalCoverageFuture<'a> =
            Ready<Result<Vec<LeaderboardVesselSnapshotGlobalSqlRow>, Self::Error>>;
        type SailingCoverageFuture<'a> =
            Ready<Result<Vec<LeaderboardVesselSnapshotSailingSqlRow>, Self::Error>>;

        /// Return the next deployment fixture after verifying the exact query.
        fn query_deployment<'a>(&'a mut self, sql: &'static str) -> Self::DeploymentFuture<'a> {
            assert_eq!(sql, LEADERBOARD_VESSEL_SNAPSHOT_DEPLOYMENT_SQL);
            self.calls.push(Call::Deployment);
            ready(self.deployments.pop_front().expect("deployment fixture"))
        }

        /// Return the next upsert fixture after verifying SQL and bind projection.
        fn upsert<'a>(
            &'a mut self,
            sql: &'static str,
            params: LeaderboardVesselSnapshotSqlUpsertParams<'a>,
        ) -> Self::UpsertFuture<'a> {
            assert_eq!(sql, LEADERBOARD_VESSEL_SNAPSHOT_UPSERT_SQL);
            assert_eq!(params.ordered_binds().len(), 16);
            self.calls.push(Call::Upsert);
            ready(self.upserts.pop_front().expect("upsert fixture"))
        }

        /// Return the next prune fixture after recording its inclusive clock.
        fn prune<'a>(&'a mut self, sql: &'static str, now_ms: i64) -> Self::PruneFuture<'a> {
            assert_eq!(sql, LEADERBOARD_VESSEL_SNAPSHOT_PRUNE_SQL);
            self.calls.push(Call::Prune(now_ms));
            ready(self.prunes.pop_front().expect("prune fixture"))
        }

        /// Return the next global aggregate fixture.
        fn query_global_coverage<'a>(
            &'a mut self,
            sql: &'static str,
        ) -> Self::GlobalCoverageFuture<'a> {
            assert_eq!(sql, LEADERBOARD_VESSEL_SNAPSHOT_GLOBAL_COVERAGE_SQL);
            self.calls.push(Call::Global);
            ready(self.globals.pop_front().expect("global fixture"))
        }

        /// Return the next sailing aggregate fixture.
        fn query_sailing_coverage<'a>(
            &'a mut self,
            sql: &'static str,
        ) -> Self::SailingCoverageFuture<'a> {
            assert_eq!(sql, LEADERBOARD_VESSEL_SNAPSHOT_SAILING_COVERAGE_SQL);
            self.calls.push(Call::Sailing);
            ready(self.sailings.pop_front().expect("sailing fixture"))
        }

        /// Expose only the missing relation category used by ingestion.
        fn classify_error(
            &self,
            error: &Self::Error,
        ) -> LeaderboardVesselSnapshotSqlTransportErrorKind {
            match error {
                FakeError::MissingRelation => {
                    LeaderboardVesselSnapshotSqlTransportErrorKind::MissingRelation
                }
                FakeError::Other => LeaderboardVesselSnapshotSqlTransportErrorKind::Other,
            }
        }
    }
}
