//! Closed synthetic account deletion transaction and external-effect custody regressions.

use super::*;
use crate::{
    http::application_revocation::{RevocationIdentityEffects, RevocationWatermark},
    persistence::{
        account_deletion_supporter_sql::{
            ACCOUNT_BILLING_CUSTOMER_LOCK_SQL, ACCOUNT_BILLING_DETACH_SQL,
            ACCOUNT_BILLING_SUBSCRIPTION_LOCK_SQL, ACCOUNT_BILLING_WORK_LOCK_SQL,
            AccountBillingCustomer, AccountBillingDetachBind, AccountBillingSubscription,
            AccountBillingWork,
        },
        native_enrollment_sql::{
            ADVANCE_AUTOMATIC_POLICY_GENERATION_SQL, NativeEnrollmentSqlBind,
            NativeEnrollmentSqlRows,
        },
    },
};
use std::{
    future::ready,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Waker},
};

const SUBJECT: &str = "fixture-subject";
const ENROLLMENT: &str = "00000000-0000-4000-8000-000000000007";
const ANONYMOUS_UUID: &str = "00000000-0000-4000-8000-000000000009";
const CUSTOMER: &str = "00000000-0000-4000-8000-000000000010";
const SOURCE_NOW: i64 = 1_795_608_000_000;
const MODEL_NOW: i64 = 1_795_610_096_789;

#[derive(Debug)]
enum Bind {
    Text(String),
    UuidArray(Vec<String>),
    Int4(i32),
    DateMillis(i64),
}

/// Capture only typed values from the inert fixture.
fn record_binds(binds: &[AccountDeletionBind<'_>]) -> Vec<Bind> {
    binds
        .iter()
        .map(|bind| match bind {
            AccountDeletionBind::Text(value) => Bind::Text((*value).into()),
            AccountDeletionBind::UuidArray(value) => Bind::UuidArray(value.to_vec()),
            AccountDeletionBind::Int4(value) => Bind::Int4(*value),
            AccountDeletionBind::DateMillis(value) => Bind::DateMillis(*value),
        })
        .collect()
}

pub(crate) struct State {
    pub(crate) trace: Vec<String>,
    sql: Vec<(&'static str, &'static str, Vec<Bind>)>,
    pub(crate) billing_blocked: bool,
    enrollments_present: bool,
    generation: i64,
    configured: bool,
    pub(crate) identity_failure: bool,
    cleanup_failure: bool,
    dual_cleanup_failure: bool,
    duplicate_cleanup_sequence: bool,
    cleanup_settled: usize,
    pub(crate) commit_failure: bool,
    pub(crate) rollback_failure: bool,
    pub(crate) retirement_failure: bool,
    foreign_enrollment: bool,
}

impl Default for State {
    /// Start one independent source fixture.
    fn default() -> Self {
        Self {
            trace: Vec::new(),
            sql: Vec::new(),
            billing_blocked: false,
            enrollments_present: true,
            generation: 4,
            configured: true,
            identity_failure: false,
            cleanup_failure: false,
            dual_cleanup_failure: false,
            duplicate_cleanup_sequence: false,
            cleanup_settled: 0,
            commit_failure: false,
            rollback_failure: false,
            retirement_failure: false,
            foreign_enrollment: false,
        }
    }
}

impl State {
    /// Retain source-visible action order and exact direct statement values.
    fn record(&mut self, name: &'static str, sql: &'static str, binds: Vec<Bind>) {
        self.trace.push(name.into());
        self.sql.push((name, sql, binds));
    }

    /// Record only the already-reviewed shared source effect label.
    fn event(&mut self, value: &str) {
        self.trace.push(value.into());
    }
}

#[derive(Clone)]
pub(crate) struct Fixture(pub(crate) Arc<Mutex<State>>);

impl Fixture {
    /// Construct a closed state shared by the inert database and identity ports.
    pub(crate) fn new(state: State) -> Self {
        Self(Arc::new(Mutex::new(state)))
    }

    /// Read the exact observed trace after the transaction terminal.
    fn emit(&self, name: &str, sql: bool) {
        let state = self.0.lock().unwrap();
        // the first source case includes every direct SQL statement and typed bind
        if sql {
            for (label, statement, binds) in &state.sql {
                println!("ACCOUNT_DELETE_SQL\t{label}\t{statement}\t{binds:?}");
            }
        }
        println!("ACCOUNT_DELETE_TRACE\t{name}\t{}", state.trace.join("|"));
    }
}

impl AccountDeletionDatabase for Fixture {
    type Transaction = Self;
    /// Begin one source transaction and retain fixture custody.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, &'static str>> + Send {
        self.0.lock().unwrap().event("begin");
        ready(Ok(self.clone()))
    }
}

