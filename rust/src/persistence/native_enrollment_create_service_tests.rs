use super::*;
use crate::{
    contract::generated_native_checkin_policy::{
        AUTOMATIC_CHECKIN_NATIVE_SCOPES, AutomaticEnrollmentDeviceV1Health,
    },
    persistence::{
        native_enrollment_admission::NativeEnrollmentPlatform,
        native_enrollment_create::{NativeEnrollmentCreatePhase, NativeEnrollmentCreateReadiness},
        native_enrollment_revocation::NativeEnrollmentHealth,
        native_enrollment_token_timing::{EnrollmentTokenPolicy, EnrollmentTokenPolicyOverrides},
        native_subject_policy_transaction::ManagedNativePolicyFailure,
    },
};
use alloc::{collections::VecDeque, vec};
use core::fmt;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub(crate) const SUBJECT: &str = "auth0|managed-create";
const ID_ONE: &str = "00000000-0000-4000-8000-000000000001";
const ID_TWO: &str = "00000000-0000-4000-8000-000000000002";
pub(crate) const ID_THREE: &str = "00000000-0000-4000-8000-000000000003";
pub(crate) const BEARER: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";
pub(crate) const TOKEN_DIGEST: &str =
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
pub(crate) const NONCE_HASH: &str =
    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const OTHER_HASH: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

pub(crate) type Trace = Rc<RefCell<Vec<&'static str>>>;

/// Return one source-compatible inert clock sample.
fn now() -> Time {
    Time::new(1_700_000_000_000).unwrap()
}

/// resolve the canonical production timing policy without external effects.
pub(crate) fn token_policy() -> EnrollmentTokenPolicy {
    EnrollmentTokenPolicy::resolve(EnrollmentTokenPolicyOverrides::default()).unwrap()
}

/// Build one validated request for the managed adapter.
fn input(replacement: Option<&str>) -> NativeEnrollmentCreateInput {
    NativeEnrollmentCreateInput::new(
        NativeEnrollmentPlatform::Android,
        Some(29),
        NativeEnrollmentCreateNonceHash::parse(NONCE_HASH.into()).unwrap(),
        replacement.map(str::to_owned),
        token_policy(),
    )
    .unwrap()
}

/// build inert canonical endpoint values for the generated result.
pub(crate) fn urls() -> AutomaticNativeEndpointUrlsV1 {
    AutomaticNativeEndpointUrlsV1 {
        candidates: "https://example.invalid/candidates".into(),
        config: "https://example.invalid/config".into(),
        enrollment: "https://example.invalid/enrollment".into(),
        status: "https://example.invalid/status".into(),
    }
}

/// Retain only inert row source values so every retry obtains fresh owned rows.
#[derive(Clone)]
struct RowSpec {
    enrollment_id: &'static str,
    installation_nonce_hash: &'static str,
    revoked_at: Option<Time>,
    subject: &'static str,
}

impl RowSpec {
    /// Convert one fixture row through the same validated service boundary.
    fn service_row(&self) -> NativeEnrollmentCreateServiceRow {
        NativeEnrollmentCreateServiceRow::new(
            self.enrollment_id.into(),
            self.installation_nonce_hash.into(),
            self.revoked_at,
            self.subject.into(),
        )
        .unwrap()
    }
}

/// Copy the inserted privacy-minimal record without retaining request borrows.
struct StoredRecord {
    current_token_digest: String,
    health: AutomaticEnrollmentDeviceV1Health,
    installation_nonce_hash: String,
    scopes: Vec<crate::contract::generated_native_checkin_policy::AutomaticCheckinNativeScope>,
    subject: String,
}

/// Redact the digest and nonce hash in test diagnostics like a physical adapter must.
impl fmt::Debug for StoredRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("StoredRecord")
            .field("current_token_digest", &"<redacted>")
            .field("health", &self.health)
            .field("installation_nonce_hash", &"<redacted>")
            .field("scopes", &self.scopes)
            .field("subject", &self.subject)
            .finish()
    }
}

