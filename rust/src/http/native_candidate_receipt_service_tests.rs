//! Exercise exact candidate receipt order with no provider or database.

use super::*;
use crate::{
    native_candidate_response::parse_automatic_checkin_response_v1,
    native_candidate_semantics::NativeCandidateBase,
    native_checkin_policy::AutomaticCheckinNativeScope,
    native_terminal_candidate_proof_service::tests::{
        NativeTerminalPresenceFixtureScenario, NativeTerminalProofWriteFixtureScenario,
        ProofTransaction, materialize_terminal_presence_fixture,
    },
    persistence::{
        automatic_enrollment_cleanup::EnrollmentCleanupCandidateOrder,
        native_enrollment_expiry::EnrollmentExpiryUpdate,
        native_subject_policy_transaction::{
            NativeManagedPolicyDatabase, NativePolicyFlagFacts, NativePolicyProfileFacts,
        },
    },
};
use std::{borrow::Cow, cell::RefCell};

pub(crate) const ID: &str = "01234567-abcd-4abc-8abc-0123456789ab";
pub(crate) const SUBJECT: &str = "fixture-subject";
const KEY: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const NOW: i64 = 100_000;
const LOCKS: &[&str] = &[
    "begin",
    "parent",
    "automatic",
    "allow-parent",
    "allow-automatic",
    "profile",
    "enrollment",
];

#[derive(Clone, Copy, PartialEq)]
enum Scenario {
    Missing,
    Conflict,
    RevokedConflict,
    Replay,
    CorruptReplay,
    Retryable,
    Future,
    ExpiredRevoked,
    Credited,
    Vessel,
    InvalidProof,
    GuardedEntryMissing,
    PresenceConflictRecovered,
    PresenceConflictAbsent,
    PresenceLockMissing,
    PresenceLockAmbiguous,
    PresenceLockFailure,
    UnknownCommit,
}

struct Database {
    scenario: Scenario,
    generation: NativePolicyGeneration,
    trace: Vec<&'static str>,
    proof_transaction: ProofTransaction,
    presence_trace: Vec<&'static str>,
    staged_initial_receipt: bool,
    committed_initial_receipt: bool,
    rolled_back_initial_receipt: bool,
    written: Option<NativeCandidateReceiptTransition>,
    terminal_id: &'static str,
}

impl NativeManagedPolicyDatabase for Database {
    type Error = ();

    /// Start one inert transaction.
    fn begin(&mut self) -> Result<(), ()> {
        self.trace.push("begin");
        self.proof_transaction.begin();
        Ok(())
    }

    /// No test injects a begin error.
    fn discard_failed_begin(&mut self) -> Result<(), ()> {
        panic!("unexpected begin failure")
    }

    /// Commit only when the expected outcome is known.
    fn commit(&mut self) -> Result<(), ()> {
        self.trace.push("commit");
        // retain the exact connection for ambiguous disposal instead of inventing rollback
        if self.scenario == Scenario::UnknownCommit {
            return Err(());
        }
        self.proof_transaction.commit();
        self.committed_initial_receipt = self.staged_initial_receipt;
        self.staged_initial_receipt = false;
        Ok(())
    }

    /// Retire an ambiguous connection without replaying the effect.
    fn discard_failed_commit(&mut self) -> Result<(), ()> {
        self.trace.push("discard-commit");
        self.proof_transaction.discard_failed_commit();
        // an ambiguous connection cannot prove whether its staged receipt committed
        self.staged_initial_receipt = false;
        Ok(())
    }

    /// Record rollback before any synthetic side effect could become active.
    fn rollback(&mut self) -> Result<(), ()> {
        self.trace.push("rollback");
        self.written = None;
        self.proof_transaction.rollback();
        self.rolled_back_initial_receipt = self.staged_initial_receipt;
        self.staged_initial_receipt = false;
        Ok(())
    }

    /// No test store failure here proves serialization rollback.
    fn is_retryable_rollback(_: &()) -> bool {
        false
    }
}

impl NativeSubjectPolicyDatabase for Database {
    type Enrollment = LockedCandidateEnrollment;

    /// Preserve the first global feature lock.
    fn lock_parent_flag(&mut self) -> Result<NativePolicyFlagFacts, ()> {
        self.trace.push("parent");
        Ok(NativePolicyFlagFacts {
            enabled: true,
            kill_switch: false,
        })
    }

