//! Execute WSF short-refresh writes through bounded, fenced PostgreSQL owners.

use super::postgres::{Lease, Pool, QueryFailure, ReadinessDatabase};
use bytes::BytesMut;
use ferry_application::{
    jobs::{
        wsf_capacity_group_async::{
            WsfCapacityGroupCommitSettlement, WsfCapacityGroupTransactionOwner,
        },
        wsf_capacity_refresh::CapacityReportingState,
        wsf_capacity_transaction::{CapacityObservation, CapacityObservationSourceKind},
        wsf_corrected_departure_cache_sql::{
            WsfCorrectedDepartureCacheSqlBarrier, WsfCorrectedDepartureCacheSqlError,
            WsfCorrectedDepartureCacheSqlTask,
        },
        wsf_normal_route_vessels::NormalRouteVesselAssignment,
    },
    persistence::{
        leaderboard_vessel_snapshot_sql::{
            LEADERBOARD_VESSEL_SNAPSHOT_DEPLOYMENT_SQL,
            LEADERBOARD_VESSEL_SNAPSHOT_GLOBAL_COVERAGE_SQL,
            LEADERBOARD_VESSEL_SNAPSHOT_SAILING_COVERAGE_SQL,
            LEADERBOARD_VESSEL_SNAPSHOT_UPSERT_SQL, LeaderboardVesselSnapshotCommandResult,
            LeaderboardVesselSnapshotDeploymentRow, LeaderboardVesselSnapshotGlobalSqlRow,
            LeaderboardVesselSnapshotSailingSqlRow, LeaderboardVesselSnapshotSqlNumber,
            LeaderboardVesselSnapshotSqlTransport, LeaderboardVesselSnapshotSqlTransportErrorKind,
            LeaderboardVesselSnapshotSqlUpsertParams, LeaderboardVesselSnapshotUpsertResult,
        },
        normal_route_vessel_sql::{
            NormalRouteVesselSqlRow, NormalRouteVesselSqlTransport, NormalVesselBind,
            NormalVesselUpdate, NormalVesselWriteRole, persist_normal_route_assignments,
        },
        wsf_capacity_crossing_sql::{
            WSF_CAPACITY_CROSSING_FIND_SQL, WsfCapacityCrossingCommandResult,
            WsfCapacityCrossingCreateTimestamps, WsfCapacityCrossingRepairParams,
            WsfCapacityCrossingRouteParams, WsfCapacityCrossingRow, WsfCapacityCrossingSqlBind,
            WsfCapacityCrossingSqlTransport, WsfCapacityCrossingStatement,
            WsfCapacityCrossingTimestamp,
        },
        wsf_capacity_observation_insert::{
            CapacityObservationInsertBind, CapacityObservationInsertPlan,
            CapacityObservationInsertTransport, plan_capacity_observation_insert,
        },
        wsf_corrected_departure_sql::{
            WSF_CORRECTED_DEPARTURE_UPDATE_SQL, WsfCorrectedDepartureSqlBind,
            WsfCorrectedDepartureSqlError, WsfCorrectedDepartureSqlTransport,
            WsfCorrectedDepartureStatement, WsfCorrectedDepartureTimestamp,
        },
    },
};
use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{Instant, timeout_at};
use tokio_postgres::{
    Row,
    error::SqlState,
    types::{FromSql, IsNull, ToSql, Type, to_sql_checked},
};

const QUERY_LIMIT: Duration = Duration::from_secs(5);

/// Classify only errors needed by the application persistence policies.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DatabaseError {
    Driver,
    InvalidBind,
    MissingRelation,
    Projection,
    Revoked,
    Timeout,
    Unavailable,
}

/// Own all short-refresh pools without opening a socket before an admitted operation.
pub(super) struct Database {
    capacity: Arc<Pool>,
    corrections: Arc<Pool>,
    normal_routes: Arc<Pool>,
    snapshots: Arc<Pool>,
}

impl Database {
    /// Reserve independent physical budgets for capacity, correction, and snapshot effects.
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self {
            capacity: Arc::new(database.pool(2)),
            corrections: Arc::new(database.pool(4)),
            normal_routes: Arc::new(database.pool(4)),
            snapshots: Arc::new(database.pool(2)),
        }
    }

    /// Bind one operation fence to all capacity group transactions.
    pub(super) fn capacity(&self, fence: Arc<AtomicBool>) -> CapacityPersistence {
        CapacityPersistence {
            fence,
            pool: Arc::clone(&self.capacity),
        }
    }

    /// Bind one operation fence to every corrected-departure update.
    pub(super) fn corrections(&self, fence: Arc<AtomicBool>) -> CorrectionTransport {
        CorrectionTransport {
            fence,
            pool: Arc::clone(&self.corrections),
        }
    }

    /// Bind one operation fence to the daily normal-route assignment transport.
    pub(super) fn normal_routes(&self, fence: Arc<AtomicBool>) -> NormalRouteTransport {
        NormalRouteTransport {
            fence,
            pending: Vec::new(),
            pool: Arc::clone(&self.normal_routes),
        }
    }

    /// Bind one operation fence to snapshot deployment, upsert, and prune statements.
    pub(super) fn snapshots(&self, fence: Arc<AtomicBool>) -> SnapshotTransport {
        SnapshotTransport {
            fence,
            pool: Arc::clone(&self.snapshots),
        }
    }

    /// Retire every idle short-refresh connection on its owning runtime.
    pub(super) async fn close(&self) {
        self.capacity.close().await;
        self.corrections.close().await;
        self.normal_routes.close().await;
        self.snapshots.close().await;
    }
}

