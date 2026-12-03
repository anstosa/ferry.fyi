//! Exactly-once expiry observation inside the caller's already locked transaction.

use super::{
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    native_enrollment_revocation::{
        LockedNativePolicyGeneration, NativeEnrollmentHealth, NativePolicyGeneration,
    },
};

/// The only locked row fields that affect once-only expiry observation.
pub struct LockedEnrollmentExpiry {
    pub token_expires_at: EnrollmentCleanupDateMilliseconds,
    pub expiry_observed_at: Option<EnrollmentCleanupDateMilliseconds>,
}

/// A single bounded update to the enrollment already locked by the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EnrollmentExpiryUpdate {
    pub detector_enabled: bool,
    pub expiry_observed_at: EnrollmentCleanupDateMilliseconds,
    pub health: NativeEnrollmentHealth,
    pub health_updated_at: EnrollmentCleanupDateMilliseconds,
}

/// Read and mutate only the enrollment and generation already locked by this transaction.
pub trait LockedEnrollmentExpiryTransaction {
    type Error;

    /// Update the already locked enrollment, never another identity.
    fn mark_expiry_observed(&mut self, update: EnrollmentExpiryUpdate) -> Result<(), Self::Error>;

    /// Read the original bigint-backed generation from the locked policy row.
    fn locked_policy_generation(&self) -> LockedNativePolicyGeneration;

    /// Persist the one exact next generation in this same transaction.
    fn advance_policy_generation(
        &mut self,
        next: NativePolicyGeneration,
    ) -> Result<(), Self::Error>;
}

/// This decision remains pending until the caller commits the enclosing transaction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PendingEnrollmentExpiryObservation {
    pub observed: bool,
    pub server_policy_generation: NativePolicyGeneration,
}

/// Do not serialize driver or policy errors into a native response.
#[derive(Debug, Eq, PartialEq)]
pub enum EnrollmentExpiryObservationError<E> {
    EnrollmentUpdate(E),
    InvalidPolicyGeneration,
    PolicyGenerationExhausted,
    GenerationUpdate(E),
}

/// Retire a newly expired row before observing or advancing its locked generation.
pub fn observe_locked_enrollment_expiry<T: LockedEnrollmentExpiryTransaction>(
    enrollment: LockedEnrollmentExpiry,
    now: EnrollmentCleanupDateMilliseconds,
    transaction: &mut T,
) -> Result<PendingEnrollmentExpiryObservation, EnrollmentExpiryObservationError<T::Error>> {
    let observed = enrollment.token_expires_at <= now && enrollment.expiry_observed_at.is_none();
    // never update an active enrollment or repeat a previously recorded observation
    if observed {
        transaction
            .mark_expiry_observed(EnrollmentExpiryUpdate {
                detector_enabled: false,
                expiry_observed_at: now,
                health: NativeEnrollmentHealth::Disabled,
                health_updated_at: now,
            })
            .map_err(EnrollmentExpiryObservationError::EnrollmentUpdate)?;
    }
    let current = match transaction.locked_policy_generation() {
        LockedNativePolicyGeneration::Safe(generation) => generation,
        LockedNativePolicyGeneration::Invalid => {
            return Err(EnrollmentExpiryObservationError::InvalidPolicyGeneration);
        }
    };
    // advance the generation only for the first committed observation
    let server_policy_generation = if observed {
        let next = current
            .get()
            .checked_add(1)
            .and_then(NativePolicyGeneration::new)
            .ok_or(EnrollmentExpiryObservationError::PolicyGenerationExhausted)?;
        transaction
            .advance_policy_generation(next)
            .map_err(EnrollmentExpiryObservationError::GenerationUpdate)?;
        next
    } else {
        current
    };
    Ok(PendingEnrollmentExpiryObservation {
        observed,
        server_policy_generation,
    })
}

#[cfg(test)]
#[path = "native_enrollment_expiry_tests.rs"]
mod tests;
