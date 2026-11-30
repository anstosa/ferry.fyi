use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};

use super::*;
use crate::persistence::{
    automatic_enrollment_cleanup::EnrollmentCleanupCandidateOrder,
    native_enrollment_health_ack::NativeInstallationNonceHash,
    native_enrollment_token_timing::EnrollmentTokenPolicyOverrides,
    native_subject_policy_transaction::{
        ManagedNativePolicyFailure, NativeManagedPolicyDatabase, NativePolicyFlagFacts,
        NativePolicyProfileFacts,
    },
};

pub(crate) const SUBJECT: &str = "auth0|rotation-service";
pub(crate) const ENROLLMENT_ID: &str = "00000000-0000-4000-8000-000000000001";
pub(crate) const NONCE_HASH: &str =
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER_HASH: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const OLD_DIGEST: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
pub(crate) const FIRST_DIGEST: &str =
    "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
const SECOND_DIGEST: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
pub(crate) const FIRST_BEARER: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";
const SECOND_BEARER: &str = "CgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgo";

/// build one valid javascript date
fn time(value: i64) -> Time {
    Time::new(value).expect("fixture time")
}

/// build one validated enrollment identity
fn enrollment_id() -> NativeEnrollmentId<'static> {
    NativeEnrollmentId::parse(ENROLLMENT_ID).expect("fixture id")
}

/// build one distinct installation binding
fn nonce_hash(value: &'static str) -> NativeInstallationNonceHash<'static> {
    NativeInstallationNonceHash::parse(value).expect("fixture nonce hash")
}

/// build one short valid token policy
pub(crate) fn policy() -> EnrollmentTokenPolicy {
    EnrollmentTokenPolicy::resolve(EnrollmentTokenPolicyOverrides {
        dependency_retention_ms: None,
        predecessor_overlap_ms: Some(100.0),
        rotate_before_ms: Some(200.0),
        token_ttl_ms: Some(1_000.0),
    })
    .expect("fixture policy")
}

/// build the fixed native endpoint set
pub(crate) fn urls() -> AutomaticNativeEndpointUrlsV1 {
    AutomaticNativeEndpointUrlsV1 {
        candidates: "https://ferry.test/api/leaderboards/automatic/candidates".into(),
        config: "https://ferry.test/api/leaderboards/automatic/config".into(),
        enrollment: "https://ferry.test/api/leaderboards/automatic/enrollment".into(),
        status: "https://ferry.test/api/leaderboards/automatic/status".into(),
    }
}

/// build one due active row
fn row() -> NativeEnrollmentRotationRow {
    NativeEnrollmentRotationRow {
        current_token_digest: OLD_DIGEST.into(),
        enrollment_id: ENROLLMENT_ID.into(),
        expiry_observed_at: None,
        installation_nonce_hash: NONCE_HASH.into(),
        predecessor_acknowledged_at: Some(time(900)),
        predecessor_token_digest: Some("prior".into()),
        predecessor_valid_until: Some(time(950)),
        revoked_at: None,
        subject: SUBJECT.into(),
        token_expires_at: time(1_200),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Error {
    Retryable,
    Fatal,
    Issuer,
}

pub(crate) struct Readiness {
    trace: Rc<RefCell<Vec<&'static str>>>,
    available: bool,
}

impl NativeEnrollmentRotationReadiness for Readiness {
    type Error = Error;

    /// record one durable readiness observation
    fn ensure_rotation_ready(&mut self, _now: Time) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("readiness");
        // fail only when selected by the fixture
        if !self.available {
            return Err(Error::Fatal);
        }
        Ok(())
    }
}

pub(crate) struct Issuer {
    trace: Rc<RefCell<Vec<&'static str>>>,
    credentials: VecDeque<(&'static str, &'static str)>,
    configuration_unavailable: bool,
    fail: bool,
}

impl Issuer {
    /// build two distinct retry credentials
    fn new(trace: Rc<RefCell<Vec<&'static str>>>) -> Self {
        Self {
            trace,
            credentials: VecDeque::from([
                (FIRST_BEARER, FIRST_DIGEST),
                (SECOND_BEARER, SECOND_DIGEST),
            ]),
            configuration_unavailable: false,
            fail: false,
        }
    }
}

impl NativeEnrollmentRotationCredentialIssuer for Issuer {
    type Error = Error;

    /// issue one attempt-local inert credential pair
    fn issue_rotation_credential(
        &mut self,
    ) -> Result<
        NativeEnrollmentRotationIssuedCredential,
        NativeEnrollmentRotationCredentialIssueError<Self::Error>,
    > {
        self.trace.borrow_mut().push("issue");
        // normalize invalid entropy or digest output to the fixed rejection
        if self.configuration_unavailable {
            return Err(NativeEnrollmentRotationCredentialIssueError::ConfigurationUnavailable);
        }
        // fail only when selected by the fixture
        if self.fail {
            return Err(NativeEnrollmentRotationCredentialIssueError::Driver(
                Error::Issuer,
            ));
        }
        let (bearer, digest) = self.credentials.pop_front().expect("fixture credential");
        Ok(
            NativeEnrollmentRotationIssuedCredential::new(bearer.into(), digest.into())
                .expect("valid fixture credential"),
        )
    }
}

/// commit the fixed configuration rejection without exposing issuer details
#[test]
fn invalid_issuer_material_maps_to_configuration_unavailable() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut database = Database::new(Rc::clone(&trace));
    let mut readiness = Readiness {
        trace: Rc::clone(&trace),
        available: true,
    };
    let mut issuer = Issuer::new(Rc::clone(&trace));
    issuer.configuration_unavailable = true;
    assert_eq!(
        execute(&mut database, &mut readiness, &mut issuer, NONCE_HASH).unwrap(),
        CommittedNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::CredentialConfigurationUnavailable
        )
    );
    assert_eq!(trace.borrow().last(), Some(&"commit"));
    assert!(!trace.borrow().contains(&"update"));
}

