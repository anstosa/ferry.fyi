use super::*;
use crate::persistence::{
    revenuecat_subscription_normalization::RevenueCatScalarRuntime,
    revenuecat_subscriptions_source::{RevenueCatListRequest, RevenueCatListResponse},
    supporter_reconcile_commit::{
        ReconcileCommitCustomer, ReconcileCommitEntitlement, ReconcileCommitStatement,
        ReconcileCommitWork, SupporterReconcileCommitTransaction,
    },
    supporter_reconcile_lease::{
        FAIL_WORK_SQL, LOCK_WORK_SQL, LeaseFailureError, ReconcileRunCause, ReconcileRunError,
        run_supporter_reconcile,
    },
    supporter_reconcile_projection::ReconcileStoredSubscription,
    supporter_runtime_read::AuthorityJson,
};
use std::{
    cmp::Ordering,
    future::{Future, ready},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const CUSTOMER: &str = "00000000-0000-4000-8000-000000000007";
const TOKEN: &str = "00000000-0000-4000-8000-000000000009";
type Trace = Arc<Mutex<Vec<&'static str>>>;

/// Poll only immediately settled fixture source work.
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
/// Construct the exact fixture scope.
fn key() -> ReconcileLeaseKey {
    ReconcileLeaseKey {
        customer_id: CUSTOMER.into(),
        environment: SupporterEnvironment::Production,
        provider_project_key: "project".into(),
    }
}

struct LeaseStore {
    trace: Trace,
    unclaimed: bool,
    fail_failure: bool,
}
struct LeaseTx {
    trace: Trace,
    unclaimed: bool,
}
impl ReconcileLeaseTransaction for LeaseTx {
    type Error = &'static str;
    // exact scoped source lock
    fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        observed: &'a ReconcileLeaseKey,
    ) -> impl Future<Output = Result<Option<ReconcileLeaseRow>, Self::Error>> + Send {
        assert_eq!(sql, LOCK_WORK_SQL);
        assert_eq!(observed, &key());
        self.trace.lock().unwrap().push("lease-lock");
        ready(Ok((!self.unclaimed).then(|| ReconcileLeaseRow {
            attempt_count: 0,
            claimed_generation: 0,
            completed_generation: 4,
            requested_generation: 5,
            lease_expires_at_ms: None,
            lease_token: None,
            started_at_ms: None,
            state: "pending".into(),
        })))
    }
    // first source clock
    fn now_millis(&mut self) -> i64 {
        self.trace.lock().unwrap().push("lease-clock");
        0
    }
    // held UUID
    fn random_uuid_v4(&mut self) -> Result<String, Self::Error> {
        self.trace.lock().unwrap().push("lease-uuid");
        Ok(TOKEN.into())
    }
    // model clock distinct from now
    fn model_timestamp_millis(&mut self) -> i64 {
        self.trace.lock().unwrap().push("lease-model");
        1
    }
    // preserve actual dirty claim
    fn update_work(
        &mut self,
        update: LeaseUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert!(update.binds.contains(&LeaseBind::Bigint(5)));
        self.trace.lock().unwrap().push("lease-update");
        ready(Ok(()))
    }
    // settle claimed lease before provider starts
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.lock().unwrap().push("lease-commit");
        ready(Ok(()))
    }
    // unexpected fixture retirement remains explicit
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected retirement"))
    }
    // unexpected fixture callback rollback remains explicit
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected rollback"))
    }
    // unexpected fixture retirement remains explicit
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected retirement"))
    }
}
impl ReconcileLeaseStore for LeaseStore {
    type Error = &'static str;
    type Transaction = LeaseTx;
    // begin only the original lease transaction
    fn begin_lease(&mut self) -> impl Future<Output = Result<LeaseTx, Self::Error>> + Send {
        self.trace.lock().unwrap().push("lease-begin");
        ready(Ok(LeaseTx {
            trace: self.trace.clone(),
            unclaimed: self.unclaimed,
        }))
    }
    // source failure clock
    fn failure_now_millis(&mut self) -> i64 {
        self.trace.lock().unwrap().push("failure-clock");
        100
    }
    // standalone failure model clock
    fn failure_model_timestamp_millis(&mut self) -> i64 {
        self.trace.lock().unwrap().push("failure-model");
        101
    }
    // exact failed runner's fence
    fn fail_work(
        &mut self,
        sql: &'static str,
        binds: Vec<LeaseBind>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(sql, FAIL_WORK_SQL);
        assert!(binds.contains(&LeaseBind::Text(TOKEN.into())));
        self.trace.lock().unwrap().push("failure-update");
        ready(if self.fail_failure {
            Err("failure")
        } else {
            Ok(())
        })
    }
}