/// Exercise correction, snapshot, observation, and Crossing transaction owners on a fixture.
pub(super) async fn verify_disposable(database: &ReadinessDatabase) -> std::io::Result<()> {
    database.require_fixture()?;
    let owner = Database::new(database);
    let fence = Arc::new(AtomicBool::new(true));
    let mut corrections = owner.corrections(Arc::clone(&fence));
    corrections
        .start_update(WsfCorrectedDepartureStatement {
            sql: WSF_CORRECTED_DEPARTURE_UPDATE_SQL,
            binds: [
                WsfCorrectedDepartureSqlBind::Integer(-6),
                WsfCorrectedDepartureSqlBind::Timestamp(WsfCorrectedDepartureTimestamp {
                    unix_micros: unix_micros(),
                }),
                WsfCorrectedDepartureSqlBind::Integer(4_102),
            ],
        })
        .await
        .map_err(|_| std::io::Error::other("corrected departure fixture failed"))?;

    let mut snapshots = owner.snapshots(Arc::clone(&fence));
    let deployed = snapshots
        .query_deployment(LEADERBOARD_VESSEL_SNAPSHOT_DEPLOYMENT_SQL)
        .await
        .map_err(|_| std::io::Error::other("snapshot deployment fixture failed"))?;
    // fixture verification requires the real optional migration to be installed
    if !deployed.first().is_some_and(|row| row.table_name.is_some()) {
        return Err(std::io::Error::other("snapshot fixture migration missing"));
    }
    let minute = 1_800_000_000_000_i64;
    let upsert = snapshots
        .upsert(
            LEADERBOARD_VESSEL_SNAPSHOT_UPSERT_SQL,
            LeaderboardVesselSnapshotSqlUpsertParams {
                vessel_id: "74",
                sailing_id: Some("7-9-1800000000"),
                minute_bucket_start_ms: minute,
                source_observed_at_ms: minute + 1_000,
                received_at_ms: minute + 2_000,
                retain_until_ms: minute + 24 * 60 * 60 * 1_000,
                latitude: 47.6,
                longitude: -122.3,
                is_at_dock: false,
                in_service: true,
                in_maintenance: false,
                departing_terminal_id: 7,
                arriving_terminal_id: Some(9),
                departed_at_seconds: Some(1_800_000_000),
                speed_knots: 12.5,
                heading_degrees: 90.0,
            },
        )
        .await
        .map_err(|_| std::io::Error::other("snapshot upsert fixture failed"))?;
    let global = snapshots
        .query_global_coverage(LEADERBOARD_VESSEL_SNAPSHOT_GLOBAL_COVERAGE_SQL)
        .await
        .map_err(|_| std::io::Error::other("snapshot global fixture failed"))?;
    let sailing = snapshots
        .query_sailing_coverage(LEADERBOARD_VESSEL_SNAPSHOT_SAILING_COVERAGE_SQL)
        .await
        .map_err(|_| std::io::Error::other("snapshot sailing fixture failed"))?;
    if upsert.returned_rows != 1 || global.len() != 1 || sailing.len() != 1 {
        return Err(std::io::Error::other(
            "snapshot fixture projection mismatch",
        ));
    }

    let mut capacity = owner.capacity(Arc::clone(&fence));
    let mut transaction = capacity
        .begin_capacity_group()
        .await
        .map_err(|_| std::io::Error::other("capacity fixture begin failed"))?;
    let crossing = capacity
        .find_crossing(
            &mut transaction,
            WSF_CAPACITY_CROSSING_FIND_SQL,
            WsfCapacityCrossingRouteParams {
                arrival_id: 9,
                departure_id: 7,
                departure_time: 105,
            },
        )
        .await
        .map_err(|_| std::io::Error::other("capacity fixture crossing failed"))?;
    let observations = [fixture_observation()];
    let CapacityObservationInsertPlan::Statement(observation) =
        plan_capacity_observation_insert(&observations)
            .map_err(|_| std::io::Error::other("capacity fixture observation plan failed"))?
    else {
        return Err(std::io::Error::other(
            "capacity fixture observation unexpectedly skipped",
        ));
    };
    transaction
        .execute(observation.sql(), observation.binds())
        .await
        .map_err(|_| std::io::Error::other("capacity fixture observation failed"))?;
    let committed = capacity.commit_capacity_group(transaction).await;
    if crossing.first().map(|row| row.id) != Some(4_102)
        || committed != WsfCapacityGroupCommitSettlement::Committed
    {
        return Err(std::io::Error::other("capacity fixture commit mismatch"));
    }
    let mut normal_routes = owner.normal_routes(Arc::clone(&fence));
    persist_normal_route_assignments(
        &mut normal_routes,
        "7",
        &[fixture_normal_route_assignment()],
    )
    .await
    .map_err(|_| std::io::Error::other("normal-route fixture persistence failed"))?;
    normal_routes
        .settle_pending()
        .await
        .map_err(|_| std::io::Error::other("normal-route fixture update drain failed"))?;
    owner.close().await;
    Ok(())
}

/// Return one immutable direct observation for canonical insert planning.
fn fixture_observation() -> CapacityObservation {
    CapacityObservation {
        allocation_group_id: Some("b18f36ba-7271-4d7d-862f-ca701ece947a".to_owned()),
        arrival_id: "9".to_owned(),
        departure_estimate_drive_up_spaces: None,
        departure_id: "7".to_owned(),
        departure_time: 105,
        drive_up_displayed: true,
        drive_up_spaces: Some(12.0),
        forecast_full_probability: None,
        forecast_full_risk: None,
        forecast_source: None,
        is_cancelled: false,
        max_space_count: Some(25.0),
        model_input_schema_version: "capacity-input-v1".to_owned(),
        poll_id: "1f5c28b5-d160-458a-9ce4-fa988bbe083b".to_owned(),
        projected_departure_at: 105_000.0,
        provider_reported_at: None,
        received_at: 106,
        repair_reason: None,
        reporting_started_at_receipt: Some(99.0),
        reporting_state_at_receipt: CapacityReportingState::Active,
        reservable_displayed: true,
        reservable_spaces: Some(13.0),
        source_kind: CapacityObservationSourceKind::WsfDirect,
        trigger_allocation_group_id: None,
        trigger_poll_id: None,
        usable_for_fill_label: true,
        vessel_id: Some("74".to_owned()),
    }
}

/// Return one complete inferred normal-route model row for physical fixture persistence.
fn fixture_normal_route_assignment() -> NormalRouteVesselAssignment {
    NormalRouteVesselAssignment {
        calculated_at: 1_800_000_000,
        days_observed: 21,
        inference_notes: "observed 21 of 28 sampled days; normal threshold 21".to_owned(),
        is_normal: true,
        observed_dates: vec!["2027-01-01".to_owned()],
        positions: vec![1.0],
        route_id: "7".to_owned(),
        sailings_observed: 21,
        sample_days: 28,
        sample_end_date: "2027-01-28".to_owned(),
        sample_start_date: "2027-01-01".to_owned(),
        vessel_id: "74".to_owned(),
        vessel_name: "Fixture Vessel".to_owned(),
    }
}

/// Execute the daily normal-route model writes through a bounded fenced pool.
pub(super) struct NormalRouteTransport {
    fence: Arc<AtomicBool>,
    pending: Vec<tokio::task::JoinHandle<Result<(), DatabaseError>>>,
    pool: Arc<Pool>,
}

impl NormalRouteTransport {
    /// Settle every source-detached first update before returning operation custody.
    pub(super) async fn settle_pending(&mut self) -> Result<(), DatabaseError> {
        let pending = std::mem::take(&mut self.pending);
        // every started update retains custody through a definitive driver result
        for task in pending {
            task.await.map_err(|_| DatabaseError::Driver)??;
        }
        Ok(())
    }
}

impl NormalRouteVesselSqlTransport for NormalRouteTransport {
    type Error = DatabaseError;
    type UpdateReceipt = Pin<Box<dyn Future<Output = Result<(), Self::Error>> + Send + 'static>>;

    /// Execute one fixed delete or create statement after converting every typed bind.
    fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [NormalVesselBind],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        async move { normal_route_execute(&self.pool, &self.fence, sql, binds).await }
    }

    /// Project one exact route and vessel assignment from the physical model row.
    fn find<'a>(
        &'a mut self,
        sql: &'static str,
        route_id: &'a str,
        vessel_id: &'a str,
    ) -> impl Future<Output = Result<Option<NormalRouteVesselSqlRow>, Self::Error>> + Send + 'a
    {
        async move { normal_route_find(&self.pool, &self.fence, sql, route_id, vessel_id).await }
    }

    /// Sample the installed model millisecond clock immediately before each write.
    fn model_timestamp_millis(&mut self) -> i64 {
        epoch_millis()
    }

    /// Start the source's detached or awaited update before returning its owned receipt.
    fn issue_update(
        &mut self,
        role: NormalVesselWriteRole,
        statement: Arc<NormalVesselUpdate>,
    ) -> Self::UpdateReceipt {
        let pool = Arc::clone(&self.pool);
        let fence = Arc::clone(&self.fence);
        let task = tokio::spawn(async move {
            normal_route_update(&pool, &fence, &statement.sql, &statement.binds).await
        });
        match role {
            NormalVesselWriteRole::DetachedUpdate => {
                // the transport retains the join even when the source drops its receipt
                self.pending.push(task);
                Box::pin(async { Ok(()) })
            }
            NormalVesselWriteRole::AwaitedSave => {
                Box::pin(async move { task.await.map_err(|_| DatabaseError::Driver)? })
            }
        }
    }
}