pub(crate) struct Database {
    trace: Rc<RefCell<Vec<&'static str>>>,
    row: Option<NativeEnrollmentRotationRow>,
    generation: LockedNativePolicyGeneration,
    snapshot_row: Option<NativeEnrollmentRotationRow>,
    snapshot_generation: LockedNativePolicyGeneration,
    update_failures: u8,
    commit_failures: u8,
    commit_observer: Option<Rc<Cell<bool>>>,
}

impl Database {
    /// build one admitted policy and active due row
    fn new(trace: Rc<RefCell<Vec<&'static str>>>) -> Self {
        let generation = LockedNativePolicyGeneration::Safe(
            NativePolicyGeneration::new(7).expect("fixture generation"),
        );
        Self {
            trace,
            row: Some(row()),
            generation,
            snapshot_row: None,
            snapshot_generation: generation,
            update_failures: 0,
            commit_failures: 0,
            commit_observer: None,
        }
    }

    /// expose one test-only successful commit witness to a terminal sink.
    pub(crate) fn observe_commit(&mut self, observer: Rc<Cell<bool>>) {
        self.commit_observer = Some(observer);
    }

    /// lend only the persisted digest, never the response bearer.
    pub(crate) fn current_token_digest(&self) -> Option<&str> {
        self.row
            .as_ref()
            .map(|row| row.current_token_digest.as_str())
    }

    /// restore one proven rolled-back transaction snapshot
    fn restore_snapshot(&mut self) {
        self.row = self.snapshot_row.clone();
        self.generation = self.snapshot_generation;
    }
}

impl NativeManagedPolicyDatabase for Database {
    type Error = Error;

    /// begin one fresh managed attempt
    fn begin(&mut self) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("begin");
        self.snapshot_row = self.row.clone();
        self.snapshot_generation = self.generation;
        Ok(())
    }

    /// settle an unused failed-begin path
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("discard-begin");
        Ok(())
    }

    /// commit unless one retryable failure remains
    fn commit(&mut self) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("commit");
        // fail only the selected number of commits
        if self.commit_failures > 0 {
            self.commit_failures -= 1;
            return Err(Error::Retryable);
        }
        // publish the witness only after a successful managed commit.
        if let Some(observer) = &self.commit_observer {
            observer.set(true);
        }
        Ok(())
    }

    /// discard an ambiguous failed commit and restore its snapshot
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("discard-commit");
        self.restore_snapshot();
        Ok(())
    }

    /// roll back a callback failure before retry
    fn rollback(&mut self) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("rollback");
        self.restore_snapshot();
        Ok(())
    }

    /// recognize only the fixture retry class
    fn is_retryable_rollback(error: &Self::Error) -> bool {
        *error == Error::Retryable
    }
}

impl NativeSubjectPolicyDatabase for Database {
    type Enrollment = NativeEnrollmentRotationRow;

    /// lock the parent feature first
    fn lock_parent_flag(&mut self) -> Result<NativePolicyFlagFacts, Self::Error> {
        self.trace.borrow_mut().push("parent");
        Ok(NativePolicyFlagFacts {
            enabled: true,
            kill_switch: false,
        })
    }

