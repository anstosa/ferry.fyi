/// Verify one authorized manual run owns the actual retained Supporter recovery task.
mod admitted_supporter_actual_cases {

    use crate::{
        admitted_supporter_reconcile_actual::{
            AdmittedSupporterReconcileObservation, AdmittedSupporterReconcileSelection,
            AdmittedSupporterReconcileStart, AdmittedSupporterReconcileTerminal,
            select_admitted_supporter_reconcile,
        },
        api::admin_operations_route::AdminOperationName,
        jobs::{
            admin_operation::{LeaseOutcome, OperationStatus},
            current_scheduler_job_sink::tests::{
                AcquisitionInputs, LeaseDatabase, active_scheduler, lifecycle_inputs,
            },
            ownership::{AdmissionError, OwnerEpoch, SchedulerOwnership},
        },
        persistence::{
            revenuecat_webhook_processor::{
                RevenueCatProcessorStatement, RevenueCatWebhookEvent,
                RevenueCatWebhookProcessorStore, RevenueCatWebhookTarget,
            },
            supporter_pending_recovery::{
                DUE_RECONCILE_WORK_SQL, DUE_WEBHOOK_EVENT_SQL, PendingRecoveryError,
                PendingRecoveryResult, PendingRecoveryTaskOwner, PendingRecoveryTerminal,
                PendingSupporterRecoveryStore,
            },
            supporter_reconcile_lease::{
                LeaseBind, LeaseUpdate, ReconcileLease, ReconcileLeaseKey, ReconcileLeaseRow,
                ReconcileLeaseStore, ReconcileLeaseTransaction, ReconcileRunStore,
            },
        },
    };
    use std::{
        future::{Future, Ready, ready},
        sync::{Arc, Mutex},
        task::{Context, Poll, Waker},
    };

