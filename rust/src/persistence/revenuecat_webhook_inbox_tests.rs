use super::*;
use crate::persistence::supporter_reconcile_request::{
    SUPPORTER_RECONCILE_FIND_SQL, SUPPORTER_RECONCILE_INSERT_SQL, SUPPORTER_RECONCILE_LOCK_SQL,
    SupporterReconcileCreateBind, SupporterReconcileFindOrCreate, SupporterReconcileState,
    SupporterReconcileUpdate, SupporterReconcileWork,
};
use std::{
    collections::VecDeque,
    future::{Future, ready},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const EVENT_ID: &str = "fixture-event";
const FIRST_ID: &str = "00000000-0000-4000-8000-000000000007";
const SECOND_ID: &str = "00000000-0000-4000-8000-000000000009";
const HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// Build one parser-approved canonical customer identifier.
fn app_user_id(value: &str) -> ParsedRevenueCatAppUserId {
    ParsedRevenueCatAppUserId::from_parser_boundary(value).expect("valid fixture id")
}

/// Build one canonical parsed inbox projection.
fn envelope(ids: &[&str]) -> RevenueCatWebhookInboxEnvelope {
    RevenueCatWebhookInboxEnvelope::from_parser_boundary(
        Some("fixture-app".into()),
        ids.iter().map(|value| app_user_id(value)).collect(),
        SupporterEnvironment::Production,
        EVENT_ID.into(),
        1_795_608_000_000,
        "RENEWAL".into(),
    )
}

/// Build the verified body identity accepted by the route parser.
fn body_hash() -> RevenueCatWebhookBodyHash {
    RevenueCatWebhookBodyHash::from_sha256_hex(HASH).expect("valid fixture hash")
}

/// Build one coherent locked reconcile-work row for the known customer.
fn work() -> SupporterReconcileWork {
    SupporterReconcileWork {
        customer_id: SECOND_ID.into(),
        environment: SupporterEnvironment::Production,
        error_code: None,
        lease_expires_at_millis: None,
        next_attempt_at_millis: 10,
        provider_project_key: REVENUECAT_PROVIDER_PROJECT_KEY.into(),
        requested_at_millis: None,
        requested_generation: 9_007_199_254_740_993,
        state: SupporterReconcileState::Idle,
    }
}

#[derive(Clone, Copy)]
enum EventOutcome {
    Found,
    Inserted,
    Conflict,
}

struct State {
    trace: Vec<String>,
    clocks: VecDeque<i64>,
    model_clocks: VecDeque<i64>,
    event_outcome: EventOutcome,
    existing_hash: String,
    recovery: Option<Result<Option<RevenueCatWebhookExistingEvent>, &'static str>>,
    customers: VecDeque<Result<Option<RevenueCatWebhookKnownCustomer>, &'static str>>,
    work: Option<SupporterReconcileWork>,
    event_bind: Option<RevenueCatWebhookEventCreateBind>,
    target: Option<RevenueCatWebhookTargetCreateBind>,
    begin_failure: bool,
    event_failure: bool,
    support_failure: bool,
    target_failure: bool,
    commit_failure: bool,
    rollback_failure: bool,
    retirement_failure: bool,
}

impl Default for State {
    /// Create one successful nonzero-target insert fixture.
    fn default() -> Self {
        Self {
            trace: Vec::new(),
            clocks: [100, 200, 300, 400].into(),
            model_clocks: [500, 600].into(),
            event_outcome: EventOutcome::Inserted,
            existing_hash: HASH.into(),
            recovery: None,
            customers: [
                Ok(None),
                Ok(Some(RevenueCatWebhookKnownCustomer {
                    customer_id: SECOND_ID.into(),
                })),
            ]
            .into(),
            work: Some(work()),
            event_bind: None,
            target: None,
            begin_failure: false,
            event_failure: false,
            support_failure: false,
            target_failure: false,
            commit_failure: false,
            rollback_failure: false,
            retirement_failure: false,
        }
    }
}

#[derive(Clone)]
struct Fixture(Arc<Mutex<State>>);

impl Fixture {
    /// Wrap one shared inert transaction state.
    fn new(state: State) -> Self {
        Self(Arc::new(Mutex::new(state)))
    }

    /// Read the exact ordered source-effect trace.
    fn trace(&self) -> Vec<String> {
        self.0.lock().expect("fixture poisoned").trace.clone()
    }

    /// Read the captured event defaults.
    fn event_bind(&self) -> RevenueCatWebhookEventCreateBind {
        self.0
            .lock()
            .expect("fixture poisoned")
            .event_bind
            .clone()
            .expect("missing event bind")
    }

    /// Read the captured target insert.
    fn target(&self) -> RevenueCatWebhookTargetCreateBind {
        self.0
            .lock()
            .expect("fixture poisoned")
            .target
            .clone()
            .expect("missing target")
    }
}

impl SupporterReconcileRequestTransaction for Fixture {
    type Error = &'static str;

    /// Capture the accepted same-transaction reconcile create boundary.
    fn find_or_create(
        &mut self,
        find_sql: &'static str,
        insert_sql: &'static str,
        bind: SupporterReconcileCreateBind,
    ) -> impl Future<Output = Result<SupporterReconcileFindOrCreate<Self::Error>, Self::Error>> + Send
    {
        assert_eq!(find_sql, SUPPORTER_RECONCILE_FIND_SQL);
        assert_eq!(insert_sql, SUPPORTER_RECONCILE_INSERT_SQL);
        assert_eq!(bind.customer_id, SECOND_ID);
        assert_eq!(bind.next_attempt_at_millis, 200);
        assert_eq!(bind.provider_project_key, REVENUECAT_PROVIDER_PROJECT_KEY);
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("work-find-or-create".into());
        ready(if state.support_failure {
            Err("reconcile-find")
        } else {
            Ok(SupporterReconcileFindOrCreate::Found)
        })
    }

    /// Reject unconfigured reconcile unique-race recovery.
    fn read_after_key_conflict<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a SupporterReconcileScope,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        ready(Err("unexpected reconcile recovery"))
    }

    /// Return the configured exact reconcile-work row.
    fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        scope: &'a SupporterReconcileScope,
    ) -> impl Future<Output = Result<Option<SupporterReconcileWork>, Self::Error>> + Send + 'a {
        assert_eq!(sql, SUPPORTER_RECONCILE_LOCK_SQL);
        assert_eq!(scope.customer_id, SECOND_ID);
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("work-lock".into());
        ready(Ok(state.work.take()))
    }

    /// Return explicit source dates in original evaluation order.
    fn source_now_millis(&mut self) -> i64 {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("clock".into());
        state.clocks.pop_front().expect("unexpected source clock")
    }

    /// Return the next model-managed timestamp.
    fn model_timestamp_millis(&mut self) -> i64 {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("model-clock".into());
        state
            .model_clocks
            .pop_front()
            .expect("unexpected model clock")
    }

    /// Capture the accepted reconcile dirty-field update.
    fn update_work(
        &mut self,
        _: SupporterReconcileUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0
            .lock()
            .expect("fixture poisoned")
            .trace
            .push("work-update".into());
        ready(Ok(()))
    }

    /// Capture exactly one commit attempt.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("commit".into());
        ready(if state.commit_failure {
            Err("commit")
        } else {
            Ok(())
        })
    }

    /// Retire ambiguous commit state.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("discard-commit".into());
        ready(if state.retirement_failure {
            Err("retirement")
        } else {
            Ok(())
        })
    }

    /// Capture exactly one rollback attempt.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("rollback".into());
        ready(if state.rollback_failure {
            Err("rollback")
        } else {
            Ok(())
        })
    }

    /// Retire state after rollback uncertainty.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("discard-rollback".into());
        ready(if state.retirement_failure {
            Err("retirement")
        } else {
            Ok(())
        })
    }
}