/// Preserve a JSON or JSONB payload without enabling an implicit driver feature.
#[derive(Debug)]
struct SqlJson(Vec<u8>);

impl ToSql for SqlJson {
    /// Encode the already validated JSON value in the server-requested wire representation.
    fn to_sql(
        &self,
        ty: &Type,
        out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        // JSONB adds one protocol version byte before the JSON text
        if *ty == Type::JSONB {
            out.extend_from_slice(&[1]);
        }
        out.extend_from_slice(&self.0);
        Ok(IsNull::No)
    }

    /// Accept only PostgreSQL's two JSON storage types.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::JSON || *ty == Type::JSONB
    }

    to_sql_checked!();
}

impl<'a> FromSql<'a> for SqlJson {
    /// Decode JSON text while removing the required JSONB version byte.
    fn from_sql(
        ty: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        let value = if *ty == Type::JSONB {
            // only version one is defined by the PostgreSQL binary protocol
            if raw.first() != Some(&1) {
                return Err(Box::new(std::io::Error::other("invalid JSONB version")));
            }
            &raw[1..]
        } else {
            raw
        };
        Ok(Self(value.to_vec()))
    }

    /// Accept only PostgreSQL's two JSON storage types.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::JSON || *ty == Type::JSONB
    }
}

enum NormalValue {
    Boolean(bool),
    Integer(i32),
    Json(SqlJson),
    Text(String),
    TextArray(Vec<String>),
    Timestamp(SystemTime),
}

impl NormalValue {
    /// Borrow the concrete driver value without erasing its PostgreSQL scalar domain.
    fn parameter(&self) -> &(dyn ToSql + Sync) {
        match self {
            Self::Boolean(value) => value,
            Self::Integer(value) => value,
            Self::Json(value) => value,
            Self::Text(value) => value,
            Self::TextArray(value) => value,
            Self::Timestamp(value) => value,
        }
    }
}

/// Convert one complete model bind vector before opening a database session.
fn normal_values(binds: &[NormalVesselBind]) -> Result<Vec<NormalValue>, DatabaseError> {
    binds
        .iter()
        .map(|bind| match bind {
            NormalVesselBind::Integer(value) => Ok(NormalValue::Integer(*value)),
            NormalVesselBind::Boolean(value) => Ok(NormalValue::Boolean(*value)),
            NormalVesselBind::Text(value) => Ok(NormalValue::Text(value.clone())),
            NormalVesselBind::TextArray(value) => Ok(NormalValue::TextArray(value.clone())),
            NormalVesselBind::JsonPositions(value) => serde_json::to_vec(value)
                .map(SqlJson)
                .map(NormalValue::Json)
                .map_err(|_| DatabaseError::InvalidBind),
            NormalVesselBind::JsonDates(value) => serde_json::to_vec(value)
                .map(SqlJson)
                .map(NormalValue::Json)
                .map_err(|_| DatabaseError::InvalidBind),
            NormalVesselBind::TimestampMillis(value) => {
                system_time_millis(*value).map(NormalValue::Timestamp)
            }
        })
        .collect()
}

/// Run one fixed normal-route delete or create with a complete query receipt.
async fn normal_route_execute(
    pool: &Pool,
    fence: &AtomicBool,
    sql: &'static str,
    binds: &[NormalVesselBind],
) -> Result<(), DatabaseError> {
    let values = normal_values(binds)?;
    normal_route_query(pool, fence, sql, &values).await
}

/// Run one generated update whose identifiers were fixed by the application planner.
async fn normal_route_update(
    pool: &Pool,
    fence: &AtomicBool,
    sql: &str,
    binds: &[NormalVesselBind],
) -> Result<(), DatabaseError> {
    let values = normal_values(binds)?;
    normal_route_query(pool, fence, sql, &values).await
}

/// Execute one normal-route mutation and release only its confirmed complete session.
async fn normal_route_query(
    pool: &Pool,
    fence: &AtomicBool,
    sql: &str,
    values: &[NormalValue],
) -> Result<(), DatabaseError> {
    require_fence(fence)?;
    let deadline = Instant::now() + QUERY_LIMIT;
    let lease = checkout(pool, deadline).await?;
    require_fence(fence)?;
    let parameters = values
        .iter()
        .map(NormalValue::parameter)
        .collect::<Vec<_>>();
    lease
        .bounded(deadline, lease.client().query(sql, &parameters))
        .await
        .map_err(query_error)?;
    require_fence(fence)?;
    pool.release(lease);
    Ok(())
}

/// Read one complete normal-route assignment through its unique route/vessel identity.
async fn normal_route_find(
    pool: &Pool,
    fence: &AtomicBool,
    sql: &'static str,
    route_id: &str,
    vessel_id: &str,
) -> Result<Option<NormalRouteVesselSqlRow>, DatabaseError> {
    require_fence(fence)?;
    let deadline = Instant::now() + QUERY_LIMIT;
    let lease = checkout(pool, deadline).await?;
    require_fence(fence)?;
    let rows = lease
        .bounded(
            deadline,
            lease.client().query(sql, &[&route_id, &vessel_id]),
        )
        .await
        .map_err(query_error)?;
    require_fence(fence)?;
    let row = match rows.as_slice() {
        [] => None,
        [row] => Some(normal_route_row(row)?),
        _ => return Err(DatabaseError::Projection),
    };
    pool.release(lease);
    Ok(row)
}

/// Decode the complete model projection without manufacturing default JSON values.
fn normal_route_row(row: &Row) -> Result<NormalRouteVesselSqlRow, DatabaseError> {
    let positions = row
        .try_get::<_, SqlJson>(9)
        .map_err(|_| DatabaseError::Projection)?;
    let observed_dates = row
        .try_get::<_, SqlJson>(10)
        .map_err(|_| DatabaseError::Projection)?;
    Ok(NormalRouteVesselSqlRow {
        id: row.try_get(0).map_err(|_| DatabaseError::Projection)?,
        assignment:
            ferry_application::jobs::wsf_normal_route_vessels::NormalRouteVesselAssignment {
                route_id: row.try_get(1).map_err(|_| DatabaseError::Projection)?,
                vessel_id: row.try_get(2).map_err(|_| DatabaseError::Projection)?,
                vessel_name: row.try_get(3).map_err(|_| DatabaseError::Projection)?,
                is_normal: row.try_get(4).map_err(|_| DatabaseError::Projection)?,
                sample_start_date: row.try_get(5).map_err(|_| DatabaseError::Projection)?,
                sample_end_date: row.try_get(6).map_err(|_| DatabaseError::Projection)?,
                sample_days: usize::try_from(
                    row.try_get::<_, i32>(7)
                        .map_err(|_| DatabaseError::Projection)?,
                )
                .map_err(|_| DatabaseError::Projection)?,
                days_observed: usize::try_from(
                    row.try_get::<_, i32>(8)
                        .map_err(|_| DatabaseError::Projection)?,
                )
                .map_err(|_| DatabaseError::Projection)?,
                sailings_observed: usize::try_from(
                    row.try_get::<_, i32>(11)
                        .map_err(|_| DatabaseError::Projection)?,
                )
                .map_err(|_| DatabaseError::Projection)?,
                positions: serde_json::from_slice(&positions.0)
                    .map_err(|_| DatabaseError::Projection)?,
                observed_dates: serde_json::from_slice(&observed_dates.0)
                    .map_err(|_| DatabaseError::Projection)?,
                calculated_at: i64::from(
                    row.try_get::<_, i32>(12)
                        .map_err(|_| DatabaseError::Projection)?,
                ),
                inference_notes: row.try_get(13).map_err(|_| DatabaseError::Projection)?,
            },
    })
}

