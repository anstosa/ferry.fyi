use super::*;
use crate::contract::generated_supporter::SupporterEnvironment;
use crate::persistence::supporter_reconcile_lease::{
    LOCK_WORK_SQL, LeaseBind, LeaseClaimError, LeaseUpdate, ReconcileLease, ReconcileLeaseRow,
    ReconcileLeaseStore, ReconcileLeaseTransaction,
};
use std::{
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

/// Resolve one inert fixture task without an executor or connected service.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture unexpectedly suspended"),
    }
}

#[derive(Default)]
struct State {
    trace: Vec<String>,
    empty: bool,
    fail: Option<&'static str>,
    terminal: Option<bool>,
}
type Shared = Arc<Mutex<State>>;

#[derive(Clone, Default)]
struct Fixture(Shared);

impl Fixture {
    /// Record one source boundary in order.
    fn record(&self, value: impl Into<String>) {
        self.0.lock().unwrap().trace.push(value.into());
    }
    /// Observe the configured query rejection.
    fn fails(&self, step: &str) -> bool {
        self.0.lock().unwrap().fail == Some(step)
    }
}

struct Runner {
    fixture: Fixture,
    key: ReconcileLeaseKey,
}
struct Tx(ReconcileLeaseKey);

impl ReconcileLeaseTransaction for Tx {
    type Error = &'static str;

    /// Show the successful unclaimed stage actually takes the source row lock.
    async fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        key: &'a ReconcileLeaseKey,
    ) -> Result<Option<ReconcileLeaseRow>, Self::Error> {
        assert_eq!(sql, LOCK_WORK_SQL);
        assert_eq!(key, &self.0);
        Ok(None)
    }
    /// Sample the runner's separate lease clock after the lock.
    fn now_millis(&mut self) -> i64 {
        101
    }
    /// No token may be issued for a missing lease row.
    fn random_uuid_v4(&mut self) -> Result<String, Self::Error> {
        panic!("unexpected claim")
    }
    /// No model timestamp may be sampled for a missing lease row.
    fn model_timestamp_millis(&mut self) -> i64 {
        panic!("unexpected model stamp")
    }
    /// No mutation may occur for a missing lease row.
    async fn update_work(&mut self, _: LeaseUpdate) -> Result<(), Self::Error> {
        panic!("unexpected update")
    }
    /// Settle the unclaimed transaction.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    /// Reject unexpected retirement.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected commit retirement")
    }
    /// Reject unexpected rollback.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected rollback")
    }
    /// Reject unexpected retirement.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected rollback retirement")
    }
}

impl ReconcileLeaseStore for Runner {
    type Error = &'static str;
    type Transaction = Tx;

    /// Reject the first source run before any provider call, but admit the second.
    async fn begin_lease(&mut self) -> Result<Tx, Self::Error> {
        self.fixture.record(format!("run:{}", self.key.customer_id));
        // inject an observed begin failure only for the first selected row
        if self.key.customer_id == "one" {
            return Err("provider work rejected");
        }
        Ok(Tx(self.key.clone()))
    }
    /// Reject compensation if the lease was never acquired.
    fn failure_now_millis(&mut self) -> i64 {
        panic!("unexpected failure clock")
    }
    /// Reject compensation if the lease was never acquired.
    fn failure_model_timestamp_millis(&mut self) -> i64 {
        panic!("unexpected model clock")
    }
    /// Reject compensation if the lease was never acquired.
    async fn fail_work(&mut self, _: &'static str, _: Vec<LeaseBind>) -> Result<(), Self::Error> {
        panic!("unexpected failure mutation")
    }
}

impl ReconcileRunStore for Runner {
    type Subscriptions = ();

