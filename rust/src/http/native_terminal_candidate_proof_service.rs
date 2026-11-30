//! Connect source-exact terminal proof decisions to the enclosing receipt transaction.

use super::{
    native_candidate_receipt_service::{NativeCandidateProofInput, NativeCandidateProofResult},
    native_candidate_response::NativeCandidateDisposition,
    native_candidate_semantics::NativeCheckinCandidate,
    native_terminal_candidate_proof_policy::{
        NativeTerminalCrossingDurations, NativeTerminalProofCommand, NativeTerminalProofCompletion,
        NativeTerminalProofConfig, NativeTerminalProofConfigResult, NativeTerminalProofDecision,
        NativeTerminalProofDisposition, NativeTerminalProofPolicy, NativeTerminalProofPresence,
        NativeTerminalProofStart, begin_native_terminal_candidate_proof,
        continue_native_terminal_candidate_proof_with_presence,
        finish_native_terminal_candidate_entry,
    },
    native_terminal_config_loader::{
        LoadedNativeTerminalConfig, NativeTerminalConfigInstant, NativeTerminalConfigLoadError,
    },
    native_terminal_proof_effects::{
        LockedNativeTerminalObservation, NativeTerminalProofWriteError,
        NativeTerminalProofWriteTransaction, record_eligible_native_terminal_entry,
        record_native_terminal_exit,
    },
};
use crate::persistence::automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds as Time;

/// Carry copied chronology facts without retaining a second database lock or lease.
#[derive(Clone, Copy)]
pub struct BoundNativeTerminalPresenceTimes {
    pub exited_at: Option<NativeTerminalConfigInstant>,
    pub last_credited_at: Option<NativeTerminalConfigInstant>,
    pub last_observed_at: Option<NativeTerminalConfigInstant>,
}

/// The receipt transaction already owns presence locks and every write through this port.
pub trait NativeTerminalProofTransaction: NativeTerminalProofWriteTransaction {
    /// Read the exact immutable historical generation within the same transaction.
    fn load_exact_terminal_config(
        &mut self,
        generation: u64,
    ) -> Result<LoadedNativeTerminalConfig, NativeTerminalConfigLoadError<Self::Error>>;

    /// Find only the already-locked presence for the exact verified identity.
    fn read_held_presence(
        &self,
        subject: &str,
        terminal_id: &str,
    ) -> Option<BoundNativeTerminalPresenceTimes>;

    /// Read current route crossing durations only after definitive inside/re-entry admission.
    fn read_crossing_durations(&mut self, terminal_id: &str) -> Result<Vec<f64>, Self::Error>;
}

/// Preserve effect failures for the managed outer receipt transaction.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeTerminalProofExecutionError<E> {
    InconsistentPolicyDecision,
    InvalidObservationTime,
    Write(NativeTerminalProofWriteError<E>),
}

