//! Held prepared PostgreSQL ownership for notification policy and bounded runtime aggregates.

use std::{borrow::Cow, future::Future};

use super::keyed_find_or_create::{
    KeyedFindOrCreateError, KeyedFindOrCreatePort, KeyedReadScope, keyed_find_or_create,
};
use crate::api::{
    admin_notification_policy::NotificationRequestResult,
    admin_notification_status::{
        AdminNotificationPolicyStoreEffects, AdminNotificationStatusEffects,
        NotificationControlFindOrCreate, NotificationControlRecord, NotificationControlUpdate,
        NotificationRuntimeStatusRecord, NotificationStatusField, NotificationStatusFindOrCreate,
        NotificationStatusLockedRead, NotificationStatusUpdate,
    },
};

/// Select the global policy singleton by its exact primary key.
pub const NOTIFICATION_CONTROL_SELECT_SQL: &str = r#"SELECT "key", "paused", "createdAt", "updatedAt" FROM "NotificationControls" AS "NotificationControl" WHERE "NotificationControl"."key" = $1;"#;
/// Insert the source defaults or expose the exact key-conflict reread branch.
pub const NOTIFICATION_CONTROL_INSERT_SQL: &str = r#"INSERT INTO "NotificationControls" ("key","paused","createdAt","updatedAt") VALUES ($1,$2,$3,$3) ON CONFLICT ("key") DO NOTHING RETURNING "key","paused","createdAt","updatedAt";"#;
/// Mutate only the dirty policy field and model timestamp.
pub const NOTIFICATION_CONTROL_UPDATE_SQL: &str =
    r#"UPDATE "NotificationControls" SET "paused"=$1,"updatedAt"=$2 WHERE "key" = $3"#;

/// Read current operational status outside a transaction for the dashboard.
pub const NOTIFICATION_STATUS_SELECT_SQL: &str = r#"SELECT "channel", "expiresAt", "inFlightCount", "queuedCount", "requestResult", "createdAt", "updatedAt" FROM "NotificationRuntimeStatuses" AS "NotificationRuntimeStatus" WHERE "NotificationRuntimeStatus"."channel" = $1;"#;
/// Create the bounded channel row without payload, recipient, actor, or history fields.
pub const NOTIFICATION_STATUS_INSERT_SQL: &str = r#"INSERT INTO "NotificationRuntimeStatuses" ("channel","expiresAt","inFlightCount","queuedCount","requestResult","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$6) ON CONFLICT ("channel") DO NOTHING RETURNING "channel","expiresAt","inFlightCount","queuedCount","requestResult","createdAt","updatedAt";"#;
/// Lock the exact channel row after its find-or-create boundary.
pub const NOTIFICATION_STATUS_LOCK_SQL: &str = r#"SELECT "channel", "expiresAt", "inFlightCount", "queuedCount", "requestResult", "createdAt", "updatedAt" FROM "NotificationRuntimeStatuses" AS "NotificationRuntimeStatus" WHERE "NotificationRuntimeStatus"."channel" = $1 FOR UPDATE;"#;
/// Reset all expired aggregate values in one instance update.
pub const NOTIFICATION_STATUS_RESET_SQL: &str = r#"UPDATE "NotificationRuntimeStatuses" SET "expiresAt"=$1,"inFlightCount"=$2,"queuedCount"=$3,"requestResult"=$4,"updatedAt"=$5 WHERE "channel" = $6"#;
/// Increment only queued count while renewing expiry.
pub const NOTIFICATION_STATUS_QUEUED_SQL: &str = r#"UPDATE "NotificationRuntimeStatuses" SET "queuedCount"=$1,"expiresAt"=$2,"updatedAt"=$3 WHERE "channel" = $4"#;
/// Move queued work to in-flight while renewing expiry.
pub const NOTIFICATION_STATUS_DEQUEUED_SQL: &str = r#"UPDATE "NotificationRuntimeStatuses" SET "inFlightCount"=$1,"queuedCount"=$2,"expiresAt"=$3,"updatedAt"=$4 WHERE "channel" = $5"#;
/// Finish in-flight work and retain only its bounded result class.
pub const NOTIFICATION_STATUS_FINISHED_SQL: &str = r#"UPDATE "NotificationRuntimeStatuses" SET "inFlightCount"=$1,"requestResult"=$2,"expiresAt"=$3,"updatedAt"=$4 WHERE "channel" = $5"#;

