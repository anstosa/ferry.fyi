//! compose each WSF notification category with the real recipient scanner.

use std::{future::Future, rc::Rc};

use super::{
    alert_subscription_rules::{AlertRuleCurrentTime, AlertRuleSourceTime},
    push_queue_submit::PushSendResult,
    wsf_cancellation_notifications::{
        WsfCancellationNotificationError, WsfCancellationNotificationReport,
        WsfCancellationNotificationState, WsfCancellationProjectionPort, WsfNotificationTerminal,
        send_wsf_cancellation_notifications,
    },
    wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
    wsf_delay_notifications::{
        WsfDelayNotificationDirectory, WsfDelayNotificationEffects, WsfDelayNotificationError,
        WsfDelayNotificationReport, WsfDelayNotificationTerminal, WsfDelayNotifications,
    },
    wsf_notification_dispatch::{
        WsfCompletedOneTimeSailing, WsfNotificationDispatchPort, WsfNotificationRecipientQuery,
    },
    wsf_notification_recipients::{
        WsfNotificationRecipients, WsfNotificationRecipientsError, WsfNotificationRecipientsPort,
        WsfRecipientPushMessage,
    },
    wsf_public_schedule_cache::WsfPublicScheduleHandle,
    wsf_public_schedule_record::WsfPublicScheduleRecord,
    wsf_sailing_lifecycle_notifications::{
        WsfSailingLifecycleBaseUrl, WsfSailingLifecycleCache, WsfSailingLifecycleClock,
        WsfSailingLifecycleNotificationError, WsfSailingLifecycleNotificationReport,
        WsfSailingLifecycleNotificationState, send_wsf_sailing_lifecycle_notifications,
    },
    wsf_vessel_model_cache::WsfVesselPublication,
};

/// own a tri-state supplied time while the cancellation adapter awaits recipients.
enum OwnedAlertRuleCurrentTime {
    Omitted,
    SuppliedValid(AlertRuleSourceTime),
    SuppliedInvalid,
}

impl OwnedAlertRuleCurrentTime {
    /// copy the discriminant and clone only a valid supplied civil-time value.
    fn from_borrowed(value: AlertRuleCurrentTime<'_>) -> Self {
        match value {
            AlertRuleCurrentTime::Omitted => Self::Omitted,
            AlertRuleCurrentTime::SuppliedValid(time) => Self::SuppliedValid(time.clone()),
            AlertRuleCurrentTime::SuppliedInvalid => Self::SuppliedInvalid,
        }
    }

    /// borrow the owned civil-time value for one synchronous recipient query handoff.
    const fn as_borrowed(&self) -> AlertRuleCurrentTime<'_> {
        match self {
            Self::Omitted => AlertRuleCurrentTime::Omitted,
            Self::SuppliedValid(time) => AlertRuleCurrentTime::SuppliedValid(time),
            Self::SuppliedInvalid => AlertRuleCurrentTime::SuppliedInvalid,
        }
    }
}

/// supply separate ordered snapshots and category-specific projection authorities.
pub trait WsfNotificationCategorySource:
    WsfCapacityProjectedTimingClock + WsfDelayNotificationDirectory + WsfSailingLifecycleClock
{
    type CancellationSnapshotError;
    type DelaySnapshotError;
    type LifecycleSnapshotError;
    type CancellationRuntimeError;
    type LifecycleSnapshot: WsfSailingLifecycleCache;

    /// return cancellation records in the source cache's current iteration order.
    fn cancellation_records(
        &mut self,
    ) -> Result<Vec<Rc<WsfPublicScheduleRecord>>, Self::CancellationSnapshotError>;

    /// return delay handles in the source cache's independently observed order.
    fn delay_handles(&mut self) -> Result<Vec<WsfPublicScheduleHandle>, Self::DelaySnapshotError>;

    /// return one independently owned lifecycle schedule, terminal, and vessel snapshot.
    fn lifecycle_snapshot(
        &mut self,
    ) -> Result<Self::LifecycleSnapshot, Self::LifecycleSnapshotError>;

    /// resolve the current WSF service date for one cancellation candidate.
    fn cancellation_service_date(&mut self) -> Result<String, Self::CancellationRuntimeError>;

    /// resolve one cancellation formatter terminal by canonical identifier.
    fn cancellation_terminal(&mut self, terminal_id: &str) -> Option<WsfNotificationTerminal>;

    /// format one cancellation sailing time with the installed local label authority.
    fn cancellation_sailing_time_label(
        &mut self,
        time: f64,
    ) -> Result<String, Self::CancellationRuntimeError>;

    /// borrow the cancellation source base URL without route normalization.
    fn cancellation_base_url(&self) -> &str;

    /// sample the cancellation `Date.now()` call site.
    fn cancellation_now_epoch_millis(&mut self) -> i64;

    /// sample the delay `Date.now()` call site.
    fn delay_now_epoch_millis(&mut self) -> i64;

    /// borrow the already validated lifecycle base URL.
    fn lifecycle_base_url(&self) -> &WsfSailingLifecycleBaseUrl;
}

