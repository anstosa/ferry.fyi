//! Bind owner user-support projections to six independent bounded PostgreSQL reads.

use super::postgres::{Pool, ReadinessDatabase};
use ferry_application::{
    api::admin_user_support::AdminUserSupportPublicFailure,
    jobs::alert_metadata_normalization::{AlertMetadataJsonObject, AlertMetadataJsonValue},
    persistence::admin_user_support_sql::{
        ADMIN_USER_SUPPORT_PRESENCE_SQL, ADMIN_USER_SUPPORT_PROFILE_SQL,
        ADMIN_USER_SUPPORT_SETTINGS_SQL, ADMIN_USER_SUPPORT_TERMINAL_SQL,
        ADMIN_USER_SUPPORT_TOTAL_SQL, ADMIN_USER_SUPPORT_VESSEL_SQL, AdminUserSupportProfileRow,
        AdminUserSupportSettingsRow, AdminUserSupportSettled, AdminUserSupportSqlError,
        AdminUserSupportSqlTaskOwner, AdminUserSupportSqlTransport, AdminUserSupportSubjectBind,
        StartedAdminUserSupportRead,
    },
};
use serde_json::Value as JsonValue;
use std::{
    error::Error,
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{task::JoinHandle, time::Instant};
use tokio_postgres::types::{FromSql, Type};

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);

/// Closed user-support persistence failure without driver details.
#[derive(Clone, Copy, Debug)]
pub(super) struct DatabaseError;

impl AdminUserSupportPublicFailure for DatabaseError {
    /// Keep SQL failures behind the support route's fixed public fallback.
    fn javascript_error_message(&self) -> Option<&str> {
        None
    }
}

struct Inner {
    completion_sequence: AtomicU64,
    pool: Pool,
}

/// Retained support-read pool and completion-order authority.
pub(super) struct AdminUserSupportDatabase(Arc<Inner>);

impl AdminUserSupportDatabase {
    /// Construct capacity for all six source reads to begin independently.
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self(Arc::new(Inner {
            completion_sequence: AtomicU64::new(0),
            pool: database.pool(6),
        }))
    }

    /// Create one request-local SQL task owner.
    pub(super) fn owner(&self, notification_project: Option<String>) -> Owner {
        Owner(Arc::clone(&self.0), notification_project)
    }

    /// Close every idle support-read session after request settlement.
    pub(super) async fn close(&self) {
        self.0.pool.close().await;
    }
}

/// One request-local task owner sharing only bounded pool and sequence state.
pub(super) struct Owner(Arc<Inner>, Option<String>);

/// One independently acquired physical read capability.
pub(super) struct Transport(Arc<Inner>, Option<String>);

/// One detached receipt whose task continues if its HTTP observer disappears.
pub(super) struct Started<T>(
    JoinHandle<AdminUserSupportSettled<T, AdminUserSupportSqlError<DatabaseError>>>,
);

impl<T: Send + 'static> StartedAdminUserSupportRead for Started<T> {
    type Output = T;
    type Error = AdminUserSupportSqlError<DatabaseError>;

    /// Observe the retained task and convert task loss into a closed failure.
    async fn settle(self) -> AdminUserSupportSettled<T, AdminUserSupportSqlError<DatabaseError>> {
        self.0.await.unwrap_or(AdminUserSupportSettled {
            completion_sequence: u64::MAX,
            output: Err(AdminUserSupportSqlError::Total(DatabaseError)),
        })
    }
}

impl AdminUserSupportSqlTaskOwner for Owner {
    type Transport = Transport;
    type Read<T: Send + 'static> = Started<T>;

    /// Obtain a lazy capability that checks out only inside its own issued task.
    fn transport(&mut self) -> Self::Transport {
        Transport(Arc::clone(&self.0), self.1.clone())
    }

    /// Start and retain one operation with a completion sequence assigned before readiness.
    fn issue<T: Send + 'static>(
        &mut self,
        operation: impl Future<Output = Result<T, AdminUserSupportSqlError<DatabaseError>>>
        + Send
        + 'static,
    ) -> Self::Read<T> {
        let inner = Arc::clone(&self.0);
        Started(tokio::spawn(async move {
            let output = operation.await;
            let completion_sequence = inner.completion_sequence.fetch_add(1, Ordering::AcqRel);
            AdminUserSupportSettled {
                completion_sequence,
                output,
            }
        }))
    }
}

impl AdminUserSupportSqlTransport for Transport {
    type Error = DatabaseError;

    /// Read and decode the installed settings projection.
    async fn read_settings(
        &mut self,
        sql: &'static str,
        bind: AdminUserSupportSubjectBind,
    ) -> Result<Option<AdminUserSupportSettingsRow>, DatabaseError> {
        if sql != ADMIN_USER_SUPPORT_SETTINGS_SQL {
            return Err(DatabaseError);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.pool.checkout().await.ok_or(DatabaseError)?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_opt(sql, &[&bind.subject, &self.1]),
            )
            .await
            .map_err(|_| DatabaseError)?;
        self.0.pool.release(lease);
        row.map(project_settings).transpose()
    }