/// Driver-neutral timestamp retaining JavaScript Date millisecond precision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NotificationSqlTimestamp {
    pub unix_millis: i64,
}

/// Exact row decoded from the policy singleton.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NotificationControlSqlRow {
    pub key: String,
    pub paused: bool,
}

/// Exact bounded runtime row decoded from PostgreSQL integer and timestamp domains.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NotificationStatusSqlRow {
    pub channel: String,
    pub expires_at: Option<NotificationSqlTimestamp>,
    pub in_flight_count: i32,
    pub queued_count: i32,
    pub request_result: Option<String>,
}

/// Typed binds keep this owner free of payload, recipient, actor, and history fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NotificationSqlBind<'a> {
    Text(&'a str),
    Boolean(bool),
    Integer(i32),
    NullableText(Option<&'a str>),
    Timestamp(NotificationSqlTimestamp),
    NullableTimestamp(Option<NotificationSqlTimestamp>),
    ManagedTimestampOnExecution,
}

/// Keep prepared statement text and logical bind values together.
pub struct NotificationSqlStatement<'a> {
    pub sql: Cow<'static, str>,
    pub binds: Vec<NotificationSqlBind<'a>>,
}

/// Preserve driver, generated value, and bounded-decoding failures separately.
#[derive(Debug, PartialEq)]
pub enum AdminNotificationStatusSqlError<E> {
    Driver(E),
    ControlFindOrCreate(KeyedFindOrCreateError<E>),
    IncoherentControlRow,
    IncoherentStatusRow,
    InvalidCount,
    InvalidTimestamp,
    InvalidRequestResult,
}

/// Prepared transport selected later by the approved PostgreSQL dependency gate.
pub trait AdminNotificationStatusSqlTransport: Send {
    type Error: Send;
    type ControlTransaction: Send;
    type StatusTransaction: Send;

    /// Sample the JavaScript Date clock used by the source service.
    fn now_millis(&self) -> i64;

    /// Start the internal singleton find-or-create transaction.
    fn begin_control(
        &mut self,
    ) -> impl Future<Output = Result<Self::ControlTransaction, Self::Error>> + Send;

    /// Select the control row inside the internal transaction or after an exact conflict.
    fn select_control<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::ControlTransaction>,
        statement: &'a NotificationSqlStatement<'a>,
    ) -> impl Future<Output = Result<Option<NotificationControlSqlRow>, Self::Error>> + Send + 'a;

    /// Insert defaults and return absence only for the exact primary-key conflict.
    fn insert_control<'a>(
        &'a mut self,
        transaction: &'a mut Self::ControlTransaction,
        statement: &'a NotificationSqlStatement<'a>,
    ) -> impl Future<Output = Result<Option<NotificationControlSqlRow>, Self::Error>> + Send + 'a;

    /// Observe the internal find-or-create completion even after a body failure.
    fn commit_control(
        &mut self,
        transaction: Self::ControlTransaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Start one outer status transaction.
    fn begin_status(
        &mut self,
    ) -> impl Future<Output = Result<Self::StatusTransaction, Self::Error>> + Send;

    /// Execute the source nested find-or-create semantics in the supplied outer transaction.
    /// The managed timestamp bind is sampled only if the preceding select is absent.
    fn find_or_create_status<'a>(
        &'a mut self,
        transaction: &'a mut Self::StatusTransaction,
        select: &'a NotificationSqlStatement<'a>,
        insert: &'a NotificationSqlStatement<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a;

    /// Select one row either outside a transaction or under its exact update lock.
    fn select_status<'a>(
        &'a mut self,
        transaction: Option<&'a mut Self::StatusTransaction>,
        statement: &'a NotificationSqlStatement<'a>,
    ) -> impl Future<Output = Result<Option<NotificationStatusSqlRow>, Self::Error>> + Send + 'a;

    /// Execute one exact partial instance update in the outer transaction.
    fn update_status<'a>(
        &'a mut self,
        transaction: &'a mut Self::StatusTransaction,
        statement: &'a NotificationSqlStatement<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a;

    /// Execute the loaded control instance's dirty update.
    fn update_control<'a>(
        &'a mut self,
        statement: &'a NotificationSqlStatement<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a;

    /// Commit a complete status callback.
    fn commit_status(
        &mut self,
        transaction: Self::StatusTransaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Rollback a failed status callback without replacing the original failure.
    fn rollback_status(
        &mut self,
        transaction: Self::StatusTransaction,
    ) -> impl Future<Output = ()> + Send;
}

