use super::*;
use crate::contract::generated_supporter::{
    SupporterEnvironment, SupporterLifecycleState, SupporterPlanInterval, SupporterStore,
};
use std::{
    collections::VecDeque,
    future::{Future, ready},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const CUSTOMER: &str = "00000000-0000-4000-8000-000000000007";
const TOKEN: &str = "00000000-0000-4000-8000-000000000009";
const GENERATION: i64 = 9_007_199_254_740_993;

/// Poll one inert fixture operation.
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

/// Construct the exact provider scope.
fn key() -> ReconcileLeaseKey {
    ReconcileLeaseKey {
        customer_id: CUSTOMER.into(),
        environment: SupporterEnvironment::Production,
        provider_project_key: "project".into(),
    }
}

/// Construct the accepted fence.
fn lease() -> ReconcileLease {
    ReconcileLease {
        generation: GENERATION,
        lease_token: TOKEN.into(),
    }
}

/// Construct one active provider subscription.
fn subscription() -> ReconcileSubscription {
    ReconcileSubscription {
        active_until_ms: Some(300),
        billing_issue_at_ms: None,
        entitlement_identifiers: vec![SUPPORTER_ENTITLEMENT_IDENTIFIER.into()],
        gives_access: true,
        id: "subscription".into(),
        lifecycle_state: SupporterLifecycleState::BillingIssue,
        plan_interval: SupporterPlanInterval::Month,
        product_identifier: "product".into(),
        provider_updated_at_ms: Some(42),
        refunded_at_ms: None,
        revoked_at_ms: None,
        starts_at_ms: Some(0),
        store: SupporterStore::PlayStore,
        will_renew: true,
    }
}

/// Construct unique provider rows in deterministic source order.
fn subscriptions(count: usize) -> Vec<ReconcileSubscription> {
    (0..count)
        .map(|index| {
            let mut row = subscription();
            row.id = format!("subscription-{index:05}");
            row
        })
        .collect()
}

#[derive(Default)]
struct State {
    trace: Vec<&'static str>,
    customer: Option<ReconcileCommitCustomer>,
    work: Option<ReconcileCommitWork>,
    sources: Vec<ReconcileStoredSubscription>,
    entitlement: Option<ReconcileCommitEntitlement>,
    statements: Vec<ReconcileCommitStatement>,
    model_times: VecDeque<i64>,
    now: i64,
    fail_execute: Option<&'static str>,
    fail_bulk_at: Option<usize>,
    bulk_count: usize,
    fail_commit: bool,
    fail_rollback: bool,
}

type Shared = Arc<Mutex<State>>;

#[derive(Clone, Default)]
struct Store(Shared);

struct Tx(Shared);

/// Classify one mutation using its closed SQL prefix.
fn mutation_kind(sql: &str) -> &'static str {
    // deletion precedes both insert kinds
    if sql.starts_with("DELETE") {
        "delete"
    // source insert has its own model clock
    } else if sql.starts_with(r#"INSERT INTO "SupporterSubscriptions""#) {
        "bulk"
    // entitlement upsert is always issued
    } else if sql.starts_with(r#"INSERT INTO "SupporterEntitlements""#) {
        "upsert"
    // only changed projections update the customer
    } else if sql.starts_with(r#"UPDATE "SupporterCustomers""#) {
        "revision"
    } else {
        "complete"
    }
}

impl SupporterReconcileCommitTransaction for Tx {
    type Error = &'static str;

