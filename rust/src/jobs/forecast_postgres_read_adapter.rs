//! Drive the source forecast reads with typed PostgreSQL queries and response custody.

use std::future::Future;

use crate::{
    contract::Crossing,
    jobs::{
        forecast_historical_sample_preparation::ForecastHistoricalComparableObservation,
        forecast_postgres_crossing::{
            ForecastPostgresCrossingError, ForecastPostgresCrossingRow,
            decode_forecast_postgres_crossing,
        },
        forecast_postgres_environment_rows::{
            ForecastPostgresTideRow, ForecastPostgresWeatherRow, ForecastPostgresWeatherRuleRow,
        },
        forecast_postgres_optional_rows::{
            ForecastPostgresCalibrationRow, ForecastPostgresCountRow, ForecastPostgresDemandRow,
            ForecastPostgresOptionalError, ForecastPostgresRangeRow,
            decode_forecast_postgres_calibration_rows, decode_forecast_postgres_demand_rows,
            decode_forecast_postgres_history_count, decode_forecast_postgres_history_maximum,
            decode_forecast_postgres_history_minimum,
        },
        forecast_postgres_query::{
            ForecastPostgresQuery, ForecastPostgresQueryError, ForecastPostgresQueryInput,
            ForecastPostgresQueryKind, build_forecast_postgres_query,
        },
        forecast_postgres_raw_custody::{
            ForecastPostgresRawCustodyError, ForecastPostgresRawObservations,
            ForecastPostgresRawPublisher, new_forecast_postgres_raw_custody,
        },
        forecast_schedule_read_prepare::{
            DemandEventsReadRequest, ForecastCalibrationReadValue, ForecastCalibrationsReadRequest,
            ForecastReadDatabaseError, ForecastScheduleReadPort, HistoricalCrossingsReadRequest,
            OptionalForecastReadDiagnostic, RemainingHistoricalReadCustody,
            RequiredHistoricalReadFailure, RequiredHistoricalReadFirstFailure,
            RequiredHistoricalReadSettlement, RequiredHistoricalReadValues,
            RouteHistoryCountReadRequest, RouteHistoryMaximumReadRequest,
            RouteHistoryMinimumReadRequest,
        },
        forecast_source_demand_calendar::DemandCalendarEvent,
    },
};

use ForecastPostgresQueryKind as QueryKind;

/// Preserve each result shape before applying the source model projection.
#[derive(Debug)]
pub enum ForecastPostgresQueryRows {
    Crossings(Vec<ForecastPostgresCrossingRow>),
    Count(Vec<ForecastPostgresCountRow>),
    Range(Vec<ForecastPostgresRangeRow>),
    DemandEvents(Vec<ForecastPostgresDemandRow>),
    Calibrations(Vec<ForecastPostgresCalibrationRow>),
    WeatherForecasts(Vec<ForecastPostgresWeatherRow>),
    WeatherRules(Vec<ForecastPostgresWeatherRuleRow>),
    TideForecasts(Vec<ForecastPostgresTideRow>),
}

/// Retain only the driver parent code on the source optional-migration boundary.
#[derive(Debug, PartialEq)]
pub struct ForecastPostgresDriverError<E> {
    pub source: E,
    pub parent_sqlstate: Option<String>,
}

/// Borrow one pending query without changing its ownership.
pub struct ForecastPostgresWaiting<'a, H> {
    pub kind: QueryKind,
    pub handle: &'a H,
}

/// Carry one report from the shared PostgreSQL completion dispatcher.
pub struct ForecastPostgresCompletion<E> {
    pub kind: QueryKind,
    pub result: Result<ForecastPostgresQueryRows, ForecastPostgresDriverError<E>>,
}

/// Supply wire effects without connecting, selecting an executor, or choosing a driver here.
pub trait ForecastPostgresReadTransport {
    type Pending;
    type Error;

    /// Start one independent prepared query and register its own settlement listener.
    fn start_forecast_query(&mut self, query: ForecastPostgresQuery) -> Self::Pending;

    /// Await one nonempty delivery of model results before source promise reactions resume.
    /// Keep the source arrival order and do not coalesce separately visible deliveries.
    fn observe_forecast_turn<'a>(
        &'a mut self,
        waiting: &'a [ForecastPostgresWaiting<'a, Self::Pending>],
    ) -> impl Future<Output = Vec<ForecastPostgresCompletion<Self::Error>>> + 'a;

    /// Transfer a sibling to its registered listener without cancelling the underlying query.
    fn retain_forecast_query(&mut self, kind: QueryKind, pending: Self::Pending);
}

