//! Exact synthetic transaction boundary for one subject-owned enrollment revocation.

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use super::automatic_enrollment_cleanup::{
    AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS, EnrollmentCleanupCandidateOrder,
    EnrollmentCleanupDateMilliseconds,
};

const JAVASCRIPT_MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Carry one enrollment UUID accepted by the current TypeScript regex.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentId<'a>(&'a str);

impl<'a> NativeEnrollmentId<'a> {
    /// Parse the exact case-insensitive RFC-4122 version and variant shape.
    pub fn parse(value: &'a str) -> Option<Self> {
        let bytes = value.as_bytes();
        // require canonical hyphen placement and exact UUID byte length
        if bytes.len() != 36
            || bytes[8] != b'-'
            || bytes[13] != b'-'
            || bytes[18] != b'-'
            || bytes[23] != b'-'
        {
            return None;
        }
        // every non-hyphen position remains an ASCII hexadecimal digit
        for (index, byte) in bytes.iter().copied().enumerate() {
            // skip only canonical hyphen positions
            if matches!(index, 8 | 13 | 18 | 23) {
                continue;
            }
            // reject every other non-hexadecimal byte
            if !byte.is_ascii_hexdigit() {
                return None;
            }
        }
        // preserve the source's version 1-5 and RFC variant restrictions
        if !matches!(bytes[14], b'1'..=b'5')
            || !matches!(bytes[19].to_ascii_lowercase(), b'8' | b'9' | b'a' | b'b')
        {
            return None;
        }
        Some(Self(value))
    }

    /// Return the unchanged identity used by every subject-bound operation.
    pub const fn as_str(self) -> &'a str {
        self.0
    }
}

/// Carry one already-validated JavaScript-safe server policy generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativePolicyGeneration(u64);

impl NativePolicyGeneration {
    /// Reject persisted generations outside JavaScript's exact integer range.
    pub const fn new(value: u64) -> Option<Self> {
        // the TypeScript policy helper rejects unsafe persisted generations
        if value > JAVASCRIPT_MAX_SAFE_INTEGER {
            return None;
        }
        Some(Self(value))
    }

    /// Return the exact safe generation value.
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Preserve whether the locked database value passed TypeScript-safe normalization.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LockedNativePolicyGeneration {
    Safe(NativePolicyGeneration),
    Invalid,
}

impl LockedNativePolicyGeneration {
    /// Expose a safe generation only at the source service's observation point.
    const fn normalize(self) -> Option<NativePolicyGeneration> {
        // preserve the driver's safe-or-invalid classification
        match self {
            Self::Safe(generation) => Some(generation),
            Self::Invalid => None,
        }
    }
}

/// Preserve the only enrollment health written by revocation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentHealth {
    Disabled,
}

/// Carry the exact four fields changed by a first revocation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentRevocationChanges {
    pub detector_enabled: bool,
    pub health: NativeEnrollmentHealth,
    pub health_updated_at: EnrollmentCleanupDateMilliseconds,
    pub revoked_at: EnrollmentCleanupDateMilliseconds,
}

/// Carry only locked enrollment facts used by repeat-safe revocation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LockedNativeEnrollment {
    pub enrollment_id: String,
    pub revoked_at: Option<EnrollmentCleanupDateMilliseconds>,
}

/// Name every fallible database phase in exact policy-lock order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentRevocationPhase {
    BeginPolicyTransaction,
    LockParentFlag,
    LockAutomaticFlag,
    ReadParentAllowlist,
    ReadAutomaticAllowlist,
    LockProfile,
    LockEnrollments,
    UpdateEnrollment,
    NormalizePolicyGeneration,
    AdvancePolicyGeneration,
    Commit,
}

/// Preserve the two detail-free service rejections.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentRevocationRejection {
    InvalidEnrollmentRequest,
    EnrollmentNotFound,
}

impl NativeEnrollmentRevocationRejection {
    /// Return the exact service error literal.
    pub const fn code(self) -> &'static str {
        // map each closed rejection to its source literal
        match self {
            Self::InvalidEnrollmentRequest => "invalid_enrollment_request",
            Self::EnrollmentNotFound => "enrollment_not_found",
        }
    }

    /// Return the exact service status.
    pub const fn status(self) -> u16 {
        // map each closed rejection to its source status
        match self {
            Self::InvalidEnrollmentRequest => 400,
            Self::EnrollmentNotFound => 404,
        }
    }
}

/// Return only a transaction-committed repeat-safe revocation result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommittedNativeEnrollmentRevocation {
    revoked: bool,
    server_policy_generation: NativePolicyGeneration,
}

impl CommittedNativeEnrollmentRevocation {
    /// Report whether this transaction performed the first revocation update.
    pub const fn revoked(self) -> bool {
        self.revoked
    }

    /// Report the generation committed with this transaction.
    pub const fn server_policy_generation(self) -> u64 {
        self.server_policy_generation.get()
    }
}