    /// Preserve the second global lock and verified snapshot generation.
    fn lock_automatic_flag(
        &mut self,
    ) -> Result<(NativePolicyFlagFacts, LockedNativePolicyGeneration), ()> {
        self.trace.push("automatic");
        Ok((
            NativePolicyFlagFacts {
                enabled: true,
                kill_switch: false,
            },
            LockedNativePolicyGeneration::Safe(self.generation),
        ))
    }

    /// Require both allowlists to be addressed with the original subject only.
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, ()> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("allow-parent");
        Ok(false)
    }

    /// Preserve the second subject allowlist.
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, ()> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("allow-automatic");
        Ok(false)
    }

    /// Lock preferences after both allowlists.
    fn lock_profile(&mut self, subject: &str) -> Result<Option<NativePolicyProfileFacts>, ()> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("profile");
        Ok(Some(NativePolicyProfileFacts {
            opted_out: false,
            automatic_checkins_enabled: true,
        }))
    }

    /// Observe the exact addressed enrollment and synthetic concurrent states.
    fn lock_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        _: EnrollmentCleanupCandidateOrder,
    ) -> Result<Option<LockedCandidateEnrollment>, ()> {
        assert_eq!((subject, enrollment_id), (SUBJECT, ID));
        self.trace.push("enrollment");
        Ok(
            (self.scenario != Scenario::Missing).then(|| LockedCandidateEnrollment {
                subject: SUBJECT.into(),
                enrollment_id: ID.into(),
                detector_enabled: true,
                health_is_healthy: true,
                revoked_at: matches!(
                    self.scenario,
                    Scenario::ExpiredRevoked | Scenario::RevokedConflict
                )
                .then(|| clock(NOW - 1)),
                token_expires_at: match self.scenario {
                    Scenario::ExpiredRevoked => clock(NOW),
                    _ => clock(NOW + 1),
                },
                expiry_observed_at: None,
            }),
        )
    }

    /// Verify the expired and revoked candidate still owns its expiry observation.
    fn mark_expiry(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        update: EnrollmentExpiryUpdate,
    ) -> Result<(), ()> {
        assert_eq!((subject, enrollment_id), (SUBJECT, ID));
        assert_eq!(update.expiry_observed_at, clock(NOW));
        assert_eq!(update.health_updated_at, clock(NOW));
        assert!(!update.detector_enabled);
        self.trace.push("expiry");
        Ok(())
    }

    /// Advance only once for conflict revocation or expiry.
    fn advance_generation(&mut self, generation: NativePolicyGeneration) -> Result<(), ()> {
        assert_eq!(generation.get(), 8);
        self.generation = generation;
        self.trace.push("advance");
        Ok(())
    }
}

impl NativeCandidateReceiptDatabase for Database {
    /// Return only a synthetic candidate-specific existing receipt.
    fn lock_receipt(
        &mut self,
        enrollment_id: &str,
        key: &str,
    ) -> Result<Option<LockedNativeCandidateReceipt>, ()> {
        assert_eq!((enrollment_id, key), (ID, KEY));
        self.trace.push("receipt");
        let (state, outcome, payload_digest, generation) = match self.scenario {
            Scenario::Conflict | Scenario::RevokedConflict => (
                NativeCandidateReceiptState::FinalCredited,
                Outcome::Credited,
                KEY,
                true,
            ),
            Scenario::Replay => (
                NativeCandidateReceiptState::FinalCredited,
                Outcome::Credited,
                DIGEST,
                true,
            ),
            Scenario::CorruptReplay => (
                NativeCandidateReceiptState::FinalCredited,
                Outcome::PolicyDisabled,
                DIGEST,
                true,
            ),
            Scenario::Retryable => (
                NativeCandidateReceiptState::Retryable,
                Outcome::HistoryWarming,
                DIGEST,
                false,
            ),
            _ => return Ok(None),
        };
        Ok(Some(LockedNativeCandidateReceipt {
            id: NativeCandidateReceiptId::new(41).unwrap(),
            enrollment_id: ID.into(),
            candidate_key: KEY.into(),
            payload_digest: payload_digest.into(),
            attempt_count: 3,
            state,
            outcome,
            response_generation: if generation {
                LockedNativePolicyGeneration::Safe(NativePolicyGeneration::new(4).unwrap())
            } else {
                LockedNativePolicyGeneration::Invalid
            },
        }))
    }

