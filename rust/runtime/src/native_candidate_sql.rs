//! Bind candidate receipts, historical configuration and proof to one PostgreSQL transaction.

use super::*;
use crate::terminal_actor::TerminalActor;
use ferry_application::{
    http::{
        native_candidate_receipt_identity::{CandidateKeyPepper, CandidateReceiptIdentityProvider},
        native_candidate_receipt_service::{
            CommittedNativeCandidateReceiptResponse, InitialNativeCandidateReceipt,
            LockedCandidateEnrollment, LockedNativeCandidateReceipt, NativeCandidateProofInput,
            NativeCandidateProofResult, NativeCandidateReceiptAddress,
            NativeCandidateReceiptDatabase, NativeCandidateReceiptPolicy,
            NativeCandidateReceiptTransition, apply_authorized_native_candidate,
        },
        native_candidate_response::NativeCandidateHandlerFailure,
        native_candidate_semantics::{NativeCandidateBase, NativeCheckinCandidate},
        native_terminal_candidate_proof_policy::NativeTerminalProofPolicy,
        native_terminal_candidate_proof_service::{
            BoundNativeTerminalPresenceTimes, NativeTerminalProofExecutionError,
            NativeTerminalProofTransaction, evaluate_native_terminal_proof_in_receipt,
        },
        native_terminal_config_loader::{
            NativeTerminalConfigGenerationReader, NativeTerminalConfigLoadError,
            load_native_terminal_config_generation,
        },
        native_terminal_proof_effects::{
            NativeTerminalEntryChanges, NativeTerminalExitChanges, NativeTerminalProofWriteError,
            NativeTerminalProofWriteTransaction, NewNativeTerminalCheckin,
        },
    },
    native_checkin_policy::AutomaticCheckinOutcome,
    persistence::{
        native_candidate_receipt_sql::{
            INSERT_INITIAL_CANDIDATE_RECEIPT_SQL, LOCK_CANDIDATE_RECEIPT_SQL,
            NativeCandidateReceiptId, NativeCandidateReceiptSqlBind, NativeCandidateReceiptState,
        },
        native_enrollment_sql::NativeEnrollmentModelClock,
        native_terminal_config_read_sql::SELECT_HISTORICAL_NATIVE_TERMINAL_CONFIG_SQL,
        native_terminal_presence_lock_sql::{
            FIND_NATIVE_TERMINAL_PRESENCE_SQL, INSERT_NATIVE_TERMINAL_PRESENCE_SQL,
            LOCK_NATIVE_TERMINAL_PRESENCE_SQL,
        },
        native_terminal_proof_write_sql::{
            INSERT_NATIVE_TERMINAL_CHECKIN_SQL, UPDATE_NATIVE_TERMINAL_ENTRY_SQL,
            UPDATE_NATIVE_TERMINAL_EXIT_SQL,
        },
    },
};
use sha2::{Digest, Sha256};

const LOCK_ENROLLMENT: &str = r#"SELECT "enrollmentId","subject","health","detectorEnabled","revokedAt","tokenExpiresAt","expiryObservedAt" FROM "LeaderboardAutomaticEnrollments" WHERE "subject"=$1 AND "enrollmentId"=$2 ORDER BY "enrollmentId" ASC FOR UPDATE"#;

