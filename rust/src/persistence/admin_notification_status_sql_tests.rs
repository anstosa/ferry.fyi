//! Inert SQL-owner tests for bounded notification policy and runtime aggregates.

use super::*;
use crate::api::{
    admin_notification_policy::NotificationRequestResult,
    admin_notification_status::{
        AdminNotificationStatusError, can_send_notification, get_notification_dashboard,
        notification_dequeued, notification_finished, notification_queued,
        set_notifications_paused,
    },
};
use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

const NOW: i64 = 1_795_608_000_456;

#[derive(Clone, Debug, Eq, PartialEq)]
enum OwnedBind {
    Text(String),
    Boolean(bool),
    Integer(i32),
    NullableText(Option<String>),
    Timestamp(i64),
    NullableTimestamp(Option<i64>),
    ManagedTimestampOnExecution,
}

/// Own all logical binds so fixture traces outlive borrowed statements.
fn own(
    statement: &NotificationSqlStatement<'_>,
) -> (std::borrow::Cow<'static, str>, Vec<OwnedBind>) {
    (
        statement.sql.clone(),
        statement
            .binds
            .iter()
            .map(|bind| match bind {
                NotificationSqlBind::Text(value) => OwnedBind::Text((*value).into()),
                NotificationSqlBind::Boolean(value) => OwnedBind::Boolean(*value),
                NotificationSqlBind::Integer(value) => OwnedBind::Integer(*value),
                NotificationSqlBind::NullableText(value) => {
                    OwnedBind::NullableText(value.map(str::to_owned))
                }
                NotificationSqlBind::Timestamp(value) => OwnedBind::Timestamp(value.unix_millis),
                NotificationSqlBind::NullableTimestamp(value) => {
                    OwnedBind::NullableTimestamp(value.map(|item| item.unix_millis))
                }
                NotificationSqlBind::ManagedTimestampOnExecution => {
                    OwnedBind::ManagedTimestampOnExecution
                }
            })
            .collect(),
    )
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Call {
    BeginControl,
    SelectControl(bool, std::borrow::Cow<'static, str>, Vec<OwnedBind>),
    InsertControl(std::borrow::Cow<'static, str>, Vec<OwnedBind>),
    CommitControl,
    UpdateControl(std::borrow::Cow<'static, str>, Vec<OwnedBind>),
    BeginStatus,
    StatusFindOrCreate(
        std::borrow::Cow<'static, str>,
        Vec<OwnedBind>,
        std::borrow::Cow<'static, str>,
        Vec<OwnedBind>,
    ),
    SelectStatus(bool, std::borrow::Cow<'static, str>, Vec<OwnedBind>),
    UpdateStatus(std::borrow::Cow<'static, str>, Vec<OwnedBind>),
    CommitStatus,
    RollbackStatus,
}

struct Transport {
    control: Option<NotificationControlSqlRow>,
    status: Option<NotificationStatusSqlRow>,
    fail_update: bool,
    now: i64,
    calls: Vec<Call>,
}

impl Transport {
    /// Build one clean global policy and push-channel fixture.
    fn new() -> Self {
        Self {
            control: Some(NotificationControlSqlRow {
                key: "global".into(),
                paused: false,
            }),
            status: Some(NotificationStatusSqlRow {
                channel: "push".into(),
                expires_at: None,
                in_flight_count: 0,
                queued_count: 0,
                request_result: None,
            }),
            fail_update: false,
            now: NOW,
            calls: Vec::new(),
        }
    }
}

impl AdminNotificationStatusSqlTransport for Transport {
    type Error = &'static str;
    type ControlTransaction = u8;
    type StatusTransaction = u8;

    /// Return one deterministic source/model clock.
    fn now_millis(&self) -> i64 {
        self.now
    }

    /// Open the internal singleton transaction.
    fn begin_control(
        &mut self,
    ) -> impl Future<Output = Result<Self::ControlTransaction, Self::Error>> + Send {
        self.calls.push(Call::BeginControl);
        ready(Ok(1))
    }

    /// Return the current singleton from its exact scope.
    fn select_control<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::ControlTransaction>,
        statement: &'a NotificationSqlStatement<'a>,
    ) -> impl Future<Output = Result<Option<NotificationControlSqlRow>, Self::Error>> + Send + 'a
    {
        let inside = match scope {
            KeyedReadScope::Inside(transaction) => {
                assert_eq!(*transaction, 1);
                true
            }
            KeyedReadScope::Outside => false,
        };
        self.calls.push({
            let (sql, binds) = own(statement);
            Call::SelectControl(inside, sql, binds)
        });
        ready(Ok(self.control.clone()))
    }

    /// Insert only the absent singleton with exact defaults.
    fn insert_control<'a>(
        &'a mut self,
        transaction: &'a mut Self::ControlTransaction,
        statement: &'a NotificationSqlStatement<'a>,
    ) -> impl Future<Output = Result<Option<NotificationControlSqlRow>, Self::Error>> + Send + 'a
    {
        assert_eq!(*transaction, 1);
        let (sql, binds) = own(statement);
        self.calls.push(Call::InsertControl(sql, binds));
        let row = NotificationControlSqlRow {
            key: "global".into(),
            paused: matches!(statement.binds[1], NotificationSqlBind::Boolean(true)),
        };
        self.control = Some(row.clone());
        ready(Ok(Some(row)))
    }

    /// Commit the internal singleton transaction.
    fn commit_control(
        &mut self,
        transaction: Self::ControlTransaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(transaction, 1);
        self.calls.push(Call::CommitControl);
        ready(Ok(()))
    }

    /// Open one outer runtime-status transaction.
    fn begin_status(
        &mut self,
    ) -> impl Future<Output = Result<Self::StatusTransaction, Self::Error>> + Send {
        self.calls.push(Call::BeginStatus);
        ready(Ok(2))
    }

    /// Capture the source nested find-or-create statement pair.
    fn find_or_create_status<'a>(
        &'a mut self,
        transaction: &'a mut Self::StatusTransaction,
        select: &'a NotificationSqlStatement<'a>,
        insert: &'a NotificationSqlStatement<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        assert_eq!(*transaction, 2);
        let (select_sql, select_binds) = own(select);
        let (insert_sql, insert_binds) = own(insert);
        self.calls.push(Call::StatusFindOrCreate(
            select_sql,
            select_binds,
            insert_sql,
            insert_binds,
        ));
        ready(Ok(()))
    }

    /// Select the fixture row outside or under the update lock.
    fn select_status<'a>(
        &'a mut self,
        transaction: Option<&'a mut Self::StatusTransaction>,
        statement: &'a NotificationSqlStatement<'a>,
    ) -> impl Future<Output = Result<Option<NotificationStatusSqlRow>, Self::Error>> + Send + 'a
    {
        let locked = transaction.is_some();
        // every locked read belongs to the exact outer transaction
        if let Some(transaction) = transaction {
            assert_eq!(*transaction, 2);
        }
        let (sql, binds) = own(statement);
        self.calls.push(Call::SelectStatus(locked, sql, binds));
        ready(Ok(self.status.clone()))
    }

    /// Apply only enough fixture state for reset-then-operation sequencing.
    fn update_status<'a>(
        &'a mut self,
        transaction: &'a mut Self::StatusTransaction,
        statement: &'a NotificationSqlStatement<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        assert_eq!(*transaction, 2);
        let (sql, binds) = own(statement);
        self.calls
            .push(Call::UpdateStatus(sql.clone(), binds.clone()));
        // a failed driver update must not change the fixture row
        if self.fail_update {
            return ready(Err("update"));
        }
        // apply only the fields needed by a following expired-row operation
        if sql == NOTIFICATION_STATUS_RESET_SQL {
            let row = self.status.as_mut().expect("status row");
            row.expires_at = None;
            row.in_flight_count = 0;
            row.queued_count = 0;
            row.request_result = None;
        }
        ready(Ok(()))
    }

    /// Capture the dirty singleton update without mutating other fields.
    fn update_control<'a>(
        &'a mut self,
        statement: &'a NotificationSqlStatement<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        let (sql, binds) = own(statement);
        self.calls.push(Call::UpdateControl(sql, binds));
        ready(Ok(()))
    }

    /// Commit one complete outer transaction.
    fn commit_status(
        &mut self,
        transaction: Self::StatusTransaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(transaction, 2);
        self.calls.push(Call::CommitStatus);
        ready(Ok(()))
    }

    /// Roll back without replacing the original error.
    fn rollback_status(
        &mut self,
        transaction: Self::StatusTransaction,
    ) -> impl Future<Output = ()> + Send {
        assert_eq!(transaction, 2);
        self.calls.push(Call::RollbackStatus);
        ready(())
    }
}

