use super::*;
use std::{
    future::ready,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const CUSTOMER: &str = "00000000-0000-4000-8000-000000000007";
const TOKEN: &str = "00000000-0000-4000-8000-000000000009";
const GENERATION: i64 = 9_007_199_254_740_993;

/// Poll the closed fixture operation.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected suspension"),
    }
}

/// Construct the admitted scope.
fn key() -> ReconcileLeaseKey {
    ReconcileLeaseKey {
        customer_id: CUSTOMER.into(),
        environment: SupporterEnvironment::Production,
        provider_project_key: "project".into(),
    }
}

/// Construct one pending generation in exact bigint range.
fn row() -> ReconcileLeaseRow {
    ReconcileLeaseRow {
        attempt_count: 5,
        claimed_generation: 0,
        completed_generation: GENERATION - 1,
        requested_generation: GENERATION,
        lease_expires_at_ms: None,
        lease_token: None,
        started_at_ms: None,
        state: "pending".into(),
    }
}

#[derive(Default)]
struct State {
    trace: Vec<&'static str>,
    row: Option<ReconcileLeaseRow>,
    now: i64,
    updates: Vec<LeaseUpdate>,
    fail_binds: Vec<LeaseBind>,
    fail_commit: bool,
    fail_rollback: bool,
    fail_update: bool,
    fail_provider: bool,
    fail_projection: bool,
    fail_failure: bool,
    stale: bool,
}
type Shared = Arc<Mutex<State>>;
#[derive(Default, Clone)]
struct Store(Shared);
struct Tx(Shared);

impl ReconcileLeaseTransaction for Tx {
    type Error = &'static str;
    // lock only the exact composite scope
    fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        observed: &'a ReconcileLeaseKey,
    ) -> impl Future<Output = Result<Option<ReconcileLeaseRow>, Self::Error>> + Send {
        assert_eq!(sql, LOCK_WORK_SQL);
        assert_eq!(*observed, key());
        let mut state = self.0.lock().unwrap();
        state.trace.push("lock");
        ready(Ok(state.row.clone()))
    }
    // sample after lock settlement
    fn now_millis(&mut self) -> i64 {
        let mut state = self.0.lock().unwrap();
        state.trace.push("clock");
        state.now
    }
    // source token generation is after the guard
    fn random_uuid_v4(&mut self) -> Result<String, Self::Error> {
        self.0.lock().unwrap().trace.push("uuid");
        Ok(TOKEN.into())
    }
    // model clock distinct from now
    fn model_timestamp_millis(&mut self) -> i64 {
        self.0.lock().unwrap().trace.push("model");
        123
    }
    // retain exact typed bind sequence
    fn update_work(
        &mut self,
        update: LeaseUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().unwrap();
        state.trace.push("update");
        state.updates.push(update);
        ready(if state.fail_update {
            Err("update")
        } else {
            Ok(())
        })
    }
    // settle commit once
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().unwrap();
        state.trace.push("commit");
        ready(if state.fail_commit {
            Err("commit")
        } else {
            Ok(())
        })
    }
    // retire ambiguous transaction
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0.lock().unwrap().trace.push("retire-commit");
        ready(Ok(()))
    }
    // roll back callback rejection
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().unwrap();
        state.trace.push("rollback");
        ready(if state.fail_rollback {
            Err("rollback")
        } else {
            Ok(())
        })
    }
    // retire failed rollback state
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0.lock().unwrap().trace.push("retire-rollback");
        ready(Ok(()))
    }
}

impl ReconcileLeaseStore for Store {
    type Error = &'static str;
    type Transaction = Tx;
    // open one retained source transaction
    fn begin_lease(&mut self) -> impl Future<Output = Result<Tx, Self::Error>> + Send {
        self.0.lock().unwrap().trace.push("begin");
        ready(Ok(Tx(self.0.clone())))
    }
    // retry source Date.now sampled independently
    fn failure_now_millis(&mut self) -> i64 {
        self.0.lock().unwrap().trace.push("failure-clock");
        1000
    }
    // sample bulk model timestamp
    fn failure_model_timestamp_millis(&mut self) -> i64 {
        self.0.lock().unwrap().trace.push("failure-model");
        123
    }
    // standalone update retains exact fence and fixed result
    fn fail_work(
        &mut self,
        sql: &'static str,
        binds: Vec<LeaseBind>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(sql, FAIL_WORK_SQL);
        let mut state = self.0.lock().unwrap();
        state.trace.push("failure-update");
        state.fail_binds = binds;
        ready(if state.fail_failure {
            Err("failure")
        } else {
            Ok(())
        })
    }
}
impl ReconcileRunStore for Store {
    type Subscriptions = Vec<u8>;
    // provider receives scope environment, not project override
    fn list_subscriptions<'a>(
        &'a mut self,
        customer: &'a str,
        environment: SupporterEnvironment,
    ) -> impl Future<Output = Result<Vec<u8>, Self::Error>> + Send {
        assert_eq!(customer, CUSTOMER);
        assert_eq!(environment, SupporterEnvironment::Production);
        let mut state = self.0.lock().unwrap();
        state.trace.push("provider");
        ready(if state.fail_provider {
            Err("provider")
        } else {
            Ok(vec![1])
        })
    }
    // commit receives exact lease and synthetic snapshot
    fn commit_projection<'a>(
        &'a mut self,
        observed: &'a ReconcileLeaseKey,
        lease: &'a ReconcileLease,
        subscriptions: Vec<u8>,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(*observed, key());
        assert_eq!(lease.generation, GENERATION);
        assert_eq!(lease.lease_token, TOKEN);
        assert_eq!(subscriptions, [1]);
        let mut state = self.0.lock().unwrap();
        state.trace.push("projection");
        ready(if state.fail_projection {
            Err("projection")
        } else {
            Ok(!state.stale)
        })
    }
}

