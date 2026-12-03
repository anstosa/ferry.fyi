//! Durable RevenueCat webhook-event reconciliation and deferred dispatch.

pub const REVENUECAT_PROVIDER_PROJECT_KEY: &str = "revenuecat-primary";
pub const REVENUECAT_EVENT_RETRY_MS: i64 = 30_000;

/// Preserve the current deferred job lifecycle and recovery policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevenueCatEventReconciliationJob {
    pub job_id: &'static str,
    pub lease: &'static str,
    pub notifications: &'static str,
    pub retry: &'static str,
    pub shutdown: &'static str,
}

pub const REVENUECAT_EVENT_RECONCILIATION: RevenueCatEventReconciliationJob =
    RevenueCatEventReconciliationJob {
        job_id: "job.revenuecat-event-reconciliation",
        lease: "durable event state provides domain coordination; no BackgroundRegistry lease",
        notifications: "none",
        retry: "later supporter recovery handles bounded pending work",
        shutdown: "setImmediate callback and promise are untracked after HTTP acknowledgement",
    };

/// Keep production and sandbox failure telemetry closed and typed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevenueCatEnvironment {
    Production,
    Sandbox,
}

/// Match the durable event and target status values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevenueCatWebhookStatus {
    Failed,
    Pending,
    Processing,
    Succeeded,
}

/// Carry only fields the event processor reads before its first write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookEventState {
    pub attempt_count: i32,
    pub status: RevenueCatWebhookStatus,
}

/// Bind all event queries to the same durable provider scope.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookEventKey<'a> {
    pub event_id: &'a str,
    pub provider_project_key: &'static str,
}

/// Expose only the generation required by the per-target completion guard.
pub trait RevenueCatWebhookTargetRecord {
    /// Return the persisted PostgreSQL BIGINT representation.
    fn required_generation(&self) -> &str;
}

/// Keep durable event, target and reconcile effects behind one fakeable boundary.
pub trait RevenueCatEventReconciliationEffects {
    type Error;
    type Target: RevenueCatWebhookTargetRecord;

    /// Read one event from the fixed provider project.
    fn find_event(
        &mut self,
        key: RevenueCatWebhookEventKey<'_>,
    ) -> Result<Option<RevenueCatWebhookEventState>, Self::Error>;

    /// Increment attempts and mark the event processing before target selection.
    fn mark_event_processing(
        &mut self,
        key: RevenueCatWebhookEventKey<'_>,
        attempt_count: i64,
    ) -> Result<(), Self::Error>;

    /// Select every target whose status is not succeeded.
    fn find_remaining_targets(
        &mut self,
        key: RevenueCatWebhookEventKey<'_>,
    ) -> Result<Vec<Self::Target>, Self::Error>;

    /// Run the target's existing lease-fenced Supporter reconcile operation.
    fn run_supporter_reconcile(&mut self, target: &Self::Target) -> Result<(), Self::Error>;

    /// Reload the target's reconcile-work completed generation.
    fn find_completed_generation(
        &mut self,
        target: &Self::Target,
    ) -> Result<Option<String>, Self::Error>;

    /// Mark a generation-satisfied target succeeded at the current wall clock.
    fn mark_target_succeeded(
        &mut self,
        target: &Self::Target,
        completed_at_ms: i64,
    ) -> Result<(), Self::Error>;

    /// Mark any isolated target exception with fixed `reconcile_failed` state.
    fn mark_target_failed(&mut self, target: &Self::Target) -> Result<(), Self::Error>;

    /// Count all targets whose status remains not succeeded after the loop.
    fn count_remaining_targets(
        &mut self,
        key: RevenueCatWebhookEventKey<'_>,
    ) -> Result<u64, Self::Error>;

    /// Mark an event fully processed with a cleared error code.
    fn mark_event_succeeded(
        &mut self,
        key: RevenueCatWebhookEventKey<'_>,
        processed_at_ms: i64,
    ) -> Result<(), Self::Error>;

    /// Mark an event `target_pending` with its next retry deadline.
    fn mark_event_failed(
        &mut self,
        key: RevenueCatWebhookEventKey<'_>,
        next_attempt_at_ms: i64,
    ) -> Result<(), Self::Error>;

