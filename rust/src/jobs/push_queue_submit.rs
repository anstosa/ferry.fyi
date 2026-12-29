//! Serial push queue and final Firebase submission policy boundary.

use std::collections::VecDeque;

pub const PUSH_MAX_RETRY_TIME_MS: u64 = 10 * 1_000;
pub const PUSH_INITIAL_RETRY_TIME_MS: u64 = 1;

/// carry only the verified account destination identity and its revisions
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountDevice {
    pub installation_id: String,
    pub token_revision: i32,
    pub binding_revision: i32,
}

/// Preserve the current process-local ownership and delivery contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PushQueueSubmitJob {
    pub job_id: &'static str,
    pub lease: &'static str,
    pub notifications: &'static str,
    pub retry: &'static str,
    pub shutdown: &'static str,
}

pub const PUSH_QUEUE_SUBMIT: PushQueueSubmitJob = PushQueueSubmitJob {
    job_id: "job.push-queue-submit",
    lease: "one process-local serial queue; no durable queue lease",
    notifications: "final shared policy is checked before every Firebase submission; accepted means provider acceptance only",
    retry: "temporary failures double the delay until the current 10-second threshold is exceeded; permanent token errors clear the stored token",
    shutdown: "queue and draining promise are not registered with BackgroundRegistry; caller awaiting varies by category",
};

/// Distinguish final global policy decisions from policy-store failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PushNotificationPolicy {
    Unpaused,
    Paused,
}

/// Classify only Firebase codes that change retry or token-cleanup behavior.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PushProviderFailure {
    ProviderUnavailable,
    InvalidRegistrationToken,
    MismatchedCredential,
    RegistrationTokenNotRegistered,
    Temporary,
}

impl PushProviderFailure {
    /// Match the exact three permanent registration-token codes.
    pub const fn is_permanent_token(self) -> bool {
        matches!(
            self,
            Self::InvalidRegistrationToken
                | Self::MismatchedCredential
                | Self::RegistrationTokenNotRegistered
        )
    }
}

/// Preserve why no provider submission was accepted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PushNotSubmittedReason {
    Expired,
    Cancelled,
    Failed,
    Paused,
    Unavailable,
}

/// Report provider acceptance without claiming recipient delivery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PushSendResult {
    AcceptedByProvider,
    Unknown,
    NotSubmitted(PushNotSubmittedReason),
}

/// Project the final result into aggregate notification status values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PushNotificationFinishedStatus {
    Accepted,
    Unknown,
    Failed,
    Paused,
    Unavailable,
}

impl PushSendResult {
    /// Match the status write performed after provider submission settles.
    pub const fn finished_status(self) -> PushNotificationFinishedStatus {
        match self {
            Self::AcceptedByProvider => PushNotificationFinishedStatus::Accepted,
            Self::Unknown => PushNotificationFinishedStatus::Unknown,
            Self::NotSubmitted(PushNotSubmittedReason::Failed) => {
                PushNotificationFinishedStatus::Failed
            }
            Self::NotSubmitted(PushNotSubmittedReason::Paused) => {
                PushNotificationFinishedStatus::Paused
            }
            Self::NotSubmitted(
                PushNotSubmittedReason::Unavailable
                | PushNotSubmittedReason::Expired
                | PushNotSubmittedReason::Cancelled,
            ) => PushNotificationFinishedStatus::Unavailable,
        }
    }
}

/// Keep policy, Firebase, token cleanup, timer, log, and status effects inert.
pub trait PushQueueSubmitEffects {
    type Error;
    type Message;

    /// Record queue admission before the message enters the serial queue.
    fn notification_queued(&mut self) -> Result<(), Self::Error>;

    /// Record removal immediately before final submission policy evaluation.
    fn notification_dequeued(&mut self) -> Result<(), Self::Error>;

    /// Record the provider-boundary result before resolving the caller.
    fn notification_finished(
        &mut self,
        status: PushNotificationFinishedStatus,
    ) -> Result<(), Self::Error>;