    /// Read and decode the installed leaderboard profile projection.
    async fn read_profile(
        &mut self,
        sql: &'static str,
        bind: AdminUserSupportSubjectBind,
    ) -> Result<Option<AdminUserSupportProfileRow>, DatabaseError> {
        if sql != ADMIN_USER_SUPPORT_PROFILE_SQL {
            return Err(DatabaseError);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.pool.checkout().await.ok_or(DatabaseError)?;
        let row = lease
            .bounded(deadline, lease.client().query_opt(sql, &[&bind.subject]))
            .await
            .map_err(|_| DatabaseError)?;
        self.0.pool.release(lease);
        row.map(project_profile).transpose()
    }

    /// Read one exact installed aggregate statement.
    async fn read_count(
        &mut self,
        sql: &'static str,
        bind: AdminUserSupportSubjectBind,
    ) -> Result<f64, DatabaseError> {
        if !matches!(
            sql,
            ADMIN_USER_SUPPORT_TOTAL_SQL
                | ADMIN_USER_SUPPORT_TERMINAL_SQL
                | ADMIN_USER_SUPPORT_VESSEL_SQL
                | ADMIN_USER_SUPPORT_PRESENCE_SQL
        ) {
            return Err(DatabaseError);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.pool.checkout().await.ok_or(DatabaseError)?;
        let row = lease
            .bounded(deadline, lease.client().query_one(sql, &[&bind.subject]))
            .await
            .map_err(|_| DatabaseError)?;
        let count = row.try_get::<_, i64>(0).map_err(|_| DatabaseError)?;
        self.0.pool.release(lease);
        Ok(count as f64)
    }
}

/// Project only support-visible settings fields from the complete source row.
fn project_settings(
    row: tokio_postgres::Row,
) -> Result<AdminUserSupportSettingsRow, DatabaseError> {
    let metadata = row
        .try_get::<_, StoredJson>(0)
        .map_err(|_| DatabaseError)?
        .0;
    let JsonValue::Object(metadata) = metadata else {
        return Err(DatabaseError);
    };
    Ok(AdminUserSupportSettingsRow {
        app_metadata: json_object(metadata)?,
        favorite_route_ids: favorite_route_ids(
            row.try_get::<_, StoredJson>(1)
                .map_err(|_| DatabaseError)?
                .0,
        )?,
        has_ready_notification_device: row
            .try_get("hasReadyNotificationDevice")
            .map_err(|_| DatabaseError)?,
    })
}

/// Decode the JSONB route-id array without accepting non-string elements.
fn favorite_route_ids(value: JsonValue) -> Result<Vec<String>, DatabaseError> {
    let JsonValue::Array(values) = value else {
        return Err(DatabaseError);
    };
    values
        .into_iter()
        .map(|value| value.as_str().map(str::to_owned).ok_or(DatabaseError))
        .collect()
}

/// Project only the six profile fields returned by the typed support owner.
fn project_profile(row: tokio_postgres::Row) -> Result<AdminUserSupportProfileRow, DatabaseError> {
    Ok(AdminUserSupportProfileRow {
        automatic_checkins_enabled: row.try_get(0).map_err(|_| DatabaseError)?,
        display_name: row.try_get(1).map_err(|_| DatabaseError)?,
        notifications_enabled: row.try_get(2).map_err(|_| DatabaseError)?,
        opted_out: row.try_get(3).map_err(|_| DatabaseError)?,
        use_full_name: row.try_get(7).map_err(|_| DatabaseError)?,
        verbose_notifications_enabled: row.try_get(8).map_err(|_| DatabaseError)?,
    })
}

/// Convert one JSON object while preserving serde's stored property order.
fn json_object(
    object: serde_json::Map<String, JsonValue>,
) -> Result<AlertMetadataJsonObject, DatabaseError> {
    object
        .into_iter()
        .map(|(key, value)| Ok((key, json_value(value)?)))
        .collect::<Result<Vec<_>, DatabaseError>>()
        .map(AlertMetadataJsonObject::new)
}

/// Convert one stored JSON value into the support owner's closed vocabulary.
fn json_value(value: JsonValue) -> Result<AlertMetadataJsonValue, DatabaseError> {
    Ok(match value {
        JsonValue::Null => AlertMetadataJsonValue::Null,
        JsonValue::Bool(value) => AlertMetadataJsonValue::Bool(value),
        JsonValue::Number(value) => {
            AlertMetadataJsonValue::Number(value.as_f64().ok_or(DatabaseError)?)
        }
        JsonValue::String(value) => AlertMetadataJsonValue::String(value),
        JsonValue::Array(values) => AlertMetadataJsonValue::Array(
            values
                .into_iter()
                .map(json_value)
                .collect::<Result<Vec<_>, _>>()?,
        ),
        JsonValue::Object(value) => AlertMetadataJsonValue::Object(json_object(value)?),
    })
}

/// Exact JSONB wire value used only for decoding stored app metadata.
struct StoredJson(JsonValue);

impl<'a> FromSql<'a> for StoredJson {
    /// Decode only PostgreSQL JSONB version one.
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        if *ty != Type::JSONB || raw.first() != Some(&1) {
            return Err("invalid jsonb".into());
        }
        Ok(Self(serde_json::from_slice(&raw[1..])?))
    }

    /// Accept only JSONB storage.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::JSONB
    }
}
