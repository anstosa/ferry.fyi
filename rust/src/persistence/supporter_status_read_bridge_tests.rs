use super::*;
use crate::{
    contract::generated_supporter::{SupporterAccessState, SupporterLifecycleState},
    http::application_revocation::{
        RevocationIdentityEffects, RevocationReadEffects, RevocationScope, RevocationWatermark,
    },
    persistence::{
        account_deletion_supporter_sql::ACCOUNT_BILLING_CUSTOMER_LOCK_SQL,
        admin_session_revocation_sql::ACQUIRE_SUBJECT_AUTHORIZATION_LOCK,
        supporter_customer_admission::{
            SUPPORTER_CUSTOMER_INSERT_SQL, SupporterAdmissionCustomer,
            SupporterCustomerAdmissionTerminalSink, SupporterCustomerAdmissionTransaction,
            SupporterCustomerCreateBind,
        },
        supporter_runtime_read::{
            ALLOWLIST_SQL, AUTHORITY_POLICY_ID, POLICY_SQL, RuntimeEntitlement,
            SupporterRuntimeReadError,
        },
        supporter_status_application::{
            LAST_ENTITLEMENT_SQL, STATUS_PROFILE_SQL, SupporterStatusReadError, supporter_status,
        },
    },
};
use std::{
    future::{Future, ready},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const SUBJECT: &str = "subject";
const CUSTOMER_ID: &str = "00000000-0000-4000-8000-000000000007";
const DIGEST: [u8; 32] = [1; 32];

/// Select one closed admission outcome without touching an external database.
#[derive(Clone, Copy)]
enum AdmissionMode {
    Allow,
    Deny,
    DenyWithUncertainRollback,
}

/// A complete retained copy of the accepted admission result.
#[derive(Debug, PartialEq)]
enum RetainedAdmission {
    Success {
        subject: String,
        id: String,
    },
    Failure {
        subject: String,
        error: SupporterCustomerAdmissionError<&'static str>,
    },
}

#[derive(Default)]
struct Evidence {
    events: Vec<String>,
    retained: Vec<RetainedAdmission>,
}

/// Copy the fixture's static failure while preserving its exact variant.
fn copy_failure(
    failure: &SupporterCustomerAdmissionFailure<&'static str>,
) -> SupporterCustomerAdmissionFailure<&'static str> {
    // preserve every accepted failure phase independently from terminal state
    match failure {
        SupporterCustomerAdmissionFailure::Begin(error) => {
            SupporterCustomerAdmissionFailure::Begin(*error)
        }
        SupporterCustomerAdmissionFailure::SubjectDigest(error) => {
            SupporterCustomerAdmissionFailure::SubjectDigest(*error)
        }
        SupporterCustomerAdmissionFailure::UnconfiguredRevocation => {
            SupporterCustomerAdmissionFailure::UnconfiguredRevocation
        }
        SupporterCustomerAdmissionFailure::SubjectLock(error) => {
            SupporterCustomerAdmissionFailure::SubjectLock(*error)
        }
        SupporterCustomerAdmissionFailure::FirstRevocation(error) => {
            SupporterCustomerAdmissionFailure::FirstRevocation(*error)
        }
        SupporterCustomerAdmissionFailure::CustomerRead(error) => {
            SupporterCustomerAdmissionFailure::CustomerRead(*error)
        }
        SupporterCustomerAdmissionFailure::CustomerInsert(error) => {
            SupporterCustomerAdmissionFailure::CustomerInsert(*error)
        }
        SupporterCustomerAdmissionFailure::IncoherentCustomer => {
            SupporterCustomerAdmissionFailure::IncoherentCustomer
        }
        SupporterCustomerAdmissionFailure::Unauthorized => {
            SupporterCustomerAdmissionFailure::Unauthorized
        }
        SupporterCustomerAdmissionFailure::SecondRevocation(error) => {
            SupporterCustomerAdmissionFailure::SecondRevocation(*error)
        }
        SupporterCustomerAdmissionFailure::Commit(error) => {
            SupporterCustomerAdmissionFailure::Commit(*error)
        }
    }
}

