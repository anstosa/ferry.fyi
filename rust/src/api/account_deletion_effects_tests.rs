//! Actual route adapter custody without a physical runtime or account effect.

use super::*;
use crate::persistence::account_deletion_service::{
    AccountIdentityDeletion,
    tests::{Fixture, State},
};
use std::{
    collections::VecDeque,
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const SUBJECT: &str = "fixture-subject";
type ResultValue = DeletionResult<Owner>;
type Task = Pin<Box<dyn Future<Output = ()> + Send>>;
type ResultCell = Arc<Mutex<Option<ResultValue>>>;

struct Receipt(ResultCell);

impl Future for Receipt {
    type Output = ResultValue;

    /// Observe only a terminal value from the independently retained task.
    fn poll(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        self.0
            .lock()
            .unwrap()
            .take()
            .map_or(Poll::Pending, Poll::Ready)
    }
}

/// Retain classified terminal evidence separately from any response receipt.
#[derive(Debug, Eq, PartialEq)]
struct TerminalRecord {
    identity: AccountIdentityDeletion,
    committed: bool,
    commit_unknown: bool,
    rollback_failed: bool,
    retirement_failed: bool,
}

struct TerminalSink(Arc<Mutex<Vec<TerminalRecord>>>);

impl AccountDeletionTerminalSink<&'static str, &'static str> for TerminalSink {
    /// Publish exact terminal facts independently of whether the observer still exists.
    fn retain_terminal(&mut self, result: &ResultValue) {
        let record = match result {
            Ok(complete) => TerminalRecord {
                identity: complete.identity,
                committed: true,
                commit_unknown: false,
                rollback_failed: false,
                retirement_failed: false,
            },
            Err(error) => TerminalRecord {
                identity: error.identity,
                committed: false,
                commit_unknown: matches!(error.failure, AccountDeletionFailure::Commit(_)),
                rollback_failed: error.rollback_failure.is_some(),
                retirement_failed: error.retirement_failure.is_some(),
            },
        };
        self.0.lock().unwrap().push(record);
    }
}

struct Owner {
    fixture: Fixture,
    tasks: Mutex<VecDeque<Task>>,
    terminals: Arc<Mutex<Vec<TerminalRecord>>>,
}

impl AccountDeletionTaskOwner for Owner {
    type Database = Fixture;
    type Identity = Fixture;
    type Receipt = Receipt;
    type TerminalSink = TerminalSink;

    /// Bind the terminal sink to this closed synthetic request scope.
    fn terminal_sink(&self, subject: &str, _mode: AccountDeletionMode) -> Self::TerminalSink {
        assert_eq!(subject, SUBJECT);
        TerminalSink(self.terminals.clone())
    }

    /// Retain the actual synthetic transaction owner.
    fn database(&self) -> Self::Database {
        self.fixture.clone()
    }

    /// Retain the actual synthetic identity owner.
    fn identity(&self) -> Self::Identity {
        self.fixture.clone()
    }

    /// Use the source default token lifetime.
    fn configured_lifetime_seconds(&self) -> Option<String> {
        None
    }

    /// Retain actual work before returning any observer, even one subsequently dropped.
    fn issue(
        &self,
        operation: impl Future<Output = ResultValue> + Send + 'static,
    ) -> Self::Receipt {
        let cell = Arc::new(Mutex::new(None));
        let publish = cell.clone();
        self.tasks.lock().unwrap().push_back(Box::pin(async move {
            let result = operation.await;
            *publish.lock().unwrap() = Some(result);
        }));
        Receipt(cell)
    }
}

/// Drive only the closed fixture's retained task until its terminal.
fn drain(owner: &Owner) {
    let mut task = owner
        .tasks
        .lock()
        .unwrap()
        .pop_front()
        .expect("retained deletion");
    // the synthetic source has only a bounded number of pending cleanup polls
    for _ in 0..8 {
        if task
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_ready()
        {
            return;
        }
    }
    panic!("owned deletion fixture remained pending")
}

/// A dropped route observer does not cancel the already-admitted deletion task.
#[test]
fn dropped_user_observer_retains_transaction() {
    let fixture = Fixture::new(State::default());
    let service = AccountDeletionApplication::new(Owner {
        fixture: fixture.clone(),
        tasks: Mutex::new(VecDeque::new()),
        terminals: Arc::new(Mutex::new(Vec::new())),
    });
    let observer = service.delete_account(SUBJECT, true);
    drop(observer);
    drain(&service.owner);
    let state = fixture.0.lock().unwrap();
    assert!(state.trace.iter().any(|value| value == "delete-auth0"));
    assert_eq!(state.trace.last().unwrap(), "commit");
    assert_eq!(
        *service.owner.terminals.lock().unwrap(),
        [TerminalRecord {
            identity: AccountIdentityDeletion::Complete,
            committed: true,
            commit_unknown: false,
            rollback_failed: false,
            retirement_failed: false,
        }]
    );
}

/// Map actual billing acknowledgement refusal through the existing bounded user route effect.
#[test]
fn billing_acknowledgement_maps_without_identity_effect() {
    let fixture = Fixture::new(State::default());
    fixture.0.lock().unwrap().billing_blocked = true;
    let service = AccountDeletionApplication::new(Owner {
        fixture: fixture.clone(),
        tasks: Mutex::new(VecDeque::new()),
        terminals: Arc::new(Mutex::new(Vec::new())),
    });
    let mut observer = pin!(service.delete_account(SUBJECT, false));
    assert!(
        observer
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    drain(&service.owner);
    assert_eq!(
        observer
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(UserDeleteEffectOutcome::ContinuingBillingAcknowledgementRequired)
    );
    let state = fixture.0.lock().unwrap();
    assert!(!state.trace.iter().any(|value| value == "delete-auth0"));
    assert_eq!(state.trace.last().unwrap(), "rollback");
}

/// A lost HTTP observer cannot erase ambiguous commit or identity terminal evidence.
#[test]
fn dropped_observer_retains_commit_and_identity_uncertainty() {
    // test both source external identity failure and commit ambiguity after identity success
    for commit_failure in [true, false] {
        let fixture = Fixture::new(State::default());
        {
            let mut state = fixture.0.lock().unwrap();
            state.commit_failure = commit_failure;
            state.identity_failure = !commit_failure;
            state.rollback_failure = !commit_failure;
            state.retirement_failure = true;
        }
        let service = AccountDeletionApplication::new(Owner {
            fixture,
            tasks: Mutex::new(VecDeque::new()),
            terminals: Arc::new(Mutex::new(Vec::new())),
        });
        let observer = service.delete_account(SUBJECT, true);
        drop(observer);
        drain(&service.owner);
        assert_eq!(
            *service.owner.terminals.lock().unwrap(),
            [TerminalRecord {
                identity: if commit_failure {
                    AccountIdentityDeletion::Complete
                } else {
                    AccountIdentityDeletion::AttemptedUnconfirmed
                },
                committed: false,
                commit_unknown: commit_failure,
                rollback_failed: !commit_failure,
                retirement_failed: true,
            }]
        );
    }
}
