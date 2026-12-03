use super::*;
use crate::persistence::supporter_reconcile_lease::{
    LeaseBind, LeaseUpdate, ReconcileLease, ReconcileLeaseRow, ReconcileLeaseStore,
    ReconcileLeaseTransaction,
};
use std::{
    collections::VecDeque,
    future::{Future, Ready, ready},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const CUSTOMER: &str = "00000000-0000-4000-8000-000000000007";
const OTHER_CUSTOMER: &str = "00000000-0000-4000-8000-000000000008";
const EVENT: &str = "event-fixture";

/// Poll one fixture future that must settle without an executor.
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
struct RunStore {
    fail: bool,
}

struct RunTransaction;

impl ReconcileLeaseTransaction for RunTransaction {
    type Error = &'static str;

    /// Return no admitted source work for the inert successful fixture runner.
    fn lock_work<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a ReconcileLeaseKey,
    ) -> impl Future<Output = Result<Option<ReconcileLeaseRow>, Self::Error>> + Send {
        ready(Ok(None))
    }
    /// Preserve the source clock boundary on the unclaimed path.
    fn now_millis(&mut self) -> i64 {
        0
    }
    /// Reject unexpected fixture admission.
    fn random_uuid_v4(&mut self) -> Result<String, Self::Error> {
        Err("unexpected uuid")
    }
    /// Reject unexpected fixture model time.
    fn model_timestamp_millis(&mut self) -> i64 {
        panic!("unexpected run model clock")
    }
    /// Reject unexpected fixture lease mutation.
    fn update_work(
        &mut self,
        _: LeaseUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected run update"))
    }
    /// Settle the unclaimed fixture transaction.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }
    /// Reject unexpected ambiguous-commit retirement.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected retirement"))
    }
    /// Reject unexpected fixture rollback.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected rollback"))
    }
    /// Reject unexpected failed-rollback retirement.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected retirement"))
    }
}

impl ReconcileLeaseStore for RunStore {
    type Error = &'static str;
    type Transaction = RunTransaction;

    /// Fail before admission only for the isolated-failure source cases.
    fn begin_lease(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        ready(if self.fail {
            Err("run")
        } else {
            Ok(RunTransaction)
        })
    }
    /// Reject an unreachable unclaimed-path failure clock.
    fn failure_now_millis(&mut self) -> i64 {
        panic!("unexpected failure clock")
    }
    /// Reject an unreachable unclaimed-path model clock.
    fn failure_model_timestamp_millis(&mut self) -> i64 {
        panic!("unexpected failure model clock")
    }
    /// Reject an unreachable unclaimed-path failure update.
    fn fail_work(
        &mut self,
        _: &'static str,
        _: Vec<LeaseBind>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected run failure update"))
    }
}

impl ReconcileRunStore for RunStore {
    type Subscriptions = ();

    /// Reject provider work because the fixture never admits a lease.
    fn list_subscriptions<'a>(
        &'a mut self,
        _: &'a str,
        _: SupporterEnvironment,
    ) -> impl Future<Output = Result<Self::Subscriptions, Self::Error>> + Send + 'a {
        ready(Err("unexpected provider"))
    }
    /// Reject commit work because the fixture never admits a lease.
    fn commit_projection<'a>(
        &'a mut self,
        _: &'a ReconcileLeaseKey,
        _: &'a ReconcileLease,
        _: Self::Subscriptions,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        ready(Err("unexpected projection"))
    }
}

struct Store {
    event: Option<RevenueCatWebhookEvent>,
    targets: Vec<RevenueCatWebhookTarget>,
    completed: VecDeque<Result<Option<String>, &'static str>>,
    remaining: u64,
    run_failures: VecDeque<bool>,
    target_updates: VecDeque<Result<(), &'static str>>,
    source_dates: VecDeque<i64>,
    source_nows: VecDeque<i64>,
    model_dates: VecDeque<i64>,
    statements: Vec<RevenueCatProcessorStatement>,
    trace: Vec<String>,
}