/// Settle the legacy correction hook without replaying already-awaited async tasks.
pub(super) struct CorrectionBarrier;

impl<F, T> WsfCorrectedDepartureCacheSqlBarrier<F, T> for CorrectionBarrier
where
    F: Future<Output = Result<(), WsfCorrectedDepartureSqlError<T>>>,
{
    type Error = ();

    /// Join only the legacy caller's transferred task set on the current runtime.
    fn await_tasks(
        &mut self,
        tasks: Vec<WsfCorrectedDepartureCacheSqlTask<F, T, Self::Error>>,
    ) -> Result<(), WsfCorrectedDepartureCacheSqlError<T, Self::Error>> {
        // the production async vessel actor settles tasks directly and never enters this hook
        if tasks.is_empty() {
            return Ok(());
        }
        Err(WsfCorrectedDepartureCacheSqlError::Barrier(()))
    }
}

/// Start one corrected-departure update only while the scheduler operation remains current.
pub(super) struct CorrectionTransport {
    fence: Arc<AtomicBool>,
    pool: Arc<Pool>,
}

impl WsfCorrectedDepartureSqlTransport for CorrectionTransport {
    type Error = DatabaseError;
    type UpdateTask = Pin<
        Box<dyn Future<Output = Result<(), WsfCorrectedDepartureSqlError<Self::Error>>> + Send>,
    >;

    /// Sample the Sequelize-compatible update timestamp at statement construction.
    fn timestamp_now(&mut self) -> WsfCorrectedDepartureTimestamp {
        WsfCorrectedDepartureTimestamp {
            unix_micros: unix_micros(),
        }
    }

    /// Transfer one bounded update future to the correction aggregate barrier.
    fn start_update(&mut self, statement: WsfCorrectedDepartureStatement) -> Self::UpdateTask {
        let fence = Arc::clone(&self.fence);
        let pool = Arc::clone(&self.pool);
        Box::pin(async move {
            correction_update(&pool, &fence, statement)
                .await
                .map_err(WsfCorrectedDepartureSqlError::Transport)
        })
    }
}

/// Execute one correction without returning an uncertain or revoked session to the pool.
async fn correction_update(
    pool: &Pool,
    fence: &AtomicBool,
    statement: WsfCorrectedDepartureStatement,
) -> Result<(), DatabaseError> {
    require_fence(fence)?;
    let deadline = Instant::now() + QUERY_LIMIT;
    let lease = checkout(pool, deadline).await?;
    require_fence(fence)?;
    let [
        WsfCorrectedDepartureSqlBind::Integer(departure_delta),
        WsfCorrectedDepartureSqlBind::Timestamp(updated_at),
        WsfCorrectedDepartureSqlBind::Integer(id),
    ] = statement.binds
    else {
        return Err(DatabaseError::InvalidBind);
    };
    let updated_at = system_time(updated_at.unix_micros)?;
    lease
        .bounded(
            deadline,
            lease
                .client()
                .execute(statement.sql, &[&departure_delta, &updated_at, &id]),
        )
        .await
        .map_err(query_error)?;
    // an update observed after revocation cannot be claimed or permit session reuse
    require_fence(fence)?;
    pool.release(lease);
    Ok(())
}

/// Own one fenced capacity transaction factory.
pub(super) struct CapacityPersistence {
    fence: Arc<AtomicBool>,
    pool: Arc<Pool>,
}

/// Keep the checked-out session until one explicit commit or rollback settles.
pub(super) struct CapacityTransaction {
    deadline: Instant,
    fence: Arc<AtomicBool>,
    lease: Option<Lease>,
}

impl WsfCapacityGroupTransactionOwner for CapacityPersistence {
    type BeginError = DatabaseError;
    type CommitError = DatabaseError;
    type RollbackError = DatabaseError;
    type BeginFuture<'a> =
        Pin<Box<dyn Future<Output = Result<Self::Transaction, Self::BeginError>> + 'a>>;
    type CommitFuture<'a> =
        Pin<Box<dyn Future<Output = WsfCapacityGroupCommitSettlement<Self::CommitError>> + 'a>>;
    type RollbackFuture<'a> = Pin<Box<dyn Future<Output = Result<(), Self::RollbackError>> + 'a>>;

    /// Begin one physical transaction after checking the shared owner fence.
    fn begin_capacity_group(&mut self) -> Self::BeginFuture<'_> {
        Box::pin(async move {
            require_fence(&self.fence)?;
            let deadline = Instant::now() + QUERY_LIMIT;
            let lease = checkout(&self.pool, deadline).await?;
            lease
                .bounded(deadline, lease.client().batch_execute("BEGIN"))
                .await
                .map_err(query_error)?;
            // rollback rather than expose a transaction begun after owner loss
            if require_fence(&self.fence).is_err() {
                let _ = lease
                    .bounded(deadline, lease.client().batch_execute("ROLLBACK"))
                    .await;
                return Err(DatabaseError::Revoked);
            }
            Ok(CapacityTransaction {
                deadline,
                fence: Arc::clone(&self.fence),
                lease: Some(lease),
            })
        })
    }

    /// Sample both Sequelize timestamps from one wall-clock observation.
    fn crossing_create_timestamps(&mut self) -> WsfCapacityCrossingCreateTimestamps {
        let timestamp = WsfCapacityCrossingTimestamp {
            unix_micros: unix_micros(),
        };
        WsfCapacityCrossingCreateTimestamps {
            created_at: timestamp,
            updated_at: timestamp,
        }
    }

    /// Sample the exact timestamp at each accepted update call site.
    fn crossing_updated_at(&mut self) -> WsfCapacityCrossingTimestamp {
        WsfCapacityCrossingTimestamp {
            unix_micros: unix_micros(),
        }
    }

    /// Commit only under a current fence and release only a confirmed healthy session.
    fn commit_capacity_group(
        &mut self,
        mut transaction: Self::Transaction,
    ) -> Self::CommitFuture<'_> {
        Box::pin(async move {
            let Some(lease) = transaction.lease.take() else {
                return WsfCapacityGroupCommitSettlement::Failed(DatabaseError::Unavailable);
            };
            // revoked work must first attempt a real rollback
            if require_fence(&transaction.fence).is_err() {
                let settled = lease
                    .bounded(
                        transaction.deadline,
                        lease.client().batch_execute("ROLLBACK"),
                    )
                    .await;
                if settled.is_ok() {
                    self.pool.release(lease);
                    return WsfCapacityGroupCommitSettlement::Failed(DatabaseError::Revoked);
                }
                return WsfCapacityGroupCommitSettlement::Unknown(DatabaseError::Revoked);
            }
            match lease
                .bounded(transaction.deadline, lease.client().batch_execute("COMMIT"))
                .await
            {
                Ok(()) => {
                    self.pool.release(lease);
                    WsfCapacityGroupCommitSettlement::Committed
                }
                Err(QueryFailure::DeadlineCancelled) => {
                    WsfCapacityGroupCommitSettlement::Failed(DatabaseError::Timeout)
                }
                Err(error) => WsfCapacityGroupCommitSettlement::Unknown(query_error(error)),
            }
        })
    }

    /// Roll back one rejected group and release only its confirmed terminal session.
    fn rollback_capacity_group(
        &mut self,
        mut transaction: Self::Transaction,
    ) -> Self::RollbackFuture<'_> {
        Box::pin(async move {
            let lease = transaction.lease.take().ok_or(DatabaseError::Unavailable)?;
            lease
                .bounded(
                    transaction.deadline,
                    lease.client().batch_execute("ROLLBACK"),
                )
                .await
                .map_err(query_error)?;
            self.pool.release(lease);
            Ok(())
        })
    }
}

