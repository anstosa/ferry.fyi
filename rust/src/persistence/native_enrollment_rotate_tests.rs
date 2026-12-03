use std::{cell::RefCell, rc::Rc};

use super::*;
use crate::persistence::native_enrollment_token_timing::EnrollmentTokenPolicyOverrides;

const SUBJECT: &str = "auth0|subject";
const ENROLLMENT_ID: &str = "123e4567-e89b-12d3-a456-426614174000";
const NONCE_HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER_HASH: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const OLD_DIGEST: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const NEW_DIGEST: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";

/// build one valid javascript date
fn time(value: i64) -> EnrollmentCleanupDateMilliseconds {
    EnrollmentCleanupDateMilliseconds::new(value).expect("fixture time")
}

/// build one validated enrollment id
fn enrollment_id() -> NativeEnrollmentId<'static> {
    NativeEnrollmentId::parse(ENROLLMENT_ID).expect("fixture enrollment id")
}

/// build one validated opaque digest
fn digest(value: &'static str) -> NativeEnrollmentDigest<'static> {
    NativeEnrollmentDigest::parse(value).expect("fixture digest")
}

/// build one distinct validated installation hash
fn nonce_hash(value: &'static str) -> NativeInstallationNonceHash<'static> {
    NativeInstallationNonceHash::parse(value).expect("fixture nonce hash")
}

/// build one short valid token policy
fn policy() -> EnrollmentTokenPolicy {
    EnrollmentTokenPolicy::resolve(EnrollmentTokenPolicyOverrides {
        dependency_retention_ms: None,
        predecessor_overlap_ms: Some(100.0),
        rotate_before_ms: Some(200.0),
        token_ttl_ms: Some(1_000.0),
    })
    .expect("fixture policy")
}

/// build one ready witness through its public preflight
fn ready(trace: Rc<RefCell<Vec<&'static str>>>) -> ReadyNativeEnrollmentRotation {
    let mut readiness = Readiness {
        trace,
        available: true,
    };
    prepare_native_enrollment_rotation(time(1_000), policy(), &mut readiness)
        .expect("fixture readiness")
}

/// build one complete subject-owned locked row
fn row() -> SubjectOwnedNativeEnrollmentRotation<'static> {
    SubjectOwnedNativeEnrollmentRotation {
        current_token_digest: digest(OLD_DIGEST),
        enrollment_id: ENROLLMENT_ID,
        expiry_observed_at: None,
        installation_nonce_hash: nonce_hash(NONCE_HASH),
        predecessor_acknowledged_at: Some(time(900)),
        predecessor_token_digest_present: true,
        predecessor_valid_until: Some(time(950)),
        revoked_at: None,
        subject: SUBJECT,
        token_expires_at: time(1_200),
    }
}

struct Readiness {
    trace: Rc<RefCell<Vec<&'static str>>>,
    available: bool,
}

impl NativeEnrollmentRotationReadiness for Readiness {
    type Error = ();

    /// record the inert readiness observation
    fn ensure_rotation_ready(
        &mut self,
        _now: EnrollmentCleanupDateMilliseconds,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("readiness");
        // fail only when selected by the fixture
        if !self.available {
            return Err(());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Failure {
    Revoke,
    Expiry,
    Update,
    Advance,
    Issue,
}

#[derive(Debug, Eq, PartialEq)]
struct RecordedRotation {
    current_token_digest: String,
    expiry_observed_at: Option<EnrollmentCleanupDateMilliseconds>,
    predecessor_acknowledged_at: Option<EnrollmentCleanupDateMilliseconds>,
    predecessor_token_digest: String,
    predecessor_valid_until: EnrollmentCleanupDateMilliseconds,
    token_expires_at: EnrollmentCleanupDateMilliseconds,
    token_issued_at: EnrollmentCleanupDateMilliseconds,
    token_rotated_at: EnrollmentCleanupDateMilliseconds,
}

struct Transaction {
    trace: Rc<RefCell<Vec<&'static str>>>,
    generation: LockedNativePolicyGeneration,
    fail: Option<Failure>,
    revocation: Option<NativeEnrollmentRevocationChanges>,
    expiry: Option<AuthenticatedEnrollmentExpiryChanges>,
    rotation: Option<RecordedRotation>,
}

impl Transaction {
    /// build one inert transaction at generation seven
    fn new(trace: Rc<RefCell<Vec<&'static str>>>) -> Self {
        Self {
            trace,
            generation: LockedNativePolicyGeneration::Safe(
                NativePolicyGeneration::new(7).expect("fixture generation"),
            ),
            fail: None,
            revocation: None,
            expiry: None,
            rotation: None,
        }
    }
}

impl LockedNativeEnrollmentRotationTransaction for Transaction {
    type Error = Failure;

    /// observe the locked generation
    fn locked_policy_generation(&self) -> LockedNativePolicyGeneration {
        self.trace.borrow_mut().push("generation");
        self.generation
    }

    /// record one inert revocation
    fn revoke_enrollment(
        &mut self,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("revoke");
        // fail only at the selected phase
        if self.fail == Some(Failure::Revoke) {
            return Err(Failure::Revoke);
        }
        self.revocation = Some(changes);
        Ok(())
    }

    /// record one inert expiry observation
    fn observe_expiry(
        &mut self,
        changes: AuthenticatedEnrollmentExpiryChanges,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("expiry");
        // fail only at the selected phase
        if self.fail == Some(Failure::Expiry) {
            return Err(Failure::Expiry);
        }
        self.expiry = Some(changes);
        Ok(())
    }

    /// record one digest-only rotation update
    fn update_rotation(
        &mut self,
        changes: NativeEnrollmentRotationChanges<'_>,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("update");
        // fail only at the selected phase
        if self.fail == Some(Failure::Update) {
            return Err(Failure::Update);
        }
        self.rotation = Some(RecordedRotation {
            current_token_digest: changes.current_token_digest.into_string(),
            expiry_observed_at: changes.expiry_observed_at,
            predecessor_acknowledged_at: changes.predecessor_acknowledged_at,
            predecessor_token_digest: changes.predecessor_token_digest.as_str().to_owned(),
            predecessor_valid_until: changes.predecessor_valid_until,
            token_expires_at: changes.token_expires_at,
            token_issued_at: changes.token_issued_at,
            token_rotated_at: changes.token_rotated_at,
        });
        Ok(())
    }

    /// record one exact generation advance
    fn advance_policy_generation(
        &mut self,
        next: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("advance");
        // fail only at the selected phase
        if self.fail == Some(Failure::Advance) {
            return Err(Failure::Advance);
        }
        self.generation = LockedNativePolicyGeneration::Safe(next);
        Ok(())
    }
}

struct Issuer {
    trace: Rc<RefCell<Vec<&'static str>>>,
    fail: bool,
}

impl NativeEnrollmentRotationIssuer for Issuer {
    type Error = Failure;

    /// return one inert digest without bearer bytes
    fn issue_rotation_digest(&mut self) -> Result<IssuedNativeEnrollmentDigest, Self::Error> {
        self.trace.borrow_mut().push("issue");
        // fail only when selected by the fixture
        if self.fail {
            return Err(Failure::Issue);
        }
        Ok(IssuedNativeEnrollmentDigest::parse(NEW_DIGEST.to_owned())
            .expect("fixture issued digest"))
    }
}

/// execute one fixture decision with shared operation tracing
fn execute(
    candidate: Option<SubjectOwnedNativeEnrollmentRotation<'static>>,
    presented_hash: &'static str,
    transaction: &mut Transaction,
    issuer: &mut Issuer,
) -> Result<PendingNativeEnrollmentRotation, NativeEnrollmentRotationError<Failure, Failure>> {
    let ready = ready(Rc::clone(&transaction.trace));
    rotate_locked_native_enrollment_credential(
        &ready,
        SUBJECT,
        enrollment_id(),
        candidate,
        nonce_hash(presented_hash),
        transaction,
        issuer,
    )
}

/// normalize every readiness failure before transaction or issuance work
#[test]
fn readiness_precedes_and_gates_all_later_work() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut readiness = Readiness {
        trace: Rc::clone(&trace),
        available: false,
    };
    assert!(matches!(
        prepare_native_enrollment_rotation(time(1_000), policy(), &mut readiness),
        Err(NativeEnrollmentRotationRejection::CredentialConfigurationUnavailable)
    ));
    assert_eq!(trace.borrow().as_slice(), ["readiness"]);
}

/// treat missing and incorrectly bound rows as one detail-free removal race
#[test]
fn missing_and_wrongly_bound_rows_have_no_effects() {
    // exercise every row-binding mismatch
    for candidate in [
        None,
        Some(SubjectOwnedNativeEnrollmentRotation {
            subject: "auth0|other",
            ..row()
        }),
        Some(SubjectOwnedNativeEnrollmentRotation {
            enrollment_id: "223e4567-e89b-12d3-a456-426614174000",
            ..row()
        }),
    ] {
        let trace = Rc::new(RefCell::new(Vec::new()));
        let mut transaction = Transaction::new(Rc::clone(&trace));
        let mut issuer = Issuer {
            trace: Rc::clone(&trace),
            fail: false,
        };
        assert_eq!(
            execute(candidate, NONCE_HASH, &mut transaction, &mut issuer).unwrap(),
            PendingNativeEnrollmentRotation::Rejected(
                NativeEnrollmentRotationRejection::EnrollmentNotFound
            )
        );
        assert_eq!(trace.borrow().as_slice(), ["readiness"]);
    }
}

/// revoke a nonce mismatch and advance before disclosing other row state
#[test]
fn nonce_mismatch_revoke_and_generation_order_precedes_state_checks() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut transaction = Transaction::new(Rc::clone(&trace));
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: false,
    };
    assert_eq!(
        execute(
            Some(SubjectOwnedNativeEnrollmentRotation {
                revoked_at: Some(time(800)),
                token_expires_at: time(900),
                ..row()
            }),
            OTHER_HASH,
            &mut transaction,
            &mut issuer,
        )
        .unwrap(),
        PendingNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::InstallationMismatch
        )
    );
    assert_eq!(
        trace.borrow().as_slice(),
        ["readiness", "generation", "advance"]
    );
    assert!(transaction.revocation.is_none());

    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut transaction = Transaction::new(Rc::clone(&trace));
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: false,
    };
    execute(Some(row()), OTHER_HASH, &mut transaction, &mut issuer).unwrap();
    assert_eq!(
        trace.borrow().as_slice(),
        ["readiness", "revoke", "generation", "advance"]
    );
    assert_eq!(
        transaction.generation,
        LockedNativePolicyGeneration::Safe(NativePolicyGeneration::new(8).unwrap())
    );
}