impl RevocationIdentityEffects for Fixture {
    type Error = &'static str;
    /// Use only a synthetic digest, without a real secret or credential.
    fn subject_digest(&mut self, subject: &str) -> Result<Option<[u8; 32]>, Self::Error> {
        assert_eq!(subject, SUBJECT);
        Ok(self.0.lock().unwrap().configured.then_some([0x12; 32]))
    }
}

impl RevocationWriteEffects for Fixture {
    /// Observe the accepted shared revocation owner within the caller transaction.
    fn upsert(
        &mut self,
        digest: [u8; 32],
        watermark: RevocationWatermark,
        scope: RevocationWriteScope,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(digest, [0x12; 32]);
        assert_eq!(scope, RevocationWriteScope::CallerTransaction);
        assert_eq!(
            watermark,
            RevocationWatermark {
                revoked_after_ms: SOURCE_NOW,
                expires_at_ms: SOURCE_NOW + 86_400_000
            }
        );
        self.0.lock().unwrap().event("revoke");
        ready(Ok(()))
    }
}

impl AccountDeletionSupporterSqlTransport for Fixture {
    type Error = &'static str;

    /// The first billing guard and later detach use the same exact current lock.
    fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<AccountBillingCustomer>, Self::Error>> + Send + 'a {
        assert_eq!(sql, ACCOUNT_BILLING_CUSTOMER_LOCK_SQL);
        assert_eq!(subject, SUBJECT);
        let mut state = self.0.lock().unwrap();
        // distinguish the source billing predicate from the later shared detach owner
        if state.trace.iter().any(|value| value == "revoke") {
            state.event("detach");
        } else {
            state.event("billing-customer");
        }
        ready(Ok(Some(AccountBillingCustomer {
            id: CUSTOMER.into(),
            subject: Some(SUBJECT.into()),
            detached_at_millis: None,
            runtime_projection_generation: 7,
        })))
    }

    /// Observe the actual billing-work lock before subscription evaluation.
    fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        id: &'a str,
    ) -> impl Future<Output = Result<Vec<AccountBillingWork>, Self::Error>> + Send + 'a {
        assert_eq!(sql, ACCOUNT_BILLING_WORK_LOCK_SQL);
        assert_eq!(id, CUSTOMER);
        let mut state = self.0.lock().unwrap();
        state.event("billing-work");
        ready(Ok(vec![AccountBillingWork {
            customer_id: CUSTOMER.into(),
            state: if state.billing_blocked {
                "running"
            } else {
                "idle"
            }
            .into(),
        }]))
    }

    /// Observe the actual billing subscription lock even if work is active.
    fn lock_subscriptions<'a>(
        &'a mut self,
        sql: &'static str,
        id: &'a str,
    ) -> impl Future<Output = Result<Vec<AccountBillingSubscription>, Self::Error>> + Send + 'a
    {
        assert_eq!(sql, ACCOUNT_BILLING_SUBSCRIPTION_LOCK_SQL);
        assert_eq!(id, CUSTOMER);
        self.0.lock().unwrap().event("billing-subscriptions");
        ready(Ok(Vec::new()))
    }

    /// Use exact inert source and model clocks.
    fn source_now_millis(&mut self) -> i64 {
        SOURCE_NOW
    }

    /// Use the installed model clock pinned by the Node oracle.
    fn model_timestamp_millis(&mut self) -> i64 {
        MODEL_NOW
    }

    /// Observe the accepted concrete detach bind without any external billing change.
    fn detach_customer<'a>(
        &'a mut self,
        sql: &'static str,
        bind: AccountBillingDetachBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        assert_eq!(sql, ACCOUNT_BILLING_DETACH_SQL);
        assert_eq!(
            bind,
            AccountBillingDetachBind {
                detached_at_millis: SOURCE_NOW,
                runtime_projection_generation: 8,
                subject: None,
                updated_at_millis: MODEL_NOW,
                customer_id: CUSTOMER.into(),
            }
        );
        ready(Ok(()))
    }
}

pub(crate) struct CleanupReceipt {
    fixture: Fixture,
    label: &'static str,
    pending_once: bool,
    failed: bool,
    precompleted_sequence: Option<u64>,
}

