use std::{
    collections::VecDeque,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};

use super::*;
use crate::{
    api::public_features::FeatureFlagRow,
    persistence::{
        keyed_find_or_create::KeyedReadScope,
        native_enrollment_sql::{ADVANCE_AUTOMATIC_POLICY_GENERATION_SQL, NativeEnrollmentSqlBind},
        native_subject_policy_transaction::ManagedNativePolicyFailure,
    },
};

/// Drive one finite fixture future without adding an executor dependency.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(std::task::Waker::noop());
    // fixture futures wake cooperatively until their retained work settles.
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => {}
        }
    }
}

/// Yield once so issuing a read proves task initiation before observer settlement.
struct YieldOnce<T> {
    output: Option<T>,
    yielded: bool,
}

impl<T> YieldOnce<T> {
    /// Retain one output behind a mandatory first pending poll.
    const fn new(output: T) -> Self {
        Self {
            output: Some(output),
            yielded: false,
        }
    }
}

impl<T: Unpin> Future for YieldOnce<T> {
    type Output = T;

    /// Start on the first poll and publish the retained output on the second.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let state = self.get_mut();
        // the first poll represents transfer to retained execution custody.
        if !state.yielded {
            state.yielded = true;
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        Poll::Ready(state.output.take().expect("yield-once output"))
    }
}

type ReadError = AdminFeatureReadError<&'static str>;

/// One already-started operation whose future remains owned after issue returns.
struct Receipt<T> {
    operation: Pin<Box<dyn Future<Output = Result<T, ReadError>> + Send + 'static>>,
}

impl<T: Send + 'static> StartedPublicRead for Receipt<T> {
    type Error = ReadError;
    type Output = T;

    /// Observe the operation that the task owner already polled once.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send {
        self.operation
    }
}

/// Separate inert driver capability for either independent admin read branch.
struct ReadTransport {
    feature: FeatureFlagName,
    trace: Arc<Mutex<Vec<String>>>,
}

impl PublicFeatureSqlTransport for ReadTransport {
    type Error = &'static str;
    type Transaction = ();

    /// Start the internal flag find-or-create transaction.
    fn begin_feature_flag(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.trace
            .lock()
            .expect("read trace")
            .push(format!("flag-begin:{}", self.feature.as_str()));
        YieldOnce::new(Ok(()))
    }

    /// Return the exact fixture row from the internal transaction.
    fn select_feature_flag<'a>(
        &'a mut self,
        _: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        request: FeatureFlagReadRequest,
    ) -> impl Future<Output = Result<Option<FeatureFlagRow>, Self::Error>> + Send + 'a {
        assert_eq!(sql, PUBLIC_FEATURE_SELECT_SQL);
        assert_eq!(request.name, self.feature);
        self.trace
            .lock()
            .expect("read trace")
            .push(format!("flag-select:{}", self.feature.as_str()));
        std::future::ready(Ok(Some(FeatureFlagRow {
            enabled: true,
            kill_switch: false,
        })))
    }

    /// Panic if the existing fixture row unexpectedly enters creation.
    fn sample_feature_flag_create_millis(&mut self) -> i64 {
        panic!("existing read fixture must not create")
    }

    /// Panic if the existing fixture row unexpectedly enters insertion.
    fn insert_feature_flag<'a>(
        &'a mut self,
        _: &'a mut Self::Transaction,
        _: &'static str,
        _: PublicFeatureCreateBind,
    ) -> impl Future<Output = Result<Option<FeatureFlagRow>, Self::Error>> + Send + 'a {
        std::future::ready(Err("unexpected insert"))
    }

    /// Commit the completed internal find-or-create transaction.
    fn commit_feature_flag(
        &mut self,
        _: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace
            .lock()
            .expect("read trace")
            .push(format!("flag-commit:{}", self.feature.as_str()));
        std::future::ready(Ok(()))
    }
}

