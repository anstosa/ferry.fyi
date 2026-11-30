use super::*;
use crate::persistence::supporter_reconcile_lease::{
    LeaseBind, LeaseUpdate, ReconcileLease, ReconcileLeaseRow, ReconcileLeaseStore,
    ReconcileLeaseTransaction, ReconcileRunCause, ReconcileRunStore,
};
use crate::persistence::supporter_reconcile_request::{
    SupporterReconcileBind, SupporterReconcileCreateBind, SupporterReconcileFindOrCreate,
    SupporterReconcileRequestFailure, SupporterReconcileRequestTerminal,
    SupporterReconcileRequestTransaction, SupporterReconcileState, SupporterReconcileUpdate,
    SupporterReconcileWork,
};
use crate::persistence::supporter_runtime_read::{
    AuthorityJson, AuthorityPolicy, RuntimeCustomer, RuntimeEntitlement, RuntimeSubscription,
    ScopedRead, SupporterRuntimeRead,
};
use crate::persistence::supporter_status_application::{BadgeProfile, LatestEntitlement};
use std::{
    future::{Future, ready},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

/// Poll one inert fixture future.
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

/// Construct one stored authorized scope entry.
fn scope(environment: &str, key: &str) -> AuthorityJson {
    AuthorityJson::Object(vec![
        (
            "environment".into(),
            AuthorityJson::String(environment.into()),
        ),
        (
            "providerProjectKey".into(),
            AuthorityJson::String(key.into()),
        ),
        ("runtimeAuthorized".into(), AuthorityJson::Boolean(true)),
    ])
}

#[derive(Default)]
struct Fixture {
    trace: Vec<String>,
    empty: bool,
    policies: usize,
    admissions: usize,
    fail_request: Option<String>,
    fail_run: Option<String>,
}

type Shared = Arc<Mutex<Fixture>>;

#[derive(Clone, Default)]
struct Transport(Shared);

impl SupporterRuntimeRead for Transport {
    type Error = &'static str;

    /// Reject a compact customer read outside status coordination.
    fn customer<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send {
        ready(Err("unexpected compact customer"))
    }

    /// Return independently observed authority at each source call.
    fn authority_policy(
        &mut self,
        _: &'static str,
        _: &'static str,
    ) -> impl Future<Output = Result<Option<AuthorityPolicy>, Self::Error>> + Send {
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("policy".into());
        state.policies += 1;
        let first = state.policies == 1;
        let empty = state.empty;
        ready(Ok(first.then(|| AuthorityPolicy {
            generation: 2,
            // retain a genuinely empty authorized scope list
            authority_set: AuthorityJson::Array(if empty {
                vec![]
            } else {
                vec![
                    scope("production", "a"),
                    scope("sandbox", "b"),
                    scope("production", "a"),
                ]
            }),
        })))
    }

    /// Enable the current global sandbox scope.
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        self.0
            .lock()
            .expect("fixture poisoned")
            .trace
            .push("switch".into());
        Some("true".into())
    }

    /// Reject an allowlist read after the global switch admits sandbox.
    fn sandbox_allowlist<'a>(
        &'a mut self,
        _: &'static str,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Err("unexpected allowlist"))
    }

    /// Reject serialized legacy policy parsing in this fixture.
    fn parse_serialized_authority(&mut self, _: &str) -> Option<AuthorityJson> {
        panic!("unexpected parser")
    }

    /// Sample the fresh status projection clock.
    fn now_millis(&mut self) -> i64 {
        self.0
            .lock()
            .expect("fixture poisoned")
            .trace
            .push("status-clock".into());
        0
    }

    /// Reject scoped entitlements when the fresh policy is absent.
    fn entitlements(
        &mut self,
        _: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeEntitlement>, Self::Error>> + Send {
        ready(Err("unexpected entitlements"))
    }

    /// Reject scoped subscriptions when the fresh policy is absent.
    fn subscriptions(
        &mut self,
        _: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeSubscription>, Self::Error>> + Send {
        ready(Err("unexpected subscriptions"))
    }
}

impl SupporterStatusRead for Transport {
    /// Return one independently admitted customer per source status stage.
    fn admitted_customer<'a>(
        &'a mut self,
        subject: &'a str,
        issued: f64,
    ) -> impl Future<Output = Result<RuntimeCustomer, CustomerAdmissionError<Self::Error>>> + Send
    {
        assert_eq!((subject, issued), ("subject", 1.5));
        let mut state = self.0.lock().expect("fixture poisoned");
        state.trace.push("admit".into());
        state.admissions += 1;
        ready(Ok(RuntimeCustomer {
            id: "customer".into(),
            ads_enabled: true,
            generation: i64::try_from(state.admissions).expect("bounded admissions"),
        }))
    }

    /// Read the latest entitlement only during the fresh status stage.
    fn last_entitlement<'a>(
        &'a mut self,
        _: &'static str,
        id: &'a str,
    ) -> impl Future<Output = Result<Option<LatestEntitlement>, Self::Error>> + Send {
        assert_eq!(id, "customer");
        self.0
            .lock()
            .expect("fixture poisoned")
            .trace
            .push("last".into());
        ready(Ok(None))
    }

    /// Read the authenticated badge profile only.
    fn badge_profile<'a>(
        &'a mut self,
        _: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<BadgeProfile>, Self::Error>> + Send {
        assert_eq!(subject, "subject");
        self.0
            .lock()
            .expect("fixture poisoned")
            .trace
            .push("profile".into());
        ready(Ok(None))
    }

    /// Return no checkout configuration while retaining each source read.
    fn checkout_switch(&mut self, _: &'static str) -> Option<String> {
        self.0
            .lock()
            .expect("fixture poisoned")
            .trace
            .push("checkout".into());
        None
    }
}

