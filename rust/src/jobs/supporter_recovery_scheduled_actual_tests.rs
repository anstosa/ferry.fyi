// Tests are appended to the existing sealed scheduler sink fixture by the isolated checker.
use crate::{
    contract::generated_supporter::SupporterEnvironment,
    persistence::{
        revenuecat_webhook_processor::{
            RevenueCatProcessorStatement, RevenueCatWebhookEvent, RevenueCatWebhookProcessorStore,
            RevenueCatWebhookTarget,
        },
        supporter_pending_recovery::{
            DUE_RECONCILE_WORK_SQL, DUE_WEBHOOK_EVENT_SQL, PendingRecoveryProgress,
            PendingRecoveryResult, PendingRecoveryTaskOwner, PendingRecoveryTerminal,
            PendingSupporterRecoveryStore,
        },
        supporter_reconcile_lease::{
            LeaseBind, LeaseUpdate, ReconcileLease, ReconcileLeaseKey, ReconcileLeaseRow,
            ReconcileLeaseStore, ReconcileLeaseTransaction, ReconcileRunStore,
        },
    },
    supporter_recovery_scheduled_actual::{
        ScheduledSupporterRecoverySelection, select_scheduled_supporter_recovery,
    },
};
use std::{
    future::Future,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

/// Poll one completely inert task without an external executor.
fn poll_recovery<F: Future>(task: F) -> F::Output {
    let mut task = std::pin::pin!(task);
    match task.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("fixture had unexpected suspension"),
    }
}

#[derive(Default)]
struct RecoveryFixtureState {
    trace: Vec<&'static str>,
    fail_events: bool,
    terminal: Option<bool>,
}

#[derive(Clone, Default)]
struct RecoveryFixture(Arc<Mutex<RecoveryFixtureState>>);

impl RecoveryFixture {
    /// Record the exact source boundary independently of the receipt.
    fn record(&self, step: &'static str) {
        self.0.lock().unwrap().trace.push(step);
    }
}

/// No business rows are selected in this fixture.
struct UnexpectedRecoveryChild;

impl ReconcileLeaseTransaction for UnexpectedRecoveryChild {
    type Error = &'static str;
    /// Reject any unexpected work row lock.
    async fn lock_work<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a ReconcileLeaseKey,
    ) -> Result<Option<ReconcileLeaseRow>, Self::Error> {
        panic!("unexpected work lock")
    }
    /// Reject any unexpected lease clock.
    fn now_millis(&mut self) -> i64 {
        panic!("unexpected clock")
    }
    /// Reject any unexpected lease token.
    fn random_uuid_v4(&mut self) -> Result<String, Self::Error> {
        panic!("unexpected token")
    }
    /// Reject any unexpected model timestamp.
    fn model_timestamp_millis(&mut self) -> i64 {
        panic!("unexpected model clock")
    }
    /// Reject any unexpected claim mutation.
    async fn update_work(&mut self, _: LeaseUpdate) -> Result<(), Self::Error> {
        panic!("unexpected update")
    }
    /// Reject any unexpected transaction finish.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected commit")
    }
    /// Reject any unexpected commit recovery.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected retirement")
    }
    /// Reject any unexpected rollback.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected rollback")
    }
    /// Reject any unexpected rollback retirement.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected retirement")
    }
}
impl ReconcileLeaseStore for UnexpectedRecoveryChild {
    type Error = &'static str;
    type Transaction = Self;
    /// Reject any child lease acquisition.
    async fn begin_lease(&mut self) -> Result<Self, Self::Error> {
        panic!("unexpected lease")
    }
    /// Reject any child failure clock.
    fn failure_now_millis(&mut self) -> i64 {
        panic!("unexpected failure clock")
    }
    /// Reject any child model timestamp.
    fn failure_model_timestamp_millis(&mut self) -> i64 {
        panic!("unexpected model clock")
    }
    /// Reject any child failure mutation.
    async fn fail_work(&mut self, _: &'static str, _: Vec<LeaseBind>) -> Result<(), Self::Error> {
        panic!("unexpected failure update")
    }
}
impl ReconcileRunStore for UnexpectedRecoveryChild {
    type Subscriptions = ();
    /// Reject any provider effect.
    async fn list_subscriptions<'a>(
        &'a mut self,
        _: &'a str,
        _: SupporterEnvironment,
    ) -> Result<(), Self::Error> {
        panic!("unexpected provider")
    }
    /// Reject any projection effect.
    async fn commit_projection<'a>(
        &'a mut self,
        _: &'a ReconcileLeaseKey,
        _: &'a ReconcileLease,
        _: (),
    ) -> Result<bool, Self::Error> {
        panic!("unexpected projection")
    }
}
impl RevenueCatWebhookProcessorStore for UnexpectedRecoveryChild {
    type Error = &'static str;
    type RunStore = Self;
    /// Reject a lookup without an event.
    async fn find_event(
        &mut self,
        _: RevenueCatProcessorStatement,
    ) -> Result<Option<RevenueCatWebhookEvent>, Self::Error> {
        panic!("unexpected event")
    }
    /// Reject a mutation without an event.
    async fn update_event(&mut self, _: RevenueCatProcessorStatement) -> Result<(), Self::Error> {
        panic!("unexpected event update")
    }
    /// Reject target selection without an event.
    async fn find_targets(
        &mut self,
        _: RevenueCatProcessorStatement,
    ) -> Result<Vec<RevenueCatWebhookTarget>, Self::Error> {
        panic!("unexpected targets")
    }
    /// Reject a target reconcile without an event.
    fn reconcile_store(&mut self, _: &RevenueCatWebhookTarget) -> Self {
        panic!("unexpected reconcile")
    }
    /// Reject generation reads without an event.
    async fn find_completed_generation(
        &mut self,
        _: RevenueCatProcessorStatement,
    ) -> Result<Option<String>, Self::Error> {
        panic!("unexpected generation")
    }
    /// Reject target mutation without an event.
    async fn update_target(&mut self, _: RevenueCatProcessorStatement) -> Result<(), Self::Error> {
        panic!("unexpected target update")
    }
    /// Reject target counts without an event.
    async fn count_targets(&mut self, _: RevenueCatProcessorStatement) -> Result<u64, Self::Error> {
        panic!("unexpected target count")
    }
    /// Reject event clocks without an event.
    fn source_now_millis(&mut self) -> i64 {
        panic!("unexpected event clock")
    }
    /// Reject retry clocks without an event.
    fn source_date_now_millis(&mut self) -> i64 {
        panic!("unexpected retry clock")
    }
    /// Reject model timestamps without an event.
    fn model_timestamp_millis(&mut self) -> i64 {
        panic!("unexpected model timestamp")
    }
}

