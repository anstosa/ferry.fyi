//! Atomic retirement of preselected ambiguous automatic-enrollment identities.

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;

use super::automatic_enrollment_cleanup::{
    EnrollmentCleanupCandidateOrder, EnrollmentCleanupDateMilliseconds,
};
use super::native_enrollment_revocation::{
    LockedNativeEnrollment, LockedNativePolicyGeneration, NativeEnrollmentHealth,
    NativeEnrollmentRevocationChanges, NativePolicyGeneration,
};

/// Carry one identity discovered by the bounded duplicate-digest query.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoveredNativeEnrollmentConflict {
    pub enrollment_id: String,
    pub subject: String,
}

/// Name every fallible phase inside the one atomic conflict transaction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentConflictPhase {
    BeginTransaction,
    LockParentFlag,
    LockAutomaticFlag,
    ReadParentAllowlist,
    ReadAutomaticAllowlist,
    LockProfile,
    LockEnrollments,
    UpdateEnrollment,
    AdvancePolicyGeneration,
    Commit,
}

/// Preserve fail-closed policy-generation failures separately from driver errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentConflictPolicyError {
    InvalidPolicyGeneration,
    PolicyGenerationExhausted,
}

/// Report one terminal transaction failure without retrying this direct transaction.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeEnrollmentConflictError<E> {
    Policy(NativeEnrollmentConflictPolicyError),
    Driver {
        phase: NativeEnrollmentConflictPhase,
        subject_index: Option<usize>,
        source: E,
    },
    Rollback {
        phase: NativeEnrollmentConflictPhase,
        subject_index: Option<usize>,
        source: Option<E>,
        rollback: E,
    },
}

/// Return only the generation produced by a committed atomic retirement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommittedNativeEnrollmentConflictRetirement {
    server_policy_generation: NativePolicyGeneration,
}

impl CommittedNativeEnrollmentConflictRetirement {
    /// Return the last affected subject's committed observed generation.
    pub const fn server_policy_generation(self) -> u64 {
        self.policy_generation().get()
    }

    /// Transfer the committed safe generation to the credential service.
    pub const fn policy_generation(self) -> NativePolicyGeneration {
        self.server_policy_generation
    }
}

/// Expose only the database effects required by the direct atomic helper.
pub trait NativeEnrollmentConflictDatabase {
    type Error;

    /// Begin the helper's single non-retried transaction.
    fn begin_transaction(&mut self) -> Result<(), Self::Error>;

    /// Lock the global parent feature row for the current sorted subject.
    fn lock_parent_flag(&mut self, subject: &str) -> Result<(), Self::Error>;

    /// Lock the global automatic feature row without eager generation normalization.
    fn lock_automatic_flag(
        &mut self,
        subject: &str,
    ) -> Result<LockedNativePolicyGeneration, Self::Error>;