#[derive(Clone)]
struct RequestDatabase {
    shared: Shared,
    scope: SupporterReconcileScope,
}

struct RequestTransaction {
    shared: Shared,
    scope: SupporterReconcileScope,
    clock: i64,
}

impl SupporterReconcileRequestTransaction for RequestTransaction {
    type Error = &'static str;

    /// Execute the accepted source find/create owner.
    fn find_or_create(
        &mut self,
        _: &'static str,
        _: &'static str,
        bind: SupporterReconcileCreateBind,
    ) -> impl Future<Output = Result<SupporterReconcileFindOrCreate<Self::Error>, Self::Error>> + Send
    {
        assert_eq!(bind.customer_id, self.scope.customer_id);
        assert_eq!(bind.environment, self.scope.environment);
        assert_eq!(bind.provider_project_key, self.scope.provider_project_key);
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("request-find:{}", self.scope.provider_project_key));
        ready(Ok(SupporterReconcileFindOrCreate::Found))
    }

    /// Reject an impossible conflict recovery in the found-row fixture.
    fn read_after_key_conflict<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a SupporterReconcileScope,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        ready(Err("unexpected conflict recovery"))
    }

    /// Return the exact composite locked request row.
    fn lock_work<'a>(
        &'a mut self,
        _: &'static str,
        scope: &'a SupporterReconcileScope,
    ) -> impl Future<Output = Result<Option<SupporterReconcileWork>, Self::Error>> + Send + 'a {
        assert_eq!(scope, &self.scope);
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("request-lock:{}", scope.provider_project_key));
        ready(Ok(Some(SupporterReconcileWork {
            customer_id: scope.customer_id.clone(),
            environment: scope.environment,
            error_code: None,
            lease_expires_at_millis: None,
            next_attempt_at_millis: 0,
            provider_project_key: scope.provider_project_key.clone(),
            requested_at_millis: None,
            requested_generation: 0,
            state: SupporterReconcileState::Idle,
        })))
    }

    /// Sample each accepted explicit request clock in order.
    fn source_now_millis(&mut self) -> i64 {
        self.clock += 1;
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("request-clock:{}", self.scope.provider_project_key));
        self.clock
    }

    /// Sample the accepted request update model timestamp.
    fn model_timestamp_millis(&mut self) -> i64 {
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("request-model:{}", self.scope.provider_project_key));
        40
    }

    /// Execute one actual dirty-field request update.
    fn update_work(
        &mut self,
        update: SupporterReconcileUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert!(update.sql.starts_with("UPDATE \"SupporterReconcileWorks\""));
        assert!(update.binds.contains(&SupporterReconcileBind::BigInt(1)));
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!(
                "request-update:{}",
                self.scope.provider_project_key
            ));
        ready(Ok(()))
    }

    /// Commit one request transaction.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!(
                "request-commit:{}",
                self.scope.provider_project_key
            ));
        ready(Ok(()))
    }

    /// Reject unexpected commit retirement.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected commit retirement"))
    }

    /// Settle an unexpected callback failure.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }

    /// Reject unexpected rollback retirement.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected rollback retirement"))
    }
}