/// Settle only intentionally ready fixture operations.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture operation"),
    }
}

/// Build one adapter and inspect its retained transport after execution.
fn effects() -> AdminNotificationStatusSqlEffects<Transport> {
    AdminNotificationStatusSqlEffects::new(Transport::new())
}

#[test]
/// Keep every policy read uncached and avoid a matching-value write.
fn policy_is_uncached_dirty_only_and_fail_closed() {
    let mut effects = effects();
    assert_eq!(settle(can_send_notification(&mut effects)), Ok(true));
    assert_eq!(
        settle(set_notifications_paused(false, &mut effects)),
        Ok(crate::api::admin_notification_policy::NotificationPolicy { paused: false })
    );
    assert_eq!(
        settle(set_notifications_paused(true, &mut effects)),
        Ok(crate::api::admin_notification_policy::NotificationPolicy { paused: true })
    );
    let transport = effects.into_inner();
    assert_eq!(
        transport
            .calls
            .iter()
            .filter(|call| matches!(call, Call::BeginControl))
            .count(),
        3
    );
    assert_eq!(
        transport
            .calls
            .iter()
            .filter(|call| matches!(call, Call::UpdateControl(..)))
            .count(),
        1
    );
    assert!(transport.calls.iter().any(|call| matches!(
        call,
        Call::UpdateControl(sql, binds) if sql == NOTIFICATION_CONTROL_UPDATE_SQL && binds == &vec![
            OwnedBind::Boolean(true), OwnedBind::Timestamp(NOW), OwnedBind::Text("global".into())
        ]
    )));
}