struct ControlPort<'a, T> {
    transport: &'a mut T,
    paused: bool,
}

impl<T: AdminNotificationStatusSqlTransport> KeyedFindOrCreatePort for ControlPort<'_, T> {
    type Request = ();
    type Row = NotificationControlSqlRow;
    type Error = T::Error;
    type Transaction = T::ControlTransaction;

    /// Use the actual singleton transaction owner.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.transport.begin_control()
    }

    /// Preserve inside and outside conflict-reread scope.
    fn select<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        (): (),
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        let statement = NotificationSqlStatement {
            sql: NOTIFICATION_CONTROL_SELECT_SQL.into(),
            binds: vec![NotificationSqlBind::Text("global")],
        };
        async move { self.transport.select_control(scope, &statement).await }
    }

    /// Bind defaults and one model-managed creation timestamp only after absence.
    fn create<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        (): (),
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        let timestamp = NotificationSqlTimestamp {
            unix_millis: self.transport.now_millis(),
        };
        let statement = NotificationSqlStatement {
            sql: NOTIFICATION_CONTROL_INSERT_SQL.into(),
            binds: vec![
                NotificationSqlBind::Text("global"),
                NotificationSqlBind::Boolean(self.paused),
                NotificationSqlBind::Timestamp(timestamp),
            ],
        };
        async move { self.transport.insert_control(transaction, &statement).await }
    }

    /// Preserve source find-or-create finalization precedence.
    fn commit(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.transport.commit_control(transaction)
    }
}

/// Concrete held effects adapter over the future physical PostgreSQL transport.
pub struct AdminNotificationStatusSqlEffects<T> {
    current_status: Option<NotificationRuntimeStatusRecord>,
    transport: T,
}

impl<T> AdminNotificationStatusSqlEffects<T> {
    /// Retain only the physical transport capability.
    pub const fn new(transport: T) -> Self {
        Self {
            current_status: None,
            transport,
        }
    }

    /// Recover the transport for integration ownership transfer.
    pub fn into_inner(self) -> T {
        self.transport
    }
}

impl<T: AdminNotificationStatusSqlTransport> AdminNotificationStatusSqlEffects<T> {
    /// Execute one control find-or-create with exact defaults.
    async fn control(
        &mut self,
        paused: bool,
    ) -> Result<NotificationControlRecord, AdminNotificationStatusSqlError<T::Error>> {
        let row = keyed_find_or_create(
            &mut ControlPort {
                transport: &mut self.transport,
                paused,
            },
            (),
        )
        .await
        .map_err(AdminNotificationStatusSqlError::ControlFindOrCreate)?;
        // reject rows outside the singleton key
        if row.key != "global" {
            return Err(AdminNotificationStatusSqlError::IncoherentControlRow);
        }
        Ok(NotificationControlRecord {
            key: row.key,
            paused: row.paused,
        })
    }