impl WsfCapacityCrossingSqlTransport for CapacityPersistence {
    type Error = DatabaseError;
    type Transaction = CapacityTransaction;
    type SavepointFuture<'a> = Pin<Box<dyn Future<Output = Result<(), Self::Error>> + 'a>>;
    type FindFuture<'a> =
        Pin<Box<dyn Future<Output = Result<Vec<WsfCapacityCrossingRow>, Self::Error>> + 'a>>;
    type InsertFuture<'a> =
        Pin<Box<dyn Future<Output = Result<Vec<WsfCapacityCrossingRow>, Self::Error>> + 'a>>;
    type UpdateFuture<'a> =
        Pin<Box<dyn Future<Output = Result<Vec<WsfCapacityCrossingRow>, Self::Error>> + 'a>>;
    type RepairFuture<'a> =
        Pin<Box<dyn Future<Output = Result<WsfCapacityCrossingCommandResult, Self::Error>> + 'a>>;

    /// Reproduce the source savepoint before each nonunique find-or-create lookup.
    fn begin_find_or_create_savepoint<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
    ) -> Self::SavepointFuture<'a> {
        Box::pin(async move {
            let deadline = transaction.deadline;
            let lease = capacity_lease(transaction)?;
            lease
                .bounded(
                    deadline,
                    lease
                        .client()
                        .batch_execute("SAVEPOINT wsf_capacity_find_or_create"),
                )
                .await
                .map_err(query_error)
        })
    }

    /// Select the source's first arbitrary matching crossing row.
    fn find_crossing<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        params: WsfCapacityCrossingRouteParams,
    ) -> Self::FindFuture<'a> {
        Box::pin(async move {
            let deadline = transaction.deadline;
            let lease = capacity_lease(transaction)?;
            let rows = lease
                .bounded(
                    deadline,
                    lease.client().query(
                        sql,
                        &[
                            &params.arrival_id,
                            &params.departure_id,
                            &params.departure_time,
                        ],
                    ),
                )
                .await
                .map_err(query_error)?;
            rows.into_iter().map(project_crossing).collect()
        })
    }

    /// Execute one generated closed-column insert and return its complete row.
    fn insert_crossing<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        statement: &'a WsfCapacityCrossingStatement<'a>,
    ) -> Self::InsertFuture<'a> {
        Box::pin(capacity_statement(transaction, statement))
    }

    /// Execute one generated primary-key update and return its complete row.
    fn update_crossing_by_id<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        statement: &'a WsfCapacityCrossingStatement<'a>,
    ) -> Self::UpdateFuture<'a> {
        Box::pin(capacity_statement(transaction, statement))
    }

    /// Apply the exact duplicate-key predecessor repair inside the current transaction.
    fn repair_predecessors<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        params: WsfCapacityCrossingRepairParams,
    ) -> Self::RepairFuture<'a> {
        Box::pin(async move {
            let deadline = transaction.deadline;
            let lease = capacity_lease(transaction)?;
            let updated_at = system_time(params.updated_at.unix_micros)?;
            let affected = lease
                .bounded(
                    deadline,
                    lease.client().execute(
                        sql,
                        &[
                            &params.arrival_id,
                            &params.departure_id,
                            &params.departure_time,
                            &updated_at,
                        ],
                    ),
                )
                .await
                .map_err(query_error)?;
            Ok(WsfCapacityCrossingCommandResult {
                affected_rows: affected,
            })
        })
    }
}

impl CapacityObservationInsertTransport for CapacityTransaction {
    type Error = DatabaseError;
    type ExecuteFuture<'a> = Pin<Box<dyn Future<Output = Result<(), Self::Error>> + 'a>>;

    /// Execute one validated immutable observation batch in the current group transaction.
    fn execute<'a>(
        &'a mut self,
        sql: &'a str,
        binds: &'a [CapacityObservationInsertBind<'a>],
    ) -> Self::ExecuteFuture<'a> {
        Box::pin(async move {
            let deadline = self.deadline;
            let values = observation_values(binds)?;
            let references = value_refs(&values);
            let lease = capacity_lease(self)?;
            lease
                .bounded(deadline, lease.client().execute(sql, &references))
                .await
                .map_err(query_error)?;
            Ok(())
        })
    }
}

/// Execute one generated crossing insert or update inside its held transaction.
async fn capacity_statement(
    transaction: &mut CapacityTransaction,
    statement: &WsfCapacityCrossingStatement<'_>,
) -> Result<Vec<WsfCapacityCrossingRow>, DatabaseError> {
    let deadline = transaction.deadline;
    let values = crossing_values(&statement.binds)?;
    let references = value_refs(&values);
    let lease = capacity_lease(transaction)?;
    let rows = lease
        .bounded(deadline, lease.client().query(&statement.sql, &references))
        .await
        .map_err(query_error)?;
    rows.into_iter().map(project_crossing).collect()
}

/// Borrow a capacity session only while its operation fence remains current.
fn capacity_lease(transaction: &mut CapacityTransaction) -> Result<&Lease, DatabaseError> {
    require_fence(&transaction.fence)?;
    transaction.lease.as_ref().ok_or(DatabaseError::Unavailable)
}

/// Own fenced leaderboard-vessel snapshot persistence.
pub(super) struct SnapshotTransport {
    fence: Arc<AtomicBool>,
    pool: Arc<Pool>,
}

impl LeaderboardVesselSnapshotSqlTransport for SnapshotTransport {
    type Error = DatabaseError;
    type DeploymentFuture<'a> = Pin<
        Box<
            dyn Future<Output = Result<Vec<LeaderboardVesselSnapshotDeploymentRow>, Self::Error>>
                + 'a,
        >,
    >;
    type UpsertFuture<'a> = Pin<
        Box<dyn Future<Output = Result<LeaderboardVesselSnapshotUpsertResult, Self::Error>> + 'a>,
    >;
    type PruneFuture<'a> = Pin<
        Box<dyn Future<Output = Result<LeaderboardVesselSnapshotCommandResult, Self::Error>> + 'a>,
    >;
    type GlobalCoverageFuture<'a> = Pin<
        Box<
            dyn Future<Output = Result<Vec<LeaderboardVesselSnapshotGlobalSqlRow>, Self::Error>>
                + 'a,
        >,
    >;
    type SailingCoverageFuture<'a> = Pin<
        Box<
            dyn Future<Output = Result<Vec<LeaderboardVesselSnapshotSailingSqlRow>, Self::Error>>
                + 'a,
        >,
    >;