impl Future for CleanupReceipt {
    type Output = AccountDeletionCleanupCompletion<&'static str>;

    /// Retain each issued cleanup across a pending poll and record definitive settlement.
    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        // all three operations must already be started before any is observed
        assert!(
            self.fixture
                .0
                .lock()
                .unwrap()
                .trace
                .iter()
                .any(|value| value == "delete-allowlist")
        );
        if self.pending_once {
            self.pending_once = false;
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        let sequence = {
            let mut state = self.fixture.0.lock().unwrap();
            state.cleanup_settled += 1;
            self.precompleted_sequence
                .unwrap_or(state.cleanup_settled as u64)
        };
        Poll::Ready(AccountDeletionCleanupCompletion {
            sequence,
            outcome: if self.failed { Err(self.label) } else { Ok(()) },
        })
    }
}

impl AccountDeletionTransaction for Fixture {
    type DeleteReceipt = CleanupReceipt;

    /// Observe the accepted shared nested flag-owner operation and lock.
    fn lock_policy_flag(
        &mut self,
        flag: AccountDeletionPolicyFlag,
    ) -> impl Future<Output = Result<i64, &'static str>> + Send {
        let mut state = self.0.lock().unwrap();
        state.event(&format!("flag-find:{}", flag.as_str()));
        state.event(&format!("flag-lock:{}", flag.as_str()));
        ready(Ok(state.generation))
    }

    /// Capture exact prepared statements and opaque fixture values.
    fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [AccountDeletionBind<'a>],
    ) -> impl Future<Output = Result<(), &'static str>> + Send + 'a {
        let mut state = self.0.lock().unwrap();
        let label = match sql {
            ACQUIRE_SUBJECT_AUTHORIZATION_LOCK => {
                assert_eq!(
                    binds,
                    [
                        AccountDeletionBind::Int4(0x12121212),
                        AccountDeletionBind::Int4(0x12121212)
                    ]
                );
                // verify the fixture recorder preserves both exact lock-key integers
                assert!(matches!(
                    record_binds(binds).as_slice(),
                    [Bind::Int4(left), Bind::Int4(right)]
                        if *left == 0x12121212 && *right == 0x12121212
                ));
                state.event("subject-lock");
                return ready(Ok(()));
            }
            ACCOUNT_DELETE_ALLOWLIST_LOCK_SQL
                if binds[0] == AccountDeletionBind::Text("leaderboards") =>
            {
                "allow-parent"
            }
            ACCOUNT_DELETE_ALLOWLIST_LOCK_SQL => "allow-automatic",
            ACCOUNT_DELETE_PROFILE_LOCK_SQL => "profile-lock",
            ACCOUNT_DELETE_RECEIPTS_LOCK_SQL => "receipt-lock",
            ACCOUNT_DELETE_PRESENCES_LOCK_SQL => "presence-lock",
            ACCOUNT_DELETE_CHECKINS_LOCK_SQL => "checkin-lock",
            ACCOUNT_DELETE_RECEIPTS_SQL => "delete-receipts",
            ACCOUNT_DELETE_ENROLLMENTS_SQL => "delete-enrollments",
            ACCOUNT_ANONYMIZE_CHECKINS_SQL => "anonymize-checkins",
            ACCOUNT_DELETE_PRESENCES_SQL => "delete-presences",
            ACCOUNT_DELETE_PROFILE_SQL => "delete-profile",
            _ => panic!("unexpected direct statement"),
        };
        state.record(label, sql, record_binds(binds));
        ready(Ok(()))
    }

    /// Return only the locked subject enrollment identities.
    fn lock_enrollments<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Vec<AccountDeletionEnrollment>, &'static str>> + Send + 'a
    {
        assert_eq!(sql, ACCOUNT_DELETE_ENROLLMENTS_LOCK_SQL);
        assert_eq!(subject, SUBJECT);
        let mut state = self.0.lock().unwrap();
        state.record("enrollment-lock", sql, vec![Bind::Text(subject.into())]);
        ready(Ok(if state.enrollments_present {
            vec![AccountDeletionEnrollment {
                enrollment_id: ENROLLMENT.into(),
                subject: if state.foreign_enrollment {
                    "foreign-fixture"
                } else {
                    subject
                }
                .into(),
            }]
        } else {
            Vec::new()
        }))
    }

    /// Generate one deterministic synthetic v4 identity, never a real one.
    fn random_uuid_v4(&mut self) -> String {
        self.0.lock().unwrap().event("anonymous-id");
        ANONYMOUS_UUID.into()
    }

    /// Observe the exact accepted shared guarded generation plan.
    fn advance_generation(
        &mut self,
        plan: NativeEnrollmentSqlPlan<'static, 4>,
    ) -> impl Future<Output = Result<(), &'static str>> + Send {
        assert_eq!(plan.statement, ADVANCE_AUTOMATIC_POLICY_GENERATION_SQL);
        assert_eq!(plan.rows, NativeEnrollmentSqlRows::ExactlyOne);
        assert_eq!(
            plan.binds,
            [
                NativeEnrollmentSqlBind::FeatureFlagName("automaticLeaderboardCheckins"),
                NativeEnrollmentSqlBind::PolicyGeneration(4),
                NativeEnrollmentSqlBind::PolicyGeneration(5),
                NativeEnrollmentSqlBind::ModelUpdatedAtMilliseconds(MODEL_NOW),
            ]
        );
        self.0.lock().unwrap().event("advance-generation");
        ready(Ok(()))
    }

    /// Start all cleanup effects immediately, while retaining their pending receipts.
    fn issue_cleanup(&mut self, sql: &'static str, subject: String) -> Self::DeleteReceipt {
        let label = match sql {
            ACCOUNT_DELETE_SETTINGS_SQL => "delete-settings",
            ACCOUNT_DELETE_TICKETS_SQL => "delete-tickets",
            ACCOUNT_DELETE_ALLOWLIST_SQL => "delete-allowlist",
            _ => panic!("unexpected cleanup statement"),
        };
        assert_eq!(subject, SUBJECT);
        let mut state = self.0.lock().unwrap();
        state.record(label, sql, vec![Bind::Text(subject)]);
        CleanupReceipt {
            fixture: self.clone(),
            label,
            pending_once: !state.dual_cleanup_failure && label != "delete-settings",
            failed: (state.cleanup_failure && label == "delete-settings")
                || (state.dual_cleanup_failure && label != "delete-allowlist"),
            precompleted_sequence: if state.duplicate_cleanup_sequence {
                Some(1)
            } else {
                state.dual_cleanup_failure.then_some(match label {
                    "delete-settings" => 2,
                    "delete-tickets" => 1,
                    _ => 3,
                })
            },
        }
    }

    /// Observe commit only after complete foreground and cleanup settlement.
    fn commit(&mut self) -> impl Future<Output = Result<(), &'static str>> + Send {
        let mut state = self.0.lock().unwrap();
        assert_eq!(state.cleanup_settled, 3);
        state.event("commit");
        ready(if state.commit_failure {
            Err("commit")
        } else {
            Ok(())
        })
    }

    /// Never issue a blind rollback after a failed commit.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), &'static str>> + Send {
        let mut state = self.0.lock().unwrap();
        state.event("retire-commit");
        ready(if state.retirement_failure {
            Err("retire")
        } else {
            Ok(())
        })
    }

    /// Assert no started cleanup remains outstanding before a rollback.
    fn rollback(&mut self) -> impl Future<Output = Result<(), &'static str>> + Send {
        let mut state = self.0.lock().unwrap();
        assert!(matches!(state.cleanup_settled, 0 | 3));
        state.event("rollback");
        ready(if state.rollback_failure {
            Err("rollback")
        } else {
            Ok(())
        })
    }

    /// Retire a failed rollback without declaring the database outcome successful.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), &'static str>> + Send {
        let mut state = self.0.lock().unwrap();
        state.event("retire-rollback");
        ready(if state.retirement_failure {
            Err("retire")
        } else {
            Ok(())
        })
    }
}