#[test]
/// Reset an expired loaded dashboard row before reading global policy.
fn dashboard_reads_status_then_policy_and_resets_expiry_transactionally() {
    let mut effects = effects();
    effects.transport.status = Some(NotificationStatusSqlRow {
        channel: "push".into(),
        expires_at: Some(NotificationSqlTimestamp { unix_millis: NOW }),
        in_flight_count: 3,
        queued_count: 5,
        request_result: Some("failed".into()),
    });
    effects.transport.control.as_mut().unwrap().paused = true;
    let dashboard = settle(get_notification_dashboard(&mut effects)).unwrap();
    assert_eq!(dashboard.in_flight, 0.0);
    assert_eq!(dashboard.queued, 0.0);
    assert_eq!(dashboard.request_result, None);
    assert!(dashboard.policy.paused);
    let calls = &effects.transport.calls;
    assert!(matches!(
        &calls[0],
        Call::SelectStatus(false, sql, _) if sql == NOTIFICATION_STATUS_SELECT_SQL
    ));
    assert!(matches!(calls[1], Call::BeginStatus));
    assert!(matches!(
        &calls[2],
        Call::UpdateStatus(sql, _) if sql == NOTIFICATION_STATUS_RESET_SQL
    ));
    assert!(matches!(calls[3], Call::CommitStatus));
    assert!(matches!(calls[4], Call::BeginControl));
}