/// Inert readiness witness with a shared ordering trace.
pub(crate) struct Readiness {
    error: Option<&'static str>,
    trace: Trace,
}

impl NativeEnrollmentCreateReadiness for Readiness {
    type Error = &'static str;

    /// Record durable readiness before any database begin.
    fn ensure_config_ready(&mut self, _now: Time) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("ready");
        self.error.map_or(Ok(()), Err)
    }
}

/// Inert managed database proving lock, mutation, cleanup, and commit ordering.
pub(crate) struct Database {
    automatic: NativePolicyFlagFacts,
    commit_errors: VecDeque<&'static str>,
    created_id: String,
    parent: NativePolicyFlagFacts,
    parent_allowlisted: bool,
    automatic_allowlisted: bool,
    profile: Option<NativePolicyProfileFacts>,
    revoke_errors: VecDeque<&'static str>,
    rows: Vec<RowSpec>,
    stored: Vec<StoredRecord>,
    trace: Trace,
    commit_observer: Option<Rc<Cell<bool>>>,
}

impl Database {
    /// Build one fully admitting inert database.
    fn new(trace: Trace) -> Self {
        Self {
            automatic: NativePolicyFlagFacts {
                enabled: true,
                kill_switch: false,
            },
            commit_errors: VecDeque::new(),
            created_id: ID_THREE.into(),
            parent: NativePolicyFlagFacts {
                enabled: true,
                kill_switch: false,
            },
            parent_allowlisted: false,
            automatic_allowlisted: false,
            profile: Some(NativePolicyProfileFacts {
                opted_out: false,
                automatic_checkins_enabled: true,
            }),
            revoke_errors: VecDeque::new(),
            rows: Vec::new(),
            stored: Vec::new(),
            trace,
            commit_observer: None,
        }
    }

    /// expose one test-only successful commit witness to a terminal sink.
    pub(crate) fn observe_commit(&mut self, observer: Rc<Cell<bool>>) {
        self.commit_observer = Some(observer);
    }

    /// lend only the persisted digest, never the response bearer.
    pub(crate) fn stored_current_token_digest(&self) -> Option<&str> {
        self.stored
            .first()
            .map(|record| record.current_token_digest.as_str())
    }
}

impl NativeManagedPolicyDatabase for Database {
    type Error = &'static str;

    /// Open one fresh inert attempt.
    fn begin(&mut self) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("begin");
        Ok(())
    }

    /// Record cleanup ownership for a failed begin.
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("discard_begin");
        Ok(())
    }

    /// Commit or return the next configured inert failure.
    fn commit(&mut self) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("commit");
        let result = self.commit_errors.pop_front().map_or(Ok(()), Err);
        // publish the witness only after a successful managed commit.
        if result.is_ok()
            && let Some(observer) = &self.commit_observer
        {
            observer.set(true);
        }
        result
    }

    /// Record retirement of an ambiguous failed commit.
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("discard_commit");
        Ok(())
    }

    /// Record rollback before a rejection or retry is returned.
    fn rollback(&mut self) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("rollback");
        Ok(())
    }

    /// Recognize only the fixture's proven transaction rollback marker.
    fn is_retryable_rollback(error: &Self::Error) -> bool {
        *error == "retry"
    }
}

impl NativeEnrollmentCreateServiceDatabase for Database {
    /// Take the parent feature lock first.
    fn lock_create_parent_flag(&mut self) -> Result<NativePolicyFlagFacts, Self::Error> {
        self.trace.borrow_mut().push("parent");
        Ok(self.parent)
    }

    /// Take the automatic feature and generation lock second.
    fn lock_create_automatic_flag(
        &mut self,
    ) -> Result<(NativePolicyFlagFacts, LockedNativePolicyGeneration), Self::Error> {
        self.trace.borrow_mut().push("automatic");
        Ok((
            self.automatic,
            LockedNativePolicyGeneration::Safe(NativePolicyGeneration::new(5).unwrap()),
        ))
    }