    /// Read parent admission for the current subject under both feature locks.
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// Read automatic admission for the current subject after parent admission.
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// Lock the optional subject profile without creating it.
    fn lock_profile(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// Lock every enrollment for this subject in ascending enrollment-id order.
    fn lock_enrollments(
        &mut self,
        subject: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedNativeEnrollment>, Self::Error>;

    /// Apply the shared exact first-revocation fields to one selected identity.
    fn update_enrollment(
        &mut self,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error>;

    /// Persist one generation advance after all selected rows for a subject.
    fn update_policy_generation(
        &mut self,
        subject: &str,
        generation: NativePolicyGeneration,
    ) -> Result<(), Self::Error>;

    /// Commit the entire multi-subject retirement exactly once.
    fn commit(&mut self) -> Result<(), Self::Error>;

    /// Roll back one callback or policy failure exactly once.
    fn rollback(&mut self) -> Result<(), Self::Error>;
}

/// Retire every preselected conflicting identity in one direct atomic transaction.
pub fn retire_native_enrollment_conflicts<D: NativeEnrollmentConflictDatabase>(
    database: &mut D,
    conflicts: &[DiscoveredNativeEnrollmentConflict],
    now: EnrollmentCleanupDateMilliseconds,
) -> Result<CommittedNativeEnrollmentConflictRetirement, NativeEnrollmentConflictError<D::Error>> {
    let mut subjects: Vec<&str> = conflicts
        .iter()
        .map(|conflict| conflict.subject.as_str())
        .collect();
    // apply ECMAScript default sort before collapsing duplicate subjects
    subjects.sort_by(|left, right| javascript_utf16_cmp(left, right));
    subjects.dedup();
    let enrollment_ids: Vec<&str> = conflicts
        .iter()
        .map(|conflict| conflict.enrollment_id.as_str())
        .collect();

    // enter exactly one direct transaction even for an empty collision set
    if let Err(source) = database.begin_transaction() {
        return Err(NativeEnrollmentConflictError::Driver {
            phase: NativeEnrollmentConflictPhase::BeginTransaction,
            subject_index: None,
            source,
        });
    }
    let mut server_policy_generation =
        NativePolicyGeneration::new(0).expect("zero is always a JavaScript-safe policy generation");
    // lock every distinct subject in exact JavaScript default-sort order
    for (subject_index, subject) in subjects.into_iter().enumerate() {
        callback_step(
            database,
            NativeEnrollmentConflictPhase::LockParentFlag,
            Some(subject_index),
            |driver| driver.lock_parent_flag(subject),
        )?;
        let locked_generation = callback_value_step(
            database,
            NativeEnrollmentConflictPhase::LockAutomaticFlag,
            Some(subject_index),
            |driver| driver.lock_automatic_flag(subject),
        )?;
        callback_step(
            database,
            NativeEnrollmentConflictPhase::ReadParentAllowlist,
            Some(subject_index),
            |driver| driver.read_parent_allowlist(subject).map(|_| ()),
        )?;
        callback_step(
            database,
            NativeEnrollmentConflictPhase::ReadAutomaticAllowlist,
            Some(subject_index),
            |driver| driver.read_automatic_allowlist(subject).map(|_| ()),
        )?;
        callback_step(
            database,
            NativeEnrollmentConflictPhase::LockProfile,
            Some(subject_index),
            |driver| driver.lock_profile(subject).map(|_| ()),
        )?;
        let enrollments = callback_value_step(
            database,
            NativeEnrollmentConflictPhase::LockEnrollments,
            Some(subject_index),
            |driver| {
                driver.lock_enrollments(
                    subject,
                    EnrollmentCleanupCandidateOrder::EnrollmentIdAscending,
                )
            },
        )?;
        let mut changed = false;
        // inspect every locked row so an earlier change never short-circuits later matches
        for enrollment in &enrollments {
            let selected = enrollment_ids
                .iter()
                .any(|enrollment_id| *enrollment_id == enrollment.enrollment_id);
            // invoke the shared repeat-safe revocation for every selected row
            if selected {
                let revoked = revoke_selected_locked_enrollment(
                    database,
                    enrollment,
                    now,
                    Some(subject_index),
                )?;
                changed = revoked || changed;
            }
        }
        // normalize only after every selected revocation attempt for this subject
        let generation = match locked_generation {
            LockedNativePolicyGeneration::Safe(generation) => generation,
            LockedNativePolicyGeneration::Invalid => {
                return rollback_policy_error(
                    database,
                    NativeEnrollmentConflictPhase::AdvancePolicyGeneration,
                    Some(subject_index),
                    NativeEnrollmentConflictPolicyError::InvalidPolicyGeneration,
                );
            }
        };
        // preserve the current generation unless this subject changed at least once
        server_policy_generation = if changed {
            // advance exactly once no matter how many selected rows changed
            let Some(next) = generation
                .get()
                .checked_add(1)
                .and_then(NativePolicyGeneration::new)
            else {
                return rollback_policy_error(
                    database,
                    NativeEnrollmentConflictPhase::AdvancePolicyGeneration,
                    Some(subject_index),
                    NativeEnrollmentConflictPolicyError::PolicyGenerationExhausted,
                );
            };
            callback_step(
                database,
                NativeEnrollmentConflictPhase::AdvancePolicyGeneration,
                Some(subject_index),
                |driver| driver.update_policy_generation(subject, next),
            )?;
            next
        } else {
            generation
        };
    }
    // an unknown commit result is terminal and never rolled back or retried here
    if let Err(source) = database.commit() {
        return Err(NativeEnrollmentConflictError::Driver {
            phase: NativeEnrollmentConflictPhase::Commit,
            subject_index: None,
            source,
        });
    }
    Ok(CommittedNativeEnrollmentConflictRetirement {
        server_policy_generation,
    })
}

/// Apply the shared repeat-safe revocation to one selected locked row.
fn revoke_selected_locked_enrollment<D: NativeEnrollmentConflictDatabase>(
    database: &mut D,
    enrollment: &LockedNativeEnrollment,
    now: EnrollmentCleanupDateMilliseconds,
    subject_index: Option<usize>,
) -> Result<bool, NativeEnrollmentConflictError<D::Error>> {
    // preserve an already-revoked selected row without another update
    if enrollment.revoked_at.is_some() {
        return Ok(false);
    }
    callback_step(
        database,
        NativeEnrollmentConflictPhase::UpdateEnrollment,
        subject_index,
        |driver| {
            driver.update_enrollment(
                &enrollment.enrollment_id,
                NativeEnrollmentRevocationChanges {
                    detector_enabled: false,
                    health: NativeEnrollmentHealth::Disabled,
                    health_updated_at: now,
                    revoked_at: now,
                },
            )
        },
    )?;
    Ok(true)
}

/// Compare strings by ECMAScript's default UTF-16 code-unit ordering.
fn javascript_utf16_cmp(left: &str, right: &str) -> Ordering {
    let mut left_units = left.encode_utf16();
    let mut right_units = right.encode_utf16();
    // compare one UTF-16 code unit at a time until one string ends
    loop {
        // preserve lexicographic code-unit order rather than Unicode scalar order
        match (left_units.next(), right_units.next()) {
            (Some(left), Some(right)) => {
                // return at the first distinct code unit
                if left != right {
                    return left.cmp(&right);
                }
            }
            (Some(_), None) => return Ordering::Greater,
            (None, Some(_)) => return Ordering::Less,
            (None, None) => return Ordering::Equal,
        }
    }
}

/// Execute one value-free transaction callback phase with rollback ownership.
fn callback_step<D: NativeEnrollmentConflictDatabase>(
    database: &mut D,
    phase: NativeEnrollmentConflictPhase,
    subject_index: Option<usize>,
    step: impl FnOnce(&mut D) -> Result<(), D::Error>,
) -> Result<(), NativeEnrollmentConflictError<D::Error>> {
    callback_value_step(database, phase, subject_index, step)
}

/// Execute one value-returning transaction callback phase without retrying.
fn callback_value_step<D: NativeEnrollmentConflictDatabase, T>(
    database: &mut D,
    phase: NativeEnrollmentConflictPhase,
    subject_index: Option<usize>,
    step: impl FnOnce(&mut D) -> Result<T, D::Error>,
) -> Result<T, NativeEnrollmentConflictError<D::Error>> {
    // roll back every callback error before exposing a terminal result
    match step(database) {
        Ok(value) => Ok(value),
        Err(source) => {
            // preserve the callback error only when rollback succeeds
            match database.rollback() {
                Ok(()) => Err(NativeEnrollmentConflictError::Driver {
                    phase,
                    subject_index,
                    source,
                }),
                Err(rollback) => Err(NativeEnrollmentConflictError::Rollback {
                    phase,
                    subject_index,
                    source: Some(source),
                    rollback,
                }),
            }
        }
    }
}

/// Roll back a policy-generation failure without inventing a driver source.
fn rollback_policy_error<D: NativeEnrollmentConflictDatabase, T>(
    database: &mut D,
    phase: NativeEnrollmentConflictPhase,
    subject_index: Option<usize>,
    policy: NativeEnrollmentConflictPolicyError,
) -> Result<T, NativeEnrollmentConflictError<D::Error>> {
    // expose the policy failure only after the atomic rollback succeeds
    match database.rollback() {
        Ok(()) => Err(NativeEnrollmentConflictError::Policy(policy)),
        Err(rollback) => Err(NativeEnrollmentConflictError::Rollback {
            phase,
            subject_index,
            source: None,
            rollback,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENROLLMENT_SOURCE: &str =
        include_str!("../../../server/services/leaderboardAutomaticEnrollment.ts");
    const NOW: EnrollmentCleanupDateMilliseconds =
        EnrollmentCleanupDateMilliseconds::new(1_800_000_000_000).unwrap();
    const EMOJI_SUBJECT: &str = "auth0|😀";
    const PRIVATE_USE_SUBJECT: &str = "auth0|\u{e000}";
    const ID_A: &str = "123e4567-e89b-12d3-a456-426614174000";
    const ID_B: &str = "223e4567-e89b-12d3-a456-426614174000";
    const ID_C: &str = "323e4567-e89b-12d3-a456-426614174000";
    const ID_OTHER: &str = "423e4567-e89b-12d3-a456-426614174000";
    const ORACLE_BEGIN: &str = "native enrollment conflict oracle begin";
    const ORACLE_END: &str = "native enrollment conflict oracle end";

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum FakeError {
        Callback,
        Commit,
        Rollback,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Begin,
        LockParent(String),
        LockAutomatic(String),
        ReadParentAllowlist(String),
        ReadAutomaticAllowlist(String),
        LockProfile(String),
        LockEnrollments(String, EnrollmentCleanupCandidateOrder),
        UpdateEnrollment(String, NativeEnrollmentRevocationChanges),
        UpdateGeneration(String, u64),
        Commit,
        Rollback,
    }

    #[derive(Clone)]
    struct FakePolicy {
        generation: LockedNativePolicyGeneration,
        rows: Vec<LockedNativeEnrollment>,
        subject: String,
    }

    struct FakeDatabase {
        aborts: usize,
        calls: Vec<Call>,
        commits: usize,
        policies: Vec<FakePolicy>,
        fail_phase: Option<NativeEnrollmentConflictPhase>,
        fail_subject: Option<String>,
        rollback_fails: bool,
    }

    impl FakeDatabase {
        /// Construct one connection-free database from explicit subject policies.
        fn new(policies: Vec<FakePolicy>) -> Self {
            Self {
                aborts: 0,
                calls: Vec::new(),
                commits: 0,
                policies,
                fail_phase: None,
                fail_subject: None,
                rollback_fails: false,
            }
        }

        /// Return the requested subject policy or fail the fixture loudly.
        fn policy(&self, subject: &str) -> &FakePolicy {
            self.policies
                .iter()
                .find(|policy| policy.subject == subject)
                .expect("fixture subject policy exists")
        }

        /// Inject one selected callback or commit failure.
        fn fail(&self, phase: NativeEnrollmentConflictPhase) -> Result<(), FakeError> {
            // fail only the configured phase
            if self.fail_phase == Some(phase) {
                // distinguish a commit fixture from an in-callback fixture
                Err(if phase == NativeEnrollmentConflictPhase::Commit {
                    FakeError::Commit
                } else {
                    FakeError::Callback
                })
            } else {
                Ok(())
            }
        }

        /// Inject one selected subject-bound callback failure.
        fn fail_for_subject(
            &self,
            phase: NativeEnrollmentConflictPhase,
            subject: &str,
        ) -> Result<(), FakeError> {
            // require both the selected phase and optional selected subject
            if self.fail_phase == Some(phase)
                && self
                    .fail_subject
                    .as_deref()
                    .is_none_or(|selected| selected == subject)
            {
                Err(FakeError::Callback)
            } else {
                Ok(())
            }
        }
    }

    impl NativeEnrollmentConflictDatabase for FakeDatabase {
        type Error = FakeError;

        /// Record the only transaction begin.
        fn begin_transaction(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Begin);
            self.fail(NativeEnrollmentConflictPhase::BeginTransaction)
        }

        /// Record the parent flag lock for one sorted subject.
        fn lock_parent_flag(&mut self, subject: &str) -> Result<(), Self::Error> {
            self.calls.push(Call::LockParent(String::from(subject)));
            self.fail_for_subject(NativeEnrollmentConflictPhase::LockParentFlag, subject)
        }

        /// Record the automatic flag lock and return the subject generation.
        fn lock_automatic_flag(
            &mut self,
            subject: &str,
        ) -> Result<LockedNativePolicyGeneration, Self::Error> {
            self.calls.push(Call::LockAutomatic(String::from(subject)));
            self.fail_for_subject(NativeEnrollmentConflictPhase::LockAutomaticFlag, subject)?;
            Ok(self.policy(subject).generation)
        }

        /// Record parent admission lookup for one sorted subject.
        fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
            self.calls
                .push(Call::ReadParentAllowlist(String::from(subject)));
            self.fail_for_subject(NativeEnrollmentConflictPhase::ReadParentAllowlist, subject)?;
            Ok(false)
        }

        /// Record automatic admission lookup for one sorted subject.
        fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
            self.calls
                .push(Call::ReadAutomaticAllowlist(String::from(subject)));
            self.fail_for_subject(
                NativeEnrollmentConflictPhase::ReadAutomaticAllowlist,
                subject,
            )?;
            Ok(false)
        }

        /// Record the optional profile lock for one sorted subject.
        fn lock_profile(&mut self, subject: &str) -> Result<bool, Self::Error> {
            self.calls.push(Call::LockProfile(String::from(subject)));
            self.fail_for_subject(NativeEnrollmentConflictPhase::LockProfile, subject)?;
            Ok(false)
        }

        /// Record the all-enrollment ascending lock for one sorted subject.
        fn lock_enrollments(
            &mut self,
            subject: &str,
            order: EnrollmentCleanupCandidateOrder,
        ) -> Result<Vec<LockedNativeEnrollment>, Self::Error> {
            self.calls
                .push(Call::LockEnrollments(String::from(subject), order));
            self.fail_for_subject(NativeEnrollmentConflictPhase::LockEnrollments, subject)?;
            Ok(self.policy(subject).rows.clone())
        }

        /// Record one exact first-revocation update.
        fn update_enrollment(
            &mut self,
            enrollment_id: &str,
            changes: NativeEnrollmentRevocationChanges,
        ) -> Result<(), Self::Error> {
            self.calls
                .push(Call::UpdateEnrollment(String::from(enrollment_id), changes));
            self.fail(NativeEnrollmentConflictPhase::UpdateEnrollment)
        }

        /// Record the single generation advance for one changed subject.
        fn update_policy_generation(
            &mut self,
            subject: &str,
            generation: NativePolicyGeneration,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::UpdateGeneration(
                String::from(subject),
                generation.get(),
            ));
            self.fail(NativeEnrollmentConflictPhase::AdvancePolicyGeneration)
        }

        /// Record the only transaction commit.
        fn commit(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Commit);
            let result = self.fail(NativeEnrollmentConflictPhase::Commit);
            // distinguish a committed transaction from an unknown commit result
            if result.is_err() {
                self.aborts += 1;
            } else {
                self.commits += 1;
            }
            result
        }

        /// Record the single rollback and optionally fail it.
        fn rollback(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Rollback);
            self.aborts += 1;
            // expose the scripted rollback failure after recording it
            if self.rollback_fails {
                Err(FakeError::Rollback)
            } else {
                Ok(())
            }
        }
    }