impl AccountDeletionIdentity for Fixture {
    type Error = &'static str;

    /// Observe only the synthetic verified identity effect, never contacting a provider.
    fn delete_auth0_user<'a>(
        &'a mut self,
        subject: &'a str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        assert_eq!(subject, SUBJECT);
        let mut state = self.0.lock().unwrap();
        assert_eq!(state.cleanup_settled, 3);
        state.event("delete-auth0");
        ready(if state.identity_failure {
            Err("identity")
        } else {
            Ok(())
        })
    }
}

/// Poll deterministic fixture operations until all issued receipts settle.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // the fixture has only a bounded number of intentionally pending polls
    for _ in 0..8 {
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("source fixture did not settle")
}

/// Execute the actual candidate source through its synthetic database and provider owners.
fn run(
    fixture: &Fixture,
    mode: AccountDeletionMode,
) -> Result<AccountDeletionComplete, AccountDeletionError<&'static str, &'static str>> {
    settle(delete_account(
        &mut fixture.clone(),
        &mut fixture.clone(),
        SUBJECT,
        mode,
        None,
    ))
}

/// The actual source self-deletion order includes billing reads, SQL and Auth0 before commit.
#[test]
fn exact_source_self_account() {
    let fixture = Fixture::new(State::default());
    assert_eq!(
        run(
            &fixture,
            AccountDeletionMode::UserAccount {
                continuing_billing_acknowledged: false
            }
        )
        .unwrap()
        .identity,
        AccountIdentityDeletion::Complete
    );
    // the actual typed fixture must preserve every distinct database binding domain
    {
        let state = fixture.0.lock().unwrap();
        let binds = state.sql.iter().flat_map(|(_, _, values)| values);
        let values: Vec<_> = binds.collect();
        assert!(
            values
                .iter()
                .any(|bind| matches!(bind, Bind::Text(value) if value == SUBJECT))
        );
        assert!(
            values
                .iter()
                .any(|bind| matches!(bind, Bind::UuidArray(value) if value == &[ENROLLMENT]))
        );
        assert!(
            values
                .iter()
                .any(|bind| matches!(bind, Bind::DateMillis(value) if *value == MODEL_NOW))
        );
    }
    fixture.emit("self", true);
}

