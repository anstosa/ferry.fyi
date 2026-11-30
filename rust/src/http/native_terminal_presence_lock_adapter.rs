//! Materialize and lock one terminal presence on the caller-held receipt transaction.

extern crate alloc;

use alloc::vec::Vec;

use crate::persistence::{
    native_enrollment_sql::{NativeEnrollmentModelClock, NativeEnrollmentSubject},
    native_terminal_presence_lock_sql::{
        NativeTerminalPresenceLockPlan, NativeTerminalPresenceRowId,
        NativeTerminalPresenceTerminalId, StoredNativeTerminalPresenceRow,
        native_terminal_presence_insert_plan, native_terminal_presence_lock_plan,
        native_terminal_presence_lookup_plan,
    },
};

/// Execute exact presence plans without opening or replacing the receipt transaction.
pub trait NativeTerminalPresenceLockSqlDriver {
    type Error;
    type Transaction: ?Sized;

    /// Return only rows emitted by the supplied typed plan.
    fn execute(
        &mut self,
        transaction: &mut Self::Transaction,
        plan: NativeTerminalPresenceLockPlan<'_>,
    ) -> Result<Vec<StoredNativeTerminalPresenceRow>, Self::Error>;
}

/// Sample the application wall clock only when a missing row must be inserted.
pub trait NativeTerminalPresenceLockModelClock {
    type Error;

    /// Produce one model timestamp shared by the insert's created and updated fields.
    fn sample_model_clock(&mut self) -> Result<NativeEnrollmentModelClock, Self::Error>;
}

/// Identify the precise source phase that rejected driver evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalPresenceLockPhase {
    Lookup,
    Insert,
    ConflictLookup,
    Lock,
}

/// Preserve failures for the outer receipt transaction's rollback owner.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeTerminalPresenceLockAdapterError<DriverError, ClockError> {
    Clock(ClockError),
    Driver {
        phase: NativeTerminalPresenceLockPhase,
        error: DriverError,
    },
    UnexpectedRowCount {
        phase: NativeTerminalPresenceLockPhase,
        actual: usize,
    },
    MissingConflictRecovery,
    IdentityMismatch(NativeTerminalPresenceLockPhase),
    LockedRowMismatch,
}

/// Distinguish final lock evidence from rows observed before `FOR UPDATE`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LockedNativeTerminalPresence {
    row: StoredNativeTerminalPresenceRow,
}

impl LockedNativeTerminalPresence {
    /// Return the exact locked primary key for downstream write assertions.
    pub const fn id(&self) -> NativeTerminalPresenceRowId {
        self.row.id
    }

    /// Return the unchanged authenticated subject.
    pub fn subject(&self) -> &str {
        &self.row.subject
    }

    /// Return the unchanged candidate terminal identifier.
    pub fn terminal_id(&self) -> &str {
        &self.row.terminal_id
    }

    /// Return the persisted exit chronology under the held lock.
    pub const fn exited_at(&self) -> Option<i64> {
        match self.row.exited_at {
            Some(value) => Some(value.get()),
            None => None,
        }
    }

    /// Return the persisted credit chronology under the held lock.
    pub const fn last_credited_at(&self) -> Option<i64> {
        match self.row.last_credited_at {
            Some(value) => Some(value.get()),
            None => None,
        }
    }

    /// Return the persisted observation chronology under the held lock.
    pub const fn last_observed_at(&self) -> Option<i64> {
        match self.row.last_observed_at {
            Some(value) => Some(value.get()),
            None => None,
        }
    }
}

/// Own SQL and clock ports while accepting the exact outer transaction per call.
pub struct NativeTerminalPresenceLockAdapter<Driver, Clock> {
    driver: Driver,
    clock: Clock,
}

impl<Driver, Clock> NativeTerminalPresenceLockAdapter<Driver, Clock> {
    /// Construct an inert adapter that owns no transaction lifecycle.
    pub const fn new(driver: Driver, clock: Clock) -> Self {
        Self { driver, clock }
    }

    /// Recover both ports after the bounded materialization attempt.
    pub fn into_parts(self) -> (Driver, Clock) {
        (self.driver, self.clock)
    }
}