    /// The first fixture run rejected and the second had no lease.
    async fn list_subscriptions<'a>(
        &'a mut self,
        _: &'a str,
        _: SupporterEnvironment,
    ) -> Result<(), Self::Error> {
        panic!("unexpected provider call")
    }
    /// No projection may run without a lease.
    async fn commit_projection<'a>(
        &'a mut self,
        _: &'a ReconcileLeaseKey,
        _: &'a ReconcileLease,
        _: (),
    ) -> Result<bool, Self::Error> {
        panic!("unexpected projection")
    }
}

impl PendingSupporterRecoveryStore for Fixture {
    type Error = &'static str;
    type RunStore = Runner;
    type EventStore = Processor;

    /// Produce one source clock before selecting either batch.
    fn source_now_millis(&mut self) -> i64 {
        self.record("clock");
        100
    }
    /// Match both date bindings and the full source query.
    async fn find_due_work(
        &mut self,
        sql: &'static str,
        dates: [i64; 2],
    ) -> Result<Vec<ReconcileLeaseKey>, Self::Error> {
        assert_eq!(sql, DUE_RECONCILE_WORK_SQL);
        assert_eq!(dates, [100, 100]);
        self.record("works");
        // preserve the initial query rejection as terminal
        if self.fails("works") {
            return Err("works");
        }
        // an empty batch must still proceed to event selection
        if self.0.lock().unwrap().empty {
            return Ok(vec![]);
        }
        Ok(vec![
            ReconcileLeaseKey {
                customer_id: "one".into(),
                environment: SupporterEnvironment::Production,
                provider_project_key: "project".into(),
            },
            ReconcileLeaseKey {
                customer_id: "two".into(),
                environment: SupporterEnvironment::Sandbox,
                provider_project_key: "other".into(),
            },
        ])
    }
    /// Use the same original clock for the second bounded SQL selection.
    async fn find_due_events(
        &mut self,
        sql: &'static str,
        date: i64,
    ) -> Result<Vec<String>, Self::Error> {
        assert_eq!(sql, DUE_WEBHOOK_EVENT_SQL);
        assert_eq!(date, 100);
        self.record("events");
        // a later query rejection does not undo the work outcomes
        if self.fails("events") {
            return Err("events");
        }
        // no synthetic rows are created for an empty batch
        if self.0.lock().unwrap().empty {
            return Ok(vec![]);
        }
        Ok(vec!["event-one".into(), "event-two".into()])
    }
    /// Preserve the complete returned scope without deduplicating it.
    fn run_store(&mut self, key: &ReconcileLeaseKey) -> Runner {
        assert!(matches!(
            (
                key.customer_id.as_str(),
                key.environment,
                key.provider_project_key.as_str()
            ),
            ("one", SupporterEnvironment::Production, "project")
                | ("two", SupporterEnvironment::Sandbox, "other")
        ));
        Runner {
            fixture: self.clone(),
            key: key.clone(),
        }
    }
    /// Hold the exact event ID for the actual downstream owner.
    fn event_store(&mut self, event_id: &str) -> Processor {
        Processor {
            fixture: self.clone(),
            event_id: event_id.into(),
        }
    }
}

use crate::persistence::revenuecat_webhook_processor::{
    FIND_EVENT_SQL, REVENUECAT_PROVIDER_PROJECT_KEY, RevenueCatProcessorBind,
    RevenueCatProcessorStatement, RevenueCatWebhookEvent, RevenueCatWebhookProcessorPhase,
    RevenueCatWebhookTarget,
};

struct Processor {
    fixture: Fixture,
    event_id: String,
}

impl RevenueCatWebhookProcessorStore for Processor {
    type Error = &'static str;
    type RunStore = Runner;

