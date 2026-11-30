//! Bind public historical schedule reads to bounded physical PostgreSQL sessions.

use super::postgres::{Pool, QueryFailure, ReadinessDatabase};
use ferry_application::jobs::{
    forecast_postgres_crossing::ForecastPostgresCrossingRow,
    forecast_postgres_query::ForecastPostgresBind,
    public_schedule_historical_postgres::{
        PublicScheduleHistoricalPostgresQuery, PublicScheduleHistoricalPostgresTransport,
        build_public_schedule_historical_postgres_query,
    },
    public_schedule_historical_read::PublicScheduleHistoricalQuery,
};
use std::{
    io,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::time::{Instant, timeout_at};
use tokio_postgres::{Row, types::ToSql};

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);

pub(super) struct Database {
    reads: Pool,
}

impl Database {
    /// Reserve bounded independent capacity for historical schedule reads.
    pub(super) fn new(database: &ReadinessDatabase) -> Arc<Self> {
        Arc::new(Self {
            reads: database.pool(4),
        })
    }

    /// Give a caller only the installed historical schedule transport.
    pub(super) fn effects(self: &Arc<Self>) -> Transport {
        Transport(Arc::clone(self))
    }

    /// Stop admission and close every idle physical read session.
    pub(super) async fn close(&self) {
        self.reads.close().await;
    }

    /// Execute one validated source query within one absolute operation budget.
    async fn read(
        &self,
        query: PublicScheduleHistoricalPostgresQuery,
    ) -> Result<Vec<ForecastPostgresCrossingRow>, DatabaseError> {
        let parameters = parameters(&query)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = timeout_at(deadline, self.reads.checkout())
            .await
            .map_err(|_| DatabaseError::Unavailable)?
            .ok_or(DatabaseError::Unavailable)?;
        let rows = lease
            .bounded(deadline, lease.client().query(query.sql, &parameters))
            .await
            .map_err(DatabaseError::Query)?;
        let projected = rows.into_iter().map(project).collect();
        // recycle only after every selected column has decoded successfully
        match projected {
            Ok(rows) => {
                self.reads.release(lease);
                Ok(rows)
            }
            Err(error) => Err(error),
        }
    }
}

pub(super) struct Transport(Arc<Database>);

#[derive(Debug, Eq, PartialEq)]
pub(super) enum DatabaseError {
    InvalidQuery,
    Projection,
    Query(QueryFailure),
    Unavailable,
}

impl PublicScheduleHistoricalPostgresTransport for Transport {
    type Error = DatabaseError;

    /// Execute only an exact source-generated statement and typed bind shape.
    async fn read_public_schedule_historical_rows(
        &mut self,
        query: PublicScheduleHistoricalPostgresQuery,
    ) -> Result<Vec<ForecastPostgresCrossingRow>, Self::Error> {
        self.0.read(query).await
    }
}

/// Accept only the five fixed statements and their exact typed parameter positions.
fn parameters(
    query: &PublicScheduleHistoricalPostgresQuery,
) -> Result<Vec<&(dyn ToSql + Sync)>, DatabaseError> {
    let statements = canonical_statements();
    match (query.sql, query.binds.as_slice()) {
        (
            sql,
            [
                ForecastPostgresBind::Text(arrival),
                ForecastPostgresBind::Text(departure),
                ForecastPostgresBind::Int4(lower),
                ForecastPostgresBind::Int4(upper),
            ],
        ) if sql == statements.both => Ok(vec![arrival, departure, lower, upper]),
        (
            sql,
            [
                ForecastPostgresBind::Text(arrival),
                ForecastPostgresBind::Text(departure),
                ForecastPostgresBind::Int4(bound),
            ],
        ) if sql == statements.lower || sql == statements.upper => {
            Ok(vec![arrival, departure, bound])
        }
        (
            sql,
            [
                ForecastPostgresBind::Text(arrival),
                ForecastPostgresBind::Text(departure),
            ],
        ) if sql == statements.all || sql == statements.empty => Ok(vec![arrival, departure]),
        _ => Err(DatabaseError::InvalidQuery),
    }
}

struct CanonicalStatements {
    both: &'static str,
    lower: &'static str,
    upper: &'static str,
    all: &'static str,
    empty: &'static str,
}

/// Derive the accepted SQL identities from the source owner instead of duplicating text.
fn canonical_statements() -> &'static CanonicalStatements {
    static STATEMENTS: OnceLock<CanonicalStatements> = OnceLock::new();
    // memoize source statement identities once per process
    STATEMENTS.get_or_init(|| CanonicalStatements {
        both: source_query(0.0, 1.0).sql,
        lower: source_query(0.0, f64::from(i32::MAX) + 1.0).sql,
        upper: source_query(f64::from(i32::MIN), 1.0).sql,
        all: source_query(f64::from(i32::MIN), f64::from(i32::MAX) + 1.0).sql,
        empty: source_query(1.0, 1.0).sql,
    })
}

/// Build one canonical query whose finite constants cannot fail normalization.
fn source_query(from_seconds: f64, to_seconds: f64) -> PublicScheduleHistoricalPostgresQuery {
    build_public_schedule_historical_postgres_query(PublicScheduleHistoricalQuery {
        departing_id: "0",
        arriving_id: "0",
        from_seconds,
        to_seconds,
    })
    .expect("finite canonical historical query")
}