impl<Driver, Clock> NativeTerminalPresenceLockAdapter<Driver, Clock>
where
    Driver: NativeTerminalPresenceLockSqlDriver,
    Clock: NativeTerminalPresenceLockModelClock,
{
    /// Find or create the exact candidate presence, then reload its primary key under lock.
    pub fn materialize_and_lock(
        &mut self,
        transaction: &mut Driver::Transaction,
        subject: &str,
        terminal_id: &str,
    ) -> Result<
        LockedNativeTerminalPresence,
        NativeTerminalPresenceLockAdapterError<Driver::Error, Clock::Error>,
    > {
        let subject_value = NativeEnrollmentSubject::new(subject);
        let terminal_value = NativeTerminalPresenceTerminalId::new(terminal_id);
        let lookup = native_terminal_presence_lookup_plan(subject_value, terminal_value);
        let initial = execute_phase(
            &mut self.driver,
            transaction,
            lookup,
            NativeTerminalPresenceLockPhase::Lookup,
        )?;
        let selected = match only_row(initial) {
            Some(row) => {
                verify_identity(
                    &row,
                    subject,
                    terminal_id,
                    NativeTerminalPresenceLockPhase::Lookup,
                )?;
                row
            }
            None => {
                let model_clock = self
                    .clock
                    .sample_model_clock()
                    .map_err(NativeTerminalPresenceLockAdapterError::Clock)?;
                let insert = native_terminal_presence_insert_plan(
                    subject_value,
                    terminal_value,
                    model_clock,
                );
                let inserted = execute_phase(
                    &mut self.driver,
                    transaction,
                    insert,
                    NativeTerminalPresenceLockPhase::Insert,
                )?;
                match only_row(inserted) {
                    Some(row) => {
                        verify_identity(
                            &row,
                            subject,
                            terminal_id,
                            NativeTerminalPresenceLockPhase::Insert,
                        )?;
                        row
                    }
                    None => {
                        let conflict_lookup =
                            native_terminal_presence_lookup_plan(subject_value, terminal_value);
                        let recovered = execute_phase(
                            &mut self.driver,
                            transaction,
                            conflict_lookup,
                            NativeTerminalPresenceLockPhase::ConflictLookup,
                        )?;
                        let row = only_row(recovered).ok_or(
                            NativeTerminalPresenceLockAdapterError::MissingConflictRecovery,
                        )?;
                        verify_identity(
                            &row,
                            subject,
                            terminal_id,
                            NativeTerminalPresenceLockPhase::ConflictLookup,
                        )?;
                        row
                    }
                }
            }
        };
        let expected_id = selected.id;
        let lock = native_terminal_presence_lock_plan(expected_id, subject_value, terminal_value);
        let locked = execute_phase(
            &mut self.driver,
            transaction,
            lock,
            NativeTerminalPresenceLockPhase::Lock,
        )?;
        let Some(row) = only_row(locked) else {
            // keep the mandatory reload failure typed even if cardinality validation changes
            return Err(NativeTerminalPresenceLockAdapterError::UnexpectedRowCount {
                phase: NativeTerminalPresenceLockPhase::Lock,
                actual: 0,
            });
        };
        // never accept a driver that substitutes a different primary key or identity
        if row.id != expected_id || row.subject != subject || row.terminal_id != terminal_id {
            return Err(NativeTerminalPresenceLockAdapterError::LockedRowMismatch);
        }
        Ok(LockedNativeTerminalPresence { row })
    }
}

/// Execute one source phase and enforce its declared cardinality before inspection.
fn execute_phase<Driver, ClockError>(
    driver: &mut Driver,
    transaction: &mut Driver::Transaction,
    plan: NativeTerminalPresenceLockPlan<'_>,
    phase: NativeTerminalPresenceLockPhase,
) -> Result<
    Vec<StoredNativeTerminalPresenceRow>,
    NativeTerminalPresenceLockAdapterError<Driver::Error, ClockError>,
>
where
    Driver: NativeTerminalPresenceLockSqlDriver,
{
    let expected = plan.rows();
    let rows = driver
        .execute(transaction, plan)
        .map_err(|error| NativeTerminalPresenceLockAdapterError::Driver { phase, error })?;
    // every ambiguous or missing mandatory result aborts the outer receipt transaction
    if !expected.accepts(rows.len()) {
        return Err(NativeTerminalPresenceLockAdapterError::UnexpectedRowCount {
            phase,
            actual: rows.len(),
        });
    }
    Ok(rows)
}

/// Extract a bounded optional row without changing its source order.
fn only_row(
    mut rows: Vec<StoredNativeTerminalPresenceRow>,
) -> Option<StoredNativeTerminalPresenceRow> {
    rows.pop()
}

/// Reject any row that was not produced by the exact scoped identity selector.
fn verify_identity<DriverError, ClockError>(
    row: &StoredNativeTerminalPresenceRow,
    subject: &str,
    terminal_id: &str,
    phase: NativeTerminalPresenceLockPhase,
) -> Result<(), NativeTerminalPresenceLockAdapterError<DriverError, ClockError>> {
    // driver decoding cannot widen the authenticated subject or candidate terminal
    if row.subject != subject || row.terminal_id != terminal_id {
        return Err(NativeTerminalPresenceLockAdapterError::IdentityMismatch(
            phase,
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "native_terminal_presence_lock_adapter_tests.rs"]
mod tests;