/// preserve cancellation runtime and recipient failures without string conversion.
#[derive(Debug, PartialEq)]
pub enum WsfCancellationActorPortError<S, R> {
    Source(S),
    Recipients(R),
}

/// separate cancellation snapshot rejection from the actual category actor result.
#[derive(Debug, PartialEq)]
pub enum WsfCancellationActorCompositionError<S, C, R> {
    Snapshot(S),
    Actor(WsfCancellationNotificationError<WsfCancellationActorPortError<C, R>>),
}

/// separate delay snapshot rejection from projection and recipient failures.
#[derive(Debug, PartialEq)]
pub enum WsfDelayActorCompositionError<S, T, R> {
    Snapshot(S),
    Actor(WsfDelayNotificationError<T, R>),
}

/// separate lifecycle snapshot rejection from projection, URL, and recipient failures.
#[derive(Debug, PartialEq)]
pub enum WsfLifecycleActorCompositionError<S, R> {
    Snapshot(S),
    Actor(WsfSailingLifecycleNotificationError<R>),
}

/// retain all three category state machines around one real recipient scanner.
pub struct WsfNotificationActorComposition<P> {
    cancellation: WsfCancellationNotificationState,
    delay: WsfDelayNotifications,
    lifecycle: WsfSailingLifecycleNotificationState,
    recipients: WsfNotificationRecipients<P>,
}

impl<P> WsfNotificationActorComposition<P> {
    /// construct empty category state around the supplied recipient runtime.
    pub fn new(recipient_port: P) -> Self {
        Self {
            cancellation: WsfCancellationNotificationState::default(),
            delay: WsfDelayNotifications::default(),
            lifecycle: WsfSailingLifecycleNotificationState::new(),
            recipients: WsfNotificationRecipients::new(recipient_port),
        }
    }

    /// borrow the real recipient scanner for diagnostics without exposing tokens.
    pub const fn recipients(&self) -> &WsfNotificationRecipients<P> {
        &self.recipients
    }

    /// recover the recipient runtime after category execution completes.
    pub fn into_recipient_port(self) -> P {
        self.recipients.into_port()
    }
}