    // lock the actual customer key first
    fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        customer_id: &'a str,
    ) -> impl Future<Output = Result<Option<ReconcileCommitCustomer>, Self::Error>> + Send + 'a
    {
        assert_eq!(sql, LOCK_CUSTOMER_SQL);
        assert_eq!(customer_id, CUSTOMER);
        let mut state = self.0.lock().unwrap();
        state.trace.push("customer");
        ready(Ok(state.customer.clone()))
    }

    // always lock work even when the customer is missing
    fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        observed: &'a ReconcileLeaseKey,
    ) -> impl Future<Output = Result<Option<ReconcileCommitWork>, Self::Error>> + Send + 'a {
        assert_eq!(sql, LOCK_WORK_SQL);
        assert_eq!(*observed, key());
        let mut state = self.0.lock().unwrap();
        state.trace.push("work");
        ready(Ok(state.work.clone()))
    }

    // retain all current source comparison values
    fn lock_subscriptions<'a>(
        &'a mut self,
        sql: &'static str,
        observed: &'a ReconcileLeaseKey,
    ) -> impl Future<Output = Result<Vec<ReconcileStoredSubscription>, Self::Error>> + Send + 'a
    {
        assert_eq!(sql, LOCK_SUBSCRIPTIONS_SQL);
        assert_eq!(*observed, key());
        let mut state = self.0.lock().unwrap();
        state.trace.push("sources");
        ready(Ok(state.sources.clone()))
    }

    // fixture identifiers use source-compatible lexical ordering
    fn locale_compare(&mut self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }

    // record each exact prepared mutation
    fn execute(
        &mut self,
        statement: ReconcileCommitStatement,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let kind = mutation_kind(&statement.sql);
        let mut state = self.0.lock().unwrap();
        state.trace.push(kind);
        state.statements.push(statement);
        // count each bounded bulk statement before selecting its injected failure
        if kind == "bulk" {
            state.bulk_count += 1;
        }
        let failed = state.fail_execute == Some(kind)
            || (kind == "bulk" && state.fail_bulk_at == Some(state.bulk_count));
        // inject only the selected mutation failure
        ready(if failed { Err(kind) } else { Ok(()) })
    }

    // retain one source model sample per model operation
    fn model_timestamp_millis(&mut self) -> i64 {
        let mut state = self.0.lock().unwrap();
        state.trace.push("model");
        state.model_times.pop_front().unwrap_or(123)
    }

    // source Date occurs after replacement
    fn source_now_millis(&mut self) -> i64 {
        let mut state = self.0.lock().unwrap();
        state.trace.push("clock");
        state.now
    }

    // lock the exact entitlement after the source clock
    fn lock_entitlement<'a>(
        &'a mut self,
        sql: &'static str,
        observed: &'a ReconcileLeaseKey,
        entitlement_identifier: &'static str,
    ) -> impl Future<Output = Result<Option<ReconcileCommitEntitlement>, Self::Error>> + Send + 'a
    {
        assert_eq!(sql, LOCK_ENTITLEMENT_SQL);
        assert_eq!(*observed, key());
        assert_eq!(entitlement_identifier, SUPPORTER_ENTITLEMENT_IDENTIFIER);
        let mut state = self.0.lock().unwrap();
        state.trace.push("entitlement");
        ready(Ok(state.entitlement.clone()))
    }

    // settle exactly one transaction commit
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().unwrap();
        state.trace.push("commit");
        ready(if state.fail_commit {
            Err("commit")
        } else {
            Ok(())
        })
    }

    // retire ambiguous commit state
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0.lock().unwrap().trace.push("retire-commit");
        ready(Ok(()))
    }

    // roll back one callback failure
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

impl SupporterReconcileCommitStore for Store {
    type Error = &'static str;
    type Transaction = Tx;

    // open one retained transaction
    fn begin_commit(&mut self) -> impl Future<Output = Result<Tx, Self::Error>> + Send {
        self.0.lock().unwrap().trace.push("begin");
        ready(Ok(Tx(self.0.clone())))
    }
}

/// Build one admitted running work fixture.
fn work(requested_generation: i64) -> ReconcileCommitWork {
    ReconcileCommitWork {
        claimed_generation: GENERATION,
        completed_at_ms: None,
        completed_generation: GENERATION - 1,
        error_code: Some("old-error".into()),
        lease_expires_at_ms: Some(70_000),
        lease_token: Some(TOKEN.into()),
        requested_generation,
        state: "running".into(),
    }
}