/// Keep service, policy, driver and rollback failures distinct.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeEnrollmentRevocationError<E> {
    Rejected(NativeEnrollmentRevocationRejection),
    InvalidPolicyGeneration,
    PolicyGenerationExhausted,
    Driver {
        attempt: u8,
        phase: NativeEnrollmentRevocationPhase,
        source: E,
    },
    Rollback {
        attempt: u8,
        phase: NativeEnrollmentRevocationPhase,
        source: Option<E>,
        rollback: E,
    },
}

/// Expose only the ordered transaction operations required by this service.
pub trait NativeEnrollmentRevocationDatabase {
    type Error;

    /// Begin one fresh policy transaction attempt.
    fn begin_policy_transaction(&mut self) -> Result<(), Self::Error>;

    /// Lock the parent leaderboard feature flag first.
    fn lock_parent_flag(&mut self) -> Result<(), Self::Error>;

    /// Lock the automatic-checkin flag without eagerly normalizing its generation.
    fn lock_automatic_flag(&mut self) -> Result<LockedNativePolicyGeneration, Self::Error>;

    /// Read parent admission while both feature rows remain locked.
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// Read automatic admission after parent admission.
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// Lock the optional subject profile without creating it.
    fn lock_profile(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// Lock the exact subject-owned enrollment in ascending identity order.
    fn lock_enrollments(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedNativeEnrollment>, Self::Error>;

    /// Apply only the exact first-revocation field changes.
    fn update_enrollment(
        &mut self,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error>;

    /// Persist the single next policy generation.
    fn update_policy_generation(
        &mut self,
        generation: NativePolicyGeneration,
    ) -> Result<(), Self::Error>;

    /// Commit one complete revocation or idempotent decision.
    fn commit(&mut self) -> Result<(), Self::Error>;

    /// Roll back a callback failure before any retry.
    fn rollback(&mut self) -> Result<(), Self::Error>;

    /// Recognize only PostgreSQL serialization and deadlock rollback errors.
    fn is_retryable_transaction_error(error: &Self::Error) -> bool;
}

/// Revoke one exact subject-owned enrollment under the global policy lock order.
pub fn revoke_native_enrollment<D: NativeEnrollmentRevocationDatabase>(
    database: &mut D,
    subject: &str,
    enrollment_id: &str,
    now: EnrollmentCleanupDateMilliseconds,
) -> Result<CommittedNativeEnrollmentRevocation, NativeEnrollmentRevocationError<D::Error>> {
    let Some(enrollment_id) = NativeEnrollmentId::parse(enrollment_id) else {
        return Err(NativeEnrollmentRevocationError::Rejected(
            NativeEnrollmentRevocationRejection::InvalidEnrollmentRequest,
        ));
    };
    // every retry starts a fresh transaction and repeats the complete lock order
    for attempt in 1..=AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS {
        // resolve success, retry, or the exact terminal failure
        match run_attempt(database, subject, enrollment_id, now) {
            Ok(result) => return Ok(result),
            Err(AttemptFailure::Driver {
                phase,
                retryable,
                source,
            }) => {
                // retry only recognized transaction rollback states before the final attempt
                if retryable && attempt < AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS {
                    continue;
                }
                return Err(NativeEnrollmentRevocationError::Driver {
                    attempt,
                    phase,
                    source,
                });
            }
            Err(AttemptFailure::Rollback {
                phase,
                source,
                rollback,
            }) => {
                return Err(NativeEnrollmentRevocationError::Rollback {
                    attempt,
                    phase,
                    source,
                    rollback,
                });
            }
            Err(AttemptFailure::Rejected(rejection)) => {
                return Err(NativeEnrollmentRevocationError::Rejected(rejection));
            }
            Err(AttemptFailure::InvalidPolicyGeneration) => {
                return Err(NativeEnrollmentRevocationError::InvalidPolicyGeneration);
            }
            Err(AttemptFailure::PolicyGenerationExhausted) => {
                return Err(NativeEnrollmentRevocationError::PolicyGenerationExhausted);
            }
        }
    }
    unreachable!("the fixed positive retry bound always returns")
}

/// Execute one complete lock, mutation and commit attempt.
fn run_attempt<D: NativeEnrollmentRevocationDatabase>(
    database: &mut D,
    subject: &str,
    enrollment_id: NativeEnrollmentId<'_>,
    now: EnrollmentCleanupDateMilliseconds,
) -> Result<CommittedNativeEnrollmentRevocation, AttemptFailure<D::Error>> {
    // a failed begin has no active transaction to roll back
    if let Err(source) = database.begin_policy_transaction() {
        return Err(driver_failure(
            database,
            NativeEnrollmentRevocationPhase::BeginPolicyTransaction,
            source,
        ));
    }
    callback_step(
        database,
        NativeEnrollmentRevocationPhase::LockParentFlag,
        |db| db.lock_parent_flag(),
    )?;
    let locked_generation = callback_value_step(
        database,
        NativeEnrollmentRevocationPhase::LockAutomaticFlag,
        |db| db.lock_automatic_flag(),
    )?;
    callback_step(
        database,
        NativeEnrollmentRevocationPhase::ReadParentAllowlist,
        |db| db.read_parent_allowlist(subject).map(|_| ()),
    )?;
    callback_step(
        database,
        NativeEnrollmentRevocationPhase::ReadAutomaticAllowlist,
        |db| db.read_automatic_allowlist(subject).map(|_| ()),
    )?;
    callback_step(
        database,
        NativeEnrollmentRevocationPhase::LockProfile,
        |db| db.lock_profile(subject).map(|_| ()),
    )?;
    let enrollments = callback_value_step(
        database,
        NativeEnrollmentRevocationPhase::LockEnrollments,
        |db| {
            db.lock_enrollments(
                subject,
                enrollment_id.as_str(),
                EnrollmentCleanupCandidateOrder::EnrollmentIdAscending,
            )
        },
    )?;
    let Some(enrollment) = enrollments
        .iter()
        .find(|row| row.enrollment_id == enrollment_id.as_str())
    else {
        rollback_rejection(
            database,
            NativeEnrollmentRevocationPhase::LockEnrollments,
            NativeEnrollmentRevocationRejection::EnrollmentNotFound,
        )?;
        unreachable!("successful rejection rollback returns its rejection")
    };
    let revoked = enrollment.revoked_at.is_none();
    // update only a first revocation before generation observation
    if revoked {
        callback_step(
            database,
            NativeEnrollmentRevocationPhase::UpdateEnrollment,
            |db| {
                db.update_enrollment(
                    enrollment_id.as_str(),
                    NativeEnrollmentRevocationChanges {
                        detector_enabled: false,
                        health: NativeEnrollmentHealth::Disabled,
                        health_updated_at: now,
                        revoked_at: now,
                    },
                )
            },
        )?;
    }
    // normalize only after ownership lookup and any first-revocation update
    let Some(generation) = locked_generation.normalize() else {
        rollback_policy_generation(
            database,
            NativeEnrollmentRevocationPhase::NormalizePolicyGeneration,
            AttemptFailure::InvalidPolicyGeneration,
        )?;
        unreachable!("successful invalid-generation rollback returns its policy failure")
    };
    let committed_generation = if revoked {
        // match the source by discovering exhaustion only after the enrollment update
        let Some(next) = generation
            .get()
            .checked_add(1)
            .and_then(NativePolicyGeneration::new)
        else {
            rollback_policy_generation(
                database,
                NativeEnrollmentRevocationPhase::AdvancePolicyGeneration,
                AttemptFailure::PolicyGenerationExhausted,
            )?;
            unreachable!("successful exhaustion rollback returns its policy failure")
        };
        callback_step(
            database,
            NativeEnrollmentRevocationPhase::AdvancePolicyGeneration,
            |db| db.update_policy_generation(next),
        )?;
        next
    } else {
        generation
    };
    // retry only commit failures that prove a PostgreSQL transaction rollback
    if let Err(source) = database.commit() {
        let retryable = D::is_retryable_transaction_error(&source);
        return Err(AttemptFailure::Driver {
            phase: NativeEnrollmentRevocationPhase::Commit,
            retryable,
            source,
        });
    }
    Ok(CommittedNativeEnrollmentRevocation {
        revoked,
        server_policy_generation: committed_generation,
    })
}

/// Execute one value-free callback phase with managed rollback behavior.
fn callback_step<D: NativeEnrollmentRevocationDatabase>(
    database: &mut D,
    phase: NativeEnrollmentRevocationPhase,
    step: impl FnOnce(&mut D) -> Result<(), D::Error>,
) -> Result<(), AttemptFailure<D::Error>> {
    callback_value_step(database, phase, step)
}

/// Execute one value-returning callback phase with managed rollback behavior.
fn callback_value_step<D: NativeEnrollmentRevocationDatabase, T>(
    database: &mut D,
    phase: NativeEnrollmentRevocationPhase,
    step: impl FnOnce(&mut D) -> Result<T, D::Error>,
) -> Result<T, AttemptFailure<D::Error>> {
    // roll back every failed transaction callback before classification
    match step(database) {
        Ok(value) => Ok(value),
        Err(source) => {
            let retryable = D::is_retryable_transaction_error(&source);
            // a callback failure must roll back successfully before any retry
            match database.rollback() {
                Ok(()) => Err(AttemptFailure::Driver {
                    phase,
                    retryable,
                    source,
                }),
                Err(rollback) => Err(AttemptFailure::Rollback {
                    phase,
                    source: Some(source),
                    rollback,
                }),
            }
        }
    }
}

/// Classify a begin failure without inventing a rollback call.
fn driver_failure<D: NativeEnrollmentRevocationDatabase>(
    _: &D,
    phase: NativeEnrollmentRevocationPhase,
    source: D::Error,
) -> AttemptFailure<D::Error> {
    let retryable = D::is_retryable_transaction_error(&source);
    AttemptFailure::Driver {
        phase,
        retryable,
        source,
    }
}

/// Roll back one service rejection and return it without retry classification.
fn rollback_rejection<D: NativeEnrollmentRevocationDatabase>(
    database: &mut D,
    phase: NativeEnrollmentRevocationPhase,
    rejection: NativeEnrollmentRevocationRejection,
) -> Result<(), AttemptFailure<D::Error>> {
    // preserve a service rejection only after rollback succeeds
    match database.rollback() {
        Ok(()) => Err(AttemptFailure::Rejected(rejection)),
        Err(rollback) => Err(AttemptFailure::Rollback {
            phase,
            source: None,
            rollback,
        }),
    }
}

/// Roll back policy-generation exhaustion after reverting the enrollment update.
fn rollback_policy_generation<D: NativeEnrollmentRevocationDatabase>(
    database: &mut D,
    phase: NativeEnrollmentRevocationPhase,
    failure: AttemptFailure<D::Error>,
) -> Result<(), AttemptFailure<D::Error>> {
    // preserve a generation failure only after rollback succeeds
    match database.rollback() {
        Ok(()) => Err(failure),
        Err(rollback) => Err(AttemptFailure::Rollback {
            phase,
            source: None,
            rollback,
        }),
    }
}

/// Carry one internal attempt failure until retry ownership is resolved.
#[derive(Debug)]
enum AttemptFailure<E> {
    Rejected(NativeEnrollmentRevocationRejection),
    InvalidPolicyGeneration,
    PolicyGenerationExhausted,
    Driver {
        phase: NativeEnrollmentRevocationPhase,
        retryable: bool,
        source: E,
    },
    Rollback {
        phase: NativeEnrollmentRevocationPhase,
        source: Option<E>,
        rollback: E,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENROLLMENT_SOURCE: &str =
        include_str!("../../../server/services/leaderboardAutomaticEnrollment.ts");
    const POLICY_SOURCE: &str = include_str!("../../../server/lib/leaderboardAutomaticPolicy.ts");
    const NOW: EnrollmentCleanupDateMilliseconds =
        EnrollmentCleanupDateMilliseconds::new(1_800_000_000_000).unwrap();
    const ID: &str = "123e4567-e89b-12d3-a456-426614174000";
    const ORACLE_BEGIN: &str = "native enrollment revocation oracle begin";
    const ORACLE_END: &str = "native enrollment revocation oracle end";
    const SUBJECT: &str = "auth0|subject";

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum FakeError {
        Serialization,
        Deadlock,
        Permanent,
        Rollback,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Begin,
        LockParentFlag,
        LockAutomaticFlag,
        ReadParentAllowlist(String),
        ReadAutomaticAllowlist(String),
        LockProfile(String),
        LockEnrollments(String, String, EnrollmentCleanupCandidateOrder),
        UpdateEnrollment(String, NativeEnrollmentRevocationChanges),
        UpdateGeneration(u64),
        Commit,
        Rollback,
    }

    struct FakeDatabase {
        calls: Vec<Call>,
        enrollment: Option<LockedNativeEnrollment>,
        generation: LockedNativePolicyGeneration,
        fail_phase: Option<NativeEnrollmentRevocationPhase>,
        failures_remaining: u8,
        failure: FakeError,
        aborts: usize,
        rollback_fails: bool,
    }

    impl FakeDatabase {
        /// Construct one active enrollment with generation eleven.
        fn active() -> Self {
            Self {
                calls: Vec::new(),
                enrollment: Some(LockedNativeEnrollment {
                    enrollment_id: String::from(ID),
                    revoked_at: None,
                }),
                generation: LockedNativePolicyGeneration::Safe(
                    NativePolicyGeneration::new(11).unwrap(),
                ),
                fail_phase: None,
                failures_remaining: 0,
                failure: FakeError::Permanent,
                aborts: 0,
                rollback_fails: false,
            }
        }

        /// Return the scripted phase error while its counter remains positive.
        fn fail(&mut self, phase: NativeEnrollmentRevocationPhase) -> Result<(), FakeError> {
            // consume one selected scripted failure
            if self.fail_phase == Some(phase) && self.failures_remaining != 0 {
                self.failures_remaining -= 1;
                return Err(self.failure);
            }
            Ok(())
        }
    }

    impl NativeEnrollmentRevocationDatabase for FakeDatabase {
        type Error = FakeError;

        /// Record one fresh transaction attempt.
        fn begin_policy_transaction(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Begin);
            self.fail(NativeEnrollmentRevocationPhase::BeginPolicyTransaction)
        }

        /// Record the first global feature lock.
        fn lock_parent_flag(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::LockParentFlag);
            self.fail(NativeEnrollmentRevocationPhase::LockParentFlag)
        }

        /// Record the second global feature lock and expose its generation.
        fn lock_automatic_flag(&mut self) -> Result<LockedNativePolicyGeneration, Self::Error> {
            self.calls.push(Call::LockAutomaticFlag);
            self.fail(NativeEnrollmentRevocationPhase::LockAutomaticFlag)?;
            Ok(self.generation)
        }

        /// Record subject-bound parent admission lookup.
        fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
            self.calls
                .push(Call::ReadParentAllowlist(String::from(subject)));
            self.fail(NativeEnrollmentRevocationPhase::ReadParentAllowlist)?;
            Ok(false)
        }

        /// Record subject-bound automatic admission lookup.
        fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
            self.calls
                .push(Call::ReadAutomaticAllowlist(String::from(subject)));
            self.fail(NativeEnrollmentRevocationPhase::ReadAutomaticAllowlist)?;
            Ok(false)
        }

        /// Record the optional subject profile lock.
        fn lock_profile(&mut self, subject: &str) -> Result<bool, Self::Error> {
            self.calls.push(Call::LockProfile(String::from(subject)));
            self.fail(NativeEnrollmentRevocationPhase::LockProfile)?;
            Ok(false)
        }

        /// Record the exact subject and enrollment filter with ascending order.
        fn lock_enrollments(
            &mut self,
            subject: &str,
            enrollment_id: &str,
            order: EnrollmentCleanupCandidateOrder,
        ) -> Result<Vec<LockedNativeEnrollment>, Self::Error> {
            self.calls.push(Call::LockEnrollments(
                String::from(subject),
                String::from(enrollment_id),
                order,
            ));
            self.fail(NativeEnrollmentRevocationPhase::LockEnrollments)?;
            Ok(self.enrollment.iter().cloned().collect())
        }

        /// Record the exact first-revocation field update.
        fn update_enrollment(
            &mut self,
            enrollment_id: &str,
            changes: NativeEnrollmentRevocationChanges,
        ) -> Result<(), Self::Error> {
            self.calls
                .push(Call::UpdateEnrollment(String::from(enrollment_id), changes));
            self.fail(NativeEnrollmentRevocationPhase::UpdateEnrollment)
        }

        /// Record the only generation advance.
        fn update_policy_generation(
            &mut self,
            generation: NativePolicyGeneration,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::UpdateGeneration(generation.get()));
            self.fail(NativeEnrollmentRevocationPhase::AdvancePolicyGeneration)
        }