    /// Read the wall clock independently at each source `new Date` boundary.
    fn now_epoch_milliseconds(&mut self) -> i64;
}

/// Report only fixed counts and the final authoritative remaining count.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RevenueCatEventReconciliationReport {
    pub remaining_targets: u64,
    pub targets_failed: usize,
    pub targets_pending: usize,
    pub targets_selected: usize,
    pub targets_succeeded: usize,
}

/// Distinguish idempotent skips from a processed durable event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevenueCatEventReconciliationResult {
    Missing,
    AlreadySucceeded,
    Processed(RevenueCatEventReconciliationReport),
}

/// Name every non-isolated persistence boundary in source order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevenueCatEventReconciliationPhase {
    FindEvent,
    MarkEventProcessing,
    FindTargets,
    MarkTargetFailed,
    CountRemainingTargets,
    MarkEventSucceeded,
    MarkEventFailed,
}

/// Preserve certain progress when an outer persistence boundary rejects.
#[derive(Debug, Eq, PartialEq)]
pub enum RevenueCatEventReconciliationError<E> {
    Effect {
        phase: RevenueCatEventReconciliationPhase,
        source: E,
        progress: RevenueCatEventReconciliationReport,
    },
    RetryDeadlineOverflow {
        progress: RevenueCatEventReconciliationReport,
    },
}

/// Process all currently remaining targets with exact per-target failure isolation.
pub fn process_revenuecat_webhook_event<E: RevenueCatEventReconciliationEffects>(
    event_id: &str,
    effects: &mut E,
) -> Result<RevenueCatEventReconciliationResult, RevenueCatEventReconciliationError<E::Error>> {
    let key = RevenueCatWebhookEventKey {
        event_id,
        provider_project_key: REVENUECAT_PROVIDER_PROJECT_KEY,
    };
    let Some(event) =
        effects
            .find_event(key)
            .map_err(|source| RevenueCatEventReconciliationError::Effect {
                phase: RevenueCatEventReconciliationPhase::FindEvent,
                source,
                progress: RevenueCatEventReconciliationReport::default(),
            })?
    else {
        return Ok(RevenueCatEventReconciliationResult::Missing);
    };
    // succeeded durable events are idempotent no-ops even when deferred twice
    if event.status == RevenueCatWebhookStatus::Succeeded {
        return Ok(RevenueCatEventReconciliationResult::AlreadySucceeded);
    }
    let attempt_count = i64::from(event.attempt_count) + 1;
    effects
        .mark_event_processing(key, attempt_count)
        .map_err(|source| RevenueCatEventReconciliationError::Effect {
            phase: RevenueCatEventReconciliationPhase::MarkEventProcessing,
            source,
            progress: RevenueCatEventReconciliationReport::default(),
        })?;
    let targets = effects.find_remaining_targets(key).map_err(|source| {
        RevenueCatEventReconciliationError::Effect {
            phase: RevenueCatEventReconciliationPhase::FindTargets,
            source,
            progress: RevenueCatEventReconciliationReport::default(),
        }
    })?;
    let mut report = RevenueCatEventReconciliationReport {
        targets_selected: targets.len(),
        ..RevenueCatEventReconciliationReport::default()
    };
    // source awaits each target serially and catches the whole reconcile/check/update block
    for target in &targets {
        let mut isolated_failure = effects.run_supporter_reconcile(target).is_err();
        let mut generation_ready = false;
        // only a successful reconcile advances to the completed-generation read
        if !isolated_failure {
            match effects.find_completed_generation(target) {
                Ok(Some(completed)) => {
                    generation_ready =
                        generation_satisfied(&completed, target.required_generation())
                            .unwrap_or_else(|| {
                                isolated_failure = true;
                                false
                            });
                }
                Ok(None) => {}
                Err(_) => isolated_failure = true,
            }
        }
        // only a sufficient durable generation attempts the success update
        if generation_ready {
            let completed_at_ms = effects.now_epoch_milliseconds();
            // an ambiguous/failed success update enters the same target catch block
            if effects
                .mark_target_succeeded(target, completed_at_ms)
                .is_err()
            {
                isolated_failure = true;
            } else {
                report.targets_succeeded += 1;
            }
        }
        // the catch handler itself is awaited and can reject the outer event operation
        if isolated_failure {
            effects.mark_target_failed(target).map_err(|source| {
                RevenueCatEventReconciliationError::Effect {
                    phase: RevenueCatEventReconciliationPhase::MarkTargetFailed,
                    source,
                    progress: report,
                }
            })?;
            report.targets_failed += 1;
        } else if !generation_ready {
            report.targets_pending += 1;
        }
    }
    let remaining = effects.count_remaining_targets(key).map_err(|source| {
        RevenueCatEventReconciliationError::Effect {
            phase: RevenueCatEventReconciliationPhase::CountRemainingTargets,
            source,
            progress: report,
        }
    })?;
    report.remaining_targets = remaining;
    // zero remaining targets complete the durable inbox event immediately
    if remaining == 0 {
        let processed_at_ms = effects.now_epoch_milliseconds();
        effects
            .mark_event_succeeded(key, processed_at_ms)
            .map_err(|source| RevenueCatEventReconciliationError::Effect {
                phase: RevenueCatEventReconciliationPhase::MarkEventSucceeded,
                source,
                progress: report,
            })?;
    } else {
        let next_attempt_at_ms = effects
            .now_epoch_milliseconds()
            .checked_add(REVENUECAT_EVENT_RETRY_MS)
            .ok_or(RevenueCatEventReconciliationError::RetryDeadlineOverflow {
                progress: report,
            })?;
        effects
            .mark_event_failed(key, next_attempt_at_ms)
            .map_err(|source| RevenueCatEventReconciliationError::Effect {
                phase: RevenueCatEventReconciliationPhase::MarkEventFailed,
                source,
                progress: report,
            })?;
    }
    Ok(RevenueCatEventReconciliationResult::Processed(report))
}

