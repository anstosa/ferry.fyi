use crate::{
    contract::generated_supporter::SupporterEnvironment,
    persistence::{
        supporter_reconcile_application::{SupporterReconcileFailure, reconcile_supporter_subject},
        supporter_reconcile_lease::{
            LeaseBind, LeaseUpdate, ReconcileLease, ReconcileLeaseKey, ReconcileLeaseRow,
            ReconcileLeaseStore, ReconcileLeaseTransaction, ReconcileRunStore,
        },
        supporter_reconcile_request::{
            SUPPORTER_RECONCILE_FIND_SQL, SUPPORTER_RECONCILE_INSERT_SQL,
            SUPPORTER_RECONCILE_LOCK_SQL, SupporterReconcileCreateBind,
            SupporterReconcileFindOrCreate, SupporterReconcileRequestDatabase,
            SupporterReconcileRequestFailure, SupporterReconcileRequestTerminal,
            SupporterReconcileRequestTransaction, SupporterReconcileScope, SupporterReconcileState,
            SupporterReconcileUpdate, SupporterReconcileWork,
        },
        supporter_reconcile_transport_bridge::SupporterReconcileDataWrite,
    },
};

type ReconcileBridge = SupporterStatusReadBridge<AdmissionOwner, ReconcileData>;
type ReconcileBridgeError = SupporterStatusReadBridgeError<&'static str, &'static str>;

#[derive(Clone, Copy)]
struct FixtureScope {
    environment: SupporterEnvironment,
    provider_project_key: &'static str,
}

struct ReconcileData {
    operations: Arc<Mutex<Vec<String>>>,
    fail_request_key: Option<&'static str>,
}

impl ReconcileData {
    /// Record one deterministic physical request, lease, provider, or status operation.
    fn record(&self, event: impl Into<String>) {
        self.operations
            .lock()
            .expect("operations poisoned")
            .push(event.into());
    }

    /// Return the repeated source authority used by both reconcile and fresh status reads.
    fn scopes() -> [FixtureScope; 3] {
        [
            FixtureScope {
                environment: SupporterEnvironment::Production,
                provider_project_key: "a",
            },
            FixtureScope {
                environment: SupporterEnvironment::Sandbox,
                provider_project_key: "b",
            },
            FixtureScope {
                environment: SupporterEnvironment::Production,
                provider_project_key: "a",
            },
        ]
    }
}

impl SupporterRuntimeRead for ReconcileData {
    type Error = &'static str;

    /// Reject compact customer reads because reconcile and status use retained admission.
    fn customer<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send + 'a {
        ready(Err("unexpected compact customer read"))
    }

    /// Return the deterministic serialized authority selected by the fixture.
    fn authority_policy(
        &mut self,
        sql: &'static str,
        id: &'static str,
    ) -> impl Future<Output = Result<Option<AuthorityPolicy>, Self::Error>> + Send {
        assert_eq!(sql, POLICY_SQL);
        assert_eq!(id, AUTHORITY_POLICY_ID);
        self.record("status:policy");
        ready(Ok(Some(AuthorityPolicy {
            generation: 11,
            authority_set: AuthorityJson::String("reconcile-authority".into()),
        })))
    }

    /// Keep the global sandbox switch disabled so the subject allowlist is exercised.
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        self.record("status:sandbox-switch");
        Some("false".into())
    }

    /// Admit the fixture subject to its authorized sandbox scope.
    fn sandbox_allowlist<'a>(
        &'a mut self,
        sql: &'static str,
        name: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        assert_eq!(sql, ALLOWLIST_SQL);
        assert_eq!(name, "supporter-sandbox-authority");
        assert_eq!(subject, SUBJECT);
        self.record("status:allowlist");
        ready(Ok(true))
    }

    /// Decode all ordered entries without deduplicating the repeated production scope.
    fn parse_serialized_authority(&mut self, text: &str) -> Option<AuthorityJson> {
        assert_eq!(text, "reconcile-authority");
        self.record("status:parse");
        Some(AuthorityJson::Array(
            Self::scopes()
                .into_iter()
                .map(|scope| {
                    AuthorityJson::Object(vec![
                        ("runtimeAuthorized".into(), AuthorityJson::Boolean(true)),
                        (
                            "environment".into(),
                            AuthorityJson::String(scope.environment.as_str().into()),
                        ),
                        (
                            "providerProjectKey".into(),
                            AuthorityJson::String(scope.provider_project_key.into()),
                        ),
                    ])
                })
                .collect(),
        ))
    }

    /// Sample one deterministic projection clock.
    fn now_millis(&mut self) -> i64 {
        self.record("status:clock");
        0
    }

    /// Return no entitlement while preserving the fresh status query.
    fn entitlements<'a>(
        &'a mut self,
        _: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeEntitlement>, Self::Error>> + Send + 'a {
        self.record("status:entitlements");
        ready(Ok(Vec::new()))
    }

    /// Return no subscription while preserving the fresh status query.
    fn subscriptions<'a>(
        &'a mut self,
        _: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeSubscription>, Self::Error>> + Send + 'a {
        self.record("status:subscriptions");
        ready(Ok(Vec::new()))
    }
}