impl Database {
    /// transfer only normalized candidate data to the bounded managed transaction
    pub(crate) async fn candidate(
        &self,
        authorization: AuthorizedNativeAccess,
        candidate: NativeCheckinCandidate<'_>,
        distinct_pepper: Option<Arc<str>>,
        terminals: Option<Arc<TerminalActor>>,
    ) -> Result<CommittedNativeCandidateReceiptResponse, NativeCandidateHandlerFailure> {
        let slot = Arc::clone(&self.config_slots)
            .try_acquire_owned()
            .map_err(|_| NativeCandidateHandlerFailure::Unavailable)?;
        let candidate = own_candidate(candidate);
        let pepper = distinct_pepper.unwrap_or_else(|| Arc::clone(&self.pepper));
        let pool = Arc::clone(&self.pool);
        let runtime = Handle::current();
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let mut database = Transaction::<CandidateEnrollment>::new(pool, runtime);
            database.terminals = terminals;
            apply_authorized_native_candidate(
                &mut database,
                authorization,
                &candidate,
                CandidateKeyPepper::from_utf8(&pepper)
                    .map_err(|_| NativeCandidateHandlerFailure::Unavailable)?,
                &mut RingHmac,
                NativeCandidateReceiptPolicy::current()
                    .ok_or(NativeCandidateHandlerFailure::Unavailable)?,
            )
            .map_err(|_| NativeCandidateHandlerFailure::Unavailable)
        })
        .await
        .unwrap_or(Err(NativeCandidateHandlerFailure::Unavailable))
    }
}

