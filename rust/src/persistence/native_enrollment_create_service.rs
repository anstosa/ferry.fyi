//! Managed transaction adapter for authenticated native enrollment creation.

extern crate alloc;

use alloc::{string::String, vec::Vec};

use crate::contract::generated_native_checkin_policy::{
    AutomaticCheckinSchemaVersion, AutomaticEnrollmentCredentialV1, AutomaticNativeEndpointUrlsV1,
};

use super::{
    automatic_enrollment_cleanup::{
        EnrollmentCleanupCandidateOrder, EnrollmentCleanupDateMilliseconds as Time,
    },
    native_enrollment_create::{
        IssuedNativeEnrollmentCredential, LockedNativeEnrollmentCreatePolicy,
        LockedNativeEnrollmentCreateRow, LockedNativeEnrollmentCreateTransaction,
        NativeEnrollmentCreateError, NativeEnrollmentCreateFlag, NativeEnrollmentCreateInput,
        NativeEnrollmentCreateNonceHash, NativeEnrollmentCreateProfile,
        NativeEnrollmentCreateReadiness, NativeEnrollmentCreateRecord,
        NativeEnrollmentCreateRejection, NativeEnrollmentCredentialIssueError,
        PendingNativeEnrollmentCreate, PreparedNativeEnrollmentCreate,
        create_locked_native_enrollment, prepare_native_enrollment_create,
    },
    native_enrollment_revocation::{
        LockedNativePolicyGeneration, NativeEnrollmentRevocationChanges, NativePolicyGeneration,
    },
    native_subject_policy_transaction::{
        ManagedNativePolicyError, NativeManagedPolicyDatabase, NativePolicyFlagFacts,
        NativePolicyProfileFacts, NativeSubjectEnrollmentIdentity, NativeSubjectPolicyLockError,
        NativeSubjectPolicyPhase, run_managed_native_policy,
    },
};

/// One validated, privacy-minimal row from the ordered subject enrollment lock.
pub struct NativeEnrollmentCreateServiceRow {
    enrollment_id: String,
    installation_nonce_hash: NativeEnrollmentCreateNonceHash,
    revoked_at: Option<Time>,
    subject: String,
}

impl NativeEnrollmentCreateServiceRow {
    /// Validate persistence text before it can become locked policy evidence.
    pub fn new(
        enrollment_id: String,
        installation_nonce_hash: String,
        revoked_at: Option<Time>,
        subject: String,
    ) -> Option<Self> {
        let installation_nonce_hash =
            NativeEnrollmentCreateNonceHash::parse(installation_nonce_hash)?;
        LockedNativeEnrollmentCreateRow::new(
            enrollment_id.clone(),
            installation_nonce_hash.clone(),
            revoked_at,
            subject.clone(),
        )?;
        Some(Self {
            enrollment_id,
            installation_nonce_hash,
            revoked_at,
            subject,
        })
    }

    /// Move validated persistence evidence into the source-only transition.
    fn into_locked(self) -> LockedNativeEnrollmentCreateRow {
        LockedNativeEnrollmentCreateRow::new(
            self.enrollment_id,
            self.installation_nonce_hash,
            self.revoked_at,
            self.subject,
        )
        .expect("the service row constructor preserves locked-row invariants")
    }
}

impl NativeSubjectEnrollmentIdentity for NativeEnrollmentCreateServiceRow {
    /// Bind the row to the authenticated subject used for every lock.
    fn subject(&self) -> &str {
        &self.subject
    }

    /// Return the canonical opaque enrollment identity.
    fn enrollment_id(&self) -> &str {
        &self.enrollment_id
    }
}

/// Database effects approved for one managed enrollment-creation attempt.
pub trait NativeEnrollmentCreateServiceDatabase: NativeManagedPolicyDatabase {
    /// Ensure the parent feature row exists and take the first global lock.
    fn lock_create_parent_flag(&mut self) -> Result<NativePolicyFlagFacts, Self::Error>;

    /// Ensure and lock the automatic feature plus its current generation.
    fn lock_create_automatic_flag(
        &mut self,
    ) -> Result<(NativePolicyFlagFacts, LockedNativePolicyGeneration), Self::Error>;

    /// Read exact parent-feature allowlist membership under both global locks.
    fn read_create_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// Read exact automatic-feature allowlist membership after the parent lookup.
    fn read_create_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// Create when absent and lock the authenticated subject's profile row.
    fn lock_or_create_profile(
        &mut self,
        subject: &str,
    ) -> Result<Option<NativePolicyProfileFacts>, Self::Error>;