    /// lock the automatic feature and generation second
    fn lock_automatic_flag(
        &mut self,
    ) -> Result<(NativePolicyFlagFacts, LockedNativePolicyGeneration), Self::Error> {
        self.trace.borrow_mut().push("automatic");
        Ok((
            NativePolicyFlagFacts {
                enabled: true,
                kill_switch: false,
            },
            self.generation,
        ))
    }

    /// read the parent allowlist under both locks
    fn read_parent_allowlist(&mut self, _subject: &str) -> Result<bool, Self::Error> {
        self.trace.borrow_mut().push("parent-allowlist");
        Ok(false)
    }

    /// read the automatic allowlist after the parent one
    fn read_automatic_allowlist(&mut self, _subject: &str) -> Result<bool, Self::Error> {
        self.trace.borrow_mut().push("automatic-allowlist");
        Ok(false)
    }

    /// lock the existing profile without creating it
    fn lock_profile(
        &mut self,
        _subject: &str,
    ) -> Result<Option<NativePolicyProfileFacts>, Self::Error> {
        self.trace.borrow_mut().push("profile");
        Ok(Some(NativePolicyProfileFacts {
            opted_out: false,
            automatic_checkins_enabled: true,
        }))
    }

    /// lock the exact row in canonical identity order
    fn lock_enrollment(
        &mut self,
        _subject: &str,
        _enrollment_id: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Option<Self::Enrollment>, Self::Error> {
        self.trace.borrow_mut().push("enrollment");
        assert_eq!(
            order,
            EnrollmentCleanupCandidateOrder::EnrollmentIdAscending
        );
        Ok(self.row.clone())
    }

    /// persist first expiry observation on the selected row
    fn mark_expiry(
        &mut self,
        _subject: &str,
        _enrollment_id: &str,
        update: EnrollmentExpiryUpdate,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("expiry");
        let current = self.row.as_mut().expect("fixture row");
        current.expiry_observed_at = Some(update.expiry_observed_at);
        Ok(())
    }

    /// persist one safe next generation
    fn advance_generation(
        &mut self,
        generation: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("advance");
        self.generation = LockedNativePolicyGeneration::Safe(generation);
        Ok(())
    }
}

impl NativeEnrollmentRotationServiceDatabase for Database {
    /// revoke the selected fixture row
    fn revoke_rotation_enrollment(
        &mut self,
        _subject: &str,
        _enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("revoke");
        self.row.as_mut().expect("fixture row").revoked_at = Some(changes.revoked_at);
        Ok(())
    }

    /// update the selected row or inject one proven retryable failure
    fn update_rotation_enrollment(
        &mut self,
        _subject: &str,
        _enrollment_id: &str,
        changes: NativeEnrollmentRotationChanges<'_>,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("update");
        // fail only the selected number of updates
        if self.update_failures > 0 {
            self.update_failures -= 1;
            return Err(Error::Retryable);
        }
        let current = self.row.as_mut().expect("fixture row");
        current.predecessor_token_digest = Some(changes.predecessor_token_digest.as_str().into());
        current.current_token_digest = changes.current_token_digest.into_string();
        current.expiry_observed_at = changes.expiry_observed_at;
        current.predecessor_acknowledged_at = changes.predecessor_acknowledged_at;
        current.predecessor_valid_until = Some(changes.predecessor_valid_until);
        current.token_expires_at = changes.token_expires_at;
        Ok(())
    }
}

/// build readiness, database and issuer fixtures sharing one order trace.
pub(crate) fn fixtures() -> (Rc<RefCell<Vec<&'static str>>>, Readiness, Database, Issuer) {
    let trace = Rc::new(RefCell::new(Vec::new()));
    (
        Rc::clone(&trace),
        Readiness {
            trace: Rc::clone(&trace),
            available: true,
        },
        Database::new(Rc::clone(&trace)),
        Issuer::new(Rc::clone(&trace)),
    )
}

/// run one standard managed rotation fixture
fn execute(
    database: &mut Database,
    readiness: &mut Readiness,
    issuer: &mut Issuer,
    presented_hash: &'static str,
) -> Result<CommittedNativeEnrollmentRotation, NativeEnrollmentRotationServiceError<Error, Error>> {
    rotate_managed_native_enrollment_credential(
        database,
        readiness,
        issuer,
        SUBJECT,
        enrollment_id(),
        nonce_hash(presented_hash),
        time(1_000),
        policy(),
        urls(),
    )
}

/// release the exact generated response only after successful commit
#[test]
fn successful_commit_releases_generated_credential() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut database = Database::new(Rc::clone(&trace));
    let mut readiness = Readiness {
        trace: Rc::clone(&trace),
        available: true,
    };
    let mut issuer = Issuer::new(Rc::clone(&trace));
    let result = execute(&mut database, &mut readiness, &mut issuer, NONCE_HASH).unwrap();
    let CommittedNativeEnrollmentRotation::Rotated(result) = result else {
        panic!("expected committed credential")
    };
    assert_eq!(result.bearer_token, FIRST_BEARER);
    assert_eq!(result.enrollment_id, ENROLLMENT_ID);
    assert_eq!(result.expires_at_ms, 2_000.0);
    assert_eq!(result.rotate_after_ms, 1_800.0);
    assert_eq!(result.server_policy_generation, 7.0);
    assert_eq!(result.scopes, AUTOMATIC_CHECKIN_NATIVE_SCOPES);
    assert_eq!(
        trace.borrow().as_slice(),
        [
            "readiness",
            "begin",
            "parent",
            "automatic",
            "parent-allowlist",
            "automatic-allowlist",
            "profile",
            "enrollment",
            "issue",
            "update",
            "commit",
        ]
    );
    let row = database.row.as_ref().unwrap();
    assert_eq!(row.current_token_digest, FIRST_DIGEST);
    assert_eq!(row.predecessor_token_digest.as_deref(), Some(OLD_DIGEST));
    assert!(!row.current_token_digest.contains(FIRST_BEARER));
}

