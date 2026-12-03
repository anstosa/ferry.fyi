//! Route the current and historical config loaders to distinct read-only database owners.

use super::native_terminal_config_loader::{
    CurrentNativeTerminalConfigQuery, NativeTerminalConfigGenerationReader,
    NativeTerminalConfigOrder, NativeTerminalConfigReader, StoredNativeTerminalConfigRow,
};
use crate::persistence::{
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    native_terminal_config_read_sql::{
        NativeTerminalConfigGeneration, NativeTerminalConfigReadPlan,
        current_native_terminal_config_plan, historical_native_terminal_config_plan,
    },
};

/// Supply separate read paths for current config and an already-held receipt transaction.
pub trait NativeTerminalConfigSqlDriver {
    type Error;
    type Transaction: ?Sized;

    /// Execute only the current independent read using the supplied typed statement and bind.
    fn current_rows(
        &mut self,
        plan: NativeTerminalConfigReadPlan,
    ) -> Result<Vec<StoredNativeTerminalConfigRow>, Self::Error>;

    /// Execute the exact historical read on the caller-supplied receipt transaction.
    fn historical_rows(
        &mut self,
        transaction: &mut Self::Transaction,
        plan: NativeTerminalConfigReadPlan,
    ) -> Result<Vec<StoredNativeTerminalConfigRow>, Self::Error>;
}

/// Keep read failures and impossible row counts opaque to the loader's caller.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeTerminalConfigSqlAdapterError<E> {
    InvalidBind,
    Driver(E),
    MultipleRows,
}

/// Own one driver without constructing or retaining another database transaction.
pub struct NativeTerminalConfigSqlAdapter<D> {
    driver: D,
}

impl<D> NativeTerminalConfigSqlAdapter<D> {
    /// Bind the supplied database reader without opening a connection.
    pub const fn new(driver: D) -> Self {
        Self { driver }
    }

    /// Recover the exact driver after the bounded read.
    pub fn into_driver(self) -> D {
        self.driver
    }
}

impl<D: NativeTerminalConfigSqlDriver> NativeTerminalConfigReader
    for NativeTerminalConfigSqlAdapter<D>
{
    type Error = NativeTerminalConfigSqlAdapterError<D::Error>;

    /// Load only the latest active generation for this supplied database time.
    fn find_latest_active(
        &mut self,
        query: CurrentNativeTerminalConfigQuery,
    ) -> Result<Option<StoredNativeTerminalConfigRow>, Self::Error> {
        let timestamp = EnrollmentCleanupDateMilliseconds::new(query.activated_at_lte.get())
            .ok_or(NativeTerminalConfigSqlAdapterError::InvalidBind)?;
        // keep routing exhaustive if the loader ever grows another ordering
        let plan = match query.order {
            NativeTerminalConfigOrder::ConfigGenerationDescending => {
                current_native_terminal_config_plan(timestamp)
            }
        };
        let rows = self
            .driver
            .current_rows(plan)
            .map_err(NativeTerminalConfigSqlAdapterError::Driver)?;
        at_most_one(rows)
    }
}

impl<D: NativeTerminalConfigSqlDriver> NativeTerminalConfigGenerationReader
    for NativeTerminalConfigSqlAdapter<D>
{
    type Error = NativeTerminalConfigSqlAdapterError<D::Error>;
    type Transaction = D::Transaction;

    /// Bind one exact historical generation without opening a replacement transaction.
    fn find_by_primary_generation(
        &mut self,
        generation: u64,
        transaction: &mut Self::Transaction,
    ) -> Result<Option<StoredNativeTerminalConfigRow>, Self::Error> {
        let generation = NativeTerminalConfigGeneration::new(generation)
            .ok_or(NativeTerminalConfigSqlAdapterError::InvalidBind)?;
        let rows = self
            .driver
            .historical_rows(
                transaction,
                historical_native_terminal_config_plan(generation),
            )
            .map_err(NativeTerminalConfigSqlAdapterError::Driver)?;
        at_most_one(rows)
    }
}

/// Decode zero rows as absence and never silently choose among ambiguous results.
fn at_most_one<E>(
    mut rows: Vec<StoredNativeTerminalConfigRow>,
) -> Result<Option<StoredNativeTerminalConfigRow>, NativeTerminalConfigSqlAdapterError<E>> {
    // both prepared statement contracts permit zero or exactly one row, never more
    if rows.len() > 1 {
        return Err(NativeTerminalConfigSqlAdapterError::MultipleRows);
    }
    Ok(rows.pop())
}

#[cfg(test)]
#[path = "native_terminal_config_sql_adapter_tests.rs"]
mod tests;