struct Provider {
    trace: Trace,
    status: u16,
}
struct ProviderResponse {
    trace: Trace,
    status: u16,
}
impl RevenueCatListResponse for ProviderResponse {
    type Error = &'static str;
    // actual provider header status
    fn status(&self) -> u16 {
        self.status
    }
    // decoded minimal source subscription
    fn json(self) -> impl Future<Output = Result<AuthorityJson, Self::Error>> + Send {
        self.trace.lock().unwrap().push("provider-json");
        let row = AuthorityJson::Object(vec![
            ("id".into(), AuthorityJson::String("subscription".into())),
            ("product_id".into(), AuthorityJson::String("month".into())),
        ]);
        ready(Ok(AuthorityJson::Object(vec![(
            "items".into(),
            AuthorityJson::Array(vec![row]),
        )])))
    }
}
impl RevenueCatScalarRuntime for Provider {
    type Error = &'static str;
    // preserve fixture primitive source coercion
    fn js_string(&mut self, value: Option<&AuthorityJson>) -> Result<String, Self::Error> {
        Ok(match value {
            None => "undefined".into(),
            Some(AuthorityJson::String(value)) => value.clone(),
            Some(AuthorityJson::Null) => "null".into(),
            _ => panic!("unexpected fixture scalar"),
        })
    }
    // no fixture serialized dates
    fn date_parse_millis(&mut self, _: &str) -> Option<i64> {
        panic!("unexpected date parse")
    }
}
impl RevenueCatSubscriptionSource for Provider {
    type Response = ProviderResponse;
    // independently read held project
    fn project_id_value(&mut self) -> Option<String> {
        self.trace.lock().unwrap().push("provider-project");
        Some("project".into())
    }
    // independently read synthetic credential
    fn secret_value(&mut self) -> Option<String> {
        self.trace.lock().unwrap().push("provider-secret");
        Some("synthetic-fixture".into())
    }
    // exact provider list path uses selected customer and environment
    fn fetch(
        &mut self,
        request: RevenueCatListRequest,
    ) -> impl Future<Output = Result<Self::Response, Self::Error>> + Send {
        assert_eq!(
            request.url,
            format!(
                "https://api.revenuecat.com/v2/projects/project/customers/{CUSTOMER}/subscriptions?environment=production&limit=100"
            )
        );
        self.trace.lock().unwrap().push("provider-fetch");
        ready(Ok(ProviderResponse {
            trace: self.trace.clone(),
            status: self.status,
        }))
    }
    // no cursor in fixture response
    fn starting_after_from_url(&mut self, _: &str, _: &'static str) -> Option<String> {
        panic!("unexpected cursor")
    }
}