/// Build one complete successful fixture.
fn fixture(requested_generation: i64) -> Store {
    let store = Store::default();
    {
        let mut state = store.0.lock().unwrap();
        state.customer = Some(ReconcileCommitCustomer {
            runtime_projection_generation: 9_007_199_254_740_995,
        });
        state.work = Some(work(requested_generation));
        state.now = 100;
        state.model_times = VecDeque::from([123, 123, 123, 123]);
    }
    store
}

/// Encode one closed fixture string as JSON.
fn json_string(value: &str) -> String {
    let mut output = String::from("\"");
    // escape only JSON syntax encountered by SQL and fixture text
    for character in value.chars() {
        // preserve valid JSON escapes
        match character {
            '\\' => output.push_str("\\\\"),
            '"' => output.push_str("\\\""),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            item => output.push(item),
        }
    }
    output.push('"');
    output
}

/// Encode one typed bind in the oracle's comparison representation.
fn bind_json(bind: &ReconcileCommitBind) -> String {
    match bind {
        ReconcileCommitBind::Bigint(value) => json_string(&value.to_string()),
        ReconcileCommitBind::Boolean(value) => value.to_string(),
        ReconcileCommitBind::DateMillis(value) | ReconcileCommitBind::Integer(value) => {
            value.to_string()
        }
        ReconcileCommitBind::Null => "null".into(),
        ReconcileCommitBind::Text(value) => json_string(value),
    }
}

/// Emit one prepared candidate statement for direct installed SQL comparison.
fn emit(label: &str, kind: &str, statement: &ReconcileCommitStatement) {
    let binds = statement
        .binds
        .iter()
        .map(bind_json)
        .collect::<Vec<_>>()
        .join(",");
    println!(
        "SUPPORTER_COMMIT_SQL\t{label}:{kind}\t{}\t[{binds}]",
        json_string(&statement.sql)
    );
}

/// Construct one prepared lock statement from its accepted query and arguments.
fn lock_statement(sql: &'static str, binds: Vec<ReconcileCommitBind>) -> ReconcileCommitStatement {
    ReconcileCommitStatement {
        sql: sql.into(),
        binds,
    }
}

/// Emit fixed locks around the recorded mutation subsequence.
fn emit_observed_branch(label: &str, state: &State, has_bulk: bool, has_revision: bool) {
    emit(
        label,
        "customer",
        &lock_statement(
            LOCK_CUSTOMER_SQL,
            vec![ReconcileCommitBind::Text(CUSTOMER.into())],
        ),
    );
    emit(
        label,
        "work",
        &lock_statement(LOCK_WORK_SQL, scope_binds(&key())),
    );
    emit(
        label,
        "sources",
        &lock_statement(LOCK_SUBSCRIPTIONS_SQL, scope_binds(&key())),
    );
    let mut mutation = 0;
    emit(label, "delete", &state.statements[mutation]);
    mutation += 1;
    // only nonempty source snapshots issue bulkCreate
    if has_bulk {
        emit(label, "bulk", &state.statements[mutation]);
        mutation += 1;
    }
    let mut entitlement_binds = vec![
        ReconcileCommitBind::Text(CUSTOMER.into()),
        ReconcileCommitBind::Text(SUPPORTER_ENTITLEMENT_IDENTIFIER.into()),
    ];
    entitlement_binds.extend(scope_binds(&key()).into_iter().skip(1));
    emit(
        label,
        "entitlement",
        &lock_statement(LOCK_ENTITLEMENT_SQL, entitlement_binds),
    );
    emit(label, "upsert", &state.statements[mutation]);
    mutation += 1;
    // only changed comparisons advance the customer revision
    if has_revision {
        emit(label, "revision", &state.statements[mutation]);
        mutation += 1;
    }
    emit(label, "complete", &state.statements[mutation]);
}