impl SupporterReconcileRequestDatabase for RequestDatabase {
    type Error = &'static str;
    type Transaction = RequestTransaction;

    /// Begin the actual request owner once for this scope.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        let mut state = self.shared.lock().expect("fixture poisoned");
        state
            .trace
            .push(format!("request-begin:{}", self.scope.provider_project_key));
        let failed =
            state.fail_request.as_deref() == Some(self.scope.provider_project_key.as_str());
        // isolate one configured request begin failure
        ready(if failed {
            Err("request")
        } else {
            Ok(RequestTransaction {
                shared: Arc::clone(&self.shared),
                scope: self.scope.clone(),
                clock: 0,
            })
        })
    }

    /// Retire one configured failed request begin.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!(
                "request-discard-begin:{}",
                self.scope.provider_project_key
            ));
        ready(Ok(()))
    }
}

#[derive(Clone)]
struct RunStore {
    shared: Shared,
    key: ReconcileLeaseKey,
}

struct RunTransaction {
    shared: Shared,
    key: ReconcileLeaseKey,
}

impl ReconcileLeaseTransaction for RunTransaction {
    type Error = &'static str;

    /// Lock one pending generation through the accepted lease owner.
    fn lock_work<'a>(
        &'a mut self,
        _: &'static str,
        key: &'a ReconcileLeaseKey,
    ) -> impl Future<Output = Result<Option<ReconcileLeaseRow>, Self::Error>> + Send + 'a {
        assert_eq!(key, &self.key);
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("lease-lock:{}", key.provider_project_key));
        ready(Ok(Some(ReconcileLeaseRow {
            attempt_count: 0,
            claimed_generation: 0,
            completed_generation: 0,
            requested_generation: 1,
            lease_expires_at_ms: None,
            lease_token: None,
            started_at_ms: None,
            state: "pending".into(),
        })))
    }

    /// Sample the accepted lease claim clock.
    fn now_millis(&mut self) -> i64 {
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("lease-clock:{}", self.key.provider_project_key));
        100
    }

    /// Allocate one deterministic v4-shaped lease token.
    fn random_uuid_v4(&mut self) -> Result<String, Self::Error> {
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("lease-uuid:{}", self.key.provider_project_key));
        Ok("00000000-0000-4000-8000-000000000009".into())
    }

    /// Sample the accepted lease update model timestamp.
    fn model_timestamp_millis(&mut self) -> i64 {
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("lease-model:{}", self.key.provider_project_key));
        101
    }

    /// Execute one accepted lease dirty-field update.
    fn update_work(
        &mut self,
        update: LeaseUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert!(update.sql.starts_with("UPDATE \"SupporterReconcileWorks\""));
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("lease-update:{}", self.key.provider_project_key));
        ready(Ok(()))
    }

    /// Commit one lease claim transaction.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("lease-commit:{}", self.key.provider_project_key));
        ready(Ok(()))
    }

    /// Reject unexpected lease commit retirement.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected lease commit retirement"))
    }

    /// Settle an unexpected lease callback failure.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }

    /// Reject unexpected lease rollback retirement.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected lease rollback retirement"))
    }
}

impl ReconcileLeaseStore for RunStore {
    type Error = &'static str;
    type Transaction = RunTransaction;

    /// Begin one accepted lease transaction for this scope.
    fn begin_lease(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("lease-begin:{}", self.key.provider_project_key));
        ready(Ok(RunTransaction {
            shared: Arc::clone(&self.shared),
            key: self.key.clone(),
        }))
    }

    /// Sample the accepted fixed-retry clock after provider failure.
    fn failure_now_millis(&mut self) -> i64 {
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("failure-clock:{}", self.key.provider_project_key));
        200
    }

    /// Sample the accepted failure-update model timestamp.
    fn failure_model_timestamp_millis(&mut self) -> i64 {
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("failure-model:{}", self.key.provider_project_key));
        201
    }

    /// Execute one accepted fenced failure update.
    fn fail_work(
        &mut self,
        _: &'static str,
        binds: Vec<LeaseBind>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(binds[0], LeaseBind::Text("provider_unavailable".into()));
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("failure-update:{}", self.key.provider_project_key));
        ready(Ok(()))
    }
}