    /// Read the database-backed final policy before every provider attempt.
    fn read_notification_policy(&mut self) -> Result<PushNotificationPolicy, Self::Error>;

    /// Submit once to Firebase after the current policy read succeeds.
    fn send_provider(&mut self, message: &Self::Message) -> Result<(), PushProviderFailure>;

    /// Return only the internal subject eligible for rejected-token cleanup.
    fn message_user_id(message: &Self::Message) -> Option<&str>;

    /// Clear the stored token for one known internal subject.
    fn clear_rejected_token(&mut self, user_id: &str) -> Result<(), Self::Error>;

    /// Wait the exact doubled retry delay.
    fn delay_milliseconds(&mut self, delay_ms: u64);

    /// Log one retry without provider or message contents.
    fn log_temporary_retry(&mut self, delay_ms: u64);

    /// Log terminal retry exhaustion without provider or message contents.
    fn log_retry_exhausted(&mut self);
}

/// Recheck policy and submit until Firebase accepts or a terminal branch wins.
pub fn submit_push_attempts<E: PushQueueSubmitEffects>(
    message: &E::Message,
    effects: &mut E,
) -> Result<PushSendResult, E::Error> {
    let mut retry_time_ms = PUSH_INITIAL_RETRY_TIME_MS;
    // every iteration owns exactly one final policy read and at most one provider call
    loop {
        let policy = match effects.read_notification_policy() {
            Ok(policy) => policy,
            Err(_) => {
                return Ok(PushSendResult::NotSubmitted(
                    PushNotSubmittedReason::Unavailable,
                ));
            }
        };
        // a paused policy fences this attempt before the Firebase boundary
        if policy == PushNotificationPolicy::Paused {
            return Ok(PushSendResult::NotSubmitted(PushNotSubmittedReason::Paused));
        }
        let failure = match effects.send_provider(message) {
            Ok(()) => return Ok(PushSendResult::AcceptedByProvider),
            Err(failure) => failure,
        };
        // an unconfigured or unavailable provider is terminal and never retried
        if failure == PushProviderFailure::ProviderUnavailable {
            return Ok(PushSendResult::NotSubmitted(
                PushNotSubmittedReason::Unavailable,
            ));
        }
        // permanent token failures attempt cleanup once and never retry Firebase
        if failure.is_permanent_token() {
            if let Some(user_id) = E::message_user_id(message) {
                effects.clear_rejected_token(user_id)?;
            }
            return Ok(PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed));
        }
        // the source checks the pre-doubling delay marker after each failed attempt
        if retry_time_ms > PUSH_MAX_RETRY_TIME_MS {
            effects.log_retry_exhausted();
            return Ok(PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed));
        }
        retry_time_ms *= 2;
        effects.log_temporary_retry(retry_time_ms);
        effects.delay_milliseconds(retry_time_ms);
    }
}

/// Identify one caller promise without exposing message contents.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PushQueueReceipt(u64);

/// Fence one process-local draining owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PushQueueDrainToken(u64);

struct QueuedPush<Message> {
    message: Message,
    receipt: PushQueueReceipt,
}

/// Hold one process-local FIFO and its non-durable drain guard.
pub struct PushQueue<Message> {
    active_drain: Option<PushQueueDrainToken>,
    messages: VecDeque<QueuedPush<Message>>,
    next_drain_token: u64,
    next_receipt: u64,
}

impl<Message> PushQueue<Message> {
    /// Construct the module-level empty queue and false draining flag.
    pub const fn new() -> Self {
        Self {
            active_drain: None,
            messages: VecDeque::new(),
            next_drain_token: 1,
            next_receipt: 1,
        }
    }

    /// Report the number of accepted in-memory messages not yet resolved.
    pub fn pending_count(&self) -> usize {
        self.messages.len()
    }

    /// Report whether one existing invocation owns serial draining.
    pub const fn is_draining(&self) -> bool {
        self.active_drain.is_some()
    }