#[test]
fn changed_projection_replaces_scope_and_advances_precise_revision() {
    let mut store = fixture(GENERATION + 1);
    assert!(
        run(commit_supporter_reconcile(
            &mut store,
            &key(),
            &lease(),
            &[subscription()]
        ))
        .unwrap()
    );
    let state = store.0.lock().unwrap();
    assert_eq!(
        state.trace,
        [
            "begin",
            "customer",
            "work",
            "sources",
            "delete",
            "model",
            "bulk",
            "clock",
            "entitlement",
            "model",
            "upsert",
            "model",
            "revision",
            "model",
            "complete",
            "commit"
        ]
    );
    assert_eq!(state.statements.len(), 5);
    assert_eq!(state.statements[0].sql, DELETE_SUBSCRIPTIONS_SQL);
    assert_eq!(state.statements[1].binds.len(), 17);
    assert_eq!(
        state.statements[1].binds,
        [
            ReconcileCommitBind::Null,
            ReconcileCommitBind::DateMillis(300),
            ReconcileCommitBind::Text(CUSTOMER.into()),
            ReconcileCommitBind::Text("production".into()),
            ReconcileCommitBind::Text("billing-issue".into()),
            ReconcileCommitBind::Text("month".into()),
            ReconcileCommitBind::Text("product".into()),
            ReconcileCommitBind::Text("project".into()),
            ReconcileCommitBind::Text("subscription".into()),
            ReconcileCommitBind::DateMillis(42),
            ReconcileCommitBind::Null,
            ReconcileCommitBind::Null,
            ReconcileCommitBind::DateMillis(0),
            ReconcileCommitBind::Text("play_store".into()),
            ReconcileCommitBind::Boolean(true),
            ReconcileCommitBind::DateMillis(123),
            ReconcileCommitBind::DateMillis(123)
        ]
    );
    assert_eq!(state.statements[2].sql, UPSERT_ENTITLEMENT_SQL);
    assert_eq!(
        state.statements[2].binds,
        [
            ReconcileCommitBind::Text("active".into()),
            ReconcileCommitBind::DateMillis(300),
            ReconcileCommitBind::Text(CUSTOMER.into()),
            ReconcileCommitBind::Text(SUPPORTER_ENTITLEMENT_IDENTIFIER.into()),
            ReconcileCommitBind::Text("production".into()),
            ReconcileCommitBind::DateMillis(100),
            ReconcileCommitBind::DateMillis(100),
            ReconcileCommitBind::Text("billing-issue".into()),
            ReconcileCommitBind::Text("play_store".into()),
            ReconcileCommitBind::Text("project".into()),
            ReconcileCommitBind::Bigint(GENERATION),
            ReconcileCommitBind::Integer(1),
            ReconcileCommitBind::DateMillis(123),
            ReconcileCommitBind::DateMillis(123)
        ]
    );
    assert_eq!(
        state.statements[3].binds,
        [
            ReconcileCommitBind::Bigint(9_007_199_254_740_996),
            ReconcileCommitBind::DateMillis(123),
            ReconcileCommitBind::Text(CUSTOMER.into())
        ]
    );
    assert_eq!(
        state.statements[4].binds,
        [
            ReconcileCommitBind::DateMillis(100),
            ReconcileCommitBind::Bigint(GENERATION),
            ReconcileCommitBind::Null,
            ReconcileCommitBind::Null,
            ReconcileCommitBind::Null,
            ReconcileCommitBind::Text("pending".into()),
            ReconcileCommitBind::DateMillis(123),
            ReconcileCommitBind::Text(CUSTOMER.into()),
            ReconcileCommitBind::Text("production".into()),
            ReconcileCommitBind::Text("project".into())
        ]
    );
}

