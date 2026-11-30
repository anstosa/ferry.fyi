use super::*;
use crate::persistence::supporter_runtime_read::{
    AuthorityJson, AuthorityPolicy, RuntimeEntitlement, RuntimeSubscription, ScopedRead,
    SupporterRuntimeRead,
};
use crate::persistence::supporter_status_application::{BadgeProfile, LatestEntitlement};
use std::{
    future::ready,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

/// Poll the inert test owner.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture suspended"),
    }
}

#[derive(Default)]
struct State {
    trace: Vec<&'static str>,
    ads: bool,
    generation: i64,
    missing: bool,
    fail_commit: bool,
    fail_update: bool,
    fail_rollback: bool,
    fail_after_commit: bool,
    admissions: usize,
    binds: Vec<PreferenceUpdate>,
}
type Shared = Arc<Mutex<State>>;

#[derive(Clone, Default)]
struct Transport(Shared);

/// Retain the one fixture customer state.
fn customer(state: &State) -> RuntimeCustomer {
    RuntimeCustomer {
        id: "id".into(),
        ads_enabled: state.ads,
        generation: state.generation,
    }
}

impl SupporterRuntimeRead for Transport {
    type Error = &'static str;
    // private status uses its existing admission port
    fn customer<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send {
        ready(Err("unexpected compact customer"))
    }
    // fixture has no authorized runtime scopes
    fn authority_policy(
        &mut self,
        _: &'static str,
        _: &'static str,
    ) -> impl Future<Output = Result<Option<AuthorityPolicy>, Self::Error>> + Send {
        self.0.lock().unwrap().trace.push("policy");
        ready(Ok(None))
    }
    // missing policy does not sample sandbox setting
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        panic!("unexpected switch")
    }
    // missing policy does not query allowlist
    fn sandbox_allowlist<'a>(
        &'a mut self,
        _: &'static str,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Err("unexpected allowlist"))
    }
    // missing policy does not parse JSON
    fn parse_serialized_authority(&mut self, _: &str) -> Option<AuthorityJson> {
        panic!("unexpected parse")
    }
    // preserve status projection clock timing
    fn now_millis(&mut self) -> i64 {
        self.0.lock().unwrap().trace.push("clock");
        0
    }
    // missing scope skips entitlement query
    fn entitlements(
        &mut self,
        _: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeEntitlement>, Self::Error>> + Send {
        ready(Err("unexpected entitlements"))
    }
    // missing scope skips subscription query
    fn subscriptions(
        &mut self,
        _: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeSubscription>, Self::Error>> + Send {
        ready(Err("unexpected subscriptions"))
    }
}

impl SupporterStatusRead for Transport {
    // distinguish first and second admissions through shared state
    fn admitted_customer<'a>(
        &'a mut self,
        subject: &'a str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<RuntimeCustomer, CustomerAdmissionError<Self::Error>>> + Send
    {
        assert_eq!(subject, "subject");
        assert_eq!(issued_at_seconds, 1.5);
        let mut state = self.0.lock().unwrap();
        state.trace.push("admit");
        state.admissions += 1;
        ready(if state.admissions == 2 && state.fail_after_commit {
            Err(CustomerAdmissionError::Unauthorized)
        } else {
            Ok(customer(&state))
        })
    }
    // latest entitlement remains a separate source query
    fn last_entitlement<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<LatestEntitlement>, Self::Error>> + Send {
        self.0.lock().unwrap().trace.push("last");
        ready(Ok(None))
    }
    // profile lookup remains separate
    fn badge_profile<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<BadgeProfile>, Self::Error>> + Send {
        self.0.lock().unwrap().trace.push("profile");
        ready(Ok(None))
    }
    // checkout switches are sampled after status reads
    fn checkout_switch(&mut self, _: &'static str) -> Option<String> {
        self.0.lock().unwrap().trace.push("checkout");
        None
    }
}

struct Tx(Shared);
impl SupporterPreferenceTransaction for Tx {
    type Error = &'static str;
    // retain the row under the separate transaction
    fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send {
        assert_eq!(sql, ACCOUNT_BILLING_CUSTOMER_LOCK_SQL);
        assert_eq!(subject, "subject");
        let mut state = self.0.lock().unwrap();
        state.trace.push("lock");
        ready(Ok((!state.missing).then(|| customer(&state))))
    }
    // model time sampled only for dirty changes
    fn model_timestamp_millis(&mut self) -> i64 {
        self.0.lock().unwrap().trace.push("model-time");
        123
    }
    // apply exactly the prepared dirty fields
    fn update(
        &mut self,
        sql: &'static str,
        bind: PreferenceUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(sql, SUPPORTER_PREFERENCE_UPDATE_SQL);
        let mut state = self.0.lock().unwrap();
        state.trace.push("update");
        if state.fail_update {
            return ready(Err("update"));
        }
        state.ads = bind.ads_enabled;
        state.generation = bind.generation;
        state.binds.push(bind);
        ready(Ok(()))
    }
    // settle one commit
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().unwrap();
        state.trace.push("commit");
        ready(if state.fail_commit {
            Err("commit")
        } else {
            Ok(())
        })
    }
    // quarantine ambiguous commit
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0.lock().unwrap().trace.push("retire-commit");
        ready(Ok(()))
    }
    // never mask rollback failure
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().unwrap();
        state.trace.push("rollback");
        ready(if state.fail_rollback {
            Err("rollback")
        } else {
            Ok(())
        })
    }
    // retire unusable rollback state
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0.lock().unwrap().trace.push("retire-rollback");
        ready(Ok(()))
    }
}

