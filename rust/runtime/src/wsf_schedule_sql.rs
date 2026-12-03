//! Execute live WSF schedule crossing lookups on bounded PostgreSQL sessions.

use super::postgres::{Pool, QueryFailure, ReadinessDatabase};
use ferry_application::jobs::{
    forecast_postgres_crossing::ForecastPostgresCrossingRow,
    forecast_postgres_query::ForecastPostgresBind,
    wsf_schedule_provider_postgres::{
        WsfScheduleProviderPostgresQuery, WsfScheduleProviderPostgresTransport,
        build_wsf_schedule_provider_postgres_query,
    },
};
use std::{
    io,
    sync::{Arc, OnceLock},
    time::{Duration, SystemTime},
};
use tokio::{task::JoinHandle, time::Instant};
use tokio_postgres::{Row, types::ToSql};

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);

/// Own the independent pool used by prepared live-schedule crossing reads.
pub(super) struct Database {
    reads: Arc<Pool>,
}

impl Database {
    /// Reserve enough sockets for one bounded provider preparation wave.
    pub(super) fn new(database: &ReadinessDatabase) -> Arc<Self> {
        Arc::new(Self {
            reads: Arc::new(database.pool(4)),
        })
    }

    /// Give the cache owner a cloneable prepared-read transport.
    pub(super) fn transport(self: &Arc<Self>) -> Transport {
        Transport(Arc::clone(&self.reads))
    }

    /// Close retained sessions after every schedule operation has drained.
    pub(super) async fn close(&self) {
        self.reads.close().await;
    }
}

/// Start sibling schedule reads immediately without sharing a checked-out session.
#[derive(Clone)]
pub(super) struct Transport(Arc<Pool>);

/// Preserve local validation, query and task failures at the adapter boundary.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum DatabaseError {
    InvalidQuery,
    Projection,
    Query(QueryFailure),
    Task,
    Unavailable,
}

impl WsfScheduleProviderPostgresTransport for Transport {
    type Pending = JoinHandle<Result<Option<ForecastPostgresCrossingRow>, DatabaseError>>;
    type Error = DatabaseError;

    /// Start the physical checkout and query before the caller prepares its next crossing.
    fn start_wsf_schedule_crossing(
        &mut self,
        query: WsfScheduleProviderPostgresQuery,
    ) -> Result<Self::Pending, Self::Error> {
        validate_query(&query)?;
        let reads = Arc::clone(&self.0);
        Ok(tokio::spawn(async move { read(&reads, query).await }))
    }

    /// Join one already-started read without serializing sibling initiation.
    async fn finish_wsf_schedule_crossing<'a>(
        &'a mut self,
        pending: Self::Pending,
    ) -> Result<Option<ForecastPostgresCrossingRow>, Self::Error>
    where
        Self::Pending: 'a,
    {
        pending.await.map_err(|_| DatabaseError::Task)?
    }
}

/// Execute one validated generated query inside a single absolute deadline.
async fn read(
    reads: &Pool,
    query: WsfScheduleProviderPostgresQuery,
) -> Result<Option<ForecastPostgresCrossingRow>, DatabaseError> {
    let deadline = Instant::now() + OPERATION_LIMIT;
    let lease = tokio::time::timeout_at(deadline, reads.checkout())
        .await
        .map_err(|_| DatabaseError::Unavailable)?
        .ok_or(DatabaseError::Unavailable)?;
    let row = match &query.binds {
        [
            ForecastPostgresBind::Text(departure),
            ForecastPostgresBind::Text(arrival),
            ForecastPostgresBind::Int4(time),
        ] => {
            let parameters: [&(dyn ToSql + Sync); 3] = [departure, arrival, time];
            lease
                .bounded(deadline, lease.client().query_opt(query.sql, &parameters))
                .await
                .map_err(DatabaseError::Query)?
        }
        [
            ForecastPostgresBind::Text(departure),
            ForecastPostgresBind::Text(arrival),
            ForecastPostgresBind::Text(time),
        ] => {
            let parameters: [&(dyn ToSql + Sync); 3] = [departure, arrival, time];
            lease
                .bounded(deadline, lease.client().query_opt(query.sql, &parameters))
                .await
                .map_err(DatabaseError::Query)?
        }
        _ => return Err(DatabaseError::InvalidQuery),
    };
    let projected = row.map(project).transpose();
    // only a fully decoded result may return its socket to the pool
    match projected {
        Ok(row) => {
            reads.release(lease);
            Ok(row)
        }
        Err(error) => Err(error),
    }
}