impl AdminFeatureReadTransport for ReadTransport {
    /// Start the independent allowlist query and retain exact ordered subjects.
    fn read_allowlist(
        &mut self,
        sql: &'static str,
        feature: FeatureFlagName,
    ) -> impl Future<Output = Result<Vec<String>, Self::Error>> + Send {
        assert_eq!(sql, ADMIN_FEATURE_ALLOWLIST_READ_SQL);
        assert_eq!(feature, self.feature);
        self.trace
            .lock()
            .expect("read trace")
            .push(format!("allowlist-start:{}", feature.as_str()));
        YieldOnce::new(Ok(vec!["subject-a".into(), "subject-b".into()]))
    }
}

/// Retain and start each generic read operation before returning its receipt.
struct ReadOwner {
    trace: Arc<Mutex<Vec<String>>>,
}

impl AdminFeatureReadTaskOwner for ReadOwner {
    type Transport = ReadTransport;
    type Read<T: Send + 'static> = Receipt<T>;

    /// Create one independent transport without starting database checkout.
    fn transport(&mut self, feature: FeatureFlagName) -> Self::Transport {
        self.trace
            .lock()
            .expect("read trace")
            .push(format!("transport:{}", feature.as_str()));
        ReadTransport {
            feature,
            trace: Arc::clone(&self.trace),
        }
    }

    /// Poll once immediately to prove initiation before any receipt can settle.
    fn issue<T: Send + 'static>(
        &mut self,
        operation: impl Future<Output = Result<T, ReadError>> + Send + 'static,
    ) -> Self::Read<T> {
        self.trace.lock().expect("read trace").push("issue".into());
        let mut operation = Box::pin(operation);
        let mut context = Context::from_waker(std::task::Waker::noop());
        // fixture branches deliberately remain pending after their initiation poll.
        if operation.as_mut().poll(&mut context).is_ready() {
            panic!("issued fixture operation settled before sibling start");
        }
        Receipt { operation }
    }
}

/// Both admin state reads start before either independently owned task settles.
#[test]
fn admin_read_starts_flag_and_allowlist_before_settlement() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut owner = ReadOwner {
        trace: Arc::clone(&trace),
    };

    let state = run(read_admin_feature_state(
        &mut owner,
        FeatureFlagName::Leaderboards,
    ))
    .expect("admin feature state");

    assert_eq!(state.name, FeatureFlagName::Leaderboards);
    assert!(state.enabled);
    assert_eq!(state.subjects, ["subject-a", "subject-b"]);
    assert_eq!(
        *trace.lock().expect("read trace"),
        [
            "transport:leaderboards",
            "issue",
            "flag-begin:leaderboards",
            "transport:leaderboards",
            "issue",
            "allowlist-start:leaderboards",
            "flag-select:leaderboards",
            "flag-commit:leaderboards",
        ]
    );
}

/// Own one copied allowlist insertion after the borrowed call returns.
#[derive(Debug, Eq, PartialEq)]
struct InsertedSubjects {
    feature: FeatureFlagName,
    subjects: Vec<String>,
    timestamp: i64,
}

/// Deterministic transaction fixture for lock ordering, retries, and writes.
struct Database {
    parent: AdminFeatureLockedRow,
    automatic: AdminFeatureLockedRow,
    current_subjects: Vec<String>,
    trace: Vec<String>,
    timestamps: VecDeque<i64>,
    select_outcomes: VecDeque<Option<FeatureFlagRow>>,
    insert_outcomes: VecDeque<Option<FeatureFlagRow>>,
    allowlist_failures: VecDeque<&'static str>,
    generation_results: VecDeque<Result<(), &'static str>>,
    dirty: Vec<AdminFeatureDirtyBind>,
    inserts: Vec<InsertedSubjects>,
    generations: Vec<NativeEnrollmentSqlPlan<'static, 4>>,
}

