use super::*;
use crate::http::application_revocation::{RevocationIdentityEffects, RevocationWatermark};
use std::{
    collections::VecDeque,
    future::{Future, ready},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const SUBJECT: &str = "fixture-subject";
const ID: &str = "00000000-0000-4000-8000-000000000007";
const NEW_ID: &str = "00000000-0000-4000-8000-000000000009";
const FIRST_NOW: i64 = 1_795_608_000_000;
const SECOND_NOW: i64 = FIRST_NOW + 1;
const MODEL_NOW: i64 = 1_795_610_096_789;
const DIGEST: [u8; 32] = [
    0xaf, 0x7f, 0xff, 0xdf, 0x8d, 0xad, 0x05, 0x2c, 0x68, 0xf1, 0x14, 0x6e, 0xe9, 0xd0, 0x21, 0x41,
    0x16, 0x3a, 0x9e, 0x0e, 0x82, 0xcd, 0x0c, 0x6c, 0x38, 0xa6, 0x47, 0xaf, 0x30, 0x5d, 0x29, 0xd7,
];

/// Construct one coherent attached source row.
fn customer(id: &str, generation: i64, ads_enabled: bool) -> SupporterAdmissionCustomer {
    SupporterAdmissionCustomer {
        ads_enabled,
        detached_at_millis: None,
        id: id.into(),
        runtime_projection_generation: generation,
        subject: Some(SUBJECT.into()),
    }
}

struct State {
    trace: Vec<String>,
    existing: Option<SupporterAdmissionCustomer>,
    revocations: VecDeque<Option<RevocationWatermark>>,
    begin_failure: bool,
    customer_failure: bool,
    commit_failure: bool,
    rollback_failure: bool,
    retirement_failure: bool,
    configured: bool,
    bad_insert: bool,
    created: Option<SupporterCustomerCreateBind>,
}

impl Default for State {
    /// Create one successful existing-customer admission fixture.
    fn default() -> Self {
        Self {
            trace: Vec::new(),
            existing: Some(customer(ID, 9_007_199_254_740_993, true)),
            revocations: [None, None].into(),
            begin_failure: false,
            customer_failure: false,
            commit_failure: false,
            rollback_failure: false,
            retirement_failure: false,
            configured: true,
            bad_insert: false,
            created: None,
        }
    }
}

#[derive(Clone)]
struct Fixture(Arc<Mutex<State>>);

impl Fixture {
    /// Wrap one closed synthetic transaction state.
    fn new(state: State) -> Self {
        Self(Arc::new(Mutex::new(state)))
    }

    /// Read the exact retained source trace.
    fn trace(&self) -> Vec<String> {
        self.0.lock().expect("fixture poisoned").trace.clone()
    }
}

impl RevocationIdentityEffects for Fixture {
    type Error = &'static str;

    /// Derive a fixed synthetic digest without reading a secret.
    fn subject_digest(&mut self, subject: &str) -> Result<Option<[u8; 32]>, Self::Error> {
        assert_eq!(subject, SUBJECT);
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("digest".into());
        Ok(state.configured.then_some(DIGEST))
    }
}

impl RevocationReadEffects for Fixture {
    /// Caller-transaction reads must never perform standalone cleanup.
    fn cleanup_expired(&mut self, _: i64) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected cleanup"))
    }

    /// Return the next locked revocation projection.
    fn read(
        &mut self,
        digest: [u8; 32],
        scope: RevocationScope,
    ) -> impl Future<Output = Result<Option<RevocationWatermark>, Self::Error>> + Send {
        assert_eq!(digest, DIGEST);
        assert_eq!(scope, RevocationScope::CallerTransaction { lock: true });
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("revocation".into());
        ready(Ok(state
            .revocations
            .pop_front()
            .expect("unexpected revocation read")))
    }
}

impl SupporterCustomerAdmissionTransaction for Fixture {
    type TransactionError = &'static str;

    /// Capture exact advisory SQL and signed lock keys.
    fn acquire_subject_lock(
        &mut self,
        sql: &'static str,
        first_key: i32,
        second_key: i32,
    ) -> impl Future<Output = Result<(), Self::TransactionError>> + Send {
        assert_eq!(sql, ACQUIRE_SUBJECT_AUTHORIZATION_LOCK);
        assert_eq!((first_key, second_key), (-1_350_565_921, -1_918_040_788));
        self.0
            .lock()
            .expect("fixture poisoned")
            .trace
            .push("lock".into());
        ready(Ok(()))
    }

    /// Return the two exact source clock samples in order.
    fn source_now_millis(&mut self) -> i64 {
        let mut state = self.0.lock().expect("fixture poisoned");
        let count = state.trace.iter().filter(|value| *value == "clock").count();
        state.trace.push("clock".into());
        // only the second source Date advances in this fixture
        if count == 0 { FIRST_NOW } else { SECOND_NOW }
    }

