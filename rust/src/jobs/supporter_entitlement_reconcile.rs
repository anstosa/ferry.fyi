//! Bounded Supporter entitlement and webhook recovery orchestration.

pub const SUPPORTER_ENTITLEMENT_RECONCILE_LIMIT: usize = 20;
pub const SUPPORTER_ENTITLEMENT_RECONCILE_REGISTRY_LEASE_MS: i64 = 15 * 60 * 1_000;
pub const SUPPORTER_ENTITLEMENT_RECONCILE_REGISTRY_RENEWAL_MS: i64 =
    SUPPORTER_ENTITLEMENT_RECONCILE_REGISTRY_LEASE_MS / 2;
pub const SUPPORTER_RECONCILE_INNER_LEASE_MS: i64 = 60_000;
pub const SUPPORTER_RECONCILE_INNER_RETRY_MS: i64 = 30_000;

/// Preserve the every-minute direct callback without registering a timer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SupporterEntitlementReconcileCadence {
    pub second: u8,
    pub time_zone: &'static str,
}

/// Preserve direct recovery, registry and inner coordination as distinct policies.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SupporterEntitlementReconcileJob {
    pub admin_allowed: bool,
    pub cadence: SupporterEntitlementReconcileCadence,
    pub description: &'static str,
    pub destructive: bool,
    pub direct_lease: &'static str,
    pub entrypoint_selector: &'static str,
    pub inner_lease_ms: i64,
    pub inner_retry_ms: i64,
    pub invocation_mode: &'static str,
    pub job_id: &'static str,
    pub notifications: &'static str,
    pub registry_lease_ms: i64,
    pub registry_operation: &'static str,
    pub registry_renewal_ms: i64,
    pub retry: &'static str,
    pub shutdown: &'static str,
}

pub const SUPPORTER_ENTITLEMENT_RECONCILE: SupporterEntitlementReconcileJob =
    SupporterEntitlementReconcileJob {
        admin_allowed: true,
        cadence: SupporterEntitlementReconcileCadence {
            second: 20,
            time_zone: "server local time",
        },
        description: "Retries bounded pending RevenueCat webhook and Supporter entitlement reconciliation work.",
        destructive: false,
        direct_lease: "supporter's inner coordination only",
        entrypoint_selector: "production-entrypoint",
        inner_lease_ms: SUPPORTER_RECONCILE_INNER_LEASE_MS,
        inner_retry_ms: SUPPORTER_RECONCILE_INNER_RETRY_MS,
        invocation_mode: "always",
        job_id: "job.supporter-entitlement-reconcile",
        notifications: "none",
        registry_lease_ms: SUPPORTER_ENTITLEMENT_RECONCILE_REGISTRY_LEASE_MS,
        registry_operation: "supporter-entitlement-reconcile",
        registry_renewal_ms: SUPPORTER_ENTITLEMENT_RECONCILE_REGISTRY_RENEWAL_MS,
        retry: "bounded pending-work recovery defined by supporter state",
        shutdown: "scheduled direct and registry invocations are tracked",
    };

/// Name the exact ascending ordering used by both recovery queries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterRecoveryOrder {
    NextAttemptAtAscending,
}

/// Encode the owning reconcile-work selection without exposing model instances.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SupporterReconcileWorkQuery {
    pub due_at_or_before_ms: i64,
    pub include_expired_running_lease_at_ms: i64,
    pub include_failed: bool,
    pub include_pending: bool,
    pub limit: usize,
    pub order: SupporterRecoveryOrder,
}

/// Encode the owning webhook-event selection without exposing envelope contents.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SupporterWebhookEventQuery {
    pub due_at_or_before_ms: i64,
    pub include_failed: bool,
    pub include_pending: bool,
    pub limit: usize,
    pub order: SupporterRecoveryOrder,
}

/// Keep clock, typed selections and durable inner operations fakeable.
pub trait SupporterEntitlementReconcileEffects {
    type Error;
    type ReconcileWork;
    type WebhookEvent;

    /// Capture the wall clock once for both due-work selections.
    fn now_epoch_milliseconds(&mut self) -> i64;

    /// Select bounded due reconcile work in persisted next-attempt order.
    fn find_reconcile_work(
        &mut self,
        query: SupporterReconcileWorkQuery,
    ) -> Result<Vec<Self::ReconcileWork>, Self::Error>;

    /// Run one inner lease-fenced reconcile operation.
    fn run_reconcile(&mut self, work: &Self::ReconcileWork) -> Result<(), Self::Error>;

    /// Select bounded due webhook events after all reconcile work settles.
    fn find_webhook_events(
        &mut self,
        query: SupporterWebhookEventQuery,
    ) -> Result<Vec<Self::WebhookEvent>, Self::Error>;