    /// Sample the exact one transaction clock.
    fn database_now(&mut self) -> Result<Time, ()> {
        self.trace.push("clock");
        Ok(clock(NOW))
    }

    /// Refuse to touch anything other than the matched enrollment in the conflict path.
    fn revoke_conflict(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), ()> {
        assert_eq!((subject, enrollment_id), (SUBJECT, ID));
        assert_eq!(changes.revoked_at, clock(NOW));
        assert_eq!(changes.health_updated_at, changes.revoked_at);
        assert_eq!(changes.health, NativeEnrollmentHealth::Disabled);
        assert!(!changes.detector_enabled);
        self.trace.push("revoke");
        Ok(())
    }

    /// Store only digest bindings and the exact retention-derived expiration.
    fn insert_retryable(
        &mut self,
        input: InitialNativeCandidateReceipt<'_>,
    ) -> Result<NativeCandidateReceiptId, ()> {
        assert_eq!(
            (
                input.enrollment_id,
                input.candidate_key,
                input.payload_digest
            ),
            (ID, KEY, DIGEST)
        );
        assert_eq!(input.expires_at.get(), NOW + 43_860_000);
        assert!(!self.staged_initial_receipt);
        self.staged_initial_receipt = true;
        self.trace.push("insert");
        Ok(NativeCandidateReceiptId::new(42).unwrap())
    }

    /// Terminal presence is the only proof lock that the controller requests separately.
    fn lock_terminal_presence(&mut self, subject: &str, terminal_id: &str) -> Result<(), ()> {
        assert_eq!((subject, terminal_id), (SUBJECT, self.terminal_id));
        self.trace.push("presence");
        // map only the additional receipt scenarios to their isolated driver outcome
        let scenario = match self.scenario {
            Scenario::PresenceConflictRecovered => {
                NativeTerminalPresenceFixtureScenario::ConflictRecovered
            }
            Scenario::PresenceConflictAbsent => {
                NativeTerminalPresenceFixtureScenario::ConflictAbsent
            }
            Scenario::PresenceLockMissing => NativeTerminalPresenceFixtureScenario::LockMissing,
            Scenario::PresenceLockAmbiguous => NativeTerminalPresenceFixtureScenario::LockAmbiguous,
            Scenario::PresenceLockFailure => NativeTerminalPresenceFixtureScenario::LockFailure,
            _ => NativeTerminalPresenceFixtureScenario::Inserted,
        };
        let (result, trace) = materialize_terminal_presence_fixture(
            &mut self.proof_transaction,
            subject,
            terminal_id,
            scenario,
        );
        self.presence_trace = trace;
        result
    }

    /// Return a fixed proof proposal without performing domain work.
    fn evaluate_proof(
        &mut self,
        input: NativeCandidateProofInput<'_, '_>,
    ) -> Result<NativeCandidateProofResult, ()> {
        assert_eq!(
            (input.enrollment_id, input.subject, input.db_now),
            (ID, SUBJECT, clock(NOW))
        );
        self.trace.push("proof");
        // the guarded route fixture uses the actual historical proof transaction path
        if self.terminal_id == "5" {
            let (result, trace) =
                crate::native_terminal_candidate_proof_service::tests::guarded_terminal_proof_fixture(
                    input,
                    &mut self.proof_transaction,
                );
            self.trace.extend(trace);
            return result.map_err(|_| ());
        }
        Ok(match self.scenario {
            Scenario::Retryable => NativeCandidateProofResult {
                credited: false,
                disposition: Disposition::Retryable,
                outcome: Outcome::HistoryWarming,
                checkin_id: None,
                retry_after_seconds: Some(30.0),
            },
            Scenario::InvalidProof => NativeCandidateProofResult {
                credited: true,
                disposition: Disposition::Final,
                outcome: Outcome::Credited,
                checkin_id: Some(0.0),
                retry_after_seconds: None,
            },
            Scenario::Vessel => NativeCandidateProofResult {
                credited: false,
                disposition: Disposition::Final,
                outcome: Outcome::VesselNotFound,
                checkin_id: None,
                retry_after_seconds: None,
            },
            _ => NativeCandidateProofResult {
                credited: true,
                disposition: Disposition::Final,
                outcome: Outcome::Credited,
                checkin_id: Some(11.0),
                retry_after_seconds: None,
            },
        })
    }