    /// Lock the current unique subject mapping.
    fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<SupporterAdmissionCustomer>, Self::TransactionError>>
    + Send
    + 'a {
        assert_eq!(sql, ACCOUNT_BILLING_CUSTOMER_LOCK_SQL);
        assert_eq!(subject, SUBJECT);
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("customer".into());
        ready(if state.customer_failure {
            Err("customer")
        } else {
            Ok(state.existing.take())
        })
    }

    /// Return a fixed source-compatible v4 UUID.
    fn random_uuid_v4(&mut self) -> String {
        self.0
            .lock()
            .expect("fixture poisoned")
            .trace
            .push("uuid".into());
        NEW_ID.into()
    }

    /// Return the model-managed timestamp after UUID allocation.
    fn model_timestamp_millis(&mut self) -> i64 {
        self.0
            .lock()
            .expect("fixture poisoned")
            .trace
            .push("model-clock".into());
        MODEL_NOW
    }

    /// Capture the exact prepared insert values and returned row.
    fn insert_customer(
        &mut self,
        sql: &'static str,
        bind: SupporterCustomerCreateBind,
    ) -> impl Future<Output = Result<SupporterAdmissionCustomer, Self::TransactionError>> + Send
    {
        assert_eq!(sql, SUPPORTER_CUSTOMER_INSERT_SQL);
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("insert".into());
        state.created = Some(bind);
        ready(Ok(customer(NEW_ID, 0, state.bad_insert)))
    }

    /// Capture the single transaction commit.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::TransactionError>> + Send {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("commit".into());
        ready(if state.commit_failure {
            Err("commit")
        } else {
            Ok(())
        })
    }

    /// Retire ambiguous commit state.
    fn discard_failed_commit(
        &mut self,
    ) -> impl Future<Output = Result<(), Self::TransactionError>> + Send {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("discard-commit".into());
        ready(if state.retirement_failure {
            Err("retirement")
        } else {
            Ok(())
        })
    }

    /// Roll back one precommit rejection.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::TransactionError>> + Send {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("rollback".into());
        ready(if state.rollback_failure {
            Err("rollback")
        } else {
            Ok(())
        })
    }

    /// Retire state after rollback uncertainty.
    fn discard_failed_rollback(
        &mut self,
    ) -> impl Future<Output = Result<(), Self::TransactionError>> + Send {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("discard-rollback".into());
        ready(if state.retirement_failure {
            Err("retirement")
        } else {
            Ok(())
        })
    }
}

impl SupporterCustomerAdmissionDatabase for Fixture {
    type Error = &'static str;
    type Transaction = Self;

    /// Start exactly one transaction without replay.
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

/// Poll one fixture future that never legitimately suspends.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("fixture future suspended"),
    }
}

/// Extract one expected error without requiring the private success type to implement Debug.
fn expected_error(
    result: Result<RuntimeCustomer, SupporterCustomerAdmissionError<&'static str>>,
) -> SupporterCustomerAdmissionError<&'static str> {
    match result {
        Ok(_) => panic!("expected admission failure"),
        Err(error) => error,
    }
}

#[test]
fn existing_customer_preserves_bigint_and_source_order() {
    let mut fixture = Fixture::new(State::default());
    let result = run(admit_supporter_customer(&mut fixture, SUBJECT, 1.5)).unwrap();
    assert_eq!(result.id, ID);
    assert_eq!(result.generation, 9_007_199_254_740_993);
    assert!(result.ads_enabled);
    assert_eq!(
        fixture.trace(),
        [
            "begin",
            "digest",
            "lock",
            "clock",
            "digest",
            "revocation",
            "customer",
            "clock",
            "digest",
            "revocation",
            "commit",
        ]
    );
}

#[test]
fn missing_customer_binds_defaults_once_before_second_revocation() {
    let mut fixture = Fixture::new(State {
        existing: None,
        ..State::default()
    });
    let result = run(admit_supporter_customer(&mut fixture, SUBJECT, 1.5)).unwrap();
    assert_eq!(result.id, NEW_ID);
    let state = fixture.0.lock().expect("fixture poisoned");
    assert_eq!(
        state.created,
        Some(SupporterCustomerCreateBind {
            ads_enabled: false,
            id: NEW_ID.into(),
            runtime_projection_generation: 0,
            subject: SUBJECT.into(),
            created_at_millis: MODEL_NOW,
            updated_at_millis: MODEL_NOW,
        })
    );
    assert_eq!(
        state.trace,
        [
            "begin",
            "digest",
            "lock",
            "clock",
            "digest",
            "revocation",
            "customer",
            "uuid",
            "model-clock",
            "insert",
            "clock",
            "digest",
            "revocation",
            "commit",
        ]
    );
}