    /// Process one durable webhook event and all of its current targets.
    fn process_webhook_event(&mut self, event: &Self::WebhookEvent) -> Result<(), Self::Error>;
}

/// Report fixed orchestration counts without customer or provider data.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SupporterEntitlementReconcileResult {
    pub reconcile_failed: usize,
    pub reconcile_succeeded: usize,
    pub reconcile_work_selected: usize,
    pub webhook_events_processed: usize,
    pub webhook_events_selected: usize,
}

/// Identify the awaited outer boundary that rejected the operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterEntitlementReconcileFailurePhase {
    FindReconcileWork,
    FindWebhookEvents,
    ProcessWebhookEvent,
}

/// Preserve certain prior side effects when a non-isolated boundary fails.
#[derive(Debug, Eq, PartialEq)]
pub struct SupporterEntitlementReconcileError<E> {
    pub cause: E,
    pub phase: SupporterEntitlementReconcileFailurePhase,
    pub progress: SupporterEntitlementReconcileResult,
}

/// Recover due reconcile work before due webhook events with current failure isolation.
pub fn process_pending_supporter_work<E: SupporterEntitlementReconcileEffects>(
    effects: &mut E,
) -> Result<SupporterEntitlementReconcileResult, SupporterEntitlementReconcileError<E::Error>> {
    let now_ms = effects.now_epoch_milliseconds();
    let reconcile_query = SupporterReconcileWorkQuery {
        due_at_or_before_ms: now_ms,
        include_expired_running_lease_at_ms: now_ms,
        include_failed: true,
        include_pending: true,
        limit: SUPPORTER_ENTITLEMENT_RECONCILE_LIMIT,
        order: SupporterRecoveryOrder::NextAttemptAtAscending,
    };
    let works = effects
        .find_reconcile_work(reconcile_query)
        .map_err(|cause| SupporterEntitlementReconcileError {
            cause,
            phase: SupporterEntitlementReconcileFailurePhase::FindReconcileWork,
            progress: SupporterEntitlementReconcileResult::default(),
        })?;
    let mut result = SupporterEntitlementReconcileResult {
        reconcile_work_selected: works.len(),
        ..SupporterEntitlementReconcileResult::default()
    };
    // source awaits each reconcile serially and swallows only that row's failure
    for work in &works {
        // every claimed inner reconcile either contributes one success or one isolated failure
        if effects.run_reconcile(work).is_ok() {
            result.reconcile_succeeded += 1;
        } else {
            result.reconcile_failed += 1;
        }
    }
    let event_query = SupporterWebhookEventQuery {
        due_at_or_before_ms: now_ms,
        include_failed: true,
        include_pending: true,
        limit: SUPPORTER_ENTITLEMENT_RECONCILE_LIMIT,
        order: SupporterRecoveryOrder::NextAttemptAtAscending,
    };
    let events = effects.find_webhook_events(event_query).map_err(|cause| {
        SupporterEntitlementReconcileError {
            cause,
            phase: SupporterEntitlementReconcileFailurePhase::FindWebhookEvents,
            progress: result,
        }
    })?;
    result.webhook_events_selected = events.len();
    // webhook events remain serial but are not wrapped in the reconcile row's catch
    for event in &events {
        // the first event error rejects the outer operation and closes later initiation
        if let Err(cause) = effects.process_webhook_event(event) {
            return Err(SupporterEntitlementReconcileError {
                cause,
                phase: SupporterEntitlementReconcileFailurePhase::ProcessWebhookEvent,
                progress: result,
            });
        }
        result.webhook_events_processed += 1;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    const ADMIN_SOURCE: &str = include_str!("../../../server/lib/admin/operations.ts");
    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");
    const SUPPORTER_SOURCE: &str = include_str!("../../../server/lib/supporter.ts");

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    struct Work(u8);

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    struct Event(u8);

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Call {
        Clock,
        FindWork(SupporterReconcileWorkQuery),
        Reconcile(u8),
        FindEvents(SupporterWebhookEventQuery),
        Event(u8),
    }

    struct FakeEffects {
        calls: Vec<Call>,
        event_results: VecDeque<Result<(), &'static str>>,
        events: Result<Vec<Event>, &'static str>,
        now_ms: i64,
        reconcile_results: VecDeque<Result<(), &'static str>>,
        works: Result<Vec<Work>, &'static str>,
    }

    impl FakeEffects {
        /// Construct one inert store/provider projection with ordered outcomes.
        fn new(
            works: Result<Vec<Work>, &'static str>,
            reconcile_results: impl IntoIterator<Item = Result<(), &'static str>>,
            events: Result<Vec<Event>, &'static str>,
            event_results: impl IntoIterator<Item = Result<(), &'static str>>,
        ) -> Self {
            Self {
                calls: Vec::new(),
                event_results: event_results.into_iter().collect(),
                events,
                now_ms: 1_735_704_000_123,
                reconcile_results: reconcile_results.into_iter().collect(),
                works,
            }
        }
    }

    impl SupporterEntitlementReconcileEffects for FakeEffects {
        type Error = &'static str;
        type ReconcileWork = Work;
        type WebhookEvent = Event;

        /// Return the fixed fake clock and record its single read.
        fn now_epoch_milliseconds(&mut self) -> i64 {
            self.calls.push(Call::Clock);
            self.now_ms
        }

        /// Return the synthetic ordered work selection.
        fn find_reconcile_work(
            &mut self,
            query: SupporterReconcileWorkQuery,
        ) -> Result<Vec<Self::ReconcileWork>, Self::Error> {
            self.calls.push(Call::FindWork(query));
            self.works.clone()
        }

        /// Settle one fake inner reconcile in selection order.
        fn run_reconcile(&mut self, work: &Self::ReconcileWork) -> Result<(), Self::Error> {
            self.calls.push(Call::Reconcile(work.0));
            self.reconcile_results
                .pop_front()
                .expect("one fake result per reconcile row")
        }

        /// Return the synthetic ordered webhook-event selection.
        fn find_webhook_events(
            &mut self,
            query: SupporterWebhookEventQuery,
        ) -> Result<Vec<Self::WebhookEvent>, Self::Error> {
            self.calls.push(Call::FindEvents(query));
            self.events.clone()
        }

        /// Settle one fake event process in selection order.
        fn process_webhook_event(&mut self, event: &Self::WebhookEvent) -> Result<(), Self::Error> {
            self.calls.push(Call::Event(event.0));
            self.event_results
                .pop_front()
                .expect("one fake result per started event")
        }
    }

    /// Bind cadence, lease and retry metadata to the canonical current sources.
    #[test]
    fn metadata_matches_current_operation_and_scheduler_sources() {
        assert!(ADMIN_SOURCE.contains("\"supporter-entitlement-reconcile\": {"));
        assert!(ADMIN_SOURCE.contains("run: processPendingSupporterWork,"));
        assert!(ADMIN_SOURCE.contains("trigger: \"Every minute at :20 on the web process.\""));
        assert!(SERVER_SOURCE.contains("{ second: 20 }"));
        assert!(
            SERVER_SOURCE.contains("serverBackgroundRegistry.runTask(processPendingSupporterWork)")
        );
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.supporter-entitlement-reconcile\""));
        assert!(CANONICAL_OPERATIONS.contains(
            "15-minute registry lease for registry invocation; direct recovery uses the supporter's inner coordination only"
        ));
        assert!(
            CANONICAL_OPERATIONS
                .contains("retry: \"bounded pending-work recovery defined by supporter state\"")
        );
        assert!(SUPPORTER_SOURCE.contains("const RECONCILE_LEASE_MS = 60_000;"));
        assert!(SUPPORTER_SOURCE.contains("const RECONCILE_RETRY_MS = 30_000;"));
        assert_eq!(SUPPORTER_ENTITLEMENT_RECONCILE.cadence.second, 20);
        assert_eq!(SUPPORTER_ENTITLEMENT_RECONCILE.inner_lease_ms, 60_000);
        assert_eq!(SUPPORTER_ENTITLEMENT_RECONCILE.inner_retry_ms, 30_000);
        assert_eq!(SUPPORTER_ENTITLEMENT_RECONCILE.registry_lease_ms, 900_000);
        assert_eq!(SUPPORTER_ENTITLEMENT_RECONCILE.registry_renewal_ms, 450_000);
    }

    /// Use one clock for both exact bounded due selections.
    #[test]
    fn selections_share_one_clock_and_current_predicates() {
        let mut effects = FakeEffects::new(Ok(vec![]), [], Ok(vec![]), []);
        assert_eq!(
            process_pending_supporter_work(&mut effects),
            Ok(SupporterEntitlementReconcileResult::default())
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Clock,
                Call::FindWork(SupporterReconcileWorkQuery {
                    due_at_or_before_ms: effects.now_ms,
                    include_expired_running_lease_at_ms: effects.now_ms,
                    include_failed: true,
                    include_pending: true,
                    limit: 20,
                    order: SupporterRecoveryOrder::NextAttemptAtAscending,
                }),
                Call::FindEvents(SupporterWebhookEventQuery {
                    due_at_or_before_ms: effects.now_ms,
                    include_failed: true,
                    include_pending: true,
                    limit: 20,
                    order: SupporterRecoveryOrder::NextAttemptAtAscending,
                }),
            ]
        );
        assert!(SUPPORTER_SOURCE.contains("limit: 20,"));
        assert!(SUPPORTER_SOURCE.contains("order: [[\"nextAttemptAt\", \"ASC\"]]"));
        assert!(SUPPORTER_SOURCE.contains("{ state: [\"pending\", \"failed\"] }"));
        assert!(
            SUPPORTER_SOURCE.contains("{ leaseExpiresAt: { [Op.lte]: now }, state: \"running\" }")
        );
        assert!(SUPPORTER_SOURCE.contains("nextAttemptAt: { [Op.lte]: now }"));
        assert!(SUPPORTER_SOURCE.contains("status: [\"pending\", \"failed\"]"));
    }

    /// Swallow each reconcile failure while preserving serial work-before-event order.
    #[test]
    fn reconcile_failures_are_isolated_before_webhook_processing() {
        let mut effects = FakeEffects::new(
            Ok(vec![Work(1), Work(2), Work(3)]),
            [Ok(()), Err("provider"), Ok(())],
            Ok(vec![Event(4), Event(5)]),
            [Ok(()), Ok(())],
        );
        assert_eq!(
            process_pending_supporter_work(&mut effects),
            Ok(SupporterEntitlementReconcileResult {
                reconcile_failed: 1,
                reconcile_succeeded: 2,
                reconcile_work_selected: 3,
                webhook_events_processed: 2,
                webhook_events_selected: 2,
            })
        );
        assert!(matches!(
            effects.calls.as_slice(),
            [
                Call::Clock,
                Call::FindWork(_),
                Call::Reconcile(1),
                Call::Reconcile(2),
                Call::Reconcile(3),
                Call::FindEvents(_),
                Call::Event(4),
                Call::Event(5),
            ]
        ));
        assert!(SUPPORTER_SOURCE.contains(").catch(() => undefined);"));
    }

    /// A reconcile selection failure closes every later provider and event boundary.
    #[test]
    fn reconcile_selection_failure_is_terminal() {
        let mut effects = FakeEffects::new(Err("work query"), [], Ok(vec![Event(1)]), [Ok(())]);
        assert_eq!(
            process_pending_supporter_work(&mut effects),
            Err(SupporterEntitlementReconcileError {
                cause: "work query",
                phase: SupporterEntitlementReconcileFailurePhase::FindReconcileWork,
                progress: SupporterEntitlementReconcileResult::default(),
            })
        );
        assert!(matches!(
            effects.calls.as_slice(),
            [Call::Clock, Call::FindWork(_)]
        ));
    }

    /// Event selection failure retains all certain prior reconcile outcomes.
    #[test]
    fn webhook_selection_failure_preserves_reconcile_progress() {
        let mut effects = FakeEffects::new(Ok(vec![Work(1)]), [Err("provider")], Err("events"), []);
        assert_eq!(
            process_pending_supporter_work(&mut effects),
            Err(SupporterEntitlementReconcileError {
                cause: "events",
                phase: SupporterEntitlementReconcileFailurePhase::FindWebhookEvents,
                progress: SupporterEntitlementReconcileResult {
                    reconcile_failed: 1,
                    reconcile_succeeded: 0,
                    reconcile_work_selected: 1,
                    webhook_events_processed: 0,
                    webhook_events_selected: 0,
                },
            })
        );
    }

    /// The first uncaught event failure rejects and prevents later event initiation.
    #[test]
    fn webhook_failure_stops_the_serial_event_loop() {
        let mut effects = FakeEffects::new(
            Ok(vec![]),
            [],
            Ok(vec![Event(1), Event(2), Event(3)]),
            [Ok(()), Err("event update")],
        );
        assert_eq!(
            process_pending_supporter_work(&mut effects),
            Err(SupporterEntitlementReconcileError {
                cause: "event update",
                phase: SupporterEntitlementReconcileFailurePhase::ProcessWebhookEvent,
                progress: SupporterEntitlementReconcileResult {
                    reconcile_failed: 0,
                    reconcile_succeeded: 0,
                    reconcile_work_selected: 0,
                    webhook_events_processed: 1,
                    webhook_events_selected: 3,
                },
            })
        );
        assert!(effects.calls.contains(&Call::Event(1)));
        assert!(effects.calls.contains(&Call::Event(2)));
        assert!(!effects.calls.contains(&Call::Event(3)));
        assert!(
            !SUPPORTER_SOURCE.contains(
                "await processRevenueCatWebhookEvent(event.eventId).catch(() => undefined)"
            )
        );
    }
}