    /// Read parent allowlist membership after both global locks.
    fn read_create_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        self.trace.borrow_mut().push("parent_allowlist");
        assert_eq!(subject, SUBJECT);
        Ok(self.parent_allowlisted)
    }

    /// Read automatic allowlist membership after the parent lookup.
    fn read_create_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        self.trace.borrow_mut().push("automatic_allowlist");
        assert_eq!(subject, SUBJECT);
        Ok(self.automatic_allowlisted)
    }

    /// Prove the create-profile lock occurs before enrollment locks.
    fn lock_or_create_profile(
        &mut self,
        subject: &str,
    ) -> Result<Option<NativePolicyProfileFacts>, Self::Error> {
        self.trace.borrow_mut().push("create_profile");
        assert_eq!(subject, SUBJECT);
        Ok(self.profile)
    }

    /// Return every fresh subject row under exact enrollment identity ordering.
    fn lock_create_enrollments(
        &mut self,
        subject: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<NativeEnrollmentCreateServiceRow>, Self::Error> {
        self.trace.borrow_mut().push("enrollments");
        assert_eq!(subject, SUBJECT);
        assert_eq!(
            order,
            EnrollmentCleanupCandidateOrder::EnrollmentIdAscending
        );
        Ok(self.rows.iter().map(RowSpec::service_row).collect())
    }

    /// Record an exact repeat-safe revocation or one configured driver failure.
    fn revoke_create_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("revoke");
        assert_eq!(subject, SUBJECT);
        assert!(matches!(enrollment_id, ID_ONE | ID_TWO));
        assert_eq!(changes.health, NativeEnrollmentHealth::Disabled);
        assert_eq!(changes.revoked_at, now());
        self.revoke_errors.pop_front().map_or(Ok(()), Err)
    }

    /// Copy the persistence row and prove no bearer field can reach this port.
    fn insert_create_enrollment(
        &mut self,
        record: NativeEnrollmentCreateRecord<'_>,
    ) -> Result<String, Self::Error> {
        self.trace.borrow_mut().push("insert");
        self.stored.push(StoredRecord {
            current_token_digest: record.current_token_digest.into(),
            health: record.health,
            installation_nonce_hash: record.installation_nonce_hash.into(),
            scopes: record.scopes.to_vec(),
            subject: record.subject.into(),
        });
        Ok(self.created_id.clone())
    }

    /// Persist the exact next generation within the current attempt.
    fn advance_create_generation(
        &mut self,
        generation: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("advance");
        assert_eq!(generation.get(), 6);
        Ok(())
    }
}

/// Inert issuer whose values never reach the database error or diagnostic paths.
pub(crate) struct Issuer {
    configuration_unavailable: bool,
    driver_error: Option<&'static str>,
    trace: Trace,
}

impl Issuer {
    /// Build one successful inert issuer.
    fn new(trace: Trace) -> Self {
        Self {
            configuration_unavailable: false,
            driver_error: None,
            trace,
        }
    }
}

impl NativeEnrollmentCreateServiceIssuer for Issuer {
    type Error = &'static str;

    /// Return one validated inert bearer and digest pair.
    fn issue_create_credential(
        &mut self,
    ) -> Result<IssuedNativeEnrollmentCredential, NativeEnrollmentCredentialIssueError<Self::Error>>
    {
        self.trace.borrow_mut().push("issue");
        // preserve fixed configuration failure without provider detail
        if self.configuration_unavailable {
            return Err(NativeEnrollmentCredentialIssueError::ConfigurationUnavailable);
        }
        // retain a separately classified inert provider driver failure
        if let Some(error) = self.driver_error {
            return Err(NativeEnrollmentCredentialIssueError::Driver(error));
        }
        Ok(IssuedNativeEnrollmentCredential::new(BEARER.into(), TOKEN_DIGEST.into()).unwrap())
    }
}