/// retry the full callback without repeating durable readiness
#[test]
fn callback_retry_discards_first_response_custody() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut database = Database::new(Rc::clone(&trace));
    database.update_failures = 1;
    let mut readiness = Readiness {
        trace: Rc::clone(&trace),
        available: true,
    };
    let mut issuer = Issuer::new(Rc::clone(&trace));
    let result = execute(&mut database, &mut readiness, &mut issuer, NONCE_HASH).unwrap();
    let CommittedNativeEnrollmentRotation::Rotated(result) = result else {
        panic!("expected retry credential")
    };
    assert_eq!(result.bearer_token, SECOND_BEARER);
    assert_eq!(
        trace
            .borrow()
            .iter()
            .filter(|entry| **entry == "readiness")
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
            .filter(|entry| **entry == "issue")
            .count(),
        2
    );
    assert!(trace.borrow().contains(&"rollback"));
}

/// discard failed-commit custody and issue a fresh retry response
#[test]
fn commit_retry_discards_first_response_custody_without_rollback() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut database = Database::new(Rc::clone(&trace));
    database.commit_failures = 1;
    let mut readiness = Readiness {
        trace: Rc::clone(&trace),
        available: true,
    };
    let mut issuer = Issuer::new(Rc::clone(&trace));
    let result = execute(&mut database, &mut readiness, &mut issuer, NONCE_HASH).unwrap();
    let CommittedNativeEnrollmentRotation::Rotated(result) = result else {
        panic!("expected retry credential")
    };
    assert_eq!(result.bearer_token, SECOND_BEARER);
    assert!(trace.borrow().contains(&"discard-commit"));
    assert!(!trace.borrow().contains(&"rollback"));
    assert_eq!(
        trace
            .borrow()
            .iter()
            .filter(|entry| **entry == "readiness")
            .count(),
        1
    );
    assert_eq!(
        trace
            .borrow()
            .iter()
            .filter(|entry| **entry == "issue")
            .count(),
        2
    );
}

/// commit mismatch revocation before publishing its fixed rejection
#[test]
fn mismatch_rejection_commits_side_effects_without_issuance() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut database = Database::new(Rc::clone(&trace));
    let mut readiness = Readiness {
        trace: Rc::clone(&trace),
        available: true,
    };
    let mut issuer = Issuer::new(Rc::clone(&trace));
    assert_eq!(
        execute(&mut database, &mut readiness, &mut issuer, OTHER_HASH).unwrap(),
        CommittedNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::InstallationMismatch
        )
    );
    assert!(database.row.as_ref().unwrap().revoked_at.is_some());
    assert_eq!(
        database.generation,
        LockedNativePolicyGeneration::Safe(NativePolicyGeneration::new(8).unwrap())
    );
    assert!(!trace.borrow().contains(&"issue"));
    assert_eq!(trace.borrow().last(), Some(&"commit"));
}