    /// Poll one entirely ready fixture future without selecting a runtime executor.
    fn poll_admitted_supporter_future<F: Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        match future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("inert fixture unexpectedly suspended"),
        }
    }

    #[derive(Default)]
    struct RecoveryState {
        fail_work_selection: bool,
        trace: Vec<&'static str>,
    }

    type RecoveryShared = Arc<Mutex<RecoveryState>>;

    #[derive(Clone, Default)]
    struct RecoveryStore(RecoveryShared);

    /// This runner is unreachable because the fixture selects no reconcile work.
    struct UnreachableRunner;

    /// This transaction is unreachable because no fixture reconcile row exists.
    struct UnreachableTransaction;

    impl ReconcileLeaseTransaction for UnreachableTransaction {
        type Error = &'static str;

        /// Reject an unreachable lease read.
        async fn lock_work<'a>(
            &'a mut self,
            _: &'static str,
            _: &'a ReconcileLeaseKey,
        ) -> Result<Option<ReconcileLeaseRow>, Self::Error> {
            panic!("unexpected lease read")
        }

        /// Reject an unreachable lease clock.
        fn now_millis(&mut self) -> i64 {
            panic!("unexpected lease clock")
        }

        /// Reject unreachable token creation.
        fn random_uuid_v4(&mut self) -> Result<String, Self::Error> {
            panic!("unexpected lease token")
        }

        /// Reject an unreachable model clock.
        fn model_timestamp_millis(&mut self) -> i64 {
            panic!("unexpected lease model clock")
        }

        /// Reject an unreachable work update.
        async fn update_work(&mut self, _: LeaseUpdate) -> Result<(), Self::Error> {
            panic!("unexpected lease update")
        }

        /// Reject an unreachable commit.
        async fn commit(&mut self) -> Result<(), Self::Error> {
            panic!("unexpected lease commit")
        }

        /// Reject unreachable commit retirement.
        async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
            panic!("unexpected lease retirement")
        }

        /// Reject an unreachable rollback.
        async fn rollback(&mut self) -> Result<(), Self::Error> {
            panic!("unexpected lease rollback")
        }

        /// Reject unreachable rollback retirement.
        async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
            panic!("unexpected rollback retirement")
        }
    }

    impl ReconcileLeaseStore for UnreachableRunner {
        type Error = &'static str;
        type Transaction = UnreachableTransaction;

        /// Reject an unreachable lease transaction.
        async fn begin_lease(&mut self) -> Result<Self::Transaction, Self::Error> {
            panic!("unexpected reconcile runner")
        }

        /// Reject an unreachable failure clock.
        fn failure_now_millis(&mut self) -> i64 {
            panic!("unexpected reconcile failure clock")
        }

        /// Reject an unreachable failure model clock.
        fn failure_model_timestamp_millis(&mut self) -> i64 {
            panic!("unexpected reconcile failure model clock")
        }

        /// Reject an unreachable failure mutation.
        async fn fail_work(
            &mut self,
            _: &'static str,
            _: Vec<LeaseBind>,
        ) -> Result<(), Self::Error> {
            panic!("unexpected reconcile failure update")
        }
    }

    impl ReconcileRunStore for UnreachableRunner {
        type Subscriptions = ();

        /// Reject an unreachable provider list.
        async fn list_subscriptions<'a>(
            &'a mut self,
            _: &'a str,
            _: crate::contract::generated_supporter::SupporterEnvironment,
        ) -> Result<(), Self::Error> {
            panic!("unexpected subscription list")
        }

        /// Reject an unreachable projection commit.
        async fn commit_projection<'a>(
            &'a mut self,
            _: &'a ReconcileLeaseKey,
            _: &'a ReconcileLease,
            _: (),
        ) -> Result<bool, Self::Error> {
            panic!("unexpected projection commit")
        }
    }

    /// This processor is unreachable because the fixture selects no webhook events.
    struct UnreachableProcessor;

    impl RevenueCatWebhookProcessorStore for UnreachableProcessor {
        type Error = &'static str;
        type RunStore = UnreachableRunner;

        /// Reject an unreachable event read.
        async fn find_event(
            &mut self,
            _: RevenueCatProcessorStatement,
        ) -> Result<Option<RevenueCatWebhookEvent>, Self::Error> {
            panic!("unexpected event read")
        }

        /// Reject an unreachable event update.
        async fn update_event(
            &mut self,
            _: RevenueCatProcessorStatement,
        ) -> Result<(), Self::Error> {
            panic!("unexpected event update")
        }

        /// Reject unreachable target selection.
        async fn find_targets(
            &mut self,
            _: RevenueCatProcessorStatement,
        ) -> Result<Vec<RevenueCatWebhookTarget>, Self::Error> {
            panic!("unexpected target selection")
        }

        /// Reject an unreachable target reconcile store.
        fn reconcile_store(&mut self, _: &RevenueCatWebhookTarget) -> Self::RunStore {
            panic!("unexpected target reconcile store")
        }

        /// Reject an unreachable work-generation read.
        async fn find_completed_generation(
            &mut self,
            _: RevenueCatProcessorStatement,
        ) -> Result<Option<String>, Self::Error> {
            panic!("unexpected completed generation")
        }

        /// Reject an unreachable target update.
        async fn update_target(
            &mut self,
            _: RevenueCatProcessorStatement,
        ) -> Result<(), Self::Error> {
            panic!("unexpected target update")
        }

        /// Reject an unreachable target count.
        async fn count_targets(
            &mut self,
            _: RevenueCatProcessorStatement,
        ) -> Result<u64, Self::Error> {
            panic!("unexpected target count")
        }

        /// Reject an unreachable terminal clock.
        fn source_now_millis(&mut self) -> i64 {
            panic!("unexpected event source clock")
        }

        /// Reject an unreachable retry clock.
        fn source_date_now_millis(&mut self) -> i64 {
            panic!("unexpected event retry clock")
        }

        /// Reject an unreachable event model clock.
        fn model_timestamp_millis(&mut self) -> i64 {
            panic!("unexpected event model clock")
        }
    }

    impl PendingSupporterRecoveryStore for RecoveryStore {
        type Error = &'static str;
        type RunStore = UnreachableRunner;
        type EventStore = UnreachableProcessor;

        /// Record the source's single batch clock.
        fn source_now_millis(&mut self) -> i64 {
            self.0.lock().unwrap().trace.push("clock");
            123
        }

        /// Select the empty fixture work batch or inject its exact first terminal.
        async fn find_due_work(
            &mut self,
            sql: &'static str,
            dates: [i64; 2],
        ) -> Result<Vec<ReconcileLeaseKey>, Self::Error> {
            assert_eq!(sql, DUE_RECONCILE_WORK_SQL);
            assert_eq!(dates, [123, 123]);
            let mut state = self.0.lock().unwrap();
            state.trace.push("works");
            // only the explicit failure fixture stops before event selection
            if state.fail_work_selection {
                return Err("work selection");
            }
            Ok(Vec::new())
        }

        /// Select the empty fixture event batch using the original source clock.
        async fn find_due_events(
            &mut self,
            sql: &'static str,
            date: i64,
        ) -> Result<Vec<String>, Self::Error> {
            assert_eq!(sql, DUE_WEBHOOK_EVENT_SQL);
            assert_eq!(date, 123);
            self.0.lock().unwrap().trace.push("events");
            Ok(Vec::new())
        }

        /// Reject an impossible empty-batch runner construction.
        fn run_store(&mut self, _: &ReconcileLeaseKey) -> Self::RunStore {
            panic!("unexpected work runner")
        }

        /// Reject an impossible empty-batch processor construction.
        fn event_store(&mut self, _: &str) -> Self::EventStore {
            panic!("unexpected event processor")
        }
    }

    #[derive(Clone)]
    struct RecoveryTerminal(RecoveryShared);

    impl PendingRecoveryTerminal<&'static str> for RecoveryTerminal {
        /// Record terminal publication before the owner exposes its ready receipt.
        fn retain_terminal(&mut self, result: &PendingRecoveryResult<&'static str>) {
            self.0.lock().unwrap().trace.push(if result.is_ok() {
                "terminal-ok"
            } else {
                "terminal-error"
            });
        }
    }

    #[derive(Clone, Default)]
    struct RecoveryOwner(RecoveryShared);

    impl PendingRecoveryTaskOwner for RecoveryOwner {
        type Store = RecoveryStore;
        type Terminal = RecoveryTerminal;
        type Receipt = Ready<PendingRecoveryResult<&'static str>>;

        /// Supply one held store before task admission.
        fn store(&self) -> Self::Store {
            self.0.lock().unwrap().trace.push("store");
            RecoveryStore(Arc::clone(&self.0))
        }

        /// Reserve terminal evidence before the operation starts.
        fn terminal(&self) -> Self::Terminal {
            self.0.lock().unwrap().trace.push("terminal");
            RecoveryTerminal(Arc::clone(&self.0))
        }

        /// Execute the entirely inert future to prove direct composition and retain its result.
        fn issue(
            &self,
            operation: impl Future<Output = PendingRecoveryResult<&'static str>> + Send + 'static,
        ) -> Self::Receipt {
            self.0.lock().unwrap().trace.push("issue");
            ready(poll_admitted_supporter_future(operation))
        }
    }

    /// Acquire one explicit manual run through the real common-row transaction.
    fn acquire_supporter_manual(
        ownership: &SchedulerOwnership,
        operation: AdminOperationName,
        at_ms: i64,
        token_byte: u8,
    ) -> (
        crate::admin_operation_run::AdminOperationRun,
        AcquisitionInputs,
        LeaseDatabase,
    ) {
        let mut inputs = lifecycle_inputs(at_ms, token_byte);
        let mut database = LeaseDatabase::default();
        let acquired = crate::admin_operation_acquisition::acquire_admin_operation_lease(
            ownership,
            operation,
            &mut inputs,
            &mut database,
        )
        .expect("manual supporter fixture acquisition must commit");
        let crate::admin_operation_acquisition::AdminOperationAcquisition::Acquired(committed) =
            acquired
        else {
            panic!("manual supporter fixture must acquire its row");
        };
        let run = committed
            .start(
                ownership,
                crate::admin_operation_run::AdminOperationRun::from_permit,
            )
            .expect("manual supporter fixture owner must remain active");
        (run, inputs, database)
    }

    /// Exact manual identity starts the actual recovery owner and finishes the original row once.
    #[test]
    fn admitted_supporter_actual_success_joins_and_finishes() {
        let ownership = active_scheduler(801);
        let (run, mut inputs, mut database) = acquire_supporter_manual(
            &ownership,
            AdminOperationName::SupporterEntitlementReconcile,
            801_000,
            0x81,
        );
        let AdmittedSupporterReconcileSelection::Accepted(body) =
            select_admitted_supporter_reconcile(run)
        else {
            panic!("canonical manual supporter run must select");
        };
        let owner = RecoveryOwner::default();
        let AdmittedSupporterReconcileStart::Started { pending, observer } =
            body.start(&ownership, &owner)
        else {
            panic!("active owner must admit one recovery task");
        };
        let receipt = poll_admitted_supporter_future(observer.wait());
        let AdmittedSupporterReconcileObservation::Completed(mut completed) =
            pending.observe_recovery(receipt)
        else {
            panic!("matching recovery receipt must join");
        };
        assert_eq!(completed.outcome(), LeaseOutcome::Succeeded);
        assert!(matches!(
            completed.terminal(),
            AdmittedSupporterReconcileTerminal::Recovery(Ok(progress))
                if progress.selected_work == 0 && progress.selected_events == 0
        ));
        let finished = completed.finish(&mut inputs, &mut database).unwrap();
        assert!(finished.updated);
        assert_eq!(finished.state.status, OperationStatus::Succeeded);
        assert_eq!(
            owner.0.lock().unwrap().trace,
            [
                "store",
                "terminal",
                "issue",
                "clock",
                "works",
                "events",
                "terminal-ok"
            ]
        );
    }

    /// A source query failure remains typed and produces one failed fenced finish.
    #[test]
    fn admitted_supporter_actual_recovery_failure_is_terminal() {
        let ownership = active_scheduler(802);
        let (run, mut inputs, mut database) = acquire_supporter_manual(
            &ownership,
            AdminOperationName::SupporterEntitlementReconcile,
            802_000,
            0x82,
        );
        let AdmittedSupporterReconcileSelection::Accepted(body) =
            select_admitted_supporter_reconcile(run)
        else {
            panic!("canonical manual supporter run must select");
        };
        let owner = RecoveryOwner::default();
        owner.0.lock().unwrap().fail_work_selection = true;
        let AdmittedSupporterReconcileStart::Started { pending, observer } =
            body.start(&ownership, &owner)
        else {
            panic!("active owner must admit one failing recovery task");
        };
        let receipt = poll_admitted_supporter_future(observer.wait());
        let AdmittedSupporterReconcileObservation::Completed(mut completed) =
            pending.observe_recovery(receipt)
        else {
            panic!("matching failed receipt must join");
        };
        assert_eq!(completed.outcome(), LeaseOutcome::Failed);
        assert!(matches!(
            completed.terminal(),
            AdmittedSupporterReconcileTerminal::Recovery(Err(PendingRecoveryError::WorkSelection(
                "work selection"
            )))
        ));
        let finished = completed.finish(&mut inputs, &mut database).unwrap();
        assert!(finished.updated);
        assert_eq!(finished.state.status, OperationStatus::Failed);
        assert_eq!(
            owner.0.lock().unwrap().trace,
            [
                "store",
                "terminal",
                "issue",
                "clock",
                "works",
                "terminal-error"
            ]
        );
    }

    /// Replaced ownership stops before store, terminal or task-owner admission.
    #[test]
    fn admitted_supporter_actual_stale_owner_starts_no_recovery() {
        let mut ownership = active_scheduler(803);
        let (run, _, _) = acquire_supporter_manual(
            &ownership,
            AdminOperationName::SupporterEntitlementReconcile,
            803_000,
            0x83,
        );
        ownership.lose_owner(OwnerEpoch::new(803)).unwrap();
        ownership
            .finish_takeover_quarantine(OwnerEpoch::new(803))
            .unwrap();
        ownership.activate(OwnerEpoch::new(804)).unwrap();
        let AdmittedSupporterReconcileSelection::Accepted(body) =
            select_admitted_supporter_reconcile(run)
        else {
            panic!("canonical identity must select before fresh owner validation");
        };
        let owner = RecoveryOwner::default();
        let AdmittedSupporterReconcileStart::Failed(completed) = body.start(&ownership, &owner)
        else {
            panic!("stale owner must reject before task-owner admission");
        };
        assert_eq!(completed.outcome(), LeaseOutcome::Failed);
        assert!(matches!(
            completed.terminal(),
            AdmittedSupporterReconcileTerminal::EffectAdmission(
                crate::admin_operation_run::AdminOperationEffectAdmissionError::Admission(
                    AdmissionError::EpochMismatch { active, ticket }
                )
            ) if *active == OwnerEpoch::new(804) && *ticket == OwnerEpoch::new(803)
        ));
        assert!(owner.0.lock().unwrap().trace.is_empty());
    }

    /// A different manual operation remains untouched and gains no recovery owner access.
    #[test]
    fn admitted_supporter_actual_rejects_other_registry_key() {
        let ownership = active_scheduler(805);
        let (run, _, _) = acquire_supporter_manual(
            &ownership,
            AdminOperationName::LeaderboardRebuild,
            805_000,
            0x85,
        );
        let AdmittedSupporterReconcileSelection::Rejected(run) =
            select_admitted_supporter_reconcile(run)
        else {
            panic!("unrelated manual registry key must retain its run");
        };
        assert_eq!(
            run.requested_operation(),
            AdminOperationName::LeaderboardRebuild
        );
        assert_eq!(
            run.lease_operation(),
            AdminOperationName::LeaderboardRebuild
        );
        assert!(run.admission_open());
    }

    /// An outstanding heartbeat blocks finish until its exact observation joins.
    #[test]
    fn admitted_supporter_actual_finish_waits_for_heartbeat_join() {
        let ownership = active_scheduler(806);
        let (run, mut inputs, mut database) = acquire_supporter_manual(
            &ownership,
            AdminOperationName::SupporterEntitlementReconcile,
            806_000,
            0x86,
        );
        let AdmittedSupporterReconcileSelection::Accepted(body) =
            select_admitted_supporter_reconcile(run)
        else {
            panic!("canonical manual supporter run must select");
        };
        let owner = RecoveryOwner::default();
        let AdmittedSupporterReconcileStart::Started {
            mut pending,
            observer,
        } = body.start(&ownership, &owner)
        else {
            panic!("active owner must admit one recovery task");
        };
        let _renewal = pending.begin_renewal().unwrap();
        let receipt = poll_admitted_supporter_future(observer.wait());
        let AdmittedSupporterReconcileObservation::Completed(mut completed) =
            pending.observe_recovery(receipt)
        else {
            panic!("matching recovery receipt must join");
        };
        assert!(matches!(
            completed.finish(&mut inputs, &mut database),
            Err(crate::admin_operation_run::AdminOperationFinishError::RenewalOutstanding)
        ));
        assert!(!completed.run().finish_attempted());
    }

    /// Cross-run receipts retain both sides until they rejoin their original controllers.
    #[test]
    fn admitted_supporter_actual_rejects_foreign_receipt_without_replay() {
        let ownership = active_scheduler(807);
        let (run_one, _, _) = acquire_supporter_manual(
            &ownership,
            AdminOperationName::SupporterEntitlementReconcile,
            807_000,
            0x87,
        );
        let (run_two, _, _) = acquire_supporter_manual(
            &ownership,
            AdminOperationName::SupporterEntitlementReconcile,
            808_000,
            0x88,
        );
        let AdmittedSupporterReconcileSelection::Accepted(body_one) =
            select_admitted_supporter_reconcile(run_one)
        else {
            panic!("first canonical manual run must select");
        };
        let AdmittedSupporterReconcileSelection::Accepted(body_two) =
            select_admitted_supporter_reconcile(run_two)
        else {
            panic!("second canonical manual run must select");
        };
        let owner_one = RecoveryOwner::default();
        let owner_two = RecoveryOwner::default();
        let AdmittedSupporterReconcileStart::Started {
            pending: pending_one,
            observer: observer_one,
        } = body_one.start(&ownership, &owner_one)
        else {
            panic!("first recovery must start");
        };
        let AdmittedSupporterReconcileStart::Started {
            pending: pending_two,
            observer: observer_two,
        } = body_two.start(&ownership, &owner_two)
        else {
            panic!("second recovery must start");
        };
        let receipt_one = poll_admitted_supporter_future(observer_one.wait());
        let receipt_two = poll_admitted_supporter_future(observer_two.wait());
        let AdmittedSupporterReconcileObservation::Foreign {
            pending: pending_one,
            receipt: receipt_two,
        } = pending_one.observe_recovery(receipt_two)
        else {
            panic!("second receipt must not settle first run");
        };
        let AdmittedSupporterReconcileObservation::Foreign {
            pending: pending_two,
            receipt: receipt_one,
        } = pending_two.observe_recovery(receipt_one)
        else {
            panic!("first receipt must not settle second run");
        };
        let AdmittedSupporterReconcileObservation::Completed(completed_one) =
            pending_one.observe_recovery(receipt_one)
        else {
            panic!("first receipt must still settle first run");
        };
        let AdmittedSupporterReconcileObservation::Completed(completed_two) =
            pending_two.observe_recovery(receipt_two)
        else {
            panic!("second receipt must still settle second run");
        };
        assert_eq!(completed_one.outcome(), LeaseOutcome::Succeeded);
        assert_eq!(completed_two.outcome(), LeaseOutcome::Succeeded);
        assert_eq!(owner_one.0.lock().unwrap().trace.len(), 7);
        assert_eq!(owner_two.0.lock().unwrap().trace.len(), 7);
    }
}
