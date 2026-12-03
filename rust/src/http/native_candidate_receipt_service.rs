//! Own receipt replay, transitions and proof admission inside one policy transaction.

use super::{
    native_access::{
        AuthorizedNativeAccess, NativeAccessOperation, candidate::NativeCandidateHandlerResponse,
    },
    native_candidate_receipt_identity::{
        CandidateKeyPepper, CandidateReceiptIdentityProvider,
        derive_native_candidate_receipt_identity_v1,
    },
    native_candidate_response::{
        NativeCandidateDisposition as Disposition, NativeResponseField, NativeResponseString,
        NativeResponseValue,
    },
    native_candidate_semantics::NativeCheckinCandidate,
    native_candidate_service_admission::{
        NativeCandidateServiceAdmission, NativeCandidateServiceEnrollment,
        NativeCandidateServiceFlag, NativeCandidateServicePolicy, NativeCandidateServiceProfile,
        NativeCandidateWriteScope, evaluate_native_candidate_service_admission,
    },
};
use crate::{
    native_checkin_policy::{
        AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS, AUTOMATIC_CHECKIN_SCHEMA_VERSION,
        AUTOMATIC_RECEIPT_FUTURE_TOLERANCE_MS, AUTOMATIC_RECEIPT_PROVISIONAL_CLOCK_MS,
        AUTOMATIC_RECEIPT_PROVISIONAL_TRANSPORT_MS, AutomaticCheckinOutcome as Outcome,
    },
    persistence::{
        automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds as Time,
        native_candidate_receipt_sql::{
            NativeCandidateReceiptAttemptCount, NativeCandidateReceiptCheckinId,
            NativeCandidateReceiptDigest, NativeCandidateReceiptId, NativeCandidateReceiptSqlPlan,
            NativeCandidateReceiptState, NativeCandidateReceiptTransition as SqlTransition,
            persist_candidate_receipt_plan,
        },
        native_enrollment_expiry::{EnrollmentExpiryObservationError, LockedEnrollmentExpiry},
        native_enrollment_revocation::{
            LockedNativePolicyGeneration, NativeEnrollmentHealth,
            NativeEnrollmentRevocationChanges, NativePolicyGeneration,
        },
        native_enrollment_sql::{NativeEnrollmentModelClock, NativeEnrollmentSqlUuid},
        native_subject_policy_transaction::{
            LockedNativeSubjectPolicy, NativeSubjectEnrollmentIdentity,
            NativeSubjectPolicyDatabase, NativeSubjectPolicyLockError, expiry_driver_error,
            lock_native_subject_policy, observe_subject_policy_expiry, run_managed_native_policy,
        },
    },
};

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Read only the receipt facts used to replay or transition a locked candidate.
pub struct LockedNativeCandidateReceipt {
    pub id: NativeCandidateReceiptId,
    pub enrollment_id: String,
    pub candidate_key: String,
    pub payload_digest: String,
    pub attempt_count: i64,
    pub state: NativeCandidateReceiptState,
    pub outcome: Outcome,
    pub response_generation: LockedNativePolicyGeneration,
}

/// Carry the exact row identity for the one persistence statement.
pub struct NativeCandidateReceiptAddress<'a> {
    pub id: NativeCandidateReceiptId,
    pub enrollment_id: &'a str,
    pub candidate_key: &'a str,
    pub payload_digest: &'a str,
}

/// Hold only enrollment facts needed for ordered admission and expiry.
pub struct LockedCandidateEnrollment {
    pub subject: String,
    pub enrollment_id: String,
    pub detector_enabled: bool,
    pub health_is_healthy: bool,
    pub revoked_at: Option<Time>,
    pub token_expires_at: Time,
    pub expiry_observed_at: Option<Time>,
}

impl NativeSubjectEnrollmentIdentity for LockedCandidateEnrollment {
    /// Bind receipt actions to the original verified subject.
    fn subject(&self) -> &str {
        &self.subject
    }

    /// Bind the persisted candidate state to the original verified enrollment.
    fn enrollment_id(&self) -> &str {
        &self.enrollment_id
    }
}

/// Carry the initial immutable identity and timestamp values, never the candidate body.
pub struct InitialNativeCandidateReceipt<'a> {
    pub enrollment_id: &'a str,
    pub candidate_key: &'a str,
    pub payload_digest: &'a str,
    pub expires_at: Time,
}