/// Copy the fixture's static terminal including cleanup uncertainty.
fn copy_terminal(
    terminal: &SupporterCustomerTransactionTerminal<&'static str>,
) -> SupporterCustomerTransactionTerminal<&'static str> {
    // preserve every accepted terminal field before the observer narrows any failure
    match terminal {
        SupporterCustomerTransactionTerminal::StartFailed { retirement_error } => {
            SupporterCustomerTransactionTerminal::StartFailed {
                retirement_error: *retirement_error,
            }
        }
        SupporterCustomerTransactionTerminal::RolledBack => {
            SupporterCustomerTransactionTerminal::RolledBack
        }
        SupporterCustomerTransactionTerminal::RollbackUncertain {
            rollback_error,
            retirement_error,
        } => SupporterCustomerTransactionTerminal::RollbackUncertain {
            rollback_error: *rollback_error,
            retirement_error: *retirement_error,
        },
        SupporterCustomerTransactionTerminal::CommitUncertain { retirement_error } => {
            SupporterCustomerTransactionTerminal::CommitUncertain {
                retirement_error: *retirement_error,
            }
        }
    }
}

/// Copy both nested error dimensions observed by the retained terminal sink.
fn copy_admission_error(
    error: &SupporterCustomerAdmissionError<&'static str>,
) -> SupporterCustomerAdmissionError<&'static str> {
    SupporterCustomerAdmissionError {
        failure: copy_failure(&error.failure),
        terminal: copy_terminal(&error.terminal),
    }
}

#[derive(Clone)]
struct AdmissionDatabase {
    evidence: Arc<Mutex<Evidence>>,
    mode: AdmissionMode,
}

impl RevocationIdentityEffects for AdmissionDatabase {
    type Error = &'static str;

    /// Derive one fixed digest for the closed fixture subject.
    fn subject_digest(&mut self, subject: &str) -> Result<Option<[u8; 32]>, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.evidence
            .lock()
            .expect("evidence poisoned")
            .events
            .push("digest".into());
        Ok(Some(DIGEST))
    }
}

impl RevocationReadEffects for AdmissionDatabase {
    /// Reject standalone cleanup because admission owns a caller transaction.
    fn cleanup_expired(&mut self, _: i64) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected cleanup"))
    }

    /// Return the configured locked revocation result without external storage.
    fn read(
        &mut self,
        digest: [u8; 32],
        scope: RevocationScope,
    ) -> impl Future<Output = Result<Option<RevocationWatermark>, Self::Error>> + Send {
        assert_eq!(digest, DIGEST);
        assert_eq!(scope, RevocationScope::CallerTransaction { lock: true });
        self.evidence
            .lock()
            .expect("evidence poisoned")
            .events
            .push("revocation".into());
        // only denial modes expose a live inclusive watermark
        let watermark = match self.mode {
            AdmissionMode::Allow => None,
            AdmissionMode::Deny | AdmissionMode::DenyWithUncertainRollback => {
                Some(RevocationWatermark {
                    expires_at_ms: 3_000,
                    revoked_after_ms: 2_000,
                })
            }
        };
        ready(Ok(watermark))
    }
}

impl SupporterCustomerAdmissionTransaction for AdmissionDatabase {
    type TransactionError = &'static str;

    /// Capture the exact advisory statement and digest-derived lock keys.
    fn acquire_subject_lock(
        &mut self,
        sql: &'static str,
        first_key: i32,
        second_key: i32,
    ) -> impl Future<Output = Result<(), Self::TransactionError>> + Send {
        assert_eq!(sql, ACQUIRE_SUBJECT_AUTHORIZATION_LOCK);
        assert_eq!((first_key, second_key), (16_843_009, 16_843_009));
        self.evidence
            .lock()
            .expect("evidence poisoned")
            .events
            .push("lock".into());
        ready(Ok(()))
    }

    /// Sample one valid source clock for both revocation guards.
    fn source_now_millis(&mut self) -> i64 {
        self.evidence
            .lock()
            .expect("evidence poisoned")
            .events
            .push("clock".into());
        1_000
    }

