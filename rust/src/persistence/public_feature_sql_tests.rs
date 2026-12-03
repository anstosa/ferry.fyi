use super::*;
use crate::{
    api::{
        public_feature_read::{
            read_public_automatic_checkins_enabled, read_public_feature_flags,
            read_public_leaderboards_enabled, respond_public_features,
        },
        public_features::FeatureFlagName,
    },
    contract::WsfStatus,
};
use std::{
    collections::VecDeque,
    future::{Future, poll_fn, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

#[derive(Clone, Copy)]
enum Plan {
    Existing(FeatureFlagRow),
    Missing,
    Race,
    Error,
}
const ON: Plan = Plan::Existing(FeatureFlagRow {
    enabled: true,
    kill_switch: false,
});
const OFF: Plan = Plan::Existing(FeatureFlagRow {
    enabled: false,
    kill_switch: false,
});
const KILLED: Plan = Plan::Existing(FeatureFlagRow {
    enabled: true,
    kill_switch: true,
});

struct Transport {
    name: FeatureFlagName,
    plan: Plan,
    trace: Vec<&'static str>,
    bind: Option<PublicFeatureCreateBind>,
}
impl Transport {
    /// Retain one deterministic driver result for an exact named flag.
    fn new(name: FeatureFlagName, plan: Plan) -> Self {
        Self {
            name,
            plan,
            trace: Vec::new(),
            bind: None,
        }
    }
}
impl PublicFeatureSqlTransport for Transport {
    type Error = &'static str;
    type Transaction = u8;
    /// Begin the ordinary internal transaction without private reads.
    fn begin_feature_flag(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.trace.push("begin");
        ready(match self.plan {
            Plan::Error => Err("driver"),
            _ => Ok(7),
        })
    }
    /// Verify exact prepared name request and the source transaction scope.
    fn select_feature_flag<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        request: FeatureFlagReadRequest,
    ) -> impl Future<Output = Result<Option<FeatureFlagRow>, Self::Error>> + Send + 'a {
        assert_eq!(sql, PUBLIC_FEATURE_SELECT_SQL);
        assert_eq!(request.name, self.name);
        assert!(PUBLIC_FEATURE_READS.contains(&request));
        ready(match scope {
            KeyedReadScope::Inside(token) => {
                assert_eq!(*token, 7);
                self.trace.push("inside-read");
                match self.plan {
                    Plan::Existing(row) => Ok(Some(row)),
                    Plan::Missing | Plan::Race => Ok(None),
                    Plan::Error => panic!("begin failed"),
                }
            }
            KeyedReadScope::Outside => {
                self.trace.push("outside-read");
                assert!(matches!(self.plan, Plan::Race));
                Ok(Some(FeatureFlagRow {
                    enabled: true,
                    kill_switch: false,
                }))
            }
        })
    }
    /// Read one creation timestamp only after the absent initial row.
    fn sample_feature_flag_create_millis(&mut self) -> i64 {
        self.trace.push("clock");
        1_775_000_000_000
    }
    /// Bind the exact source defaults, not a private feature policy.
    fn insert_feature_flag<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: PublicFeatureCreateBind,
    ) -> impl Future<Output = Result<Option<FeatureFlagRow>, Self::Error>> + Send + 'a {
        assert_eq!(*transaction, 7);
        assert_eq!(sql, PUBLIC_FEATURE_CREATE_SQL);
        assert_eq!(bind.request.name, self.name);
        assert!(PUBLIC_FEATURE_READS.contains(&bind.request));
        assert_eq!(bind.created_updated_at_millis, 1_775_000_000_000);
        self.trace.push("create");
        self.bind = Some(bind);
        ready(match self.plan {
            Plan::Missing => Ok(Some(FeatureFlagRow {
                enabled: false,
                kill_switch: false,
            })),
            Plan::Race => Ok(None),
            _ => panic!("unexpected insert"),
        })
    }
    /// Observe the same internal transaction final commit.
    fn commit_feature_flag(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(transaction, 7);
        self.trace.push("commit");
        ready(Ok(()))
    }
}

/// Settle a ready inert driver future without a selected runtime.
fn ready_result<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert driver must settle"),
    }
}