impl SupporterPreferenceReadWrite for Transport {
    type Transaction = Tx;
    // open separate managed transaction
    fn begin_preference(&mut self) -> impl Future<Output = Result<Tx, Self::Error>> + Send {
        self.0.lock().unwrap().trace.push("begin");
        ready(Ok(Tx(self.0.clone())))
    }
}

#[test]
fn dirty_preference_advances_precise_revision_and_reloads_status() {
    let mut port = Transport::default();
    port.0.lock().unwrap().generation = 9007199254740993;
    let status = run(set_supporter_ads_enabled(&mut port, "subject", 1.5, true)).unwrap();
    assert_eq!(status.revision, "v1:9007199254740994:1");
    assert!(status.ads_enabled);
    let state = port.0.lock().unwrap();
    assert_eq!(
        state.binds,
        [PreferenceUpdate {
            ads_enabled: true,
            generation: 9007199254740994,
            updated_at_millis: 123,
            customer_id: "id".into()
        }]
    );
    assert_eq!(
        state.trace,
        [
            "admit",
            "begin",
            "lock",
            "model-time",
            "update",
            "commit",
            "admit",
            "clock",
            "policy",
            "last",
            "profile",
            "checkout",
            "checkout",
            "checkout"
        ]
    );
}

#[test]
fn unchanged_preference_skips_timestamp_and_revision() {
    let mut port = Transport::default();
    let result = run(set_supporter_ads_enabled(&mut port, "subject", 1.5, false)).unwrap();
    assert_eq!(result.revision, "v1:0:1");
    assert_eq!(
        &port.0.lock().unwrap().trace[..5],
        ["admit", "begin", "lock", "commit", "admit"]
    );
}