    /// Return one coherent attached customer from the locked source lookup.
    fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<SupporterAdmissionCustomer>, Self::TransactionError>>
    + Send
    + 'a {
        assert_eq!(sql, ACCOUNT_BILLING_CUSTOMER_LOCK_SQL);
        assert_eq!(subject, SUBJECT);
        self.evidence
            .lock()
            .expect("evidence poisoned")
            .events
            .push("customer".into());
        ready(Ok(Some(SupporterAdmissionCustomer {
            ads_enabled: true,
            detached_at_millis: None,
            id: CUSTOMER_ID.into(),
            runtime_projection_generation: 9_007_199_254_740_993,
            subject: Some(SUBJECT.into()),
        })))
    }

    /// Reject unexpected allocation after the fixture's existing customer read.
    fn random_uuid_v4(&mut self) -> String {
        panic!("unexpected customer allocation")
    }

    /// Reject unexpected model clock allocation for an existing customer.
    fn model_timestamp_millis(&mut self) -> i64 {
        panic!("unexpected model timestamp")
    }

    /// Reject unexpected insertion after the fixture's existing customer read.
    fn insert_customer(
        &mut self,
        sql: &'static str,
        _: SupporterCustomerCreateBind,
    ) -> impl Future<Output = Result<SupporterAdmissionCustomer, Self::TransactionError>> + Send
    {
        assert_eq!(sql, SUPPORTER_CUSTOMER_INSERT_SQL);
        ready(Err("unexpected insert"))
    }

    /// Commit each successful fresh admission exactly once.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::TransactionError>> + Send {
        self.evidence
            .lock()
            .expect("evidence poisoned")
            .events
            .push("commit".into());
        ready(Ok(()))
    }

    /// Reject retirement because the fixture commit never fails.
    fn discard_failed_commit(
        &mut self,
    ) -> impl Future<Output = Result<(), Self::TransactionError>> + Send {
        ready(Err("unexpected commit retirement"))
    }

    /// Preserve a certain or uncertain rollback according to the configured source case.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::TransactionError>> + Send {
        self.evidence
            .lock()
            .expect("evidence poisoned")
            .events
            .push("rollback".into());
        // only the explicit uncertainty case loses the rollback terminal
        ready(match self.mode {
            AdmissionMode::DenyWithUncertainRollback => Err("rollback"),
            AdmissionMode::Allow | AdmissionMode::Deny => Ok(()),
        })
    }

    /// Retire the unusable connection while retaining its own failure.
    fn discard_failed_rollback(
        &mut self,
    ) -> impl Future<Output = Result<(), Self::TransactionError>> + Send {
        self.evidence
            .lock()
            .expect("evidence poisoned")
            .events
            .push("discard-rollback".into());
        ready(Err("retirement"))
    }
}

impl SupporterCustomerAdmissionDatabase for AdmissionDatabase {
    type Error = &'static str;
    type Transaction = Self;

    /// Start one new transaction for every bridge admission call.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.evidence
            .lock()
            .expect("evidence poisoned")
            .events
            .push("begin".into());
        ready(Ok(self.clone()))
    }

    /// Reject retirement because the fixture begin never fails.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected begin retirement"))
    }
}

struct TerminalSink {
    evidence: Arc<Mutex<Evidence>>,
    subject: String,
}

impl SupporterCustomerAdmissionTerminalSink<&'static str> for TerminalSink {
    /// Retain the complete nested result before the receipt can resolve.
    fn retain_terminal(
        &mut self,
        result: &Result<RuntimeCustomer, SupporterCustomerAdmissionError<&'static str>>,
    ) {
        let mut evidence = self.evidence.lock().expect("evidence poisoned");
        evidence.events.push("retain".into());
        // copy the full structured fixture result rather than only its response mapping
        evidence.retained.push(match result {
            Ok(customer) => RetainedAdmission::Success {
                subject: self.subject.clone(),
                id: customer.id.clone(),
            },
            Err(error) => RetainedAdmission::Failure {
                subject: self.subject.clone(),
                error: copy_admission_error(error),
            },
        });
    }
}

struct AdmissionOwner {
    database: AdmissionDatabase,
}

type AdmissionReceipt = Pin<
    Box<
        dyn Future<Output = Result<RuntimeCustomer, SupporterCustomerAdmissionError<&'static str>>>
            + Send,
    >,
>;