/// A required billing acknowledgement rolls back before revocation or identity deletion.
#[test]
fn exact_source_billing_blocked() {
    let fixture = Fixture::new(State {
        billing_blocked: true,
        ..State::default()
    });
    let error = run(
        &fixture,
        AccountDeletionMode::UserAccount {
            continuing_billing_acknowledged: false,
        },
    )
    .unwrap_err();
    assert!(matches!(
        error.failure,
        AccountDeletionFailure::BillingAcknowledgementRequired
    ));
    assert_eq!(error.identity, AccountIdentityDeletion::NotAttempted);
    fixture.emit("blocked", false);
}

/// Acknowledged self deletion skips the source billing predicate but not detachment.
#[test]
fn exact_source_acknowledged() {
    let fixture = Fixture::new(State {
        billing_blocked: true,
        ..State::default()
    });
    assert_eq!(
        run(
            &fixture,
            AccountDeletionMode::UserAccount {
                continuing_billing_acknowledged: true
            }
        )
        .unwrap()
        .identity,
        AccountIdentityDeletion::Complete
    );
    fixture.emit("acknowledged", false);
}

/// Owner app-data deletion retains Auth0 and skips receipt branches when no enrollments exist.
#[test]
fn exact_source_owner_data_only() {
    let fixture = Fixture::new(State {
        billing_blocked: true,
        enrollments_present: false,
        ..State::default()
    });
    assert_eq!(
        run(&fixture, AccountDeletionMode::OwnerDataOnly)
            .unwrap()
            .identity,
        AccountIdentityDeletion::NotAttempted
    );
    fixture.emit("owner", false);
}

/// Rejected identity effects roll back the app-data mutation without claiming identity certainty.
#[test]
fn exact_source_identity_failure() {
    let fixture = Fixture::new(State {
        identity_failure: true,
        ..State::default()
    });
    let error = run(
        &fixture,
        AccountDeletionMode::UserAccount {
            continuing_billing_acknowledged: true,
        },
    )
    .unwrap_err();
    assert!(matches!(
        error.failure,
        AccountDeletionFailure::Identity("identity")
    ));
    assert_eq!(
        error.identity,
        AccountIdentityDeletion::AttemptedUnconfirmed
    );
    fixture.emit("identity-failure", false);
}

/// A commit failure after identity deletion never starts a second transaction or blind rollback.
#[test]
fn commit_failure_keeps_identity_outcome_and_retires() {
    let fixture = Fixture::new(State {
        commit_failure: true,
        retirement_failure: true,
        ..State::default()
    });
    let error = run(
        &fixture,
        AccountDeletionMode::UserAccount {
            continuing_billing_acknowledged: true,
        },
    )
    .unwrap_err();
    assert!(matches!(
        error.failure,
        AccountDeletionFailure::Commit("commit")
    ));
    assert_eq!(error.identity, AccountIdentityDeletion::Complete);
    assert_eq!(error.retirement_failure, Some("retire"));
    let state = fixture.0.lock().unwrap();
    assert_eq!(
        state.trace.iter().filter(|value| *value == "begin").count(),
        1
    );
    assert!(!state.trace.iter().any(|value| value == "rollback"));
    assert_eq!(state.trace.last().unwrap(), "retire-commit");
}