impl<P> WsfNotificationActorComposition<P>
where
    P: WsfNotificationRecipientsPort,
{
    /// observe a fresh cancellation snapshot and run only the cancellation actor.
    pub async fn send_cancellations<S>(
        &mut self,
        source: &mut S,
    ) -> Result<
        WsfCancellationNotificationReport,
        WsfCancellationActorCompositionError<
            S::CancellationSnapshotError,
            S::CancellationRuntimeError,
            WsfNotificationRecipientsError<P::RuntimeError>,
        >,
    >
    where
        S: WsfNotificationCategorySource,
    {
        let records = source
            .cancellation_records()
            .map_err(WsfCancellationActorCompositionError::Snapshot)?;
        let mut effects = CancellationEffects {
            source,
            recipients: &mut self.recipients,
        };
        send_wsf_cancellation_notifications(
            &mut self.cancellation,
            records.iter().map(Rc::as_ref),
            &mut effects,
        )
        .await
        .map_err(WsfCancellationActorCompositionError::Actor)
    }

    /// observe a fresh delay snapshot and run only the delay actor.
    pub async fn send_delays<S>(
        &mut self,
        source: &mut S,
    ) -> Result<
        WsfDelayNotificationReport,
        WsfDelayActorCompositionError<
            S::DelaySnapshotError,
            <S as WsfCapacityProjectedTimingClock>::Error,
            WsfNotificationRecipientsError<P::RuntimeError>,
        >,
    >
    where
        S: WsfNotificationCategorySource,
    {
        let handles = source
            .delay_handles()
            .map_err(WsfDelayActorCompositionError::Snapshot)?;
        let mut effects = DelayEffects {
            source,
            recipients: &mut self.recipients,
        };
        self.delay
            .send(&handles, &mut effects)
            .await
            .map_err(WsfDelayActorCompositionError::Actor)
    }

    /// observe a fresh lifecycle snapshot and run only the lifecycle actor.
    pub async fn send_sailing_lifecycle<S>(
        &mut self,
        source: &mut S,
    ) -> Result<
        WsfSailingLifecycleNotificationReport,
        WsfLifecycleActorCompositionError<
            S::LifecycleSnapshotError,
            WsfNotificationRecipientsError<P::RuntimeError>,
        >,
    >
    where
        S: WsfNotificationCategorySource,
    {
        let snapshot = source
            .lifecycle_snapshot()
            .map_err(WsfLifecycleActorCompositionError::Snapshot)?;
        let base_url = source.lifecycle_base_url().clone();
        send_wsf_sailing_lifecycle_notifications(
            &mut self.lifecycle,
            &snapshot,
            source,
            &base_url,
            &mut self.recipients,
        )
        .await
        .map_err(WsfLifecycleActorCompositionError::Actor)
    }
}

/// join cancellation-only source lookups with the actual recipient scanner.
struct CancellationEffects<'a, S, P> {
    source: &'a mut S,
    recipients: &'a mut WsfNotificationRecipients<P>,
}

impl<S, P> WsfNotificationDispatchPort for CancellationEffects<'_, S, P>
where
    S: WsfNotificationCategorySource,
    P: WsfNotificationRecipientsPort,
{
    type Error = WsfCancellationActorPortError<
        S::CancellationRuntimeError,
        WsfNotificationRecipientsError<P::RuntimeError>,
    >;
    type Message = WsfRecipientPushMessage;

    /// delegate one exact query to the real recipient scanner.
    fn query_recipients(
        &mut self,
        query: WsfNotificationRecipientQuery<'_>,
    ) -> impl Future<Output = Result<Vec<Self::Message>, Self::Error>> + '_ {
        let channel = query.channel;
        let current_time = OwnedAlertRuleCurrentTime::from_borrowed(query.current_time);
        let data = query.data.clone();
        let departure_terminal_id = query.departure_terminal_id.to_owned();
        let departure_times = query.departure_times.to_vec();
        let one_time_only = query.one_time_only;
        let terminal_ids = query.terminal_ids.to_vec();
        async move {
            let query = WsfNotificationRecipientQuery {
                channel,
                current_time: current_time.as_borrowed(),
                data: &data,
                departure_terminal_id: &departure_terminal_id,
                departure_times: &departure_times,
                one_time_only,
                terminal_ids: &terminal_ids,
            };
            self.recipients
                .query_recipients(query)
                .await
                .map_err(WsfCancellationActorPortError::Recipients)
        }
    }

    /// delegate one exact message to the real recipient scanner's final queue.
    async fn submit_push(&mut self, message: Self::Message) -> Result<PushSendResult, Self::Error> {
        self.recipients
            .submit_push(message)
            .await
            .map_err(WsfCancellationActorPortError::Recipients)
    }

    /// delegate cleanup even though cancellation requests never carry it.
    fn remove_completed_one_time_sailing(
        &mut self,
        completed: &WsfCompletedOneTimeSailing,
    ) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        let completed = completed.clone();
        async move {
            self.recipients
                .remove_completed_one_time_sailing(&completed)
                .await
                .map_err(WsfCancellationActorPortError::Recipients)
        }
    }
}