    /// Lock every enrollment owned by the subject in canonical identity order.
    fn lock_create_enrollments(
        &mut self,
        subject: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<NativeEnrollmentCreateServiceRow>, Self::Error>;

    /// Revoke one exact row already held by the subject enrollment lock.
    fn revoke_create_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error>;

    /// Insert the privacy-minimal enrollment row without receiving the bearer.
    fn insert_create_enrollment(
        &mut self,
        record: NativeEnrollmentCreateRecord<'_>,
    ) -> Result<String, Self::Error>;

    /// Persist the one next generation inside the current managed attempt.
    fn advance_create_generation(
        &mut self,
        generation: NativePolicyGeneration,
    ) -> Result<(), Self::Error>;
}

/// Credential issuance approved only after locked policy and replacement checks.
pub trait NativeEnrollmentCreateServiceIssuer {
    type Error;

    /// Issue a bearer plus persistence digest without retaining either in diagnostics.
    fn issue_create_credential(
        &mut self,
    ) -> Result<IssuedNativeEnrollmentCredential, NativeEnrollmentCredentialIssueError<Self::Error>>;
}

/// Distinguish persistence failures from credential-provider failures.
#[derive(Debug)]
pub enum NativeEnrollmentCreateServiceDriverError<D, I> {
    Database(D),
    Issuer(I),
}

/// Attempt-local failures that require rollback before any response is returned.
#[derive(Debug)]
pub enum NativeEnrollmentCreateServiceCallbackError<D, I> {
    Lock(NativeSubjectPolicyLockError<D>),
    Transition(NativeEnrollmentCreateError<NativeEnrollmentCreateServiceDriverError<D, I>>),
}

/// Preserve whether creation failed before begin or during a managed attempt.
#[derive(Debug)]
pub enum NativeEnrollmentCreateServiceError<D, I> {
    Preparation(NativeEnrollmentCreateRejection),
    Managed(ManagedNativePolicyError<D, NativeEnrollmentCreateServiceCallbackError<D, I>>),
}

/// Prepare before begin, retry under fresh locks, and assemble wire data after commit.
pub fn create_managed_native_enrollment<R, D, I>(
    readiness: &mut R,
    database: &mut D,
    issuer: &mut I,
    subject: &str,
    input: NativeEnrollmentCreateInput,
    now: Time,
    urls: AutomaticNativeEndpointUrlsV1,
) -> Result<AutomaticEnrollmentCredentialV1, NativeEnrollmentCreateServiceError<D::Error, I::Error>>
where
    R: NativeEnrollmentCreateReadiness,
    D: NativeEnrollmentCreateServiceDatabase,
    I: NativeEnrollmentCreateServiceIssuer,
{
    let prepared = prepare_native_enrollment_create(readiness, input, now)
        .map_err(NativeEnrollmentCreateServiceError::Preparation)?;
    let pending = run_managed_native_policy(
        database,
        |database| create_attempt(database, issuer, subject, &prepared),
        callback_database_driver_error,
    )
    .map_err(NativeEnrollmentCreateServiceError::Managed)?;
    let committed = pending.into_committed();
    Ok(AutomaticEnrollmentCredentialV1 {
        bearer_token: committed.bearer_token().into(),
        enrollment_id: committed.enrollment_id().into(),
        expires_at_ms: committed.expires_at().get() as f64,
        rotate_after_ms: committed.rotate_after().get() as f64,
        schema_version: AutomaticCheckinSchemaVersion,
        scopes: committed.scopes().to_vec(),
        server_policy_generation: committed.server_policy_generation() as f64,
        urls,
    })
}

/// Lock one complete subject snapshot and run the source-only transition.
fn create_attempt<D, I>(
    database: &mut D,
    issuer: &mut I,
    subject: &str,
    prepared: &PreparedNativeEnrollmentCreate,
) -> Result<
    PendingNativeEnrollmentCreate,
    NativeEnrollmentCreateServiceCallbackError<D::Error, I::Error>,
>
where
    D: NativeEnrollmentCreateServiceDatabase,
    I: NativeEnrollmentCreateServiceIssuer,
{
    use NativeSubjectPolicyPhase as Phase;

    let parent = database
        .lock_create_parent_flag()
        .map_err(|error| lock_error(Phase::Parent, error))?;
    let (automatic, generation) = database
        .lock_create_automatic_flag()
        .map_err(|error| lock_error(Phase::Automatic, error))?;
    let parent_allowlisted = database
        .read_create_parent_allowlist(subject)
        .map_err(|error| lock_error(Phase::ParentAllowlist, error))?;
    let automatic_allowlisted = database
        .read_create_automatic_allowlist(subject)
        .map_err(|error| lock_error(Phase::AutomaticAllowlist, error))?;
    let profile = database
        .lock_or_create_profile(subject)
        .map_err(|error| lock_error(Phase::Profile, error))?;
    let enrollments = database
        .lock_create_enrollments(
            subject,
            EnrollmentCleanupCandidateOrder::EnrollmentIdAscending,
        )
        .map_err(|error| lock_error(Phase::Enrollment, error))?
        .into_iter()
        .map(NativeEnrollmentCreateServiceRow::into_locked)
        .collect();
    let policy = LockedNativeEnrollmentCreatePolicy {
        automatic: create_flag(automatic, automatic_allowlisted),
        enrollments,
        generation,
        parent: create_flag(parent, parent_allowlisted),
        profile: profile.map(|profile| NativeEnrollmentCreateProfile {
            opted_out: profile.opted_out,
        }),
    };
    let mut transaction = CreateTransaction {
        database,
        issuer,
        subject,
    };
    create_locked_native_enrollment(&mut transaction, subject, prepared, policy)
        .map_err(NativeEnrollmentCreateServiceCallbackError::Transition)
}

/// Pair one source lock phase with its database driver error.
fn lock_error<D, I>(
    phase: NativeSubjectPolicyPhase,
    error: D,
) -> NativeEnrollmentCreateServiceCallbackError<D, I> {
    NativeEnrollmentCreateServiceCallbackError::Lock(NativeSubjectPolicyLockError(phase, error))
}

/// Add the subject's allowlist membership to one locked feature flag.
const fn create_flag(
    facts: NativePolicyFlagFacts,
    allowlisted: bool,
) -> NativeEnrollmentCreateFlag {
    NativeEnrollmentCreateFlag {
        allowlisted,
        enabled: facts.enabled,
        kill_switch: facts.kill_switch,
    }
}

/// Return only database errors eligible for the canonical rollback retry policy.
fn callback_database_driver_error<D, I>(
    error: &NativeEnrollmentCreateServiceCallbackError<D, I>,
) -> Option<&D> {
    match error {
        NativeEnrollmentCreateServiceCallbackError::Lock(NativeSubjectPolicyLockError(
            _,
            source,
        )) => Some(source),
        NativeEnrollmentCreateServiceCallbackError::Transition(
            NativeEnrollmentCreateError::Driver {
                source: NativeEnrollmentCreateServiceDriverError::Database(source),
                ..
            },
        ) => Some(source),
        _ => None,
    }
}

/// Bind the abstract database and issuer ports to one locked callback.
struct CreateTransaction<'a, D, I> {
    database: &'a mut D,
    issuer: &'a mut I,
    subject: &'a str,
}

