//! Submit accepted demand-event plans through one injected prepared PostgreSQL boundary.

use demand_event_persist::Phase;

use crate::persistence::{
    demand_event_pg_params::{
        DemandEventPgParamError, DemandEventPgParams, encode_demand_event_write,
        encode_school_cleanup,
    },
    demand_event_pg_results::DemandEventPgTextResult,
    demand_event_school_cleanup_sql::{DemandEventSchoolCleanupRows, DemandEventSchoolCleanupSql},
    demand_event_write_sql::{DemandEventWriteRows, DemandEventWriteSql},
};

use super::{
    demand_event_serial_writer::{DemandEventSerialSqlPort, DemandEventSqlReceipt},
    school_break_refresh::SchoolBreakReceipt,
};

/// Describe the separated result contract for one accepted prepared statement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventPgPreparedExpectation {
    Write {
        phase: Phase,
        rows: DemandEventWriteRows,
    },
    Cleanup {
        rows: DemandEventSchoolCleanupRows,
    },
}

/// Couple exact encoded parameters with the result shape the driver must retain.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DemandEventPgPreparedRequest<'a> {
    pub params: DemandEventPgParams<'a>,
    pub expectation: DemandEventPgPreparedExpectation,
}

/// Transfer one opaque actor receipt without exposing or replaying its identity.
#[derive(Debug)]
pub enum DemandEventPgPreparedReceipt {
    Writer(DemandEventSqlReceipt),
    Cleanup(SchoolBreakReceipt),
}

/// Supply only clock sampling and prepared-statement submission.
pub trait DemandEventPgPreparedTransport {
    type Error: 'static;

    /// Sample the application clock used by the existing serial writer.
    fn now_millis(&mut self) -> i64;

    /// Take synchronous custody of one request and receipt for later delivery.
    ///
    /// `Ok(())` means the runtime copied or staged every borrowed request value and owns the
    /// receipt. Delivery must occur asynchronously after this call returns, without reentry.
    /// `Err` means a definite local refusal: no physical request was handed off and the receipt
    /// will never be delivered. An uncertain or already-accepted external outcome must remain on
    /// its exact pending or terminal delivery route instead of being returned as a refusal.
    fn start_prepared(
        &mut self,
        request: DemandEventPgPreparedRequest<'_>,
        receipt: DemandEventPgPreparedReceipt,
    ) -> Result<(), Self::Error>;
}

/// Preserve parameter projection separately from one runtime source failure.
#[derive(Debug, Eq, PartialEq)]
pub enum DemandEventPgPreparedError<E> {
    Encode(DemandEventPgParamError),
    Source(E),
}

/// Bind one injected prepared transport to the existing serial SQL port.
pub struct DemandEventPgPreparedPort<T> {
    transport: T,
}

impl<T> DemandEventPgPreparedPort<T> {
    /// Own one caller-selected transport handle without imposing sharing semantics.
    pub const fn new(transport: T) -> Self {
        // retain only injected transport ownership
        Self { transport }
    }

    /// Return the injected transport after the caller has retired this adapter.
    pub fn into_inner(self) -> T {
        // transfer transport after adapter retirement
        self.transport
    }
}

impl<T> DemandEventPgPreparedPort<T>
where
    T: DemandEventPgPreparedTransport,
{
    /// Encode and submit one accepted school cleanup without performing result work.
    pub(super) fn start_cleanup(
        &mut self,
        plan: DemandEventSchoolCleanupSql,
        receipt: SchoolBreakReceipt,
    ) -> Result<(), DemandEventPgPreparedError<T::Error>> {
        // encode before any transport handoff exists
        let expectation = DemandEventPgPreparedExpectation::Cleanup { rows: plan.rows };
        let params = encode_school_cleanup(&plan).map_err(DemandEventPgPreparedError::Encode)?;
        self.transport
            .start_prepared(
                DemandEventPgPreparedRequest {
                    params,
                    expectation,
                },
                DemandEventPgPreparedReceipt::Cleanup(receipt),
            )
            .map_err(DemandEventPgPreparedError::Source)
    }
}

impl<T> DemandEventSerialSqlPort for DemandEventPgPreparedPort<T>
where
    T: DemandEventPgPreparedTransport,
{
    type Error = DemandEventPgPreparedError<T::Error>;

    /// Delegate application-clock sampling to the injected runtime.
    fn now_millis(&mut self) -> i64 {
        // preserve the writer clock boundary
        self.transport.now_millis()
    }

    /// Encode and submit one accepted writer plan without reading its future result.
    fn start_demand_event_sql(
        &mut self,
        plan: DemandEventWriteSql<'_>,
        receipt: DemandEventSqlReceipt,
    ) -> Result<(), Self::Error> {
        // encode before any transport handoff exists
        let expectation = DemandEventPgPreparedExpectation::Write {
            phase: plan.phase,
            rows: plan.rows,
        };
        let params =
            encode_demand_event_write(&plan).map_err(DemandEventPgPreparedError::Encode)?;
        self.transport
            .start_prepared(
                DemandEventPgPreparedRequest {
                    params,
                    expectation,
                },
                DemandEventPgPreparedReceipt::Writer(receipt),
            )
            .map_err(DemandEventPgPreparedError::Source)
    }
}

/// Map one separated driver result lazily after the existing receipt gate passes.
pub fn map_prepared_reply<'result, E, Receive>(
    receive: Receive,
) -> impl FnOnce() -> Result<DemandEventPgTextResult<'result>, DemandEventPgPreparedError<E>>
where
    Receive: FnOnce() -> Result<DemandEventPgTextResult<'result>, E>,
{
    // defer source access until the receipt gate invokes it
    move || receive().map_err(DemandEventPgPreparedError::Source)
}