impl PendingSupporterRecoveryStore for RecoveryFixture {
    type Error = &'static str;
    type RunStore = UnexpectedRecoveryChild;
    type EventStore = UnexpectedRecoveryChild;

    /// Sample the actual business clock, not the scheduled firing time.
    fn source_now_millis(&mut self) -> i64 {
        self.record("clock");
        BUSINESS_NOW_MS
    }
    /// Observe the actual first bounded source query with its two identical dates.
    async fn find_due_work(
        &mut self,
        sql: &'static str,
        dates: [i64; 2],
    ) -> Result<Vec<ReconcileLeaseKey>, Self::Error> {
        self.record("works");
        assert_eq!(sql, DUE_RECONCILE_WORK_SQL);
        assert_eq!(dates, [BUSINESS_NOW_MS; 2]);
        Ok(vec![])
    }
    /// Observe the actual second bounded source query with the original date.
    async fn find_due_events(
        &mut self,
        sql: &'static str,
        date: i64,
    ) -> Result<Vec<String>, Self::Error> {
        self.record("events");
        assert_eq!(sql, DUE_WEBHOOK_EVENT_SQL);
        assert_eq!(date, BUSINESS_NOW_MS);
        // inject a known source database rejection in the terminal fixture
        if self.0.lock().unwrap().fail_events {
            return Err("events rejected");
        }
        Ok(vec![])
    }
    /// No work was selected.
    fn run_store(&mut self, _: &ReconcileLeaseKey) -> Self::RunStore {
        panic!("unexpected work")
    }
    /// No event was selected.
    fn event_store(&mut self, _: &str) -> Self::EventStore {
        panic!("unexpected event")
    }
}

impl PendingRecoveryTerminal<&'static str> for RecoveryFixture {
    /// Keep the certain terminal independently of the observer.
    fn retain_terminal(&mut self, result: &PendingRecoveryResult<&'static str>) {
        self.record("terminal");
        self.0.lock().unwrap().terminal = Some(result.is_ok());
    }
}

type RecoveryResult = PendingRecoveryResult<&'static str>;
type RetainedRecoveryTask = std::pin::Pin<Box<dyn Future<Output = RecoveryResult> + Send>>;

#[derive(Default)]
struct ScheduledRecoveryOwnerFixture {
    fixture: RecoveryFixture,
    task: Mutex<Option<RetainedRecoveryTask>>,
}

impl PendingRecoveryTaskOwner for ScheduledRecoveryOwnerFixture {
    type Store = RecoveryFixture;
    type Terminal = RecoveryFixture;
    type Receipt = std::future::Pending<RecoveryResult>;