/// Run terminal-only source proof and stage its effects without publishing any commit.
pub fn evaluate_native_terminal_proof_in_receipt<T: NativeTerminalProofTransaction>(
    transaction: &mut T,
    input: NativeCandidateProofInput<'_, '_>,
    policy: NativeTerminalProofPolicy,
) -> Result<NativeCandidateProofResult, NativeTerminalProofExecutionError<T::Error>> {
    let request = match begin_native_terminal_candidate_proof(input.candidate, policy) {
        NativeTerminalProofStart::Complete(outcome) => return Ok(fixed_completion(outcome)),
        NativeTerminalProofStart::LoadConfig(request) => request,
    };
    let NativeCheckinCandidate::Terminal { terminal_id, .. } = input.candidate else {
        return Err(NativeTerminalProofExecutionError::InconsistentPolicyDecision);
    };
    let config = transaction.load_exact_terminal_config(request.config_generation());
    let projected_config = match &config {
        Ok(loaded) => NativeTerminalProofConfigResult::Loaded(NativeTerminalProofConfig {
            activated_at: loaded.activated_at(),
            config_generation: loaded.generation(),
            regions: loaded.regions(),
        }),
        // read or provider faults are transient, unlike a fixed durable validation failure
        Err(
            NativeTerminalConfigLoadError::Read(_)
            | NativeTerminalConfigLoadError::DigestUnavailable,
        ) => NativeTerminalProofConfigResult::Retryable,
        Err(_) => NativeTerminalProofConfigResult::Invalid,
    };
    // only definitive spatial proof may inspect the already-locked presence projection
    let first = continue_native_terminal_candidate_proof_with_presence(
        request,
        projected_config,
        |requested_id| {
            // never widen the previously verified proof identity
            if requested_id != terminal_id.as_ref() {
                return None;
            }
            transaction
                .read_held_presence(input.subject, requested_id)
                .map(|times| NativeTerminalProofPresence {
                    terminal_id: requested_id,
                    exited_at: times.exited_at,
                    last_credited_at: times.last_credited_at,
                    last_observed_at: times.last_observed_at,
                })
        },
    );
    match first {
        NativeTerminalProofDecision::ReadCrossings(request) => {
            let durations = transaction.read_crossing_durations(request.terminal_id());
            let durations = match &durations {
                Ok(list) => NativeTerminalCrossingDurations::Loaded(list),
                Err(_) => NativeTerminalCrossingDurations::Unavailable,
            };
            let finished = finish_native_terminal_candidate_entry(request, durations);
            execute_decision(transaction, input.subject, finished)
        }
        other => execute_decision(transaction, input.subject, other),
    }
}

/// Apply only definitive command outcomes under the receipt's existing write ownership.
fn execute_decision<T: NativeTerminalProofTransaction>(
    transaction: &mut T,
    subject: &str,
    decision: NativeTerminalProofDecision<'_>,
) -> Result<NativeCandidateProofResult, NativeTerminalProofExecutionError<T::Error>> {
    let result = match decision {
        NativeTerminalProofDecision::Complete(completion) => {
            return Ok(fixed_completion(completion));
        }
        NativeTerminalProofDecision::Command(NativeTerminalProofCommand::RecordExit {
            event_at_ms,
            terminal_id,
        }) => record_native_terminal_exit(
            transaction,
            observation(subject, terminal_id, event_at_ms)?,
        ),
        NativeTerminalProofDecision::Command(NativeTerminalProofCommand::RecordEntry {
            event_at_ms,
            terminal_id,
        }) => record_eligible_native_terminal_entry(
            transaction,
            observation(subject, terminal_id, event_at_ms)?,
        ),
        NativeTerminalProofDecision::ReadCrossings(_) => {
            return Err(NativeTerminalProofExecutionError::InconsistentPolicyDecision);
        }
    };
    result.map_err(NativeTerminalProofExecutionError::Write)
}

/// Bind the exact captured observation and never substitute the current clock.
fn observation<'a, E>(
    subject: &'a str,
    terminal_id: &'a str,
    event_at_ms: i64,
) -> Result<LockedNativeTerminalObservation<'a>, NativeTerminalProofExecutionError<E>> {
    Ok(LockedNativeTerminalObservation {
        subject,
        terminal_id,
        event_at: Time::new(event_at_ms)
            .ok_or(NativeTerminalProofExecutionError::InvalidObservationTime)?,
    })
}

/// Translate a completed no-write proof into the existing candidate receipt envelope.
fn fixed_completion(completion: NativeTerminalProofCompletion) -> NativeCandidateProofResult {
    NativeCandidateProofResult {
        credited: completion.credited,
        disposition: match completion.disposition {
            NativeTerminalProofDisposition::Final => NativeCandidateDisposition::Final,
            NativeTerminalProofDisposition::Retryable => NativeCandidateDisposition::Retryable,
        },
        outcome: completion.outcome,
        checkin_id: None,
        retry_after_seconds: None,
    }
}

#[cfg(test)]
#[path = "native_terminal_candidate_proof_service_tests.rs"]
pub(crate) mod tests;