#[test]
fn both_stale_token_guards_roll_back_before_success() {
    let revoked = RevocationWatermark {
        expires_at_ms: FIRST_NOW + 10_000,
        revoked_after_ms: FIRST_NOW,
    };
    let mut fixture = Fixture::new(State {
        revocations: [Some(revoked)].into(),
        ..State::default()
    });
    let error = expected_error(run(admit_supporter_customer(&mut fixture, SUBJECT, 1.5)));
    assert_eq!(
        error.failure,
        SupporterCustomerAdmissionFailure::Unauthorized
    );
    assert_eq!(
        error.terminal,
        SupporterCustomerTransactionTerminal::RolledBack
    );
    assert_eq!(
        fixture.trace(),
        [
            "begin",
            "digest",
            "lock",
            "clock",
            "digest",
            "revocation",
            "rollback"
        ]
    );

    let mut fixture = Fixture::new(State {
        existing: None,
        revocations: [None, Some(revoked)].into(),
        ..State::default()
    });
    let error = expected_error(run(admit_supporter_customer(&mut fixture, SUBJECT, 1.5)));
    assert_eq!(
        error.failure,
        SupporterCustomerAdmissionFailure::Unauthorized
    );
    assert!(
        fixture
            .trace()
            .ends_with(&["digest".into(), "revocation".into(), "rollback".into()])
    );
}

#[test]
fn incoherent_insert_result_rolls_back() {
    let mut fixture = Fixture::new(State {
        existing: None,
        bad_insert: true,
        ..State::default()
    });
    let error = expected_error(run(admit_supporter_customer(&mut fixture, SUBJECT, 1.5)));
    assert_eq!(
        error.failure,
        SupporterCustomerAdmissionFailure::IncoherentCustomer
    );
    assert_eq!(
        error.terminal,
        SupporterCustomerTransactionTerminal::RolledBack
    );
    assert!(
        fixture
            .trace()
            .ends_with(&["insert".into(), "rollback".into()])
    );
}

#[test]
fn failure_terminals_never_replay_or_blindly_rollback_commit() {
    let mut fixture = Fixture::new(State {
        commit_failure: true,
        retirement_failure: true,
        ..State::default()
    });
    let error = expected_error(run(admit_supporter_customer(&mut fixture, SUBJECT, 1.5)));
    assert_eq!(
        error.failure,
        SupporterCustomerAdmissionFailure::Commit("commit")
    );
    assert_eq!(
        error.terminal,
        SupporterCustomerTransactionTerminal::CommitUncertain {
            retirement_error: Some("retirement"),
        }
    );
    assert!(
        fixture
            .trace()
            .ends_with(&["commit".into(), "discard-commit".into()])
    );
    assert!(!fixture.trace().contains(&"rollback".into()));

    let mut fixture = Fixture::new(State {
        customer_failure: true,
        rollback_failure: true,
        retirement_failure: true,
        ..State::default()
    });
    let error = expected_error(run(admit_supporter_customer(&mut fixture, SUBJECT, 1.5)));
    assert_eq!(
        error.failure,
        SupporterCustomerAdmissionFailure::CustomerRead("customer")
    );
    assert_eq!(
        error.terminal,
        SupporterCustomerTransactionTerminal::RollbackUncertain {
            rollback_error: "rollback",
            retirement_error: Some("retirement"),
        }
    );
    assert!(
        fixture
            .trace()
            .ends_with(&["rollback".into(), "discard-rollback".into()])
    );
}

#[test]
fn begin_failure_is_retired_without_retry() {
    let mut fixture = Fixture::new(State {
        begin_failure: true,
        ..State::default()
    });
    let error = expected_error(run(admit_supporter_customer(&mut fixture, SUBJECT, 1.5)));
    assert_eq!(
        error.failure,
        SupporterCustomerAdmissionFailure::Begin("begin")
    );
    assert_eq!(
        error.terminal,
        SupporterCustomerTransactionTerminal::StartFailed {
            retirement_error: None,
        }
    );
    assert_eq!(fixture.trace(), ["begin", "discard-begin"]);
}

type AdmissionResult = Result<RuntimeCustomer, SupporterCustomerAdmissionError<&'static str>>;
type Task = Pin<Box<dyn Future<Output = AdmissionResult> + Send>>;
type TaskQueue = VecDeque<(Task, Arc<Mutex<Completion>>)>;

#[derive(Default)]
struct Completion {
    result: Option<AdmissionResult>,
    waker: Option<Waker>,
}

struct Receipt(Arc<Mutex<Completion>>);

impl Future for Receipt {
    type Output = AdmissionResult;