    /// Exercise the actual processor's fixed-project lookup and missing-event guard.
    async fn find_event(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> Result<Option<RevenueCatWebhookEvent>, Self::Error> {
        assert_eq!(statement.sql, FIND_EVENT_SQL);
        assert_eq!(
            statement.binds,
            [
                RevenueCatProcessorBind::Text(self.event_id.clone()),
                RevenueCatProcessorBind::Text(REVENUECAT_PROVIDER_PROJECT_KEY.into()),
            ]
        );
        self.fixture.record(format!("event:{}", self.event_id));
        // reject the first event before any additional mutation
        if self.fixture.fails("event") {
            return Err("event");
        }
        Ok(None)
    }
    /// Reject mutation after a missing or rejected source read.
    async fn update_event(&mut self, _: RevenueCatProcessorStatement) -> Result<(), Self::Error> {
        panic!("unexpected event update")
    }
    /// Reject target selection after a missing event.
    async fn find_targets(
        &mut self,
        _: RevenueCatProcessorStatement,
    ) -> Result<Vec<RevenueCatWebhookTarget>, Self::Error> {
        panic!("unexpected targets")
    }
    /// Reject reconciliation after a missing event.
    fn reconcile_store(&mut self, _: &RevenueCatWebhookTarget) -> Runner {
        panic!("unexpected target runner")
    }
    /// Reject a generation query after a missing event.
    async fn find_completed_generation(
        &mut self,
        _: RevenueCatProcessorStatement,
    ) -> Result<Option<String>, Self::Error> {
        panic!("unexpected generation")
    }
    /// Reject target mutation after a missing event.
    async fn update_target(&mut self, _: RevenueCatProcessorStatement) -> Result<(), Self::Error> {
        panic!("unexpected target update")
    }
    /// Reject target count after a missing event.
    async fn count_targets(&mut self, _: RevenueCatProcessorStatement) -> Result<u64, Self::Error> {
        panic!("unexpected count")
    }
    /// Reject sampling an unused event terminal clock.
    fn source_now_millis(&mut self) -> i64 {
        panic!("unexpected source clock")
    }
    /// Reject sampling an unused retry clock.
    fn source_date_now_millis(&mut self) -> i64 {
        panic!("unexpected retry clock")
    }
    /// Reject sampling an unused model timestamp.
    fn model_timestamp_millis(&mut self) -> i64 {
        panic!("unexpected model clock")
    }
}

/// Preserve failed and stale outcomes while processing every selected event in source order.
#[test]
fn continues_after_reconcile_rejection() {
    let mut fixture = Fixture::default();
    let progress = run(process_pending_supporter_work(&mut fixture)).unwrap();
    assert_eq!(progress.selected_work, 2);
    assert_eq!(
        progress.work_outcomes,
        vec![
            Err(ReconcileRunError::Claim(LeaseClaimError::Begin(
                "provider work rejected"
            ))),
            Ok(false)
        ]
    );
    assert_eq!(progress.selected_events, 2);
    assert_eq!(
        progress.event_outcomes,
        vec![RevenueCatWebhookProcessorResult::Missing; 2]
    );
    assert_eq!(
        fixture.0.lock().unwrap().trace,
        [
            "clock",
            "works",
            "run:one",
            "run:two",
            "events",
            "event:event-one",
            "event:event-two"
        ]
    );
}

/// Reject the first event and retain all settled prior work without replay.
#[test]
fn event_rejection_stops_later_events() {
    let mut fixture = Fixture::default();
    fixture.0.lock().unwrap().fail = Some("event");
    let error = run(process_pending_supporter_work(&mut fixture)).unwrap_err();
    let PendingRecoveryError::Event {
        index: 0,
        error:
            RevenueCatWebhookProcessorError::Store {
                phase: RevenueCatWebhookProcessorPhase::FindEvent,
                source: "event",
                ..
            },
        progress,
    } = error
    else {
        panic!("unexpected terminal error: {error:?}")
    };
    assert_eq!(progress.work_outcomes.len(), 2);
    assert_eq!(progress.selected_events, 2);
    assert!(progress.event_outcomes.is_empty());
    assert_eq!(
        fixture.0.lock().unwrap().trace,
        [
            "clock",
            "works",
            "run:one",
            "run:two",
            "events",
            "event:event-one"
        ]
    );
}

/// An initial query rejection ends the source before any worker or event.
#[test]
fn work_query_rejection_stops_all_calls() {
    let mut fixture = Fixture::default();
    fixture.0.lock().unwrap().fail = Some("works");
    assert_eq!(
        run(process_pending_supporter_work(&mut fixture)),
        Err(PendingRecoveryError::WorkSelection("works"))
    );
    assert_eq!(fixture.0.lock().unwrap().trace, ["clock", "works"]);
}

/// A second query rejection retains the original work batch outcomes.
#[test]
fn event_query_rejection_retains_work() {
    let mut fixture = Fixture::default();
    fixture.0.lock().unwrap().fail = Some("events");
    let error = run(process_pending_supporter_work(&mut fixture)).unwrap_err();
    let PendingRecoveryError::EventSelection {
        error: "events",
        progress,
    } = error
    else {
        panic!("unexpected terminal error: {error:?}")
    };
    assert_eq!(progress.work_outcomes.len(), 2);
    assert_eq!(progress.selected_events, 0);
    assert_eq!(
        fixture.0.lock().unwrap().trace,
        ["clock", "works", "run:one", "run:two", "events"]
    );
}

/// The second source selection remains mandatory for an empty work batch.
#[test]
fn empty_batches_use_one_clock() {
    let mut fixture = Fixture::default();
    fixture.0.lock().unwrap().empty = true;
    assert_eq!(
        run(process_pending_supporter_work(&mut fixture)),
        Ok(PendingRecoveryProgress::default())
    );
    assert_eq!(
        fixture.0.lock().unwrap().trace,
        ["clock", "works", "events"]
    );
}

impl PendingRecoveryTerminal<&'static str> for Fixture {
    /// Publish the result even if the external observer has disappeared.
    fn retain_terminal(
        &mut self,
        result: &Result<PendingRecoveryProgress<&'static str>, PendingRecoveryError<&'static str>>,
    ) {
        self.0.lock().unwrap().terminal = Some(result.is_ok());
    }
}

