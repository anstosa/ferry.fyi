//! Stage exact terminal presence and check-in writes inside the outer receipt transaction.

use super::{
    native_candidate_receipt_service::NativeCandidateProofResult,
    native_candidate_response::NativeCandidateDisposition,
};
use crate::{
    native_checkin_policy::AutomaticCheckinOutcome as Outcome,
    persistence::automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds as Time,
};

const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// Carry one bound observation identity from the enclosing proof transaction.
pub struct LockedNativeTerminalObservation<'a> {
    pub subject: &'a str,
    pub terminal_id: &'a str,
    pub event_at: Time,
}

/// Preserve the two-field outside update without changing the last credit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeTerminalExitChanges {
    pub exited_at: Time,
    pub last_observed_at: Time,
}

/// Preserve the only three fields advanced by a credited entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeTerminalEntryChanges {
    pub exited_at: Option<Time>,
    pub last_credited_at: Time,
    pub last_observed_at: Time,
}

/// Bind the minimal terminal check-in row with no sailing or candidate body.
pub struct NewNativeTerminalCheckin<'a> {
    pub terminal_id: &'a str,
    pub subject: &'a str,
    pub occurred_at: Time,
}

/// Keep writes under the exact previously held receipt and presence locks.
pub trait NativeTerminalProofWriteTransaction {
    type Error;

    /// Update only the held presence's exit and observation timestamps.
    fn update_terminal_exit(
        &mut self,
        subject: &str,
        terminal_id: &str,
        changes: NativeTerminalExitChanges,
    ) -> Result<(), Self::Error>;

    /// Insert the held subject's terminal check-in with null sailing and return its numeric id.
    fn insert_terminal_checkin(
        &mut self,
        checkin: NewNativeTerminalCheckin<'_>,
    ) -> Result<f64, Self::Error>;

    /// Update the same held presence only after inserting a valid check-in.
    fn update_terminal_entry(
        &mut self,
        subject: &str,
        terminal_id: &str,
        changes: NativeTerminalEntryChanges,
    ) -> Result<(), Self::Error>;
}

/// Preserve phase-specific infrastructure rejection for the enclosing rollback owner.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeTerminalProofWriteError<E> {
    Exit(E),
    CheckinInsert(E),
    InvalidCheckinId,
    Entry(E),
}

/// Stage a definitive newer outside observation; this helper owns no commit.
pub fn record_native_terminal_exit<T: NativeTerminalProofWriteTransaction>(
    transaction: &mut T,
    observation: LockedNativeTerminalObservation<'_>,
) -> Result<NativeCandidateProofResult, NativeTerminalProofWriteError<T::Error>> {
    transaction
        .update_terminal_exit(
            observation.subject,
            observation.terminal_id,
            NativeTerminalExitChanges {
                exited_at: observation.event_at,
                last_observed_at: observation.event_at,
            },
        )
        .map_err(NativeTerminalProofWriteError::Exit)?;
    Ok(NativeCandidateProofResult {
        credited: false,
        disposition: NativeCandidateDisposition::Final,
        outcome: Outcome::OutsideTerminal,
        checkin_id: None,
        retry_after_seconds: None,
    })
}

/// Stage one already eligible entry; its check-in and presence update commit only with the receipt.
pub fn record_eligible_native_terminal_entry<T: NativeTerminalProofWriteTransaction>(
    transaction: &mut T,
    observation: LockedNativeTerminalObservation<'_>,
) -> Result<NativeCandidateProofResult, NativeTerminalProofWriteError<T::Error>> {
    let checkin_id = transaction
        .insert_terminal_checkin(NewNativeTerminalCheckin {
            subject: observation.subject,
            terminal_id: observation.terminal_id,
            occurred_at: observation.event_at,
        })
        .map_err(NativeTerminalProofWriteError::CheckinInsert)?;
    // validate the durable reference before advancing either presence timestamp
    if !checkin_id.is_finite()
        || checkin_id.fract() != 0.0
        || !(1.0..=MAX_SAFE_INTEGER).contains(&checkin_id)
    {
        return Err(NativeTerminalProofWriteError::InvalidCheckinId);
    }
    transaction
        .update_terminal_entry(
            observation.subject,
            observation.terminal_id,
            NativeTerminalEntryChanges {
                exited_at: None,
                last_credited_at: observation.event_at,
                last_observed_at: observation.event_at,
            },
        )
        .map_err(NativeTerminalProofWriteError::Entry)?;
    Ok(NativeCandidateProofResult {
        credited: true,
        disposition: NativeCandidateDisposition::Final,
        outcome: Outcome::Credited,
        checkin_id: Some(checkin_id),
        retry_after_seconds: None,
    })
}

#[cfg(test)]
#[path = "native_terminal_proof_effects_tests.rs"]
mod tests;