#[test]
/// Preserve find-or-create, lock, reset, mutation, and commit order.
fn queued_and_expired_queued_use_exact_lock_and_partial_updates() {
    let mut current = effects();
    current.transport.status.as_mut().unwrap().queued_count = 2;
    settle(notification_queued(&mut current)).unwrap();
    assert!(current.transport.calls.iter().any(|call| matches!(
        call,
        Call::UpdateStatus(sql, binds) if sql == NOTIFICATION_STATUS_QUEUED_SQL && binds == &vec![
            OwnedBind::Integer(3), OwnedBind::Timestamp(NOW + 300_000),
            OwnedBind::Timestamp(NOW), OwnedBind::Text("push".into())
        ]
    )));

    let mut expired = effects();
    expired.transport.status = Some(NotificationStatusSqlRow {
        channel: "push".into(),
        expires_at: Some(NotificationSqlTimestamp {
            unix_millis: NOW - 1,
        }),
        in_flight_count: 8,
        queued_count: 9,
        request_result: Some("accepted".into()),
    });
    settle(notification_queued(&mut expired)).unwrap();
    let updates = expired
        .transport
        .calls
        .iter()
        .filter_map(|call| match call {
            Call::UpdateStatus(sql, _) => Some(sql.as_ref()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        updates,
        [
            NOTIFICATION_STATUS_RESET_SQL,
            NOTIFICATION_STATUS_QUEUED_SQL
        ]
    );
}

#[test]
/// Bind only the bounded fields changed by dequeued and finished operations.
fn dequeued_and_finished_bind_bounded_integer_and_result_fields() {
    let mut dequeued = effects();
    dequeued.transport.status.as_mut().unwrap().queued_count = -4;
    dequeued.transport.status.as_mut().unwrap().in_flight_count = 3;
    settle(notification_dequeued(&mut dequeued)).unwrap();
    assert!(dequeued.transport.calls.iter().any(|call| matches!(
        call,
        Call::UpdateStatus(sql, binds) if sql == NOTIFICATION_STATUS_DEQUEUED_SQL && binds == &vec![
            OwnedBind::Integer(4), OwnedBind::Integer(0), OwnedBind::Timestamp(NOW + 300_000),
            OwnedBind::Timestamp(NOW), OwnedBind::Text("push".into())
        ]
    )));

    let mut finished = effects();
    finished.transport.status.as_mut().unwrap().in_flight_count = 0;
    settle(notification_finished(
        NotificationRequestResult::Unavailable,
        &mut finished,
    ))
    .unwrap();
    assert!(finished.transport.calls.iter().any(|call| matches!(
        call,
        Call::UpdateStatus(sql, binds) if sql ==
            "UPDATE \"NotificationRuntimeStatuses\" SET \"requestResult\"=$1,\"expiresAt\"=$2,\"updatedAt\"=$3 WHERE \"channel\" = $4" && binds == &vec![
            OwnedBind::Text("unavailable".into()),
            OwnedBind::Timestamp(NOW + 300_000), OwnedBind::Timestamp(NOW),
            OwnedBind::Text("push".into())
        ]
    )));
}

#[test]
/// Reject corrupt result and numeric domains before a driver mutation.
fn invalid_decoding_and_update_domains_fail_before_driver_effects() {
    let mut invalid = effects();
    invalid.transport.status.as_mut().unwrap().request_result = Some("secret".into());
    assert_eq!(
        settle(get_notification_dashboard(&mut invalid)),
        Err(AdminNotificationStatusError::Effect(
            AdminNotificationStatusSqlError::InvalidRequestResult
        ))
    );
    assert_eq!(invalid.transport.calls.len(), 1);

    let mut count = effects();
    count.current_status = Some(NotificationRuntimeStatusRecord {
        channel: "push".into(),
        expires_at_ms: None,
        in_flight_count: 0.0,
        queued_count: 0.0,
        request_result: None,
    });
    let mut transaction = 2;
    let result = settle(count.update_notification_status(
        &mut transaction,
        NotificationStatusUpdate {
            expires_at_ms: NotificationStatusField::Set(Some(NOW as f64 + 300_000.0)),
            in_flight_count: NotificationStatusField::Keep,
            queued_count: NotificationStatusField::Set(f64::NAN),
            request_result: NotificationStatusField::Keep,
            where_channel: "push",
        },
    ));
    assert_eq!(result, Err(AdminNotificationStatusSqlError::InvalidCount));
    assert!(count.transport.calls.is_empty());
}

#[test]
/// Roll back while preserving the source driver failure.
fn update_failure_rolls_back_and_preserves_original_error() {
    let mut effects = effects();
    effects.transport.fail_update = true;
    assert_eq!(
        settle(notification_queued(&mut effects)),
        Err(AdminNotificationStatusError::Effect(
            AdminNotificationStatusSqlError::Driver("update")
        ))
    );
    assert!(matches!(
        effects.transport.calls.last(),
        Some(Call::RollbackStatus)
    ));
}

#[test]
/// Match Sequelize dirty filtering when a finished update changes nothing.
fn unchanged_finished_skips_the_instance_update() {
    let mut effects = effects();
    effects.transport.status = Some(NotificationStatusSqlRow {
        channel: "push".into(),
        expires_at: Some(NotificationSqlTimestamp {
            unix_millis: NOW + 300_000,
        }),
        in_flight_count: 0,
        queued_count: 5,
        request_result: Some("unavailable".into()),
    });
    settle(notification_finished(
        NotificationRequestResult::Unavailable,
        &mut effects,
    ))
    .unwrap();
    assert!(
        !effects
            .transport
            .calls
            .iter()
            .any(|call| matches!(call, Call::UpdateStatus(..)))
    );
    assert!(matches!(
        effects.transport.calls.last(),
        Some(Call::CommitStatus)
    ));
}

#[test]
/// Reset only expiry when every other expired aggregate already has its default.
fn expired_default_dashboard_updates_only_expiry() {
    let mut effects = effects();
    effects.transport.status = Some(NotificationStatusSqlRow {
        channel: "push".into(),
        expires_at: Some(NotificationSqlTimestamp { unix_millis: NOW }),
        in_flight_count: 0,
        queued_count: 0,
        request_result: None,
    });
    settle(get_notification_dashboard(&mut effects)).unwrap();
    assert!(effects.transport.calls.iter().any(|call| matches!(
        call,
        Call::UpdateStatus(sql, binds) if sql ==
            "UPDATE \"NotificationRuntimeStatuses\" SET \"expiresAt\"=$1,\"updatedAt\"=$2 WHERE \"channel\" = $3" && binds == &vec![
            OwnedBind::NullableTimestamp(None), OwnedBind::Timestamp(NOW),
            OwnedBind::Text("push".into())
        ]
    )));
}