impl Database {
    /// Construct existing parent and automatic rows with one safe generation.
    fn existing() -> Self {
        Self {
            parent: AdminFeatureLockedRow {
                name: FeatureFlagName::Leaderboards,
                enabled: false,
                kill_switch: false,
                generation: Some(NativePolicyGeneration::new(0).expect("safe generation")),
            },
            automatic: AdminFeatureLockedRow {
                name: FeatureFlagName::AutomaticLeaderboardCheckins,
                enabled: false,
                kill_switch: false,
                generation: Some(NativePolicyGeneration::new(7).expect("safe generation")),
            },
            current_subjects: Vec::new(),
            trace: Vec::new(),
            timestamps: VecDeque::from([100, 200, 300, 400, 500, 600]),
            select_outcomes: VecDeque::new(),
            insert_outcomes: VecDeque::new(),
            allowlist_failures: VecDeque::new(),
            generation_results: VecDeque::new(),
            dirty: Vec::new(),
            inserts: Vec::new(),
            generations: Vec::new(),
        }
    }

    /// Return the locked row for one exact source feature name.
    const fn row(&self, feature: FeatureFlagName) -> AdminFeatureLockedRow {
        match feature {
            FeatureFlagName::Leaderboards => self.parent,
            FeatureFlagName::AutomaticLeaderboardCheckins => self.automatic,
        }
    }
}

impl NativeManagedPolicyDatabase for Database {
    type Error = &'static str;

    /// Start one fresh outer transaction attempt.
    fn begin(&mut self) -> Result<(), Self::Error> {
        self.trace.push("begin".into());
        Ok(())
    }

    /// Record failed-begin cleanup without accepting it in successful fixtures.
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        self.trace.push("discard-begin".into());
        Ok(())
    }

    /// Commit one completed attempt.
    fn commit(&mut self) -> Result<(), Self::Error> {
        self.trace.push("commit".into());
        Ok(())
    }

    /// Record failed-commit cleanup without issuing a blind rollback.
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.trace.push("discard-commit".into());
        Ok(())
    }

    /// Roll back every callback failure before retry classification.
    fn rollback(&mut self) -> Result<(), Self::Error> {
        self.trace.push("rollback".into());
        Ok(())
    }

    /// Retry only the two PostgreSQL rollback SQLSTATEs.
    fn is_retryable_rollback(error: &Self::Error) -> bool {
        matches!(*error, "40001" | "40P01")
    }
}

impl AdminFeatureMutationSqlTransport for Database {
    /// Record each nested find-or-create savepoint in source order.
    fn begin_flag_savepoint(&mut self, sql: &'static str) -> Result<(), Self::Error> {
        self.trace.push(match sql {
            ADMIN_FEATURE_PARENT_SAVEPOINT_SQL => "savepoint-parent".into(),
            ADMIN_FEATURE_AUTOMATIC_SAVEPOINT_SQL => "savepoint-automatic".into(),
            _ => panic!("unexpected savepoint"),
        });
        Ok(())
    }

    /// Return an injected find outcome or the existing row projection.
    fn select_flag(
        &mut self,
        sql: &'static str,
        feature: FeatureFlagName,
    ) -> Result<Option<FeatureFlagRow>, Self::Error> {
        assert_eq!(sql, PUBLIC_FEATURE_SELECT_SQL);
        self.trace.push(format!("select:{}", feature.as_str()));
        Ok(self.select_outcomes.pop_front().unwrap_or_else(|| {
            let row = self.row(feature);
            Some(FeatureFlagRow {
                enabled: row.enabled,
                kill_switch: row.kill_switch,
            })
        }))
    }

    /// Return the exact conflict/create branch injected by the fixture.
    fn insert_flag(
        &mut self,
        sql: &'static str,
        bind: PublicFeatureCreateBind,
    ) -> Result<Option<FeatureFlagRow>, Self::Error> {
        assert_eq!(sql, PUBLIC_FEATURE_CREATE_SQL);
        self.trace
            .push(format!("insert:{}", bind.request.name.as_str()));
        Ok(self
            .insert_outcomes
            .pop_front()
            .unwrap_or(Some(FeatureFlagRow {
                enabled: bind.request.default_enabled,
                kill_switch: bind.request.default_kill_switch,
            })))
    }

    /// Reload and lock one exact primary-key row after find-or-create.
    fn lock_flag(
        &mut self,
        sql: &'static str,
        feature: FeatureFlagName,
    ) -> Result<AdminFeatureLockedRow, Self::Error> {
        assert_eq!(sql, ADMIN_FEATURE_LOCK_SQL);
        self.trace.push(format!("lock:{}", feature.as_str()));
        Ok(self.row(feature))
    }