/// Preserve a single-read delivery fault independently of its caller's phase.
pub(super) enum ForecastPostgresSingleError<E> {
    Driver(ForecastPostgresDriverError<E>),
    EmptyDelivery,
    UnknownCompletion(QueryKind),
}

/// Drain one delivery and retain the handle only if its response has not arrived.
pub(super) async fn observe_forecast_single<P: ForecastPostgresReadTransport>(
    port: &mut P,
    kind: QueryKind,
    handle: P::Pending,
) -> Result<ForecastPostgresQueryRows, ForecastPostgresSingleError<P::Error>> {
    let waiting = [ForecastPostgresWaiting {
        kind,
        handle: &handle,
    }];
    let events = port.observe_forecast_turn(&waiting).await;
    let mut matched = None;
    let mut fault = None;
    // drain the delivery even when it contains a foreign or duplicate response
    for event in events {
        // a valid completion consumes the handle exactly once
        if event.kind == kind && matched.is_none() {
            matched = Some(event.result);
        } else if fault.is_none() {
            fault = Some(event.kind);
        }
    }
    // no delivered response means the original listener still owns an active request
    if matched.is_none() {
        port.retain_forecast_query(kind, handle);
    }
    // a protocol fault takes precedence over an unusable mixed response
    if let Some(kind) = fault {
        return Err(ForecastPostgresSingleError::UnknownCompletion(kind));
    }
    matched
        .ok_or(ForecastPostgresSingleError::EmptyDelivery)?
        .map_err(ForecastPostgresSingleError::Driver)
}

/// Keep adapter and transport invariant failures distinct from source SQLSTATE failures.
#[derive(Debug, PartialEq)]
pub enum ForecastPostgresAdapterError<E> {
    Query(ForecastPostgresQueryError),
    Driver(E),
    Crossing {
        index: usize,
        error: ForecastPostgresCrossingError,
    },
    Optional(ForecastPostgresOptionalError),
    RawCustody(ForecastPostgresRawCustodyError),
    WrongRows(QueryKind),
    EmptyDelivery,
    UnknownCompletion(QueryKind),
    IncompleteHistory,
}

/// Keep locally rejected starts in their original group until settlement.
pub struct ForecastPostgresPending<H> {
    kind: QueryKind,
    start: Result<H, ForecastPostgresQueryError>,
}

/// Own the typed route queries and one private historical observation handoff.
pub struct ForecastPostgresScheduleReadAdapter<'a, P> {
    port: &'a mut P,
    raw: ForecastPostgresRawPublisher,
}

/// Build the two halves of the real adapter together so they cannot silently diverge.
pub fn bind_forecast_postgres_reads<P, D: FnMut(OptionalForecastReadDiagnostic)>(
    transport: &mut P,
    diagnostic: D,
) -> (
    ForecastPostgresScheduleReadAdapter<'_, P>,
    ForecastPostgresRawObservations<D>,
) {
    let (raw, observations) = new_forecast_postgres_raw_custody(diagnostic);
    (
        ForecastPostgresScheduleReadAdapter {
            port: transport,
            raw,
        },
        observations,
    )
}

type ReadError<E> = ForecastReadDatabaseError<ForecastPostgresAdapterError<E>>;

/// An adapter failure never impersonates a parent PostgreSQL SQLSTATE.
fn held<E>(source: ForecastPostgresAdapterError<E>) -> ReadError<E> {
    ForecastReadDatabaseError {
        source,
        parent_sqlstate: None,
    }
}

/// Move the source parent code without promoting any other driver code.
fn driver_error<E>(error: ForecastPostgresDriverError<E>) -> ReadError<E> {
    ForecastReadDatabaseError {
        source: ForecastPostgresAdapterError::Driver(error.source),
        parent_sqlstate: error.parent_sqlstate,
    }
}

#[derive(Default)]
struct HistoricalReady {
    crossings: Vec<Crossing>,
    observations: Vec<ForecastHistoricalComparableObservation>,
    count: Option<f64>,
    minimum: Option<Option<f64>>,
    maximum: Option<Option<f64>>,
}