/// reject revocation before expiry and observe inclusive expiry only once
#[test]
fn revoked_and_expired_order_matches_the_canonical_service() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut transaction = Transaction::new(Rc::clone(&trace));
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: false,
    };
    assert_eq!(
        execute(
            Some(SubjectOwnedNativeEnrollmentRotation {
                revoked_at: Some(time(900)),
                token_expires_at: time(900),
                ..row()
            }),
            NONCE_HASH,
            &mut transaction,
            &mut issuer
        )
        .unwrap(),
        PendingNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::EnrollmentRevoked
        )
    );
    assert_eq!(trace.borrow().as_slice(), ["readiness"]);

    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut transaction = Transaction::new(Rc::clone(&trace));
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: false,
    };
    assert_eq!(
        execute(
            Some(SubjectOwnedNativeEnrollmentRotation {
                token_expires_at: time(1_000),
                ..row()
            }),
            NONCE_HASH,
            &mut transaction,
            &mut issuer
        )
        .unwrap(),
        PendingNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::EnrollmentExpired
        )
    );
    assert_eq!(
        trace.borrow().as_slice(),
        ["readiness", "expiry", "generation", "advance"]
    );
    assert!(transaction.expiry.is_some());

    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut transaction = Transaction::new(Rc::clone(&trace));
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: false,
    };
    execute(
        Some(SubjectOwnedNativeEnrollmentRotation {
            token_expires_at: time(1_000),
            expiry_observed_at: Some(time(999)),
            ..row()
        }),
        NONCE_HASH,
        &mut transaction,
        &mut issuer,
    )
    .unwrap();
    assert_eq!(trace.borrow().as_slice(), ["readiness", "generation"]);
}