    /// Probe the exact migration relation without starting work after revocation.
    fn query_deployment<'a>(&'a mut self, sql: &'static str) -> Self::DeploymentFuture<'a> {
        Box::pin(async move {
            let rows = snapshot_query(&self.pool, &self.fence, sql, &[]).await?;
            rows.into_iter()
                .map(|row| {
                    let deployed = row
                        .try_get::<_, Option<SqlRegclass>>(0)
                        .map_err(|_| DatabaseError::Projection)?
                        .is_some();
                    Ok(LeaderboardVesselSnapshotDeploymentRow {
                        // the exact fixed probe can only resolve its named snapshot relation
                        table_name: deployed
                            .then(|| "LeaderboardVesselVerificationSnapshots".to_owned()),
                    })
                })
                .collect()
        })
    }

    /// Execute the typed sixteen-column newest-source upsert.
    fn upsert<'a>(
        &'a mut self,
        sql: &'static str,
        params: LeaderboardVesselSnapshotSqlUpsertParams<'a>,
    ) -> Self::UpsertFuture<'a> {
        Box::pin(async move {
            let values = snapshot_values(&params)?;
            let references = value_refs(&values);
            let rows = snapshot_query(&self.pool, &self.fence, sql, &references).await?;
            Ok(LeaderboardVesselSnapshotUpsertResult {
                returned_rows: rows.len(),
            })
        })
    }

    /// Delete the inclusive elapsed snapshot boundary.
    fn prune<'a>(&'a mut self, sql: &'static str, now_ms: i64) -> Self::PruneFuture<'a> {
        Box::pin(async move {
            let count = snapshot_execute(&self.pool, &self.fence, sql, &[&now_ms]).await?;
            Ok(LeaderboardVesselSnapshotCommandResult {
                row_count: LeaderboardVesselSnapshotSqlNumber::Integer(
                    i64::try_from(count).map_err(|_| DatabaseError::Projection)?,
                ),
            })
        })
    }

    /// Read the one global aggregate without coercing nullable values.
    fn query_global_coverage<'a>(
        &'a mut self,
        sql: &'static str,
    ) -> Self::GlobalCoverageFuture<'a> {
        Box::pin(async move {
            let rows = snapshot_query(&self.pool, &self.fence, sql, &[]).await?;
            rows.into_iter().map(project_global_coverage).collect()
        })
    }

    /// Read every per-sailing aggregate in database result order.
    fn query_sailing_coverage<'a>(
        &'a mut self,
        sql: &'static str,
    ) -> Self::SailingCoverageFuture<'a> {
        Box::pin(async move {
            let rows = snapshot_query(&self.pool, &self.fence, sql, &[]).await?;
            rows.into_iter().map(project_sailing_coverage).collect()
        })
    }

    /// Preserve only the missing-relation branch consumed by ingestion policy.
    fn classify_error(
        &self,
        error: &Self::Error,
    ) -> LeaderboardVesselSnapshotSqlTransportErrorKind {
        if *error == DatabaseError::MissingRelation {
            LeaderboardVesselSnapshotSqlTransportErrorKind::MissingRelation
        } else {
            LeaderboardVesselSnapshotSqlTransportErrorKind::Other
        }
    }
}

/// Execute one fenced snapshot query and release only after complete row receipt.
async fn snapshot_query(
    pool: &Pool,
    fence: &AtomicBool,
    sql: &str,
    params: &[&(dyn ToSql + Sync)],
) -> Result<Vec<Row>, DatabaseError> {
    require_fence(fence)?;
    let deadline = Instant::now() + QUERY_LIMIT;
    let lease = checkout(pool, deadline).await?;
    let result = timeout_at(deadline, lease.client().query(sql, params))
        .await
        .map_err(|_| DatabaseError::Timeout)?
        .map_err(driver_error)?;
    require_fence(fence)?;
    pool.release(lease);
    Ok(result)
}

/// Execute one fenced snapshot command and release only after complete metadata receipt.
async fn snapshot_execute(
    pool: &Pool,
    fence: &AtomicBool,
    sql: &str,
    params: &[&(dyn ToSql + Sync)],
) -> Result<u64, DatabaseError> {
    require_fence(fence)?;
    let deadline = Instant::now() + QUERY_LIMIT;
    let lease = checkout(pool, deadline).await?;
    let result = timeout_at(deadline, lease.client().execute(sql, params))
        .await
        .map_err(|_| DatabaseError::Timeout)?
        .map_err(driver_error)?;
    require_fence(fence)?;
    pool.release(lease);
    Ok(result)
}

/// Decode every Crossing field selected by the application-owned SQL.
fn project_crossing(row: Row) -> Result<WsfCapacityCrossingRow, DatabaseError> {
    Ok(WsfCapacityCrossingRow {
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
        created_at: driver_timestamp(row.try_get(15).map_err(|_| DatabaseError::Projection)?)?,
        updated_at: driver_timestamp(row.try_get(16).map_err(|_| DatabaseError::Projection)?)?,
    })
}

/// Decode the nullable global aggregate row through exact int8 projections.
fn project_global_coverage(
    row: Row,
) -> Result<LeaderboardVesselSnapshotGlobalSqlRow, DatabaseError> {
    Ok(LeaderboardVesselSnapshotGlobalSqlRow {
        earliest_source_ms: nullable_number(&row, 0)?,
        latest_source_ms: nullable_number(&row, 1)?,
        max_source_lag_ms: nullable_number(&row, 2)?,
        total_rows: nullable_number(&row, 3)?,
        max_gap_ms: nullable_number(&row, 4)?,
    })
}

/// Decode one nonnullable per-sailing aggregate row.
fn project_sailing_coverage(
    row: Row,
) -> Result<LeaderboardVesselSnapshotSailingSqlRow, DatabaseError> {
    Ok(LeaderboardVesselSnapshotSailingSqlRow {
        sailing_id: row.try_get(0).map_err(|_| DatabaseError::Projection)?,
        row_count: integer_number(&row, 1)?,
        max_gap_ms: integer_number(&row, 2)?,
    })
}

/// Preserve nullable aggregate values without inventing zero.
fn nullable_number(
    row: &Row,
    index: usize,
) -> Result<LeaderboardVesselSnapshotSqlNumber, DatabaseError> {
    Ok(
        match row
            .try_get::<_, Option<i64>>(index)
            .map_err(|_| DatabaseError::Projection)?
        {
            Some(value) => LeaderboardVesselSnapshotSqlNumber::Integer(value),
            None => LeaderboardVesselSnapshotSqlNumber::Null,
        },
    )
}

/// Preserve one required aggregate integer.
fn integer_number(
    row: &Row,
    index: usize,
) -> Result<LeaderboardVesselSnapshotSqlNumber, DatabaseError> {
    row.try_get::<_, i64>(index)
        .map(LeaderboardVesselSnapshotSqlNumber::Integer)
        .map_err(|_| DatabaseError::Projection)
}