impl Default for Store {
    /// Construct one source fixture with a pending event and no targets.
    fn default() -> Self {
        Self {
            event: Some(event()),
            targets: Vec::new(),
            completed: VecDeque::new(),
            remaining: 0,
            run_failures: VecDeque::new(),
            target_updates: VecDeque::new(),
            source_dates: VecDeque::new(),
            source_nows: VecDeque::new(),
            model_dates: VecDeque::new(),
            statements: Vec::new(),
            trace: Vec::new(),
        }
    }
}

impl RevenueCatWebhookProcessorStore for Store {
    type Error = &'static str;
    type RunStore = RunStore;

    /// Return the configured source event and capture its exact read.
    fn find_event(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> impl Future<Output = Result<Option<RevenueCatWebhookEvent>, Self::Error>> + Send {
        self.trace.push("event-read".into());
        self.statements.push(statement);
        ready(Ok(self.event.clone()))
    }
    /// Capture one event update in source order.
    fn update_event(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.push("event-update".into());
        self.statements.push(statement);
        ready(Ok(()))
    }
    /// Return the configured targets without changing their order.
    fn find_targets(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> impl Future<Output = Result<Vec<RevenueCatWebhookTarget>, Self::Error>> + Send {
        self.trace.push("targets-read".into());
        self.statements.push(statement);
        ready(Ok(self.targets.clone()))
    }
    /// Return one typed runner and retain target visit order.
    fn reconcile_store(&mut self, target: &RevenueCatWebhookTarget) -> Self::RunStore {
        self.trace.push(format!("run:{}", target.customer_id));
        RunStore {
            fail: self.run_failures.pop_front().unwrap_or(false),
        }
    }
    /// Return the configured exact BIGINT generation.
    fn find_completed_generation(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send {
        self.trace.push("work-read".into());
        self.statements.push(statement);
        ready(self.completed.pop_front().unwrap_or(Ok(None)))
    }
    /// Capture or reject the next actual target SQL call.
    fn update_target(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let succeeded = statement
            .binds
            .contains(&RevenueCatProcessorBind::Text("succeeded".into()));
        self.trace.push(if succeeded {
            "target-success".into()
        } else {
            "target-failure".into()
        });
        self.statements.push(statement);
        ready(self.target_updates.pop_front().unwrap_or(Ok(())))
    }
    /// Return the authoritative configured count.
    fn count_targets(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> impl Future<Output = Result<u64, Self::Error>> + Send {
        self.trace.push("count".into());
        self.statements.push(statement);
        ready(Ok(self.remaining))
    }
    /// Sample the next no-argument source Date.
    fn source_now_millis(&mut self) -> i64 {
        self.trace.push("source-date".into());
        self.source_dates.pop_front().expect("source Date fixture")
    }
    /// Sample the next source Date.now retry clock.
    fn source_date_now_millis(&mut self) -> i64 {
        self.trace.push("source-now".into());
        self.source_nows
            .pop_front()
            .expect("source Date.now fixture")
    }
    /// Sample the next independent Sequelize model timestamp.
    fn model_timestamp_millis(&mut self) -> i64 {
        self.trace.push("model".into());
        self.model_dates.pop_front().expect("model Date fixture")
    }
}

/// Construct the actual source event fields read by the processor.
fn event() -> RevenueCatWebhookEvent {
    RevenueCatWebhookEvent {
        attempt_count: 4,
        error_code: Some("old".into()),
        next_attempt_at_millis: 0,
        processed_at_millis: None,
        status: RevenueCatWebhookStatus::Pending,
    }
}

/// Construct one actual source target with an exact above-JavaScript-safe generation.
fn target(customer: &str) -> RevenueCatWebhookTarget {
    RevenueCatWebhookTarget {
        completed_at_millis: None,
        customer_id: customer.into(),
        environment: SupporterEnvironment::Production,
        error_code: None,
        event_id: EVENT.into(),
        provider_project_key: REVENUECAT_PROVIDER_PROJECT_KEY.into(),
        required_generation: "9007199254740993".into(),
        status: RevenueCatWebhookStatus::Pending,
    }
}

/// Escape fixture text as one JSON string.
fn json_string(value: &str) -> String {
    let mut output = String::from("\"");
    // encode only standard JSON control and delimiter characters
    for character in value.chars() {
        match character {
            '\\' => output.push_str("\\\\"),
            '"' => output.push_str("\\\""),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            value if value.is_control() => {
                use std::fmt::Write;
                write!(output, "\\u{:04x}", u32::from(value)).expect("String writes");
            }
            value => output.push(value),
        }
    }
    output.push('"');
    output
}

/// Encode the small closed prepared-bind set for checker evidence.
fn binds_json(binds: &[RevenueCatProcessorBind]) -> String {
    let values: Vec<String> = binds
        .iter()
        .map(|bind| match bind {
            RevenueCatProcessorBind::Integer(value)
            | RevenueCatProcessorBind::DateMillis(value) => value.to_string(),
            RevenueCatProcessorBind::Text(value) => json_string(value),
            RevenueCatProcessorBind::Null => "null".into(),
        })
        .collect();
    format!("[{}]", values.join(","))
}

/// Emit one case's complete prepared SQL/bind sequence.
fn emit(label: &str, store: &Store) {
    // preserve statement order as direct source evidence
    for statement in &store.statements {
        println!(
            "REVENUECAT_PROCESSOR_SQL\t{label}\t{}\t{}",
            json_string(&statement.sql),
            binds_json(&statement.binds)
        );
    }
}

#[test]
fn actual_source_cases_match_dirty_sql_and_order() {
    let mut store = Store {
        event: None,
        ..Store::default()
    };
    assert_eq!(
        run(process_revenuecat_webhook_event(&mut store, EVENT)),
        Ok(RevenueCatWebhookProcessorResult::Missing)
    );
    assert_eq!(store.trace, ["event-read"]);
    emit("missing", &store);

    let mut store = Store::default();
    store.event.as_mut().unwrap().status = RevenueCatWebhookStatus::Succeeded;
    assert_eq!(
        run(process_revenuecat_webhook_event(&mut store, EVENT)),
        Ok(RevenueCatWebhookProcessorResult::AlreadySucceeded)
    );
    assert_eq!(store.trace, ["event-read"]);
    emit("succeeded", &store);

    let mut store = Store {
        targets: vec![target(CUSTOMER)],
        completed: VecDeque::from([Ok(Some("9007199254740993".into()))]),
        source_dates: VecDeque::from([21, 22]),
        model_dates: VecDeque::from([10, 20, 30]),
        ..Store::default()
    };
    let result = run(process_revenuecat_webhook_event(&mut store, EVENT));
    assert_eq!(
        result,
        Ok(RevenueCatWebhookProcessorResult::Processed(
            RevenueCatWebhookProcessorReport {
                targets_selected: 1,
                targets_succeeded: 1,
                ..RevenueCatWebhookProcessorReport::default()
            }
        ))
    );
    assert_eq!(
        store.trace,
        [
            "event-read",
            "model",
            "event-update",
            "targets-read",
            &format!("run:{CUSTOMER}"),
            "work-read",
            "source-date",
            "model",
            "target-success",
            "count",
            "source-date",
            "model",
            "event-update",
        ]
    );
    emit("complete", &store);

    let mut failed_target = target(CUSTOMER);
    failed_target.status = RevenueCatWebhookStatus::Failed;
    failed_target.error_code = Some("reconcile_failed".into());
    let mut processing = event();
    processing.status = RevenueCatWebhookStatus::Processing;
    let mut store = Store {
        event: Some(processing),
        targets: vec![failed_target],
        remaining: 1,
        run_failures: VecDeque::from([true]),
        source_nows: VecDeque::from([1000]),
        model_dates: VecDeque::from([40, 50, 60]),
        ..Store::default()
    };
    let result = run(process_revenuecat_webhook_event(&mut store, EVENT));
    assert!(matches!(
        result,
        Ok(RevenueCatWebhookProcessorResult::Processed(
            RevenueCatWebhookProcessorReport {
                targets_failed: 1,
                remaining_targets: 1,
                ..
            }
        ))
    ));
    assert!(!store.trace.contains(&"target-failure".into()));
    emit("unchanged-failure", &store);

    let mut store = Store {
        targets: vec![target(CUSTOMER)],
        completed: VecDeque::from([Ok(None)]),
        remaining: 1,
        source_nows: VecDeque::from([2000]),
        model_dates: VecDeque::from([70, 80]),
        ..Store::default()
    };
    let result = run(process_revenuecat_webhook_event(&mut store, EVENT));
    assert!(matches!(
        result,
        Ok(RevenueCatWebhookProcessorResult::Processed(
            RevenueCatWebhookProcessorReport {
                targets_pending: 1,
                remaining_targets: 1,
                ..
            }
        ))
    ));
    emit("missing-work", &store);

    let mut store = Store {
        targets: vec![target(CUSTOMER)],
        completed: VecDeque::from([Ok(Some("9007199254740993".into()))]),
        remaining: 1,
        target_updates: VecDeque::from([Err("target success"), Ok(())]),
        source_dates: VecDeque::from([90]),
        source_nows: VecDeque::from([3000]),
        model_dates: VecDeque::from([90, 91, 92, 93]),
        ..Store::default()
    };
    let result = run(process_revenuecat_webhook_event(&mut store, EVENT));
    assert!(matches!(
        result,
        Ok(RevenueCatWebhookProcessorResult::Processed(
            RevenueCatWebhookProcessorReport {
                targets_failed: 1,
                remaining_targets: 1,
                ..
            }
        ))
    ));
    emit("success-rejected", &store);

    let mut store = Store {
        targets: vec![target(CUSTOMER)],
        run_failures: VecDeque::from([true]),
        target_updates: VecDeque::from([Err("target failure")]),
        model_dates: VecDeque::from([100, 101]),
        ..Store::default()
    };
    let result = run(process_revenuecat_webhook_event(&mut store, EVENT));
    assert!(matches!(
        result,
        Err(RevenueCatWebhookProcessorError::Store {
            phase: RevenueCatWebhookProcessorPhase::MarkTargetFailed,
            source: "target failure",
            ..
        })
    ));
    assert!(!store.trace.contains(&"count".into()));
    emit("failure-rejected", &store);

    let mut store = Store {
        targets: vec![target(OTHER_CUSTOMER), target(CUSTOMER)],
        completed: VecDeque::from([
            Ok(Some("9007199254740992".into())),
            Ok(Some("9007199254740992".into())),
        ]),
        remaining: 2,
        source_nows: VecDeque::from([4000]),
        model_dates: VecDeque::from([110, 111]),
        ..Store::default()
    };
    assert!(run(process_revenuecat_webhook_event(&mut store, EVENT)).is_ok());
    let visits: Vec<&str> = store
        .trace
        .iter()
        .filter_map(|item| item.strip_prefix("run:"))
        .collect();
    assert_eq!(visits, [OTHER_CUSTOMER, CUSTOMER]);
    emit("target-order", &store);
}

#[test]
fn bigint_parse_and_work_read_failures_enter_the_target_catch() {
    let mut invalid = target(CUSTOMER);
    invalid.required_generation = "invalid".into();
    let mut store = Store {
        targets: vec![invalid, target(OTHER_CUSTOMER)],
        completed: VecDeque::from([Ok(Some("1".into())), Err("work read")]),
        remaining: 2,
        target_updates: VecDeque::from([Ok(()), Ok(())]),
        source_nows: VecDeque::from([0]),
        model_dates: VecDeque::from([1, 2, 3, 4]),
        ..Store::default()
    };
    let result = run(process_revenuecat_webhook_event(&mut store, EVENT));
    assert!(matches!(
        result,
        Ok(RevenueCatWebhookProcessorResult::Processed(
            RevenueCatWebhookProcessorReport {
                targets_failed: 2,
                remaining_targets: 2,
                ..
            }
        ))
    ));
}

#[test]
fn invalid_target_date_is_caught_but_invalid_terminal_date_is_explicit() {
    let mut store = Store {
        targets: vec![target(CUSTOMER)],
        completed: VecDeque::from([Ok(Some("9007199254740993".into()))]),
        target_updates: VecDeque::from([Ok(())]),
        source_dates: VecDeque::from([8_640_000_000_000_001, 0]),
        model_dates: VecDeque::from([1, 2, 3, 4]),
        ..Store::default()
    };
    let result = run(process_revenuecat_webhook_event(&mut store, EVENT));
    assert!(matches!(
        result,
        Ok(RevenueCatWebhookProcessorResult::Processed(
            RevenueCatWebhookProcessorReport {
                targets_failed: 1,
                ..
            }
        ))
    ));

    let mut store = Store {
        source_dates: VecDeque::from([8_640_000_000_000_001]),
        model_dates: VecDeque::from([1, 2]),
        ..Store::default()
    };
    let result = run(process_revenuecat_webhook_event(&mut store, EVENT));
    assert!(matches!(
        result,
        Err(RevenueCatWebhookProcessorError::InvalidSourceDate {
            phase: RevenueCatWebhookProcessorPhase::MarkEventSucceeded,
            ..
        })
    ));
    assert_eq!(store.trace.last().unwrap(), "model");
}

#[derive(Clone)]
struct Terminal(Arc<Mutex<Vec<bool>>>);

impl RevenueCatWebhookProcessorTerminal<&'static str> for Terminal {
    /// Retain the detached operation's exact terminal success flag.
    fn retain_terminal(
        &mut self,
        result: &Result<
            RevenueCatWebhookProcessorResult,
            RevenueCatWebhookProcessorError<&'static str>,
        >,
    ) {
        self.0.lock().unwrap().push(result.is_ok());
    }
}

struct Owner {
    terminals: Arc<Mutex<Vec<bool>>>,
}

impl RevenueCatWebhookProcessorTaskOwner for Owner {
    type Store = Store;
    type Terminal = Terminal;
    type Receipt = Ready<
        Result<RevenueCatWebhookProcessorResult, RevenueCatWebhookProcessorError<&'static str>>,
    >;

    /// Supply one missing-event fixture without starting it.
    fn store(&self) -> Self::Store {
        Store {
            event: None,
            ..Store::default()
        }
    }
    /// Reserve terminal evidence for the exact event.
    fn terminal(&self, event_id: &str) -> Self::Terminal {
        assert_eq!(event_id, EVENT);
        Terminal(self.terminals.clone())
    }
    /// Settle the fixture operation and return its retained receipt.
    fn issue(
        &self,
        operation: impl Future<
            Output = Result<
                RevenueCatWebhookProcessorResult,
                RevenueCatWebhookProcessorError<&'static str>,
            >,
        > + Send
        + 'static,
    ) -> Self::Receipt {
        ready(run(operation))
    }
}

#[test]
fn detached_owner_retains_terminal_without_replay() {
    let terminals = Arc::new(Mutex::new(Vec::new()));
    let owner = Owner {
        terminals: terminals.clone(),
    };
    assert_eq!(
        run(start_revenuecat_webhook_processor(&owner, EVENT.into())),
        Ok(RevenueCatWebhookProcessorResult::Missing)
    );
    assert_eq!(*terminals.lock().unwrap(), [true]);
}