/// build readiness, database, and issuer fixtures sharing one order trace.
pub(crate) fn fixtures() -> (Trace, Readiness, Database, Issuer) {
    let trace = Rc::new(RefCell::new(Vec::new()));
    (
        Rc::clone(&trace),
        Readiness {
            error: None,
            trace: Rc::clone(&trace),
        },
        Database::new(Rc::clone(&trace)),
        Issuer::new(Rc::clone(&trace)),
    )
}

/// Preserve readiness, canonical locks, effects, commit, and wire assembly order.
#[test]
fn success_commits_before_returning_generated_credential() {
    let (trace, mut readiness, mut database, mut issuer) = fixtures();
    database.rows = vec![
        RowSpec {
            enrollment_id: ID_ONE,
            installation_nonce_hash: NONCE_HASH,
            revoked_at: None,
            subject: SUBJECT,
        },
        RowSpec {
            enrollment_id: ID_TWO,
            installation_nonce_hash: OTHER_HASH,
            revoked_at: None,
            subject: SUBJECT,
        },
    ];
    let result = create_managed_native_enrollment(
        &mut readiness,
        &mut database,
        &mut issuer,
        SUBJECT,
        input(Some(ID_TWO)),
        now(),
        urls(),
    )
    .unwrap();
    assert_eq!(
        *trace.borrow(),
        [
            "ready",
            "begin",
            "parent",
            "automatic",
            "parent_allowlist",
            "automatic_allowlist",
            "create_profile",
            "enrollments",
            "revoke",
            "revoke",
            "issue",
            "insert",
            "advance",
            "commit",
        ]
    );
    assert_eq!(result.bearer_token, BEARER);
    assert_eq!(result.enrollment_id, ID_THREE);
    assert_eq!(result.server_policy_generation, 6.0);
    assert_eq!(result.scopes, AUTOMATIC_CHECKIN_NATIVE_SCOPES);
    assert_eq!(database.stored.len(), 1);
    assert_eq!(database.stored[0].current_token_digest, TOKEN_DIGEST);
    assert_eq!(database.stored[0].installation_nonce_hash, NONCE_HASH);
    assert_eq!(database.stored[0].subject, SUBJECT);
    let row_diagnostic = format!("{:?}", database.stored[0]);
    assert!(!row_diagnostic.contains(BEARER));
    assert!(!row_diagnostic.contains(TOKEN_DIGEST));
    assert!(!row_diagnostic.contains(NONCE_HASH));
    let result_diagnostic = format!("{result:?}");
    assert!(!result_diagnostic.contains(BEARER));
    assert!(!result_diagnostic.contains(TOKEN_DIGEST));
}

/// Stop invalid platform and readiness failures before the first transaction begin.
#[test]
fn preparation_witness_precedes_every_database_attempt() {
    let (trace, mut readiness, mut database, mut issuer) = fixtures();
    let invalid = NativeEnrollmentCreateInput::new(
        NativeEnrollmentPlatform::Android,
        Some(28),
        NativeEnrollmentCreateNonceHash::parse(NONCE_HASH.into()).unwrap(),
        None,
        token_policy(),
    )
    .unwrap();
    assert!(matches!(
        create_managed_native_enrollment(
            &mut readiness,
            &mut database,
            &mut issuer,
            SUBJECT,
            invalid,
            now(),
            urls(),
        ),
        Err(NativeEnrollmentCreateServiceError::Preparation(
            NativeEnrollmentCreateRejection::UnsupportedOs
        ))
    ));
    assert!(trace.borrow().is_empty());

    readiness.error = Some("sensitive readiness detail");
    assert!(matches!(
        create_managed_native_enrollment(
            &mut readiness,
            &mut database,
            &mut issuer,
            SUBJECT,
            input(None),
            now(),
            urls(),
        ),
        Err(NativeEnrollmentCreateServiceError::Preparation(
            NativeEnrollmentCreateRejection::CredentialConfigurationUnavailable
        ))
    ));
    assert_eq!(*trace.borrow(), ["ready"]);
}