    /// Decode only the source's closed request-result vocabulary.
    fn status_row(
        row: NotificationStatusSqlRow,
        channel: &str,
    ) -> Result<NotificationRuntimeStatusRecord, AdminNotificationStatusSqlError<T::Error>> {
        // reject rows outside the requested channel
        if row.channel != channel {
            return Err(AdminNotificationStatusSqlError::IncoherentStatusRow);
        }
        let request_result = match row.request_result.as_deref() {
            None => None,
            Some("accepted") => Some(NotificationRequestResult::Accepted),
            Some("unknown") => Some(NotificationRequestResult::Unknown),
            Some("failed") => Some(NotificationRequestResult::Failed),
            Some("paused") => Some(NotificationRequestResult::Paused),
            Some("unavailable") => Some(NotificationRequestResult::Unavailable),
            Some(_) => return Err(AdminNotificationStatusSqlError::InvalidRequestResult),
        };
        Ok(NotificationRuntimeStatusRecord {
            channel: row.channel,
            expires_at_ms: row.expires_at.map(|value| value.unix_millis as f64),
            in_flight_count: f64::from(row.in_flight_count),
            queued_count: f64::from(row.queued_count),
            request_result,
        })
    }
}

/// Validate a PostgreSQL INTEGER bind before any driver effect.
fn count(value: f64) -> Option<i32> {
    (value.is_finite()
        && value.fract() == 0.0
        && value >= f64::from(i32::MIN)
        && value <= f64::from(i32::MAX))
    .then_some(value as i32)
}

/// Preserve ECMAScript TimeClip for source-created Date values.
fn timestamp(value: f64) -> Option<NotificationSqlTimestamp> {
    (value.is_finite() && value.abs() <= 8_640_000_000_000_000.0).then(|| {
        NotificationSqlTimestamp {
            unix_millis: value.trunc() as i64,
        }
    })
}

/// Return exact request-result storage spelling.
const fn result_text(value: NotificationRequestResult) -> &'static str {
    match value {
        NotificationRequestResult::Accepted => "accepted",
        NotificationRequestResult::Unknown => "unknown",
        NotificationRequestResult::Failed => "failed",
        NotificationRequestResult::Paused => "paused",
        NotificationRequestResult::Unavailable => "unavailable",
    }
}

impl<T: AdminNotificationStatusSqlTransport> AdminNotificationPolicyStoreEffects
    for AdminNotificationStatusSqlEffects<T>
{
    type Error = AdminNotificationStatusSqlError<T::Error>;

    /// Find or create the exact global row without caching it.
    async fn find_or_create_notification_control(
        &mut self,
        query: NotificationControlFindOrCreate,
    ) -> Result<NotificationControlRecord, Self::Error> {
        // only the source singleton can cross the persistence boundary
        if query.where_key != "global" || query.defaults.key != "global" {
            return Err(AdminNotificationStatusSqlError::IncoherentControlRow);
        }
        self.control(query.defaults.paused).await
    }

    /// Update only a changed pause value with one managed model timestamp.
    async fn update_notification_control(
        &mut self,
        update: NotificationControlUpdate,
    ) -> Result<(), Self::Error> {
        // only the source singleton can be mutated
        if update.where_key != "global" {
            return Err(AdminNotificationStatusSqlError::IncoherentControlRow);
        }
        let timestamp = NotificationSqlTimestamp {
            unix_millis: self.transport.now_millis(),
        };
        let statement = NotificationSqlStatement {
            sql: NOTIFICATION_CONTROL_UPDATE_SQL.into(),
            binds: vec![
                NotificationSqlBind::Boolean(update.paused),
                NotificationSqlBind::Timestamp(timestamp),
                NotificationSqlBind::Text("global"),
            ],
        };
        self.transport
            .update_control(&statement)
            .await
            .map_err(AdminNotificationStatusSqlError::Driver)
    }
}