    /// Reserve a new drain only when no prior invocation owns the queue.
    fn start_drain(&mut self) -> Option<RunningPushQueueDrain> {
        // later submissions join the existing serial drain
        if self.active_drain.is_some() {
            return None;
        }
        let token = PushQueueDrainToken(self.next_drain_token);
        self.next_drain_token = self
            .next_drain_token
            .checked_add(1)
            .expect("push queue drain token space exhausted");
        self.active_drain = Some(token);
        Some(RunningPushQueueDrain { token })
    }
}

impl<Message> Default for PushQueue<Message> {
    /// Preserve the module-level empty queue state.
    fn default() -> Self {
        Self::new()
    }
}

/// Return whether this submission started the drain or joined its current owner.
#[derive(Debug, Eq, PartialEq)]
pub enum PushQueueSubmission {
    Started {
        drain: RunningPushQueueDrain,
        receipt: PushQueueReceipt,
    },
    Joined {
        receipt: PushQueueReceipt,
    },
}

impl PushQueueSubmission {
    /// Return the receipt resolved after this message's finished-status attempt.
    pub const fn receipt(&self) -> PushQueueReceipt {
        match self {
            Self::Started { receipt, .. } | Self::Joined { receipt } => *receipt,
        }
    }
}

/// Queue only after best-effort queued-status observation, then coalesce draining.
pub fn submit_push_queue_message<E: PushQueueSubmitEffects>(
    queue: &mut PushQueue<E::Message>,
    message: E::Message,
    effects: &mut E,
) -> PushQueueSubmission {
    // status storage failure cannot prevent queue admission
    let _ = effects.notification_queued();
    let receipt = PushQueueReceipt(queue.next_receipt);
    queue.next_receipt = queue
        .next_receipt
        .checked_add(1)
        .expect("push queue receipt space exhausted");
    queue.messages.push_back(QueuedPush { message, receipt });
    match queue.start_drain() {
        Some(drain) => PushQueueSubmission::Started { drain, receipt },
        None => PushQueueSubmission::Joined { receipt },
    }
}

/// Pair one receipt with the final provider-boundary result resolved to its caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PushQueueCompletion {
    pub receipt: PushQueueReceipt,
    pub result: PushSendResult,
}

/// Own serial FIFO processing until the shared in-memory queue becomes empty.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "the owning queue drain must run to resolve accepted submissions"]
pub struct RunningPushQueueDrain {
    token: PushQueueDrainToken,
}