    /// Read the generation from the same held flag state.
    fn current_policy_generation(&self) -> LockedNativePolicyGeneration {
        LockedNativePolicyGeneration::Safe(self.generation)
    }

    /// Apply the one locked receipt transition.
    fn persist_transition(
        &mut self,
        address: NativeCandidateReceiptAddress<'_>,
        transition: NativeCandidateReceiptTransition,
    ) -> Result<(), ()> {
        use crate::persistence::{
            native_candidate_receipt_sql::NativeCandidateReceiptSqlBind as Bind,
            native_enrollment_sql::NativeEnrollmentSqlRows,
        };
        assert_eq!(
            (
                address.enrollment_id,
                address.candidate_key,
                address.payload_digest
            ),
            (ID, KEY, DIGEST)
        );
        let row_id = match self.scenario {
            Scenario::Retryable => 41,
            _ => 42,
        };
        assert_eq!(address.id.get(), row_id);
        let plan = transition
            .postgres_plan(address, NativeEnrollmentModelClock::new(clock(NOW + 10)))
            .ok_or(())?;
        assert_eq!(plan.rows, NativeEnrollmentSqlRows::ExactlyOne);
        assert_eq!(
            plan.binds[5..],
            [
                Bind::ModelTimestampMilliseconds(NOW + 10),
                Bind::ReceiptId(row_id),
                Bind::EnrollmentId(ID),
                Bind::CandidateKey(KEY),
                Bind::PayloadDigest(DIGEST),
            ]
        );
        self.trace.push("persist");
        self.written = Some(transition);
        Ok(())
    }
}

/// Construct an exact synthetic representable database time.
fn clock(value: i64) -> Time {
    Time::new(value).unwrap()
}

/// Drive every state transition through the same transaction and scope gate.
fn run(scenario: Scenario) -> (Database, Option<(ValidatedProof, NativePolicyGeneration)>) {
    // bind the late-write failure to the same guarded geometry and observed event as production
    let (terminal_id, event, write_scenario, config_generation) = match scenario {
        Scenario::GuardedEntryMissing => (
            "5",
            1,
            NativeTerminalProofWriteFixtureScenario::EntryMissing,
            5.0,
        ),
        Scenario::PresenceConflictRecovered
        | Scenario::PresenceConflictAbsent
        | Scenario::PresenceLockMissing
        | Scenario::PresenceLockAmbiguous
        | Scenario::PresenceLockFailure => (
            "5",
            1,
            NativeTerminalProofWriteFixtureScenario::Success,
            5.0,
        ),
        _ => (
            "1",
            NOW,
            NativeTerminalProofWriteFixtureScenario::Success,
            1.0,
        ),
    };
    let mut database = Database {
        scenario,
        generation: NativePolicyGeneration::new(7).unwrap(),
        trace: vec![],
        presence_trace: vec![],
        written: None,
        staged_initial_receipt: false,
        committed_initial_receipt: false,
        rolled_back_initial_receipt: false,
        proof_transaction: ProofTransaction::new(write_scenario, terminal_id, event),
        terminal_id,
    };
    let base = NativeCandidateBase {
        accuracy_millimeters: 1000.0,
        candidate_id: Cow::Borrowed("fixture-candidate"),
        captured_at_ms: match scenario {
            Scenario::Future => (NOW + 60_001) as f64,
            Scenario::GuardedEntryMissing
            | Scenario::PresenceConflictRecovered
            | Scenario::PresenceConflictAbsent
            | Scenario::PresenceLockMissing
            | Scenario::PresenceLockAmbiguous
            | Scenario::PresenceLockFailure => 1.0,
            _ => NOW as f64,
        },
        latitude_e7: 0.0,
        longitude_e7: 0.0,
        schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
    };
    let candidate = match scenario {
        Scenario::Vessel => NativeCheckinCandidate::Vessel {
            base,
            sailing_id: Cow::Borrowed("synthetic"),
            vessel_id: Cow::Borrowed("1"),
        },
        _ => NativeCheckinCandidate::Terminal {
            base,
            config_generation,
            terminal_id: Cow::Borrowed(terminal_id),
        },
    };
    let input = CandidateAttemptInput {
        candidate: &candidate,
        subject: SUBJECT,
        enrollment_id: ID,
        candidate_key: KEY,
        payload_digest: DIGEST,
        scope: NativeCandidateWriteScope::from_scopes(&[
            AutomaticCheckinNativeScope::CandidatesWrite,
        ])
        .unwrap(),
        policy: NativeCandidateReceiptPolicy::new(60_000, 300_000, 300_000).unwrap(),
    };
    let result = run_managed_native_policy(
        &mut database,
        |db| apply_inside_policy(db, &input),
        |_| None,
    );
    (database, result.ok())
}