#[test]
fn unchanged_comparison_still_replaces_sources_without_revision() {
    let mut store = fixture(GENERATION);
    let mut old = subscription();
    old.provider_updated_at_ms = Some(1);
    {
        let mut state = store.0.lock().unwrap();
        state.sources = vec![old.stored()];
        state.entitlement = Some(ReconcileCommitEntitlement {
            access_state: SupporterAccessState::Active,
            active_until_ms: Some(300),
            lifecycle_state: SupporterLifecycleState::BillingIssue,
            primary_store: Some(SupporterStore::PlayStore),
            source_count: 1,
        });
    }
    assert!(
        run(commit_supporter_reconcile(
            &mut store,
            &key(),
            &lease(),
            &[subscription()]
        ))
        .unwrap()
    );
    let state = store.0.lock().unwrap();
    assert_eq!(
        state.trace,
        [
            "begin",
            "customer",
            "work",
            "sources",
            "delete",
            "model",
            "bulk",
            "clock",
            "entitlement",
            "model",
            "upsert",
            "model",
            "complete",
            "commit"
        ]
    );
    assert_eq!(state.statements.len(), 4);
    assert!(
        !state
            .statements
            .iter()
            .any(|statement| statement.sql == UPDATE_CUSTOMER_REVISION_SQL)
    );
    assert_eq!(
        state.statements.last().unwrap().binds[5],
        ReconcileCommitBind::Text("idle".into())
    );
}

#[test]
fn empty_snapshot_skips_bulk_clock_but_upserts_and_completes() {
    let mut store = fixture(GENERATION);
    assert!(
        run(commit_supporter_reconcile(
            &mut store,
            &key(),
            &lease(),
            &[]
        ))
        .unwrap()
    );
    let state = store.0.lock().unwrap();
    assert_eq!(
        state.trace,
        [
            "begin",
            "customer",
            "work",
            "sources",
            "delete",
            "clock",
            "entitlement",
            "model",
            "upsert",
            "model",
            "revision",
            "model",
            "complete",
            "commit"
        ]
    );
    assert_eq!(state.statements.len(), 4);
    assert_eq!(
        &state.statements[1].binds[..2],
        [
            ReconcileCommitBind::Text("inactive".into()),
            ReconcileCommitBind::Null
        ]
    );
}

#[test]
fn emits_all_prepared_rows_for_installed_sql_oracle_comparison() {
    let mut changed = fixture(GENERATION + 1);
    assert!(
        run(commit_supporter_reconcile(
            &mut changed,
            &key(),
            &lease(),
            &[subscription()]
        ))
        .unwrap()
    );
    emit_observed_branch("changed", &changed.0.lock().unwrap(), true, true);

    let mut unchanged = fixture(GENERATION);
    let mut old = subscription();
    old.provider_updated_at_ms = Some(1);
    {
        let mut state = unchanged.0.lock().unwrap();
        state.sources = vec![old.stored()];
        state.entitlement = Some(ReconcileCommitEntitlement {
            access_state: SupporterAccessState::Active,
            active_until_ms: Some(300),
            lifecycle_state: SupporterLifecycleState::BillingIssue,
            primary_store: Some(SupporterStore::PlayStore),
            source_count: 1,
        });
    }
    assert!(
        run(commit_supporter_reconcile(
            &mut unchanged,
            &key(),
            &lease(),
            &[subscription()]
        ))
        .unwrap()
    );
    emit_observed_branch("unchanged", &unchanged.0.lock().unwrap(), true, false);

    let mut empty = fixture(GENERATION);
    assert!(
        run(commit_supporter_reconcile(
            &mut empty,
            &key(),
            &lease(),
            &[]
        ))
        .unwrap()
    );
    emit_observed_branch("empty", &empty.0.lock().unwrap(), false, true);
}