    /// Read the selected feature allowlist after both global locks.
    fn read_locked_allowlist(
        &mut self,
        sql: &'static str,
        feature: FeatureFlagName,
    ) -> Result<Vec<String>, Self::Error> {
        assert_eq!(sql, ADMIN_FEATURE_ALLOWLIST_READ_SQL);
        self.trace.push(format!("allowlist:{}", feature.as_str()));
        // one injected driver failure proves rollback and full retry behavior.
        if let Some(error) = self.allowlist_failures.pop_front() {
            return Err(error);
        }
        Ok(self.current_subjects.clone())
    }

    /// Remove one deterministic Sequelize model timestamp.
    fn sample_model_timestamp_millis(&mut self) -> i64 {
        self.trace.push("clock".into());
        self.timestamps.pop_front().expect("fixture timestamp")
    }

    /// Capture the one dirty boolean field and its managed timestamp.
    fn update_dirty_flag(
        &mut self,
        sql: &'static str,
        bind: AdminFeatureDirtyBind,
    ) -> Result<(), Self::Error> {
        // narrow route updates select exactly one dirty boolean statement.
        let expected = if bind.enabled.is_some() {
            ADMIN_FEATURE_UPDATE_ENABLED_SQL
        } else {
            ADMIN_FEATURE_UPDATE_KILL_SQL
        };
        assert_eq!(sql, expected);
        self.trace.push("update-flag".into());
        self.dirty.push(bind);
        Ok(())
    }

    /// Delete only the selected feature's current allowlist rows.
    fn delete_allowlist(
        &mut self,
        sql: &'static str,
        feature: FeatureFlagName,
    ) -> Result<(), Self::Error> {
        assert_eq!(sql, ADMIN_FEATURE_DELETE_ALLOWLIST_SQL);
        self.trace.push(format!("delete:{}", feature.as_str()));
        Ok(())
    }

    /// Copy the ordered replacement array and shared bulk-create clock.
    fn insert_allowlist(
        &mut self,
        sql: &'static str,
        bind: AdminFeatureAllowlistInsert<'_>,
    ) -> Result<(), Self::Error> {
        assert_eq!(sql, ADMIN_FEATURE_INSERT_ALLOWLIST_SQL);
        self.trace
            .push(format!("insert-list:{}", bind.name.as_str()));
        self.inserts.push(InsertedSubjects {
            feature: bind.name,
            subjects: bind.subjects.to_vec(),
            timestamp: bind.created_updated_at_millis,
        });
        Ok(())
    }

    /// Capture and optionally reject the guarded automatic generation update.
    fn advance_generation(
        &mut self,
        plan: NativeEnrollmentSqlPlan<'static, 4>,
    ) -> Result<(), Self::Error> {
        assert_eq!(plan.statement, ADVANCE_AUTOMATIC_POLICY_GENERATION_SQL);
        self.trace.push("generation".into());
        self.generations.push(plan);
        self.generation_results.pop_front().unwrap_or(Ok(()))
    }
}

/// A true no-op skips timestamps, writes, generation validation, and generation SQL.
#[test]
fn noop_skips_every_write_and_invalid_generation_check() {
    let mut database = Database::existing();
    database.parent.enabled = true;
    database.automatic.generation = None;
    database.current_subjects = vec!["a".into(), "b".into()];
    let update = AdminFeaturePolicyUpdate::EnabledSubjects {
        enabled: true,
        subjects: vec!["b".into(), "a".into()],
    };

    let state = update_admin_feature_state(&mut database, FeatureFlagName::Leaderboards, &update)
        .expect("no-op policy");

    assert_eq!(state.subjects, ["a", "b"]);
    assert!(database.dirty.is_empty());
    assert!(database.inserts.is_empty());
    assert!(database.generations.is_empty());
    assert!(!database.trace.iter().any(|event| event == "clock"));
    assert_eq!(database.trace.last().map(String::as_str), Some("commit"));
}