impl RevenueCatWebhookInboxTransaction for Fixture {
    /// Capture exact event statements and source defaults.
    fn find_or_create_event(
        &mut self,
        find_sql: &'static str,
        insert_sql: &'static str,
        scope: &RevenueCatWebhookEventScope,
        bind: RevenueCatWebhookEventCreateBind,
    ) -> impl Future<Output = Result<RevenueCatWebhookEventFindOrCreate<Self::Error>, Self::Error>> + Send
    {
        assert_eq!(find_sql, REVENUECAT_WEBHOOK_EVENT_FIND_SQL);
        assert_eq!(scope.event_id, EVENT_ID);
        assert_eq!(scope.provider_project_key, REVENUECAT_PROVIDER_PROJECT_KEY);
        assert_eq!(
            insert_sql,
            if bind.processed_at_millis.is_some() {
                REVENUECAT_WEBHOOK_TERMINAL_EVENT_INSERT_SQL
            } else {
                REVENUECAT_WEBHOOK_EVENT_INSERT_SQL
            }
        );
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("event-find-or-create".into());
        state.event_bind = Some(bind);
        let outcome = state.event_outcome;
        let existing_hash = state.existing_hash.clone();
        ready(if state.event_failure {
            Err("event")
        } else {
            Ok(match outcome {
                EventOutcome::Found => {
                    RevenueCatWebhookEventFindOrCreate::Found(RevenueCatWebhookExistingEvent {
                        body_hash: existing_hash,
                    })
                }
                EventOutcome::Inserted => RevenueCatWebhookEventFindOrCreate::Inserted,
                EventOutcome::Conflict => RevenueCatWebhookEventFindOrCreate::KeyConflict("unique"),
            })
        })
    }