/// Roll back fixed policy and replacement rejections before returning them.
#[test]
fn fixed_rejections_rollback_without_issuing_or_committing() {
    let (trace, mut readiness, mut database, mut issuer) = fixtures();
    database.parent.kill_switch = true;
    let error = create_managed_native_enrollment(
        &mut readiness,
        &mut database,
        &mut issuer,
        SUBJECT,
        input(Some(ID_ONE)),
        now(),
        urls(),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        NativeEnrollmentCreateServiceError::Managed(ManagedNativePolicyError {
            failure: ManagedNativePolicyFailure::Callback(
                NativeEnrollmentCreateServiceCallbackError::Transition(
                    NativeEnrollmentCreateError::Rejected(
                        NativeEnrollmentCreateRejection::AutomaticPolicyDisabled
                    )
                )
            ),
            cleanup_failure: None,
            ..
        })
    ));
    assert_eq!(trace.borrow().last(), Some(&"rollback"));
    assert!(!trace.borrow().contains(&"issue"));
    assert!(!trace.borrow().contains(&"commit"));

    trace.borrow_mut().clear();
    database.parent.kill_switch = false;
    let error = create_managed_native_enrollment(
        &mut readiness,
        &mut database,
        &mut issuer,
        SUBJECT,
        input(Some(ID_ONE)),
        now(),
        urls(),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        NativeEnrollmentCreateServiceError::Managed(ManagedNativePolicyError {
            failure: ManagedNativePolicyFailure::Callback(
                NativeEnrollmentCreateServiceCallbackError::Transition(
                    NativeEnrollmentCreateError::Rejected(
                        NativeEnrollmentCreateRejection::EnrollmentNotFound
                    )
                )
            ),
            cleanup_failure: None,
            ..
        })
    ));
    assert_eq!(trace.borrow().last(), Some(&"rollback"));
    assert!(!trace.borrow().contains(&"issue"));
    assert!(!trace.borrow().contains(&"commit"));
}

/// Roll back a fixed issuer rejection after pending revocation and expose no credential.
#[test]
fn issuer_configuration_rejection_rolls_back_pending_mutation() {
    let (trace, mut readiness, mut database, mut issuer) = fixtures();
    database.rows.push(RowSpec {
        enrollment_id: ID_ONE,
        installation_nonce_hash: NONCE_HASH,
        revoked_at: None,
        subject: SUBJECT,
    });
    issuer.configuration_unavailable = true;
    let error = create_managed_native_enrollment(
        &mut readiness,
        &mut database,
        &mut issuer,
        SUBJECT,
        input(None),
        now(),
        urls(),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        NativeEnrollmentCreateServiceError::Managed(ManagedNativePolicyError {
            failure: ManagedNativePolicyFailure::Callback(
                NativeEnrollmentCreateServiceCallbackError::Transition(
                    NativeEnrollmentCreateError::Rejected(
                        NativeEnrollmentCreateRejection::CredentialConfigurationUnavailable
                    )
                )
            ),
            cleanup_failure: None,
            ..
        })
    ));
    assert_eq!(
        &trace.borrow()[trace.borrow().len() - 3..],
        ["revoke", "issue", "rollback"]
    );
    assert!(database.stored.is_empty());
}

/// Never publish a wire credential when commit ownership fails ambiguously.
#[test]
fn failed_commit_discards_pending_bearer_without_provisional_success() {
    let (trace, mut readiness, mut database, mut issuer) = fixtures();
    database.commit_errors.push_back("ambiguous commit failure");
    let error = create_managed_native_enrollment(
        &mut readiness,
        &mut database,
        &mut issuer,
        SUBJECT,
        input(None),
        now(),
        urls(),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        NativeEnrollmentCreateServiceError::Managed(ManagedNativePolicyError {
            attempt: 1,
            failure: ManagedNativePolicyFailure::Commit("ambiguous commit failure"),
            cleanup_failure: None,
        })
    ));
    assert_eq!(
        &trace.borrow()[trace.borrow().len() - 2..],
        ["commit", "discard_commit"]
    );
    assert!(!trace.borrow().contains(&"rollback"));
    let diagnostic = format!("{error:?}");
    assert!(!diagnostic.contains(BEARER));
    assert!(!diagnostic.contains(TOKEN_DIGEST));
}