/// All issued cleanup receipts drain even when one rejection is immediately observable.
#[test]
fn cleanup_failure_drains_and_preserves_rollback_failures() {
    let fixture = Fixture::new(State {
        cleanup_failure: true,
        rollback_failure: true,
        retirement_failure: true,
        ..State::default()
    });
    let error = run(
        &fixture,
        AccountDeletionMode::UserAccount {
            continuing_billing_acknowledged: true,
        },
    )
    .unwrap_err();
    assert!(matches!(
        error.failure,
        AccountDeletionFailure::Sql(AccountDeletionPhase::DeleteSettings, "delete-settings")
    ));
    assert_eq!(error.identity, AccountIdentityDeletion::NotAttempted);
    assert_eq!(error.rollback_failure, Some("rollback"));
    assert_eq!(error.retirement_failure, Some("retire"));
    let state = fixture.0.lock().unwrap();
    assert_eq!(state.cleanup_settled, 3);
    assert!(!state.trace.iter().any(|value| value == "delete-auth0"));
}

/// Reject unavailable revocation or incoherent policy rows before downstream mutation.
#[test]
fn authority_and_generation_errors_fail_closed() {
    let fixture = Fixture::new(State {
        configured: false,
        ..State::default()
    });
    let error = run(&fixture, AccountDeletionMode::OwnerDataOnly).unwrap_err();
    assert!(matches!(
        error.failure,
        AccountDeletionFailure::UnconfiguredRevocation
    ));
    assert_eq!(fixture.0.lock().unwrap().trace, ["begin", "rollback"]);
    let fixture = Fixture::new(State {
        foreign_enrollment: true,
        ..State::default()
    });
    let error = run(&fixture, AccountDeletionMode::OwnerDataOnly).unwrap_err();
    assert!(matches!(
        error.failure,
        AccountDeletionFailure::IncoherentEnrollment
    ));
    assert!(
        !fixture
            .0
            .lock()
            .unwrap()
            .trace
            .iter()
            .any(|value| value == "revoke")
    );
    let fixture = Fixture::new(State {
        generation: 9_007_199_254_740_991,
        ..State::default()
    });
    let error = run(&fixture, AccountDeletionMode::OwnerDataOnly).unwrap_err();
    assert!(matches!(
        error.failure,
        AccountDeletionFailure::InvalidGeneration
    ));
    let state = fixture.0.lock().unwrap();
    // the source generation check occurs after profile removal but before cleanup
    assert!(state.trace.iter().any(|value| value == "delete-profile"));
    assert!(!state.trace.iter().any(|value| value == "delete-settings"));
    assert_eq!(state.trace.last().unwrap(), "rollback");
}

/// Choose the actual earlier rejection even when both receipts are ready before polling.
#[test]
fn cleanup_chooses_earliest_settled_rejection() {
    let fixture = Fixture::new(State {
        dual_cleanup_failure: true,
        ..State::default()
    });
    let error = run(&fixture, AccountDeletionMode::OwnerDataOnly).unwrap_err();
    assert!(matches!(
        error.failure,
        AccountDeletionFailure::Sql(AccountDeletionPhase::DeleteTickets, "delete-tickets")
    ));
    assert_eq!(fixture.0.lock().unwrap().cleanup_settled, 3);
    println!("ACCOUNT_DELETE_FIRST_FAILURE\tdelete-tickets");
}

/// Duplicate owner completion order cannot turn ambiguous custody into a committed result.
#[test]
fn cleanup_rejects_incoherent_settlement_order() {
    let fixture = Fixture::new(State {
        duplicate_cleanup_sequence: true,
        ..State::default()
    });
    let error = run(&fixture, AccountDeletionMode::OwnerDataOnly).unwrap_err();
    assert!(matches!(
        error.failure,
        AccountDeletionFailure::IncoherentCleanupOrder
    ));
    let state = fixture.0.lock().unwrap();
    assert_eq!(state.cleanup_settled, 3);
    assert_eq!(state.trace.last().unwrap(), "rollback");
}