impl SupporterStatusDataRead for ReconcileData {
    /// Return no prior entitlement after recording the fresh status read.
    fn last_entitlement<'a>(
        &'a mut self,
        sql: &'static str,
        customer_id: &'a str,
    ) -> impl Future<Output = Result<Option<LatestEntitlement>, Self::Error>> + Send + 'a {
        assert_eq!(sql, LAST_ENTITLEMENT_SQL);
        assert_eq!(customer_id, CUSTOMER_ID);
        self.record("status:last-entitlement");
        ready(Ok(None))
    }

    /// Return no badge profile after recording the fresh status read.
    fn badge_profile<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<BadgeProfile>, Self::Error>> + Send + 'a {
        assert_eq!(sql, STATUS_PROFILE_SQL);
        assert_eq!(subject, SUBJECT);
        self.record("status:badge-profile");
        ready(Ok(None))
    }

    /// Keep every checkout switch absent while recording the fresh samples.
    fn checkout_switch(&mut self, name: &'static str) -> Option<String> {
        self.record(format!("status:switch:{name}"));
        None
    }
}

impl SupporterReconcileDataWrite for ReconcileData {
    type RequestDatabase = FixtureRequestDatabase;
    type RunStore = FixtureRunStore;

    /// Return one direct request database for the exact authorized scope.
    fn request_database(&mut self, scope: &SupporterReconcileScope) -> Self::RequestDatabase {
        self.record(format!(
            "request:{}:{}",
            scope.environment.as_str(),
            scope.provider_project_key
        ));
        FixtureRequestDatabase {
            operations: self.operations.clone(),
            scope: scope.clone(),
            conflict: self.fail_request_key == Some(scope.provider_project_key.as_str()),
        }
    }

    /// Return one direct run store whose sandbox lease is intentionally stale.
    fn run_store(&mut self, key: &ReconcileLeaseKey) -> Self::RunStore {
        self.record(format!(
            "run:{}:{}",
            key.environment.as_str(),
            key.provider_project_key
        ));
        FixtureRunStore {
            operations: self.operations.clone(),
            key: key.clone(),
            stale: key.environment == SupporterEnvironment::Sandbox,
        }
    }
}

struct FixtureRequestDatabase {
    operations: Arc<Mutex<Vec<String>>>,
    scope: SupporterReconcileScope,
    conflict: bool,
}

impl SupporterReconcileRequestDatabase for FixtureRequestDatabase {
    type Error = &'static str;
    type Transaction = FixtureRequestTransaction;

    /// Begin one deterministic request transaction.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.operations
            .lock()
            .expect("operations poisoned")
            .push(format!(
                "request-begin:{}:{}",
                self.scope.environment.as_str(),
                self.scope.provider_project_key
            ));
        ready(Ok(FixtureRequestTransaction {
            operations: self.operations.clone(),
            scope: self.scope.clone(),
            conflict: self.conflict,
        }))
    }

    /// Reject an unexpected failed begin in the deterministic fixture.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected failed begin retirement"))
    }
}