/// ECMAScript trim, deduplication, and UTF-16 sorting feed exact replacement writes.
#[test]
fn changed_subjects_use_js_trim_utf16_order_and_guarded_generation() {
    let mut database = Database::existing();
    let supplementary = "\u{10000}";
    let private_use = "\u{e000}";
    let update = AdminFeaturePolicyUpdate::EnabledSubjects {
        enabled: true,
        subjects: vec![
            format!("\u{feff}{private_use}\u{feff}"),
            "\u{00a0}\u{00a0}".into(),
            format!("\u{2003}{supplementary}\u{2003}"),
            supplementary.into(),
        ],
    };

    let state = update_admin_feature_state(&mut database, FeatureFlagName::Leaderboards, &update)
        .expect("changed policy");

    assert_eq!(state.subjects, [supplementary, private_use]);
    assert_eq!(database.dirty.len(), 1);
    assert_eq!(database.dirty[0].enabled, Some(true));
    assert_eq!(database.dirty[0].kill_switch, None);
    assert_eq!(database.inserts[0].subjects, [supplementary, private_use]);
    assert_eq!(database.inserts[0].timestamp, 200);
    assert_eq!(database.generations.len(), 1);
    assert_eq!(
        database.generations[0].binds,
        [
            NativeEnrollmentSqlBind::FeatureFlagName("automaticLeaderboardCheckins"),
            NativeEnrollmentSqlBind::PolicyGeneration(7),
            NativeEnrollmentSqlBind::PolicyGeneration(8),
            NativeEnrollmentSqlBind::ModelUpdatedAtMilliseconds(300),
        ]
    );
    assert_eq!(database.trace.last().map(String::as_str), Some("commit"));
}

/// Lock order remains parent then automatic, including a primary-key conflict reread.
#[test]
fn missing_parent_conflict_rereads_before_parent_lock_and_automatic_lock() {
    let mut database = Database::existing();
    database.parent.enabled = true;
    database.automatic.generation = None;
    database.current_subjects = vec!["a".into()];
    database.select_outcomes = VecDeque::from([
        None,
        Some(FeatureFlagRow {
            enabled: true,
            kill_switch: false,
        }),
        Some(FeatureFlagRow {
            enabled: false,
            kill_switch: false,
        }),
    ]);
    database.insert_outcomes = VecDeque::from([None]);
    let update = AdminFeaturePolicyUpdate::EnabledSubjects {
        enabled: true,
        subjects: vec!["a".into()],
    };

    update_admin_feature_state(&mut database, FeatureFlagName::Leaderboards, &update)
        .expect("conflict reread no-op");

    let ordered = database
        .trace
        .iter()
        .filter(|event| {
            event.starts_with("savepoint")
                || event.starts_with("select")
                || event.starts_with("insert:")
                || event.starts_with("lock:")
        })
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        ordered,
        [
            "savepoint-parent",
            "select:leaderboards",
            "insert:leaderboards",
            "select:leaderboards",
            "lock:leaderboards",
            "savepoint-automatic",
            "select:automaticLeaderboardCheckins",
            "lock:automaticLeaderboardCheckins",
        ]
    );
}

/// Invalid generation is observed only after prior mutation effects and rolls them back.
#[test]
fn invalid_generation_after_writes_rolls_back_without_retry() {
    let mut database = Database::existing();
    database.automatic.generation = None;
    let update = AdminFeaturePolicyUpdate::EnabledSubjects {
        enabled: true,
        subjects: vec!["subject".into()],
    };

    let error = update_admin_feature_state(&mut database, FeatureFlagName::Leaderboards, &update)
        .expect_err("invalid generation");

    assert_eq!(error.attempt, 1);
    assert!(matches!(
        error.failure,
        ManagedNativePolicyFailure::Callback(AdminFeatureMutationFailure::InvalidGeneration)
    ));
    let update_position = database
        .trace
        .iter()
        .position(|event| event == "update-flag")
        .expect("dirty update");
    let rollback_position = database
        .trace
        .iter()
        .position(|event| event == "rollback")
        .expect("rollback");
    assert!(update_position < rollback_position);
    assert!(!database.trace.iter().any(|event| event == "generation"));
    assert!(!database.trace.iter().any(|event| event == "commit"));
}