    /// Return the configured event unique-race recovery row.
    fn read_event_after_key_conflict<'a>(
        &'a mut self,
        sql: &'static str,
        scope: &'a RevenueCatWebhookEventScope,
    ) -> impl Future<Output = Result<Option<RevenueCatWebhookExistingEvent>, Self::Error>> + Send + 'a
    {
        assert_eq!(sql, REVENUECAT_WEBHOOK_EVENT_FIND_SQL);
        assert_eq!(scope.event_id, EVENT_ID);
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("event-recovery".into());
        ready(state.recovery.take().expect("unexpected event recovery"))
    }

    /// Return the next configured customer lookup result in sorted order.
    fn find_customer<'a>(
        &'a mut self,
        sql: &'static str,
        app_user_id: &'a ParsedRevenueCatAppUserId,
    ) -> impl Future<Output = Result<Option<RevenueCatWebhookKnownCustomer>, Self::Error>> + Send + 'a
    {
        assert_eq!(sql, REVENUECAT_WEBHOOK_CUSTOMER_FIND_SQL);
        let mut state = self.0.lock().expect("fixture poisoned");
        state
            .trace
            .push(format!("customer:{}", app_user_id.as_str()));
        ready(
            state
                .customers
                .pop_front()
                .expect("unexpected customer read"),
        )
    }

    /// Capture one exact target row after generation allocation.
    fn insert_target(
        &mut self,
        sql: &'static str,
        bind: RevenueCatWebhookTargetCreateBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(sql, REVENUECAT_WEBHOOK_TARGET_INSERT_SQL);
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("target".into());
        state.target = Some(bind);
        ready(if state.target_failure {
            Err("target")
        } else {
            Ok(())
        })
    }
}

impl RevenueCatWebhookInboxDatabase for Fixture {
    type Error = &'static str;
    type Transaction = Self;

    /// Begin exactly one managed transaction.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("begin".into());
        ready(if state.begin_failure {
            Err("begin")
        } else {
            Ok(self.clone())
        })
    }

    /// Retire failed-begin state exactly once.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("discard-begin".into());
        ready(if state.retirement_failure {
            Err("retirement")
        } else {
            Ok(())
        })
    }
}