struct FixtureCrypto<'a>(&'a RefCell<Vec<&'static str>>);

impl CandidateReceiptIdentityProvider for FixtureCrypto<'_> {
    type Error = ();

    /// Return an inert key only for the exact parsed fixture candidate.
    fn hmac_sha256(&mut self, pepper: &[u8], candidate_id: &[u8]) -> Result<[u8; 32], ()> {
        assert_eq!(pepper, &[7; 32]);
        assert_eq!(candidate_id, b"abcdefghijklmnopqrstuA");
        self.0.borrow_mut().push("candidate-key");
        Ok([0; 32])
    }

    /// Observe the nonempty source-defined serialization before its fixture digest.
    fn sha256(&mut self, candidate: &[u8]) -> Result<[u8; 32], ()> {
        assert!(!candidate.is_empty());
        self.0.borrow_mut().push("payload-digest");
        Ok([0xaa; 32])
    }
}

/// Reuse the real receipt transaction under the outer guarded HTTP fixture.
pub(crate) fn run_guarded_candidate_fixture(
    authorization: AuthorizedNativeAccess,
    candidate: &NativeCheckinCandidate<'_>,
    unknown_commit: bool,
    trace: &RefCell<Vec<&'static str>>,
) -> Result<CommittedNativeCandidateReceiptResponse, NativeCandidateReceiptUnavailable> {
    let mut database = Database {
        scenario: match unknown_commit {
            true => Scenario::UnknownCommit,
            false => Scenario::Credited,
        },
        generation: NativePolicyGeneration::new(17).unwrap(),
        trace: vec![],
        presence_trace: vec![],
        written: None,
        staged_initial_receipt: false,
        committed_initial_receipt: false,
        rolled_back_initial_receipt: false,
        proof_transaction: ProofTransaction::new(
            NativeTerminalProofWriteFixtureScenario::Success,
            "5",
            1,
        ),
        terminal_id: "5",
    };
    let result = apply_authorized_native_candidate(
        &mut database,
        authorization,
        candidate,
        CandidateKeyPepper::from_bytes(&[7; 32]).unwrap(),
        &mut FixtureCrypto(trace),
        NativeCandidateReceiptPolicy::current().unwrap(),
    );
    trace.borrow_mut().extend(database.trace);
    result
}

/// Missing identities, payload conflicts, and immutable finals never mutate a receipt.
#[test]
fn replay_and_conflict_precede_any_proof_or_receipt_update() {
    // capture exact source ordering and generation custody for every early terminal branch
    for (scenario, outcome, generation, steps) in [
        (
            Scenario::Missing,
            Outcome::EnrollmentRevoked,
            7,
            &["commit"][..],
        ),
        (
            Scenario::Conflict,
            Outcome::CandidateConflict,
            8,
            &["receipt", "clock", "revoke", "advance", "commit"][..],
        ),
        (
            Scenario::RevokedConflict,
            Outcome::CandidateConflict,
            7,
            &["receipt", "clock", "commit"][..],
        ),
        (
            Scenario::Replay,
            Outcome::Credited,
            4,
            &["receipt", "clock", "commit"][..],
        ),
    ] {
        let (database, result) = run(scenario);
        let (proof, observed) = result.unwrap();
        assert_eq!(proof.outcome, outcome);
        assert_eq!(observed.get(), generation);
        assert_eq!(database.trace, [LOCKS, steps].concat());
        assert_eq!(database.written, None);
    }
}