    /// Construct one locked row with an explicit repeat-safe revocation state.
    fn row(enrollment_id: &str, revoked: bool) -> LockedNativeEnrollment {
        LockedNativeEnrollment {
            enrollment_id: String::from(enrollment_id),
            revoked_at: revoked.then_some(NOW),
        }
    }

    /// Construct one safe synthetic subject policy.
    fn policy(subject: &str, generation: u64, rows: Vec<LockedNativeEnrollment>) -> FakePolicy {
        FakePolicy {
            generation: LockedNativePolicyGeneration::Safe(
                NativePolicyGeneration::new(generation).unwrap(),
            ),
            rows,
            subject: String::from(subject),
        }
    }

    /// Construct one discovered pre-authentication identity.
    fn conflict(subject: &str, enrollment_id: &str) -> DiscoveredNativeEnrollmentConflict {
        DiscoveredNativeEnrollmentConflict {
            enrollment_id: String::from(enrollment_id),
            subject: String::from(subject),
        }
    }

    /// Render one typed result using the current TypeScript error messages.
    fn oracle_outcome_token(
        result: Result<
            CommittedNativeEnrollmentConflictRetirement,
            NativeEnrollmentConflictError<FakeError>,
        >,
    ) -> String {
        // project each closed typed outcome into the exact-source protocol
        match result {
            Ok(result) => format!("result:{}", result.server_policy_generation()),
            Err(NativeEnrollmentConflictError::Policy(
                NativeEnrollmentConflictPolicyError::InvalidPolicyGeneration,
            )) => String::from("error:Invalid server policy generation"),
            Err(NativeEnrollmentConflictError::Policy(
                NativeEnrollmentConflictPolicyError::PolicyGenerationExhausted,
            )) => String::from("error:Server policy generation exhausted"),
            Err(NativeEnrollmentConflictError::Driver {
                phase: NativeEnrollmentConflictPhase::LockProfile,
                source: FakeError::Callback,
                ..
            }) => String::from("error:callback_b"),
            Err(NativeEnrollmentConflictError::Driver {
                phase: NativeEnrollmentConflictPhase::Commit,
                source: FakeError::Commit,
                ..
            }) => String::from("error:commit_40001"),
            Err(error) => panic!("unexpected conflict oracle result: {error:?}"),
        }
    }