/// A retryable callback driver error rolls back and rebuilds the full lock sequence.
#[test]
fn retryable_driver_failure_restarts_parent_and_automatic_locks() {
    let mut database = Database::existing();
    database.allowlist_failures.push_back("40001");
    let update = AdminFeaturePolicyUpdate::EnabledSubjects {
        enabled: true,
        subjects: vec!["subject".into()],
    };

    let state = update_admin_feature_state(&mut database, FeatureFlagName::Leaderboards, &update)
        .expect("second attempt");

    assert!(state.enabled);
    assert_eq!(
        database
            .trace
            .iter()
            .filter(|event| *event == "begin")
            .count(),
        2
    );
    assert_eq!(
        database
            .trace
            .iter()
            .filter(|event| *event == "lock:leaderboards")
            .count(),
        2
    );
    assert_eq!(
        database
            .trace
            .iter()
            .filter(|event| *event == "rollback")
            .count(),
        1
    );
    assert_eq!(
        database
            .trace
            .iter()
            .filter(|event| *event == "commit")
            .count(),
        1
    );
}

/// A guarded generation row-count failure rolls back instead of publishing state.
#[test]
fn generation_check_driver_failure_rolls_back_without_public_result() {
    let mut database = Database::existing();
    database
        .generation_results
        .push_back(Err("generation-mismatch"));
    let update = AdminFeaturePolicyUpdate::KillSwitch { enabled: true };

    let error = update_admin_feature_state(
        &mut database,
        FeatureFlagName::AutomaticLeaderboardCheckins,
        &update,
    )
    .expect_err("guarded generation mismatch");

    assert_eq!(error.attempt, 1);
    assert!(matches!(
        error.failure,
        ManagedNativePolicyFailure::Callback(AdminFeatureMutationFailure::Driver(
            "generation-mismatch"
        ))
    ));
    assert_eq!(database.trace.last().map(String::as_str), Some("rollback"));
    assert!(!database.trace.iter().any(|event| event == "commit"));
}

/// Installed normalized statement constants retain exact predicates and write scope.
#[test]
fn prepared_statements_keep_exact_scopes_and_bind_positions() {
    assert_eq!(
        ADMIN_FEATURE_ALLOWLIST_READ_SQL,
        r#"SELECT "subject" FROM "FeatureFlagAllowlists" AS "FeatureFlagAllowlist" WHERE "FeatureFlagAllowlist"."name" = $1 ORDER BY "FeatureFlagAllowlist"."subject" ASC;"#
    );
    assert!(ADMIN_FEATURE_LOCK_SQL.ends_with("WHERE \"FeatureFlag\".\"name\" = $1 FOR UPDATE;"));
    assert_eq!(
        ADMIN_FEATURE_UPDATE_ENABLED_SQL,
        r#"UPDATE "FeatureFlags" SET "enabled"=$1,"updatedAt"=$2 WHERE "name" = $3"#
    );
    assert_eq!(
        ADMIN_FEATURE_UPDATE_KILL_SQL,
        r#"UPDATE "FeatureFlags" SET "killSwitch"=$1,"updatedAt"=$2 WHERE "name" = $3"#
    );
    assert_eq!(
        ADMIN_FEATURE_DELETE_ALLOWLIST_SQL,
        r#"DELETE FROM "FeatureFlagAllowlists" WHERE "name" = $1"#
    );
    assert!(ADMIN_FEATURE_INSERT_ALLOWLIST_SQL.contains("UNNEST($2::text[])"));
}

/// The legacy parent update retains the exact locked kill-switch and subjects.
#[test]
fn legacy_enabled_only_preserves_locked_subjects_and_kill_policy() {
    let mut database = Database::existing();
    database.parent.kill_switch = true;
    database.current_subjects = vec!["subject-a".into(), "subject-b".into()];
    let result = update_admin_feature_state(
        &mut database,
        FeatureFlagName::Leaderboards,
        &AdminFeaturePolicyUpdate::EnabledOnly { enabled: true },
    )
    .expect("committed parent-only policy");
    assert!(result.enabled);
    assert!(result.kill_switch);
    assert_eq!(result.subjects, ["subject-a", "subject-b"]);
    assert_eq!(database.dirty[0].enabled, Some(true));
    assert_eq!(database.dirty[0].kill_switch, None);
    assert_eq!(database.inserts[0].subjects, ["subject-a", "subject-b"]);
    assert_eq!(database.generations.len(), 1);
    assert_eq!(database.trace.last().map(String::as_str), Some("commit"));
}