    /// Observe held capability acquisition only after original owner validation.
    fn store(&self) -> RecoveryFixture {
        self.fixture.record("store");
        self.fixture.clone()
    }
    /// Observe independent terminal registration.
    fn terminal(&self) -> RecoveryFixture {
        self.fixture.record("register-terminal");
        self.fixture.clone()
    }
    /// Admit the actual task independently from its observer.
    fn issue(&self, task: impl Future<Output = RecoveryResult> + Send + 'static) -> Self::Receipt {
        self.fixture.record("issue");
        assert!(self.task.lock().unwrap().replace(Box::pin(task)).is_none());
        std::future::pending()
    }
}

/// Select the exact real recurring work, with no fabricated ticket or metadata.
fn actual_scheduled_recovery(
    ownership: &SchedulerOwnership,
) -> crate::supporter_recovery_scheduled_actual::ScheduledSupporterRecovery {
    let work = recurring_direct(ownership, "supporter reconciliation recovery");
    let ScheduledSupporterRecoverySelection::Accepted(selected) =
        select_scheduled_supporter_recovery(work)
    else {
        panic!("actual recurring source rejected");
    };
    selected
}

/// Execute both actual source queries via one owner-admitted callback, without reading scheduled fire as business time.
#[test]
fn actual_scheduled_supporter_recovery_starts_one_retained_source_task() {
    let ownership = active_scheduler(1_500);
    let selected = actual_scheduled_recovery(&ownership);
    assert_eq!(
        selected.metadata().registration().name,
        "supporter reconciliation recovery"
    );
    assert_ne!(
        selected.metadata().scheduled_fire_utc_ms(),
        Some(BUSINESS_NOW_MS)
    );
    let owner = ScheduledRecoveryOwnerFixture::default();
    // discard the observer while retaining the admitted task
    {
        let _receipt = selected.start(&ownership, &owner).unwrap();
    }
    assert_eq!(
        owner.fixture.0.lock().unwrap().trace,
        ["store", "register-terminal", "issue"]
    );
    let task = owner.task.lock().unwrap().take().unwrap();
    assert_eq!(poll_recovery(task), Ok(PendingRecoveryProgress::default()));
    let state = owner.fixture.0.lock().unwrap();
    assert_eq!(
        state.trace,
        [
            "store",
            "register-terminal",
            "issue",
            "clock",
            "works",
            "events",
            "terminal"
        ]
    );
    assert_eq!(state.terminal, Some(true));
}

/// Reject stale work before any task owner capability is acquired.
#[test]
fn actual_scheduled_supporter_recovery_denies_replaced_owner() {
    let mut ownership = active_scheduler(1_501);
    let selected = actual_scheduled_recovery(&ownership);
    ownership.lose_owner(OwnerEpoch::new(1_501)).unwrap();
    ownership
        .finish_takeover_quarantine(OwnerEpoch::new(1_501))
        .unwrap();
    ownership.activate(OwnerEpoch::new(1_502)).unwrap();
    let owner = ScheduledRecoveryOwnerFixture::default();
    assert!(matches!(
        selected.start(&ownership, &owner),
        Err(AdmissionError::EpochMismatch { .. })
    ));
    assert!(owner.fixture.0.lock().unwrap().trace.is_empty());
    assert!(owner.task.lock().unwrap().is_none());
}

/// Return foreign source custody intact, without starting any recovery task.
#[test]
fn actual_scheduled_supporter_recovery_rejects_adjacent_direct_job() {
    let ownership = active_scheduler(1_503);
    let original = recurring_direct(&ownership, "supporter action window cleanup");
    let metadata = original.metadata();
    let ScheduledSupporterRecoverySelection::Rejected(returned) =
        select_scheduled_supporter_recovery(original)
    else {
        panic!("foreign direct source selected");
    };
    assert_eq!(returned.metadata(), metadata);
    assert_eq!(returned.validate_original_owner(&ownership), Ok(()));
}

/// A source failure after admission becomes retained terminal evidence, never another job submission.
#[test]
fn actual_scheduled_supporter_recovery_retains_query_failure() {
    let ownership = active_scheduler(1_504);
    let selected = actual_scheduled_recovery(&ownership);
    let owner = ScheduledRecoveryOwnerFixture::default();
    owner.fixture.0.lock().unwrap().fail_events = true;
    // simulate a scheduler observer dropped prior to the actual queries
    {
        let _receipt = selected.start(&ownership, &owner).unwrap();
    }
    let task = owner.task.lock().unwrap().take().unwrap();
    assert!(matches!(
        poll_recovery(task),
        Err(
            crate::persistence::supporter_pending_recovery::PendingRecoveryError::EventSelection {
                error: "events rejected",
                ..
            }
        )
    ));
    assert_eq!(owner.fixture.0.lock().unwrap().terminal, Some(false));
    assert!(owner.task.lock().unwrap().is_none());
}