#[test]
fn stale_or_missing_fence_commits_both_locks_without_source_reads() {
    let mut stale = fixture(GENERATION);
    stale.0.lock().unwrap().work.as_mut().unwrap().lease_token = Some("stale".into());
    assert!(
        !run(commit_supporter_reconcile(
            &mut stale,
            &key(),
            &lease(),
            &[subscription()]
        ))
        .unwrap()
    );
    assert_eq!(
        stale.0.lock().unwrap().trace,
        ["begin", "customer", "work", "commit"]
    );
    let mut missing = fixture(GENERATION);
    missing.0.lock().unwrap().customer = None;
    assert!(
        !run(commit_supporter_reconcile(
            &mut missing,
            &key(),
            &lease(),
            &[subscription()]
        ))
        .unwrap()
    );
    assert_eq!(
        missing.0.lock().unwrap().trace,
        ["begin", "customer", "work", "commit"]
    );
}

#[test]
fn callback_and_ambiguous_commit_failures_preserve_terminal_evidence() {
    let mut callback = fixture(GENERATION);
    {
        let mut state = callback.0.lock().unwrap();
        state.fail_execute = Some("delete");
        state.fail_rollback = true;
    }
    assert_eq!(
        run(commit_supporter_reconcile(
            &mut callback,
            &key(),
            &lease(),
            &[subscription()]
        )),
        Err(ReconcileCommitError::Callback {
            cause: ReconcileCommitCallbackError::Delete("delete"),
            rollback: ReconcileCommitRollback::Failed {
                error: "rollback",
                retirement: Ok(())
            }
        })
    );
    assert_eq!(
        &callback.0.lock().unwrap().trace[4..],
        ["delete", "rollback", "retire-rollback"]
    );
    let mut commit = fixture(GENERATION);
    commit.0.lock().unwrap().fail_commit = true;
    assert_eq!(
        run(commit_supporter_reconcile(
            &mut commit,
            &key(),
            &lease(),
            &[]
        )),
        Err(ReconcileCommitError::Commit {
            error: "commit",
            retirement: Ok(())
        })
    );
    assert_eq!(
        &commit.0.lock().unwrap().trace[13..],
        ["commit", "retire-commit"]
    );
}

#[test]
fn bulk_binds_keep_provider_order_while_comparison_sorting_stays_private() {
    let mut store = fixture(GENERATION);
    let mut second = subscription();
    second.id = "z-source".into();
    second.product_identifier = "second".into();
    let mut first = subscription();
    first.id = "a-source".into();
    first.product_identifier = "first".into();
    assert!(
        run(commit_supporter_reconcile(
            &mut store,
            &key(),
            &lease(),
            &[second, first]
        ))
        .unwrap()
    );
    let state = store.0.lock().unwrap();
    let bulk = &state.statements[1];
    assert!(bulk.sql.contains("VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17),($18,$19,$20,$21,$22,$23,$24,$25,$26,$27,$28,$29,$30,$31,$32,$33,$34)"));
    assert_eq!(
        (
            &bulk.binds[6],
            &bulk.binds[8],
            &bulk.binds[23],
            &bulk.binds[25]
        ),
        (
            &ReconcileCommitBind::Text("second".into()),
            &ReconcileCommitBind::Text("z-source".into()),
            &ReconcileCommitBind::Text("first".into()),
            &ReconcileCommitBind::Text("a-source".into())
        )
    );
}

