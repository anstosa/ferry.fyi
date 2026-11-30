//! database-neutral notification policy and aggregate status service logic

extern crate alloc;

use alloc::string::String;
use core::future::Future;

use super::admin_notification_policy::{
    NotificationChannelDashboard, NotificationChannels, NotificationDashboard, NotificationPolicy,
    NotificationQueueState, NotificationRequestResult,
};

pub const NOTIFICATION_CONTROL_KEY: &str = "global";
pub const NOTIFICATION_STATUS_CHANNEL: &str = "push";
pub const NOTIFICATION_STATUS_TTL_MS: f64 = 5.0 * 60.0 * 1_000.0;

/// exact notification-control row fields used by policy reads and writes
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NotificationControlRecord {
    pub key: String,
    pub paused: bool,
}

/// exact find-or-create policy query
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NotificationControlFindOrCreate {
    pub defaults: NotificationControlRecord,
    pub where_key: &'static str,
}

/// exact conditional policy update
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NotificationControlUpdate {
    pub paused: bool,
    pub where_key: &'static str,
}

/// one persisted notification runtime aggregate row
#[derive(Clone, Debug, PartialEq)]
pub struct NotificationRuntimeStatusRecord {
    pub channel: String,
    pub expires_at_ms: Option<f64>,
    pub in_flight_count: f64,
    pub queued_count: f64,
    pub request_result: Option<NotificationRequestResult>,
}

/// exact transactional find-or-create query
#[derive(Clone, Debug, PartialEq)]
pub struct NotificationStatusFindOrCreate {
    pub defaults: NotificationRuntimeStatusRecord,
    pub where_channel: &'static str,
}

/// exact SELECT FOR UPDATE query
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NotificationStatusLockedRead {
    pub lock_for_update: bool,
    pub where_channel: &'static str,
}

/// distinguish retained fields from explicit null and value updates
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NotificationStatusField<T> {
    Keep,
    Set(T),
}

/// exact partial instance update issued inside one transaction
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotificationStatusUpdate {
    pub expires_at_ms: NotificationStatusField<Option<f64>>,
    pub in_flight_count: NotificationStatusField<f64>,
    pub queued_count: NotificationStatusField<f64>,
    pub request_result: NotificationStatusField<Option<NotificationRequestResult>>,
    pub where_channel: &'static str,
}

/// policy storage operations with no cache or retry layer
pub trait AdminNotificationPolicyStoreEffects {
    type Error: Send;

    /// execute the exact policy find-or-create query
    fn find_or_create_notification_control(
        &mut self,
        query: NotificationControlFindOrCreate,
    ) -> impl Future<Output = Result<NotificationControlRecord, Self::Error>> + Send;