struct FixtureRequestTransaction {
    operations: Arc<Mutex<Vec<String>>>,
    scope: SupporterReconcileScope,
    conflict: bool,
}

impl FixtureRequestTransaction {
    /// Record one deterministic request transaction operation.
    fn record(&self, event: &str) {
        self.operations
            .lock()
            .expect("operations poisoned")
            .push(format!(
                "request-{event}:{}:{}",
                self.scope.environment.as_str(),
                self.scope.provider_project_key
            ));
    }
}

impl SupporterReconcileRequestTransaction for FixtureRequestTransaction {
    type Error = &'static str;

    /// Return the selected exact find-or-create result.
    fn find_or_create(
        &mut self,
        find_sql: &'static str,
        insert_sql: &'static str,
        bind: SupporterReconcileCreateBind,
    ) -> impl Future<Output = Result<SupporterReconcileFindOrCreate<Self::Error>, Self::Error>> + Send
    {
        assert_eq!(find_sql, SUPPORTER_RECONCILE_FIND_SQL);
        assert_eq!(insert_sql, SUPPORTER_RECONCILE_INSERT_SQL);
        assert_eq!(bind.customer_id, self.scope.customer_id);
        assert_eq!(bind.environment, self.scope.environment);
        assert_eq!(bind.provider_project_key, self.scope.provider_project_key);
        self.record("find");
        // preserve an intentional unique-race error for the terminal mapping assertion
        if self.conflict {
            ready(Ok(SupporterReconcileFindOrCreate::KeyConflict(
                "unique-conflict",
            )))
        } else {
            ready(Ok(SupporterReconcileFindOrCreate::Found))
        }
    }

    /// Make the selected unique-race recovery absent so the original conflict survives.
    fn read_after_key_conflict<'a>(
        &'a mut self,
        sql: &'static str,
        scope: &'a SupporterReconcileScope,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        assert_eq!(sql, SUPPORTER_RECONCILE_FIND_SQL);
        assert_eq!(scope, &self.scope);
        self.record("conflict-read");
        ready(Ok(false))
    }

    /// Return the exact requested physical work row.
    fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        scope: &'a SupporterReconcileScope,
    ) -> impl Future<Output = Result<Option<SupporterReconcileWork>, Self::Error>> + Send + 'a {
        assert_eq!(sql, SUPPORTER_RECONCILE_LOCK_SQL);
        assert_eq!(scope, &self.scope);
        self.record("lock");
        ready(Ok(Some(SupporterReconcileWork {
            customer_id: scope.customer_id.clone(),
            environment: scope.environment,
            error_code: None,
            lease_expires_at_millis: None,
            next_attempt_at_millis: 10,
            provider_project_key: scope.provider_project_key.clone(),
            requested_at_millis: None,
            requested_generation: 0,
            state: SupporterReconcileState::Idle,
        })))
    }

    /// Return one deterministic source clock sample.
    fn source_now_millis(&mut self) -> i64 {
        10
    }

    /// Return one deterministic model clock sample.
    fn model_timestamp_millis(&mut self) -> i64 {
        11
    }

    /// Accept the exact source-built request update.
    fn update_work(
        &mut self,
        _: SupporterReconcileUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.record("update");
        ready(Ok(()))
    }

    /// Commit the deterministic request transaction.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.record("commit");
        ready(Ok(()))
    }

    /// Reject an unexpected ambiguous request commit retirement.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected request commit retirement"))
    }

    /// Roll back the intentional unique-race failure.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.record("rollback");
        ready(Ok(()))
    }

    /// Reject an unexpected failed request rollback retirement.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected request rollback retirement"))
    }
}

struct FixtureRunStore {
    operations: Arc<Mutex<Vec<String>>>,
    key: ReconcileLeaseKey,
    stale: bool,
}

impl FixtureRunStore {
    /// Record one deterministic lease, provider, or projection operation.
    fn record(&self, event: &str) {
        self.operations
            .lock()
            .expect("operations poisoned")
            .push(format!(
                "run-{event}:{}:{}",
                self.key.environment.as_str(),
                self.key.provider_project_key
            ));
    }
}