#[test]
fn bulk_parameter_boundary_uses_one_clock_and_resets_each_chunk() {
    let exact_rows = subscriptions(MAX_SUBSCRIPTIONS_PER_INSERT);
    let mut exact = fixture(GENERATION);
    assert!(
        run(commit_supporter_reconcile(
            &mut exact,
            &key(),
            &lease(),
            &exact_rows
        ))
        .unwrap()
    );
    {
        let state = exact.0.lock().unwrap();
        let bulks = state
            .statements
            .iter()
            .filter(|statement| mutation_kind(&statement.sql) == "bulk")
            .collect::<Vec<_>>();
        assert_eq!(bulks.len(), 1);
        assert_eq!(bulks[0].binds.len(), POSTGRES_MAX_BIND_PARAMETERS);
        assert_eq!(
            state
                .trace
                .iter()
                .filter(|event| **event == "model")
                .count(),
            4
        );
    }

    let split_rows = subscriptions(MAX_SUBSCRIPTIONS_PER_INSERT + 1);
    let mut split = fixture(GENERATION);
    assert!(
        run(commit_supporter_reconcile(
            &mut split,
            &key(),
            &lease(),
            &split_rows
        ))
        .unwrap()
    );
    let state = split.0.lock().unwrap();
    let bulks = state
        .statements
        .iter()
        .filter(|statement| mutation_kind(&statement.sql) == "bulk")
        .collect::<Vec<_>>();
    assert_eq!(bulks.len(), 2);
    assert_eq!(
        [bulks[0].binds.len(), bulks[1].binds.len()],
        [POSTGRES_MAX_BIND_PARAMETERS, SUBSCRIPTION_BINDS_PER_ROW]
    );
    assert_eq!(
        bulks[0].binds[MAX_SUBSCRIPTIONS_PER_INSERT * SUBSCRIPTION_BINDS_PER_ROW - 9],
        ReconcileCommitBind::Text("subscription-03854".into())
    );
    assert_eq!(
        bulks[1].binds[8],
        ReconcileCommitBind::Text("subscription-03855".into())
    );
    assert!(
        bulks[1].sql.contains(
            "VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17) RETURNING"
        )
    );
    assert_eq!(
        state
            .trace
            .iter()
            .filter(|event| **event == "model")
            .count(),
        4
    );
}

#[test]
fn ten_thousand_rows_keep_order_with_one_bulk_model_timestamp() {
    let rows = subscriptions(10_000);
    let mut store = fixture(GENERATION);
    assert!(
        run(commit_supporter_reconcile(
            &mut store,
            &key(),
            &lease(),
            &rows
        ))
        .unwrap()
    );
    let state = store.0.lock().unwrap();
    let bulks = state
        .statements
        .iter()
        .filter(|statement| mutation_kind(&statement.sql) == "bulk")
        .collect::<Vec<_>>();
    assert_eq!(bulks.len(), 3);
    assert_eq!(
        bulks
            .iter()
            .map(|statement| statement.binds.len())
            .collect::<Vec<_>>(),
        [65_535, 65_535, 38_930]
    );
    assert_eq!(
        [&bulks[0].binds[8], &bulks[1].binds[8], &bulks[2].binds[8]],
        [
            &ReconcileCommitBind::Text("subscription-00000".into()),
            &ReconcileCommitBind::Text("subscription-03855".into()),
            &ReconcileCommitBind::Text("subscription-07710".into())
        ]
    );
    assert_eq!(
        state
            .trace
            .iter()
            .filter(|event| **event == "model")
            .count(),
        4
    );
}

#[test]
fn later_bulk_failure_rolls_back_the_entire_scoped_replacement() {
    let rows = subscriptions(MAX_SUBSCRIPTIONS_PER_INSERT + 1);
    let mut store = fixture(GENERATION);
    store.0.lock().unwrap().fail_bulk_at = Some(2);
    assert_eq!(
        run(commit_supporter_reconcile(
            &mut store,
            &key(),
            &lease(),
            &rows
        )),
        Err(ReconcileCommitError::Callback {
            cause: ReconcileCommitCallbackError::Bulk("bulk"),
            rollback: ReconcileCommitRollback::Complete
        })
    );
    let state = store.0.lock().unwrap();
    assert_eq!(
        state.trace,
        [
            "begin", "customer", "work", "sources", "delete", "model", "bulk", "bulk", "rollback"
        ]
    );
    assert_eq!(state.bulk_count, 2);
    assert!(!state.trace.contains(&"clock"));
    assert!(!state.trace.contains(&"commit"));
}