/// Own driver-ready values for generated Crossing statements.
#[derive(Debug)]
enum CrossingValue<'a> {
    Boolean(bool),
    Integer(i32),
    NullableInteger(Option<i32>),
    NullableText(Option<&'a str>),
    Timestamp(SystemTime),
}

/// Translate only the closed typed Crossing bind set.
fn crossing_values<'a>(
    binds: &'a [WsfCapacityCrossingSqlBind<'a>],
) -> Result<Vec<CrossingValue<'a>>, DatabaseError> {
    binds
        .iter()
        .map(|bind| match bind {
            WsfCapacityCrossingSqlBind::Integer(value) => Ok(CrossingValue::Integer(*value)),
            WsfCapacityCrossingSqlBind::NullableInteger(value) => {
                Ok(CrossingValue::NullableInteger(*value))
            }
            WsfCapacityCrossingSqlBind::Boolean(value) => Ok(CrossingValue::Boolean(*value)),
            WsfCapacityCrossingSqlBind::NullableText(value) => {
                Ok(CrossingValue::NullableText(*value))
            }
            WsfCapacityCrossingSqlBind::Timestamp(value) => {
                Ok(CrossingValue::Timestamp(system_time(value.unix_micros)?))
            }
        })
        .collect()
}

impl ToSql for CrossingValue<'_> {
    /// Delegate each typed value to the matching driver codec.
    fn to_sql(
        &self,
        ty: &Type,
        output: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        match self {
            Self::Boolean(value) => value.to_sql(ty, output),
            Self::Integer(value) => value.to_sql(ty, output),
            Self::NullableInteger(value) => value.to_sql(ty, output),
            Self::NullableText(value) => value.to_sql(ty, output),
            Self::Timestamp(value) => value.to_sql(ty, output),
        }
    }

    /// Accept only codecs used by the closed generated statement set.
    fn accepts(ty: &Type) -> bool {
        <bool as ToSql>::accepts(ty)
            || <i32 as ToSql>::accepts(ty)
            || <&str as ToSql>::accepts(ty)
            || <SystemTime as ToSql>::accepts(ty)
    }

    to_sql_checked!();
}

/// Own driver-ready values for immutable capacity observations.
#[derive(Debug)]
enum ObservationValue<'a> {
    BigInt(i64),
    Boolean(bool),
    Double(f64),
    Integer(i32),
    NullableBigInt(Option<i64>),
    NullableDouble(Option<f64>),
    NullableInteger(Option<i32>),
    NullableText(Option<&'a str>),
    NullableUuid(Option<SqlUuid>),
    Text(&'a str),
    Uuid(SqlUuid),
}

/// Validate UUID text and translate every observation bind without string SQL coercion.
fn observation_values<'a>(
    binds: &'a [CapacityObservationInsertBind<'a>],
) -> Result<Vec<ObservationValue<'a>>, DatabaseError> {
    binds
        .iter()
        .map(|bind| match bind {
            CapacityObservationInsertBind::Uuid(value) => {
                Ok(ObservationValue::Uuid(SqlUuid::parse(value)?))
            }
            CapacityObservationInsertBind::NullableUuid(value) => Ok(
                ObservationValue::NullableUuid(value.map(SqlUuid::parse).transpose()?),
            ),
            CapacityObservationInsertBind::Text(value) => Ok(ObservationValue::Text(value)),
            CapacityObservationInsertBind::NullableText(value) => {
                Ok(ObservationValue::NullableText(*value))
            }
            CapacityObservationInsertBind::BigInt(value) => Ok(ObservationValue::BigInt(*value)),
            CapacityObservationInsertBind::NullableBigInt(value) => {
                Ok(ObservationValue::NullableBigInt(*value))
            }
            CapacityObservationInsertBind::Integer(value) => Ok(ObservationValue::Integer(*value)),
            CapacityObservationInsertBind::NullableInteger(value) => {
                Ok(ObservationValue::NullableInteger(*value))
            }
            CapacityObservationInsertBind::DoublePrecision(value) => {
                Ok(ObservationValue::Double(*value))
            }
            CapacityObservationInsertBind::NullableDoublePrecision(value) => {
                Ok(ObservationValue::NullableDouble(*value))
            }
            CapacityObservationInsertBind::Boolean(value) => Ok(ObservationValue::Boolean(*value)),
        })
        .collect()
}

impl ToSql for ObservationValue<'_> {
    /// Delegate each observation value to its native PostgreSQL codec.
    fn to_sql(
        &self,
        ty: &Type,
        output: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        match self {
            Self::BigInt(value) => value.to_sql(ty, output),
            Self::Boolean(value) => value.to_sql(ty, output),
            Self::Double(value) => value.to_sql(ty, output),
            Self::Integer(value) => value.to_sql(ty, output),
            Self::NullableBigInt(value) => value.to_sql(ty, output),
            Self::NullableDouble(value) => value.to_sql(ty, output),
            Self::NullableInteger(value) => value.to_sql(ty, output),
            Self::NullableText(value) => value.to_sql(ty, output),
            Self::NullableUuid(value) => value.to_sql(ty, output),
            Self::Text(value) => value.to_sql(ty, output),
            Self::Uuid(value) => value.to_sql(ty, output),
        }
    }

    /// Accept only scalar codecs emitted by the typed insert planner.
    fn accepts(ty: &Type) -> bool {
        <i64 as ToSql>::accepts(ty)
            || <bool as ToSql>::accepts(ty)
            || <f64 as ToSql>::accepts(ty)
            || <i32 as ToSql>::accepts(ty)
            || <&str as ToSql>::accepts(ty)
            || <SqlUuid as ToSql>::accepts(ty)
    }

    to_sql_checked!();
}

/// Own driver-ready values for the snapshot upsert.
#[derive(Debug)]
enum SnapshotValue<'a> {
    Boolean(bool),
    Integer(i64),
    Integer32(i32),
    NullableInteger(Option<i64>),
    NullableInteger32(Option<i32>),
    NullableText(Option<&'a str>),
    Number(f64),
    Text(&'a str),
}

/// Preserve the application owner's sixteen ordered snapshot binds.
fn snapshot_values<'a>(
    params: &'a LeaderboardVesselSnapshotSqlUpsertParams<'a>,
) -> Result<Vec<SnapshotValue<'a>>, DatabaseError> {
    use ferry_application::persistence::leaderboard_vessel_snapshot_sql::LeaderboardVesselSnapshotSqlBind;
    params
        .ordered_binds()
        .iter()
        .enumerate()
        .map(|(index, bind)| match bind {
            LeaderboardVesselSnapshotSqlBind::Text(value) => Ok(SnapshotValue::Text(value)),
            LeaderboardVesselSnapshotSqlBind::NullableText(value) => {
                Ok(SnapshotValue::NullableText(*value))
            }
            LeaderboardVesselSnapshotSqlBind::Integer(value) if index == 11 => {
                i32::try_from(*value)
                    .map(SnapshotValue::Integer32)
                    .map_err(|_| DatabaseError::InvalidBind)
            }
            LeaderboardVesselSnapshotSqlBind::Integer(value) => Ok(SnapshotValue::Integer(*value)),
            LeaderboardVesselSnapshotSqlBind::NullableInteger(value) if index == 12 => value
                .map(i32::try_from)
                .transpose()
                .map(SnapshotValue::NullableInteger32)
                .map_err(|_| DatabaseError::InvalidBind),
            LeaderboardVesselSnapshotSqlBind::NullableInteger(value) => {
                Ok(SnapshotValue::NullableInteger(*value))
            }
            LeaderboardVesselSnapshotSqlBind::Number(value) => Ok(SnapshotValue::Number(*value)),
            LeaderboardVesselSnapshotSqlBind::Boolean(value) => Ok(SnapshotValue::Boolean(*value)),
        })
        .collect()
}

