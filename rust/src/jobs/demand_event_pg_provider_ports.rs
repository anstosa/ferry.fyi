//! Adapt demand-event source ports to the shared prepared PostgreSQL boundary.

use sports_schedule::{Row, Team};

use crate::persistence::demand_event_school_cleanup_sql::DemandEventSchoolCleanupSql;

use super::{
    demand_event_pg_prepared_port::{
        DemandEventPgPreparedError, DemandEventPgPreparedPort, DemandEventPgPreparedTransport,
    },
    major_sports_refresh::{
        MajorSportsHttpReceipt, MajorSportsPersistReceipt, MajorSportsPort, MajorSportsRequest,
    },
    school_break_refresh::{SchoolBreakPort, SchoolBreakReceipt, SchoolBreakRequest},
};

/// Hold one source boundary beside the prepared adapter used by school cleanup.
pub struct DemandEventPgProviderPort<P, T> {
    provider: P,
    prepared: DemandEventPgPreparedPort<T>,
}

/// Name the common adapter when it is used by the school-break branch.
pub type SchoolBreakPgPort<P, T> = DemandEventPgProviderPort<P, T>;

/// Name the common adapter when it is used by the major-sports branch.
pub type MajorSportsPgPort<P, T> = DemandEventPgProviderPort<P, T>;

/// Supply only the school source and staging effects used by the prepared wrapper.
pub trait SchoolBreakSourcePort {
    type Error: 'static;

    /// Hand one exact official-page request to the source runtime.
    fn start_html(
        &mut self,
        request: SchoolBreakRequest<'_>,
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error>;

    /// Preserve the existing warning for an unavailable official page.
    fn warn_unavailable(&mut self, year: i32, url: &str, status: u16);

    /// Stage ordered rows and their receipt without starting database work.
    fn start_persist(
        &mut self,
        rows: &[demand_event_persist::Event<'_>],
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error>;
}

impl<P> SchoolBreakSourcePort for P
where
    P: SchoolBreakPort,
{
    type Error = P::Error;

    /// Reuse an accepted school port's unchanged raw HTTP handoff.
    fn start_html(
        &mut self,
        request: SchoolBreakRequest<'_>,
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error> {
        SchoolBreakPort::start_html(self, request, receipt)
    }

    /// Reuse an accepted school port's unchanged warning boundary.
    fn warn_unavailable(&mut self, year: i32, url: &str, status: u16) {
        SchoolBreakPort::warn_unavailable(self, year, url, status);
    }

    /// Reuse an accepted school port's staging-only persistence boundary.
    fn start_persist(
        &mut self,
        rows: &[demand_event_persist::Event<'_>],
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error> {
        SchoolBreakPort::start_persist(self, rows, receipt)
    }
}

impl<P, T> DemandEventPgProviderPort<P, T> {
    /// Keep caller-selected source and database handles without adding sharing semantics.
    pub const fn new(provider: P, prepared: DemandEventPgPreparedPort<T>) -> Self {
        Self { provider, prepared }
    }

    /// Borrow the unchanged source boundary for trace or runtime integration.
    pub const fn provider(&self) -> &P {
        &self.provider
    }

    /// Mutably borrow the unchanged source boundary without bypassing its trait contract.
    pub const fn provider_mut(&mut self) -> &mut P {
        &mut self.provider
    }

    /// Borrow the shared prepared adapter retained for school cleanup.
    pub const fn prepared(&self) -> &DemandEventPgPreparedPort<T> {
        &self.prepared
    }

    /// Mutably borrow the typed prepared adapter retained for school cleanup.
    pub const fn prepared_mut(&mut self) -> &mut DemandEventPgPreparedPort<T> {
        &mut self.prepared
    }

    /// Return both caller-selected boundaries after retiring this adapter.
    pub fn into_parts(self) -> (P, DemandEventPgPreparedPort<T>) {
        (self.provider, self.prepared)
    }
}

impl<P, T> SchoolBreakPort for DemandEventPgProviderPort<P, T>
where
    T: DemandEventPgPreparedTransport,
    P: SchoolBreakSourcePort<Error = T::Error>,
{
    type Error = DemandEventPgPreparedError<T::Error>;

    /// Preserve the raw official-page handoff and map only its source failure.
    fn start_html(
        &mut self,
        request: SchoolBreakRequest<'_>,
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error> {
        SchoolBreakSourcePort::start_html(&mut self.provider, request, receipt)
            .map_err(DemandEventPgPreparedError::Source)
    }

    /// Preserve the existing unsuccessful-response warning boundary unchanged.
    fn warn_unavailable(&mut self, year: i32, url: &str, status: u16) {
        SchoolBreakSourcePort::warn_unavailable(&mut self.provider, year, url, status);
    }

    /// Route cleanup only through the shared prepared adapter.
    fn start_cleanup(
        &mut self,
        plan: DemandEventSchoolCleanupSql,
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error> {
        self.prepared.start_cleanup(plan, receipt)
    }

    /// Preserve staging of ordered school rows without starting database work.
    fn start_persist(
        &mut self,
        rows: &[demand_event_persist::Event<'_>],
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error> {
        SchoolBreakSourcePort::start_persist(&mut self.provider, rows, receipt)
            .map_err(DemandEventPgPreparedError::Source)
    }
}

impl<P, T> MajorSportsPort for DemandEventPgProviderPort<P, T>
where
    T: DemandEventPgPreparedTransport,
    P: MajorSportsPort<Error = T::Error>,
{
    type Error = DemandEventPgPreparedError<T::Error>;

    /// Preserve the source clock used by the accepted sports projection.
    fn now_millis(&mut self) -> i64 {
        self.provider.now_millis()
    }

    /// Preserve the raw provider handoff and map only its source failure.
    fn start_json(
        &mut self,
        request: MajorSportsRequest<'_>,
        receipt: MajorSportsHttpReceipt,
    ) -> Result<(), Self::Error> {
        self.provider
            .start_json(request, receipt)
            .map_err(DemandEventPgPreparedError::Source)
    }

    /// Preserve the existing per-team warning boundary unchanged.
    fn warn(&mut self, team: Team, message: &str) {
        self.provider.warn(team, message);
    }

    /// Preserve staging of ordered sports rows without starting database work.
    fn start_persist(
        &mut self,
        rows: &[Row],
        receipt: MajorSportsPersistReceipt,
    ) -> Result<(), Self::Error> {
        self.provider
            .start_persist(rows, receipt)
            .map_err(DemandEventPgPreparedError::Source)
    }

    /// Keep source rendering canonical and local encoding diagnostics value-free.
    fn render_error(&self, error: &Self::Error) -> String {
        // only local encoding errors bypass the source runtime's canonical renderer
        match error {
            DemandEventPgPreparedError::Encode(source) => {
                format!("local demand-event PostgreSQL parameter encoding failed: {source:?}")
            }
            DemandEventPgPreparedError::Source(source) => self.provider.render_error(source),
        }
    }
}

/// Map one provider outcome only when the accepted delivery gate invokes it.
pub fn map_provider_reply<V, E, Receive>(
    receive: Receive,
) -> impl FnOnce() -> Result<V, DemandEventPgPreparedError<E>>
where
    Receive: FnOnce() -> Result<V, E>,
{
    move || receive().map_err(DemandEventPgPreparedError::Source)
}
