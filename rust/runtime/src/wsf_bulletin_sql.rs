//! Persist live WSF bulletin lifecycle through bounded PostgreSQL statements.

use super::postgres::{Pool, ReadinessDatabase};
use ferry_application::persistence::wsf_bulletin_sql::{
    WsfBulletinInsertError, WsfBulletinRow, WsfBulletinSqlBind, WsfBulletinSqlTransport,
    WsfBulletinStatement, WsfBulletinTimestamp,
};
use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{Instant, timeout_at};
use tokio_postgres::{Row, error::SqlState, types::ToSql};

const QUERY_TIMEOUT: Duration = Duration::from_secs(5);

/// Collapse driver and projection failures before they leave the persistence owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DatabaseError {
    Driver,
    Projection,
    Timeout,
    Unavailable,
}

/// Own a small independent pool used only by the terminal-cache actor.
pub(super) struct Database {
    pool: Arc<Pool>,
}

impl Database {
    /// Open bounded bulletin persistence from the already-vetted database profile.
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self {
            pool: Arc::new(database.pool(2)),
        }
    }

    /// Retire idle bulletin sessions after all actor work has drained.
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }
}

impl WsfBulletinSqlTransport for Database {
    type Error = DatabaseError;
    type FindFuture<'a> =
        Pin<Box<dyn Future<Output = Result<Option<WsfBulletinRow>, Self::Error>> + 'a>>;
    type InsertFuture<'a> =
        Pin<Box<dyn Future<Output = Result<(), WsfBulletinInsertError<Self::Error>>> + 'a>>;
    type UpdateFuture<'a> = Pin<Box<dyn Future<Output = Result<(), Self::Error>> + 'a>>;

    /// Sample one microsecond timestamp for Sequelize-compatible timestamp binds.
    fn timestamp_now(&mut self) -> WsfBulletinTimestamp {
        let unix_micros = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|duration| i64::try_from(duration.as_micros()).ok())
            .unwrap_or(i64::MAX);
        WsfBulletinTimestamp { unix_micros }
    }

    /// Execute the exact primary-key query and project every selected model column.
    fn find_bulletin<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::FindFuture<'a> {
        Box::pin(async move {
            let lease = self
                .pool
                .checkout()
                .await
                .ok_or(DatabaseError::Unavailable)?;
            let values = bind_values(&statement.binds)?;
            let values = value_refs(&values);
            let row = timeout_at(
                Instant::now() + QUERY_TIMEOUT,
                lease.client().query_opt(&statement.sql, &values),
            )
            .await
            .map_err(|_| DatabaseError::Timeout)?
            .map_err(|_| DatabaseError::Driver)?;
            let row = row.map(project_row).transpose()?;
            self.pool.release(lease);
            Ok(row)
        })
    }

    /// Execute one create and classify only PostgreSQL's unique-violation response.
    fn insert_bulletin<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::InsertFuture<'a> {
        Box::pin(async move {
            let lease = self
                .pool
                .checkout()
                .await
                .ok_or_else(|| WsfBulletinInsertError::Other(DatabaseError::Unavailable))?;
            let values = bind_values(&statement.binds).map_err(WsfBulletinInsertError::Other)?;
            let values = value_refs(&values);
            let result = timeout_at(
                Instant::now() + QUERY_TIMEOUT,
                lease.client().query_one(&statement.sql, &values),
            )
            .await;
            match result {
                Err(_) => Err(WsfBulletinInsertError::Other(DatabaseError::Timeout)),
                Ok(Err(error)) if error.code() == Some(&SqlState::UNIQUE_VIOLATION) => Err(
                    WsfBulletinInsertError::UniqueConstraint(DatabaseError::Driver),
                ),
                Ok(Err(_)) => Err(WsfBulletinInsertError::Other(DatabaseError::Driver)),
                Ok(Ok(_)) => {
                    self.pool.release(lease);
                    Ok(())
                }
            }
        })
    }

    /// Execute one existing-instance or terminal-inactivation update.
    fn update_bulletins<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::UpdateFuture<'a> {
        Box::pin(async move {
            let lease = self
                .pool
                .checkout()
                .await
                .ok_or(DatabaseError::Unavailable)?;
            let values = bind_values(&statement.binds)?;
            let values = value_refs(&values);
            timeout_at(
                Instant::now() + QUERY_TIMEOUT,
                lease.client().execute(&statement.sql, &values),
            )
            .await
            .map_err(|_| DatabaseError::Timeout)?
            .map_err(|_| DatabaseError::Driver)?;
            self.pool.release(lease);
            Ok(())
        })
    }
}

