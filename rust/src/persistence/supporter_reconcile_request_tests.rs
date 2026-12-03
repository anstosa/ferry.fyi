use super::*;
use std::{
    collections::VecDeque,
    future::{Future, ready},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const CUSTOMER_ID: &str = "00000000-0000-4000-8000-000000000007";
const PROVIDER_KEY: &str = "fixture-project";

/// Build the exact synthetic composite request scope.
fn scope() -> SupporterReconcileScope {
    SupporterReconcileScope {
        customer_id: CUSTOMER_ID.into(),
        environment: SupporterEnvironment::Production,
        provider_project_key: PROVIDER_KEY.into(),
    }
}

/// Build one coherent locked work row.
fn work() -> SupporterReconcileWork {
    SupporterReconcileWork {
        customer_id: CUSTOMER_ID.into(),
        environment: SupporterEnvironment::Production,
        error_code: Some("old-error".into()),
        lease_expires_at_millis: None,
        next_attempt_at_millis: 10,
        provider_project_key: PROVIDER_KEY.into(),
        requested_at_millis: None,
        requested_generation: 9_007_199_254_740_993,
        state: SupporterReconcileState::Idle,
    }
}

struct State {
    trace: Vec<String>,
    clocks: VecDeque<i64>,
    model_clock: i64,
    work: Option<SupporterReconcileWork>,
    update: Option<SupporterReconcileUpdate>,
    find_failure: bool,
    inserted: bool,
    key_conflict: bool,
    conflict_recovery: Option<Result<bool, &'static str>>,
    read_failure: bool,
    update_failure: bool,
    begin_failure: bool,
    commit_failure: bool,
    rollback_failure: bool,
    retirement_failure: bool,
}

impl Default for State {
    /// Create one successful idle-row request fixture.
    fn default() -> Self {
        Self {
            trace: Vec::new(),
            clocks: [100, 200, 300].into(),
            model_clock: 400,
            work: Some(work()),
            update: None,
            find_failure: false,
            inserted: false,
            key_conflict: false,
            conflict_recovery: None,
            read_failure: false,
            update_failure: false,
            begin_failure: false,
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

    /// Read the complete source-effect trace.
    fn trace(&self) -> Vec<String> {
        self.0.lock().expect("fixture poisoned").trace.clone()
    }

    /// Take the one captured dirty-field update.
    fn update(&self) -> SupporterReconcileUpdate {
        self.0
            .lock()
            .expect("fixture poisoned")
            .update
            .clone()
            .expect("missing update")
    }
}

impl SupporterReconcileRequestTransaction for Fixture {
    type Error = &'static str;

    /// Capture exact find/create statements and source defaults.
    fn find_or_create(
        &mut self,
        find_sql: &'static str,
        insert_sql: &'static str,
        bind: SupporterReconcileCreateBind,
    ) -> impl Future<Output = Result<SupporterReconcileFindOrCreate<Self::Error>, Self::Error>> + Send
    {
        assert_eq!(find_sql, SUPPORTER_RECONCILE_FIND_SQL);
        assert_eq!(insert_sql, SUPPORTER_RECONCILE_INSERT_SQL);
        assert_eq!(
            bind,
            SupporterReconcileCreateBind {
                customer_id: CUSTOMER_ID.into(),
                environment: SupporterEnvironment::Production,
                next_attempt_at_millis: 100,
                provider_project_key: PROVIDER_KEY.into(),
            }
        );
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("find-or-create".into());
        // preserve a non-unique source operation failure
        ready(if state.find_failure {
            Err("find-or-create")
        // expose the unique race for coordinator-owned recovery
        } else if state.key_conflict {
            Ok(SupporterReconcileFindOrCreate::KeyConflict("unique"))
        // preserve a completed source insertion outcome
        } else if state.inserted {
            Ok(SupporterReconcileFindOrCreate::Inserted)
        } else {
            Ok(SupporterReconcileFindOrCreate::Found)
        })
    }

    /// Repeat the unlocked composite read only after a unique race.
    fn read_after_key_conflict<'a>(
        &'a mut self,
        sql: &'static str,
        requested_scope: &'a SupporterReconcileScope,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        assert_eq!(sql, SUPPORTER_RECONCILE_FIND_SQL);
        assert_eq!(requested_scope, &scope());
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("conflict-recovery".into());
        ready(
            state
                .conflict_recovery
                .take()
                .expect("unexpected conflict recovery"),
        )
    }

    /// Return the configured exact locked composite row.
    fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        requested_scope: &'a SupporterReconcileScope,
    ) -> impl Future<Output = Result<Option<SupporterReconcileWork>, Self::Error>> + Send + 'a {
        assert_eq!(sql, SUPPORTER_RECONCILE_LOCK_SQL);
        assert_eq!(requested_scope, &scope());
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("lock".into());
        ready(if state.read_failure {
            Err("read")
        } else {
            Ok(state.work.take())
        })
    }

    /// Return explicit source dates in call order.
    fn source_now_millis(&mut self) -> i64 {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("clock".into());
        state.clocks.pop_front().expect("unexpected source clock")
    }

    /// Return the distinct model-managed update timestamp.
    fn model_timestamp_millis(&mut self) -> i64 {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("model-clock".into());
        state.model_clock
    }

    /// Capture one exact dynamic update without retry.
    fn update_work(
        &mut self,
        update: SupporterReconcileUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("update".into());
        state.update = Some(update);
        ready(if state.update_failure {
            Err("update")
        } else {
            Ok(())
        })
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

    /// Capture one rollback attempt.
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

impl SupporterReconcileRequestDatabase for Fixture {
    type Error = &'static str;
    type Transaction = Self;

    /// Begin once without a retry policy.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("begin".into());
        ready(if state.begin_failure {
            Err("begin")
        } else {
            Ok(self.clone())
        })
    }

    /// Retire failed-begin state once.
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

/// Poll one fixture future to its synchronous terminal.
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
fn caller_transaction_increments_exact_bigint_and_preserves_dirty_order() {
    let mut fixture = Fixture::new(State::default());
    let result = run(request_supporter_reconcile_in_transaction(
        &mut fixture,
        &scope(),
    ));
    assert_eq!(result, Ok("9007199254740994".into()));
    assert_eq!(
        fixture.trace(),
        [
            "clock",
            "find-or-create",
            "lock",
            "clock",
            "clock",
            "model-clock",
            "update"
        ]
    );
    let update = fixture.update();
    assert_eq!(
        update.sql,
        "UPDATE \"SupporterReconcileWorks\" SET \"errorCode\"=$1,\"nextAttemptAt\"=$2,\"requestedAt\"=$3,\"requestedGeneration\"=$4,\"state\"=$5,\"updatedAt\"=$6 WHERE \"customerId\" = $7 AND \"environment\" = $8 AND \"providerProjectKey\" = $9"
    );
    assert_eq!(
        update.binds,
        [
            SupporterReconcileBind::NullableText(None),
            SupporterReconcileBind::TimestampMillis(200),
            SupporterReconcileBind::TimestampMillis(300),
            SupporterReconcileBind::BigInt(9_007_199_254_740_994),
            SupporterReconcileBind::Text("pending".into()),
            SupporterReconcileBind::TimestampMillis(400),
            SupporterReconcileBind::Text(CUSTOMER_ID.into()),
            SupporterReconcileBind::Text("production".into()),
            SupporterReconcileBind::Text(PROVIDER_KEY.into()),
        ]
    );
}

#[test]
fn active_lease_samples_guard_clock_and_omits_equal_fields() {
    let mut locked = work();
    locked.error_code = None;
    locked.state = SupporterReconcileState::Running;
    locked.lease_expires_at_millis = Some(201);
    locked.next_attempt_at_millis = 300;
    locked.requested_at_millis = Some(400);
    let mut fixture = Fixture::new(State {
        clocks: [100, 200, 300, 400].into(),
        work: Some(locked),
        ..State::default()
    });
    assert_eq!(
        run(request_supporter_reconcile_in_transaction(
            &mut fixture,
            &scope()
        )),
        Ok("9007199254740994".into())
    );
    let update = fixture.update();
    assert_eq!(
        update.sql,
        "UPDATE \"SupporterReconcileWorks\" SET \"requestedGeneration\"=$1,\"updatedAt\"=$2 WHERE \"customerId\" = $3 AND \"environment\" = $4 AND \"providerProjectKey\" = $5"
    );
    assert_eq!(
        fixture
            .trace()
            .iter()
            .filter(|effect| effect.as_str() == "clock")
            .count(),
        4
    );
}

#[test]
fn missing_lease_short_circuits_guard_clock() {
    let mut locked = work();
    locked.state = SupporterReconcileState::Running;
    locked.lease_expires_at_millis = None;
    let mut fixture = Fixture::new(State {
        work: Some(locked),
        ..State::default()
    });
    assert!(
        run(request_supporter_reconcile_in_transaction(
            &mut fixture,
            &scope()
        ))
        .is_ok()
    );
    assert_eq!(
        fixture
            .trace()
            .iter()
            .filter(|effect| effect.as_str() == "clock")
            .count(),
        3
    );
    assert!(
        fixture
            .update()
            .binds
            .contains(&SupporterReconcileBind::Text("pending".into()))
    );
}

#[test]
fn equal_lease_expiry_is_not_active() {
    let mut locked = work();
    locked.state = SupporterReconcileState::Running;
    locked.lease_expires_at_millis = Some(200);
    let mut fixture = Fixture::new(State {
        clocks: [100, 200, 300, 400].into(),
        work: Some(locked),
        ..State::default()
    });
    assert!(
        run(request_supporter_reconcile_in_transaction(
            &mut fixture,
            &scope()
        ))
        .is_ok()
    );
    assert!(
        fixture
            .update()
            .binds
            .contains(&SupporterReconcileBind::Text("pending".into()))
    );
}

#[test]
fn caller_transaction_keeps_terminal_ownership() {
    let mut fixture = Fixture::new(State {
        read_failure: true,
        ..State::default()
    });
    assert_eq!(
        run(request_supporter_reconcile_in_transaction(
            &mut fixture,
            &scope()
        )),
        Err(SupporterReconcileRequestFailure::WorkRead("read"))
    );
    assert_eq!(fixture.trace(), ["clock", "find-or-create", "lock"]);
}

#[test]
fn unique_conflict_recovery_precedes_the_locked_read() {
    let mut fixture = Fixture::new(State {
        key_conflict: true,
        conflict_recovery: Some(Ok(true)),
        ..State::default()
    });
    assert_eq!(
        run(request_supporter_reconcile_in_transaction(
            &mut fixture,
            &scope()
        )),
        Ok("9007199254740994".into())
    );
    assert_eq!(
        &fixture.trace()[..4],
        ["clock", "find-or-create", "conflict-recovery", "lock"]
    );
}

#[test]
fn inserted_outcome_advances_directly_to_the_locked_read() {
    let mut fixture = Fixture::new(State {
        inserted: true,
        ..State::default()
    });
    assert!(
        run(request_supporter_reconcile_in_transaction(
            &mut fixture,
            &scope()
        ))
        .is_ok()
    );
    assert_eq!(&fixture.trace()[..3], ["clock", "find-or-create", "lock"]);
}

#[test]
fn missing_conflict_recovery_preserves_the_original_unique_error() {
    let mut missing = Fixture::new(State {
        key_conflict: true,
        conflict_recovery: Some(Ok(false)),
        work: None,
        ..State::default()
    });
    assert_eq!(
        run(request_supporter_reconcile_in_transaction(
            &mut missing,
            &scope()
        )),
        Err(SupporterReconcileRequestFailure::FindOrCreate("unique"))
    );
    assert_eq!(
        missing.trace(),
        ["clock", "find-or-create", "conflict-recovery"]
    );
    let mut failed = Fixture::new(State {
        key_conflict: true,
        conflict_recovery: Some(Err("recovery")),
        ..State::default()
    });
    assert_eq!(
        run(request_supporter_reconcile_in_transaction(
            &mut failed,
            &scope()
        )),
        Err(SupporterReconcileRequestFailure::ConflictRecovery(
            "recovery"
        ))
    );
    assert!(!failed.trace().contains(&"lock".into()));
}

#[test]
fn managed_failure_rolls_back_once_without_retry() {
    let mut fixture = Fixture::new(State {
        update_failure: true,
        ..State::default()
    });
    let error = run(request_supporter_reconcile(&mut fixture, &scope())).expect_err("failure");
    assert_eq!(
        error,
        SupporterReconcileRequestError {
            failure: SupporterReconcileRequestFailure::Update("update"),
            terminal: SupporterReconcileRequestTerminal::RolledBack,
        }
    );
    assert!(
        fixture
            .trace()
            .ends_with(&["update".into(), "rollback".into()])
    );
    assert_eq!(
        fixture
            .trace()
            .iter()
            .filter(|effect| effect.as_str() == "begin")
            .count(),
        1
    );
}

#[test]
fn rollback_and_commit_uncertainty_are_retained_without_replay() {
    let mut rollback_fixture = Fixture::new(State {
        update_failure: true,
        rollback_failure: true,
        retirement_failure: true,
        ..State::default()
    });
    let rollback = run(request_supporter_reconcile(&mut rollback_fixture, &scope()))
        .expect_err("rollback uncertainty");
    assert_eq!(
        rollback.terminal,
        SupporterReconcileRequestTerminal::RollbackUncertain {
            rollback_error: "rollback",
            retirement_error: Some("retirement"),
        }
    );
    let mut commit_fixture = Fixture::new(State {
        commit_failure: true,
        retirement_failure: true,
        ..State::default()
    });
    let commit = run(request_supporter_reconcile(&mut commit_fixture, &scope()))
        .expect_err("commit uncertainty");
    assert_eq!(
        commit.terminal,
        SupporterReconcileRequestTerminal::CommitUncertain {
            retirement_error: Some("retirement"),
        }
    );
    assert!(
        commit_fixture
            .trace()
            .ends_with(&["commit".into(), "discard-commit".into()])
    );
    assert!(!commit_fixture.trace().contains(&"rollback".into()));
}

#[test]
fn begin_failure_is_retired_without_retry() {
    let mut fixture = Fixture::new(State {
        begin_failure: true,
        ..State::default()
    });
    let error = run(request_supporter_reconcile(&mut fixture, &scope())).expect_err("begin");
    assert_eq!(
        error,
        SupporterReconcileRequestError {
            failure: SupporterReconcileRequestFailure::Begin("begin"),
            terminal: SupporterReconcileRequestTerminal::StartFailed {
                retirement_error: None,
            },
        }
    );
    assert_eq!(fixture.trace(), ["begin", "discard-begin"]);
}

#[test]
fn overflow_and_incoherent_rows_fail_before_update() {
    let mut overflow = work();
    overflow.requested_generation = i64::MAX;
    let mut overflow_fixture = Fixture::new(State {
        work: Some(overflow),
        ..State::default()
    });
    assert_eq!(
        run(request_supporter_reconcile_in_transaction(
            &mut overflow_fixture,
            &scope()
        )),
        Err(SupporterReconcileRequestFailure::GenerationOverflow)
    );
    assert!(!overflow_fixture.trace().contains(&"update".into()));
    let mut wrong = work();
    wrong.provider_project_key = "wrong".into();
    let mut wrong_fixture = Fixture::new(State {
        work: Some(wrong),
        ..State::default()
    });
    assert_eq!(
        run(request_supporter_reconcile_in_transaction(
            &mut wrong_fixture,
            &scope()
        )),
        Err(SupporterReconcileRequestFailure::IncoherentWork)
    );
}

type RequestResult = Result<String, SupporterReconcileRequestError<&'static str>>;
type Task = Pin<Box<dyn Future<Output = RequestResult> + Send>>;
type TaskQueue = VecDeque<(Task, Arc<Mutex<Completion>>)>;

#[derive(Default)]
struct Completion {
    result: Option<RequestResult>,
    waker: Option<Waker>,
}

struct Receipt(Arc<Mutex<Completion>>);

impl Future for Receipt {
    type Output = RequestResult;

    /// Observe completion without owning the retained task.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut completion = self.0.lock().expect("completion poisoned");
        // publish one retained terminal to its observer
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

impl SupporterReconcileRequestTerminalSink<&'static str> for Sink {
    /// Retain terminal evidence before response publication.
    fn retain_terminal(&mut self, result: &RequestResult) {
        self.0
            .lock()
            .expect("terminal poisoned")
            .push(match result {
                Ok(generation) => format!("ok:{generation}"),
                Err(error) => format!("error:{:?}", error.terminal),
            });
    }
}

impl SupporterReconcileRequestTaskOwner for Owner {
    type Database = Fixture;
    type Receipt = Receipt;
    type TerminalSink = Sink;

    /// Clone the inert database capability.
    fn database(&self) -> Self::Database {
        self.fixture.clone()
    }

    /// Bind terminal evidence to the exact source scope.
    fn terminal_sink(&self, requested_scope: &SupporterReconcileScope) -> Self::TerminalSink {
        assert_eq!(requested_scope, &scope());
        Sink(Arc::clone(&self.terminals))
    }

    /// Retain task custody independently from the receipt.
    fn issue(&self, task: impl Future<Output = RequestResult> + Send + 'static) -> Self::Receipt {
        let completion = Arc::new(Mutex::new(Completion::default()));
        self.tasks
            .lock()
            .expect("tasks poisoned")
            .push_back((Box::pin(task), Arc::clone(&completion)));
        Receipt(completion)
    }
}

impl Owner {
    /// Drain retained fixture tasks after any observer drop.
    fn drain(&self) {
        // every inert fixture task settles in one poll
        while let Some((mut task, completion)) =
            self.tasks.lock().expect("tasks poisoned").pop_front()
        {
            let Poll::Ready(result) = task.as_mut().poll(&mut Context::from_waker(Waker::noop()))
            else {
                panic!("request task suspended");
            };
            let waker = {
                let mut target = completion.lock().expect("completion poisoned");
                target.result = Some(result);
                target.waker.take()
            };
            // wake only after publishing the response result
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
    let receipt = start_supporter_reconcile_request(&owner, scope());
    drop(receipt);
    owner.drain();
    assert_eq!(
        *owner.terminals.lock().expect("terminal poisoned"),
        ["ok:9007199254740994"]
    );
    assert!(fixture.trace().ends_with(&["commit".into()]));
}

#[test]
fn installed_statement_values_are_closed_and_typed() {
    println!(
        "SUPPORTER_RECONCILE_REQUEST_SQL\tfind\t{SUPPORTER_RECONCILE_FIND_SQL}\t{CUSTOMER_ID},production,{PROVIDER_KEY}"
    );
    println!(
        "SUPPORTER_RECONCILE_REQUEST_SQL\tinsert\t{SUPPORTER_RECONCILE_INSERT_SQL}\t0,0,0,{CUSTOMER_ID},production,100,{PROVIDER_KEY},0,idle,500,500"
    );
    println!(
        "SUPPORTER_RECONCILE_REQUEST_SQL\tlock\t{SUPPORTER_RECONCILE_LOCK_SQL}\t{CUSTOMER_ID},production,{PROVIDER_KEY}"
    );
    let mut fixture = Fixture::new(State::default());
    assert!(
        run(request_supporter_reconcile_in_transaction(
            &mut fixture,
            &scope()
        ))
        .is_ok()
    );
    let update = fixture.update();
    println!(
        "SUPPORTER_RECONCILE_REQUEST_SQL\tupdate\t{}\tnull,200,300,9007199254740994,pending,400,{CUSTOMER_ID},production,{PROVIDER_KEY}",
        update.sql
    );
}