/// Poll one inert fixture future to its synchronous terminal.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let Poll::Ready(output) = future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("fixture future suspended");
    };
    output
}

#[test]
fn created_event_orders_customers_and_reuses_the_same_reconcile_transaction() {
    let mut fixture = Fixture::new(State::default());
    let input = envelope(&[SECOND_ID, FIRST_ID, SECOND_ID]);
    let result = run(ingest_revenuecat_webhook(
        &mut fixture,
        &input,
        &body_hash(),
    ));
    assert_eq!(
        result,
        Ok(RevenueCatWebhookInboxIngested {
            duplicate: false,
            event_id: EVENT_ID.into(),
        })
    );
    assert_eq!(
        fixture.trace(),
        [
            "begin",
            "clock",
            "event-find-or-create",
            &format!("customer:{FIRST_ID}"),
            &format!("customer:{SECOND_ID}"),
            "clock",
            "work-find-or-create",
            "work-lock",
            "clock",
            "clock",
            "model-clock",
            "work-update",
            "model-clock",
            "target",
            "commit",
        ]
    );
    assert_eq!(
        fixture.target(),
        RevenueCatWebhookTargetCreateBind {
            customer_id: SECOND_ID.into(),
            environment: SupporterEnvironment::Production,
            event_id: EVENT_ID.into(),
            provider_project_key: REVENUECAT_PROVIDER_PROJECT_KEY.into(),
            required_generation: "9007199254740994".into(),
            status: RevenueCatWebhookEventStatus::Pending,
            created_at_millis: 600,
            updated_at_millis: 600,
        }
    );
}

#[test]
fn zero_target_event_samples_two_source_dates_and_is_terminal() {
    let mut fixture = Fixture::new(State::default());
    let input = envelope(&[]);
    assert!(
        run(ingest_revenuecat_webhook(
            &mut fixture,
            &input,
            &body_hash()
        ))
        .is_ok()
    );
    let bind = fixture.event_bind();
    assert_eq!(bind.next_attempt_at_millis, 100);
    assert_eq!(bind.processed_at_millis, Some(200));
    assert_eq!(bind.status, RevenueCatWebhookEventStatus::Succeeded);
    assert_eq!(
        fixture.trace(),
        ["begin", "clock", "clock", "event-find-or-create", "commit"]
    );
}

#[test]
fn exact_duplicate_commits_before_any_customer_lookup() {
    let mut fixture = Fixture::new(State {
        event_outcome: EventOutcome::Found,
        ..State::default()
    });
    let result = run(ingest_revenuecat_webhook(
        &mut fixture,
        &envelope(&[FIRST_ID]),
        &body_hash(),
    ));
    assert!(result.expect("duplicate").duplicate);
    assert_eq!(
        fixture.trace(),
        ["begin", "clock", "event-find-or-create", "commit"]
    );
}

#[test]
fn body_collision_rolls_back_before_any_customer_lookup() {
    let mut fixture = Fixture::new(State {
        event_outcome: EventOutcome::Found,
        existing_hash: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
        ..State::default()
    });
    let error = run(ingest_revenuecat_webhook(
        &mut fixture,
        &envelope(&[FIRST_ID]),
        &body_hash(),
    ))
    .expect_err("collision");
    assert_eq!(
        error,
        RevenueCatWebhookInboxError {
            failure: RevenueCatWebhookInboxFailure::BodyHashCollision,
            terminal: RevenueCatWebhookInboxTerminal::RolledBack,
        }
    );
    assert_eq!(
        fixture.trace(),
        ["begin", "clock", "event-find-or-create", "rollback"]
    );
}