/// Verify the installed model query and creation bind, with shared conflict sequencing.
#[test]
fn actual_feature_sql_defaults_and_keyed_read_match_source() {
    println!(
        "FEATURE_SQL\t{}",
        PUBLIC_FEATURE_SELECT_SQL.replace("$1", "'leaderboards'")
    );
    let mut missing = Transport::new(FeatureFlagName::AutomaticLeaderboardCheckins, Plan::Missing);
    assert_eq!(
        ready_result(load_public_feature_flag(
            &mut missing,
            PUBLIC_FEATURE_READS[1]
        )),
        Ok(FeatureFlagRow {
            enabled: false,
            kill_switch: false
        })
    );
    let bind = missing.bind.expect("source model defaults");
    println!(
        "FEATURE_CREATE\t{}\t{}\t{}\t{}\tsame-clock",
        bind.request.name.as_str(),
        bind.request.default_enabled,
        bind.request.default_kill_switch,
        bind.request.default_server_policy_generation
    );
    assert_eq!(
        missing.trace,
        ["begin", "inside-read", "clock", "create", "commit"]
    );
    let mut race = Transport::new(FeatureFlagName::Leaderboards, Plan::Race);
    assert_eq!(
        ready_result(load_public_feature_flag(&mut race, PUBLIC_FEATURE_READS[0])),
        Ok(FeatureFlagRow {
            enabled: true,
            kill_switch: false
        })
    );
    assert_eq!(
        race.trace,
        [
            "begin",
            "inside-read",
            "clock",
            "create",
            "outside-read",
            "commit"
        ]
    );
}

type ReadResult = Result<FeatureFlagRow, PublicFeatureSqlError<&'static str>>;
type Task = Box<dyn FnOnce() + Send>;
struct Completion {
    value: Option<ReadResult>,
    waker: Option<Waker>,
}
struct Receipt(Arc<Mutex<Completion>>);
impl StartedPublicRead for Receipt {
    type Output = FeatureFlagRow;
    type Error = PublicFeatureSqlError<&'static str>;
    /// Poll only the published completion, never the detached SQL operation.
    fn settle(self) -> impl Future<Output = ReadResult> + Send {
        poll_fn(move |cx| {
            let mut state = self.0.lock().expect("receipt");
            // wait only for the result published by the owned task
            if let Some(value) = state.value.take() {
                Poll::Ready(value)
            } else {
                state.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        })
    }
}
#[derive(Default)]
struct State {
    starts: Vec<FeatureFlagName>,
    tasks: VecDeque<Task>,
    completed: usize,
}
#[derive(Clone)]
struct Owner {
    state: Arc<Mutex<State>>,
    manual: Plan,
    automatic: Plan,
}
impl Owner {
    /// Build independent named transport outcomes under one task owner.
    fn new(manual: Plan, automatic: Plan) -> Self {
        Self {
            state: Arc::new(Mutex::new(State::default())),
            manual,
            automatic,
        }
    }
    /// Drive one already-issued task outside the owner lock.
    fn drive_one(&self) {
        let task = self
            .state
            .lock()
            .expect("owner")
            .tasks
            .pop_front()
            .expect("started task");
        task();
        self.state.lock().expect("owner").completed += 1;
    }
    /// Drive a source operation until its waiter settles, retaining any queued siblings.
    fn settle<T>(&self, future: impl Future<Output = T>) -> T {
        let mut future = pin!(future);
        let mut cx = Context::from_waker(Waker::noop());
        // settle the waiter while preserving separate queued operations
        loop {
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(value) => return value,
                Poll::Pending => self.drive_one(),
            }
        }
    }
    /// Retain the exact source start order for the actual TypeScript comparison.
    fn trace(&self) -> String {
        self.state
            .lock()
            .expect("owner")
            .starts
            .iter()
            .map(|name| name.as_str())
            .collect::<Vec<_>>()
            .join(",")
    }
}
impl PublicFeatureSqlTaskOwner for Owner {
    type Transport = Transport;
    type Read = Receipt;
    /// Supply only the two canonical public transport capabilities.
    fn transport(&mut self, name: FeatureFlagName) -> Self::Transport {
        self.state.lock().expect("owner").starts.push(name);
        Transport::new(
            name,
            match name {
                FeatureFlagName::Leaderboards => self.manual,
                FeatureFlagName::AutomaticLeaderboardCheckins => self.automatic,
            },
        )
    }
    /// Transfer the actual owned SQL future to an independently retained task.
    fn issue(
        &mut self,
        operation: impl Future<Output = ReadResult> + Send + 'static,
    ) -> Self::Read {
        let completion = Arc::new(Mutex::new(Completion {
            value: None,
            waker: None,
        }));
        let publisher = Arc::clone(&completion);
        self.state
            .lock()
            .expect("owner")
            .tasks
            .push_back(Box::new(move || {
                let value = ready_result(operation);
                let wake = {
                    let mut state = publisher.lock().expect("receipt");
                    state.value = Some(value);
                    state.waker.take()
                };
                // wake outside the completion lock
                if let Some(waker) = wake {
                    waker.wake();
                }
            }));
        Receipt(completion)
    }
}