/// Compare two valid PostgreSQL BIGINT strings with JavaScript BigInt semantics.
fn generation_satisfied(completed: &str, required: &str) -> Option<bool> {
    let completed = completed.parse::<i64>().ok()?;
    let required = required.parse::<i64>().ok()?;
    Some(completed >= required)
}

/// Preserve the HTTP acknowledgement returned after durable ingestion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookAcknowledgement {
    pub duplicate: bool,
    pub received: bool,
}

/// Preserve the successful durable inbox result used by deferred dispatch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookIngested {
    pub duplicate: bool,
    pub event_id: String,
}

/// Carry only fixed event identity and environment into the untracked callback.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeferredRevenueCatEvent {
    pub environment: RevenueCatEnvironment,
    pub event_id: String,
}

/// Keep acknowledgement and event-loop deferral inert for source-order testing.
pub trait RevenueCatDeferredDispatchEffects {
    /// Send the successful request acknowledgement.
    fn acknowledge(&mut self, acknowledgement: RevenueCatWebhookAcknowledgement);

    /// Register one untracked event-loop callback after acknowledgement.
    fn defer_immediate(&mut self, event: DeferredRevenueCatEvent);
}

/// Acknowledge every successful ingestion, including duplicates, before deferral.
pub fn acknowledge_and_defer_revenuecat_event<E: RevenueCatDeferredDispatchEffects>(
    environment: RevenueCatEnvironment,
    ingested: RevenueCatWebhookIngested,
    effects: &mut E,
) {
    effects.acknowledge(RevenueCatWebhookAcknowledgement {
        duplicate: ingested.duplicate,
        received: true,
    });
    effects.defer_immediate(DeferredRevenueCatEvent {
        environment,
        event_id: ingested.event_id,
    });
}

/// Keep the deferred callback's sanitized failure log behind an inert seam.
pub trait DeferredRevenueCatEventEffects {
    type Error;

    /// Process the exact durable event ID once the event-loop callback fires.
    fn process_event(&mut self, event_id: &str) -> Result<(), Self::Error>;

    /// Log only the closure-bound environment after a processing failure.
    fn log_failure(&mut self, environment: RevenueCatEnvironment);
}

/// Report whether the untracked callback completed or swallowed its failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeferredRevenueCatEventOutcome {
    Completed,
    Failed,
}