/// copy only the accepted semantic representation before it crosses the task boundary
fn own_candidate(value: NativeCheckinCandidate<'_>) -> NativeCheckinCandidate<'static> {
    /// move the one common string into task ownership
    fn own_base(value: NativeCandidateBase<'_>) -> NativeCandidateBase<'static> {
        NativeCandidateBase {
            accuracy_millimeters: value.accuracy_millimeters,
            candidate_id: value.candidate_id.into_owned().into(),
            captured_at_ms: value.captured_at_ms,
            latitude_e7: value.latitude_e7,
            longitude_e7: value.longitude_e7,
            schema_version: value.schema_version,
        }
    }
    match value {
        NativeCheckinCandidate::Terminal {
            base,
            config_generation,
            terminal_id,
        } => NativeCheckinCandidate::Terminal {
            base: own_base(base),
            config_generation,
            terminal_id: terminal_id.into_owned().into(),
        },
        NativeCheckinCandidate::Vessel {
            base,
            sailing_id,
            vessel_id,
        } => NativeCheckinCandidate::Vessel {
            base: own_base(base),
            sailing_id: sailing_id.into_owned().into(),
            vessel_id: vessel_id.into_owned().into(),
        },
    }
}

impl CandidateReceiptIdentityProvider for RingHmac {
    type Error = ();

    /// preserve the audited keyed receipt identity
    fn hmac_sha256(&mut self, key: &[u8], message: &[u8]) -> Result<[u8; 32], ()> {
        NativeEnrollmentHmacSha256::hmac_sha256(self, key, &[message])
    }

    /// hash exact canonical normalized candidate bytes
    fn sha256(&mut self, message: &[u8]) -> Result<[u8; 32], ()> {
        Ok(Sha256::digest(message).into())
    }
}

/// use the exact candidate-specific enrollment projection within the common lock order
type CandidateEnrollment = LockedCandidateEnrollment;

impl Projection for CandidateEnrollment {
    const SQL: &'static str = LOCK_ENROLLMENT;

    /// project only active policy and expiry facts needed by receipt admission
    fn project(row: &Row) -> Result<Self, PgError> {
        Ok(Self {
            enrollment_id: get::<Uuid>(row, 0)?.text(),
            subject: get(row, 1)?,
            health_is_healthy: get::<String>(row, 2)? == "healthy",
            detector_enabled: get(row, 3)?,
            revoked_at: optional_time(get(row, 4)?)?,
            token_expires_at: time(get(row, 5)?)?,
            expiry_observed_at: optional_time(get(row, 6)?)?,
        })
    }
}

type CandidateTransaction = Transaction<CandidateEnrollment>;

impl NativeCandidateReceiptDatabase for CandidateTransaction {
    /// lock the exact enrollment and keyed receipt pair
    fn lock_receipt(
        &mut self,
        enrollment_id: &str,
        candidate_key: &str,
    ) -> Result<Option<LockedNativeCandidateReceipt>, PgError> {
        let rows = self.query(
            LOCK_CANDIDATE_RECEIPT_SQL,
            &[&Uuid::parse(enrollment_id)?, &candidate_key],
        )?;
        // scoped uniqueness is enforced by the migrated database
        if rows.len() > 1 {
            return Err(PgError::Projection);
        }
        rows.first()
            .map(|row| {
                Ok(LockedNativeCandidateReceipt {
                    id: NativeCandidateReceiptId::new(get(row, 0)?).ok_or(PgError::Projection)?,
                    enrollment_id: enrollment_id.to_owned(),
                    candidate_key: candidate_key.to_owned(),
                    payload_digest: get(row, 2)?,
                    attempt_count: i64::from(get::<i32>(row, 1)?),
                    state: match get::<&str>(row, 3)? {
                        "retryable" => NativeCandidateReceiptState::Retryable,
                        "final_rejected" => NativeCandidateReceiptState::FinalRejected,
                        "final_credited" => NativeCandidateReceiptState::FinalCredited,
                        _ => return Err(PgError::Projection),
                    },
                    outcome: AutomaticCheckinOutcome::parse(get(row, 4)?)
                        .ok_or(PgError::Projection)?,
                    response_generation: safe_generation(get(row, 5)?),
                })
            })
            .transpose()
    }

    /// read the stable database clock under the existing receipt transaction
    fn database_now(&mut self) -> Result<Millis, PgError> {
        let rows = self.query("SELECT CURRENT_TIMESTAMP", &[])?;
        time(get(single(&rows)?, 0)?)
    }

    /// retire only the locked enrollment when a valid key conflicts
    fn revoke_conflict(
        &mut self,
        subject: &str,
        enrollment: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), PgError> {
        require_one(self.query(
            REVOKE_ENROLLMENT_SQL,
            &[
                &subject,
                &Uuid::parse(enrollment)?,
                &timestamp(changes.revoked_at)?,
                &SystemTime::now(),
            ],
        )?)
    }

    /// insert only the receipt digest and bounded timestamps
    fn insert_retryable(
        &mut self,
        input: InitialNativeCandidateReceipt<'_>,
    ) -> Result<NativeCandidateReceiptId, PgError> {
        let rows = self.query(
            INSERT_INITIAL_CANDIDATE_RECEIPT_SQL,
            &[
                &Uuid::parse(input.enrollment_id)?,
                &input.candidate_key,
                &input.payload_digest,
                &timestamp(input.expires_at)?,
                &SystemTime::now(),
            ],
        )?;
        NativeCandidateReceiptId::new(get(single(&rows)?, 0)?).ok_or(PgError::Projection)
    }

    /// take one terminal-presence lock after the candidate receipt is held
    fn lock_terminal_presence(&mut self, subject: &str, terminal: &str) -> Result<(), PgError> {
        let mut rows = self.query(FIND_NATIVE_TERMINAL_PRESENCE_SQL, &[&subject, &terminal])?;
        // concurrent first insert is resolved by the same unique durable scope
        if rows.is_empty() {
            rows = self.query(
                INSERT_NATIVE_TERMINAL_PRESENCE_SQL,
                &[&subject, &terminal, &SystemTime::now()],
            )?;
            // a concurrent insert owns the row if returning did not produce one
            if rows.is_empty() {
                rows = self.query(FIND_NATIVE_TERMINAL_PRESENCE_SQL, &[&subject, &terminal])?;
            }
        }
        let id: i32 = get(single(&rows)?, 0)?;
        let locked = self.query(
            LOCK_NATIVE_TERMINAL_PRESENCE_SQL,
            &[&id, &subject, &terminal],
        )?;
        let row = single(&locked)?;
        self.presence = Some(HeldPresence {
            subject: get(row, 1)?,
            terminal: get(row, 2)?,
            times: BoundNativeTerminalPresenceTimes {
                exited_at: nullable_instant(row, 3)?,
                last_credited_at: nullable_instant(row, 4)?,
                last_observed_at: nullable_instant(row, 5)?,
            },
        });
        Ok(())
    }

    /// evaluate source-exact terminal proof inside the still-held locks
    fn evaluate_proof(
        &mut self,
        input: NativeCandidateProofInput<'_, '_>,
    ) -> Result<NativeCandidateProofResult, PgError> {
        evaluate_native_terminal_proof_in_receipt(self, input, NativeTerminalProofPolicy::current())
            .map_err(|error| match error {
                NativeTerminalProofExecutionError::Write(
                    NativeTerminalProofWriteError::Exit(error)
                    | NativeTerminalProofWriteError::CheckinInsert(error)
                    | NativeTerminalProofWriteError::Entry(error),
                ) => error,
                _ => PgError::Projection,
            })
    }

    /// retain the generation held in the current automatic policy row
    fn current_policy_generation(&self) -> LockedNativePolicyGeneration {
        safe_generation(self.generation)
    }

    /// bind the source-owned transition plan before releasing the receipt
    fn persist_transition(
        &mut self,
        address: NativeCandidateReceiptAddress<'_>,
        transition: NativeCandidateReceiptTransition,
    ) -> Result<(), PgError> {
        let plan = transition
            .postgres_plan(address, NativeEnrollmentModelClock::new(current_time()?))
            .ok_or(PgError::Projection)?;
        let binds = plan
            .binds
            .into_iter()
            .map(receipt_bind)
            .collect::<Result<Vec<_>, _>>()?;
        let values: Vec<_> = binds.iter().map(|bind| bind.as_ref()).collect();
        require_one(self.query(plan.statement, &values)?)
    }
}

/// the original receipt transaction is also the only proof owner
pub(super) struct HeldPresence {
    subject: String,
    terminal: String,
    times: BoundNativeTerminalPresenceTimes,
}

/// validate one safe generation without ignoring corrupt stored values
fn safe_generation(value: Option<i64>) -> LockedNativePolicyGeneration {
    value
        .and_then(|value| u64::try_from(value).ok())
        .and_then(NativePolicyGeneration::new)
        .map_or(
            LockedNativePolicyGeneration::Invalid,
            LockedNativePolicyGeneration::Safe,
        )
}

/// decode a nullable persisted proof timestamp
fn nullable_instant(
    row: &Row,
    index: usize,
) -> Result<Option<NativeTerminalConfigInstant>, PgError> {
    optional_time(get(row, index)?)?
        .map(|date| NativeTerminalConfigInstant::new(date.get()).ok_or(PgError::Projection))
        .transpose()
}

/// keep the typed plan's PostgreSQL bindings as exact physical scalars
fn receipt_bind(
    bind: NativeCandidateReceiptSqlBind<'_>,
) -> Result<Box<dyn ToSql + Sync + '_>, PgError> {
    use NativeCandidateReceiptSqlBind as Bind;
    Ok(match bind {
        Bind::EnrollmentId(value) => Box::new(Uuid::parse(value)?),
        Bind::CandidateKey(value)
        | Bind::PayloadDigest(value)
        | Bind::Outcome(value)
        | Bind::State(value) => Box::new(value),
        Bind::ExpiryTimestampMilliseconds(value) | Bind::ModelTimestampMilliseconds(value) => {
            Box::new(timestamp(Millis::new(value).ok_or(PgError::Projection)?)?)
        }
        Bind::AttemptCount(value) => Box::new(value),
        Bind::CheckinId(value) => Box::new(value),
        Bind::PolicyGeneration(value) => Box::new(value),
        Bind::ReceiptId(value) => Box::new(value),
    })
}

/// reject missing or extra rows for single-row queries
fn single(rows: &[Row]) -> Result<&Row, PgError> {
    match rows {
        [row] => Ok(row),
        _ => Err(PgError::Projection),
    }
}

/// carry no standalone lease for a historical generation read
struct HeldConfigRead;

impl NativeTerminalConfigGenerationReader for HeldConfigRead {
    type Error = PgError;
    type Transaction = CandidateTransaction;

    /// project only the requested historical primary generation
    fn find_by_primary_generation(
        &mut self,
        generation: u64,
        transaction: &mut Self::Transaction,
    ) -> Result<Option<StoredNativeTerminalConfigRow>, PgError> {
        let generation = i64::try_from(generation).map_err(|_| PgError::Projection)?;
        let rows =
            transaction.query(SELECT_HISTORICAL_NATIVE_TERMINAL_CONFIG_SQL, &[&generation])?;
        match rows.as_slice() {
            [] => Ok(None),
            [row] => config_row(row).map(Some),
            _ => Err(PgError::Projection),
        }
    }
}

impl NativeTerminalProofTransaction for CandidateTransaction {
    /// verify exact historical bytes using the same loader as config publication
    fn load_exact_terminal_config(
        &mut self,
        generation: u64,
    ) -> Result<LoadedNativeTerminalConfig, NativeTerminalConfigLoadError<PgError>> {
        load_native_terminal_config_generation(
            &mut HeldConfigRead,
            generation as f64,
            self,
            NativeTerminalConfigLoadPolicy::current()
                .ok_or(NativeTerminalConfigLoadError::StaleSchema)?,
            &ConfigPorts,
        )
    }

    /// never expose chronology outside the exact held terminal scope
    fn read_held_presence(
        &self,
        subject: &str,
        terminal: &str,
    ) -> Option<BoundNativeTerminalPresenceTimes> {
        self.presence
            .as_ref()
            .filter(|held| held.subject == subject && held.terminal == terminal)
            .map(|held| held.times)
    }

    /// use current route times from the live actor while keeping the SQL lease bounded
    fn read_crossing_durations(&mut self, terminal: &str) -> Result<Vec<f64>, PgError> {
        let Some(actor) = &self.terminals else {
            // no route cache is equivalent to no available crossing
            return Ok(Vec::new());
        };
        self.runtime.block_on(async {
            timeout_at(self.deadline, actor.native_crossing_durations(terminal))
                .await
                .map_err(|_| PgError::Unavailable)?
                .ok_or(PgError::Unavailable)
        })
    }
}

impl NativeTerminalProofWriteTransaction for CandidateTransaction {
    type Error = PgError;

    /// persist only a definitive outside observation against the held row
    fn update_terminal_exit(
        &mut self,
        subject: &str,
        terminal: &str,
        change: NativeTerminalExitChanges,
    ) -> Result<(), PgError> {
        require_one(self.query(
            UPDATE_NATIVE_TERMINAL_EXIT_SQL,
            &[
                &timestamp(change.exited_at)?,
                &timestamp(change.last_observed_at)?,
                &SystemTime::now(),
                &subject,
                &terminal,
            ],
        )?)
    }

    /// insert a minimal terminal check-in without any candidate payload or sailing
    fn insert_terminal_checkin(
        &mut self,
        value: NewNativeTerminalCheckin<'_>,
    ) -> Result<f64, PgError> {
        let rows = self.query(
            INSERT_NATIVE_TERMINAL_CHECKIN_SQL,
            &[
                &value.subject,
                &value.terminal_id,
                &timestamp(value.occurred_at)?,
                &SystemTime::now(),
            ],
        )?;
        Ok(f64::from(get::<i32>(single(&rows)?, 0)?))
    }

    /// advance chronology only in the same transaction as the check-in and receipt
    fn update_terminal_entry(
        &mut self,
        subject: &str,
        terminal: &str,
        change: NativeTerminalEntryChanges,
    ) -> Result<(), PgError> {
        require_one(self.query(
            UPDATE_NATIVE_TERMINAL_ENTRY_SQL,
            &[
                &change.exited_at.map(timestamp).transpose()?,
                &timestamp(change.last_credited_at)?,
                &timestamp(change.last_observed_at)?,
                &SystemTime::now(),
                &subject,
                &terminal,
            ],
        )?)
    }
}