/// Write exactly one receipt decision after any proof and enrollment effects.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeCandidateReceiptTransition {
    pub attempt_count: i64,
    pub checkin_id: Option<u64>,
    pub outcome: Outcome,
    pub response_generation: Option<NativePolicyGeneration>,
    pub state: NativeCandidateReceiptState,
}

impl NativeCandidateReceiptTransition {
    /// Build the store's narrower PostgreSQL bind contract without losing request identity.
    pub fn postgres_plan<'a>(
        self,
        address: NativeCandidateReceiptAddress<'a>,
        model_clock: NativeEnrollmentModelClock,
    ) -> Option<NativeCandidateReceiptSqlPlan<'a, 10>> {
        let attempt_count =
            NativeCandidateReceiptAttemptCount::new(i32::try_from(self.attempt_count).ok()?)?;
        // refuse inconsistent unbound write fields rather than dropping them implicitly
        match self.state {
            NativeCandidateReceiptState::Retryable
                if self.checkin_id.is_some() || self.response_generation.is_some() =>
            {
                return None;
            }
            NativeCandidateReceiptState::FinalRejected if self.checkin_id.is_some() => return None,
            NativeCandidateReceiptState::FinalCredited if self.outcome != Outcome::Credited => {
                return None;
            }
            _ => {}
        }
        // PostgreSQL's INTEGER domain is checked only at the actual persistence boundary
        let transition = match self.state {
            NativeCandidateReceiptState::Retryable => SqlTransition::retryable(self.outcome)?,
            NativeCandidateReceiptState::FinalRejected => {
                SqlTransition::final_rejected(self.outcome, self.response_generation?)?
            }
            NativeCandidateReceiptState::FinalCredited => SqlTransition::final_credited(
                NativeCandidateReceiptCheckinId::new(i32::try_from(self.checkin_id?).ok()?)?,
                self.response_generation?,
            ),
        };
        Some(persist_candidate_receipt_plan(
            attempt_count,
            transition,
            model_clock,
            address.id,
            NativeEnrollmentSqlUuid::parse(address.enrollment_id)?,
            NativeCandidateReceiptDigest::parse(address.candidate_key)?,
            NativeCandidateReceiptDigest::parse(address.payload_digest)?,
        ))
    }
}

/// Treat injected proof fields as untrusted until checked against their disposition.
#[derive(Clone, Copy, Debug)]
pub struct NativeCandidateProofResult {
    pub credited: bool,
    pub disposition: Disposition,
    pub outcome: Outcome,
    pub checkin_id: Option<f64>,
    pub retry_after_seconds: Option<f64>,
}

/// Pass the addressed and already locked candidate context to the proof evaluator.
pub struct NativeCandidateProofInput<'a, 'b> {
    pub candidate: &'a NativeCheckinCandidate<'b>,
    pub subject: &'a str,
    pub enrollment_id: &'a str,
    pub db_now: Time,
}