/// Run one untracked deferred callback and sanitize any durable-processing error.
pub fn run_deferred_revenuecat_event<E: DeferredRevenueCatEventEffects>(
    event: &DeferredRevenueCatEvent,
    effects: &mut E,
) -> DeferredRevenueCatEventOutcome {
    // the route catch logs only environment and relies on durable recovery for retry
    if effects.process_event(&event.event_id).is_err() {
        effects.log_failure(event.environment);
        return DeferredRevenueCatEventOutcome::Failed;
    }
    DeferredRevenueCatEventOutcome::Completed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const ROUTE_SOURCE: &str = include_str!("../../../server/controllers/revenueCatWebhook.ts");
    const SUPPORTER_SOURCE: &str = include_str!("../../../server/lib/supporter.ts");

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct Target {
        id: u8,
        required_generation: String,
    }

    impl RevenueCatWebhookTargetRecord for Target {
        /// Return the synthetic required generation.
        fn required_generation(&self) -> &str {
            &self.required_generation
        }
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        FindEvent(String),
        MarkProcessing(i64),
        FindTargets,
        Reconcile(u8),
        FindGeneration(u8),
        Clock(i64),
        TargetSucceeded(u8, i64),
        TargetFailed(u8),
        CountRemaining,
        EventSucceeded(i64),
        EventFailed(i64),
    }

    struct FakeEffects {
        calls: Vec<Call>,
        clocks: VecDeque<i64>,
        event: Result<Option<RevenueCatWebhookEventState>, &'static str>,
        event_terminal: Result<(), &'static str>,
        generations: VecDeque<Result<Option<String>, &'static str>>,
        mark_processing: Result<(), &'static str>,
        mark_target_failed: VecDeque<Result<(), &'static str>>,
        mark_target_succeeded: VecDeque<Result<(), &'static str>>,
        reconcile: VecDeque<Result<(), &'static str>>,
        remaining: Result<u64, &'static str>,
        targets: Result<Vec<Target>, &'static str>,
    }

    impl RevenueCatEventReconciliationEffects for FakeEffects {
        type Error = &'static str;
        type Target = Target;

        /// Return the configured durable event.
        fn find_event(
            &mut self,
            key: RevenueCatWebhookEventKey<'_>,
        ) -> Result<Option<RevenueCatWebhookEventState>, Self::Error> {
            assert_eq!(key.provider_project_key, "revenuecat-primary");
            self.calls.push(Call::FindEvent(key.event_id.to_owned()));
            self.event
        }

        /// Record the processing attempt update.
        fn mark_event_processing(
            &mut self,
            _key: RevenueCatWebhookEventKey<'_>,
            attempt_count: i64,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::MarkProcessing(attempt_count));
            self.mark_processing
        }

        /// Return the configured non-succeeded targets.
        fn find_remaining_targets(
            &mut self,
            _key: RevenueCatWebhookEventKey<'_>,
        ) -> Result<Vec<Self::Target>, Self::Error> {
            self.calls.push(Call::FindTargets);
            self.targets.clone()
        }

        /// Return one configured reconcile outcome.
        fn run_supporter_reconcile(&mut self, target: &Self::Target) -> Result<(), Self::Error> {
            self.calls.push(Call::Reconcile(target.id));
            self.reconcile
                .pop_front()
                .expect("one reconcile outcome per started target")
        }

        /// Return one configured work-generation lookup.
        fn find_completed_generation(
            &mut self,
            target: &Self::Target,
        ) -> Result<Option<String>, Self::Error> {
            self.calls.push(Call::FindGeneration(target.id));
            self.generations
                .pop_front()
                .expect("one generation outcome per successful reconcile")
        }

        /// Record one successful target transition.
        fn mark_target_succeeded(
            &mut self,
            target: &Self::Target,
            completed_at_ms: i64,
        ) -> Result<(), Self::Error> {
            self.calls
                .push(Call::TargetSucceeded(target.id, completed_at_ms));
            self.mark_target_succeeded
                .pop_front()
                .expect("one success-update outcome per ready target")
        }

        /// Record one isolated failed target transition.
        fn mark_target_failed(&mut self, target: &Self::Target) -> Result<(), Self::Error> {
            self.calls.push(Call::TargetFailed(target.id));
            self.mark_target_failed
                .pop_front()
                .expect("one failure-update outcome per failed target")
        }

        /// Return the final authoritative remaining count.
        fn count_remaining_targets(
            &mut self,
            _key: RevenueCatWebhookEventKey<'_>,
        ) -> Result<u64, Self::Error> {
            self.calls.push(Call::CountRemaining);
            self.remaining
        }

        /// Record the successful event terminal update.
        fn mark_event_succeeded(
            &mut self,
            _key: RevenueCatWebhookEventKey<'_>,
            processed_at_ms: i64,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::EventSucceeded(processed_at_ms));
            self.event_terminal
        }

        /// Record the retryable event terminal update.
        fn mark_event_failed(
            &mut self,
            _key: RevenueCatWebhookEventKey<'_>,
            next_attempt_at_ms: i64,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::EventFailed(next_attempt_at_ms));
            self.event_terminal
        }

        /// Return one fixed source wall-clock read.
        fn now_epoch_milliseconds(&mut self) -> i64 {
            let now = self.clocks.pop_front().expect("one clock per date write");
            self.calls.push(Call::Clock(now));
            now
        }
    }

    impl FakeEffects {
        /// Construct the common successful empty-event fake.
        fn empty(event: Option<RevenueCatWebhookEventState>) -> Self {
            Self {
                calls: vec![],
                clocks: [1_000].into(),
                event: Ok(event),
                event_terminal: Ok(()),
                generations: VecDeque::new(),
                mark_processing: Ok(()),
                mark_target_failed: VecDeque::new(),
                mark_target_succeeded: VecDeque::new(),
                reconcile: VecDeque::new(),
                remaining: Ok(0),
                targets: Ok(vec![]),
            }
        }
    }

    /// Bind durable coordination, recovery and untracked deferral to current sources.
    #[test]
    fn metadata_matches_current_job_and_route_sources() {
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.revenuecat-event-reconciliation\""));
        assert!(CANONICAL_OPERATIONS.contains(
            "durable event state provides domain coordination; no BackgroundRegistry lease"
        ));
        assert!(
            CANONICAL_OPERATIONS
                .contains("retry: \"later supporter recovery handles bounded pending work\"")
        );
        assert!(CANONICAL_OPERATIONS.contains(
            "setImmediate callback and promise are untracked after HTTP acknowledgement"
        ));
        assert!(ROUTE_SOURCE.contains(
            ".status(200)\n        .send({ duplicate: result.duplicate, received: true });"
        ));
        assert!(ROUTE_SOURCE.contains("setImmediate(() => {"));
        assert!(SUPPORTER_SOURCE.contains("const RECONCILE_RETRY_MS = 30_000;"));
        assert_eq!(REVENUECAT_EVENT_RETRY_MS, 30_000);
    }

    /// Skip missing and already-succeeded durable events without writes or clocks.
    #[test]
    fn completed_event_guard_is_idempotent() {
        let mut missing = FakeEffects::empty(None);
        assert_eq!(
            process_revenuecat_webhook_event("missing", &mut missing),
            Ok(RevenueCatEventReconciliationResult::Missing)
        );
        assert_eq!(missing.calls, vec![Call::FindEvent("missing".to_owned())]);
        let mut completed = FakeEffects::empty(Some(RevenueCatWebhookEventState {
            attempt_count: 4,
            status: RevenueCatWebhookStatus::Succeeded,
        }));
        assert_eq!(
            process_revenuecat_webhook_event("done", &mut completed),
            Ok(RevenueCatEventReconciliationResult::AlreadySucceeded)
        );
        assert_eq!(completed.calls, vec![Call::FindEvent("done".to_owned())]);
    }

    /// Increment attempts, satisfy generations serially and complete after authoritative count.
    #[test]
    fn ready_targets_complete_in_source_order() {
        let mut effects = FakeEffects::empty(Some(RevenueCatWebhookEventState {
            attempt_count: 2,
            status: RevenueCatWebhookStatus::Pending,
        }));
        effects.targets = Ok(vec![
            Target {
                id: 1,
                required_generation: "7".to_owned(),
            },
            Target {
                id: 2,
                required_generation: "9".to_owned(),
            },
        ]);
        effects.reconcile = [Ok(()), Ok(())].into();
        effects.generations = [Ok(Some("7".to_owned())), Ok(Some("11".to_owned()))].into();
        effects.mark_target_succeeded = [Ok(()), Ok(())].into();
        effects.clocks = [100, 200, 300].into();
        assert_eq!(
            process_revenuecat_webhook_event("event-1", &mut effects),
            Ok(RevenueCatEventReconciliationResult::Processed(
                RevenueCatEventReconciliationReport {
                    remaining_targets: 0,
                    targets_failed: 0,
                    targets_pending: 0,
                    targets_selected: 2,
                    targets_succeeded: 2,
                }
            ))
        );
        assert!(matches!(
            effects.calls.as_slice(),
            [
                Call::FindEvent(_),
                Call::MarkProcessing(3),
                Call::FindTargets,
                Call::Reconcile(1),
                Call::FindGeneration(1),
                Call::Clock(100),
                Call::TargetSucceeded(1, 100),
                Call::Reconcile(2),
                Call::FindGeneration(2),
                Call::Clock(200),
                Call::TargetSucceeded(2, 200),
                Call::CountRemaining,
                Call::Clock(300),
                Call::EventSucceeded(300),
            ]
        ));
    }

    /// Isolate reconcile, generation and success-update failures while leaving low generations pending.
    #[test]
    fn target_failures_are_marked_and_processing_continues() {
        let mut effects = FakeEffects::empty(Some(RevenueCatWebhookEventState {
            attempt_count: 0,
            status: RevenueCatWebhookStatus::Failed,
        }));
        effects.targets = Ok((1..=4)
            .map(|id| Target {
                id,
                required_generation: "5".to_owned(),
            })
            .collect());
        effects.reconcile = [Err("provider"), Ok(()), Ok(()), Ok(())].into();
        effects.generations = [
            Err("work read"),
            Ok(Some("4".to_owned())),
            Ok(Some("5".to_owned())),
        ]
        .into();
        effects.mark_target_succeeded = [Err("ambiguous update")].into();
        effects.mark_target_failed = [Ok(()), Ok(()), Ok(())].into();
        effects.remaining = Ok(4);
        effects.clocks = [1_000, 2_000].into();
        assert_eq!(
            process_revenuecat_webhook_event("event-2", &mut effects),
            Ok(RevenueCatEventReconciliationResult::Processed(
                RevenueCatEventReconciliationReport {
                    remaining_targets: 4,
                    targets_failed: 3,
                    targets_pending: 1,
                    targets_selected: 4,
                    targets_succeeded: 0,
                }
            ))
        );
        assert!(effects.calls.contains(&Call::TargetFailed(1)));
        assert!(effects.calls.contains(&Call::TargetFailed(2)));
        assert!(!effects.calls.contains(&Call::TargetFailed(3)));
        assert!(effects.calls.contains(&Call::TargetFailed(4)));
        assert!(effects.calls.contains(&Call::EventFailed(32_000)));
    }

    /// Treat invalid persisted generations like the source BigInt exception and mark the target failed.
    #[test]
    fn invalid_generation_enters_target_failure_catch() {
        let mut effects = FakeEffects::empty(Some(RevenueCatWebhookEventState {
            attempt_count: 0,
            status: RevenueCatWebhookStatus::Processing,
        }));
        effects.targets = Ok(vec![Target {
            id: 1,
            required_generation: "invalid".to_owned(),
        }]);
        effects.reconcile = [Ok(())].into();
        effects.generations = [Ok(Some("2".to_owned()))].into();
        effects.mark_target_failed = [Ok(())].into();
        effects.remaining = Ok(1);
        effects.clocks = [500].into();
        let result = process_revenuecat_webhook_event("event-3", &mut effects).unwrap();
        let RevenueCatEventReconciliationResult::Processed(report) = result else {
            panic!("invalid generation still processes the durable event");
        };
        assert_eq!(report.targets_failed, 1);
        assert!(effects.calls.contains(&Call::TargetFailed(1)));
    }

    /// Let a failure-update rejection escape the target catch and stop later targets.
    #[test]
    fn failed_target_update_rejects_outer_processing() {
        let mut effects = FakeEffects::empty(Some(RevenueCatWebhookEventState {
            attempt_count: 0,
            status: RevenueCatWebhookStatus::Pending,
        }));
        effects.targets = Ok(vec![
            Target {
                id: 1,
                required_generation: "1".to_owned(),
            },
            Target {
                id: 2,
                required_generation: "1".to_owned(),
            },
        ]);
        effects.reconcile = [Err("provider")].into();
        effects.mark_target_failed = [Err("failed update")].into();
        assert_eq!(
            process_revenuecat_webhook_event("event-4", &mut effects),
            Err(RevenueCatEventReconciliationError::Effect {
                phase: RevenueCatEventReconciliationPhase::MarkTargetFailed,
                source: "failed update",
                progress: RevenueCatEventReconciliationReport {
                    targets_selected: 2,
                    ..RevenueCatEventReconciliationReport::default()
                },
            })
        );
        assert!(!effects.calls.contains(&Call::Reconcile(2)));
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum DispatchCall {
        Acknowledge(RevenueCatWebhookAcknowledgement),
        Defer(DeferredRevenueCatEvent),
    }

    #[derive(Default)]
    struct DispatchEffects {
        calls: Vec<DispatchCall>,
    }

    impl RevenueCatDeferredDispatchEffects for DispatchEffects {
        /// Record the transport acknowledgement.
        fn acknowledge(&mut self, acknowledgement: RevenueCatWebhookAcknowledgement) {
            self.calls.push(DispatchCall::Acknowledge(acknowledgement));
        }

        /// Record the untracked immediate callback registration.
        fn defer_immediate(&mut self, event: DeferredRevenueCatEvent) {
            self.calls.push(DispatchCall::Defer(event));
        }
    }

    /// Acknowledge durable duplicates before dispatching the same event identity.
    #[test]
    fn successful_duplicate_ingest_still_defers_after_acknowledgement() {
        let mut effects = DispatchEffects::default();
        acknowledge_and_defer_revenuecat_event(
            RevenueCatEnvironment::Sandbox,
            RevenueCatWebhookIngested {
                duplicate: true,
                event_id: "event-duplicate".to_owned(),
            },
            &mut effects,
        );
        assert_eq!(
            effects.calls,
            vec![
                DispatchCall::Acknowledge(RevenueCatWebhookAcknowledgement {
                    duplicate: true,
                    received: true,
                }),
                DispatchCall::Defer(DeferredRevenueCatEvent {
                    environment: RevenueCatEnvironment::Sandbox,
                    event_id: "event-duplicate".to_owned(),
                }),
            ]
        );
        assert!(CANONICAL_OPERATIONS.contains(
            "after each successfully ingested RevenueCat acknowledgement, including deduplicated events"
        ));
    }

    struct DeferredEffects {
        logged: Vec<RevenueCatEnvironment>,
        processed: Vec<String>,
        result: Result<(), &'static str>,
    }

    impl DeferredRevenueCatEventEffects for DeferredEffects {
        type Error = &'static str;

        /// Record the durable event processing call.
        fn process_event(&mut self, event_id: &str) -> Result<(), Self::Error> {
            self.processed.push(event_id.to_owned());
            self.result
        }

        /// Record only the sanitized environment telemetry.
        fn log_failure(&mut self, environment: RevenueCatEnvironment) {
            self.logged.push(environment);
        }
    }

    /// Swallow deferred failures after environment-only telemetry for later recovery.
    #[test]
    fn deferred_failure_is_sanitized_and_not_retried_inline() {
        let event = DeferredRevenueCatEvent {
            environment: RevenueCatEnvironment::Production,
            event_id: "event-private".to_owned(),
        };
        let mut effects = DeferredEffects {
            logged: vec![],
            processed: vec![],
            result: Err("private database detail"),
        };
        assert_eq!(
            run_deferred_revenuecat_event(&event, &mut effects),
            DeferredRevenueCatEventOutcome::Failed
        );
        assert_eq!(effects.processed, vec!["event-private"]);
        assert_eq!(effects.logged, vec![RevenueCatEnvironment::Production]);
        assert!(ROUTE_SOURCE.contains(
            "logger.error(\"RevenueCat webhook reconciliation deferred\", {\n            environment,\n          });"
        ));
    }
}