/// Retry only a proven database rollback under fresh locks and one readiness witness.
#[test]
fn retry_relocks_full_subject_snapshot_without_repeating_readiness() {
    let (trace, mut readiness, mut database, mut issuer) = fixtures();
    database.rows.push(RowSpec {
        enrollment_id: ID_ONE,
        installation_nonce_hash: NONCE_HASH,
        revoked_at: None,
        subject: SUBJECT,
    });
    database.revoke_errors.push_back("retry");
    let result = create_managed_native_enrollment(
        &mut readiness,
        &mut database,
        &mut issuer,
        SUBJECT,
        input(None),
        now(),
        urls(),
    )
    .unwrap();
    assert_eq!(result.bearer_token, BEARER);
    assert_eq!(
        trace
            .borrow()
            .iter()
            .filter(|entry| **entry == "ready")
            .count(),
        1
    );
    assert_eq!(
        trace
            .borrow()
            .iter()
            .filter(|entry| **entry == "begin")
            .count(),
        2
    );
    assert_eq!(
        trace
            .borrow()
            .iter()
            .filter(|entry| **entry == "create_profile")
            .count(),
        2
    );
    assert_eq!(
        trace
            .borrow()
            .iter()
            .filter(|entry| **entry == "enrollments")
            .count(),
        2
    );
    assert_eq!(
        trace
            .borrow()
            .iter()
            .filter(|entry| **entry == "issue")
            .count(),
        1
    );
    assert_eq!(
        trace
            .borrow()
            .iter()
            .filter(|entry| **entry == "rollback")
            .count(),
        1
    );
    assert_eq!(
        trace
            .borrow()
            .iter()
            .filter(|entry| **entry == "commit")
            .count(),
        1
    );
}

/// Keep provider failures out of database rollback retry classification.
#[test]
fn issuer_driver_failure_rolls_back_once_without_database_retry() {
    let (trace, mut readiness, mut database, mut issuer) = fixtures();
    issuer.driver_error = Some("provider unavailable");
    let error = create_managed_native_enrollment(
        &mut readiness,
        &mut database,
        &mut issuer,
        SUBJECT,
        input(None),
        now(),
        urls(),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        NativeEnrollmentCreateServiceError::Managed(ManagedNativePolicyError {
            attempt: 1,
            failure: ManagedNativePolicyFailure::Callback(
                NativeEnrollmentCreateServiceCallbackError::Transition(
                    NativeEnrollmentCreateError::Driver {
                        phase: NativeEnrollmentCreatePhase::IssueCredential,
                        source: NativeEnrollmentCreateServiceDriverError::Issuer(
                            "provider unavailable"
                        )
                    }
                )
            ),
            cleanup_failure: None,
        })
    ));
    assert_eq!(
        trace
            .borrow()
            .iter()
            .filter(|entry| **entry == "begin")
            .count(),
        1
    );
    assert_eq!(trace.borrow().last(), Some(&"rollback"));
}

/// Reject malformed locked rows before a physical adapter can return them.
#[test]
fn locked_row_boundary_validates_id_and_hash_without_diagnostics() {
    assert!(
        NativeEnrollmentCreateServiceRow::new(
            "not-an-id".into(),
            NONCE_HASH.into(),
            None,
            SUBJECT.into(),
        )
        .is_none()
    );
    assert!(
        NativeEnrollmentCreateServiceRow::new(
            ID_ONE.into(),
            "not-a-hash".into(),
            None,
            SUBJECT.into(),
        )
        .is_none()
    );
}