/// Decode every selected column at its fixed PostgreSQL position and native type.
fn project(row: Row) -> Result<ForecastPostgresCrossingRow, DatabaseError> {
    let projected = ForecastPostgresCrossingRow {
        id: row.try_get(0).map_err(|_| DatabaseError::Projection)?,
        arrival_id: row.try_get(1).map_err(|_| DatabaseError::Projection)?,
        departure_delta: row.try_get(2).map_err(|_| DatabaseError::Projection)?,
        departure_id: row.try_get(3).map_err(|_| DatabaseError::Projection)?,
        departure_time: row.try_get(4).map_err(|_| DatabaseError::Projection)?,
        drive_up_capacity: row.try_get(5).map_err(|_| DatabaseError::Projection)?,
        capacity_report_updated_at: row.try_get(6).map_err(|_| DatabaseError::Projection)?,
        capacity_reporting_started_at: row.try_get(7).map_err(|_| DatabaseError::Projection)?,
        has_drive_up: row.try_get(8).map_err(|_| DatabaseError::Projection)?,
        has_reservations: row.try_get(9).map_err(|_| DatabaseError::Projection)?,
        is_cancelled: row.try_get(10).map_err(|_| DatabaseError::Projection)?,
        reservable_capacity: row.try_get(11).map_err(|_| DatabaseError::Projection)?,
        total_capacity: row.try_get(12).map_err(|_| DatabaseError::Projection)?,
        vessel_id: row.try_get(13).map_err(|_| DatabaseError::Projection)?,
        vessel_name: row.try_get(14).map_err(|_| DatabaseError::Projection)?,
    };
    let _: std::time::SystemTime = row.try_get(15).map_err(|_| DatabaseError::Projection)?;
    let _: std::time::SystemTime = row.try_get(16).map_err(|_| DatabaseError::Projection)?;
    Ok(projected)
}

/// Verify the directional half-open predicate and every nullable row wire type.
pub(super) async fn verify_disposable(database: &ReadinessDatabase) -> io::Result<()> {
    database.require_fixture()?;
    let owner = Database::new(database);
    let mut transport = owner.effects();
    let result = verify_fixture(&mut transport).await;
    owner.close().await;
    result
}

/// Run all five accepted statement shapes against the installed synthetic crossings.
async fn verify_fixture(transport: &mut Transport) -> io::Result<()> {
    let bounded = fixture_read(transport, 105.0, 110.0).await?;
    equal(
        bounded,
        vec![
            ForecastPostgresCrossingRow {
                id: 4_102,
                arrival_id: Some(9),
                departure_delta: Some(-4),
                departure_id: Some(7),
                departure_time: Some(105),
                drive_up_capacity: Some(12),
                capacity_report_updated_at: Some(101),
                capacity_reporting_started_at: Some(99),
                has_drive_up: Some(true),
                has_reservations: Some(false),
                is_cancelled: Some(false),
                reservable_capacity: Some(13),
                total_capacity: Some(25),
                vessel_id: Some("v-typed".to_owned()),
                vessel_name: Some("M/V Typed".to_owned()),
            },
            ForecastPostgresCrossingRow {
                id: 4_103,
                arrival_id: Some(9),
                departure_delta: None,
                departure_id: Some(7),
                departure_time: Some(109),
                drive_up_capacity: None,
                capacity_report_updated_at: None,
                capacity_reporting_started_at: None,
                has_drive_up: None,
                has_reservations: None,
                is_cancelled: None,
                reservable_capacity: None,
                total_capacity: None,
                vessel_id: None,
                vessel_name: None,
            },
        ],
        "bounded typed historical rows differed",
    )?;
    equal(
        fixture_ids(transport, 109.0, f64::from(i32::MAX) + 1.0).await?,
        vec![4_103, 4_104],
        "lower-bound historical rows differed",
    )?;
    equal(
        fixture_ids(transport, f64::from(i32::MIN), 105.0).await?,
        vec![4_101],
        "upper-bound historical rows differed",
    )?;
    equal(
        fixture_ids(transport, f64::from(i32::MIN), f64::from(i32::MAX) + 1.0).await?,
        vec![4_101, 4_102, 4_103, 4_104],
        "unbounded historical rows differed",
    )?;
    equal(
        fixture_ids(transport, 110.0, 110.0).await?,
        Vec::<i32>::new(),
        "empty historical rows differed",
    )
}

/// Execute one source-built fixture query through the production transport trait.
async fn fixture_read(
    transport: &mut Transport,
    from_seconds: f64,
    to_seconds: f64,
) -> io::Result<Vec<ForecastPostgresCrossingRow>> {
    let query = build_public_schedule_historical_postgres_query(PublicScheduleHistoricalQuery {
        departing_id: "7",
        arriving_id: "9",
        from_seconds,
        to_seconds,
    })
    .map_err(|_| io::Error::other("fixture historical query normalization failed"))?;
    transport
        .read_public_schedule_historical_rows(query)
        .await
        .map_err(|_| io::Error::other("fixture historical query execution failed"))
}

/// Reduce a fixture result to stable row identities without weakening transport decoding.
async fn fixture_ids(
    transport: &mut Transport,
    from_seconds: f64,
    to_seconds: f64,
) -> io::Result<Vec<i32>> {
    Ok(fixture_read(transport, from_seconds, to_seconds)
        .await?
        .into_iter()
        .map(|row| row.id)
        .collect())
}

/// Return a bounded fixture mismatch without exposing database or connection details.
fn equal<T: PartialEq>(actual: T, expected: T, message: &'static str) -> io::Result<()> {
    (actual == expected)
        .then_some(())
        .ok_or_else(|| io::Error::other(message))
}