/// preserve only a still-active unacknowledged predecessor overlap
#[test]
fn predecessor_overlap_uses_a_strict_end_boundary() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut transaction = Transaction::new(Rc::clone(&trace));
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: false,
    };
    assert_eq!(
        execute(
            Some(SubjectOwnedNativeEnrollmentRotation {
                predecessor_acknowledged_at: None,
                predecessor_valid_until: Some(time(1_001)),
                ..row()
            }),
            NONCE_HASH,
            &mut transaction,
            &mut issuer
        )
        .unwrap(),
        PendingNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::RotationInProgress
        )
    );
    assert_eq!(trace.borrow().as_slice(), ["readiness"]);

    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut transaction = Transaction::new(Rc::clone(&trace));
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: false,
    };
    assert!(matches!(
        execute(
            Some(SubjectOwnedNativeEnrollmentRotation {
                predecessor_acknowledged_at: None,
                predecessor_valid_until: Some(time(1_000)),
                ..row()
            }),
            NONCE_HASH,
            &mut transaction,
            &mut issuer
        )
        .unwrap(),
        PendingNativeEnrollmentRotation::Rotated { .. }
    ));
}

/// admit rotation at the inclusive due boundary and retain generation
#[test]
fn rotation_due_boundary_issues_updates_and_does_not_advance_generation() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut transaction = Transaction::new(Rc::clone(&trace));
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: false,
    };
    let early = SubjectOwnedNativeEnrollmentRotation {
        token_expires_at: time(1_201),
        ..row()
    };
    assert_eq!(
        execute(Some(early), NONCE_HASH, &mut transaction, &mut issuer).unwrap(),
        PendingNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::RotationNotDue
        )
    );
    assert_eq!(trace.borrow().as_slice(), ["readiness"]);

    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut transaction = Transaction::new(Rc::clone(&trace));
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: false,
    };
    let result = execute(Some(row()), NONCE_HASH, &mut transaction, &mut issuer).unwrap();
    assert_eq!(
        result,
        PendingNativeEnrollmentRotation::Rotated {
            timing: EnrollmentCredentialTiming {
                issued_at: time(1_000),
                expires_at: time(2_000),
                rotate_after: time(1_800)
            },
            server_policy_generation: NativePolicyGeneration::new(7).unwrap(),
        }
    );
    assert_eq!(
        trace.borrow().as_slice(),
        ["readiness", "issue", "update", "generation"]
    );
    let changes = transaction.rotation.expect("rotation update");
    assert_eq!(changes.current_token_digest, NEW_DIGEST);
    assert_eq!(changes.predecessor_token_digest, OLD_DIGEST);
    assert_eq!(changes.predecessor_valid_until, time(1_100));
    assert_eq!(changes.expiry_observed_at, None);
    assert_eq!(changes.predecessor_acknowledged_at, None);
}