impl SupporterCustomerAdmissionTaskOwner for AdmissionOwner {
    type Database = AdmissionDatabase;
    type Receipt = AdmissionReceipt;
    type TerminalSink = TerminalSink;

    /// Produce a fresh inert database capability for one retained task.
    fn database(&self) -> Self::Database {
        self.database.clone()
    }

    /// Bind terminal evidence to the exact admitted subject.
    fn terminal_sink(&self, subject: &str) -> Self::TerminalSink {
        TerminalSink {
            evidence: self.database.evidence.clone(),
            subject: subject.into(),
        }
    }

    /// Keep the accepted owned task alive independently from the bridge borrow.
    fn issue(
        &self,
        task: impl Future<
            Output = Result<
                RuntimeCustomer,
                SupporterCustomerAdmissionError<
                    <Self::Database as SupporterCustomerAdmissionDatabase>::Error,
                >,
            >,
        > + Send
        + 'static,
    ) -> Self::Receipt {
        Box::pin(task)
    }
}

struct StatusData {
    evidence: Arc<Mutex<Evidence>>,
    policy_failure: bool,
}

impl StatusData {
    /// Append one physical status read after retained admission evidence.
    fn event(&self, name: &'static str) {
        self.evidence
            .lock()
            .expect("evidence poisoned")
            .events
            .push(name.into());
    }
}

impl SupporterRuntimeRead for StatusData {
    type Error = &'static str;

    /// Reject the compact-summary lookup because full status uses admitted identity.
    fn customer<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send + 'a {
        ready(Err("unexpected compact customer read"))
    }

    /// Return one serialized production authority or the selected runtime failure.
    fn authority_policy(
        &mut self,
        sql: &'static str,
        id: &'static str,
    ) -> impl Future<Output = Result<Option<AuthorityPolicy>, Self::Error>> + Send {
        assert_eq!(sql, POLICY_SQL);
        assert_eq!(id, AUTHORITY_POLICY_ID);
        self.event("runtime:policy");
        // preserve the exact policy error phase for the bridge mapping test
        if self.policy_failure {
            ready(Err("policy"))
        } else {
            ready(Ok(Some(AuthorityPolicy {
                generation: 9_007_199_254_740_995,
                authority_set: AuthorityJson::String("serialized-authority".into()),
            })))
        }
    }

    /// Sample a disabled global sandbox switch before the allowlist read.
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        self.event("runtime:sandbox");
        Some("false".into())
    }

    /// Allow the exact subject after the disabled global sandbox switch.
    fn sandbox_allowlist<'a>(
        &'a mut self,
        sql: &'static str,
        name: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        assert_eq!(sql, ALLOWLIST_SQL);
        assert_eq!(name, "supporter-sandbox-authority");
        assert_eq!(subject, SUBJECT);
        self.event("runtime:allowlist");
        ready(Ok(true))
    }

    /// Decode the selected serialized authority through the canonical runtime port.
    fn parse_serialized_authority(&mut self, text: &str) -> Option<AuthorityJson> {
        assert_eq!(text, "serialized-authority");
        self.event("runtime:parse");
        Some(AuthorityJson::Array(vec![AuthorityJson::Object(vec![
            ("runtimeAuthorized".into(), AuthorityJson::Boolean(true)),
            (
                "environment".into(),
                AuthorityJson::String("production".into()),
            ),
            (
                "providerProjectKey".into(),
                AuthorityJson::String("test".into()),
            ),
        ])]))
    }

    /// Sample the projection clock before the canonical authority ports.
    fn now_millis(&mut self) -> i64 {
        self.event("runtime:clock");
        0
    }

    /// Return one active entitlement after checking exact ordered query values.
    fn entitlements<'a>(
        &'a mut self,
        query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeEntitlement>, Self::Error>> + Send + 'a {
        assert_eq!(
            query.values,
            ["production", "test", CUSTOMER_ID, "ferry_fyi_supporter"]
        );
        self.event("runtime:entitlements");
        ready(Ok(vec![RuntimeEntitlement {
            access_state: SupporterAccessState::Active,
            active_until_millis: Some(1_000),
            lifecycle_state: SupporterLifecycleState::Active,
        }]))
    }

    /// Return no subscription rows after checking exact ordered query values.
    fn subscriptions<'a>(
        &'a mut self,
        query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeSubscription>, Self::Error>> + Send + 'a {
        assert_eq!(query.values, ["production", "test", CUSTOMER_ID]);
        self.event("runtime:subscriptions");
        ready(Ok(Vec::new()))
    }
}