struct FixtureLeaseTransaction {
    operations: Arc<Mutex<Vec<String>>>,
    key: ReconcileLeaseKey,
    stale: bool,
}

impl FixtureLeaseTransaction {
    /// Record one deterministic held lease transaction operation.
    fn record(&self, event: &str) {
        self.operations
            .lock()
            .expect("operations poisoned")
            .push(format!(
                "run-{event}:{}:{}",
                self.key.environment.as_str(),
                self.key.provider_project_key
            ));
    }
}

impl ReconcileLeaseTransaction for FixtureLeaseTransaction {
    type Error = &'static str;

    /// Return either an intentional stale result or one claimable row.
    fn lock_work<'a>(
        &'a mut self,
        _: &'static str,
        key: &'a ReconcileLeaseKey,
    ) -> impl Future<Output = Result<Option<ReconcileLeaseRow>, Self::Error>> + Send + 'a {
        assert_eq!(key, &self.key);
        self.record("lock");
        let row = (!self.stale).then_some(ReconcileLeaseRow {
            attempt_count: 0,
            claimed_generation: 0,
            completed_generation: 0,
            requested_generation: 1,
            lease_expires_at_ms: None,
            lease_token: None,
            started_at_ms: None,
            state: "pending".into(),
        });
        ready(Ok(row))
    }

    /// Return one deterministic lease clock sample.
    fn now_millis(&mut self) -> i64 {
        20
    }

    /// Return one deterministic claimed lease token.
    fn random_uuid_v4(&mut self) -> Result<String, Self::Error> {
        self.record("uuid");
        Ok(format!("lease-{}", self.key.provider_project_key))
    }

    /// Return one deterministic lease model clock sample.
    fn model_timestamp_millis(&mut self) -> i64 {
        21
    }

    /// Accept the source-built lease claim update.
    fn update_work(
        &mut self,
        _: LeaseUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.record("update");
        ready(Ok(()))
    }

    /// Commit the direct lease transaction, including a stale claim.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.record("commit");
        ready(Ok(()))
    }

    /// Reject an unexpected ambiguous lease commit retirement.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected lease commit retirement"))
    }

    /// Reject an unexpected lease rollback.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected lease rollback"))
    }

    /// Reject an unexpected failed lease rollback retirement.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected lease rollback retirement"))
    }
}

impl ReconcileLeaseStore for FixtureRunStore {
    type Error = &'static str;
    type Transaction = FixtureLeaseTransaction;

    /// Begin one direct lease transaction for the selected scope.
    fn begin_lease(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.record("begin");
        ready(Ok(FixtureLeaseTransaction {
            operations: self.operations.clone(),
            key: self.key.clone(),
            stale: self.stale,
        }))
    }

    /// Return one deterministic failure clock that is unused by successful fixtures.
    fn failure_now_millis(&mut self) -> i64 {
        30
    }

    /// Return one deterministic failure model clock that is unused by successful fixtures.
    fn failure_model_timestamp_millis(&mut self) -> i64 {
        31
    }

    /// Reject an unexpected physical failure update.
    fn fail_work(
        &mut self,
        _: &'static str,
        _: Vec<LeaseBind>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected failure update"))
    }
}

impl ReconcileRunStore for FixtureRunStore {
    type Subscriptions = ();

    /// Execute the direct provider read for a successfully claimed scope.
    fn list_subscriptions<'a>(
        &'a mut self,
        customer: &'a str,
        environment: SupporterEnvironment,
    ) -> impl Future<Output = Result<Self::Subscriptions, Self::Error>> + Send + 'a {
        assert_eq!(customer, CUSTOMER_ID);
        assert_eq!(environment, self.key.environment);
        self.record("provider");
        ready(Ok(()))
    }

    /// Execute the direct fenced commit and return its accepted outcome.
    fn commit_projection<'a>(
        &'a mut self,
        key: &'a ReconcileLeaseKey,
        lease: &'a ReconcileLease,
        (): Self::Subscriptions,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        assert_eq!(key, &self.key);
        assert_eq!(lease.generation, 1);
        assert_eq!(
            lease.lease_token,
            format!("lease-{}", key.provider_project_key)
        );
        self.record("projection");
        ready(Ok(true))
    }
}

