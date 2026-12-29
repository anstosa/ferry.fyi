//! Hold bounded WSF notification batches for one physical scheduler owner.

use super::{
    live_scheduler::LiveSchedulerError,
    push_runtime,
    wsf_https::MAX_BODY,
    wsf_notification_port::{Error, WsfNotificationPort},
};
use ferry_application::jobs::{
    alert_subscription_rules::AlertSubscriptionChannel,
    wsf_bulletin_notifications::{WsfBulletinNotification, project_wsf_bulletin},
    wsf_notification_dispatch::WsfNotificationDispatchRequest,
    wsf_notification_recipients::{NotificationRecipientData, WsfNotificationRecipients},
    wsf_notification_sql_recipients_port::WsfNotificationQueueMessage,
};
use futures_util::future::{Either, join, select};
use std::{
    collections::{HashSet, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc, watch};

const BATCH_CAPACITY: usize = 4;
// match the compatibility runner's usefulness window from batch admission
const BATCH_LIFETIME: Duration = Duration::from_secs(5 * 60);
const IDLE_POLL: Duration = Duration::from_millis(250);

pub(super) enum Category {
    Bulletin {
        channel: AlertSubscriptionChannel,
        data: NotificationRecipientData,
    },
    Legacy(WsfNotificationDispatchRequest),
}

pub(super) struct Candidate {
    pub(super) category: Category,
    pub(super) expires: SystemTime,
}

struct Batch {
    _slot: OwnedSemaphorePermit,
    candidates: VecDeque<Candidate>,
}

pub(super) struct Reservation {
    sender: mpsc::Sender<Batch>,
    slot: OwnedSemaphorePermit,
}

impl Reservation {
    /// Transfer a complete ordered batch and its slot without waiting on the runner.
    fn commit(
        self,
        categories: VecDeque<Category>,
        fence: &AtomicBool,
        now: impl FnOnce() -> SystemTime,
    ) -> Result<(), LiveSchedulerError> {
        // a true owner revocation also prevents the final bounded transfer
        if !fence.load(Ordering::Acquire) {
            return Err(LiveSchedulerError::Ownership);
        }
        // the owned permit guarantees space while the owner is alive
        if !categories.is_empty() {
            let expires = now() + BATCH_LIFETIME;
            let candidates = categories
                .into_iter()
                .map(|category| Candidate { category, expires })
                .collect();
            self.sender
                .try_send(Batch {
                    _slot: self.slot,
                    candidates,
                })
                .map_err(|_| LiveSchedulerError::Ownership)?;
        }
        Ok(())
    }
}

pub(super) struct BatchIngress {
    sender: mpsc::Sender<Batch>,
    slots: Arc<Semaphore>,
    admitted_bulletins: HashSet<String>,
}

impl BatchIngress {
    /// Keep channel and semaphore capacities aligned through in-flight custody.
    fn channel() -> (Self, mpsc::Receiver<Batch>) {
        let (sender, batches) = mpsc::channel(BATCH_CAPACITY);
        let slots = Arc::new(Semaphore::new(BATCH_CAPACITY));
        (
            Self {
                sender,
                slots,
                admitted_bulletins: HashSet::new(),
            },
            batches,
        )
    }

    /// Reserve capacity before any mutation can expose a new terminal generation.
    pub(super) fn reserve(&self) -> Result<Reservation, LiveSchedulerError> {
        let slot = Arc::clone(&self.slots)
            .try_acquire_owned()
            .map_err(|_| LiveSchedulerError::NotificationDeferred)?;
        Ok(Reservation {
            sender: self.sender.clone(),
            slot,
        })
    }

    /// Transfer the first eligible occurrence before retaining its cache identity.
    pub(super) fn commit_bulletins(
        &mut self,
        reserved: Reservation,
        bulletins: Vec<(String, WsfBulletinNotification)>,
        startup: f64,
        fence: &AtomicBool,
        now: impl FnOnce() -> SystemTime,
    ) -> Result<(), LiveSchedulerError> {
        let mut markers = HashSet::new();
        let mut candidates = VecDeque::new();
        // keep the source's first occurrence and ordering
        for (id, bulletin) in bulletins {
            // drop admitted repeats before copying source payloads
            if self.admitted_bulletins.contains(&id) || markers.contains(&id) {
                continue;
            }
            // preserve the bulletin's source age and urgency rules
            if let Ok((channel, data)) = project_wsf_bulletin(&bulletin, startup)
                .map_err(|_| LiveSchedulerError::Provider)?
            {
                markers.insert(id);
                candidates.push_back(Category::Bulletin { channel, data });
            }
        }
        reserved.commit(candidates, fence, now)?;
        // provider usefulness can expire while this cached source identity remains admitted
        self.admitted_bulletins.extend(markers);
        Ok(())
    }

    /// Admit a complete short category batch or leave its transitions unconsumed.
    pub(super) fn commit_legacy(
        &self,
        legacy: Vec<WsfNotificationDispatchRequest>,
        fence: &AtomicBool,
    ) -> Result<(), LiveSchedulerError> {
        // a projection with no sends can promote its transition state immediately
        if legacy.is_empty() {
            return Ok(());
        }
        // cap the whole source batch without losing part of its transition history
        if legacy.iter().map(candidate_bytes).sum::<usize>() > MAX_BODY {
            return Err(LiveSchedulerError::NotificationDeferred);
        }
        self.reserve()?.commit(
            legacy.into_iter().map(Category::Legacy).collect(),
            fence,
            SystemTime::now,
        )
    }
}

/// Measure the source fields retained in each legacy candidate.
fn candidate_bytes(request: &WsfNotificationDispatchRequest) -> usize {
    let query = request.recipient_query();
    size_of::<WsfNotificationDispatchRequest>()
        + query.data.body.len()
        + query.data.date.len()
        + query.data.terminal_id.len()
        + query.data.title.len()
        + query.data.url.len()
        + query.departure_terminal_id.len()
        + std::mem::size_of_val(query.departure_times)
        + query.terminal_ids.iter().map(String::len).sum::<usize>()
}

pub(super) struct Runner {
    batches: mpsc::Receiver<Batch>,
    port: WsfNotificationPort,
    push: Arc<push_runtime::Runtime>,
}

impl Runner {
    /// Create a bounded ingress for the dedicated Jobs runner.
    pub(super) fn new(
        port: WsfNotificationPort,
        push: Arc<push_runtime::Runtime>,
    ) -> (BatchIngress, Self) {
        let (ingress, batches) = BatchIngress::channel();
        (
            ingress,
            Self {
                batches,
                port,
                push,
            },
        )
    }

    /// Poll expansion separately from the single physical transport lane.
    pub(super) async fn run(
        self,
        fence: Arc<AtomicBool>,
        stopped: watch::Receiver<bool>,
        diagnostics: bool,
    ) -> Result<(), LiveSchedulerError> {
        let Self {
            mut batches,
            mut port,
            push,
        } = self;
        port.set_fence(Arc::clone(&fence));
        let mut recipients = WsfNotificationRecipients::new(port);
        let expanded = Notify::new();
        join(
            expand(&push, &fence, stopped.clone(), &expanded, diagnostics),
            join(
                deliver_phases(&push, &fence, stopped.clone(), &expanded, diagnostics),
                send_batches(
                    &mut batches,
                    &mut recipients,
                    &push,
                    &fence,
                    stopped,
                    diagnostics,
                ),
            ),
        )
        .await;
        recipients.port().close().await;
        Ok(())
    }
}

/// Progress durable expansion while an unrelated provider attempt can remain held.
async fn expand(
    push: &push_runtime::Runtime,
    fence: &AtomicBool,
    mut stopped: watch::Receiver<bool>,
    expanded: &Notify,
    diagnostics: bool,
) {
    // runnable pages are bounded and recheck the captured owner each time
    while fence.load(Ordering::Acquire) {
        match push.deliveries().expand_one(fence).await {
            Ok(true) => {
                expanded.notify_one();
                continue;
            }
            Ok(false) => {}
            Err(_) => report(diagnostics, "expansion-unavailable"),
        }
        // a stopped owner leaves any unmaterialized phase in durable custody
        if wait_tick(&mut stopped).await {
            break;
        }
    }
}

/// Wait for durable phases independently of a legacy message's provider retry delay.
async fn deliver_phases(
    push: &push_runtime::Runtime,
    fence: &Arc<AtomicBool>,
    mut stopped: watch::Receiver<bool>,
    expanded: &Notify,
    diagnostics: bool,
) {
    // the shared final queue serializes physical calls and rechecks the owner
    while fence.load(Ordering::Acquire) {
        match push.deliver_one(Arc::clone(fence)).await {
            Ok(true) => continue,
            Ok(false) => {}
            Err(_) => report(diagnostics, "delivery-unavailable"),
        }
        // new phase work can take the next slot while legacy retries sleep
        if matches!(
            select(
                Box::pin(wait_tick(&mut stopped)),
                Box::pin(expanded.notified())
            )
            .await,
            Either::Left((true, _))
        ) {
            break;
        }
    }
}

/// Retain the entire legacy tail and hand one destination at a time to the shared sender.
async fn send_batches(
    batches: &mut mpsc::Receiver<Batch>,
    recipients: &mut WsfNotificationRecipients<WsfNotificationPort>,
    push: &push_runtime::Runtime,
    fence: &Arc<AtomicBool>,
    mut stopped: watch::Receiver<bool>,
    diagnostics: bool,
) {
    let mut batch: Option<Batch> = None;
    let mut after = None;
    let mut page = VecDeque::new();
    // shutdown drops pending work while a handed provider attempt drains in this future
    while fence.load(Ordering::Acquire) {
        let Some(current) = batch.as_mut() else {
            match select(Box::pin(wait_tick(&mut stopped)), Box::pin(batches.recv())).await {
                Either::Left((true, _)) | Either::Right((None, _)) => break,
                Either::Left((false, _)) => {}
                Either::Right((next, _)) => batch = next,
            }
            continue;
        };
        let Some(candidate) = current.candidates.front() else {
            batch = None;
            continue;
        };
        // drop expired work explicitly including any unsubmitted recipient page
        if candidate.expires <= SystemTime::now() {
            report(diagnostics, "expired");
            advance_candidate(current, &mut after, &mut page);
            continue;
        }
        // only one destination can be in physical transport custody
        if let Some(message) = page.pop_front() {
            let _ = push
                .submit_wsf_until(message, Arc::clone(fence), candidate.expires)
                .await
                .inspect_err(|_| report(diagnostics, "submission-unresolved"));
            continue;
        }
        match WsfNotificationPort::recipient_page(recipients, candidate, after.as_deref()).await {
            Ok((messages, Some(cursor))) => {
                after = Some(cursor);
                page = messages.into();
            }
            Ok((_, None)) => advance_candidate(current, &mut after, &mut page),
            Err(Error::Ownership) => break,
            Err(_) => {
                // retain the exact page cursor and let scan errors retry before expiry
                report(diagnostics, "recipient-page-unavailable");
                // cancellation interrupts the bounded retry wait
                if wait_tick(&mut stopped).await {
                    break;
                }
            }
        }
    }
    batches.close();
    // dispose every committed but unsent batch on true owner loss
    while batches.try_recv().is_ok() {}
}

/// Wait briefly for more work and wake immediately on owner shutdown.
async fn wait_tick(stopped: &mut watch::Receiver<bool>) -> bool {
    matches!(
        select(
            Box::pin(stopped.changed()),
            Box::pin(tokio::time::sleep(IDLE_POLL))
        )
        .await,
        Either::Left(_)
    )
}

/// Advance only after the entire candidate has settled or expired.
fn advance_candidate(
    batch: &mut Batch,
    after: &mut Option<String>,
    page: &mut VecDeque<WsfNotificationQueueMessage>,
) {
    batch.candidates.pop_front();
    *after = None;
    page.clear();
}

/// Report bounded source outcomes without logging destinations or payloads.
fn report(diagnostics: bool, outcome: &'static str) {
    // preserve development and fixture isolation
    if diagnostics {
        eprintln!("ferry scheduler job=push-queue-submit outcome={outcome}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferry_application::jobs::wsf_bulletin_notifications::WsfBulletinLevel;
    use std::time::UNIX_EPOCH;

    /// Project a synthetic high-priority bulletin through the real queue ingress.
    fn bulletin(title: &str, date: f64) -> WsfBulletinNotification {
        WsfBulletinNotification {
            body_html: "<p>Fixture service notice</p>".to_owned(),
            body_text: "Fixture service notice".to_owned(),
            date,
            ignore_all: false,
            level: WsfBulletinLevel::High,
            route_prefix: "All".to_owned(),
            terminal_id: "7".to_owned(),
            title: title.to_owned(),
            url: None,
        }
    }

    /// Keep the slot occupied across a received batch's entire delivery tail.
    #[test]
    fn holds_capacity_until_in_flight_batch_settles() {
        let (mut ingress, mut receiver) = BatchIngress::channel();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        let reserved = ingress.reserve().unwrap();
        let held: Vec<_> = (1..BATCH_CAPACITY)
            .map(|_| ingress.reserve().unwrap())
            .collect();
        assert!(matches!(
            ingress.reserve(),
            Err(LiveSchedulerError::NotificationDeferred)
        ));
        ingress
            .commit_bulletins(
                reserved,
                vec![("a".to_owned(), bulletin("A", now))],
                now,
                &AtomicBool::new(true),
                SystemTime::now,
            )
            .unwrap();
        let running = receiver.try_recv().unwrap();
        assert!(matches!(
            ingress.reserve(),
            Err(LiveSchedulerError::NotificationDeferred)
        ));
        drop(running);
        assert!(ingress.reserve().is_ok());
        drop(held);
    }

    /// Separate original source eligibility from the new five-minute delivery deadline.
    #[test]
    fn bulletin_age_does_not_reset_admission_or_shorten_the_batch_deadline() {
        let (mut ingress, mut receiver) = BatchIngress::channel();
        let before = SystemTime::now();
        let source_date = before.duration_since(UNIX_EPOCH).unwrap().as_secs_f64() - 3_600.0;
        let input = [("a".to_owned(), bulletin("Original bulletin", source_date))];
        let fence = AtomicBool::new(true);
        ingress
            .commit_bulletins(
                ingress.reserve().unwrap(),
                input.to_vec(),
                source_date - 10.0,
                &fence,
                || before,
            )
            .unwrap();
        let batch = receiver.try_recv().unwrap();
        // an eligible hour-old bulletin receives the full deadline from admission
        let expires = batch.candidates.front().unwrap().expires;
        assert_eq!(expires, before + BATCH_LIFETIME);
        drop(batch);
        // force observes this committed identity after the original send window
        ingress
            .commit_bulletins(
                ingress.reserve().unwrap(),
                input.to_vec(),
                source_date - 10.0,
                &fence,
                || expires + Duration::from_secs(1),
            )
            .unwrap();
        assert!(receiver.try_recv().is_err());
    }

    /// Leave a failed staged batch inert and preserve source-order replay after settlement.
    #[test]
    fn rejected_handoff_leaves_source_ids_repeatable() {
        let (mut ingress, mut receiver) = BatchIngress::channel();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        let reservation = ingress.reserve().unwrap();
        drop(reservation);
        assert!(ingress.admitted_bulletins.is_empty());
        assert!(receiver.try_recv().is_err());

        let revoked = AtomicBool::new(false);
        assert!(matches!(
            ingress.commit_bulletins(
                ingress.reserve().unwrap(),
                vec![("z".to_owned(), bulletin("First", now))],
                now,
                &revoked,
                SystemTime::now,
            ),
            Err(LiveSchedulerError::Ownership)
        ));
        assert!(ingress.admitted_bulletins.is_empty());
        assert!(receiver.try_recv().is_err());
        let ordered = [
            ("z".to_owned(), bulletin("First", now)),
            ("a".to_owned(), bulletin("Second", now)),
            ("z".to_owned(), bulletin("Duplicate", now)),
        ];
        ingress
            .commit_bulletins(
                ingress.reserve().unwrap(),
                ordered.to_vec(),
                now,
                &AtomicBool::new(true),
                SystemTime::now,
            )
            .unwrap();
        let staged = receiver.try_recv().unwrap();
        let titles: Vec<_> = staged
            .candidates
            .iter()
            .map(|candidate| match &candidate.category {
                Category::Bulletin { data, .. } => data.title.as_str(),
                Category::Legacy(_) => panic!("unexpected candidate"),
            })
            .collect();
        assert_eq!(titles, ["First", "Second"]);
        ingress
            .commit_bulletins(
                ingress.reserve().unwrap(),
                ordered.to_vec(),
                now,
                &AtomicBool::new(true),
                SystemTime::now,
            )
            .unwrap();
        assert!(receiver.try_recv().is_err());
    }
}