/// Correct effect order includes create-before-proof, selective expiry, and finalized writes.
#[test]
fn admitted_and_denied_candidates_persist_the_exact_generation_and_attempt() {
    // compare retry, denial and final proof rows against known TypeScript phase order
    for (scenario, outcome, attempt, persisted_generation, steps) in [
        (
            Scenario::Retryable,
            Outcome::HistoryWarming,
            4,
            None,
            &["presence", "proof", "persist", "commit"][..],
        ),
        (
            Scenario::Future,
            Outcome::FutureTimestamp,
            1,
            Some(7),
            &["insert", "persist", "commit"][..],
        ),
        (
            Scenario::ExpiredRevoked,
            Outcome::EnrollmentExpired,
            1,
            Some(8),
            &["insert", "expiry", "advance", "persist", "commit"][..],
        ),
        (
            Scenario::Credited,
            Outcome::Credited,
            1,
            Some(7),
            &["insert", "presence", "proof", "persist", "commit"][..],
        ),
        (
            Scenario::Vessel,
            Outcome::VesselNotFound,
            1,
            Some(7),
            &["insert", "proof", "persist", "commit"][..],
        ),
    ] {
        let (database, result) = run(scenario);
        let (proof, generation) = result.unwrap();
        let response = committed_response(proof, generation);
        let parsed = parse_automatic_checkin_response_v1(&response.as_response_value()).unwrap();
        assert_eq!(parsed.outcome, outcome);
        assert_eq!(
            parsed.retry_after_seconds,
            (scenario == Scenario::Retryable).then_some(30.0)
        );
        let written = database.written.unwrap();
        assert_eq!(written.attempt_count, attempt);
        assert_eq!(
            written.response_generation.map(NativePolicyGeneration::get),
            persisted_generation
        );
        assert_eq!(
            written.checkin_id,
            (scenario == Scenario::Credited).then_some(11)
        );
        assert_eq!(
            database.trace,
            [LOCKS, &["receipt", "clock"], steps].concat()
        );
    }
}

/// Refuse corrupt replay, invalid proof and ambiguous commit without releasing a response.
#[test]
fn invalid_or_unknown_paths_never_publish_a_candidate_result() {
    // ensure callback rollback and unknown commit disposal remain distinguishable
    for (scenario, steps) in [
        (Scenario::CorruptReplay, &["rollback"][..]),
        (
            Scenario::InvalidProof,
            &["insert", "presence", "proof", "rollback"][..],
        ),
        (
            Scenario::UnknownCommit,
            &[
                "insert",
                "presence",
                "proof",
                "persist",
                "commit",
                "discard-commit",
            ][..],
        ),
    ] {
        let (database, result) = run(scenario);
        assert!(result.is_none());
        assert_eq!(
            database.trace,
            [LOCKS, &["receipt", "clock"], steps].concat()
        );
    }
}

/// A missing late presence row rolls the staged check-in back before receipt CAS or COMMIT.
#[test]
fn zero_row_terminal_entry_cannot_publish_or_persist_credit() {
    let (database, result) = run(Scenario::GuardedEntryMissing);
    assert!(result.is_none());
    assert_eq!(database.written, None);
    assert_eq!(
        database.trace,
        [
            LOCKS,
            &[
                "receipt",
                "clock",
                "insert",
                "presence",
                "proof",
                "history",
                "crossings",
                "checkin",
                "entry",
                "rollback",
            ],
        ]
        .concat()
    );
    assert!(!database.trace.contains(&"persist"));
    assert!(!database.trace.contains(&"commit"));
    assert!(!database.proof_transaction.has_staged_checkin());
    assert!(!database.proof_transaction.has_committed_checkin());
}

/// A scoped insert conflict may continue only after the exact presence becomes visible and locked.
#[test]
fn raced_presence_is_reloaded_before_history_and_proof_writes() {
    let (database, result) = run(Scenario::PresenceConflictRecovered);
    assert!(
        result.is_some(),
        "raced presence trace {:?} / {:?}",
        database.trace,
        database.presence_trace
    );
    let (proof, generation) = result.unwrap();
    assert_eq!(proof.outcome, Outcome::Credited);
    assert_eq!(generation.get(), 7);
    assert_eq!(
        database.presence_trace,
        [
            "presence-lookup",
            "presence-insert",
            "presence-conflict-lookup",
            "presence-lock",
        ]
    );
    assert_eq!(
        database.trace,
        [
            LOCKS,
            &[
                "receipt",
                "clock",
                "insert",
                "presence",
                "proof",
                "history",
                "crossings",
                "checkin",
                "entry",
                "persist",
                "commit",
            ],
        ]
        .concat()
    );
    assert!(database.committed_initial_receipt);
    assert!(!database.staged_initial_receipt);
    assert!(!database.proof_transaction.has_held_presence());
    assert!(!database.proof_transaction.has_committed_presence());
    assert!(database.proof_transaction.has_committed_checkin());
}