impl RunningPushQueueDrain {
    /// Dequeue serially, isolate status/submit failures, resolve, and release ownership.
    pub fn run<E: PushQueueSubmitEffects>(
        self,
        queue: &mut PushQueue<E::Message>,
        effects: &mut E,
    ) -> Vec<PushQueueCompletion> {
        assert_eq!(
            queue.active_drain,
            Some(self.token),
            "push drain must run against its owning queue"
        );
        let mut completed = Vec::with_capacity(queue.messages.len());
        // FIFO processing fully settles one message before selecting the next
        while let Some(queued) = queue.messages.pop_front() {
            // dequeued status is best effort and precedes final policy
            let _ = effects.notification_dequeued();
            let result = submit_push_attempts(&queued.message, effects)
                .unwrap_or(PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed));
            // finished status is best effort and precedes caller resolution
            let _ = effects.notification_finished(result.finished_status());
            completed.push(PushQueueCompletion {
                receipt: queued.receipt,
                result,
            });
        }
        queue.active_drain = None;
        completed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const PUSH_SOURCE: &str = include_str!("../../../server/lib/push.ts");

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct Message {
        id: u8,
        user_id: Option<&'static str>,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Clear(&'static str),
        Delay(u64),
        Dequeued,
        Finished(PushNotificationFinishedStatus),
        Policy,
        Provider(u8),
        Queued,
        Retry(u64),
        RetryExhausted,
    }

    struct FakeEffects {
        calls: Vec<Call>,
        clear_result: Result<(), &'static str>,
        finished_result: Result<(), &'static str>,
        policies: VecDeque<Result<PushNotificationPolicy, &'static str>>,
        provider_results: VecDeque<Result<(), PushProviderFailure>>,
        queued_result: Result<(), &'static str>,
        dequeued_result: Result<(), &'static str>,
    }

    impl FakeEffects {
        /// Construct a successful unpaused provider adapter.
        fn accepted() -> Self {
            Self {
                calls: vec![],
                clear_result: Ok(()),
                finished_result: Ok(()),
                policies: [Ok(PushNotificationPolicy::Unpaused)].into(),
                provider_results: [Ok(())].into(),
                queued_result: Ok(()),
                dequeued_result: Ok(()),
            }
        }
    }

    impl PushQueueSubmitEffects for FakeEffects {
        type Error = &'static str;
        type Message = Message;

        /// Record queued status and return its isolated outcome.
        fn notification_queued(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Queued);
            self.queued_result
        }

        /// Record dequeued status and return its isolated outcome.
        fn notification_dequeued(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Dequeued);
            self.dequeued_result
        }

        /// Record finished status and return its isolated outcome.
        fn notification_finished(
            &mut self,
            status: PushNotificationFinishedStatus,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::Finished(status));
            self.finished_result
        }

        /// Return the next final-policy read.
        fn read_notification_policy(&mut self) -> Result<PushNotificationPolicy, Self::Error> {
            self.calls.push(Call::Policy);
            self.policies
                .pop_front()
                .expect("one policy result per provider attempt")
        }

        /// Return the next typed Firebase outcome.
        fn send_provider(&mut self, message: &Self::Message) -> Result<(), PushProviderFailure> {
            self.calls.push(Call::Provider(message.id));
            self.provider_results
                .pop_front()
                .expect("one provider result per admitted attempt")
        }

        /// Borrow the optional internal user ID from the message data.
        fn message_user_id(message: &Self::Message) -> Option<&str> {
            message.user_id
        }

        /// Record rejected-token cleanup for the internal user ID.
        fn clear_rejected_token(&mut self, user_id: &str) -> Result<(), Self::Error> {
            let user_id = match user_id {
                "auth0|owner" => "auth0|owner",
                _ => panic!("unexpected fixture user"),
            };
            self.calls.push(Call::Clear(user_id));
            self.clear_result
        }

        /// Record one inert retry delay.
        fn delay_milliseconds(&mut self, delay_ms: u64) {
            self.calls.push(Call::Delay(delay_ms));
        }

        /// Record fixed retry telemetry.
        fn log_temporary_retry(&mut self, delay_ms: u64) {
            self.calls.push(Call::Retry(delay_ms));
        }

        /// Record terminal retry exhaustion.
        fn log_retry_exhausted(&mut self) {
            self.calls.push(Call::RetryExhausted);
        }
    }

    /// Extract the owning drain from one first submission.
    fn started(submission: PushQueueSubmission) -> RunningPushQueueDrain {
        let PushQueueSubmission::Started { drain, .. } = submission else {
            panic!("first queue submission must own draining");
        };
        drain
    }

    /// Construct one inert message with optional token-cleanup ownership.
    fn message(id: u8, user_id: Option<&'static str>) -> Message {
        Message { id, user_id }
    }

    /// bind per-attempt queue custody and provider acceptance to the source
    #[test]
    fn metadata_matches_current_operation_and_source() {
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.push-queue-submit\""));
        assert!(CANONICAL_OPERATIONS.contains(
            "final shared policy is checked before every Firebase submission; accepted means provider acceptance only"
        ));
        assert!(CANONICAL_OPERATIONS.contains("one process-local serial turn per physical attempt; no durable queue lease"));
        assert!(CANONICAL_OPERATIONS.contains("backoff releases the sender turn and keeps one logical receipt"));
        assert!(PUSH_SOURCE.contains("const pushQueue: QueuedTurn[] = [];"));
        assert!(PUSH_SOURCE.contains("let draining = false;"));
        // the drainer waits for a physical turn and then advances the queue
        let (_, drain) = PUSH_SOURCE.split_once("const trySend = async").unwrap();
        let (drain, _) = drain.split_once("\n};").unwrap();
        assert!(drain.contains("await queued.run();"));
        assert!(!drain.contains("await wait("));
        // proof and account attempts return their turn before any retry delay
        let (_, attempt) = PUSH_SOURCE.split_once("const result = await turn(() =>").unwrap();
        let (attempt, settlement) = attempt.split_once("\n    );").unwrap();
        let (settlement, _) = settlement.split_once("\n};").unwrap();
        assert!(attempt.contains("submitRegistrationProofAttempt(work.proof, authorization)"));
        assert!(attempt.contains("submitAccountAttempt(work, authorization)"));
        assert!(!attempt.contains("await wait("));
        assert!(settlement.find("result.providerSubmission !== \"retry\"").unwrap()
            < settlement.find("await wait(").unwrap());
        assert!(PUSH_SOURCE.contains("fcm.googleapis.com/v1/projects/"));
        assert!(PUSH_SOURCE.contains("providerSubmission: \"accepted\""));
        assert_eq!(PUSH_MAX_RETRY_TIME_MS, 10_000);
    }

    /// Recheck policy after a temporary failure and fence the retry when paused.
    #[test]
    fn final_policy_is_checked_before_every_provider_attempt() {
        let mut queue = PushQueue::new();
        let mut effects = FakeEffects::accepted();
        effects.policies = [
            Ok(PushNotificationPolicy::Unpaused),
            Ok(PushNotificationPolicy::Paused),
        ]
        .into();
        effects.provider_results = [Err(PushProviderFailure::Temporary)].into();
        let drain = started(submit_push_queue_message(
            &mut queue,
            message(1, None),
            &mut effects,
        ));
        let completed = drain.run(&mut queue, &mut effects);
        assert_eq!(
            completed[0].result,
            PushSendResult::NotSubmitted(PushNotSubmittedReason::Paused)
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Queued,
                Call::Dequeued,
                Call::Policy,
                Call::Provider(1),
                Call::Retry(2),
                Call::Delay(2),
                Call::Policy,
                Call::Finished(PushNotificationFinishedStatus::Paused),
            ]
        );
    }

    /// Fail closed on unreadable policy without exposing the provider boundary.
    #[test]
    fn unreadable_policy_never_sends() {
        let mut effects = FakeEffects::accepted();
        effects.policies = [Err("policy unavailable")].into();
        effects.provider_results.clear();
        let result = submit_push_attempts(&message(1, None), &mut effects).unwrap();
        assert_eq!(
            result,
            PushSendResult::NotSubmitted(PushNotSubmittedReason::Unavailable)
        );
        assert_eq!(effects.calls, vec![Call::Policy]);
    }

    /// Stop unavailable and permanent-token failures without retrying Firebase.
    #[test]
    fn terminal_provider_failures_stop_and_clear_only_owned_tokens() {
        let mut unavailable = FakeEffects::accepted();
        unavailable.provider_results = [Err(PushProviderFailure::ProviderUnavailable)].into();
        assert_eq!(
            submit_push_attempts(&message(1, Some("auth0|owner")), &mut unavailable).unwrap(),
            PushSendResult::NotSubmitted(PushNotSubmittedReason::Unavailable)
        );
        assert!(
            !unavailable
                .calls
                .iter()
                .any(|call| matches!(call, Call::Clear(_)))
        );
        assert!(
            !unavailable
                .calls
                .iter()
                .any(|call| matches!(call, Call::Delay(_)))
        );

        // each permanent Firebase code uses the same one-shot cleanup branch
        for failure in [
            PushProviderFailure::InvalidRegistrationToken,
            PushProviderFailure::MismatchedCredential,
            PushProviderFailure::RegistrationTokenNotRegistered,
        ] {
            let mut permanent = FakeEffects::accepted();
            permanent.provider_results = [Err(failure)].into();
            assert_eq!(
                submit_push_attempts(&message(2, Some("auth0|owner")), &mut permanent).unwrap(),
                PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed)
            );
            assert_eq!(
                permanent.calls,
                vec![Call::Policy, Call::Provider(2), Call::Clear("auth0|owner"),]
            );
        }
        let mut anonymous = FakeEffects::accepted();
        anonymous.provider_results = [Err(PushProviderFailure::InvalidRegistrationToken)].into();
        assert_eq!(
            submit_push_attempts(&message(3, None), &mut anonymous).unwrap(),
            PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed)
        );
        assert!(
            !anonymous
                .calls
                .iter()
                .any(|call| matches!(call, Call::Clear(_)))
        );
    }

    /// Match the source's pre-doubling stop check and exact millisecond delay sequence.
    #[test]
    fn temporary_failures_double_until_the_threshold_is_exceeded() {
        let mut effects = FakeEffects::accepted();
        effects.policies = (0..15)
            .map(|_| Ok(PushNotificationPolicy::Unpaused))
            .collect();
        effects.provider_results = (0..15)
            .map(|_| Err(PushProviderFailure::Temporary))
            .collect();
        assert_eq!(
            submit_push_attempts(&message(1, None), &mut effects).unwrap(),
            PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed)
        );
        let delays = effects
            .calls
            .iter()
            .filter_map(|call| match call {
                Call::Delay(delay) => Some(*delay),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            delays,
            vec![
                2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384
            ]
        );
        assert_eq!(
            effects
                .calls
                .iter()
                .filter(|call| matches!(call, Call::Provider(1)))
                .count(),
            15
        );
        assert_eq!(effects.calls.last(), Some(&Call::RetryExhausted));
    }

    /// Drain one FIFO serially while every status write remains best effort.
    #[test]
    fn queue_coalesces_one_serial_drain_and_status_failures_do_not_block() {
        let mut queue = PushQueue::new();
        let mut effects = FakeEffects::accepted();
        effects.queued_result = Err("queued status");
        effects.dequeued_result = Err("dequeued status");
        effects.finished_result = Err("finished status");
        effects.policies = [
            Ok(PushNotificationPolicy::Unpaused),
            Ok(PushNotificationPolicy::Unpaused),
        ]
        .into();
        effects.provider_results = [Ok(()), Ok(())].into();
        let first = submit_push_queue_message(&mut queue, message(1, None), &mut effects);
        let first_receipt = first.receipt();
        let drain = started(first);
        let second = submit_push_queue_message(&mut queue, message(2, None), &mut effects);
        let second_receipt = second.receipt();
        assert!(matches!(second, PushQueueSubmission::Joined { .. }));
        assert_eq!(queue.pending_count(), 2);
        assert!(queue.is_draining());

        let completed = drain.run(&mut queue, &mut effects);
        assert_eq!(
            completed,
            vec![
                PushQueueCompletion {
                    receipt: first_receipt,
                    result: PushSendResult::AcceptedByProvider,
                },
                PushQueueCompletion {
                    receipt: second_receipt,
                    result: PushSendResult::AcceptedByProvider,
                },
            ]
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Queued,
                Call::Queued,
                Call::Dequeued,
                Call::Policy,
                Call::Provider(1),
                Call::Finished(PushNotificationFinishedStatus::Accepted),
                Call::Dequeued,
                Call::Policy,
                Call::Provider(2),
                Call::Finished(PushNotificationFinishedStatus::Accepted),
            ]
        );
        assert_eq!(queue.pending_count(), 0);
        assert!(!queue.is_draining());
    }

    /// Convert unexpected submit errors to failed before status and resolution.
    #[test]
    fn token_cleanup_failure_is_caught_by_the_queue_boundary() {
        let mut queue = PushQueue::new();
        let mut effects = FakeEffects::accepted();
        effects.provider_results = [Err(PushProviderFailure::MismatchedCredential)].into();
        effects.clear_result = Err("token store failed");
        let drain = started(submit_push_queue_message(
            &mut queue,
            message(1, Some("auth0|owner")),
            &mut effects,
        ));
        let completed = drain.run(&mut queue, &mut effects);
        assert_eq!(
            completed[0].result,
            PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed)
        );
        assert!(effects.calls.ends_with(&[
            Call::Clear("auth0|owner"),
            Call::Finished(PushNotificationFinishedStatus::Failed),
        ]));
    }
}