impl HistoricalReady {
    /// Lower only the expected result shape and preserve the database row order.
    fn observe<E>(
        &mut self,
        kind: QueryKind,
        rows: ForecastPostgresQueryRows,
    ) -> Result<(), ReadError<E>> {
        match (kind, rows) {
            (QueryKind::HistoricalCrossings, ForecastPostgresQueryRows::Crossings(rows)) => {
                self.crossings.reserve(rows.len());
                self.observations.reserve(rows.len());
                // each canonical occurrence and its raw observation stay in one source position
                for (index, row) in rows.into_iter().enumerate() {
                    let decoded = decode_forecast_postgres_crossing(row).map_err(|error| {
                        held(ForecastPostgresAdapterError::Crossing { index, error })
                    })?;
                    self.crossings.push(decoded.crossing);
                    self.observations.push(decoded.observation);
                }
            }
            (QueryKind::HistoryCount, ForecastPostgresQueryRows::Count(rows)) => {
                self.count = Some(
                    decode_forecast_postgres_history_count(&rows)
                        .map_err(|error| held(ForecastPostgresAdapterError::Optional(error)))?,
                );
            }
            (QueryKind::HistoryMinimum, ForecastPostgresQueryRows::Range(rows)) => {
                self.minimum = Some(
                    decode_forecast_postgres_history_minimum(&rows)
                        .map_err(|error| held(ForecastPostgresAdapterError::Optional(error)))?,
                );
            }
            (QueryKind::HistoryMaximum, ForecastPostgresQueryRows::Range(rows)) => {
                self.maximum = Some(
                    decode_forecast_postgres_history_maximum(&rows)
                        .map_err(|error| held(ForecastPostgresAdapterError::Optional(error)))?,
                );
            }
            _ => return Err(held(ForecastPostgresAdapterError::WrongRows(kind))),
        }
        Ok(())
    }
}

impl<P: ForecastPostgresReadTransport> ForecastScheduleReadPort
    for ForecastPostgresScheduleReadAdapter<'_, P>
{
    type Crossing = Crossing;
    type DemandEvent = DemandCalendarEvent;
    type CalibrationValue = Option<f64>;
    type Error = ForecastPostgresAdapterError<P::Error>;
    type HistoricalCrossingsHandle = ForecastPostgresPending<P::Pending>;
    type RouteHistoryCountHandle = ForecastPostgresPending<P::Pending>;
    type RouteHistoryMinimumHandle = ForecastPostgresPending<P::Pending>;
    type RouteHistoryMaximumHandle = ForecastPostgresPending<P::Pending>;
    type DemandEventsHandle = ForecastPostgresPending<P::Pending>;
    type ForecastCalibrationsHandle = ForecastPostgresPending<P::Pending>;

    /// Start the bounded, unordered crossing scan.
    fn start_historical_crossings(
        &mut self,
        request: &HistoricalCrossingsReadRequest,
    ) -> Self::HistoricalCrossingsHandle {
        self.start(
            QueryKind::HistoricalCrossings,
            ForecastPostgresQueryInput::HistoricalCrossings(request),
        )
    }

    /// Start the independent count without the crossing cutoff.
    fn start_route_history_count(
        &mut self,
        request: &RouteHistoryCountReadRequest,
    ) -> Self::RouteHistoryCountHandle {
        self.start(
            QueryKind::HistoryCount,
            ForecastPostgresQueryInput::HistoryCount(request),
        )
    }

    /// Start the independent minimum without the crossing cutoff.
    fn start_route_history_minimum(
        &mut self,
        request: &RouteHistoryMinimumReadRequest,
    ) -> Self::RouteHistoryMinimumHandle {
        self.start(
            QueryKind::HistoryMinimum,
            ForecastPostgresQueryInput::HistoryMinimum(request),
        )
    }

    /// Start the independent maximum without the crossing cutoff.
    fn start_route_history_maximum(
        &mut self,
        request: &RouteHistoryMaximumReadRequest,
    ) -> Self::RouteHistoryMaximumHandle {
        self.start(
            QueryKind::HistoryMaximum,
            ForecastPostgresQueryInput::HistoryMaximum(request),
        )
    }

    /// Preserve both source Promise.all groups and still-settling sibling custody.
    async fn settle_required_historical_reads(
        &mut self,
        crossings: Self::HistoricalCrossingsHandle,
        count: Self::RouteHistoryCountHandle,
        minimum: Self::RouteHistoryMinimumHandle,
        maximum: Self::RouteHistoryMaximumHandle,
    ) -> RequiredHistoricalReadSettlement<Crossing, Self::Error> {
        self.observe_history([crossings, count, minimum, maximum])
            .await
    }

    /// Bind both inclusive bounds of the demand-event time range.
    fn start_demand_events(
        &mut self,
        request: &DemandEventsReadRequest,
    ) -> Self::DemandEventsHandle {
        self.start(
            QueryKind::DemandEvents,
            ForecastPostgresQueryInput::DemandEvents(request),
        )
    }

    /// Retain optional demand rows or pass the original parent SQLSTATE to the route owner.
    async fn observe_demand_events(
        &mut self,
        handle: Self::DemandEventsHandle,
    ) -> Result<Vec<Self::DemandEvent>, ForecastReadDatabaseError<Self::Error>> {
        match self.observe_optional(handle).await? {
            ForecastPostgresQueryRows::DemandEvents(rows) => {
                Ok(decode_forecast_postgres_demand_rows(rows))
            }
            _ => Err(held(ForecastPostgresAdapterError::WrongRows(
                QueryKind::DemandEvents,
            ))),
        }
    }

    /// Bind text terminal identities to the descending-year calibration read.
    fn start_forecast_calibrations(
        &mut self,
        request: &ForecastCalibrationsReadRequest,
    ) -> Self::ForecastCalibrationsHandle {
        self.start(
            QueryKind::Calibrations,
            ForecastPostgresQueryInput::Calibrations(request),
        )
    }

    /// Preserve database order so the existing first-per-daypart owner chooses the winner.
    async fn observe_forecast_calibrations(
        &mut self,
        handle: Self::ForecastCalibrationsHandle,
    ) -> Result<
        Vec<ForecastCalibrationReadValue<Self::CalibrationValue>>,
        ForecastReadDatabaseError<Self::Error>,
    > {
        match self.observe_optional(handle).await? {
            ForecastPostgresQueryRows::Calibrations(rows) => {
                Ok(decode_forecast_postgres_calibration_rows(rows))
            }
            _ => Err(held(ForecastPostgresAdapterError::WrongRows(
                QueryKind::Calibrations,
            ))),
        }
    }
}