type ResultType = Result<PendingRecoveryProgress<&'static str>, PendingRecoveryError<&'static str>>;
type Admitted = std::pin::Pin<Box<dyn Future<Output = ResultType> + Send>>;

#[derive(Default)]
struct Owner {
    fixture: Fixture,
    task: Mutex<Option<Admitted>>,
}

impl PendingRecoveryTaskOwner for Owner {
    type Store = Fixture;
    type Terminal = Fixture;
    type Receipt = std::future::Pending<ResultType>;

    /// Supply the same held source transport.
    fn store(&self) -> Fixture {
        self.fixture.clone()
    }
    /// Reserve a terminal sink separately from the receipt.
    fn terminal(&self) -> Fixture {
        self.fixture.clone()
    }
    /// Retain the admitted future even when its observer disappears.
    fn issue(&self, operation: impl Future<Output = ResultType> + Send + 'static) -> Self::Receipt {
        assert!(
            self.task
                .lock()
                .unwrap()
                .replace(Box::pin(operation))
                .is_none()
        );
        std::future::pending()
    }
}

/// A dropped receipt cannot cancel the admitted recovery task or erase terminal failure.
#[test]
fn custody_outlives_dropped_observer() {
    let owner = Owner::default();
    owner.fixture.0.lock().unwrap().fail = Some("event");
    // dispose the observer without polling its independent admitted task
    {
        let _receipt = start_pending_supporter_recovery(&owner);
    }
    assert!(owner.fixture.0.lock().unwrap().trace.is_empty());
    let task = owner.task.lock().unwrap().take().unwrap();
    assert!(run(task).is_err());
    assert_eq!(owner.fixture.0.lock().unwrap().terminal, Some(false));
    assert_eq!(
        owner.fixture.0.lock().unwrap().trace,
        [
            "clock",
            "works",
            "run:one",
            "run:two",
            "events",
            "event:event-one"
        ]
    );
}