/// Borrow typed statement values in their already-validated positional order.
fn bind_values<'a>(
    binds: &'a [WsfBulletinSqlBind<'a>],
) -> Result<Vec<BoundValue<'a>>, DatabaseError> {
    binds
        .iter()
        .map(|bind| match bind {
            WsfBulletinSqlBind::Text(value) => Ok(BoundValue::Text(value)),
            WsfBulletinSqlBind::Integer(value) => Ok(BoundValue::Integer(*value)),
            WsfBulletinSqlBind::NullableInteger(value) => Ok(BoundValue::NullableInteger(*value)),
            WsfBulletinSqlBind::NullableText(value) => Ok(BoundValue::NullableText(*value)),
            WsfBulletinSqlBind::Boolean(value) => Ok(BoundValue::Boolean(*value)),
            WsfBulletinSqlBind::Timestamp(value) => Ok(BoundValue::Timestamp(system_time(*value)?)),
        })
        .collect()
}

/// Own driver-ready bind values while retaining borrowed statement text.
#[derive(Debug)]
enum BoundValue<'a> {
    Text(&'a str),
    Integer(i32),
    NullableInteger(Option<i32>),
    NullableText(Option<&'a str>),
    Boolean(bool),
    Timestamp(SystemTime),
}

/// Borrow every owned bind value for one PostgreSQL driver call.
fn value_refs<'a>(values: &'a [BoundValue<'_>]) -> Vec<&'a (dyn ToSql + Sync)> {
    values
        .iter()
        .map(|value| value as &(dyn ToSql + Sync))
        .collect()
}

impl ToSql for BoundValue<'_> {
    /// Delegate each already-typed bind to the corresponding PostgreSQL codec.
    fn to_sql(
        &self,
        ty: &tokio_postgres::types::Type,
        out: &mut bytes::BytesMut,
    ) -> Result<tokio_postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>> {
        match self {
            Self::Text(value) => value.to_sql(ty, out),
            Self::Integer(value) => value.to_sql(ty, out),
            Self::NullableInteger(value) => value.to_sql(ty, out),
            Self::NullableText(value) => value.to_sql(ty, out),
            Self::Boolean(value) => value.to_sql(ty, out),
            Self::Timestamp(value) => value.to_sql(ty, out),
        }
    }

    /// Accept the closed set used by typed bulletin statements.
    fn accepts(ty: &tokio_postgres::types::Type) -> bool {
        <&str as ToSql>::accepts(ty)
            || <i32 as ToSql>::accepts(ty)
            || <bool as ToSql>::accepts(ty)
            || <SystemTime as ToSql>::accepts(ty)
    }

    tokio_postgres::types::to_sql_checked!();
}

/// Convert one accepted typed timestamp into the driver representation.
fn system_time(value: WsfBulletinTimestamp) -> Result<SystemTime, DatabaseError> {
    UNIX_EPOCH
        .checked_add(Duration::from_micros(
            u64::try_from(value.unix_micros).map_err(|_| DatabaseError::Projection)?,
        ))
        .ok_or(DatabaseError::Projection)
}

impl std::fmt::Display for DatabaseError {
    /// Keep persistence diagnostics fixed and free of statement values.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("WSF bulletin persistence failed")
    }
}

impl std::error::Error for DatabaseError {}

/// Project one complete Sequelize bulletin row without lossy type coercion.
fn project_row(row: Row) -> Result<WsfBulletinRow, DatabaseError> {
    let created_at = row
        .try_get::<_, SystemTime>(13)
        .map_err(|_| DatabaseError::Projection)?;
    let updated_at = row
        .try_get::<_, SystemTime>(14)
        .map_err(|_| DatabaseError::Projection)?;
    Ok(WsfBulletinRow {
        body_html: row.try_get(0).map_err(|_| DatabaseError::Projection)?,
        body_text: row.try_get(1).map_err(|_| DatabaseError::Projection)?,
        date: row.try_get(2).map_err(|_| DatabaseError::Projection)?,
        first_seen_at: row.try_get(3).map_err(|_| DatabaseError::Projection)?,
        id: row.try_get(4).map_err(|_| DatabaseError::Projection)?,
        ignore_all: row.try_get(5).map_err(|_| DatabaseError::Projection)?,
        inactive_at: row.try_get(6).map_err(|_| DatabaseError::Projection)?,
        last_seen_at: row.try_get(7).map_err(|_| DatabaseError::Projection)?,
        level: row.try_get(8).map_err(|_| DatabaseError::Projection)?,
        raw_title: row.try_get(9).map_err(|_| DatabaseError::Projection)?,
        terminal_id: row.try_get(10).map_err(|_| DatabaseError::Projection)?,
        title: row.try_get(11).map_err(|_| DatabaseError::Projection)?,
        url: row.try_get(12).map_err(|_| DatabaseError::Projection)?,
        created_at: timestamp(created_at)?,
        updated_at: timestamp(updated_at)?,
    })
}

/// Convert one driver timestamp into the typed Unix microsecond wrapper.
fn timestamp(value: SystemTime) -> Result<WsfBulletinTimestamp, DatabaseError> {
    let micros = value
        .duration_since(UNIX_EPOCH)
        .map_err(|_| DatabaseError::Projection)?
        .as_micros();
    Ok(WsfBulletinTimestamp {
        unix_micros: i64::try_from(micros).map_err(|_| DatabaseError::Projection)?,
    })
}