    /// Summarize the atomic effects shared with the exact TypeScript helper.
    fn oracle_case(
        name: &str,
        conflicts: &[DiscoveredNativeEnrollmentConflict],
        mut database: FakeDatabase,
    ) -> String {
        let result = retire_native_enrollment_conflicts(&mut database, conflicts, NOW);
        let outcome = oracle_outcome_token(result);
        let attempts = database
            .calls
            .iter()
            .filter(|call| **call == Call::Begin)
            .count();
        let subjects = database
            .calls
            .iter()
            .filter_map(|call| {
                // capture one subject per global policy-lock sequence
                if let Call::LockParent(subject) = call {
                    Some(subject.as_str())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join(">");
        let locks = database
            .calls
            .iter()
            .filter_map(|call| {
                // project only the exact per-subject global lock sequence
                match call {
                    Call::LockParent(_) => Some("parent"),
                    Call::LockAutomatic(_) => Some("automatic"),
                    Call::ReadParentAllowlist(_) => Some("parent_allowlist"),
                    Call::ReadAutomaticAllowlist(_) => Some("automatic_allowlist"),
                    Call::LockProfile(_) => Some("profile"),
                    Call::LockEnrollments(
                        _,
                        EnrollmentCleanupCandidateOrder::EnrollmentIdAscending,
                    ) => Some("enrollment:enrollmentId:ASC"),
                    Call::LockEnrollments(_, EnrollmentCleanupCandidateOrder::SubjectAscending) => {
                        Some("enrollment:subject:ASC")
                    }
                    _ => None,
                }
            })
            .collect::<Vec<_>>()
            .join(">");
        let updates = database
            .calls
            .iter()
            .filter_map(|call| {
                // encode every exact shared revocation field change
                if let Call::UpdateEnrollment(enrollment_id, changes) = call {
                    // preserve the shared closed health literal in the protocol
                    let health = match changes.health {
                        NativeEnrollmentHealth::Disabled => "disabled",
                    };
                    Some(format!(
                        "{}:{}:{}:{}:{}",
                        enrollment_id,
                        changes.detector_enabled,
                        health,
                        changes.health_updated_at.get(),
                        changes.revoked_at.get()
                    ))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join(">");
        let generations = database
            .calls
            .iter()
            .filter_map(|call| {
                // encode only per-subject generation updates
                if let Call::UpdateGeneration(subject, generation) = call {
                    Some(format!("{subject}:{generation}"))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join(">");
        format!(
            "{name}={outcome};attempts:{attempts};subjects:{subjects};locks:{locks};updates:{updates};generations:{generations};aborts:{};commits:{}",
            database.aborts, database.commits
        )
    }

    /// Build the exact-source multi-subject, failure and generation fixtures.
    fn oracle_vector_lines() -> Vec<String> {
        let multi_conflicts = vec![
            conflict(PRIVATE_USE_SUBJECT, ID_A),
            conflict(EMOJI_SUBJECT, ID_B),
            conflict(EMOJI_SUBJECT, ID_C),
            conflict(EMOJI_SUBJECT, ID_B),
        ];
        let multi_database = FakeDatabase::new(vec![
            policy(PRIVATE_USE_SUBJECT, 20, vec![row(ID_A, false)]),
            policy(
                EMOJI_SUBJECT,
                8,
                vec![row(ID_B, false), row(ID_C, false), row(ID_OTHER, false)],
            ),
        ]);
        let two_conflicts = vec![conflict("a", ID_A), conflict("b", ID_B)];
        let mut callback_database = FakeDatabase::new(vec![
            policy("a", 7, vec![row(ID_A, false)]),
            policy("b", 12, vec![row(ID_B, false)]),
        ]);
        callback_database.fail_phase = Some(NativeEnrollmentConflictPhase::LockProfile);
        callback_database.fail_subject = Some(String::from("b"));
        let one_conflict = vec![conflict("a", ID_A)];
        let mut commit_database = FakeDatabase::new(vec![policy("a", 7, vec![row(ID_A, false)])]);
        commit_database.fail_phase = Some(NativeEnrollmentConflictPhase::Commit);
        let invalid_database = FakeDatabase::new(vec![FakePolicy {
            generation: LockedNativePolicyGeneration::Invalid,
            rows: vec![row(ID_A, false)],
            subject: String::from("a"),
        }]);
        let max_database = FakeDatabase::new(vec![FakePolicy {
            generation: LockedNativePolicyGeneration::Safe(
                NativePolicyGeneration::new(9_007_199_254_740_991).unwrap(),
            ),
            rows: vec![row(ID_A, false)],
            subject: String::from("a"),
        }]);
        vec![
            oracle_case("empty", &[], FakeDatabase::new(Vec::new())),
            oracle_case("multi", &multi_conflicts, multi_database),
            oracle_case(
                "unchanged-last",
                &two_conflicts,
                FakeDatabase::new(vec![
                    policy("a", 7, vec![row(ID_A, false)]),
                    policy("b", 12, vec![row(ID_B, true)]),
                ]),
            ),
            oracle_case("callback-second", &two_conflicts, callback_database),
            oracle_case("commit-40001", &one_conflict, commit_database),
            oracle_case("invalid-generation", &one_conflict, invalid_database),
            oracle_case("max-generation", &one_conflict, max_database),
        ]
    }

    /// Preserve JavaScript UTF-16 sorting and update every selected active row.
    #[test]
    fn multi_subject_retirement_uses_utf16_order_and_never_short_circuits() {
        let conflicts = vec![
            conflict(PRIVATE_USE_SUBJECT, ID_A),
            conflict(EMOJI_SUBJECT, ID_B),
            conflict(EMOJI_SUBJECT, ID_C),
            conflict(EMOJI_SUBJECT, ID_B),
        ];
        let mut database = FakeDatabase::new(vec![
            policy(PRIVATE_USE_SUBJECT, 20, vec![row(ID_A, false)]),
            policy(
                EMOJI_SUBJECT,
                8,
                vec![row(ID_B, false), row(ID_C, false), row(ID_OTHER, false)],
            ),
        ]);
        let result = retire_native_enrollment_conflicts(&mut database, &conflicts, NOW).unwrap();
        assert_eq!(result.server_policy_generation(), 21);
        let locked_subjects: Vec<&str> = database
            .calls
            .iter()
            .filter_map(|call| {
                // collect only the subject boundary for each policy lock sequence
                if let Call::LockParent(subject) = call {
                    Some(subject.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(locked_subjects, [EMOJI_SUBJECT, PRIVATE_USE_SUBJECT]);
        let updated_ids: Vec<&str> = database
            .calls
            .iter()
            .filter_map(|call| {
                // collect every selected row updated after an earlier change
                if let Call::UpdateEnrollment(enrollment_id, _) = call {
                    Some(enrollment_id.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(updated_ids, [ID_B, ID_C, ID_A]);
        assert_eq!(
            database
                .calls
                .iter()
                .filter(|call| matches!(call, Call::UpdateGeneration(..)))
                .count(),
            2
        );
        assert_eq!(database.calls.last(), Some(&Call::Commit));
    }

    /// Preserve the last subject's current generation when no row changes there.
    #[test]
    fn unchanged_last_subject_overwrites_the_observed_result_without_advancing() {
        let conflicts = vec![conflict("a", ID_A), conflict("b", ID_B)];
        let mut database = FakeDatabase::new(vec![
            policy("a", 7, vec![row(ID_A, false)]),
            policy("b", 12, vec![row(ID_B, true)]),
        ]);
        let result = retire_native_enrollment_conflicts(&mut database, &conflicts, NOW).unwrap();
        assert_eq!(result.server_policy_generation(), 12);
        assert_eq!(
            database
                .calls
                .iter()
                .filter(|call| matches!(call, Call::UpdateGeneration(..)))
                .count(),
            1
        );
    }

    /// Commit an empty collision set and preserve the helper's initial zero.
    #[test]
    fn empty_conflict_set_commits_zero() {
        let mut database = FakeDatabase::new(Vec::new());
        let result = retire_native_enrollment_conflicts(&mut database, &[], NOW).unwrap();
        assert_eq!(result.server_policy_generation(), 0);
        assert_eq!(database.calls, [Call::Begin, Call::Commit]);
    }

    /// Roll back the whole multi-subject callback once without retrying.
    #[test]
    fn callback_failure_rolls_back_once_after_prior_subject_effects() {
        let conflicts = vec![conflict("a", ID_A), conflict("b", ID_B)];
        let mut database = FakeDatabase::new(vec![
            policy("a", 7, vec![row(ID_A, false)]),
            policy("b", 12, vec![row(ID_B, false)]),
        ]);
        database.fail_phase = Some(NativeEnrollmentConflictPhase::LockProfile);
        database.fail_subject = Some(String::from("b"));
        assert_eq!(
            retire_native_enrollment_conflicts(&mut database, &conflicts, NOW),
            Err(NativeEnrollmentConflictError::Driver {
                phase: NativeEnrollmentConflictPhase::LockProfile,
                subject_index: Some(1),
                source: FakeError::Callback,
            })
        );
        assert!(
            database
                .calls
                .iter()
                .any(|call| matches!(call, Call::UpdateGeneration(subject, 8) if subject == "a"))
        );
        assert_eq!(database.calls.last(), Some(&Call::Rollback));
        assert_eq!(
            database
                .calls
                .iter()
                .filter(|call| **call == Call::Begin)
                .count(),
            1
        );
    }

    /// Never retry or roll back an unknown commit result.
    #[test]
    fn commit_failure_is_terminal_without_retry_or_rollback() {
        let conflicts = vec![conflict("a", ID_A)];
        let mut database = FakeDatabase::new(vec![policy("a", 7, vec![row(ID_A, false)])]);
        database.fail_phase = Some(NativeEnrollmentConflictPhase::Commit);
        assert_eq!(
            retire_native_enrollment_conflicts(&mut database, &conflicts, NOW),
            Err(NativeEnrollmentConflictError::Driver {
                phase: NativeEnrollmentConflictPhase::Commit,
                subject_index: None,
                source: FakeError::Commit,
            })
        );
        assert_eq!(
            database
                .calls
                .iter()
                .filter(|call| **call == Call::Begin)
                .count(),
            1
        );
        assert!(!database.calls.contains(&Call::Rollback));
    }

    /// Stop on rollback failure without retrying the atomic transaction.
    #[test]
    fn rollback_failure_preserves_the_callback_error() {
        let conflicts = vec![conflict("a", ID_A)];
        let mut database = FakeDatabase::new(vec![policy("a", 7, vec![row(ID_A, false)])]);
        database.fail_phase = Some(NativeEnrollmentConflictPhase::LockProfile);
        database.rollback_fails = true;
        assert_eq!(
            retire_native_enrollment_conflicts(&mut database, &conflicts, NOW),
            Err(NativeEnrollmentConflictError::Rollback {
                phase: NativeEnrollmentConflictPhase::LockProfile,
                subject_index: Some(0),
                source: Some(FakeError::Callback),
                rollback: FakeError::Rollback,
            })
        );
        assert_eq!(
            database
                .calls
                .iter()
                .filter(|call| **call == Call::Begin)
                .count(),
            1
        );
        assert_eq!(database.calls.last(), Some(&Call::Rollback));
    }

    /// Roll back invalid and exhausted generations only after selected row updates.
    #[test]
    fn generation_failures_cannot_commit_partial_retirement() {
        let conflicts = vec![conflict("a", ID_A)];
        let mut invalid = FakeDatabase::new(vec![FakePolicy {
            generation: LockedNativePolicyGeneration::Invalid,
            rows: vec![row(ID_A, false)],
            subject: String::from("a"),
        }]);
        assert_eq!(
            retire_native_enrollment_conflicts(&mut invalid, &conflicts, NOW),
            Err(NativeEnrollmentConflictError::Policy(
                NativeEnrollmentConflictPolicyError::InvalidPolicyGeneration
            ))
        );
        assert!(
            invalid
                .calls
                .iter()
                .any(|call| matches!(call, Call::UpdateEnrollment(..)))
        );
        assert_eq!(invalid.calls.last(), Some(&Call::Rollback));

        let mut exhausted = FakeDatabase::new(vec![FakePolicy {
            generation: LockedNativePolicyGeneration::Safe(
                NativePolicyGeneration::new(9_007_199_254_740_991).unwrap(),
            ),
            rows: vec![row(ID_A, false)],
            subject: String::from("a"),
        }]);
        assert_eq!(
            retire_native_enrollment_conflicts(&mut exhausted, &conflicts, NOW),
            Err(NativeEnrollmentConflictError::Policy(
                NativeEnrollmentConflictPolicyError::PolicyGenerationExhausted
            ))
        );
        assert_eq!(exhausted.calls.last(), Some(&Call::Rollback));
    }

    /// Preserve the exact source helper boundaries used by the projection.
    #[test]
    fn source_contract_remains_current() {
        assert!(ENROLLMENT_SOURCE.contains("const revokeConflictingTokenMatches = async ("));
        assert!(
            ENROLLMENT_SOURCE.contains("...new Set(enrollments.map(({ subject }) => subject))")
        );
        assert!(ENROLLMENT_SOURCE.contains("const enrollmentIds = new Set("));
        assert!(ENROLLMENT_SOURCE.contains("for (const subject of subjects)"));
        assert!(
            ENROLLMENT_SOURCE
                .contains("(await revokeLockedEnrollment(enrollment, now, transaction)) ||")
        );
        assert!(
            ENROLLMENT_SOURCE
                .contains("serverPolicyGeneration = getServerPolicyGeneration(policy)")
        );
    }

    /// Emit deterministic fixtures only for the closed exact-source checker.
    #[test]
    fn closed_oracle_vectors() {
        let lines = oracle_vector_lines();
        assert_eq!(lines.len(), 7);
        // normal unit runs validate fixture construction without protocol output
        if std::env::var_os("NATIVE_ENROLLMENT_CONFLICT_EMIT_ORACLE").is_none() {
            return;
        }
        println!("\n{ORACLE_BEGIN}");
        // emit every stable exact-source observation
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}