impl ReconcileRunStore for RunStore {
    type Subscriptions = ();

    /// Execute the accepted provider read for customer and environment.
    fn list_subscriptions<'a>(
        &'a mut self,
        customer: &'a str,
        environment: crate::contract::generated_supporter::SupporterEnvironment,
    ) -> impl Future<Output = Result<Self::Subscriptions, Self::Error>> + Send + 'a {
        assert_eq!(customer, "customer");
        assert_eq!(environment, self.key.environment);
        let mut state = self.shared.lock().expect("fixture poisoned");
        state
            .trace
            .push(format!("provider-list:{}", self.key.provider_project_key));
        let failed = state.fail_run.as_deref() == Some(self.key.provider_project_key.as_str());
        // isolate one configured provider failure
        ready(if failed { Err("run") } else { Ok(()) })
    }

    /// Return false for one stale projection while preserving successful sequencing.
    fn commit_projection<'a>(
        &'a mut self,
        key: &'a ReconcileLeaseKey,
        lease: &'a ReconcileLease,
        (): Self::Subscriptions,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        assert_eq!(key, &self.key);
        assert_eq!(lease.generation, 1);
        let committed = key.provider_project_key != "b";
        self.shared
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!(
                "projection-commit:{}:{committed}",
                key.provider_project_key
            ));
        ready(Ok(committed))
    }
}

impl SupporterReconcileTransport for Transport {
    type RequestDatabase = RequestDatabase;
    type RunStore = RunStore;

    /// Bind the actual request owner to one exact authorized scope.
    fn request_database(&mut self, scope: &SupporterReconcileScope) -> Self::RequestDatabase {
        self.0
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("request-database:{}", scope.provider_project_key));
        RequestDatabase {
            shared: Arc::clone(&self.0),
            scope: scope.clone(),
        }
    }

    /// Bind the accepted lease/provider owner to the same requested scope.
    fn run_store(&mut self, key: &ReconcileLeaseKey) -> Self::RunStore {
        self.0
            .lock()
            .expect("fixture poisoned")
            .trace
            .push(format!("run-store:{}", key.provider_project_key));
        RunStore {
            shared: Arc::clone(&self.0),
            key: key.clone(),
        }
    }
}

/// Return the complete accepted request/run trace for one scope.
fn scope_trace(key: &str, committed: bool) -> Vec<String> {
    [
        "request-database",
        "request-begin",
        "request-clock",
        "request-find",
        "request-lock",
        "request-clock",
        "request-clock",
        "request-model",
        "request-update",
        "request-commit",
        "run-store",
        "lease-begin",
        "lease-lock",
        "lease-clock",
        "lease-uuid",
        "lease-model",
        "lease-update",
        "lease-commit",
        "provider-list",
    ]
    .into_iter()
    .map(|effect| format!("{effect}:{key}"))
    .chain([format!("projection-commit:{key}:{committed}")])
    .collect()
}

#[test]
fn actual_request_and_run_owners_preserve_duplicates_and_false_stale_run() {
    let mut port = Transport::default();
    let result = run(reconcile_supporter_subject(&mut port, "subject", 1.5)).expect("reconcile");
    assert_eq!(result.revision, "v1:2:1");
    let mut expected = vec!["admit".into(), "policy".into(), "switch".into()];
    // preserve every authorized scope including the repeated first scope
    for (key, committed) in [("a", true), ("b", false), ("a", true)] {
        expected.extend(scope_trace(key, committed));
    }
    expected.extend([
        "admit".into(),
        "status-clock".into(),
        "policy".into(),
        "last".into(),
        "profile".into(),
        "checkout".into(),
        "checkout".into(),
        "checkout".into(),
    ]);
    assert_eq!(port.0.lock().expect("fixture poisoned").trace, expected);
}