impl<D, I> LockedNativeEnrollmentCreateTransaction for CreateTransaction<'_, D, I>
where
    D: NativeEnrollmentCreateServiceDatabase,
    I: NativeEnrollmentCreateServiceIssuer,
{
    type Error = NativeEnrollmentCreateServiceDriverError<D::Error, I::Error>;

    /// Revoke only an exact row from the held subject enrollment set.
    fn revoke_enrollment(
        &mut self,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        self.database
            .revoke_create_enrollment(self.subject, enrollment_id, changes)
            .map_err(NativeEnrollmentCreateServiceDriverError::Database)
    }

    /// Delegate credential creation only after the source transition admits issuance.
    fn issue_credential(
        &mut self,
    ) -> Result<IssuedNativeEnrollmentCredential, NativeEnrollmentCredentialIssueError<Self::Error>>
    {
        self.issuer
            .issue_create_credential()
            .map_err(|error| match error {
                NativeEnrollmentCredentialIssueError::ConfigurationUnavailable => {
                    NativeEnrollmentCredentialIssueError::ConfigurationUnavailable
                }
                NativeEnrollmentCredentialIssueError::Driver(source) => {
                    NativeEnrollmentCredentialIssueError::Driver(
                        NativeEnrollmentCreateServiceDriverError::Issuer(source),
                    )
                }
            })
    }

    /// Insert the exact privacy-minimal row without forwarding the bearer.
    fn create_enrollment(
        &mut self,
        record: NativeEnrollmentCreateRecord<'_>,
    ) -> Result<String, Self::Error> {
        self.database
            .insert_create_enrollment(record)
            .map_err(NativeEnrollmentCreateServiceDriverError::Database)
    }

    /// Advance generation within the same database transaction.
    fn advance_policy_generation(
        &mut self,
        next: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        self.database
            .advance_create_generation(next)
            .map_err(NativeEnrollmentCreateServiceDriverError::Database)
    }
}

#[cfg(test)]
#[path = "native_enrollment_create_service_tests.rs"]
pub(crate) mod tests;