/// Create a fixture with one claimable row.
fn ready_store() -> Store {
    let store = Store::default();
    store.0.lock().unwrap().row = Some(row());
    store
}

#[test]
fn guard_clock_after_lock_and_no_provider_on_unclaimed() {
    for selected in [
        None,
        Some(ReconcileLeaseRow {
            completed_generation: GENERATION,
            ..row()
        }),
        Some(ReconcileLeaseRow {
            state: "running".into(),
            lease_expires_at_ms: Some(1),
            ..row()
        }),
    ] {
        let mut store = Store::default();
        store.0.lock().unwrap().row = selected;
        assert!(!run(run_supporter_reconcile(&mut store, &key())).unwrap());
        assert_eq!(
            store.0.lock().unwrap().trace,
            ["begin", "lock", "clock", "commit"]
        );
    }
}

#[test]
fn claim_exact_generation_and_clock_with_expiry_equality() {
    let mut store = ready_store();
    {
        let mut state = store.0.lock().unwrap();
        state.row = Some(ReconcileLeaseRow {
            state: "running".into(),
            lease_expires_at_ms: Some(0),
            claimed_generation: GENERATION,
            started_at_ms: Some(0),
            ..row()
        });
    }
    let lease = run(claim_supporter_reconcile(&mut store, &key()))
        .unwrap()
        .unwrap();
    assert_eq!(
        lease,
        ReconcileLease {
            generation: GENERATION,
            lease_token: TOKEN.into()
        }
    );
    let state = store.0.lock().unwrap();
    assert_eq!(
        state.trace,
        [
            "begin", "lock", "clock", "uuid", "model", "update", "commit"
        ]
    );
    assert_eq!(
        state.updates[0].binds,
        [
            LeaseBind::Integer(6),
            LeaseBind::DateMillis(60000),
            LeaseBind::Text(TOKEN.into()),
            LeaseBind::DateMillis(123),
            LeaseBind::Text(CUSTOMER.into()),
            LeaseBind::Text("production".into()),
            LeaseBind::Text("project".into()),
        ]
    );
}

#[test]
fn claim_failure_retirement_before_external_effects() {
    let mut store = ready_store();
    {
        let mut state = store.0.lock().unwrap();
        state.fail_update = true;
        state.fail_rollback = true;
    }
    assert_eq!(
        run(run_supporter_reconcile(&mut store, &key())),
        Err(ReconcileRunError::Claim(LeaseClaimError::Callback {
            cause: LeaseCallbackError::Update("update"),
            rollback: LeaseRollback::Failed {
                error: "rollback",
                retirement: Ok(())
            }
        }))
    );
    assert_eq!(
        &store.0.lock().unwrap().trace[5..],
        ["update", "rollback", "retire-rollback"]
    );
    let mut store = ready_store();
    store.0.lock().unwrap().fail_commit = true;
    assert_eq!(
        run(run_supporter_reconcile(&mut store, &key())),
        Err(ReconcileRunError::Claim(LeaseClaimError::Commit {
            error: "commit",
            retirement: Ok(())
        }))
    );
    assert_eq!(
        &store.0.lock().unwrap().trace[6..],
        ["commit", "retire-commit"]
    );
}

#[test]
fn run_stale_commit_does_not_fail_and_provider_error_records_fence() {
    let mut store = ready_store();
    store.0.lock().unwrap().stale = true;
    assert!(!run(run_supporter_reconcile(&mut store, &key())).unwrap());
    assert_eq!(
        &store.0.lock().unwrap().trace[7..],
        ["provider", "projection"]
    );
    let mut store = ready_store();
    store.0.lock().unwrap().fail_provider = true;
    assert_eq!(
        run(run_supporter_reconcile(&mut store, &key())),
        Err(ReconcileRunError::Run(ReconcileRunCause::Provider(
            "provider"
        )))
    );
    let state = store.0.lock().unwrap();
    assert_eq!(
        &state.trace[7..],
        [
            "provider",
            "failure-clock",
            "failure-model",
            "failure-update"
        ]
    );
    assert_eq!(
        state.fail_binds,
        [
            LeaseBind::Text("provider_unavailable".into()),
            LeaseBind::Null,
            LeaseBind::Null,
            LeaseBind::DateMillis(31000),
            LeaseBind::Text("failed".into()),
            LeaseBind::DateMillis(123),
            LeaseBind::Text(CUSTOMER.into()),
            LeaseBind::Text("production".into()),
            LeaseBind::Text(TOKEN.into()),
            LeaseBind::Text("project".into()),
        ]
    );
}