#[test]
fn completion_omits_unchanged_fields_but_clears_the_matching_lease() {
    let mut store = fixture(GENERATION);
    {
        let mut state = store.0.lock().unwrap();
        let work = state.work.as_mut().unwrap();
        work.completed_at_ms = Some(100);
        work.completed_generation = GENERATION;
        work.error_code = None;
        work.lease_expires_at_ms = None;
        work.state = "idle".into();
        state.sources = vec![subscription().stored()];
        state.entitlement = Some(ReconcileCommitEntitlement {
            access_state: SupporterAccessState::Active,
            active_until_ms: Some(300),
            lifecycle_state: SupporterLifecycleState::BillingIssue,
            primary_store: Some(SupporterStore::PlayStore),
            source_count: 1,
        });
    }
    assert!(
        run(commit_supporter_reconcile(
            &mut store,
            &key(),
            &lease(),
            &[subscription()]
        ))
        .unwrap()
    );
    let state = store.0.lock().unwrap();
    let complete = state.statements.last().unwrap();
    assert_eq!(
        complete.sql,
        r#"UPDATE "SupporterReconcileWorks" SET "leaseToken"=$1,"updatedAt"=$2 WHERE "customerId" = $3 AND "environment" = $4 AND "providerProjectKey" = $5"#
    );
    assert_eq!(
        complete.binds,
        [
            ReconcileCommitBind::Null,
            ReconcileCommitBind::DateMillis(123),
            ReconcileCommitBind::Text(CUSTOMER.into()),
            ReconcileCommitBind::Text("production".into()),
            ReconcileCommitBind::Text("project".into())
        ]
    );
}

#[test]
fn invalid_persisted_provider_date_rolls_back_after_bulk_model_sample() {
    let mut store = fixture(GENERATION);
    let mut invalid = subscription();
    invalid.provider_updated_at_ms = Some(MAX_JS_DATE_MILLIS + 1);
    assert_eq!(
        run(commit_supporter_reconcile(
            &mut store,
            &key(),
            &lease(),
            &[invalid]
        )),
        Err(ReconcileCommitError::Callback {
            cause: ReconcileCommitCallbackError::Projection(ReconcileProjectionError::InvalidDate),
            rollback: ReconcileCommitRollback::Complete
        })
    );
    assert_eq!(
        &store.0.lock().unwrap().trace[3..],
        ["sources", "delete", "model", "rollback"]
    );
}

type Outcome = Result<bool, ReconcileCommitError<&'static str>>;
type Held = std::pin::Pin<Box<dyn Future<Output = Outcome> + Send>>;

struct Sink(Shared);

impl SupporterReconcileCommitTerminal<&'static str> for Sink {
    // terminal evidence survives observer release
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

impl SupporterReconcileCommitTaskOwner for Owner {
    type Store = Store;
    type Terminal = Sink;
    type Receipt = std::future::Pending<Outcome>;

    // clone the retained fixture store
    fn store(&self) -> Store {
        self.store.clone()
    }

    // reserve one independent terminal sink
    fn terminal(&self, observed: &ReconcileLeaseKey) -> Sink {
        assert_eq!(*observed, key());
        Sink(self.store.0.clone())
    }

    // hold the operation independently of the receipt
    fn issue(&self, operation: impl Future<Output = Outcome> + Send + 'static) -> Self::Receipt {
        *self.held.lock().unwrap() = Some(Box::pin(operation));
        std::future::pending()
    }
}

#[test]
fn dropped_receipt_does_not_cancel_owned_commit_or_terminal_sink() {
    let owner = Owner {
        store: fixture(GENERATION),
        held: Mutex::default(),
    };
    let receipt = start_supporter_reconcile_commit(&owner, key(), lease(), vec![]);
    drop(receipt);
    let operation = owner.held.lock().unwrap().take().unwrap();
    assert!(run(operation).unwrap());
    assert_eq!(
        owner.store.0.lock().unwrap().trace.last(),
        Some(&"terminal")
    );
}