/// Retain one ordinary fixture mutation terminal through the application task port.
struct ApplicationOwner {
    trace: Arc<Mutex<Vec<String>>>,
}

impl crate::api::admin_feature_application::AdminFeatureApplicationOwner for ApplicationOwner {
    type ReadOwner = ReadOwner;
    type MutationDatabase = Database;
    type MutationReceipt = std::future::Ready<
        Result<
            AdminFeaturePolicyState,
            ManagedNativePolicyError<&'static str, AdminFeatureMutationFailure<&'static str>>,
        >,
    >;

    /// Preserve the actual independent read owner used above.
    fn read_owner(&self) -> Self::ReadOwner {
        ReadOwner {
            trace: Arc::clone(&self.trace),
        }
    }

    /// Supply a bounded inert transaction driver for the existing mutation.
    fn mutation_database(&self) -> Self::MutationDatabase {
        let mut database = Database::existing();
        database.current_subjects = vec!["subject-a".into()];
        database
    }

    /// Settle one finite owned transaction before publishing its terminal receipt.
    fn issue_mutation(
        &self,
        operation: impl Future<
            Output = Result<
                AdminFeaturePolicyState,
                ManagedNativePolicyError<&'static str, AdminFeatureMutationFailure<&'static str>>,
            >,
        > + Send
        + 'static,
    ) -> Self::MutationReceipt {
        self.trace.lock().unwrap().push("mutation-issue".into());
        let result = run(operation);
        self.trace.lock().unwrap().push("mutation-terminal".into());
        std::future::ready(result)
    }
}

/// The route-level application must delegate identity instead of synthesizing it.
struct ApplicationIdentity;

impl crate::http::application_owner::OwnerIdentityEffects for ApplicationIdentity {
    type Error = &'static str;

    /// Use the fixture clock only.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// No identity operation is needed in this already admitted application-effect test.
    fn user_info<'a>(
        &'a self,
        _: &'a str,
    ) -> impl Future<Output = Result<crate::http::application_owner::OwnerIdentity, Self::Error>>
    + Send
    + 'a {
        std::future::ready(Err("unused identity fixture"))
    }

    /// No identity fallback is needed.
    fn user_email<'a>(
        &'a self,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'a {
        std::future::ready(Err("unused identity fixture"))
    }
}

impl crate::http::admin_typed_confirmation::AdminConfirmationComparison for ApplicationIdentity {
    /// This already-admitted service-effect fixture never compares confirmation bytes.
    fn timing_safe_equal(&self, _: &[u8], _: &[u8]) -> bool {
        panic!("unused fixture comparison")
    }
}

/// Verify the real application adapter uses both established SQL owners.
#[test]
fn actual_feature_application_delegates_read_and_mutation_owners() {
    use crate::api::{
        admin_feature_application::AdminFeatureApplication,
        admin_feature_policy::AdminFeaturePolicyEffects,
    };
    let trace = Arc::new(Mutex::new(vec![]));
    let app = AdminFeatureApplication::new(
        ApplicationIdentity,
        ApplicationOwner {
            trace: Arc::clone(&trace),
        },
    );
    let read = run(app.read_feature(FeatureFlagName::Leaderboards)).unwrap();
    assert_eq!(read.subjects, ["subject-a", "subject-b"]);
    let updated = run(app.update_feature(
        FeatureFlagName::Leaderboards,
        AdminFeaturePolicyUpdate::EnabledOnly { enabled: true },
    ))
    .unwrap();
    assert!(updated.enabled);
    assert_eq!(updated.subjects, ["subject-a"]);
    assert_eq!(
        &trace.lock().unwrap()[8..],
        ["mutation-issue", "mutation-terminal"]
    );
}