#[derive(Clone, Copy)]
enum Operation {
    Both,
    Ssr,
    Automatic,
}

/// Match exact source start/short-circuit decisions through the actual SQL adapter.
#[test]
fn actual_public_feature_decisions_match_source() {
    // the source API starts both flags while standalone automatic reads short-circuit
    for (name, operation, manual, automatic) in [
        ("both-on", Operation::Both, ON, ON),
        ("parent-off", Operation::Both, OFF, ON),
        ("parent-kill", Operation::Both, KILLED, ON),
        ("automatic-kill", Operation::Both, ON, KILLED),
        ("parent-error", Operation::Both, Plan::Error, ON),
        ("automatic-error", Operation::Both, ON, Plan::Error),
        ("ssr-single", Operation::Ssr, ON, Plan::Error),
        (
            "automatic-short-circuit",
            Operation::Automatic,
            OFF,
            Plan::Error,
        ),
        ("automatic-sequential", Operation::Automatic, ON, ON),
    ] {
        let owner = Owner::new(manual, automatic);
        let mut effects = PublicFeatureSqlEffects::new(owner.clone());
        let result = match operation {
            Operation::Both => owner
                .settle(read_public_feature_flags(&mut effects))
                .map(|flags| {
                    format!(
                        "{},{}",
                        flags.leaderboards_enabled, flags.automatic_leaderboard_checkins_enabled
                    )
                }),
            Operation::Ssr => owner
                .settle(read_public_leaderboards_enabled(&mut effects))
                .map(|enabled| enabled.to_string()),
            Operation::Automatic => owner
                .settle(read_public_automatic_checkins_enabled(&mut effects))
                .map(|enabled| enabled.to_string()),
        };
        let result = result.unwrap_or_else(|_| "error".to_owned());
        println!("FEATURE_READ\t{name}\t{}\t{result}", owner.trace());
        // a failed waiter must not cancel the already issued sibling task
        while !owner.state.lock().expect("owner").tasks.is_empty() {
            owner.drive_one();
        }
    }
}

/// The actual API response samples WSF status only after both source reads settle.
#[test]
fn actual_feature_api_uses_current_status_and_detached_failure() {
    let owner = Owner::new(ON, ON);
    let mut effects = PublicFeatureSqlEffects::new(owner.clone());
    let response = owner.settle(respond_public_features(&mut effects, || {
        assert_eq!(owner.state.lock().expect("owner").completed, 2);
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }));
    assert_eq!(response.status, 200);
    assert_eq!(
        response.body.as_str(),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"automaticLeaderboardCheckinsEnabled":true,"leaderboardsEnabled":true}}"#
    );
    let owner = Owner::new(Plan::Error, ON);
    let mut effects = PublicFeatureSqlEffects::new(owner.clone());
    let response = owner.settle(respond_public_features(&mut effects, || WsfStatus {
        core_ready: None,
        offline: true,
        warming: None,
    }));
    assert_eq!(response.status, 500);
    assert_eq!(response.x_robots_tag, Some("noindex, noarchive"));
    assert_eq!(owner.state.lock().expect("owner").tasks.len(), 1);
    owner.drive_one();
    assert_eq!(owner.state.lock().expect("owner").completed, 2);
}

/// Altered feature creation defaults cannot acquire a transport or begin a transaction.
#[test]
fn rejects_noncanonical_flag_request_without_database_effects() {
    let request = FeatureFlagReadRequest {
        default_enabled: true,
        ..PUBLIC_FEATURE_READS[0]
    };
    let mut transport = Transport::new(FeatureFlagName::Leaderboards, ON);
    assert_eq!(
        ready_result(load_public_feature_flag(&mut transport, request)),
        Err(PublicFeatureSqlError::NoncanonicalRequest)
    );
    assert!(transport.trace.is_empty());
    let owner = Owner::new(ON, ON);
    let mut effects = PublicFeatureSqlEffects::new(owner.clone());
    let receipt = effects.start_public_flag(request);
    assert!(owner.trace().is_empty());
    assert_eq!(
        owner.settle(receipt.settle()),
        Err(PublicFeatureSqlError::NoncanonicalRequest)
    );
}

/// Settle the actual single-feature SQL owner for a higher held SSR source test.
pub(crate) fn fixture_leaderboards_enabled_from_sql_owner(enabled: bool) -> bool {
    let plan = if enabled { ON } else { OFF };
    let owner = Owner::new(plan, Plan::Error);
    let mut effects = PublicFeatureSqlEffects::new(owner.clone());
    owner
        .settle(read_public_leaderboards_enabled(&mut effects))
        .expect("actual single feature fixture")
}