#[test]
fn detached_account_and_failed_rollback_do_not_refresh_status() {
    let mut port = Transport::default();
    port.0.lock().unwrap().missing = true;
    assert_eq!(
        run(set_supporter_ads_enabled(&mut port, "subject", 1.5, true)),
        Err(SupporterPreferenceFailure::Callback {
            cause: PreferenceCallbackFailure::Unauthorized,
            terminal: PreferenceRollback::RolledBack
        })
    );
    assert_eq!(
        port.0.lock().unwrap().trace,
        ["admit", "begin", "lock", "rollback"]
    );
    let mut port = Transport::default();
    {
        let mut state = port.0.lock().unwrap();
        state.fail_update = true;
        state.fail_rollback = true;
    }
    assert_eq!(
        run(set_supporter_ads_enabled(&mut port, "subject", 1.5, true)),
        Err(SupporterPreferenceFailure::Callback {
            cause: PreferenceCallbackFailure::Update("update"),
            terminal: PreferenceRollback::Failed {
                rollback: "rollback",
                retirement: Ok(())
            }
        })
    );
    assert_eq!(
        &port.0.lock().unwrap().trace[4..],
        ["update", "rollback", "retire-rollback"]
    );
}

#[test]
fn commit_uncertainty_and_post_commit_rejection_are_not_replayed() {
    let mut port = Transport::default();
    port.0.lock().unwrap().fail_commit = true;
    assert_eq!(
        run(set_supporter_ads_enabled(&mut port, "subject", 1.5, true)),
        Err(SupporterPreferenceFailure::Commit {
            error: "commit",
            retirement: Ok(())
        })
    );
    assert_eq!(
        &port.0.lock().unwrap().trace[4..],
        ["update", "commit", "retire-commit"]
    );
    let mut port = Transport::default();
    port.0.lock().unwrap().fail_after_commit = true;
    assert_eq!(
        run(set_supporter_ads_enabled(&mut port, "subject", 1.5, true)),
        Err(SupporterPreferenceFailure::StatusAfterCommit(
            SupporterStatusReadError::Admission(CustomerAdmissionError::Unauthorized)
        ))
    );
    assert_eq!(
        &port.0.lock().unwrap().trace[4..],
        ["update", "commit", "admit"]
    );
}

type Outcome = Result<SupporterStatus, SupporterPreferenceFailure<&'static str>>;
type Held = std::pin::Pin<Box<dyn Future<Output = Outcome> + Send>>;

struct Sink(Shared);
impl SupporterPreferenceTerminal<&'static str> for Sink {
    // terminal evidence remains independent of the observer
    fn retain_terminal(&mut self, result: &Outcome) {
        assert!(result.is_ok());
        self.0.lock().unwrap().trace.push("terminal");
    }
}

#[derive(Default)]
struct Owner {
    transport: Transport,
    held: Mutex<Option<Held>>,
}

impl SupporterPreferenceTaskOwner for Owner {
    type Transport = Transport;
    type Terminal = Sink;
    type Receipt = std::future::Pending<Outcome>;
    // acquire the held transport without work
    fn transport(&self) -> Transport {
        self.transport.clone()
    }
    // reserve terminal evidence custody
    fn terminal(&self, subject: &str) -> Sink {
        assert_eq!(subject, "subject");
        Sink(self.transport.0.clone())
    }
    // store the actual task independently of the observer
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
fn dropped_observer_does_not_cancel_preference_or_lose_terminal() {
    let owner = Owner::default();
    // discard the observer immediately after admission
    {
        let _receipt = start_supporter_ads_preference(&owner, "subject".into(), 1.5, true);
    }
    assert!(owner.transport.0.lock().unwrap().trace.is_empty());
    // the owner still retains the operation and publishes terminal evidence
    let held = owner.held.lock().unwrap().take().unwrap();
    assert!(run(held).unwrap().ads_enabled);
    assert_eq!(
        owner.transport.0.lock().unwrap().trace.last(),
        Some(&"terminal")
    );
}

#[test]
fn installed_preference_statements() {
    println!(
        "SUPPORTER_PREFERENCE_SQL\tlock\t{ACCOUNT_BILLING_CUSTOMER_LOCK_SQL}\tfixture-subject"
    );
    println!(
        "SUPPORTER_PREFERENCE_SQL\tupdate\t{SUPPORTER_PREFERENCE_UPDATE_SQL}\ttrue,9007199254740994,123,00000000-0000-4000-8000-000000000007"
    );
}