impl<P: ForecastPostgresReadTransport> ForecastPostgresScheduleReadAdapter<'_, P> {
    /// Queue a plan through the transport or retain a local failure for the same source phase.
    fn start(
        &mut self,
        kind: QueryKind,
        query: ForecastPostgresQueryInput<'_>,
    ) -> ForecastPostgresPending<P::Pending> {
        ForecastPostgresPending {
            kind,
            start: build_forecast_postgres_query(query)
                .map(|query| self.port.start_forecast_query(query)),
        }
    }

    /// Observe one optional source query with exact parent error identity.
    async fn observe_optional(
        &mut self,
        pending: ForecastPostgresPending<P::Pending>,
    ) -> Result<ForecastPostgresQueryRows, ReadError<P::Error>> {
        let kind = pending.kind;
        let handle = pending
            .start
            .map_err(|error| held(ForecastPostgresAdapterError::Query(error)))?;
        observe_forecast_single(self.port, kind, handle)
            .await
            .map_err(|error| match error {
                ForecastPostgresSingleError::Driver(error) => driver_error(error),
                ForecastPostgresSingleError::EmptyDelivery => {
                    held(ForecastPostgresAdapterError::EmptyDelivery)
                }
                ForecastPostgresSingleError::UnknownCompletion(kind) => {
                    held(ForecastPostgresAdapterError::UnknownCompletion(kind))
                }
            })
    }

    /// Transfer every unobserved sibling to the original dispatcher before returning failure.
    fn fail_history(
        &mut self,
        pending: impl IntoIterator<Item = (QueryKind, P::Pending)>,
        kind: QueryKind,
        error: ReadError<P::Error>,
    ) -> RequiredHistoricalReadSettlement<Crossing, ForecastPostgresAdapterError<P::Error>> {
        // remaining handles already started and must keep their transport listeners
        for (sibling, handle) in pending {
            self.port.retain_forecast_query(sibling, handle);
        }
        let first_observed = match kind {
            QueryKind::HistoryCount => RequiredHistoricalReadFailure::Count(error),
            QueryKind::HistoryMinimum => RequiredHistoricalReadFailure::Minimum(error),
            QueryKind::HistoryMaximum => RequiredHistoricalReadFailure::Maximum(error),
            // group-level adapter errors are attributed to the outer crossing phase
            _ => RequiredHistoricalReadFailure::Crossings(error),
        };
        RequiredHistoricalReadSettlement::FirstFailure(RequiredHistoricalReadFirstFailure {
            first_observed,
            remaining_custody: RemainingHistoricalReadCustody::PortSettlementHandlers,
        })
    }

    /// Settle the nested summary and direct crossing branches by delivery turn.
    async fn observe_history(
        &mut self,
        group: [ForecastPostgresPending<P::Pending>; 4],
    ) -> RequiredHistoricalReadSettlement<Crossing, ForecastPostgresAdapterError<P::Error>> {
        let mut pending = Vec::with_capacity(4);
        let mut plan_failure = None;
        // starts were issued before this first observation, even when one plan rejected locally
        for entry in group {
            match entry.start {
                Ok(handle) => pending.push((entry.kind, handle)),
                // keep the first local failure in source order
                Err(error) if plan_failure.is_none() => plan_failure = Some((entry.kind, error)),
                Err(_) => {}
            }
        }
        // locally rejected source plans precede any database delivery turn
        if let Some((kind, error)) = plan_failure {
            return self.fail_history(
                pending,
                kind,
                held(ForecastPostgresAdapterError::Query(error)),
            );
        }
        let mut ready = HistoricalReady::default();
        // retain all four independent reads until one source group rejection or complete success
        while !pending.is_empty() {
            let waiting = pending
                .iter()
                .map(|(kind, handle)| ForecastPostgresWaiting {
                    kind: *kind,
                    handle,
                })
                .collect::<Vec<_>>();
            let delivered = self.port.observe_forecast_turn(&waiting).await;
            // an idle dispatcher must stay pending instead of reporting no work
            if delivered.is_empty() {
                return self.fail_history(
                    pending,
                    QueryKind::HistoricalCrossings,
                    held(ForecastPostgresAdapterError::EmptyDelivery),
                );
            }
            let mut first = None;
            // finish visible deliveries before handing the still-unsettled siblings back
            for event in delivered {
                let Some(position) = pending.iter().position(|(kind, _)| *kind == event.kind)
                else {
                    // an invalid receipt does not make the rest of this delivery unobserved
                    first.get_or_insert_with(|| {
                        (
                            QueryKind::HistoricalCrossings,
                            held(ForecastPostgresAdapterError::UnknownCompletion(event.kind)),
                        )
                    });
                    continue;
                };
                pending.remove(position);
                let result = event
                    .result
                    .map_err(driver_error)
                    .and_then(|rows| ready.observe(event.kind, rows));
                // the direct crossing rejection reaches the outer Promise.all before a same-turn
                // rejection in the nested count/min/max summary can propagate through its await
                if let Err(error) = result
                    && (first.is_none()
                        || (event.kind == QueryKind::HistoricalCrossings
                            && first.as_ref().is_some_and(|(branch, _)| {
                                *branch != QueryKind::HistoricalCrossings
                            })))
                {
                    first = Some((event.kind, error));
                }
            }
            // a distinct driver turn cannot overtake an already visible source rejection
            if let Some((kind, error)) = first {
                return self.fail_history(pending, kind, error);
            }
        }
        let (Some(total_sailings), Some(earliest_departure), Some(latest_departure)) =
            (ready.count, ready.minimum, ready.maximum)
        else {
            return self.fail_history(
                [],
                QueryKind::HistoricalCrossings,
                held(ForecastPostgresAdapterError::IncompleteHistory),
            );
        };
        // publish raw data only after all four results settled successfully
        if let Err(error) = self.raw.publish(&ready.crossings, ready.observations) {
            return self.fail_history(
                [],
                QueryKind::HistoricalCrossings,
                held(ForecastPostgresAdapterError::RawCustody(error)),
            );
        }
        RequiredHistoricalReadSettlement::Complete(RequiredHistoricalReadValues {
            crossings: ready.crossings,
            total_sailings,
            earliest_departure,
            latest_departure,
        })
    }
}