impl<S, P> WsfCancellationProjectionPort for CancellationEffects<'_, S, P>
where
    S: WsfNotificationCategorySource,
    P: WsfNotificationRecipientsPort,
{
    type Error = <Self as WsfNotificationDispatchPort>::Error;

    /// preserve a typed source service-date failure.
    fn current_service_date(&mut self) -> Result<String, Self::Error> {
        self.source
            .cancellation_service_date()
            .map_err(WsfCancellationActorPortError::Source)
    }

    /// delegate terminal lookup to the source snapshot boundary.
    fn terminal(&mut self, terminal_id: &str) -> Option<WsfNotificationTerminal> {
        self.source.cancellation_terminal(terminal_id)
    }

    /// preserve a typed source sailing-label failure.
    fn sailing_time_label(&mut self, time: f64) -> Result<String, Self::Error> {
        self.source
            .cancellation_sailing_time_label(time)
            .map_err(WsfCancellationActorPortError::Source)
    }

    /// borrow the source-owned cancellation base URL.
    fn base_url(&self) -> &str {
        self.source.cancellation_base_url()
    }

    /// sample the exact cancellation notification clock.
    fn now_epoch_ms(&mut self) -> i64 {
        self.source.cancellation_now_epoch_millis()
    }
}

/// join delay-only projection and directory reads with the actual recipient scanner.
struct DelayEffects<'a, S, P> {
    source: &'a mut S,
    recipients: &'a mut WsfNotificationRecipients<P>,
}

impl<S, P> WsfCapacityProjectedTimingClock for DelayEffects<'_, S, P>
where
    S: WsfNotificationCategorySource,
    P: WsfNotificationRecipientsPort,
{
    type Error = <S as WsfCapacityProjectedTimingClock>::Error;
    type PacificServiceDate = <S as WsfCapacityProjectedTimingClock>::PacificServiceDate;

    /// delegate the live timing clock without caching it across slots.
    fn local_now_seconds(&mut self) -> f64 {
        WsfCapacityProjectedTimingClock::local_now_seconds(self.source)
    }

    /// delegate each Pacific service-date projection with its typed failure.
    fn pacific_service_date(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        self.source.pacific_service_date(epoch_seconds)
    }
}

impl<S, P> WsfDelayNotificationDirectory for DelayEffects<'_, S, P>
where
    S: WsfNotificationCategorySource,
    P: WsfNotificationRecipientsPort,
{
    /// delegate exact terminal display lookup.
    fn delay_notification_terminal(
        &self,
        terminal_id: &str,
    ) -> Option<WsfDelayNotificationTerminal> {
        self.source.delay_notification_terminal(terminal_id)
    }

    /// borrow the source-owned delay base URL.
    fn delay_notification_base_url(&self) -> &str {
        self.source.delay_notification_base_url()
    }

    /// delegate current vessel status to the held source
    fn delay_notification_vessel(&self, vessel_id: &str) -> Option<Rc<WsfVesselPublication>> {
        self.source.delay_notification_vessel(vessel_id)
    }
}

impl<S, P> WsfNotificationDispatchPort for DelayEffects<'_, S, P>
where
    S: WsfNotificationCategorySource,
    P: WsfNotificationRecipientsPort,
{
    type Error = WsfNotificationRecipientsError<P::RuntimeError>;
    type Message = WsfRecipientPushMessage;

    /// delegate one exact query to the real recipient scanner.
    fn query_recipients(
        &mut self,
        query: WsfNotificationRecipientQuery<'_>,
    ) -> impl Future<Output = Result<Vec<Self::Message>, Self::Error>> + '_ {
        self.recipients.query_recipients(query)
    }

    /// delegate one exact message to the real recipient scanner's final queue.
    fn submit_push(
        &mut self,
        message: Self::Message,
    ) -> impl Future<Output = Result<PushSendResult, Self::Error>> + '_ {
        self.recipients.submit_push(message)
    }

    /// delegate cleanup even though delay requests never carry it.
    fn remove_completed_one_time_sailing(
        &mut self,
        completed: &WsfCompletedOneTimeSailing,
    ) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        self.recipients.remove_completed_one_time_sailing(completed)
    }
}

impl<S, P> WsfDelayNotificationEffects for DelayEffects<'_, S, P>
where
    S: WsfNotificationCategorySource,
    P: WsfNotificationRecipientsPort,
{
    /// sample the exact delay notification clock.
    fn delay_notification_now_millis(&mut self) -> i64 {
        self.source.delay_now_epoch_millis()
    }
}

#[cfg(test)]
#[path = "wsf_notification_actor_composition_tests.rs"]
mod tests;