#[test]
fn empty_authority_still_refreshes_complete_status() {
    let mut port = Transport::default();
    port.0.lock().expect("fixture poisoned").empty = true;
    let result = run(reconcile_supporter_subject(&mut port, "subject", 1.5)).expect("status");
    assert_eq!(result.revision, "v1:2:1");
    assert_eq!(
        &port.0.lock().expect("fixture poisoned").trace[..5],
        ["admit", "policy", "switch", "admit", "status-clock"]
    );
}

#[test]
fn nested_request_and_run_failures_stop_later_scopes_and_status() {
    let mut request = Transport::default();
    request.0.lock().expect("fixture poisoned").fail_request = Some("b".into());
    assert_eq!(
        run(reconcile_supporter_subject(&mut request, "subject", 1.5)),
        Err(SupporterReconcileFailure::Request {
            index: 1,
            error: SupporterReconcileRequestError {
                failure: SupporterReconcileRequestFailure::Begin("request"),
                terminal: SupporterReconcileRequestTerminal::StartFailed {
                    retirement_error: None,
                },
            },
        })
    );
    let request_trace = request.0.lock().expect("fixture poisoned").trace.clone();
    assert!(request_trace.ends_with(&["request-begin:b".into(), "request-discard-begin:b".into()]));
    assert!(!request_trace.contains(&"run-store:b".into()));

    let mut provider = Transport::default();
    provider.0.lock().expect("fixture poisoned").fail_run = Some("b".into());
    assert_eq!(
        run(reconcile_supporter_subject(&mut provider, "subject", 1.5)),
        Err(SupporterReconcileFailure::Run {
            index: 1,
            error: ReconcileRunError::Run(ReconcileRunCause::Provider("run")),
        })
    );
    let provider_trace = provider.0.lock().expect("fixture poisoned").trace.clone();
    assert!(provider_trace.ends_with(&[
        "provider-list:b".into(),
        "failure-clock:b".into(),
        "failure-model:b".into(),
        "failure-update:b".into(),
    ]));
    assert_eq!(
        provider_trace
            .iter()
            .filter(|effect| effect.as_str() == "request-database:a")
            .count(),
        1
    );
    assert!(!provider_trace.contains(&"status-clock".into()));
}

type Outcome = Result<SupporterStatus, SupporterReconcileFailure<&'static str>>;
type Held = std::pin::Pin<Box<dyn Future<Output = Outcome> + Send>>;

struct Sink(Shared);

impl SupporterReconcileTerminal<&'static str> for Sink {
    /// Publish the terminal after the actual nested owners settle.
    fn retain_terminal(&mut self, result: &Outcome) {
        assert!(result.is_ok());
        self.0
            .lock()
            .expect("fixture poisoned")
            .trace
            .push("terminal".into());
    }
}

#[derive(Default)]
struct Owner {
    port: Transport,
    held: Mutex<Option<Held>>,
}

impl SupporterReconcileTaskOwner for Owner {
    type Transport = Transport;
    type Terminal = Sink;
    type Receipt = std::future::Pending<Outcome>;

    /// Obtain the held composite source transport.
    fn transport(&self) -> Transport {
        self.port.clone()
    }

    /// Reserve independent terminal evidence.
    fn terminal(&self, subject: &str) -> Sink {
        assert_eq!(subject, "subject");
        Sink(Arc::clone(&self.port.0))
    }

    /// Retain the entire nested operation without response ownership.
    fn issue(&self, operation: impl Future<Output = Outcome> + Send + 'static) -> Self::Receipt {
        assert!(
            self.held
                .lock()
                .expect("held task poisoned")
                .replace(Box::pin(operation))
                .is_none()
        );
        std::future::pending()
    }
}

#[test]
fn dropped_observer_does_not_cancel_nested_source_owners() {
    let owner = Owner::default();
    let receipt = start_supporter_reconcile(&owner, "subject".into(), 1.5);
    drop(receipt);
    assert!(
        owner
            .port
            .0
            .lock()
            .expect("fixture poisoned")
            .trace
            .is_empty()
    );
    let task = owner
        .held
        .lock()
        .expect("held task poisoned")
        .take()
        .expect("missing held task");
    assert!(run(task).is_ok());
    assert_eq!(
        owner
            .port
            .0
            .lock()
            .expect("fixture poisoned")
            .trace
            .last()
            .expect("missing terminal"),
        "terminal"
    );
}