impl<T: AdminNotificationStatusSqlTransport> AdminNotificationStatusEffects
    for AdminNotificationStatusSqlEffects<T>
{
    type Transaction = T::StatusTransaction;

    /// Return the source clock in JavaScript milliseconds.
    fn now_ms(&self) -> f64 {
        self.transport.now_millis() as f64
    }

    /// Read one exact primary-key aggregate without locking it.
    async fn find_notification_status_by_pk(
        &mut self,
        channel: &'static str,
    ) -> Result<Option<NotificationRuntimeStatusRecord>, Self::Error> {
        // only the bounded push channel is persisted
        if channel != "push" {
            return Err(AdminNotificationStatusSqlError::IncoherentStatusRow);
        }
        let statement = NotificationSqlStatement {
            sql: NOTIFICATION_STATUS_SELECT_SQL.into(),
            binds: vec![NotificationSqlBind::Text(channel)],
        };
        let row = self
            .transport
            .select_status(None, &statement)
            .await
            .map_err(AdminNotificationStatusSqlError::Driver)?
            .map(|row| Self::status_row(row, channel))
            .transpose()?;
        // retain the exact loaded instance for a possible dashboard reset
        self.current_status = row.clone();
        Ok(row)
    }

    /// Start one actual outer status transaction.
    async fn begin_notification_status_transaction(
        &mut self,
    ) -> Result<Self::Transaction, Self::Error> {
        self.transport
            .begin_status()
            .await
            .map_err(AdminNotificationStatusSqlError::Driver)
    }

    /// Execute the nested find-or-create with exact bounded defaults.
    async fn find_or_create_notification_status(
        &mut self,
        transaction: &mut Self::Transaction,
        query: NotificationStatusFindOrCreate,
    ) -> Result<(), Self::Error> {
        let defaults = query.defaults;
        // defaults must remain free of delivery and request data
        if query.where_channel != "push"
            || defaults.channel != "push"
            || defaults.expires_at_ms.is_some()
            || defaults.in_flight_count != 0.0
            || defaults.queued_count != 0.0
            || defaults.request_result.is_some()
        {
            return Err(AdminNotificationStatusSqlError::IncoherentStatusRow);
        }
        let select = NotificationSqlStatement {
            sql: NOTIFICATION_STATUS_SELECT_SQL.into(),
            binds: vec![NotificationSqlBind::Text("push")],
        };
        let insert = NotificationSqlStatement {
            sql: NOTIFICATION_STATUS_INSERT_SQL.into(),
            binds: vec![
                NotificationSqlBind::Text("push"),
                NotificationSqlBind::NullableTimestamp(None),
                NotificationSqlBind::Integer(0),
                NotificationSqlBind::Integer(0),
                NotificationSqlBind::NullableText(None),
                NotificationSqlBind::ManagedTimestampOnExecution,
            ],
        };
        self.transport
            .find_or_create_status(transaction, &select, &insert)
            .await
            .map_err(AdminNotificationStatusSqlError::Driver)
    }

    /// Re-read the exact row under the outer transaction's update lock.
    async fn find_notification_status_for_update(
        &mut self,
        transaction: &mut Self::Transaction,
        query: NotificationStatusLockedRead,
    ) -> Result<Option<NotificationRuntimeStatusRecord>, Self::Error> {
        // every mutation must use the exact update lock
        if query.where_channel != "push" || !query.lock_for_update {
            return Err(AdminNotificationStatusSqlError::IncoherentStatusRow);
        }
        let statement = NotificationSqlStatement {
            sql: NOTIFICATION_STATUS_LOCK_SQL.into(),
            binds: vec![NotificationSqlBind::Text("push")],
        };
        let row = self
            .transport
            .select_status(Some(transaction), &statement)
            .await
            .map_err(AdminNotificationStatusSqlError::Driver)?
            .map(|row| Self::status_row(row, "push"))
            .transpose()?;
        // retain the locked source instance for exact dirty-field selection
        self.current_status = row.clone();
        Ok(row)
    }

    /// Convert one exact partial update to its reviewed prepared statement.
    async fn update_notification_status(
        &mut self,
        transaction: &mut Self::Transaction,
        update: NotificationStatusUpdate,
    ) -> Result<(), Self::Error> {
        // every partial update remains channel scoped
        if update.where_channel != "push" {
            return Err(AdminNotificationStatusSqlError::IncoherentStatusRow);
        }
        let mut current = self
            .current_status
            .clone()
            .ok_or(AdminNotificationStatusSqlError::IncoherentStatusRow)?;
        let mut fields: Vec<(&'static str, NotificationSqlBind<'static>)> = Vec::new();
        match (
            update.expires_at_ms,
            update.in_flight_count,
            update.queued_count,
            update.request_result,
        ) {
            (
                NotificationStatusField::Set(None),
                NotificationStatusField::Set(in_flight),
                NotificationStatusField::Set(queued),
                NotificationStatusField::Set(None),
            ) => {
                let in_flight =
                    count(in_flight).ok_or(AdminNotificationStatusSqlError::InvalidCount)?;
                let queued = count(queued).ok_or(AdminNotificationStatusSqlError::InvalidCount)?;
                // Sequelize filters unchanged values from the instance update
                if current.expires_at_ms.is_some() {
                    fields.push(("expiresAt", NotificationSqlBind::NullableTimestamp(None)));
                }
                // reset only a nonzero in-flight aggregate
                if current.in_flight_count != f64::from(in_flight) {
                    fields.push(("inFlightCount", NotificationSqlBind::Integer(in_flight)));
                }
                // reset only a nonzero queued aggregate
                if current.queued_count != f64::from(queued) {
                    fields.push(("queuedCount", NotificationSqlBind::Integer(queued)));
                }
                // clear only a retained result
                if current.request_result.is_some() {
                    fields.push(("requestResult", NotificationSqlBind::NullableText(None)));
                }
                current.expires_at_ms = None;
                current.in_flight_count = f64::from(in_flight);
                current.queued_count = f64::from(queued);
                current.request_result = None;
            }
            (
                NotificationStatusField::Set(Some(expires)),
                NotificationStatusField::Keep,
                NotificationStatusField::Set(queued),
                NotificationStatusField::Keep,
            ) => {
                let queued = count(queued).ok_or(AdminNotificationStatusSqlError::InvalidCount)?;
                let expires =
                    timestamp(expires).ok_or(AdminNotificationStatusSqlError::InvalidTimestamp)?;
                // the source update object inserts queuedCount before expiresAt
                if current.queued_count != f64::from(queued) {
                    fields.push(("queuedCount", NotificationSqlBind::Integer(queued)));
                }
                // retain an unchanged expiry
                if current.expires_at_ms != Some(expires.unix_millis as f64) {
                    fields.push(("expiresAt", NotificationSqlBind::Timestamp(expires)));
                }
                current.queued_count = f64::from(queued);
                current.expires_at_ms = Some(expires.unix_millis as f64);
            }
            (
                NotificationStatusField::Set(Some(expires)),
                NotificationStatusField::Set(in_flight),
                NotificationStatusField::Set(queued),
                NotificationStatusField::Keep,
            ) => {
                let in_flight =
                    count(in_flight).ok_or(AdminNotificationStatusSqlError::InvalidCount)?;
                let queued = count(queued).ok_or(AdminNotificationStatusSqlError::InvalidCount)?;
                let expires =
                    timestamp(expires).ok_or(AdminNotificationStatusSqlError::InvalidTimestamp)?;
                // the source update object retains insertion order for all dirty fields
                if current.in_flight_count != f64::from(in_flight) {
                    fields.push(("inFlightCount", NotificationSqlBind::Integer(in_flight)));
                }
                // retain an unchanged queued count
                if current.queued_count != f64::from(queued) {
                    fields.push(("queuedCount", NotificationSqlBind::Integer(queued)));
                }
                // retain an unchanged expiry
                if current.expires_at_ms != Some(expires.unix_millis as f64) {
                    fields.push(("expiresAt", NotificationSqlBind::Timestamp(expires)));
                }
                current.in_flight_count = f64::from(in_flight);
                current.queued_count = f64::from(queued);
                current.expires_at_ms = Some(expires.unix_millis as f64);
            }
            (
                NotificationStatusField::Set(Some(expires)),
                NotificationStatusField::Set(in_flight),
                NotificationStatusField::Keep,
                NotificationStatusField::Set(Some(result)),
            ) => {
                let in_flight =
                    count(in_flight).ok_or(AdminNotificationStatusSqlError::InvalidCount)?;
                let expires =
                    timestamp(expires).ok_or(AdminNotificationStatusSqlError::InvalidTimestamp)?;
                // request status precedes expiry in the source update object
                if current.in_flight_count != f64::from(in_flight) {
                    fields.push(("inFlightCount", NotificationSqlBind::Integer(in_flight)));
                }
                // retain an unchanged request result
                if current.request_result != Some(result) {
                    fields.push((
                        "requestResult",
                        NotificationSqlBind::Text(result_text(result)),
                    ));
                }
                // retain an unchanged expiry
                if current.expires_at_ms != Some(expires.unix_millis as f64) {
                    fields.push(("expiresAt", NotificationSqlBind::Timestamp(expires)));
                }
                current.in_flight_count = f64::from(in_flight);
                current.request_result = Some(result);
                current.expires_at_ms = Some(expires.unix_millis as f64);
            }
            _ => return Err(AdminNotificationStatusSqlError::IncoherentStatusRow),
        }
        // Sequelize issues no query when every supplied value is unchanged
        if fields.is_empty() {
            self.current_status = Some(current);
            return Ok(());
        }
        let mut sql = String::from("UPDATE \"NotificationRuntimeStatuses\" SET ");
        let mut binds = Vec::with_capacity(fields.len() + 2);
        // only allowlisted source fields enter the prepared statement text
        for (index, (field, bind)) in fields.into_iter().enumerate() {
            // separate assignments without trailing whitespace
            if index > 0 {
                sql.push(',');
            }
            sql.push('"');
            sql.push_str(field);
            sql.push_str("\"=$");
            sql.push_str(&(index + 1).to_string());
            binds.push(bind);
        }
        let managed = NotificationSqlTimestamp {
            unix_millis: self.transport.now_millis(),
        };
        sql.push_str(",\"updatedAt\"=$");
        sql.push_str(&(binds.len() + 1).to_string());
        binds.push(NotificationSqlBind::Timestamp(managed));
        sql.push_str(" WHERE \"channel\" = $");
        sql.push_str(&(binds.len() + 1).to_string());
        binds.push(NotificationSqlBind::Text("push"));
        let statement = NotificationSqlStatement {
            sql: Cow::Owned(sql),
            binds,
        };
        self.transport
            .update_status(transaction, &statement)
            .await
            .map_err(AdminNotificationStatusSqlError::Driver)?;
        self.current_status = Some(current);
        Ok(())
    }

    /// Commit one complete transaction callback.
    async fn commit_notification_status_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> Result<(), Self::Error> {
        self.transport
            .commit_status(transaction)
            .await
            .map_err(AdminNotificationStatusSqlError::Driver)
    }

    /// Rollback without replacing the original source callback failure.
    fn rollback_notification_status_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = ()> + Send {
        self.transport.rollback_status(transaction)
    }
}

#[cfg(test)]
#[path = "admin_notification_status_sql_tests.rs"]
mod tests;