#[test]
fn composite_unique_conflict_recovers_to_duplicate_in_the_caller_transaction() {
    let mut fixture = Fixture::new(State {
        event_outcome: EventOutcome::Conflict,
        recovery: Some(Ok(Some(RevenueCatWebhookExistingEvent {
            body_hash: HASH.into(),
        }))),
        ..State::default()
    });
    assert!(
        run(ingest_revenuecat_webhook(
            &mut fixture,
            &envelope(&[FIRST_ID]),
            &body_hash()
        ))
        .expect("recovered")
        .duplicate
    );
    assert_eq!(
        fixture.trace(),
        [
            "begin",
            "clock",
            "event-find-or-create",
            "event-recovery",
            "commit"
        ]
    );
}

#[test]
fn absent_conflict_recovery_preserves_the_original_unique_error() {
    let mut fixture = Fixture::new(State {
        event_outcome: EventOutcome::Conflict,
        recovery: Some(Ok(None)),
        ..State::default()
    });
    let error = run(ingest_revenuecat_webhook(
        &mut fixture,
        &envelope(&[]),
        &body_hash(),
    ))
    .expect_err("missing recovery");
    assert_eq!(
        error.failure,
        RevenueCatWebhookInboxFailure::EventFindOrCreate("unique")
    );
    assert_eq!(error.terminal, RevenueCatWebhookInboxTerminal::RolledBack);
}

#[test]
fn conflict_recovery_driver_error_is_not_reclassified() {
    let mut fixture = Fixture::new(State {
        event_outcome: EventOutcome::Conflict,
        recovery: Some(Err("recovery")),
        ..State::default()
    });
    let error = run(ingest_revenuecat_webhook(
        &mut fixture,
        &envelope(&[]),
        &body_hash(),
    ))
    .expect_err("recovery");
    assert_eq!(
        error.failure,
        RevenueCatWebhookInboxFailure::EventConflictRecovery("recovery")
    );
}

#[test]
fn event_driver_failure_rolls_back_once() {
    let mut fixture = Fixture::new(State {
        event_failure: true,
        ..State::default()
    });
    let error = run(ingest_revenuecat_webhook(
        &mut fixture,
        &envelope(&[]),
        &body_hash(),
    ))
    .expect_err("event");
    assert_eq!(
        error.failure,
        RevenueCatWebhookInboxFailure::EventFindOrCreate("event")
    );
    assert!(fixture.trace().ends_with(&["rollback".into()]));
}

#[test]
fn customer_driver_failure_prevents_reconcile_and_target_work() {
    let mut fixture = Fixture::new(State {
        customers: [Err("customer")].into(),
        ..State::default()
    });
    let error = run(ingest_revenuecat_webhook(
        &mut fixture,
        &envelope(&[FIRST_ID]),
        &body_hash(),
    ))
    .expect_err("customer");
    assert_eq!(
        error.failure,
        RevenueCatWebhookInboxFailure::CustomerRead("customer")
    );
    assert!(!fixture.trace().contains(&"work-find-or-create".into()));
}

#[test]
fn accepted_reconcile_failure_rolls_back_the_outer_transaction() {
    let mut fixture = Fixture::new(State {
        customers: [Ok(Some(RevenueCatWebhookKnownCustomer {
            customer_id: SECOND_ID.into(),
        }))]
        .into(),
        support_failure: true,
        ..State::default()
    });
    let error = run(ingest_revenuecat_webhook(
        &mut fixture,
        &envelope(&[SECOND_ID]),
        &body_hash(),
    ))
    .expect_err("reconcile");
    assert_eq!(
        error.failure,
        RevenueCatWebhookInboxFailure::Reconcile(SupporterReconcileRequestFailure::FindOrCreate(
            "reconcile-find"
        ))
    );
    assert!(!fixture.trace().contains(&"target".into()));
}