#[test]
fn failure_rejection_supersedes_projection_error_without_losing_evidence() {
    let mut store = ready_store();
    {
        let mut state = store.0.lock().unwrap();
        state.fail_projection = true;
        state.fail_failure = true;
    }
    assert_eq!(
        run(run_supporter_reconcile(&mut store, &key())),
        Err(ReconcileRunError::Failure {
            cause: ReconcileRunCause::Commit("projection"),
            failure: LeaseFailureError::Update("failure")
        })
    );
    assert_eq!(
        &store.0.lock().unwrap().trace[7..],
        [
            "provider",
            "projection",
            "failure-clock",
            "failure-model",
            "failure-update"
        ]
    );
}

type Outcome = Result<bool, ReconcileRunError<&'static str>>;
type Held = std::pin::Pin<Box<dyn Future<Output = Outcome> + Send>>;
struct Sink(Shared);
impl ReconcileRunTerminal<&'static str> for Sink {
    // preserve the successful terminal before any observer release
    fn retain_terminal(&mut self, result: &Outcome) {
        assert_eq!(result, &Ok(true));
        self.0.lock().unwrap().trace.push("terminal");
    }
}
#[derive(Default)]
struct Owner {
    store: Store,
    held: Mutex<Option<Held>>,
}
impl ReconcileRunTaskOwner for Owner {
    type Store = Store;
    type Terminal = Sink;
    type Receipt = std::future::Pending<Outcome>;
    // obtain the retained store
    fn store(&self) -> Store {
        self.store.clone()
    }
    // reserve terminal evidence independently
    fn terminal(&self, observed: &ReconcileLeaseKey) -> Sink {
        assert_eq!(*observed, key());
        Sink(self.store.0.clone())
    }
    // store the operation independently of the receipt
    fn issue(&self, operation: impl Future<Output = Outcome> + Send + 'static) -> Self::Receipt {
        assert!(
            self.held
                .lock()
                .unwrap()
                .replace(Box::pin(operation))
                .is_none()
        );
        std::future::pending()
    }
}
#[test]
fn dropped_run_observer_keeps_claim_provider_and_terminal() {
    let owner = Owner::default();
    owner.store.0.lock().unwrap().row = Some(row());
    {
        let _receipt = start_supporter_reconcile_run(&owner, key());
    }
    assert!(owner.store.0.lock().unwrap().trace.is_empty());
    assert_eq!(run(owner.held.lock().unwrap().take().unwrap()), Ok(true));
    assert_eq!(
        &owner.store.0.lock().unwrap().trace[6..],
        ["commit", "provider", "projection", "terminal"]
    );
}

/// Render a fixture typed bind as the JSON scalar used by the oracle checker.
fn render_bind(value: &LeaseBind) -> String {
    match value {
        LeaseBind::Integer(value) | LeaseBind::DateMillis(value) => value.to_string(),
        LeaseBind::Bigint(value) => format!("{:?}", value.to_string()),
        LeaseBind::Text(value) => format!("{value:?}"),
        LeaseBind::Null => "null".into(),
    }
}

/// Emit exact SQL and typed logical binds from the actual lease owner.
fn emit(label: &str, sql: &str, values: &[LeaseBind]) {
    let binds = values.iter().map(render_bind).collect::<Vec<_>>().join(",");
    println!("SUPPORTER_LEASE_SQL\t{label}\t{sql:?}\t[{binds}]");
}
#[test]
fn installed_lease_statements() {
    for (label, selected) in [
        ("pending", row()),
        (
            "expired",
            ReconcileLeaseRow {
                state: "running".into(),
                lease_expires_at_ms: Some(0),
                claimed_generation: GENERATION,
                started_at_ms: Some(0),
                ..row()
            },
        ),
    ] {
        let mut store = Store::default();
        store.0.lock().unwrap().row = Some(selected);
        run(claim_supporter_reconcile(&mut store, &key()))
            .unwrap()
            .unwrap();
        emit(
            &format!("{label}:lock"),
            LOCK_WORK_SQL,
            &[
                LeaseBind::Text(CUSTOMER.into()),
                LeaseBind::Text("production".into()),
                LeaseBind::Text("project".into()),
            ],
        );
        let state = store.0.lock().unwrap();
        let update = &state.updates[0];
        emit(&format!("{label}:update"), &update.sql, &update.binds);
    }
    let mut store = Store::default();
    run(fail_supporter_reconcile(
        &mut store,
        &key(),
        &ReconcileLease {
            generation: GENERATION,
            lease_token: TOKEN.into(),
        },
    ))
    .unwrap();
    emit(
        "failure:failure",
        FAIL_WORK_SQL,
        &store.0.lock().unwrap().fail_binds,
    );
}