/// keep issuance and transaction failures internal and phase-specific
#[test]
fn issuance_and_update_failures_do_not_become_public_rejections() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut transaction = Transaction::new(Rc::clone(&trace));
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: true,
    };
    assert_eq!(
        execute(Some(row()), NONCE_HASH, &mut transaction, &mut issuer),
        Err(NativeEnrollmentRotationError::Issuer {
            phase: NativeEnrollmentRotationPhase::IssueCredential,
            source: Failure::Issue,
        })
    );
    assert_eq!(trace.borrow().as_slice(), ["readiness", "issue"]);

    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut transaction = Transaction::new(Rc::clone(&trace));
    transaction.fail = Some(Failure::Update);
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: false,
    };
    assert_eq!(
        execute(Some(row()), NONCE_HASH, &mut transaction, &mut issuer),
        Err(NativeEnrollmentRotationError::Transaction {
            phase: NativeEnrollmentRotationPhase::UpdateRotation,
            source: Failure::Update
        })
    );
    assert_eq!(trace.borrow().as_slice(), ["readiness", "issue", "update"]);
}

/// reuse one pretransaction witness across managed callback retries
#[test]
fn managed_retries_do_not_repeat_readiness() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let ready = ready(Rc::clone(&trace));
    let mut first = Transaction::new(Rc::clone(&trace));
    first.fail = Some(Failure::Update);
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: false,
    };
    assert!(matches!(
        rotate_locked_native_enrollment_credential(
            &ready,
            SUBJECT,
            enrollment_id(),
            Some(row()),
            nonce_hash(NONCE_HASH),
            &mut first,
            &mut issuer,
        ),
        Err(NativeEnrollmentRotationError::Transaction {
            phase: NativeEnrollmentRotationPhase::UpdateRotation,
            ..
        })
    ));

    let mut second = Transaction::new(Rc::clone(&trace));
    assert!(matches!(
        rotate_locked_native_enrollment_credential(
            &ready,
            SUBJECT,
            enrollment_id(),
            Some(row()),
            nonce_hash(NONCE_HASH),
            &mut second,
            &mut issuer,
        )
        .unwrap(),
        PendingNativeEnrollmentRotation::Rotated { .. }
    ));
    assert_eq!(
        trace.borrow().as_slice(),
        [
            "readiness",
            "issue",
            "update",
            "issue",
            "update",
            "generation"
        ]
    );
}