#[test]
fn target_failure_rolls_back_after_generation_allocation() {
    let mut fixture = Fixture::new(State {
        customers: [Ok(Some(RevenueCatWebhookKnownCustomer {
            customer_id: SECOND_ID.into(),
        }))]
        .into(),
        target_failure: true,
        ..State::default()
    });
    let error = run(ingest_revenuecat_webhook(
        &mut fixture,
        &envelope(&[SECOND_ID]),
        &body_hash(),
    ))
    .expect_err("target");
    assert_eq!(
        error.failure,
        RevenueCatWebhookInboxFailure::TargetInsert("target")
    );
    assert!(
        fixture
            .trace()
            .ends_with(&["target".into(), "rollback".into()])
    );
}

#[test]
fn failed_begin_is_retired_without_transaction_work() {
    let mut fixture = Fixture::new(State {
        begin_failure: true,
        ..State::default()
    });
    let error = run(ingest_revenuecat_webhook(
        &mut fixture,
        &envelope(&[]),
        &body_hash(),
    ))
    .expect_err("begin");
    assert_eq!(
        error,
        RevenueCatWebhookInboxError {
            failure: RevenueCatWebhookInboxFailure::Begin("begin"),
            terminal: RevenueCatWebhookInboxTerminal::StartFailed {
                retirement_error: None,
            },
        }
    );
    assert_eq!(fixture.trace(), ["begin", "discard-begin"]);
}

#[test]
fn rollback_failure_is_retired_and_preserves_both_errors() {
    let mut fixture = Fixture::new(State {
        event_failure: true,
        rollback_failure: true,
        retirement_failure: true,
        ..State::default()
    });
    let error = run(ingest_revenuecat_webhook(
        &mut fixture,
        &envelope(&[]),
        &body_hash(),
    ))
    .expect_err("rollback uncertainty");
    assert_eq!(
        error.terminal,
        RevenueCatWebhookInboxTerminal::RollbackUncertain {
            rollback_error: "rollback",
            retirement_error: Some("retirement"),
        }
    );
}

#[test]
fn commit_failure_is_ambiguous_and_never_rolled_back() {
    let mut fixture = Fixture::new(State {
        commit_failure: true,
        ..State::default()
    });
    let error = run(ingest_revenuecat_webhook(
        &mut fixture,
        &envelope(&[]),
        &body_hash(),
    ))
    .expect_err("commit uncertainty");
    assert_eq!(
        error,
        RevenueCatWebhookInboxError {
            failure: RevenueCatWebhookInboxFailure::Commit("commit"),
            terminal: RevenueCatWebhookInboxTerminal::CommitUncertain {
                retirement_error: None,
            },
        }
    );
    assert!(!fixture.trace().contains(&"rollback".into()));
}

type InboxResult =
    Result<RevenueCatWebhookInboxIngested, RevenueCatWebhookInboxError<&'static str>>;
type Task = Pin<Box<dyn Future<Output = InboxResult> + Send>>;
type TaskQueue = VecDeque<(Task, Arc<Mutex<Completion>>)>;

#[derive(Default)]
struct Completion {
    result: Option<InboxResult>,
    waker: Option<Waker>,
}

struct Receipt(Arc<Mutex<Completion>>);

impl Future for Receipt {
    type Output = InboxResult;

    /// Observe completion without owning the retained task.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut completion = self.0.lock().expect("completion poisoned");
        if let Some(result) = completion.result.take() {
            return Poll::Ready(result);
        }
        completion.waker = Some(context.waker().clone());
        Poll::Pending
    }
}

#[derive(Clone)]
struct Owner {
    fixture: Fixture,
    tasks: Arc<Mutex<TaskQueue>>,
    terminals: Arc<Mutex<Vec<String>>>,
}

struct Sink(Arc<Mutex<Vec<String>>>);

impl RevenueCatWebhookInboxTerminalSink<&'static str> for Sink {
    /// Retain terminal evidence before response publication.
    fn retain_terminal(&mut self, result: &InboxResult) {
        self.0
            .lock()
            .expect("terminal poisoned")
            .push(match result {
                Ok(ingested) => format!("ok:{}", ingested.event_id),
                Err(error) => format!("error:{:?}", error.terminal),
            });
    }
}