/// Accept only the two SQL and typed-bind shapes emitted by the source adapter.
fn validate_query(query: &WsfScheduleProviderPostgresQuery) -> Result<(), DatabaseError> {
    let statements = canonical_statements();
    let valid = matches!(
        &query.binds,
        [ForecastPostgresBind::Text(_), ForecastPostgresBind::Text(_), ForecastPostgresBind::Int4(_)]
            if query.sql == statements.int4
    ) || matches!(
        &query.binds,
        [ForecastPostgresBind::Text(_), ForecastPostgresBind::Text(_), ForecastPostgresBind::Text(_)]
            if query.sql == statements.numeric
    );
    // refuse arbitrary SQL even when a caller constructs the public query value directly
    if valid {
        Ok(())
    } else {
        Err(DatabaseError::InvalidQuery)
    }
}

struct CanonicalStatements {
    int4: &'static str,
    numeric: &'static str,
}

/// Derive canonical statement identities from the application owner once per process.
fn canonical_statements() -> &'static CanonicalStatements {
    static STATEMENTS: OnceLock<CanonicalStatements> = OnceLock::new();
    // finite constants make both source query forms infallible
    STATEMENTS.get_or_init(|| CanonicalStatements {
        int4: source_query(0.0).sql,
        numeric: source_query(0.5).sql,
    })
}

/// Build one canonical source query without duplicating its SQL text.
fn source_query(departure_time: f64) -> WsfScheduleProviderPostgresQuery {
    build_wsf_schedule_provider_postgres_query("0", "0", departure_time)
        .expect("finite canonical WSF schedule query")
}

/// Decode every selected crossing column and validate the ignored audit timestamps.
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
    let _: SystemTime = row.try_get(15).map_err(|_| DatabaseError::Projection)?;
    let _: SystemTime = row.try_get(16).map_err(|_| DatabaseError::Projection)?;
    Ok(projected)
}

/// Exercise both generated SQL forms against the disposable crossing fixture.
pub(super) async fn verify_disposable(database: &ReadinessDatabase) -> io::Result<()> {
    database.require_fixture()?;
    let owner = Database::new(database);
    let mut transport = owner.transport();
    let integer = lookup(&mut transport, 105.0).await?;
    let numeric = lookup(&mut transport, 105.5).await?;
    owner.close().await;
    // the shared fixture has one exact integer row and no fractional timestamp row
    if integer.as_ref().map(|row| row.id) != Some(4_102) || numeric.is_some() {
        return Err(io::Error::other("WSF schedule SQL fixture mismatch"));
    }
    Ok(())
}

/// Start and finish one fixture lookup through the actual prepared transport trait.
async fn lookup(
    transport: &mut Transport,
    departure_time: f64,
) -> io::Result<Option<ForecastPostgresCrossingRow>> {
    let query = build_wsf_schedule_provider_postgres_query("7", "9", departure_time)
        .map_err(|_| io::Error::other("fixture query rejected"))?;
    let pending = transport
        .start_wsf_schedule_crossing(query)
        .map_err(|_| io::Error::other("fixture query failed to start"))?;
    transport
        .finish_wsf_schedule_crossing(pending)
        .await
        .map_err(|_| io::Error::other("fixture query failed"))
}