        /// Record the single commit boundary.
        fn commit(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Commit);
            let result = self.fail(NativeEnrollmentRevocationPhase::Commit);
            // count the server-side transaction abort represented by any commit error
            if result.is_err() {
                self.aborts += 1;
            }
            result
        }

        /// Record rollback and optionally fail it.
        fn rollback(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Rollback);
            self.aborts += 1;
            // surface a scripted rollback failure after recording the attempt
            if self.rollback_fails {
                Err(FakeError::Rollback)
            } else {
                Ok(())
            }
        }

        /// Classify only the two exact PostgreSQL rollback states.
        fn is_retryable_transaction_error(error: &Self::Error) -> bool {
            matches!(error, FakeError::Serialization | FakeError::Deadlock)
        }
    }

    /// Return the exact successful call sequence for one active row.
    fn expected_active_attempt() -> Vec<Call> {
        vec![
            Call::Begin,
            Call::LockParentFlag,
            Call::LockAutomaticFlag,
            Call::ReadParentAllowlist(String::from(SUBJECT)),
            Call::ReadAutomaticAllowlist(String::from(SUBJECT)),
            Call::LockProfile(String::from(SUBJECT)),
            Call::LockEnrollments(
                String::from(SUBJECT),
                String::from(ID),
                EnrollmentCleanupCandidateOrder::EnrollmentIdAscending,
            ),
            Call::UpdateEnrollment(
                String::from(ID),
                NativeEnrollmentRevocationChanges {
                    detector_enabled: false,
                    health: NativeEnrollmentHealth::Disabled,
                    health_updated_at: NOW,
                    revoked_at: NOW,
                },
            ),
            Call::UpdateGeneration(12),
            Call::Commit,
        ]
    }

    /// Render only the ordered lock effects shared with the exact TypeScript oracle.
    fn oracle_lock_trace(database: &FakeDatabase) -> String {
        let mut locks = Vec::new();
        // retain only the six locks relevant to this bounded service operation
        for call in &database.calls {
            // project each database call into the source lock vocabulary
            let lock = match call {
                Call::LockParentFlag => Some("parent"),
                Call::LockAutomaticFlag => Some("automatic"),
                Call::ReadParentAllowlist(_) => Some("parent_allowlist"),
                Call::ReadAutomaticAllowlist(_) => Some("automatic_allowlist"),
                Call::LockProfile(_) => Some("profile"),
                Call::LockEnrollments(..) => Some("enrollment"),
                _ => None,
            };
            // append only a recognized lock phase
            if let Some(lock) = lock {
                locks.push(lock);
            }
        }
        locks.join(">")
    }

    /// Render one public result using the current TypeScript error literals.
    fn oracle_outcome_token(
        result: Result<
            CommittedNativeEnrollmentRevocation,
            NativeEnrollmentRevocationError<FakeError>,
        >,
    ) -> String {
        // project each typed result into the exact-source protocol
        match result {
            Ok(result) => format!(
                "result:{}:{}",
                result.revoked(),
                result.server_policy_generation()
            ),
            Err(NativeEnrollmentRevocationError::Rejected(rejection)) => {
                format!("error:{}:{}", rejection.code(), rejection.status())
            }
            Err(NativeEnrollmentRevocationError::InvalidPolicyGeneration) => {
                String::from("error:Invalid server policy generation")
            }
            Err(NativeEnrollmentRevocationError::PolicyGenerationExhausted) => {
                String::from("error:Server policy generation exhausted")
            }
            Err(NativeEnrollmentRevocationError::Driver {
                phase: NativeEnrollmentRevocationPhase::Commit,
                source: FakeError::Permanent,
                ..
            }) => String::from("error:unknown_commit"),
            Err(error) => panic!("unexpected oracle result: {error:?}"),
        }
    }

    /// Execute and summarize one connection-free synthetic transaction case.
    fn oracle_case(
        name: &str,
        enrollment_id: &str,
        configure: impl FnOnce(&mut FakeDatabase),
    ) -> String {
        let mut database = FakeDatabase::active();
        configure(&mut database);
        let result = revoke_native_enrollment(&mut database, SUBJECT, enrollment_id, NOW);
        let outcome = oracle_outcome_token(result);
        let attempts = database
            .calls
            .iter()
            .filter(|call| **call == Call::Begin)
            .count();
        let enrollment_updates = database
            .calls
            .iter()
            .filter(|call| matches!(call, Call::UpdateEnrollment(..)))
            .count();
        let generation_updates = database
            .calls
            .iter()
            .filter(|call| matches!(call, Call::UpdateGeneration(_)))
            .count();
        format!(
            "{name}={outcome};attempts:{attempts};locks:{};enrollment_updates:{enrollment_updates};generation_updates:{generation_updates};aborts:{}",
            oracle_lock_trace(&database),
            database.aborts
        )
    }

    /// Build every exact-source cross-language service and retry observation.
    fn oracle_vector_lines() -> Vec<String> {
        vec![
            oracle_case("invalid", "not-a-uuid", |_| {}),
            oracle_case("active", ID, |_| {}),
            oracle_case("already", ID, |database| {
                database.enrollment.as_mut().unwrap().revoked_at = Some(NOW);
            }),
            oracle_case("missing-invalid-generation", ID, |database| {
                database.enrollment = None;
                database.generation = LockedNativePolicyGeneration::Invalid;
            }),
            oracle_case("active-invalid-generation", ID, |database| {
                database.generation = LockedNativePolicyGeneration::Invalid;
            }),
            oracle_case("already-invalid-generation", ID, |database| {
                database.enrollment.as_mut().unwrap().revoked_at = Some(NOW);
                database.generation = LockedNativePolicyGeneration::Invalid;
            }),
            oracle_case("active-max-generation", ID, |database| {
                database.generation = LockedNativePolicyGeneration::Safe(
                    NativePolicyGeneration::new(JAVASCRIPT_MAX_SAFE_INTEGER).unwrap(),
                );
            }),
            oracle_case("callback-40001", ID, |database| {
                database.fail_phase = Some(NativeEnrollmentRevocationPhase::LockProfile);
                database.failures_remaining = 1;
                database.failure = FakeError::Serialization;
            }),
            oracle_case("callback-40P01", ID, |database| {
                database.fail_phase = Some(NativeEnrollmentRevocationPhase::LockProfile);
                database.failures_remaining = 1;
                database.failure = FakeError::Deadlock;
            }),
            oracle_case("commit-40001", ID, |database| {
                database.fail_phase = Some(NativeEnrollmentRevocationPhase::Commit);
                database.failures_remaining = 1;
                database.failure = FakeError::Serialization;
            }),
            oracle_case("commit-unknown", ID, |database| {
                database.fail_phase = Some(NativeEnrollmentRevocationPhase::Commit);
                database.failures_remaining = 1;
                database.failure = FakeError::Permanent;
            }),
        ]
    }

    /// Reject malformed UUID variants before any transaction effect.
    #[test]
    fn uuid_contract_matches_current_service_pattern() {
        // reject each malformed version, variant, wrapper and hyphen shape
        for invalid in [
            "123e4567-e89b-02d3-a456-426614174000",
            "123e4567-e89b-12d3-7456-426614174000",
            "{123e4567-e89b-12d3-a456-426614174000}",
            "123e4567e89b12d3a456426614174000",
        ] {
            let mut database = FakeDatabase::active();
            let error = revoke_native_enrollment(&mut database, SUBJECT, invalid, NOW);
            assert_eq!(
                error,
                Err(NativeEnrollmentRevocationError::Rejected(
                    NativeEnrollmentRevocationRejection::InvalidEnrollmentRequest
                ))
            );
            assert!(database.calls.is_empty());
        }
        assert!(NativeEnrollmentId::parse(ID).is_some());
        assert!(NativeEnrollmentId::parse("123E4567-E89B-12D3-A456-426614174000").is_some());
        assert_eq!(
            NativeEnrollmentRevocationRejection::InvalidEnrollmentRequest.code(),
            "invalid_enrollment_request"
        );
        assert_eq!(
            NativeEnrollmentRevocationRejection::InvalidEnrollmentRequest.status(),
            400
        );
        assert!(ENROLLMENT_SOURCE.contains("const UUID_PATTERN ="));
        assert!(ENROLLMENT_SOURCE.contains("if (!isUuid(enrollmentId))"));
    }

    /// Commit the exact four field changes and one generation advance.
    #[test]
    fn active_enrollment_revokes_once_in_global_lock_order() {
        let mut database = FakeDatabase::active();
        let result = revoke_native_enrollment(&mut database, SUBJECT, ID, NOW).unwrap();
        assert!(result.revoked());
        assert_eq!(result.server_policy_generation(), 12);
        assert_eq!(database.calls, expected_active_attempt());
        assert!(POLICY_SOURCE.contains("/** locks policy state in the one global order */"));
        assert!(ENROLLMENT_SOURCE.contains("detectorEnabled: false"));
        assert!(ENROLLMENT_SOURCE.contains("health: \"disabled\""));
        assert!(ENROLLMENT_SOURCE.contains("healthUpdatedAt: now"));
        assert!(ENROLLMENT_SOURCE.contains("revokedAt: now"));
    }

    /// Preserve an already-revoked row without another update or generation advance.
    #[test]
    fn already_revoked_path_is_idempotent() {
        let mut database = FakeDatabase::active();
        database.enrollment.as_mut().unwrap().revoked_at = Some(NOW);
        let result = revoke_native_enrollment(&mut database, SUBJECT, ID, NOW).unwrap();
        assert!(!result.revoked());
        assert_eq!(result.server_policy_generation(), 11);
        assert_eq!(database.calls.last(), Some(&Call::Commit));
        assert!(
            !database
                .calls
                .iter()
                .any(|call| matches!(call, Call::UpdateEnrollment(..) | Call::UpdateGeneration(_)))
        );
    }

    /// Roll back a missing owned enrollment and return the fixed 404 rejection.
    #[test]
    fn missing_subject_owned_enrollment_rolls_back() {
        let mut database = FakeDatabase::active();
        database.enrollment = None;
        assert_eq!(
            revoke_native_enrollment(&mut database, SUBJECT, ID, NOW),
            Err(NativeEnrollmentRevocationError::Rejected(
                NativeEnrollmentRevocationRejection::EnrollmentNotFound
            ))
        );
        assert_eq!(database.calls.last(), Some(&Call::Rollback));
        assert!(!database.calls.contains(&Call::Commit));
        assert_eq!(
            NativeEnrollmentRevocationRejection::EnrollmentNotFound.code(),
            "enrollment_not_found"
        );
        assert_eq!(
            NativeEnrollmentRevocationRejection::EnrollmentNotFound.status(),
            404
        );
    }

    /// Retry both recognized PostgreSQL rollback states after successful rollback.
    #[test]
    fn known_sqlstate_callback_failures_retry_complete_lock_order() {
        // exercise both exact PostgreSQL transaction rollback states
        for failure in [FakeError::Serialization, FakeError::Deadlock] {
            let mut database = FakeDatabase::active();
            database.fail_phase = Some(NativeEnrollmentRevocationPhase::LockProfile);
            database.failures_remaining = 1;
            database.failure = failure;
            let result = revoke_native_enrollment(&mut database, SUBJECT, ID, NOW).unwrap();
            assert!(result.revoked());
            assert_eq!(
                database
                    .calls
                    .iter()
                    .filter(|call| **call == Call::Begin)
                    .count(),
                2
            );
            assert_eq!(
                database
                    .calls
                    .iter()
                    .filter(|call| **call == Call::Rollback)
                    .count(),
                1
            );
            assert_eq!(
                database
                    .calls
                    .iter()
                    .filter(|call| matches!(call, Call::UpdateGeneration(_)))
                    .count(),
                1
            );
        }
        assert!(POLICY_SOURCE.contains("value === \"40001\" || value === \"40P01\""));
    }

    /// Stop after the shared fixed transaction-attempt bound is exhausted.
    #[test]
    fn retryable_callback_failure_stops_after_three_rolled_back_attempts() {
        let mut database = FakeDatabase::active();
        database.fail_phase = Some(NativeEnrollmentRevocationPhase::LockProfile);
        database.failures_remaining = AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS;
        database.failure = FakeError::Serialization;
        assert_eq!(
            revoke_native_enrollment(&mut database, SUBJECT, ID, NOW),
            Err(NativeEnrollmentRevocationError::Driver {
                attempt: AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS,
                phase: NativeEnrollmentRevocationPhase::LockProfile,
                source: FakeError::Serialization,
            })
        );
        assert_eq!(
            database
                .calls
                .iter()
                .filter(|call| **call == Call::Begin)
                .count(),
            usize::from(AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS)
        );
        assert_eq!(
            database
                .calls
                .iter()
                .filter(|call| **call == Call::Rollback)
                .count(),
            usize::from(AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS)
        );
        assert!(!database.calls.contains(&Call::Commit));
    }

    /// Do not retry permanent callback failures even after successful rollback.
    #[test]
    fn permanent_callback_failure_rolls_back_once() {
        let mut database = FakeDatabase::active();
        database.fail_phase = Some(NativeEnrollmentRevocationPhase::LockProfile);
        database.failures_remaining = 1;
        assert_eq!(
            revoke_native_enrollment(&mut database, SUBJECT, ID, NOW),
            Err(NativeEnrollmentRevocationError::Driver {
                attempt: 1,
                phase: NativeEnrollmentRevocationPhase::LockProfile,
                source: FakeError::Permanent,
            })
        );
        assert_eq!(database.calls.last(), Some(&Call::Rollback));
    }

    /// Retry a commit error only when PostgreSQL proves transaction rollback.
    #[test]
    fn known_sqlstate_commit_rollback_retries_without_client_rollback() {
        let mut database = FakeDatabase::active();
        database.fail_phase = Some(NativeEnrollmentRevocationPhase::Commit);
        database.failures_remaining = 1;
        database.failure = FakeError::Serialization;
        let result = revoke_native_enrollment(&mut database, SUBJECT, ID, NOW).unwrap();
        assert!(result.revoked());
        assert_eq!(result.server_policy_generation(), 12);
        assert_eq!(
            database
                .calls
                .iter()
                .filter(|call| **call == Call::Begin)
                .count(),
            2
        );
        assert!(!database.calls.contains(&Call::Rollback));
    }

    /// Never replay an unknown commit outcome or attempt a client rollback.
    #[test]
    fn unknown_commit_failure_never_retries_or_rolls_back() {
        let mut database = FakeDatabase::active();
        database.fail_phase = Some(NativeEnrollmentRevocationPhase::Commit);
        database.failures_remaining = 1;
        database.failure = FakeError::Permanent;
        assert_eq!(
            revoke_native_enrollment(&mut database, SUBJECT, ID, NOW),
            Err(NativeEnrollmentRevocationError::Driver {
                attempt: 1,
                phase: NativeEnrollmentRevocationPhase::Commit,
                source: FakeError::Permanent,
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

    /// Stop retry when rollback itself cannot prove transaction closure.
    #[test]
    fn rollback_failure_never_retries() {
        let mut database = FakeDatabase::active();
        database.fail_phase = Some(NativeEnrollmentRevocationPhase::LockProfile);
        database.failures_remaining = 1;
        database.failure = FakeError::Deadlock;
        database.rollback_fails = true;
        assert_eq!(
            revoke_native_enrollment(&mut database, SUBJECT, ID, NOW),
            Err(NativeEnrollmentRevocationError::Rollback {
                attempt: 1,
                phase: NativeEnrollmentRevocationPhase::LockProfile,
                source: Some(FakeError::Deadlock),
                rollback: FakeError::Rollback,
            })
        );
        assert_eq!(database.calls.last(), Some(&Call::Rollback));
    }

    /// Roll back the enrollment update when policy generation is exhausted.
    #[test]
    fn generation_exhaustion_cannot_commit_partial_revocation() {
        let mut database = FakeDatabase::active();
        database.generation = LockedNativePolicyGeneration::Safe(
            NativePolicyGeneration::new(JAVASCRIPT_MAX_SAFE_INTEGER).unwrap(),
        );
        assert_eq!(
            revoke_native_enrollment(&mut database, SUBJECT, ID, NOW),
            Err(NativeEnrollmentRevocationError::PolicyGenerationExhausted)
        );
        assert!(
            database
                .calls
                .iter()
                .any(|call| matches!(call, Call::UpdateEnrollment(..)))
        );
        assert!(
            !database
                .calls
                .iter()
                .any(|call| matches!(call, Call::UpdateGeneration(_)))
        );
        assert_eq!(database.calls.last(), Some(&Call::Rollback));
    }

    /// Reject an invalid generation only after enrollment ownership is established.
    #[test]
    fn invalid_generation_is_deferred_past_ownership_and_first_update() {
        let mut missing = FakeDatabase::active();
        missing.enrollment = None;
        missing.generation = LockedNativePolicyGeneration::Invalid;
        assert_eq!(
            revoke_native_enrollment(&mut missing, SUBJECT, ID, NOW),
            Err(NativeEnrollmentRevocationError::Rejected(
                NativeEnrollmentRevocationRejection::EnrollmentNotFound
            ))
        );

        let mut active = FakeDatabase::active();
        active.generation = LockedNativePolicyGeneration::Invalid;
        assert_eq!(
            revoke_native_enrollment(&mut active, SUBJECT, ID, NOW),
            Err(NativeEnrollmentRevocationError::InvalidPolicyGeneration)
        );
        assert!(
            active
                .calls
                .iter()
                .any(|call| matches!(call, Call::UpdateEnrollment(..)))
        );
        assert_eq!(active.calls.last(), Some(&Call::Rollback));

        let mut revoked = FakeDatabase::active();
        revoked.enrollment.as_mut().unwrap().revoked_at = Some(NOW);
        revoked.generation = LockedNativePolicyGeneration::Invalid;
        assert_eq!(
            revoke_native_enrollment(&mut revoked, SUBJECT, ID, NOW),
            Err(NativeEnrollmentRevocationError::InvalidPolicyGeneration)
        );
        assert!(
            !revoked
                .calls
                .iter()
                .any(|call| matches!(call, Call::UpdateEnrollment(..)))
        );
        assert_eq!(revoked.calls.last(), Some(&Call::Rollback));
    }

    /// Emit deterministic fixtures only for the closed exact-source checker.
    #[test]
    fn closed_oracle_vectors() {
        let lines = oracle_vector_lines();
        assert_eq!(lines.len(), 11);
        // ordinary unit tests validate construction without emitting protocol output
        if std::env::var_os("NATIVE_ENROLLMENT_REVOCATION_EMIT_ORACLE").is_none() {
            return;
        }
        println!("\n{ORACLE_BEGIN}");
        // print every cross-language observation in stable case order
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}