impl RevenueCatWebhookInboxTaskOwner for Owner {
    type Database = Fixture;
    type Receipt = Receipt;
    type TerminalSink = Sink;

    /// Clone the inert database capability.
    fn database(&self) -> Self::Database {
        self.fixture.clone()
    }

    /// Bind terminal retention to the exact event identifier.
    fn terminal_sink(&self, event_id: &str) -> Self::TerminalSink {
        assert_eq!(event_id, EVENT_ID);
        Sink(Arc::clone(&self.terminals))
    }

    /// Retain task custody independently from the observer.
    fn issue(&self, task: impl Future<Output = InboxResult> + Send + 'static) -> Self::Receipt {
        let completion = Arc::new(Mutex::new(Completion::default()));
        self.tasks
            .lock()
            .expect("tasks poisoned")
            .push_back((Box::pin(task), Arc::clone(&completion)));
        Receipt(completion)
    }
}

impl Owner {
    /// Drain every retained fixture task after observer disposal.
    fn drain(&self) {
        while let Some((mut task, completion)) =
            self.tasks.lock().expect("tasks poisoned").pop_front()
        {
            let Poll::Ready(result) = task.as_mut().poll(&mut Context::from_waker(Waker::noop()))
            else {
                panic!("inbox task suspended");
            };
            let waker = {
                let mut target = completion.lock().expect("completion poisoned");
                target.result = Some(result);
                target.waker.take()
            };
            if let Some(waker) = waker {
                waker.wake();
            }
        }
    }
}

#[test]
fn dropped_observer_cannot_cancel_terminal_custody() {
    let fixture = Fixture::new(State::default());
    let owner = Owner {
        fixture: fixture.clone(),
        tasks: Arc::default(),
        terminals: Arc::default(),
    };
    let receipt = start_revenuecat_webhook_ingest(&owner, envelope(&[]), body_hash());
    drop(receipt);
    owner.drain();
    assert_eq!(
        *owner.terminals.lock().expect("terminal poisoned"),
        ["ok:fixture-event"]
    );
    assert!(fixture.trace().ends_with(&["commit".into()]));
}

#[test]
fn installed_statement_values_are_closed_and_typed() {
    println!(
        "REVENUECAT_WEBHOOK_INBOX_SQL\tevent-find\t{REVENUECAT_WEBHOOK_EVENT_FIND_SQL}\t{EVENT_ID},{REVENUECAT_PROVIDER_PROJECT_KEY}"
    );
    println!(
        "REVENUECAT_WEBHOOK_INBOX_SQL\tevent-insert\t{REVENUECAT_WEBHOOK_EVENT_INSERT_SQL}\tfixture-app,0,{HASH},production,{EVENT_ID},1795608000000,RENEWAL,100,{REVENUECAT_PROVIDER_PROJECT_KEY},pending,700,700"
    );
    println!(
        "REVENUECAT_WEBHOOK_INBOX_SQL\tevent-terminal-insert\t{REVENUECAT_WEBHOOK_TERMINAL_EVENT_INSERT_SQL}\tfixture-app,0,{HASH},production,{EVENT_ID},1795608000000,RENEWAL,100,200,{REVENUECAT_PROVIDER_PROJECT_KEY},succeeded,700,700"
    );
    println!(
        "REVENUECAT_WEBHOOK_INBOX_SQL\tcustomer-find\t{REVENUECAT_WEBHOOK_CUSTOMER_FIND_SQL}\t{SECOND_ID}"
    );
    println!(
        "REVENUECAT_WEBHOOK_INBOX_SQL\ttarget-insert\t{REVENUECAT_WEBHOOK_TARGET_INSERT_SQL}\t{SECOND_ID},production,{EVENT_ID},{REVENUECAT_PROVIDER_PROJECT_KEY},9007199254740994,pending,600,600"
    );
}