/// Extend the exact subject transaction only with candidate-specific effects.
pub trait NativeCandidateReceiptDatabase:
    NativeSubjectPolicyDatabase<Enrollment = LockedCandidateEnrollment>
{
    /// Lock the exact scoped receipt in ascending durable-id order, if present.
    fn lock_receipt(
        &mut self,
        enrollment_id: &str,
        candidate_key: &str,
    ) -> Result<Option<LockedNativeCandidateReceipt>, Self::Error>;

    /// Read the transaction-stable PostgreSQL clock from the existing connection.
    fn database_now(&mut self) -> Result<Time, Self::Error>;

    /// Apply exact conflict revocation to a still-active locked enrollment.
    fn revoke_conflict(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error>;

    /// Insert the fixed minimal retryable receipt and retain its lock for later proof.
    fn insert_retryable(
        &mut self,
        input: InitialNativeCandidateReceipt<'_>,
    ) -> Result<NativeCandidateReceiptId, Self::Error>;

    /// Create/lock only the terminal presence after the receipt is held.
    fn lock_terminal_presence(
        &mut self,
        subject: &str,
        terminal_id: &str,
    ) -> Result<(), Self::Error>;

    /// Evaluate the configured proof inside these exact transaction locks.
    fn evaluate_proof(
        &mut self,
        input: NativeCandidateProofInput<'_, '_>,
    ) -> Result<NativeCandidateProofResult, Self::Error>;

    /// Observe the latest automatic flag generation already held by this transaction.
    fn current_policy_generation(&self) -> LockedNativePolicyGeneration;

    /// Persist exactly one locked receipt row or fail without releasing a response.
    fn persist_transition(
        &mut self,
        address: NativeCandidateReceiptAddress<'_>,
        transition: NativeCandidateReceiptTransition,
    ) -> Result<(), Self::Error>;
}

/// Store one resolved, safe receipt and future acceptance policy.
#[derive(Clone, Copy)]
pub struct NativeCandidateReceiptPolicy {
    future_tolerance_ms: u64,
    receipt_retention_ms: u64,
}

impl NativeCandidateReceiptPolicy {
    /// Resolve the current immutable defaults emitted from the TypeScript service.
    pub fn current() -> Option<Self> {
        Self::new(
            AUTOMATIC_RECEIPT_FUTURE_TOLERANCE_MS,
            AUTOMATIC_RECEIPT_PROVISIONAL_TRANSPORT_MS,
            AUTOMATIC_RECEIPT_PROVISIONAL_CLOCK_MS,
        )
    }

    /// Match exact nonnegative safe input durations and the canonical retention sum.
    pub fn new(future_ms: u64, transport_ms: u64, clock_ms: u64) -> Option<Self> {
        let retention = AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS
            .checked_add(future_ms)?
            .checked_add(transport_ms)?
            .checked_add(clock_ms)?;
        (retention <= MAX_SAFE_INTEGER).then_some(Self {
            future_tolerance_ms: future_ms,
            receipt_retention_ms: retention,
        })
    }
}

/// Preserve the callback failure owner without leaking raw receipts or identities.
#[derive(Debug)]
enum CandidateReceiptError<E> {
    Lock(NativeSubjectPolicyLockError<E>),
    Store(E),
    Expiry(EnrollmentExpiryObservationError<E>),
    InvalidPolicy,
}

/// Keep authenticated failure detail-free for existing HTTP projection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeCandidateReceiptUnavailable;

/// The response field view can be made only from the committed transaction.
pub struct CommittedNativeCandidateReceiptResponse {
    fields: [NativeResponseField<'static>; 6],
    count: usize,
}

impl NativeCandidateHandlerResponse for CommittedNativeCandidateReceiptResponse {
    /// Expose exactly the five required keys and optional retry hint.
    fn as_response_value(&self) -> NativeResponseValue<'_> {
        NativeResponseValue::Object(&self.fields[..self.count])
    }
}

/// Admit only the verified candidate operation and publish after the enclosing commit.
pub fn apply_authorized_native_candidate(
    database: &mut impl NativeCandidateReceiptDatabase,
    authorization: AuthorizedNativeAccess,
    candidate: &NativeCheckinCandidate<'_>,
    pepper: CandidateKeyPepper<'_>,
    crypto: &mut impl CandidateReceiptIdentityProvider,
    policy: NativeCandidateReceiptPolicy,
) -> Result<CommittedNativeCandidateReceiptResponse, NativeCandidateReceiptUnavailable> {
    // wrong native operations must not open a receipt transaction
    if authorization.operation() != NativeAccessOperation::Candidate {
        return Err(NativeCandidateReceiptUnavailable);
    }
    let context = authorization.into_context();
    let scope = NativeCandidateWriteScope::from_scopes(&context.scopes)
        .ok_or(NativeCandidateReceiptUnavailable)?;
    let identity = derive_native_candidate_receipt_identity_v1(candidate, pepper, crypto)
        .map_err(|_| NativeCandidateReceiptUnavailable)?;
    let input = CandidateAttemptInput {
        candidate,
        subject: &context.subject,
        enrollment_id: &context.enrollment_id,
        candidate_key: identity.candidate_key.as_str(),
        payload_digest: identity.payload_digest.as_str(),
        scope,
        policy,
    };
    run_managed_native_policy(
        database,
        |database| apply_inside_policy(database, &input),
        // only actual driver failures may trigger a proven full callback retry
        |error| match error {
            CandidateReceiptError::Lock(NativeSubjectPolicyLockError(_, source))
            | CandidateReceiptError::Store(source) => Some(source),
            CandidateReceiptError::Expiry(error) => expiry_driver_error(error),
            CandidateReceiptError::InvalidPolicy => None,
        },
    )
    .map(|(proof, generation)| committed_response(proof, generation))
    .map_err(|_| NativeCandidateReceiptUnavailable)
}

/// Keep exact immutable retry inputs together without storing the candidate payload.
struct CandidateAttemptInput<'a, 'b> {
    candidate: &'a NativeCheckinCandidate<'b>,
    subject: &'a str,
    enrollment_id: &'a str,
    candidate_key: &'a str,
    payload_digest: &'a str,
    scope: NativeCandidateWriteScope,
    policy: NativeCandidateReceiptPolicy,
}

/// Perform conflict/replay decisions before any admission, proof, or receipt writes.
fn apply_inside_policy<D: NativeCandidateReceiptDatabase>(
    database: &mut D,
    input: &CandidateAttemptInput<'_, '_>,
) -> Result<(ValidatedProof, NativePolicyGeneration), CandidateReceiptError<D::Error>> {
    use CandidateReceiptError as Error;
    let locked = lock_native_subject_policy(database, input.subject, input.enrollment_id)
        .map_err(Error::Lock)?;
    // the source skips receipt lookup when the scoped enrollment disappeared
    let existing = if locked.enrollment.is_some() {
        database
            .lock_receipt(input.enrollment_id, input.candidate_key)
            .map_err(Error::Store)?
    } else {
        None
    };
    let generation = normalize_generation(locked.generation).ok_or(Error::InvalidPolicy)?;
    let Some(enrollment) = locked.enrollment.as_ref() else {
        return Ok((
            ValidatedProof::rejection(Outcome::EnrollmentRevoked),
            generation,
        ));
    };
    let db_now = database.database_now().map_err(Error::Store)?;
    // a broken adapter scope must not create or mutate a receipt
    if let Some(receipt) = &existing {
        if receipt.enrollment_id != input.enrollment_id
            || receipt.candidate_key != input.candidate_key
        {
            return Err(Error::InvalidPolicy);
        }
        // same-key payload substitution revokes without modifying or replaying its receipt
        if receipt.payload_digest != input.payload_digest {
            return conflict(database, input, enrollment, db_now, generation);
        }
        if receipt.state != NativeCandidateReceiptState::Retryable {
            return final_replay(receipt).ok_or(Error::InvalidPolicy);
        }
    }
    let (receipt_id, previous_attempts) = if let Some(receipt) = &existing {
        (receipt.id, Some(receipt.attempt_count))
    } else {
        let retention =
            i64::try_from(input.policy.receipt_retention_ms).map_err(|_| Error::InvalidPolicy)?;
        let expires_at = db_now
            .get()
            .checked_add(retention)
            .and_then(Time::new)
            .ok_or(Error::InvalidPolicy)?;
        let receipt_id = database
            .insert_retryable(InitialNativeCandidateReceipt {
                enrollment_id: input.enrollment_id,
                candidate_key: input.candidate_key,
                payload_digest: input.payload_digest,
                expires_at,
            })
            .map_err(Error::Store)?;
        (receipt_id, None)
    };
    let proof = admit_or_prove(database, input, &locked, enrollment, db_now)?;
    let attempt_count = match previous_attempts {
        Some(previous) => previous.checked_add(1).ok_or(Error::InvalidPolicy)?,
        None => 1,
    };
    let final_generation =
        normalize_generation(database.current_policy_generation()).ok_or(Error::InvalidPolicy)?;
    database
        .persist_transition(
            NativeCandidateReceiptAddress {
                id: receipt_id,
                enrollment_id: input.enrollment_id,
                candidate_key: input.candidate_key,
                payload_digest: input.payload_digest,
            },
            proof.transition(attempt_count, final_generation),
        )
        .map_err(Error::Store)?;
    Ok((proof, final_generation))
}

/// Revoke and advance only on the first payload conflict.
fn conflict<D: NativeCandidateReceiptDatabase>(
    database: &mut D,
    input: &CandidateAttemptInput<'_, '_>,
    enrollment: &LockedCandidateEnrollment,
    now: Time,
    generation: NativePolicyGeneration,
) -> Result<(ValidatedProof, NativePolicyGeneration), CandidateReceiptError<D::Error>> {
    // previous revocation is idempotent, including an unchanged generation
    if enrollment.revoked_at.is_none() {
        database
            .revoke_conflict(
                input.subject,
                input.enrollment_id,
                NativeEnrollmentRevocationChanges {
                    detector_enabled: false,
                    health: NativeEnrollmentHealth::Disabled,
                    health_updated_at: now,
                    revoked_at: now,
                },
            )
            .map_err(CandidateReceiptError::Store)?;
        let next = generation
            .get()
            .checked_add(1)
            .and_then(NativePolicyGeneration::new)
            .ok_or(CandidateReceiptError::InvalidPolicy)?;
        database
            .advance_generation(next)
            .map_err(CandidateReceiptError::Store)?;
    }
    let observed = normalize_generation(database.current_policy_generation())
        .ok_or(CandidateReceiptError::InvalidPolicy)?;
    Ok((
        ValidatedProof::rejection(Outcome::CandidateConflict),
        observed,
    ))
}

/// Acquire terminal proof state only after candidate admission and a held receipt.
fn admit_or_prove<D: NativeCandidateReceiptDatabase>(
    database: &mut D,
    input: &CandidateAttemptInput<'_, '_>,
    locked: &LockedNativeSubjectPolicy<LockedCandidateEnrollment>,
    enrollment: &LockedCandidateEnrollment,
    db_now: Time,
) -> Result<ValidatedProof, CandidateReceiptError<D::Error>> {
    let base = match input.candidate {
        NativeCheckinCandidate::Terminal { base, .. }
        | NativeCheckinCandidate::Vessel { base, .. } => base,
    };
    let policy = NativeCandidateServicePolicy {
        parent: NativeCandidateServiceFlag {
            enabled: locked.parent.enabled,
            kill_switch: locked.parent.kill_switch,
            allowlisted: locked.parent_allowlisted,
        },
        automatic: NativeCandidateServiceFlag {
            enabled: locked.automatic.enabled,
            kill_switch: locked.automatic.kill_switch,
            allowlisted: locked.automatic_allowlisted,
        },
        profile: locked.profile.map(|profile| NativeCandidateServiceProfile {
            automatic_checkins_enabled: profile.automatic_checkins_enabled,
            opted_out: profile.opted_out,
        }),
        enrollment: NativeCandidateServiceEnrollment {
            enrollment_id: &enrollment.enrollment_id,
            detector_enabled: enrollment.detector_enabled,
            health_is_healthy: enrollment.health_is_healthy,
            revoked_at: enrollment.revoked_at,
            token_expires_at: enrollment.token_expires_at,
        },
    };
    match evaluate_native_candidate_service_admission(
        input.scope,
        base.captured_at_ms,
        db_now,
        input.policy.future_tolerance_ms as f64,
        policy,
    ) {
        NativeCandidateServiceAdmission::Denied(outcome) => Ok(ValidatedProof::rejection(outcome)),
        NativeCandidateServiceAdmission::ObserveExpiry(command) => {
            observe_subject_policy_expiry(
                database,
                input.subject,
                command.enrollment_id,
                LockedEnrollmentExpiry {
                    token_expires_at: command.expected_token_expires_at,
                    expiry_observed_at: enrollment.expiry_observed_at,
                },
                command.observed_at,
                locked.generation,
            )
            .map_err(CandidateReceiptError::Expiry)?;
            Ok(ValidatedProof::rejection(command.completion_outcome()))
        }
        NativeCandidateServiceAdmission::Admitted => {
            // vessel candidates do not acquire terminal proof state
            if let NativeCheckinCandidate::Terminal { terminal_id, .. } = input.candidate {
                database
                    .lock_terminal_presence(input.subject, terminal_id)
                    .map_err(CandidateReceiptError::Store)?;
            }
            let proposal = database
                .evaluate_proof(NativeCandidateProofInput {
                    candidate: input.candidate,
                    subject: input.subject,
                    enrollment_id: input.enrollment_id,
                    db_now,
                })
                .map_err(CandidateReceiptError::Store)?;
            validate_proof(proposal).ok_or(CandidateReceiptError::InvalidPolicy)
        }
    }
}

/// Carry the fixed validated fields needed for persistence and HTTP output.
#[derive(Clone, Copy)]
struct ValidatedProof {
    credited: bool,
    disposition: Disposition,
    outcome: Outcome,
    checkin_id: Option<u64>,
    retry_after_seconds: Option<u32>,
}

impl ValidatedProof {
    /// Construct one fixed final denial without a credit or retry field.
    const fn rejection(outcome: Outcome) -> Self {
        Self {
            credited: false,
            disposition: Disposition::Final,
            outcome,
            checkin_id: None,
            retry_after_seconds: None,
        }
    }

    /// Bind finalization generation to final rows and leave retryable rows generation-free.
    fn transition(
        self,
        attempt_count: i64,
        generation: NativePolicyGeneration,
    ) -> NativeCandidateReceiptTransition {
        let state = match (self.disposition, self.credited) {
            (Disposition::Retryable, _) => NativeCandidateReceiptState::Retryable,
            (Disposition::Final, true) => NativeCandidateReceiptState::FinalCredited,
            (Disposition::Final, false) => NativeCandidateReceiptState::FinalRejected,
        };
        NativeCandidateReceiptTransition {
            attempt_count,
            checkin_id: self.checkin_id,
            outcome: self.outcome,
            response_generation: (self.disposition == Disposition::Final).then_some(generation),
            state,
        }
    }
}

/// Reject incompatible or unsafe provider proposals before persistence.
fn validate_proof(raw: NativeCandidateProofResult) -> Option<ValidatedProof> {
    // credit requires the sole final credited shape and one safe positive check-in ID
    if raw.credited {
        if raw.disposition != Disposition::Final || raw.outcome != Outcome::Credited {
            return None;
        }
        let checkin_id = positive_number(raw.checkin_id?, MAX_SAFE_INTEGER)?;
        return Some(ValidatedProof {
            credited: true,
            checkin_id: Some(checkin_id),
            ..ValidatedProof::rejection(Outcome::Credited)
        });
    }
    let retryable = matches!(
        raw.outcome,
        Outcome::HistoryWarming | Outcome::RateLimited | Outcome::TemporarilyUnavailable
    );
    // a final receipt cannot carry a retry-only outcome
    if raw.outcome == Outcome::Credited || (raw.disposition == Disposition::Retryable) != retryable
    {
        return None;
    }
    let retry_after_seconds = match (retryable, raw.retry_after_seconds) {
        (true, Some(value)) => Some(positive_number(value, u64::from(u32::MAX))? as u32),
        _ => None,
    };
    Some(ValidatedProof {
        disposition: raw.disposition,
        retry_after_seconds,
        ..ValidatedProof::rejection(raw.outcome)
    })
}

/// Reconstruct only the immutable source response fields and persisted generation.
fn final_replay(
    receipt: &LockedNativeCandidateReceipt,
) -> Option<(ValidatedProof, NativePolicyGeneration)> {
    let generation = normalize_generation(receipt.response_generation)?;
    let credited = receipt.state == NativeCandidateReceiptState::FinalCredited;
    // keep the credited form and its durable outcome consistent
    if credited != (receipt.outcome == Outcome::Credited) {
        return None;
    }
    Some((
        ValidatedProof {
            credited,
            ..ValidatedProof::rejection(receipt.outcome)
        },
        generation,
    ))
}

/// Accept only a safe positive JavaScript integer in the selected domain.
fn positive_number(number: f64, max: u64) -> Option<u64> {
    (number.is_finite() && number.fract() == 0.0 && (1.0..=max as f64).contains(&number))
        .then_some(number as u64)
}

/// Preserve fail-closed handling of malformed persisted policy generations.
fn normalize_generation(value: LockedNativePolicyGeneration) -> Option<NativePolicyGeneration> {
    match value {
        LockedNativePolicyGeneration::Safe(generation) => Some(generation),
        LockedNativePolicyGeneration::Invalid => None,
    }
}

/// Build one exact public response without exposing a check-in identity or raw receipt.
fn committed_response(
    proof: ValidatedProof,
    generation: NativePolicyGeneration,
) -> CommittedNativeCandidateReceiptResponse {
    let text = |value| NativeResponseValue::String(NativeResponseString::Utf8(value));
    let fields = [
        NativeResponseField {
            key: "credited",
            value: NativeResponseValue::Boolean(proof.credited),
        },
        NativeResponseField {
            key: "disposition",
            value: text(proof.disposition.as_str()),
        },
        NativeResponseField {
            key: "outcome",
            value: text(proof.outcome.as_str()),
        },
        NativeResponseField {
            key: "schemaVersion",
            value: NativeResponseValue::Number(f64::from(AUTOMATIC_CHECKIN_SCHEMA_VERSION)),
        },
        NativeResponseField {
            key: "serverPolicyGeneration",
            value: NativeResponseValue::Number(generation.get() as f64),
        },
        NativeResponseField {
            key: "retryAfterSeconds",
            value: proof
                .retry_after_seconds
                .map_or(NativeResponseValue::Null, |value| {
                    NativeResponseValue::Number(f64::from(value))
                }),
        },
    ];
    CommittedNativeCandidateReceiptResponse {
        fields,
        count: 5 + usize::from(proof.retry_after_seconds.is_some()),
    }
}

#[cfg(test)]
#[path = "native_candidate_receipt_service_tests.rs"]
pub(crate) mod tests;