struct CommitStore {
    trace: Trace,
    stale: bool,
    fail_delete: bool,
}
struct CommitTx {
    trace: Trace,
    stale: bool,
    fail_delete: bool,
}
impl SupporterReconcileCommitStore for CommitStore {
    type Error = &'static str;
    type Transaction = CommitTx;
    // start the actual fenced commit only after normalization
    fn begin_commit(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.trace.lock().unwrap().push("projection-begin");
        ready(Ok(CommitTx {
            trace: self.trace.clone(),
            stale: self.stale,
            fail_delete: self.fail_delete,
        }))
    }
}
impl SupporterReconcileCommitTransaction for CommitTx {
    type Error = &'static str;
    // lock the exact customer before the work fence
    fn lock_customer<'a>(
        &'a mut self,
        _: &'static str,
        id: &'a str,
    ) -> impl Future<Output = Result<Option<ReconcileCommitCustomer>, Self::Error>> + Send {
        assert_eq!(id, CUSTOMER);
        self.trace.lock().unwrap().push("projection-customer");
        ready(Ok(Some(ReconcileCommitCustomer {
            runtime_projection_generation: 2,
        })))
    }
    // read either exact admitted fence or a later runner's generation
    fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        observed: &'a ReconcileLeaseKey,
    ) -> impl Future<Output = Result<Option<ReconcileCommitWork>, Self::Error>> + Send {
        assert_eq!(sql, LOCK_WORK_SQL);
        assert_eq!(observed, &key());
        self.trace.lock().unwrap().push("projection-work");
        ready(Ok(Some(ReconcileCommitWork {
            claimed_generation: if self.stale { 6 } else { 5 },
            completed_at_ms: None,
            completed_generation: 4,
            error_code: None,
            lease_expires_at_ms: Some(60000),
            lease_token: Some(TOKEN.into()),
            requested_generation: 5,
            state: "running".into(),
        })))
    }
    // preserve the current empty locked source set
    fn lock_subscriptions<'a>(
        &'a mut self,
        _: &'static str,
        observed: &'a ReconcileLeaseKey,
    ) -> impl Future<Output = Result<Vec<ReconcileStoredSubscription>, Self::Error>> + Send {
        assert_eq!(observed, &key());
        self.trace.lock().unwrap().push("projection-sources");
        ready(Ok(vec![]))
    }
    // source comparison has at most one row in this fixture
    fn locale_compare(&mut self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }
    // record actual prepared mutations and fail only the selected deletion
    fn execute(
        &mut self,
        statement: ReconcileCommitStatement,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let label = if statement.sql.starts_with("DELETE") {
            "projection-delete"
        } else if statement
            .sql
            .starts_with(r#"INSERT INTO "SupporterSubscriptions""#)
        {
            "projection-bulk"
        } else if statement
            .sql
            .starts_with(r#"INSERT INTO "SupporterEntitlements""#)
        {
            "projection-upsert"
        } else if statement.sql.contains(r#"UPDATE "SupporterCustomers""#) {
            "projection-revision"
        } else {
            "projection-complete"
        };
        self.trace.lock().unwrap().push(label);
        ready(if label == "projection-delete" && self.fail_delete {
            Err("delete")
        } else {
            Ok(())
        })
    }
    // model clock is sampled after each source operation's guard
    fn model_timestamp_millis(&mut self) -> i64 {
        self.trace.lock().unwrap().push("projection-model");
        123
    }
    // source Date sampled only after replacement
    fn source_now_millis(&mut self) -> i64 {
        self.trace.lock().unwrap().push("projection-clock");
        100
    }
    // lock exact entitlement after replacement
    fn lock_entitlement<'a>(
        &'a mut self,
        _: &'static str,
        observed: &'a ReconcileLeaseKey,
        id: &'static str,
    ) -> impl Future<Output = Result<Option<ReconcileCommitEntitlement>, Self::Error>> + Send {
        assert_eq!(observed, &key());
        assert_eq!(id, "ferry_fyi_supporter");
        self.trace.lock().unwrap().push("projection-entitlement");
        ready(Ok(None))
    }
    // settle actual fenced transaction
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.lock().unwrap().push("projection-commit");
        ready(Ok(()))
    }
    // unexpected fixture ambiguous commit remains explicit
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected retirement"))
    }
    // roll back the actual failed replacement
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.lock().unwrap().push("projection-rollback");
        ready(Ok(()))
    }
    // unexpected fixture failed rollback remains explicit
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected retirement"))
    }
}

