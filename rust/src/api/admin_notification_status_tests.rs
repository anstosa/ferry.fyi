//! direct notification status and policy service tests with inert storage effects

#![forbid(unsafe_code)]

pub mod admin_notification_policy {
    /// exact persisted notification request result vocabulary
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum NotificationRequestResult {
        Accepted,
        Failed,
        Paused,
        Unavailable,
    }

    /// exact bounded notification queue state
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum NotificationQueueState {
        Active,
        NotQueued,
    }

    /// global cross-process notification policy
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct NotificationPolicy {
        pub paused: bool,
    }

    /// bounded aggregate state for the sole current push channel
    #[derive(Clone, Debug, PartialEq)]
    pub struct NotificationChannelDashboard {
        pub in_flight: f64,
        pub queue_state: NotificationQueueState,
        pub queued: f64,
        pub request_result: Option<NotificationRequestResult>,
    }

    /// exact current channel record
    #[derive(Clone, Debug, PartialEq)]
    pub struct NotificationChannels {
        pub push: NotificationChannelDashboard,
    }

    /// current dashboard without messages, recipients, or delivery history
    #[derive(Clone, Debug, PartialEq)]
    pub struct NotificationDashboard {
        pub channels: NotificationChannels,
        pub in_flight: f64,
        pub policy: NotificationPolicy,
        pub queue_state: NotificationQueueState,
        pub queued: f64,
        pub request_result: Option<NotificationRequestResult>,
    }
}

pub mod admin_notification_status;

use admin_notification_policy::{
    NotificationPolicy, NotificationQueueState, NotificationRequestResult,
};
use admin_notification_status::{
    AdminNotificationPolicyStoreEffects, AdminNotificationStatusEffects,
    AdminNotificationStatusError, NOTIFICATION_CONTROL_KEY, NOTIFICATION_STATUS_CHANNEL,
    NOTIFICATION_STATUS_TTL_MS, NotificationControlFindOrCreate, NotificationControlRecord,
    NotificationControlUpdate, NotificationRuntimeStatusRecord, NotificationStatusField,
    NotificationStatusFindOrCreate, NotificationStatusLockedRead, NotificationStatusUpdate,
    can_send_notification, get_notification_dashboard, get_notification_policy,
    notification_dequeued, notification_finished, notification_queued, set_notifications_paused,
};
use std::collections::VecDeque;
use std::future::{Future, ready};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

/// poll only intentionally ready fixture futures
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

/// build one persisted control-row fixture
fn control(paused: bool) -> NotificationControlRecord {
    NotificationControlRecord {
        key: NOTIFICATION_CONTROL_KEY.into(),
        paused,
    }
}