type ReconcileFixture = (
    ReconcileBridge,
    Arc<Mutex<Evidence>>,
    Arc<Mutex<Vec<String>>>,
);

/// Construct one actual status bridge with deterministic direct reconcile owners.
fn reconcile_bridge(fail_request_key: Option<&'static str>) -> ReconcileFixture {
    let evidence = Arc::new(Mutex::new(Evidence::default()));
    let operations = Arc::new(Mutex::new(Vec::new()));
    let owner = AdmissionOwner {
        database: AdmissionDatabase {
            evidence: evidence.clone(),
            mode: AdmissionMode::Allow,
        },
    };
    let runtime = ReconcileData {
        operations: operations.clone(),
        fail_request_key,
    };
    (
        SupporterStatusReadBridge::new(owner, runtime),
        evidence,
        operations,
    )
}

#[test]
fn actual_reconcile_preserves_order_repetition_stale_false_and_fresh_status() {
    let (mut bridge, evidence, operations) = reconcile_bridge(None);
    let status = run(reconcile_supporter_subject(&mut bridge, SUBJECT, 1.5)).unwrap();
    assert_eq!(status.app_user_id, CUSTOMER_ID);
    assert_eq!(
        evidence.lock().expect("evidence poisoned").retained,
        [
            RetainedAdmission::Success {
                subject: SUBJECT.into(),
                id: CUSTOMER_ID.into(),
            },
            RetainedAdmission::Success {
                subject: SUBJECT.into(),
                id: CUSTOMER_ID.into(),
            },
        ],
        "initial reconcile and final status must each retain exact admission"
    );
    let operations = operations.lock().expect("operations poisoned");
    let coordinator = operations
        .iter()
        .filter(|event| event.starts_with("request:") || event.starts_with("run:"))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        coordinator,
        [
            "request:production:a",
            "run:production:a",
            "request:sandbox:b",
            "run:sandbox:b",
            "request:production:a",
            "run:production:a",
        ]
    );
    assert_eq!(
        operations
            .iter()
            .filter(|event| event.as_str() == "run-provider:production:a")
            .count(),
        2
    );
    assert!(
        !operations
            .iter()
            .any(|event| event == "run-provider:sandbox:b")
    );
    assert!(
        operations
            .iter()
            .any(|event| event == "status:last-entitlement")
    );
}

#[test]
fn exact_nested_key_conflict_stops_later_scope_and_fresh_status() {
    let (mut bridge, evidence, operations) = reconcile_bridge(Some("b"));
    let result = run(reconcile_supporter_subject(&mut bridge, SUBJECT, 1.5));
    assert_eq!(
        result,
        Err(SupporterReconcileFailure::Request {
            index: 1,
            error:
                crate::persistence::supporter_reconcile_request::SupporterReconcileRequestError {
                    failure: SupporterReconcileRequestFailure::FindOrCreate(
                        ReconcileBridgeError::Runtime("unique-conflict"),
                    ),
                    terminal: SupporterReconcileRequestTerminal::RolledBack,
                },
        })
    );
    assert_eq!(
        evidence.lock().expect("evidence poisoned").retained,
        [RetainedAdmission::Success {
            subject: SUBJECT.into(),
            id: CUSTOMER_ID.into(),
        }],
        "terminal request failure must retain initial admission and skip fresh status"
    );
    let operations = operations.lock().expect("operations poisoned");
    assert!(
        operations
            .iter()
            .any(|event| event == "request-conflict-read:sandbox:b")
    );
    assert!(
        operations
            .iter()
            .any(|event| event == "request-rollback:sandbox:b")
    );
    assert!(!operations.iter().any(|event| event == "run:sandbox:b"));
    assert_eq!(
        operations
            .iter()
            .filter(|event| event.as_str() == "request:production:a")
            .count(),
        1,
        "the later repeated production scope must not start"
    );
    assert!(
        !operations
            .iter()
            .any(|event| event == "status:last-entitlement")
    );
}