    /// update the global row only when its current value differs
    fn update_notification_control(
        &mut self,
        update: NotificationControlUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// runtime-status storage plus explicit transaction and lock effects
pub trait AdminNotificationStatusEffects: AdminNotificationPolicyStoreEffects {
    type Transaction: Send;

    /// return the current Unix epoch clock in JavaScript milliseconds
    fn now_ms(&self) -> f64;

    /// execute the dashboard's primary-key read outside a transaction
    fn find_notification_status_by_pk(
        &mut self,
        channel: &'static str,
    ) -> impl Future<Output = Result<Option<NotificationRuntimeStatusRecord>, Self::Error>> + Send;

    /// begin one database transaction
    fn begin_notification_status_transaction(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// execute the first-use insertion inside the transaction
    fn find_or_create_notification_status(
        &mut self,
        transaction: &mut Self::Transaction,
        query: NotificationStatusFindOrCreate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// re-read the row under the transaction's update lock
    fn find_notification_status_for_update(
        &mut self,
        transaction: &mut Self::Transaction,
        query: NotificationStatusLockedRead,
    ) -> impl Future<Output = Result<Option<NotificationRuntimeStatusRecord>, Self::Error>> + Send;

    /// apply one exact partial row update inside the transaction
    fn update_notification_status(
        &mut self,
        transaction: &mut Self::Transaction,
        update: NotificationStatusUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// commit one successful transaction
    fn commit_notification_status_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// roll back after a callback failure without replacing that original error
    fn rollback_notification_status_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = ()> + Send;
}

/// status-service failures separated from storage-specific details
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminNotificationStatusError<E> {
    Effect(E),
    StatusRowMissing,
}

/// read the uncached global policy through the exact find-or-create query
pub async fn get_notification_policy<E: AdminNotificationPolicyStoreEffects>(
    effects: &mut E,
) -> Result<NotificationPolicy, E::Error> {
    let control = effects
        .find_or_create_notification_control(NotificationControlFindOrCreate {
            defaults: NotificationControlRecord {
                key: NOTIFICATION_CONTROL_KEY.into(),
                paused: false,
            },
            where_key: NOTIFICATION_CONTROL_KEY,
        })
        .await?;
    Ok(NotificationPolicy {
        paused: control.paused,
    })
}

/// persist the requested global pause state only when it differs
pub async fn set_notifications_paused<E: AdminNotificationPolicyStoreEffects>(
    paused: bool,
    effects: &mut E,
) -> Result<NotificationPolicy, E::Error> {
    let control = effects
        .find_or_create_notification_control(NotificationControlFindOrCreate {
            defaults: NotificationControlRecord {
                key: NOTIFICATION_CONTROL_KEY.into(),
                paused,
            },
            where_key: NOTIFICATION_CONTROL_KEY,
        })
        .await?;
    // the source avoids a write when the persisted value already matches
    if control.paused != paused {
        effects
            .update_notification_control(NotificationControlUpdate {
                paused,
                where_key: NOTIFICATION_CONTROL_KEY,
            })
            .await?;
    }
    Ok(NotificationPolicy { paused })
}

/// fail closed by propagating policy-store errors instead of using stale state
pub async fn can_send_notification<E: AdminNotificationPolicyStoreEffects>(
    effects: &mut E,
) -> Result<bool, E::Error> {
    Ok(!get_notification_policy(effects).await?.paused)
}

/// read current aggregates, reset expired state, then read the global policy
pub async fn get_notification_dashboard<E: AdminNotificationStatusEffects>(
    effects: &mut E,
) -> Result<NotificationDashboard, AdminNotificationStatusError<E::Error>> {
    let now_ms = effects.now_ms();
    let row = effects
        .find_notification_status_by_pk(NOTIFICATION_STATUS_CHANNEL)
        .await
        .map_err(AdminNotificationStatusError::Effect)?;
    let expired = row
        .as_ref()
        .and_then(|row| row.expires_at_ms)
        .is_some_and(|expires_at_ms| expires_at_ms <= now_ms);
    // reset the loaded instance in its own transaction before policy lookup
    if expired {
        reset_dashboard_row(effects).await?;
    }
    // exclude expired loaded fields from the bounded response
    let push = if expired {
        default_dashboard()
    } else {
        to_dashboard(row.as_ref())
    };
    let policy = get_notification_policy(effects)
        .await
        .map_err(AdminNotificationStatusError::Effect)?;
    Ok(NotificationDashboard {
        channels: NotificationChannels { push: push.clone() },
        in_flight: push.in_flight,
        policy,
        queue_state: push.queue_state,
        queued: push.queued,
        request_result: push.request_result,
    })
}

/// increment queued work and extend the aggregate expiry
pub async fn notification_queued<E: AdminNotificationStatusEffects>(
    effects: &mut E,
) -> Result<(), AdminNotificationStatusError<E::Error>> {
    update_status(StatusOperation::Queued, effects).await
}

/// move one queued item into the in-flight aggregate
pub async fn notification_dequeued<E: AdminNotificationStatusEffects>(
    effects: &mut E,
) -> Result<(), AdminNotificationStatusError<E::Error>> {
    update_status(StatusOperation::Dequeued, effects).await
}

/// finish one in-flight item and retain only its bounded result status
pub async fn notification_finished<E: AdminNotificationStatusEffects>(
    status: NotificationRequestResult,
    effects: &mut E,
) -> Result<(), AdminNotificationStatusError<E::Error>> {
    update_status(StatusOperation::Finished(status), effects).await
}

/// exact aggregate mutation selected by the public status helpers
#[derive(Clone, Copy)]
enum StatusOperation {
    Queued,
    Dequeued,
    Finished(NotificationRequestResult),
}

/// own one find-or-create, locked read, optional reset, and update transaction
async fn update_status<E: AdminNotificationStatusEffects>(
    operation: StatusOperation,
    effects: &mut E,
) -> Result<(), AdminNotificationStatusError<E::Error>> {
    let now_ms = effects.now_ms();
    let mut transaction = effects
        .begin_notification_status_transaction()
        .await
        .map_err(AdminNotificationStatusError::Effect)?;
    let result = update_status_in_transaction(operation, now_ms, &mut transaction, effects).await;
    // commit only the complete callback body
    match result {
        Ok(()) => effects
            .commit_notification_status_transaction(transaction)
            .await
            .map_err(AdminNotificationStatusError::Effect),
        Err(error) => {
            effects
                .rollback_notification_status_transaction(transaction)
                .await;
            Err(error)
        }
    }
}

/// apply the source callback body against one explicit transaction
async fn update_status_in_transaction<E: AdminNotificationStatusEffects>(
    operation: StatusOperation,
    now_ms: f64,
    transaction: &mut E::Transaction,
    effects: &mut E,
) -> Result<(), AdminNotificationStatusError<E::Error>> {
    effects
        .find_or_create_notification_status(
            transaction,
            NotificationStatusFindOrCreate {
                defaults: default_status(),
                where_channel: NOTIFICATION_STATUS_CHANNEL,
            },
        )
        .await
        .map_err(AdminNotificationStatusError::Effect)?;
    let mut row = effects
        .find_notification_status_for_update(
            transaction,
            NotificationStatusLockedRead {
                lock_for_update: true,
                where_channel: NOTIFICATION_STATUS_CHANNEL,
            },
        )
        .await
        .map_err(AdminNotificationStatusError::Effect)?
        .ok_or(AdminNotificationStatusError::StatusRowMissing)?;
    // an expired row is reset before applying the selected mutation
    if is_expired(&row, now_ms) {
        let reset = reset_update();
        effects
            .update_notification_status(transaction, reset)
            .await
            .map_err(AdminNotificationStatusError::Effect)?;
        apply_update(&mut row, reset);
    }
    let update = operation_update(operation, &row, now_ms);
    effects
        .update_notification_status(transaction, update)
        .await
        .map_err(AdminNotificationStatusError::Effect)
}

/// reset one dashboard-loaded expired row without find-or-create or lock queries
async fn reset_dashboard_row<E: AdminNotificationStatusEffects>(
    effects: &mut E,
) -> Result<(), AdminNotificationStatusError<E::Error>> {
    let mut transaction = effects
        .begin_notification_status_transaction()
        .await
        .map_err(AdminNotificationStatusError::Effect)?;
    let result = effects
        .update_notification_status(&mut transaction, reset_update())
        .await
        .map_err(AdminNotificationStatusError::Effect);
    // preserve callback transaction semantics
    match result {
        Ok(()) => effects
            .commit_notification_status_transaction(transaction)
            .await
            .map_err(AdminNotificationStatusError::Effect),
        Err(error) => {
            effects
                .rollback_notification_status_transaction(transaction)
                .await;
            Err(error)
        }
    }
}

/// build the first-use row defaults
fn default_status() -> NotificationRuntimeStatusRecord {
    NotificationRuntimeStatusRecord {
        channel: NOTIFICATION_STATUS_CHANNEL.into(),
        expires_at_ms: None,
        in_flight_count: 0.0,
        queued_count: 0.0,
        request_result: None,
    }
}

/// build the complete expiry reset update
const fn reset_update() -> NotificationStatusUpdate {
    NotificationStatusUpdate {
        expires_at_ms: NotificationStatusField::Set(None),
        in_flight_count: NotificationStatusField::Set(0.0),
        queued_count: NotificationStatusField::Set(0.0),
        request_result: NotificationStatusField::Set(None),
        where_channel: NOTIFICATION_STATUS_CHANNEL,
    }
}

/// compute one mutation plus the renewed expiry timestamp
fn operation_update(
    operation: StatusOperation,
    row: &NotificationRuntimeStatusRecord,
    now_ms: f64,
) -> NotificationStatusUpdate {
    let expires_at_ms = NotificationStatusField::Set(Some(now_ms + NOTIFICATION_STATUS_TTL_MS));
    // map each public helper to its exact partial update
    match operation {
        StatusOperation::Queued => NotificationStatusUpdate {
            expires_at_ms,
            in_flight_count: NotificationStatusField::Keep,
            queued_count: NotificationStatusField::Set(row.queued_count + 1.0),
            request_result: NotificationStatusField::Keep,
            where_channel: NOTIFICATION_STATUS_CHANNEL,
        },
        StatusOperation::Dequeued => NotificationStatusUpdate {
            expires_at_ms,
            in_flight_count: NotificationStatusField::Set(row.in_flight_count + 1.0),
            queued_count: NotificationStatusField::Set(javascript_max_zero(row.queued_count - 1.0)),
            request_result: NotificationStatusField::Keep,
            where_channel: NOTIFICATION_STATUS_CHANNEL,
        },
        StatusOperation::Finished(status) => NotificationStatusUpdate {
            expires_at_ms,
            in_flight_count: NotificationStatusField::Set(javascript_max_zero(
                row.in_flight_count - 1.0,
            )),
            queued_count: NotificationStatusField::Keep,
            request_result: NotificationStatusField::Set(Some(status)),
            where_channel: NOTIFICATION_STATUS_CHANNEL,
        },
    }
}

/// update the local locked row after the source's reset instance mutation
fn apply_update(row: &mut NotificationRuntimeStatusRecord, update: NotificationStatusUpdate) {
    // apply only fields explicitly present in the partial update
    if let NotificationStatusField::Set(value) = update.expires_at_ms {
        row.expires_at_ms = value;
    }
    // retain omitted in-flight fields
    if let NotificationStatusField::Set(value) = update.in_flight_count {
        row.in_flight_count = value;
    }
    // retain omitted queue fields
    if let NotificationStatusField::Set(value) = update.queued_count {
        row.queued_count = value;
    }
    // retain omitted result fields
    if let NotificationStatusField::Set(value) = update.request_result {
        row.request_result = value;
    }
}

/// project one persisted row or the exact absent-row defaults
fn to_dashboard(row: Option<&NotificationRuntimeStatusRecord>) -> NotificationChannelDashboard {
    let Some(row) = row else {
        return default_dashboard();
    };
    let queued = javascript_max_zero(row.queued_count);
    let in_flight = javascript_max_zero(row.in_flight_count);
    NotificationChannelDashboard {
        in_flight,
        // match the source addition and positive comparison
        queue_state: if queued + in_flight > 0.0 {
            NotificationQueueState::Active
        } else {
            NotificationQueueState::NotQueued
        },
        queued,
        request_result: row.request_result,
    }
}

/// build the exact absent or expired dashboard projection
fn default_dashboard() -> NotificationChannelDashboard {
    NotificationChannelDashboard {
        in_flight: 0.0,
        queue_state: NotificationQueueState::NotQueued,
        queued: 0.0,
        request_result: None,
    }
}

/// preserve JavaScript Math.max(0, value), including NaN and positive zero
fn javascript_max_zero(value: f64) -> f64 {
    // Math.max propagates NaN rather than selecting the numeric operand
    if value.is_nan() {
        return f64::NAN;
    }
    // this also normalizes negative zero to positive zero
    if value <= 0.0 {
        return 0.0;
    }
    value
}

/// match the source's inclusive expiry boundary
fn is_expired(row: &NotificationRuntimeStatusRecord, now_ms: f64) -> bool {
    row.expires_at_ms
        .is_some_and(|expires_at_ms| expires_at_ms <= now_ms)
}