/// fail safely when a due rotation would exceed the javascript date range
#[test]
fn unrepresentable_new_expiry_stops_before_persistence() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let last =
        super::super::automatic_enrollment_cleanup::AUTOMATIC_ENROLLMENT_DATE_TIME_CLIP_BOUND_MS;
    let now = time(last - 100);
    let mut readiness = Readiness {
        trace: Rc::clone(&trace),
        available: true,
    };
    let ready = prepare_native_enrollment_rotation(now, policy(), &mut readiness).unwrap();
    let mut transaction = Transaction::new(Rc::clone(&trace));
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: false,
    };
    assert_eq!(
        rotate_locked_native_enrollment_credential(
            &ready,
            SUBJECT,
            enrollment_id(),
            Some(SubjectOwnedNativeEnrollmentRotation {
                token_expires_at: time(last),
                ..row()
            }),
            nonce_hash(NONCE_HASH),
            &mut transaction,
            &mut issuer,
        ),
        Err(NativeEnrollmentRotationError::Timing(
            EnrollmentTokenTimingError::DateOutOfRange
        ))
    );
    assert_eq!(trace.borrow().as_slice(), ["readiness", "issue"]);
    assert!(transaction.rotation.is_none());
}

/// reject invalid or exhausted generations through internal errors
#[test]
fn generation_failures_remain_fail_closed() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut transaction = Transaction::new(Rc::clone(&trace));
    transaction.generation = LockedNativePolicyGeneration::Invalid;
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: false,
    };
    assert_eq!(
        execute(Some(row()), OTHER_HASH, &mut transaction, &mut issuer),
        Err(NativeEnrollmentRotationError::InvalidPolicyGeneration)
    );

    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut transaction = Transaction::new(Rc::clone(&trace));
    transaction.generation = LockedNativePolicyGeneration::Safe(
        NativePolicyGeneration::new(9_007_199_254_740_991).unwrap(),
    );
    let mut issuer = Issuer {
        trace: Rc::clone(&trace),
        fail: false,
    };
    assert_eq!(
        execute(Some(row()), OTHER_HASH, &mut transaction, &mut issuer),
        Err(NativeEnrollmentRotationError::PolicyGenerationExhausted)
    );
}

/// pin every fixed public error code and status
#[test]
fn public_rejections_are_closed_and_data_free() {
    let cases = [
        (
            NativeEnrollmentRotationRejection::CredentialConfigurationUnavailable,
            "credential_configuration_unavailable",
            503,
        ),
        (
            NativeEnrollmentRotationRejection::EnrollmentExpired,
            "enrollment_expired",
            410,
        ),
        (
            NativeEnrollmentRotationRejection::EnrollmentNotFound,
            "enrollment_not_found",
            404,
        ),
        (
            NativeEnrollmentRotationRejection::EnrollmentRevoked,
            "enrollment_revoked",
            410,
        ),
        (
            NativeEnrollmentRotationRejection::InstallationMismatch,
            "installation_mismatch",
            409,
        ),
        (
            NativeEnrollmentRotationRejection::RotationInProgress,
            "rotation_in_progress",
            409,
        ),
        (
            NativeEnrollmentRotationRejection::RotationNotDue,
            "rotation_not_due",
            409,
        ),
    ];
    // verify every closed mapping
    for (rejection, code, status) in cases {
        assert_eq!(rejection.code(), code);
        assert_eq!(rejection.status(), status);
    }
}

/// redact all digest values from diagnostic formatting
#[test]
fn debug_output_never_contains_persisted_credential_values() {
    let row = format!("{:?}", row());
    assert!(!row.contains(OLD_DIGEST));
    assert!(!row.contains(NONCE_HASH));
    let issued = IssuedNativeEnrollmentDigest::parse(NEW_DIGEST.to_owned()).unwrap();
    assert!(!format!("{issued:?}").contains(NEW_DIGEST));
    let changes = NativeEnrollmentRotationChanges {
        current_token_digest: issued,
        expiry_observed_at: None,
        predecessor_acknowledged_at: None,
        predecessor_token_digest: digest(OLD_DIGEST),
        predecessor_valid_until: time(1_100),
        token_expires_at: time(2_000),
        token_issued_at: time(1_000),
        token_rotated_at: time(1_000),
    };
    let changes = format!("{changes:?}");
    assert!(!changes.contains(OLD_DIGEST));
    assert!(!changes.contains(NEW_DIGEST));
}