impl ToSql for SnapshotValue<'_> {
    /// Delegate each snapshot field to its native scalar codec.
    fn to_sql(
        &self,
        ty: &Type,
        output: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        match self {
            Self::Boolean(value) => value.to_sql(ty, output),
            Self::Integer(value) => value.to_sql(ty, output),
            Self::Integer32(value) => value.to_sql(ty, output),
            Self::NullableInteger(value) => value.to_sql(ty, output),
            Self::NullableInteger32(value) => value.to_sql(ty, output),
            Self::NullableText(value) => value.to_sql(ty, output),
            Self::Number(value) => value.to_sql(ty, output),
            Self::Text(value) => value.to_sql(ty, output),
        }
    }

    /// Accept only scalar codecs used by the fixed upsert.
    fn accepts(ty: &Type) -> bool {
        <bool as ToSql>::accepts(ty)
            || <i64 as ToSql>::accepts(ty)
            || <i32 as ToSql>::accepts(ty)
            || <&str as ToSql>::accepts(ty)
            || <f64 as ToSql>::accepts(ty)
    }

    to_sql_checked!();
}

/// Borrow a heterogeneous vector through its single `ToSql` implementation.
fn value_refs<T: ToSql + Sync>(values: &[T]) -> Vec<&(dyn ToSql + Sync)> {
    values
        .iter()
        .map(|value| value as &(dyn ToSql + Sync))
        .collect()
}

/// Encode UUID values natively without adding another dependency.
#[derive(Clone, Debug)]
struct SqlUuid([u8; 16]);

/// Decode PostgreSQL's binary `regclass` OID for the exact fixed deployment probe.
struct SqlRegclass;

impl<'a> FromSql<'a> for SqlRegclass {
    /// Accept any four-byte nonzero relation OID as deployed.
    fn from_sql(
        ty: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        // relation OID zero is the nullable/absent sentinel and must never decode as deployed
        if *ty != Type::REGCLASS || raw.len() != 4 || raw == [0, 0, 0, 0] {
            return Err(Box::new(std::io::Error::other(
                "invalid regclass projection",
            )));
        }
        Ok(Self)
    }

    /// Accept only PostgreSQL's registered-class scalar.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::REGCLASS
    }
}

impl SqlUuid {
    /// Parse canonical or compact hexadecimal UUID text.
    fn parse(value: &str) -> Result<Self, DatabaseError> {
        let compact = value
            .bytes()
            .filter(|byte| *byte != b'-')
            .collect::<Vec<_>>();
        // UUID input must contain exactly sixteen complete hexadecimal bytes
        if compact.len() != 32 {
            return Err(DatabaseError::InvalidBind);
        }
        let mut bytes = [0_u8; 16];
        // decode each complete hexadecimal pair without retaining credential-like input
        for (index, byte) in bytes.iter_mut().enumerate() {
            let pair = std::str::from_utf8(&compact[index * 2..index * 2 + 2])
                .map_err(|_| DatabaseError::InvalidBind)?;
            *byte = u8::from_str_radix(pair, 16).map_err(|_| DatabaseError::InvalidBind)?;
        }
        Ok(Self(bytes))
    }
}

impl ToSql for SqlUuid {
    /// Write exactly sixteen UUID bytes.
    fn to_sql(
        &self,
        ty: &Type,
        output: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        // refuse accidental binary use for any non-UUID parameter
        if *ty != Type::UUID {
            return Err(Box::new(std::io::Error::other("invalid UUID target")));
        }
        output.extend_from_slice(&self.0);
        Ok(IsNull::No)
    }

    /// Accept only PostgreSQL UUID.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::UUID
    }

    to_sql_checked!();
}

impl<'a> FromSql<'a> for SqlUuid {
    /// Decode exactly sixteen native UUID bytes.
    fn from_sql(
        ty: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        if *ty != Type::UUID || raw.len() != 16 {
            return Err(Box::new(std::io::Error::other("invalid UUID projection")));
        }
        let mut bytes = [0_u8; 16];
        bytes.copy_from_slice(raw);
        Ok(Self(bytes))
    }

    /// Accept only PostgreSQL UUID.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::UUID
    }
}

/// Refuse every effect as soon as its shared operation fence closes.
fn require_fence(fence: &AtomicBool) -> Result<(), DatabaseError> {
    if fence.load(Ordering::Acquire) {
        Ok(())
    } else {
        Err(DatabaseError::Revoked)
    }
}

/// Acquire one pool session inside the operation's existing absolute deadline.
async fn checkout(pool: &Pool, deadline: Instant) -> Result<Lease, DatabaseError> {
    timeout_at(deadline, pool.checkout())
        .await
        .map_err(|_| DatabaseError::Timeout)?
        .ok_or(DatabaseError::Unavailable)
}

/// Sanitize the pooled query failure without exposing SQL or values.
fn query_error(error: QueryFailure) -> DatabaseError {
    match error {
        QueryFailure::DeadlineCancelled | QueryFailure::DeadlineUnknown => DatabaseError::Timeout,
        QueryFailure::Retired => DatabaseError::Unavailable,
        QueryFailure::Sql => DatabaseError::Driver,
    }
}

/// Preserve only the missing-relation SQLSTATE needed by optional snapshot deployment.
fn driver_error(error: tokio_postgres::Error) -> DatabaseError {
    if error.code() == Some(&SqlState::UNDEFINED_TABLE) {
        DatabaseError::MissingRelation
    } else {
        DatabaseError::Driver
    }
}

/// Sample a saturating positive Unix microsecond timestamp.
fn unix_micros() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_micros()).ok())
        .unwrap_or(i64::MAX)
}

/// Sample a saturating positive Unix millisecond timestamp.
fn epoch_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(i64::MAX)
}

/// Convert one nonnegative Unix millisecond model timestamp for PostgreSQL.
fn system_time_millis(unix_millis: i64) -> Result<SystemTime, DatabaseError> {
    UNIX_EPOCH
        .checked_add(Duration::from_millis(
            u64::try_from(unix_millis).map_err(|_| DatabaseError::Projection)?,
        ))
        .ok_or(DatabaseError::Projection)
}

/// Convert one typed Unix microsecond value to the driver timestamp.
fn system_time(unix_micros: i64) -> Result<SystemTime, DatabaseError> {
    UNIX_EPOCH
        .checked_add(Duration::from_micros(
            u64::try_from(unix_micros).map_err(|_| DatabaseError::Projection)?,
        ))
        .ok_or(DatabaseError::Projection)
}

/// Convert one driver timestamp to the typed Crossing timestamp.
fn driver_timestamp(value: SystemTime) -> Result<WsfCapacityCrossingTimestamp, DatabaseError> {
    Ok(WsfCapacityCrossingTimestamp {
        unix_micros: i64::try_from(
            value
                .duration_since(UNIX_EPOCH)
                .map_err(|_| DatabaseError::Projection)?
                .as_micros(),
        )
        .map_err(|_| DatabaseError::Projection)?,
    })
}