/// build one persisted push aggregate fixture
fn status(
    expires_at_ms: Option<f64>,
    in_flight_count: f64,
    queued_count: f64,
    request_result: Option<NotificationRequestResult>,
) -> NotificationRuntimeStatusRecord {
    NotificationRuntimeStatusRecord {
        channel: NOTIFICATION_STATUS_CHANNEL.into(),
        expires_at_ms,
        in_flight_count,
        queued_count,
        request_result,
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Call {
    ControlFind(NotificationControlFindOrCreate),
    ControlUpdate(NotificationControlUpdate),
    StatusByPk(&'static str),
    Begin(u8),
    StatusFindOrCreate(u8, NotificationStatusFindOrCreate),
    StatusLockedRead(u8, NotificationStatusLockedRead),
    StatusUpdate(u8, NotificationStatusUpdate),
    Commit(u8),
    Rollback(u8),
}

struct FixtureEffects {
    now_ms: f64,
    control_find: Result<NotificationControlRecord, &'static str>,
    control_update: Result<(), &'static str>,
    status_by_pk: Result<Option<NotificationRuntimeStatusRecord>, &'static str>,
    status_find_or_create: Result<(), &'static str>,
    status_locked: Result<Option<NotificationRuntimeStatusRecord>, &'static str>,
    status_updates: VecDeque<Result<(), &'static str>>,
    begin: Result<u8, &'static str>,
    commit: Result<(), &'static str>,
    calls: Vec<Call>,
}

impl FixtureEffects {
    /// build a successful inert store at one deterministic time
    fn new(now_ms: f64) -> Self {
        Self {
            now_ms,
            control_find: Ok(control(false)),
            control_update: Ok(()),
            status_by_pk: Ok(None),
            status_find_or_create: Ok(()),
            status_locked: Ok(Some(status(None, 0.0, 0.0, None))),
            status_updates: VecDeque::new(),
            begin: Ok(41),
            commit: Ok(()),
            calls: Vec::new(),
        }
    }
}

impl AdminNotificationPolicyStoreEffects for FixtureEffects {
    type Error = &'static str;

    /// record the exact find-or-create query without a database
    fn find_or_create_notification_control(
        &mut self,
        query: NotificationControlFindOrCreate,
    ) -> impl Future<Output = Result<NotificationControlRecord, Self::Error>> + Send {
        self.calls.push(Call::ControlFind(query));
        ready(self.control_find.clone())
    }

    /// record the loaded-instance policy mutation
    fn update_notification_control(
        &mut self,
        update: NotificationControlUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.calls.push(Call::ControlUpdate(update));
        ready(self.control_update)
    }
}

impl AdminNotificationStatusEffects for FixtureEffects {
    type Transaction = u8;

    /// return the fixture clock
    fn now_ms(&self) -> f64 {
        self.now_ms
    }

    /// record the dashboard primary-key read
    fn find_notification_status_by_pk(
        &mut self,
        channel: &'static str,
    ) -> impl Future<Output = Result<Option<NotificationRuntimeStatusRecord>, Self::Error>> + Send
    {
        self.calls.push(Call::StatusByPk(channel));
        ready(self.status_by_pk.clone())
    }

    /// record the transaction begin
    fn begin_notification_status_transaction(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        let result = self.begin;
        // only successful begins have a transaction identity to record
        if let Ok(transaction) = result {
            self.calls.push(Call::Begin(transaction));
        }
        ready(result)
    }

    /// record the transactional first-use insertion query
    fn find_or_create_notification_status(
        &mut self,
        transaction: &mut Self::Transaction,
        query: NotificationStatusFindOrCreate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.calls
            .push(Call::StatusFindOrCreate(*transaction, query));
        ready(self.status_find_or_create)
    }

    /// record the update-lock read
    fn find_notification_status_for_update(
        &mut self,
        transaction: &mut Self::Transaction,
        query: NotificationStatusLockedRead,
    ) -> impl Future<Output = Result<Option<NotificationRuntimeStatusRecord>, Self::Error>> + Send
    {
        self.calls.push(Call::StatusLockedRead(*transaction, query));
        ready(self.status_locked.clone())
    }

    /// record one instance update and return its selected outcome
    fn update_notification_status(
        &mut self,
        transaction: &mut Self::Transaction,
        update: NotificationStatusUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.calls.push(Call::StatusUpdate(*transaction, update));
        ready(self.status_updates.pop_front().unwrap_or(Ok(())))
    }

    /// record a successful callback commit attempt
    fn commit_notification_status_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.calls.push(Call::Commit(transaction));
        ready(self.commit)
    }

    /// record callback rollback without replacing the source failure
    fn rollback_notification_status_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = ()> + Send {
        self.calls.push(Call::Rollback(transaction));
        ready(())
    }
}

/// build the exact global policy lookup
fn control_find(paused: bool) -> Call {
    Call::ControlFind(NotificationControlFindOrCreate {
        defaults: control(paused),
        where_key: NOTIFICATION_CONTROL_KEY,
    })
}

/// build the exact aggregate reset update
fn reset_update() -> NotificationStatusUpdate {
    NotificationStatusUpdate {
        expires_at_ms: NotificationStatusField::Set(None),
        in_flight_count: NotificationStatusField::Set(0.0),
        queued_count: NotificationStatusField::Set(0.0),
        request_result: NotificationStatusField::Set(None),
        where_channel: NOTIFICATION_STATUS_CHANNEL,
    }
}

/// build the exact transactional status creation query
fn status_find_or_create() -> NotificationStatusFindOrCreate {
    NotificationStatusFindOrCreate {
        defaults: status(None, 0.0, 0.0, None),
        where_channel: NOTIFICATION_STATUS_CHANNEL,
    }
}

/// build the exact locked status read query
fn status_locked_read() -> NotificationStatusLockedRead {
    NotificationStatusLockedRead {
        lock_for_update: true,
        where_channel: NOTIFICATION_STATUS_CHANNEL,
    }
}

#[test]
/// reads the uncached global row
fn policy_reads_the_uncached_global_row_and_propagates_pause_state() {
    let mut effects = FixtureEffects::new(1_000.0);
    effects.control_find = Ok(control(true));

    let result = settle(get_notification_policy(&mut effects));

    assert_eq!(result, Ok(NotificationPolicy { paused: true }));
    assert_eq!(effects.calls, vec![control_find(false)]);
}

#[test]
/// writes only changed policy state
fn policy_write_skips_matching_values_and_updates_only_a_difference() {
    let mut matching = FixtureEffects::new(1_000.0);
    matching.control_find = Ok(control(true));
    assert_eq!(
        settle(set_notifications_paused(true, &mut matching)),
        Ok(NotificationPolicy { paused: true })
    );
    assert_eq!(matching.calls, vec![control_find(true)]);

    let mut differing = FixtureEffects::new(1_000.0);
    differing.control_find = Ok(control(false));
    assert_eq!(
        settle(set_notifications_paused(true, &mut differing)),
        Ok(NotificationPolicy { paused: true })
    );
    assert_eq!(
        differing.calls,
        vec![
            control_find(true),
            Call::ControlUpdate(NotificationControlUpdate {
                paused: true,
                where_key: NOTIFICATION_CONTROL_KEY,
            }),
        ]
    );
}

#[test]
/// propagates unavailable policy storage
fn can_send_fails_closed_by_propagating_the_policy_store_error() {
    let mut effects = FixtureEffects::new(1_000.0);
    effects.control_find = Err("policy unavailable");

    assert_eq!(
        settle(can_send_notification(&mut effects)),
        Err("policy unavailable")
    );
    assert_eq!(effects.calls, vec![control_find(false)]);
}

#[test]
/// projects the current bounded dashboard
fn dashboard_projects_counts_aliases_result_and_policy_after_one_primary_key_read() {
    let mut effects = FixtureEffects::new(1_000.0);
    effects.status_by_pk = Ok(Some(status(
        Some(2_000.0),
        2.0,
        -7.0,
        Some(NotificationRequestResult::Failed),
    )));
    effects.control_find = Ok(control(true));

    let dashboard = settle(get_notification_dashboard(&mut effects)).unwrap();

    assert_eq!(dashboard.channels.push.in_flight, 2.0);
    assert_eq!(dashboard.channels.push.queued, 0.0);
    assert_eq!(
        dashboard.channels.push.queue_state,
        NotificationQueueState::Active
    );
    assert_eq!(
        dashboard.channels.push.request_result,
        Some(NotificationRequestResult::Failed)
    );
    assert_eq!(dashboard.in_flight, dashboard.channels.push.in_flight);
    assert_eq!(dashboard.queued, dashboard.channels.push.queued);
    assert_eq!(dashboard.queue_state, dashboard.channels.push.queue_state);
    assert_eq!(
        dashboard.request_result,
        dashboard.channels.push.request_result
    );
    assert_eq!(dashboard.policy, NotificationPolicy { paused: true });
    assert_eq!(
        effects.calls,
        vec![
            Call::StatusByPk(NOTIFICATION_STATUS_CHANNEL),
            control_find(false),
        ]
    );
}

#[test]
/// resets expired dashboard state first
fn dashboard_resets_an_expired_loaded_row_before_policy_lookup() {
    let mut effects = FixtureEffects::new(1_000.0);
    effects.status_by_pk = Ok(Some(status(
        Some(1_000.0),
        2.0,
        7.0,
        Some(NotificationRequestResult::Failed),
    )));

    let dashboard = settle(get_notification_dashboard(&mut effects)).unwrap();

    assert_eq!(dashboard.channels.push.in_flight, 0.0);
    assert_eq!(dashboard.channels.push.queued, 0.0);
    assert_eq!(
        dashboard.channels.push.queue_state,
        NotificationQueueState::NotQueued
    );
    assert_eq!(dashboard.channels.push.request_result, None);
    assert_eq!(
        effects.calls,
        vec![
            Call::StatusByPk(NOTIFICATION_STATUS_CHANNEL),
            Call::Begin(41),
            Call::StatusUpdate(41, reset_update()),
            Call::Commit(41),
            control_find(false),
        ]
    );
}

#[test]
/// preserves javascript nan comparisons
fn dashboard_preserves_javascript_nan_count_projection() {
    let mut effects = FixtureEffects::new(1_000.0);
    effects.status_by_pk = Ok(Some(status(None, f64::NAN, 1.0, None)));

    let dashboard = settle(get_notification_dashboard(&mut effects)).unwrap();

    assert!(dashboard.in_flight.is_nan());
    assert_eq!(dashboard.queued, 1.0);
    assert_eq!(dashboard.queue_state, NotificationQueueState::NotQueued);
}

#[test]
/// records one queued transaction
fn queued_uses_find_or_create_lock_update_and_ttl_in_one_transaction() {
    let mut effects = FixtureEffects::new(1_000.0);
    effects.status_locked = Ok(Some(status(None, 3.0, 2.0, None)));

    assert_eq!(settle(notification_queued(&mut effects)), Ok(()));
    assert_eq!(
        effects.calls,
        vec![
            Call::Begin(41),
            Call::StatusFindOrCreate(41, status_find_or_create()),
            Call::StatusLockedRead(41, status_locked_read()),
            Call::StatusUpdate(
                41,
                NotificationStatusUpdate {
                    expires_at_ms: NotificationStatusField::Set(Some(
                        1_000.0 + NOTIFICATION_STATUS_TTL_MS,
                    )),
                    in_flight_count: NotificationStatusField::Keep,
                    queued_count: NotificationStatusField::Set(3.0),
                    request_result: NotificationStatusField::Keep,
                    where_channel: NOTIFICATION_STATUS_CHANNEL,
                },
            ),
            Call::Commit(41),
        ]
    );
}

#[test]
/// records one dequeued transaction
fn dequeued_increments_in_flight_and_clamps_the_queue_like_javascript() {
    let mut effects = FixtureEffects::new(1_000.0);
    effects.status_locked = Ok(Some(status(None, 3.0, -4.0, None)));

    assert_eq!(settle(notification_dequeued(&mut effects)), Ok(()));
    assert_eq!(
        effects.calls[3],
        Call::StatusUpdate(
            41,
            NotificationStatusUpdate {
                expires_at_ms: NotificationStatusField::Set(Some(
                    1_000.0 + NOTIFICATION_STATUS_TTL_MS,
                )),
                in_flight_count: NotificationStatusField::Set(4.0),
                queued_count: NotificationStatusField::Set(0.0),
                request_result: NotificationStatusField::Keep,
                where_channel: NOTIFICATION_STATUS_CHANNEL,
            },
        )
    );
    assert_eq!(effects.calls.last(), Some(&Call::Commit(41)));
}

#[test]
/// records one finished transaction
fn finished_clamps_in_flight_and_persists_only_the_bounded_result() {
    let mut effects = FixtureEffects::new(1_000.0);
    effects.status_locked = Ok(Some(status(None, 0.0, 5.0, None)));

    assert_eq!(
        settle(notification_finished(
            NotificationRequestResult::Unavailable,
            &mut effects,
        )),
        Ok(())
    );
    assert_eq!(
        effects.calls[3],
        Call::StatusUpdate(
            41,
            NotificationStatusUpdate {
                expires_at_ms: NotificationStatusField::Set(Some(
                    1_000.0 + NOTIFICATION_STATUS_TTL_MS,
                )),
                in_flight_count: NotificationStatusField::Set(0.0),
                queued_count: NotificationStatusField::Keep,
                request_result: NotificationStatusField::Set(Some(
                    NotificationRequestResult::Unavailable,
                )),
                where_channel: NOTIFICATION_STATUS_CHANNEL,
            },
        )
    );
}

#[test]
/// resets before an expired mutation
fn expired_mutation_resets_the_loaded_row_before_applying_the_operation() {
    let mut effects = FixtureEffects::new(1_000.0);
    effects.status_locked = Ok(Some(status(
        Some(999.0),
        4.0,
        7.0,
        Some(NotificationRequestResult::Accepted),
    )));

    assert_eq!(settle(notification_queued(&mut effects)), Ok(()));
    assert_eq!(effects.calls[3], Call::StatusUpdate(41, reset_update()));
    assert_eq!(
        effects.calls[4],
        Call::StatusUpdate(
            41,
            NotificationStatusUpdate {
                expires_at_ms: NotificationStatusField::Set(Some(
                    1_000.0 + NOTIFICATION_STATUS_TTL_MS,
                )),
                in_flight_count: NotificationStatusField::Keep,
                queued_count: NotificationStatusField::Set(1.0),
                request_result: NotificationStatusField::Keep,
                where_channel: NOTIFICATION_STATUS_CHANNEL,
            },
        )
    );
    assert_eq!(effects.calls[5], Call::Commit(41));
}

#[test]
/// rolls back a missing locked row
fn missing_locked_row_rolls_back_with_the_dedicated_internal_error() {
    let mut effects = FixtureEffects::new(1_000.0);
    effects.status_locked = Ok(None);

    assert_eq!(
        settle(notification_queued(&mut effects)),
        Err(AdminNotificationStatusError::StatusRowMissing)
    );
    assert_eq!(
        effects.calls,
        vec![
            Call::Begin(41),
            Call::StatusFindOrCreate(41, status_find_or_create()),
            Call::StatusLockedRead(41, status_locked_read()),
            Call::Rollback(41),
        ]
    );
}

#[test]
/// preserves the original update failure
fn update_failure_rolls_back_and_preserves_the_storage_error() {
    let mut effects = FixtureEffects::new(1_000.0);
    effects.status_updates.push_back(Err("update failed"));

    assert_eq!(
        settle(notification_queued(&mut effects)),
        Err(AdminNotificationStatusError::Effect("update failed"))
    );
    assert_eq!(effects.calls.last(), Some(&Call::Rollback(41)));
}