impl SupporterStatusDataRead for StatusData {
    /// Read the exact latest-entitlement statement after runtime projection.
    fn last_entitlement<'a>(
        &'a mut self,
        sql: &'static str,
        customer_id: &'a str,
    ) -> impl Future<Output = Result<Option<LatestEntitlement>, Self::Error>> + Send + 'a {
        assert_eq!(sql, LAST_ENTITLEMENT_SQL);
        assert_eq!(customer_id, CUSTOMER_ID);
        self.event("status:last");
        ready(Ok(Some(LatestEntitlement {
            reconciled_at_millis: 100,
            verified_at_millis: 200,
        })))
    }

    /// Read the exact authenticated profile statement after entitlement history.
    fn badge_profile<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<BadgeProfile>, Self::Error>> + Send + 'a {
        assert_eq!(sql, STATUS_PROFILE_SQL);
        assert_eq!(subject, SUBJECT);
        self.event("status:profile");
        ready(Ok(Some(BadgeProfile {
            preference_set: true,
            visible: true,
        })))
    }

    /// Return exact checkout switch samples in the source's call order.
    fn checkout_switch(&mut self, name: &'static str) -> Option<String> {
        self.event(name);
        // expose distinct enabled, disabled, and absent source switch states
        match name {
            "SUPPORTER_ANDROID_CHECKOUT_ENABLED" => Some("true".into()),
            "SUPPORTER_IOS_CHECKOUT_ENABLED" => Some("false".into()),
            "SUPPORTER_WEB_CHECKOUT_ENABLED" => None,
            _ => panic!("unexpected checkout switch"),
        }
    }
}

type Bridge = SupporterStatusReadBridge<AdmissionOwner, StatusData>;
type BridgeError = SupporterStatusReadBridgeError<&'static str, &'static str>;

/// Construct one closed bridge and a shared terminal/read evidence handle.
fn bridge(mode: AdmissionMode, policy_failure: bool) -> (Bridge, Arc<Mutex<Evidence>>) {
    let evidence = Arc::new(Mutex::new(Evidence::default()));
    let owner = AdmissionOwner {
        database: AdmissionDatabase {
            evidence: evidence.clone(),
            mode,
        },
    };
    let runtime = StatusData {
        evidence: evidence.clone(),
        policy_failure,
    };
    (SupporterStatusReadBridge::new(owner, runtime), evidence)
}

/// Poll one closed fixture future that must not suspend.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    // reject accidental runtime or network dependence in the isolated fixture
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture future suspended"),
    }
}

/// Extract one bridge admission failure without requiring customer Debug support.
fn admission_error(
    result: Result<RuntimeCustomer, CustomerAdmissionError<BridgeError>>,
) -> CustomerAdmissionError<BridgeError> {
    // retain the exact failure while rejecting an unexpected admitted customer
    match result {
        Ok(_) => panic!("expected admission failure"),
        Err(error) => error,
    }
}

#[test]
fn status_uses_fresh_retained_admission_and_exact_read_ports_each_call() {
    let (mut bridge, evidence) = bridge(AdmissionMode::Allow, false);
    let first = run(supporter_status(&mut bridge, SUBJECT, 1.5)).unwrap();
    let second = run(supporter_status(&mut bridge, SUBJECT, 1.5)).unwrap();
    assert_eq!(first.app_user_id, CUSTOMER_ID);
    assert_eq!(second.app_user_id, CUSTOMER_ID);
    assert_eq!(first.revision, "v1:9007199254740993:9007199254740995");
    assert!(first.active && first.supporter_badge_visible && first.ads_enabled);
    assert!(first.checkout_availability.android);
    assert!(!first.checkout_availability.ios && !first.checkout_availability.web);
    let evidence = evidence.lock().expect("evidence poisoned");
    assert_eq!(
        evidence.retained,
        [
            RetainedAdmission::Success {
                subject: SUBJECT.into(),
                id: CUSTOMER_ID.into(),
            },
            RetainedAdmission::Success {
                subject: SUBJECT.into(),
                id: CUSTOMER_ID.into(),
            },
        ]
    );
    let cycle = [
        "begin",
        "digest",
        "lock",
        "clock",
        "digest",
        "revocation",
        "customer",
        "clock",
        "digest",
        "revocation",
        "commit",
        "retain",
        "runtime:clock",
        "runtime:policy",
        "runtime:sandbox",
        "runtime:allowlist",
        "runtime:parse",
        "runtime:entitlements",
        "runtime:subscriptions",
        "status:last",
        "status:profile",
        "SUPPORTER_ANDROID_CHECKOUT_ENABLED",
        "SUPPORTER_IOS_CHECKOUT_ENABLED",
        "SUPPORTER_WEB_CHECKOUT_ENABLED",
    ];
    assert_eq!(evidence.events.len(), cycle.len() * 2);
    assert_eq!(&evidence.events[..cycle.len()], cycle);
    assert_eq!(&evidence.events[cycle.len()..], cycle);
}