/// Missing, ambiguous, or failed presence recovery rolls the initial receipt back before proof.
#[test]
fn unproven_presence_lock_cannot_reach_history_or_publish_a_receipt() {
    // compare the conflict-reread and mandatory final-lock failure boundaries separately
    for (scenario, presence_trace) in [
        (
            Scenario::PresenceConflictAbsent,
            &[
                "presence-lookup",
                "presence-insert",
                "presence-conflict-lookup",
            ][..],
        ),
        (
            Scenario::PresenceLockMissing,
            &["presence-lookup", "presence-insert", "presence-lock"][..],
        ),
        (
            Scenario::PresenceLockAmbiguous,
            &["presence-lookup", "presence-insert", "presence-lock"][..],
        ),
        (
            Scenario::PresenceLockFailure,
            &["presence-lookup", "presence-insert", "presence-lock"][..],
        ),
    ] {
        let (database, result) = run(scenario);
        assert!(result.is_none());
        assert_eq!(database.presence_trace, presence_trace);
        assert_eq!(
            database.trace,
            [
                LOCKS,
                &["receipt", "clock", "insert", "presence", "rollback"],
            ]
            .concat()
        );
        assert_eq!(database.written, None);
        assert!(!database.staged_initial_receipt);
        assert!(!database.committed_initial_receipt);
        assert!(database.rolled_back_initial_receipt);
        assert!(!database.proof_transaction.has_held_presence());
        assert!(!database.proof_transaction.has_committed_presence());
        assert!(!database.proof_transaction.has_staged_checkin());
        assert!(!database.proof_transaction.has_committed_checkin());
    }
}

/// Emit the fixed replay and mutation observations for the exact-source checker.
#[test]
fn actual_candidate_receipt_service_fixture() {
    println!("native receipt service oracle begin");
    // the full sequence covers every source branch without contacting any backend
    for (name, scenario) in [
        ("missing", Scenario::Missing),
        ("conflict", Scenario::Conflict),
        ("revoked-conflict", Scenario::RevokedConflict),
        ("replay", Scenario::Replay),
        ("corrupt-replay", Scenario::CorruptReplay),
        ("retryable", Scenario::Retryable),
        ("future", Scenario::Future),
        ("expired-revoked", Scenario::ExpiredRevoked),
        ("credited", Scenario::Credited),
        ("vessel", Scenario::Vessel),
        ("invalid-proof", Scenario::InvalidProof),
        ("unknown-commit", Scenario::UnknownCommit),
    ] {
        let (database, result) = run(scenario);
        let public = result.map_or_else(
            || "unavailable".to_owned(),
            |(proof, generation)| {
                format!(
                    "{}:{}:{}:{}:{}",
                    proof.outcome.as_str(),
                    proof.credited,
                    proof.disposition.as_str(),
                    generation.get(),
                    proof
                        .retry_after_seconds
                        .map_or_else(|| "-".into(), |v| v.to_string())
                )
            },
        );
        let written = if result.is_some() {
            database.written.map_or_else(
                || "-".into(),
                |transition| {
                    let state = match transition.state {
                        NativeCandidateReceiptState::Retryable => "retryable",
                        NativeCandidateReceiptState::FinalCredited => "final_credited",
                        NativeCandidateReceiptState::FinalRejected => "final_rejected",
                    };
                    format!(
                        "{state}:{}:{}:{}:{}",
                        transition.outcome.as_str(),
                        transition.attempt_count,
                        transition
                            .checkin_id
                            .map_or_else(|| "-".into(), |id| id.to_string()),
                        transition
                            .response_generation
                            .map_or_else(|| "-".into(), |generation| generation.get().to_string())
                    )
                },
            )
        } else {
            // unknown commit never promotes a provisional persistence fact
            "-".into()
        };
        println!("{name}\t{public}\t{}\t{written}", database.trace.join(","));
    }
    println!("native receipt service oracle end");
}