    /// Observe terminal evidence without owning or cancelling the task.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut completion = self.0.lock().expect("completion poisoned");
        // publish exactly one terminal to the one response observer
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

impl SupporterCustomerAdmissionTerminalSink<&'static str> for Sink {
    /// Retain terminal evidence before the observer is published.
    fn retain_terminal(&mut self, result: &AdmissionResult) {
        self.0
            .lock()
            .expect("terminal poisoned")
            .push(match result {
                Ok(customer) => format!("ok:{}", customer.id),
                Err(error) => format!("error:{:?}", error.terminal),
            });
    }
}

impl SupporterCustomerAdmissionTaskOwner for Owner {
    type Database = Fixture;
    type Receipt = Receipt;
    type TerminalSink = Sink;

    /// Clone the inert fixture capability.
    fn database(&self) -> Self::Database {
        self.fixture.clone()
    }

    /// Bind terminal evidence to the exact source subject.
    fn terminal_sink(&self, subject: &str) -> Self::TerminalSink {
        assert_eq!(subject, SUBJECT);
        Sink(Arc::clone(&self.terminals))
    }

    /// Retain task custody independently from the receipt.
    fn issue(&self, task: impl Future<Output = AdmissionResult> + Send + 'static) -> Self::Receipt {
        let completion = Arc::new(Mutex::new(Completion::default()));
        self.tasks
            .lock()
            .expect("tasks poisoned")
            .push_back((Box::pin(task), Arc::clone(&completion)));
        Receipt(completion)
    }
}

impl Owner {
    /// Drain all retained tasks and publish results after terminal sinks run.
    fn drain(&self) {
        // fixture work settles synchronously in one poll
        while let Some((mut task, completion)) =
            self.tasks.lock().expect("tasks poisoned").pop_front()
        {
            let Poll::Ready(result) = task.as_mut().poll(&mut Context::from_waker(Waker::noop()))
            else {
                panic!("admission task suspended");
            };
            let waker = {
                let mut target = completion.lock().expect("completion poisoned");
                target.result = Some(result);
                target.waker.take()
            };
            // wake only after result publication releases its lock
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
    let application = SupporterCustomerAdmissionApplication::new(owner.clone());
    let receipt = application.start(SUBJECT.into(), 1.5);
    drop(receipt);
    owner.drain();
    assert_eq!(
        *owner.terminals.lock().expect("terminal poisoned"),
        [format!("ok:{ID}")]
    );
    assert!(fixture.trace().ends_with(&["commit".into()]));
}

#[test]
fn dropped_observer_cannot_erase_commit_uncertainty() {
    let fixture = Fixture::new(State {
        commit_failure: true,
        retirement_failure: true,
        ..State::default()
    });
    let owner = Owner {
        fixture: fixture.clone(),
        tasks: Arc::default(),
        terminals: Arc::default(),
    };
    let application = SupporterCustomerAdmissionApplication::new(owner.clone());
    let receipt = application.start(SUBJECT.into(), 1.5);
    drop(receipt);
    owner.drain();
    let terminals = owner.terminals.lock().expect("terminal poisoned");
    assert_eq!(terminals.len(), 1);
    assert!(terminals[0].contains("CommitUncertain"));
    assert!(terminals[0].contains("retirement"));
    assert!(
        fixture
            .trace()
            .ends_with(&["commit".into(), "discard-commit".into()])
    );
}

#[test]
fn installed_statement_values_are_closed_and_typed() {
    println!(
        "SUPPORTER_ADMISSION_SQL\tlock\t{ACQUIRE_SUBJECT_AUTHORIZATION_LOCK}\t-1350565921,-1918040788"
    );
    assert_eq!(
        SUPPORTER_CUSTOMER_REVOCATION_LOCK_SQL,
        r#"SELECT "expiresAt", "revokedAfter"
FROM "AdminSessionRevocations" WHERE "subjectHash" = $1 FOR UPDATE;"#
    );
    println!(
        "SUPPORTER_ADMISSION_SQL\trevocation\tSELECT \"expiresAt\", \"revokedAfter\" FROM \"AdminSessionRevocations\" WHERE \"subjectHash\" = $1 FOR UPDATE;\taf7fffdf8dad052c68f1146ee9d02141163a9e0e82cd0c6c38a647af305d29d7"
    );
    println!("SUPPORTER_ADMISSION_SQL\tcustomer\t{ACCOUNT_BILLING_CUSTOMER_LOCK_SQL}\t{SUBJECT}");
    println!(
        "SUPPORTER_ADMISSION_SQL\tinsert\t{SUPPORTER_CUSTOMER_INSERT_SQL}\tfalse,{NEW_ID},0,{SUBJECT},{MODEL_NOW},{MODEL_NOW}"
    );
}