#[test]
fn certain_source_unauthorized_is_retained_before_narrowing() {
    let (mut bridge, evidence) = bridge(AdmissionMode::Deny, false);
    assert_eq!(
        admission_error(run(bridge.admitted_customer(SUBJECT, 1.5))),
        CustomerAdmissionError::Unauthorized
    );
    let evidence = evidence.lock().expect("evidence poisoned");
    assert_eq!(
        evidence.retained,
        [RetainedAdmission::Failure {
            subject: SUBJECT.into(),
            error: SupporterCustomerAdmissionError {
                failure: SupporterCustomerAdmissionFailure::Unauthorized,
                terminal: SupporterCustomerTransactionTerminal::RolledBack,
            },
        }]
    );
    assert_eq!(
        evidence.events,
        [
            "begin",
            "digest",
            "lock",
            "clock",
            "digest",
            "revocation",
            "rollback",
            "retain"
        ]
    );
}

#[test]
fn uncertain_rollback_is_not_laundered_as_unauthorized() {
    let (mut bridge, evidence) = bridge(AdmissionMode::DenyWithUncertainRollback, false);
    let error = admission_error(run(bridge.admitted_customer(SUBJECT, 1.5)));
    assert_eq!(
        error,
        CustomerAdmissionError::Failed(SupporterStatusReadBridgeError::Admission(
            SupporterCustomerAdmissionError {
                failure: SupporterCustomerAdmissionFailure::Unauthorized,
                terminal: SupporterCustomerTransactionTerminal::RollbackUncertain {
                    rollback_error: "rollback",
                    retirement_error: Some("retirement"),
                },
            }
        ))
    );
    let evidence = evidence.lock().expect("evidence poisoned");
    assert_eq!(
        evidence.retained,
        [RetainedAdmission::Failure {
            subject: SUBJECT.into(),
            error: SupporterCustomerAdmissionError {
                failure: SupporterCustomerAdmissionFailure::Unauthorized,
                terminal: SupporterCustomerTransactionTerminal::RollbackUncertain {
                    rollback_error: "rollback",
                    retirement_error: Some("retirement"),
                },
            },
        }]
    );
    assert_eq!(
        evidence.events,
        [
            "begin",
            "digest",
            "lock",
            "clock",
            "digest",
            "revocation",
            "rollback",
            "discard-rollback",
            "retain"
        ]
    );
}

#[test]
fn runtime_policy_failure_keeps_phase_after_retained_commit() {
    let (mut bridge, evidence) = bridge(AdmissionMode::Allow, true);
    assert_eq!(
        run(supporter_status(&mut bridge, SUBJECT, 1.5)),
        Err(SupporterStatusReadError::Projection(
            SupporterRuntimeReadError::Policy(SupporterStatusReadBridgeError::Runtime("policy"))
        ))
    );
    let evidence = evidence.lock().expect("evidence poisoned");
    assert_eq!(
        evidence.retained,
        [RetainedAdmission::Success {
            subject: SUBJECT.into(),
            id: CUSTOMER_ID.into(),
        }]
    );
    assert_eq!(
        &evidence.events[evidence.events.len() - 3..],
        ["retain", "runtime:clock", "runtime:policy"]
    );
}