type Bridge = SupporterReconcileRunBridge<LeaseStore, Provider, CommitStore>;
/// Compose all actual source owners using only held synthetic transports.
fn bridge(
    unclaimed: bool,
    status: u16,
    stale: bool,
    fail_delete: bool,
    fail_failure: bool,
) -> (Bridge, Trace) {
    let trace = Arc::new(Mutex::new(vec![]));
    (
        Bridge::new(
            LeaseStore {
                trace: trace.clone(),
                unclaimed,
                fail_failure,
            },
            Provider {
                trace: trace.clone(),
                status,
            },
            CommitStore {
                trace: trace.clone(),
                stale,
                fail_delete,
            },
        ),
        trace,
    )
}

#[test]
fn actual_lease_provider_and_fenced_commit_are_one_ordered_source_path() {
    let (mut bridge, trace) = bridge(false, 200, false, false, false);
    assert_eq!(run(run_supporter_reconcile(&mut bridge, &key())), Ok(true));
    assert_eq!(
        *trace.lock().unwrap(),
        [
            "lease-begin",
            "lease-lock",
            "lease-clock",
            "lease-uuid",
            "lease-model",
            "lease-update",
            "lease-commit",
            "provider-project",
            "provider-secret",
            "provider-fetch",
            "provider-json",
            "projection-begin",
            "projection-customer",
            "projection-work",
            "projection-sources",
            "projection-delete",
            "projection-model",
            "projection-bulk",
            "projection-clock",
            "projection-entitlement",
            "projection-model",
            "projection-upsert",
            "projection-model",
            "projection-revision",
            "projection-model",
            "projection-complete",
            "projection-commit",
        ]
    );
}

#[test]
fn missing_lease_never_reads_provider_and_stale_fence_never_mutates() {
    let (mut source, trace) = bridge(true, 200, false, false, false);
    assert_eq!(run(run_supporter_reconcile(&mut source, &key())), Ok(false));
    assert_eq!(
        *trace.lock().unwrap(),
        ["lease-begin", "lease-lock", "lease-clock", "lease-commit"]
    );
    let (mut source, trace) = bridge(false, 200, true, false, false);
    assert_eq!(run(run_supporter_reconcile(&mut source, &key())), Ok(false));
    assert_eq!(
        &trace.lock().unwrap()[11..],
        [
            "projection-begin",
            "projection-customer",
            "projection-work",
            "projection-commit"
        ]
    );
}
#[test]
fn actual_provider_and_commit_failures_preserve_nested_typed_cause_and_fence() {
    let (mut source, trace) = bridge(false, 503, false, false, false);
    assert_eq!(
        run(run_supporter_reconcile(&mut source, &key())),
        Err(ReconcileRunError::Run(ReconcileRunCause::Provider(
            ReconcileRunBridgeError::Provider(RevenueCatListError::Status {
                page: 0,
                status: 503
            })
        )))
    );
    assert_eq!(
        &trace.lock().unwrap()[10..],
        ["failure-clock", "failure-model", "failure-update"]
    );
    let (mut source, trace) = bridge(false, 200, false, true, true);
    let error = run(run_supporter_reconcile(&mut source, &key())).unwrap_err();
    assert!(matches!(
        error,
        ReconcileRunError::Failure {
            cause: ReconcileRunCause::Commit(ReconcileRunBridgeError::Projection(
                ReconcileCommitError::Callback { .. }
            )),
            failure: LeaseFailureError::Update(ReconcileRunBridgeError::Lease("failure"))
        }
    ));
    let trace = trace.lock().unwrap();
    assert_eq!(
        &trace[trace.len() - 5..],
        [
            "projection-delete",
            "projection-rollback",
            "failure-clock",
            "failure-model",
            "failure-update"
        ]
    );
}

#[test]
fn provider_404_still_executes_actual_empty_fenced_replacement() {
    let (mut source, trace) = bridge(false, 404, false, false, false);
    assert_eq!(run(run_supporter_reconcile(&mut source, &key())), Ok(true));
    let trace = trace.lock().unwrap();
    assert!(!trace.contains(&"provider-json"));
    assert!(!trace.contains(&"projection-bulk"));
    assert!(trace.contains(&"projection-delete"));
    assert!(trace.contains(&"projection-upsert"));
    assert_eq!(trace.last(), Some(&"projection-commit"));
}