/// commit inclusive expiry observation before publishing its rejection
#[test]
fn expired_rejection_commits_observation_without_issuance() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut database = Database::new(Rc::clone(&trace));
    database.row.as_mut().unwrap().token_expires_at = time(1_000);
    let mut readiness = Readiness {
        trace: Rc::clone(&trace),
        available: true,
    };
    let mut issuer = Issuer::new(Rc::clone(&trace));
    assert_eq!(
        execute(&mut database, &mut readiness, &mut issuer, NONCE_HASH).unwrap(),
        CommittedNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::EnrollmentExpired
        )
    );
    assert_eq!(
        database.row.as_ref().unwrap().expiry_observed_at,
        Some(time(1_000))
    );
    assert_eq!(
        database.generation,
        LockedNativePolicyGeneration::Safe(NativePolicyGeneration::new(8).unwrap())
    );
    assert!(!trace.borrow().contains(&"issue"));
    assert_eq!(trace.borrow().last(), Some(&"commit"));
}

/// normalize readiness failure before a managed transaction begins
#[test]
fn readiness_failure_opens_no_transaction() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut database = Database::new(Rc::clone(&trace));
    let mut readiness = Readiness {
        trace: Rc::clone(&trace),
        available: false,
    };
    let mut issuer = Issuer::new(Rc::clone(&trace));
    assert_eq!(
        execute(&mut database, &mut readiness, &mut issuer, NONCE_HASH).unwrap(),
        CommittedNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::CredentialConfigurationUnavailable
        )
    );
    assert_eq!(trace.borrow().as_slice(), ["readiness"]);
}

/// roll back issuer failure without retry or response material
#[test]
fn issuer_failure_is_internal_and_not_retried() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut database = Database::new(Rc::clone(&trace));
    let mut readiness = Readiness {
        trace: Rc::clone(&trace),
        available: true,
    };
    let mut issuer = Issuer::new(Rc::clone(&trace));
    issuer.fail = true;
    let error = execute(&mut database, &mut readiness, &mut issuer, NONCE_HASH).unwrap_err();
    assert_eq!(error.attempt, 1);
    assert!(matches!(
        error.failure,
        ManagedNativePolicyFailure::Callback(
            NativeEnrollmentRotationServiceCallbackError::Transition(
                NativeEnrollmentRotationError::Issuer {
                    source: Error::Issuer,
                    ..
                }
            )
        )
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

/// reject malformed locked credential identities as internal corruption
#[test]
fn malformed_locked_digest_rolls_back_without_public_rejection() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut database = Database::new(Rc::clone(&trace));
    database.row.as_mut().unwrap().current_token_digest = "malformed".into();
    let mut readiness = Readiness {
        trace: Rc::clone(&trace),
        available: true,
    };
    let mut issuer = Issuer::new(Rc::clone(&trace));
    let error = execute(&mut database, &mut readiness, &mut issuer, NONCE_HASH).unwrap_err();
    assert_eq!(error.attempt, 1);
    assert!(matches!(
        error.failure,
        ManagedNativePolicyFailure::Callback(
            NativeEnrollmentRotationServiceCallbackError::IncoherentLockedRow
        )
    ));
    assert_eq!(trace.borrow().last(), Some(&"rollback"));
}

/// reject malformed issuer output and redact all credential diagnostics
#[test]
fn credential_custody_is_validated_and_redacted() {
    assert!(
        NativeEnrollmentRotationIssuedCredential::new("short".into(), FIRST_DIGEST.into())
            .is_none()
    );
    assert!(
        NativeEnrollmentRotationIssuedCredential::new(FIRST_BEARER.into(), "bad".into()).is_none()
    );
    let mut noncanonical_bearer = FIRST_BEARER.to_owned();
    noncanonical_bearer.replace_range(42..43, "d");
    assert!(
        NativeEnrollmentRotationIssuedCredential::new(noncanonical_bearer, FIRST_DIGEST.into())
            .is_none()
    );
    let issued =
        NativeEnrollmentRotationIssuedCredential::new(FIRST_BEARER.into(), FIRST_DIGEST.into())
            .unwrap();
    let rendered = format!("{issued:?}");
    assert!(!rendered.contains(FIRST_BEARER));
    assert!(!rendered.contains(FIRST_DIGEST));
    let rendered = format!(
        "{:?}",
        NativeEnrollmentRotationCredentialIssueError::Driver(FIRST_BEARER)
    );
    assert!(!rendered.contains(FIRST_BEARER));
    let rendered = format!(
        "{:?}",
        NativeEnrollmentRotationServiceCallbackError::<Error, &str>::Transition(
            NativeEnrollmentRotationError::Issuer {
                phase: crate::persistence::native_enrollment_rotate::NativeEnrollmentRotationPhase::IssueCredential,
                source: FIRST_BEARER,
            }
        )
    );
    assert!(!rendered.contains(FIRST_BEARER));
    let rendered = format!("{:?}", row());
    assert!(!rendered.contains(OLD_DIGEST));
    assert!(!rendered.contains(NONCE_HASH));
}
