//! Bind terminal-proof effects to prepared SQL on one borrowed receipt transaction.

extern crate alloc;

use alloc::vec::Vec;

use super::native_terminal_proof_effects::{
    NativeTerminalEntryChanges, NativeTerminalExitChanges, NativeTerminalProofWriteTransaction,
    NewNativeTerminalCheckin,
};
use crate::persistence::{
    native_enrollment_sql::{NativeEnrollmentModelClock, NativeEnrollmentSubject},
    native_terminal_proof_write_sql::{
        NativeTerminalProofTerminalId, NativeTerminalProofWritePlan, native_terminal_checkin_plan,
        native_terminal_entry_plan, native_terminal_exit_plan,
    },
};

/// Execute one typed terminal-proof plan on the caller's existing transaction.
pub trait NativeTerminalProofWriteSqlDriver {
    type Error;
    type Transaction: ?Sized;

    /// Return the primary keys emitted by the plan's exact `RETURNING` clause.
    fn execute(
        &mut self,
        transaction: &mut Self::Transaction,
        plan: NativeTerminalProofWritePlan<'_>,
    ) -> Result<Vec<i32>, Self::Error>;
}

/// Sample the application wall clock used by one Sequelize model write.
pub trait NativeTerminalProofWriteModelClock {
    type Error;

    /// Produce one separately sampled model timestamp for the next prepared write.
    fn sample_model_clock(&mut self) -> Result<NativeEnrollmentModelClock, Self::Error>;
}

/// Preserve clock, driver and row-contract failures without owning rollback.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeTerminalProofWriteSqlAdapterError<DriverError, ClockError> {
    Clock(ClockError),
    Driver(DriverError),
    UnexpectedRowCount(usize),
    InvalidReturnedId(i32),
}

/// Own the SQL and clock ports while borrowing exactly one outer receipt transaction.
pub struct NativeTerminalProofWriteSqlAdapter<'transaction, Driver, Clock>
where
    Driver: NativeTerminalProofWriteSqlDriver,
{
    transaction: &'transaction mut Driver::Transaction,
    driver: Driver,
    clock: Clock,
}

impl<'transaction, Driver, Clock> NativeTerminalProofWriteSqlAdapter<'transaction, Driver, Clock>
where
    Driver: NativeTerminalProofWriteSqlDriver,
{
    /// Bind an existing receipt transaction without opening, committing or rolling it back.
    pub const fn new(
        transaction: &'transaction mut Driver::Transaction,
        driver: Driver,
        clock: Clock,
    ) -> Self {
        Self {
            transaction,
            driver,
            clock,
        }
    }

    /// Recover all three exact components after the bounded proof effects finish.
    pub fn into_parts(self) -> (&'transaction mut Driver::Transaction, Driver, Clock) {
        (self.transaction, self.driver, self.clock)
    }
}

impl<'transaction, Driver, Clock> NativeTerminalProofWriteTransaction
    for NativeTerminalProofWriteSqlAdapter<'transaction, Driver, Clock>
where
    Driver: NativeTerminalProofWriteSqlDriver,
    Clock: NativeTerminalProofWriteModelClock,
{
    type Error = NativeTerminalProofWriteSqlAdapterError<Driver::Error, Clock::Error>;

    /// Update only the already held terminal-presence exit fields.
    fn update_terminal_exit(
        &mut self,
        subject: &str,
        terminal_id: &str,
        changes: NativeTerminalExitChanges,
    ) -> Result<(), Self::Error> {
        let model_clock = self
            .clock
            .sample_model_clock()
            .map_err(NativeTerminalProofWriteSqlAdapterError::Clock)?;
        let plan = native_terminal_exit_plan(
            NativeEnrollmentSubject::new(subject),
            NativeTerminalProofTerminalId::new(terminal_id),
            changes.exited_at,
            changes.last_observed_at,
            model_clock,
        );
        execute_exactly_one(&mut self.driver, self.transaction, plan).map(|_| ())
    }

    /// Insert one terminal check-in using an independent model-clock sample.
    fn insert_terminal_checkin(
        &mut self,
        checkin: NewNativeTerminalCheckin<'_>,
    ) -> Result<f64, Self::Error> {
        let model_clock = self
            .clock
            .sample_model_clock()
            .map_err(NativeTerminalProofWriteSqlAdapterError::Clock)?;
        let plan = native_terminal_checkin_plan(
            NativeEnrollmentSubject::new(checkin.subject),
            NativeTerminalProofTerminalId::new(checkin.terminal_id),
            checkin.occurred_at,
            model_clock,
        );
        let checkin_id = execute_exactly_one(&mut self.driver, self.transaction, plan)?;
        // only the source check-in result is normalized to a positive receipt identity
        if checkin_id <= 0 {
            return Err(NativeTerminalProofWriteSqlAdapterError::InvalidReturnedId(
                checkin_id,
            ));
        }
        Ok(f64::from(checkin_id))
    }

    /// Advance the held presence only after the check-in insert returns one valid identity.
    fn update_terminal_entry(
        &mut self,
        subject: &str,
        terminal_id: &str,
        changes: NativeTerminalEntryChanges,
    ) -> Result<(), Self::Error> {
        let model_clock = self
            .clock
            .sample_model_clock()
            .map_err(NativeTerminalProofWriteSqlAdapterError::Clock)?;
        let plan = native_terminal_entry_plan(
            NativeEnrollmentSubject::new(subject),
            NativeTerminalProofTerminalId::new(terminal_id),
            changes.exited_at,
            changes.last_credited_at,
            changes.last_observed_at,
            model_clock,
        );
        execute_exactly_one(&mut self.driver, self.transaction, plan).map(|_| ())
    }
}

/// Execute one plan and reject absence or ambiguous returned-row cardinality.
fn execute_exactly_one<Driver, ClockError>(
    driver: &mut Driver,
    transaction: &mut Driver::Transaction,
    plan: NativeTerminalProofWritePlan<'_>,
) -> Result<i32, NativeTerminalProofWriteSqlAdapterError<Driver::Error, ClockError>>
where
    Driver: NativeTerminalProofWriteSqlDriver,
{
    let rows = driver
        .execute(transaction, plan)
        .map_err(NativeTerminalProofWriteSqlAdapterError::Driver)?;
    // zero and multiple returned identities both violate the plan contract
    if !plan.rows().accepts(rows.len()) {
        return Err(NativeTerminalProofWriteSqlAdapterError::UnexpectedRowCount(
            rows.len(),
        ));
    }
    Ok(rows[0])
}

#[cfg(test)]
#[path = "native_terminal_proof_write_sql_adapter_tests.rs"]
mod tests;
