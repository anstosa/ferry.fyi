//! prepare and sequence forecast schedule reads without performing database I/O

use std::{collections::BTreeMap, future::Future};

use crate::contract::Schedule;

const ESTIMATE_COMPOSITE_YEARS: u32 = 2;
const HISTORY_YEAR_SECONDS: f64 = 365.25 * 24.0 * 60.0 * 60.0;

/// Borrow only the schedule metadata required by forecast reads and enrichments.
pub trait ForecastScheduleMetadata {
    /// Borrow the exact detached cache key.
    fn key(&self) -> &str;

    /// Borrow the route's departure terminal ID.
    fn terminal_id(&self) -> &str;

    /// Borrow the route's arrival terminal ID.
    fn mate_id(&self) -> &str;

    /// Preserve the normalized source freshness observation.
    fn source_updated_at(&self) -> Option<Option<f64>>;

    /// Return the source-order slot count.
    fn slot_count(&self) -> usize;

    /// Return the exact first and last slot times for a nonempty schedule.
    fn boundary_slot_times(&self) -> Option<(f64, f64)>;

    /// Iterate source-order slot times without exposing vessel data.
    fn slot_times(&self) -> impl ExactSizeIterator<Item = f64> + '_;

    /// Iterate source-order mate IDs without exposing vessel data.
    fn slot_mate_ids(&self) -> impl ExactSizeIterator<Item = &str> + '_;
}

impl ForecastScheduleMetadata for Schedule {
    /// Borrow the canonical schedule key.
    fn key(&self) -> &str {
        &self.key
    }

    /// Borrow the canonical departure terminal ID.
    fn terminal_id(&self) -> &str {
        &self.terminal_id
    }

    /// Borrow the canonical arrival terminal ID.
    fn mate_id(&self) -> &str {
        &self.mate_id
    }

    /// Preserve canonical source freshness.
    fn source_updated_at(&self) -> Option<Option<f64>> {
        self.source_updated_at
    }

    /// Return the canonical slot count.
    fn slot_count(&self) -> usize {
        self.slots.len()
    }

    /// Return exact canonical boundary slot times when present.
    fn boundary_slot_times(&self) -> Option<(f64, f64)> {
        self.slots
            .first()
            .zip(self.slots.last())
            .map(|(first, last)| (first.time, last.time))
    }

    /// Iterate exact canonical slot times.
    fn slot_times(&self) -> impl ExactSizeIterator<Item = f64> + '_ {
        self.slots.iter().map(|slot| slot.time)
    }

    /// Iterate exact canonical mate IDs.
    fn slot_mate_ids(&self) -> impl ExactSizeIterator<Item = &str> + '_ {
        self.slots.iter().map(|slot| slot.mate_id.as_str())
    }
}

/// identify the exact route used by every independent read
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastRouteReadKey {
    pub departure_id: String,
    pub arrival_id: String,
}

/// request historical crossings at or after the projected lower bound
#[derive(Clone, Debug, PartialEq)]
pub struct HistoricalCrossingsReadRequest {
    pub route: ForecastRouteReadKey,
    pub departure_time_gte: f64,
}

/// request the independent route history count view
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RouteHistoryCountReadRequest {
    pub route: ForecastRouteReadKey,
}

/// select the exact aggregate column used by the TypeScript source
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteHistoryRangeColumn {
    DepartureTime,
}

/// request the independent route history minimum view
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RouteHistoryMinimumReadRequest {
    pub route: ForecastRouteReadKey,
    pub column: RouteHistoryRangeColumn,
}

/// request the independent route history maximum view
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RouteHistoryMaximumReadRequest {
    pub route: ForecastRouteReadKey,
    pub column: RouteHistoryRangeColumn,
}

/// preserve the inclusive demand-event time predicates
#[derive(Clone, Debug, PartialEq)]
pub struct DemandEventsReadRequest {
    pub starts_at_gte: f64,
    pub starts_at_lte: f64,
}

/// preserve the only calibration ordering requested by the source
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastCalibrationReadOrder {
    YearDescending,
}

/// request every calibration for one route in descending year order
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastCalibrationsReadRequest {
    pub route: ForecastRouteReadKey,
    pub order: ForecastCalibrationReadOrder,
}

/// retain the exact server-only daypart literals consumed by calibration lookup
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ForecastCalibrationDaypart {
    All,
    Evening,
    Midday,
    Morning,
    Overnight,
}

impl ForecastCalibrationDaypart {
    /// return the canonical TypeScript literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Evening => "evening",
            Self::Midday => "midday",
            Self::Morning => "morning",
            Self::Overnight => "overnight",
        }
    }
}

/// carry one calibration row without changing its source occurrence
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastCalibrationReadValue<V> {
    pub daypart: ForecastCalibrationDaypart,
    pub year: i32,
    pub value: V,
}

/// expose server-local calendar projection without assuming a time zone or duration
pub trait ForecastScheduleCalendarProjection {
    type Binding: Clone + Eq;
    type Error;

    /// identify the exact local calendar authority used by this operation
    fn binding(&self) -> Self::Binding;

    /// project an instant backward by local calendar years
    fn minus_local_years(&mut self, epoch_seconds: f64, years: u32) -> Result<f64, Self::Error>;

    /// project an instant forward by local calendar days
    fn plus_local_days(&mut self, epoch_seconds: f64, days: u32) -> Result<f64, Self::Error>;
}

/// read one terminal only from the caller-owned cache
pub trait ForecastTerminalCache {
    type Terminal;

    /// return the cached terminal or preserve its absence
    fn get_by_index(&mut self, terminal_id: &str) -> Option<Self::Terminal>;
}

/// model one database failure and only its parent SQLSTATE
#[derive(Debug, Eq, PartialEq)]
pub struct ForecastReadDatabaseError<E> {
    pub source: E,
    pub parent_sqlstate: Option<String>,
}

impl<E> ForecastReadDatabaseError<E> {
    /// recognize only the exact modeled parent missing-table SQLSTATE
    pub fn is_missing_optional_table(&self) -> bool {
        self.parent_sqlstate.as_deref() == Some("42P01")
    }
}

/// return all independently read history values after concurrent settlement
#[derive(Debug)]
pub struct RequiredHistoricalReadValues<X> {
    pub crossings: Vec<X>,
    pub total_sailings: f64,
    pub earliest_departure: Option<f64>,
    pub latest_departure: Option<f64>,
}

/// identify the first required history rejection made visible by settlement
#[derive(Debug, Eq, PartialEq)]
pub enum RequiredHistoricalReadFailure<E> {
    Crossings(ForecastReadDatabaseError<E>),
    Count(ForecastReadDatabaseError<E>),
    Minimum(ForecastReadDatabaseError<E>),
    Maximum(ForecastReadDatabaseError<E>),
}

/// state who retains handlers for siblings still pending after fail-fast rejection
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemainingHistoricalReadCustody {
    PortSettlementHandlers,
}

/// preserve the first visible rejection and later sibling observation custody
#[derive(Debug, Eq, PartialEq)]
pub struct RequiredHistoricalReadFirstFailure<E> {
    pub first_observed: RequiredHistoricalReadFailure<E>,
    pub remaining_custody: RemainingHistoricalReadCustody,
}

/// return one fail-fast concurrent group settlement
#[derive(Debug)]
pub enum RequiredHistoricalReadSettlement<X, E> {
    Complete(RequiredHistoricalReadValues<X>),
    FirstFailure(RequiredHistoricalReadFirstFailure<E>),
}

/// start and observe independent fake-backed read operations
pub trait ForecastScheduleReadPort {
    type Crossing;
    type DemandEvent;
    type CalibrationValue;
    type Error;
    type HistoricalCrossingsHandle;
    type RouteHistoryCountHandle;
    type RouteHistoryMinimumHandle;
    type RouteHistoryMaximumHandle;
    type DemandEventsHandle;
    type ForecastCalibrationsHandle;

    /// start the bounded historical crossing read
    fn start_historical_crossings(
        &mut self,
        request: &HistoricalCrossingsReadRequest,
    ) -> Self::HistoricalCrossingsHandle;

    /// start the independent route history count read
    fn start_route_history_count(
        &mut self,
        request: &RouteHistoryCountReadRequest,
    ) -> Self::RouteHistoryCountHandle;

    /// start the independent route history minimum read
    fn start_route_history_minimum(
        &mut self,
        request: &RouteHistoryMinimumReadRequest,
    ) -> Self::RouteHistoryMinimumHandle;

    /// start the independent route history maximum read
    fn start_route_history_maximum(
        &mut self,
        request: &RouteHistoryMaximumReadRequest,
    ) -> Self::RouteHistoryMaximumHandle;

    /// preserve nested summary aggregation and outer crossing/summary observation semantics
    /// while retaining every unobserved sibling handler after the first visible failure
    fn settle_required_historical_reads(
        &mut self,
        crossings_handle: Self::HistoricalCrossingsHandle,
        count_handle: Self::RouteHistoryCountHandle,
        minimum_handle: Self::RouteHistoryMinimumHandle,
        maximum_handle: Self::RouteHistoryMaximumHandle,
    ) -> impl Future<Output = RequiredHistoricalReadSettlement<Self::Crossing, Self::Error>>;

    /// start the exact inclusive demand-event read
    fn start_demand_events(
        &mut self,
        request: &DemandEventsReadRequest,
    ) -> Self::DemandEventsHandle;

    /// observe the demand-event terminal result
    fn observe_demand_events(
        &mut self,
        handle: Self::DemandEventsHandle,
    ) -> impl Future<Output = Result<Vec<Self::DemandEvent>, ForecastReadDatabaseError<Self::Error>>>;

    /// start the descending-year calibration read
    fn start_forecast_calibrations(
        &mut self,
        request: &ForecastCalibrationsReadRequest,
    ) -> Self::ForecastCalibrationsHandle;

    /// observe the calibration terminal result in database order
    fn observe_forecast_calibrations(
        &mut self,
        handle: Self::ForecastCalibrationsHandle,
    ) -> impl Future<
        Output = Result<
            Vec<ForecastCalibrationReadValue<Self::CalibrationValue>>,
            ForecastReadDatabaseError<Self::Error>,
        >,
    >;
}

/// distinguish calendar failures from a changed local projection authority
#[derive(Debug, Eq, PartialEq)]
pub enum ForecastSchedulePrepareError<E> {
    Calendar(E),
    CalendarBindingChanged,
}

/// retain prepared bounds, route and cached terminal without starting I/O
#[derive(Debug, PartialEq)]
pub struct PreparedForecastScheduleRead<T, B> {
    terminal: Option<T>,
    route: ForecastRouteReadKey,
    start_time: f64,
    last_slot_time: f64,
    calendar_binding: B,
}

/// shorten the sealed preparation outcome without hiding its error boundary
pub type ForecastSchedulePrepareResult<T, B, E> =
    Result<Option<PreparedForecastScheduleRead<T, B>>, ForecastSchedulePrepareError<E>>;

impl<T, B> PreparedForecastScheduleRead<T, B> {
    /// borrow the optional cached terminal
    pub const fn terminal(&self) -> Option<&T> {
        self.terminal.as_ref()
    }

    /// borrow the immutable route key
    pub const fn route(&self) -> &ForecastRouteReadKey {
        &self.route
    }

    /// return the projected historical lower bound
    pub const fn start_time(&self) -> f64 {
        self.start_time
    }

    /// return the last source-order schedule slot time
    pub const fn last_slot_time(&self) -> f64 {
        self.last_slot_time
    }

    /// borrow the held local calendar authority identity
    pub const fn calendar_binding(&self) -> &B {
        &self.calendar_binding
    }
}

/// prepare one nonempty schedule using source-order boundary slots
pub fn prepare_forecast_schedule_read<S, P, C>(
    schedule: &S,
    calendar: &mut P,
    terminal_cache: &mut C,
) -> ForecastSchedulePrepareResult<C::Terminal, P::Binding, P::Error>
where
    S: ForecastScheduleMetadata + ?Sized,
    P: ForecastScheduleCalendarProjection,
    C: ForecastTerminalCache,
{
    // empty schedules do not touch calendar or terminal authorities
    let Some((first_slot_time, last_slot_time)) = schedule.boundary_slot_times() else {
        return Ok(None);
    };
    let calendar_binding = calendar.binding();
    let start_time = calendar
        .minus_local_years(first_slot_time, ESTIMATE_COMPOSITE_YEARS)
        .map_err(ForecastSchedulePrepareError::Calendar)?;
    // a binding change would mix two local calendar authorities
    if calendar.binding() != calendar_binding {
        return Err(ForecastSchedulePrepareError::CalendarBindingChanged);
    }
    let terminal = terminal_cache.get_by_index(schedule.terminal_id());
    Ok(Some(PreparedForecastScheduleRead {
        terminal,
        route: ForecastRouteReadKey {
            departure_id: schedule.terminal_id().to_owned(),
            arrival_id: schedule.mate_id().to_owned(),
        },
        start_time,
        last_slot_time,
        calendar_binding,
    }))
}

/// own all four independently started historical read handles
#[derive(Debug)]
pub struct HistoricalForecastReadsPending<T, B, HC, HN, HMin, HMax> {
    prepared: PreparedForecastScheduleRead<T, B>,
    crossings_handle: HC,
    count_handle: HN,
    minimum_handle: HMin,
    maximum_handle: HMax,
}

/// start all historical reads before observing any result
pub fn start_historical_forecast_reads<T, B, P>(
    prepared: PreparedForecastScheduleRead<T, B>,
    port: &mut P,
) -> HistoricalForecastReadsPending<
    T,
    B,
    P::HistoricalCrossingsHandle,
    P::RouteHistoryCountHandle,
    P::RouteHistoryMinimumHandle,
    P::RouteHistoryMaximumHandle,
>
where
    P: ForecastScheduleReadPort,
{
    let crossings_handle = port.start_historical_crossings(&HistoricalCrossingsReadRequest {
        route: prepared.route.clone(),
        departure_time_gte: prepared.start_time,
    });
    let count_handle = port.start_route_history_count(&RouteHistoryCountReadRequest {
        route: prepared.route.clone(),
    });
    let minimum_handle = port.start_route_history_minimum(&RouteHistoryMinimumReadRequest {
        route: prepared.route.clone(),
        column: RouteHistoryRangeColumn::DepartureTime,
    });
    let maximum_handle = port.start_route_history_maximum(&RouteHistoryMaximumReadRequest {
        route: prepared.route.clone(),
        column: RouteHistoryRangeColumn::DepartureTime,
    });
    HistoricalForecastReadsPending {
        prepared,
        crossings_handle,
        count_handle,
        minimum_handle,
        maximum_handle,
    }
}

/// preserve the exact range-derived history summary
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HistoricalRecordSummary {
    pub history_years: f64,
    pub total_sailings: f64,
}

/// retain successful independent historical view results
#[derive(Debug)]
pub struct HistoricalForecastReadsReady<T, B, X> {
    prepared: PreparedForecastScheduleRead<T, B>,
    pub crossings: Vec<X>,
    pub record_summary: HistoricalRecordSummary,
}

/// settle the concurrent historical group before allowing any later read
pub async fn observe_historical_forecast_reads<T, B, P>(
    pending: HistoricalForecastReadsPending<
        T,
        B,
        P::HistoricalCrossingsHandle,
        P::RouteHistoryCountHandle,
        P::RouteHistoryMinimumHandle,
        P::RouteHistoryMaximumHandle,
    >,
    port: &mut P,
) -> Result<
    HistoricalForecastReadsReady<T, B, P::Crossing>,
    RequiredHistoricalReadFirstFailure<P::Error>,
>
where
    P: ForecastScheduleReadPort,
{
    let values = match port
        .settle_required_historical_reads(
            pending.crossings_handle,
            pending.count_handle,
            pending.minimum_handle,
            pending.maximum_handle,
        )
        .await
    {
        RequiredHistoricalReadSettlement::Complete(values) => values,
        RequiredHistoricalReadSettlement::FirstFailure(failure) => return Err(failure),
    };
    Ok(HistoricalForecastReadsReady {
        prepared: pending.prepared,
        crossings: values.crossings,
        record_summary: historical_record_summary_from_range(
            values.total_sailings,
            values.earliest_departure,
            values.latest_departure,
        ),
    })
}

/// compute the TypeScript history summary from independent aggregate views
pub fn historical_record_summary_from_range(
    total_sailings: f64,
    earliest_departure: Option<f64>,
    latest_departure: Option<f64>,
) -> HistoricalRecordSummary {
    // JavaScript treats zero, signed zero and NaN counts as empty
    if !js_truthy_number(total_sailings)
        || earliest_departure.is_none()
        || latest_departure.is_none()
    {
        return HistoricalRecordSummary {
            history_years: 0.0,
            total_sailings,
        };
    }
    let range = latest_departure.expect("checked latest range")
        - earliest_departure.expect("checked earliest range");
    let history_years = js_math_max(1.0, (range / HISTORY_YEAR_SECONDS).ceil());
    HistoricalRecordSummary {
        history_years,
        total_sailings,
    }
}

/// distinguish demand bound projection failures from authority changes
#[derive(Debug, Eq, PartialEq)]
pub enum DemandEventsStartError<E> {
    Calendar(E),
    CalendarBindingChanged,
}

/// own one started demand-event read after historical settlement
#[derive(Debug)]
pub struct DemandEventsReadPending<T, B, X, H> {
    historical: HistoricalForecastReadsReady<T, B, X>,
    handle: H,
}

/// shorten the post-history demand start outcome
pub type DemandEventsStartResult<T, B, X, H, E> =
    Result<DemandEventsReadPending<T, B, X, H>, DemandEventsStartError<E>>;

/// project the upper bound and start demand events only after history succeeds
pub fn start_demand_events_read<T, B, X, P, C>(
    historical: HistoricalForecastReadsReady<T, B, X>,
    calendar: &mut C,
    port: &mut P,
) -> DemandEventsStartResult<T, B, X, P::DemandEventsHandle, C::Error>
where
    B: Eq,
    P: ForecastScheduleReadPort<Crossing = X>,
    C: ForecastScheduleCalendarProjection<Binding = B>,
{
    // the later projection must use the originally held calendar authority
    if calendar.binding() != historical.prepared.calendar_binding {
        return Err(DemandEventsStartError::CalendarBindingChanged);
    }
    let end_time = calendar
        .plus_local_days(historical.prepared.last_slot_time, 1)
        .map_err(DemandEventsStartError::Calendar)?;
    // a projection-side binding change cannot be accepted retroactively
    if calendar.binding() != historical.prepared.calendar_binding {
        return Err(DemandEventsStartError::CalendarBindingChanged);
    }
    let handle = port.start_demand_events(&DemandEventsReadRequest {
        starts_at_gte: historical.prepared.start_time,
        starts_at_lte: end_time,
    });
    Ok(DemandEventsReadPending { historical, handle })
}

/// identify each optional migration fallback without hiding its cause
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OptionalForecastReadDiagnostic {
    DemandEventsTableMissing,
    ForecastCalibrationsTableMissing,
}

/// retain demand rows and any exact optional-table diagnostic
#[derive(Debug)]
pub struct DemandEventsReadReady<T, B, X, D> {
    historical: HistoricalForecastReadsReady<T, B, X>,
    pub demand_events: Vec<D>,
    pub diagnostics: Vec<OptionalForecastReadDiagnostic>,
}

/// shorten the optional demand-event terminal outcome
pub type DemandEventsObserveResult<T, B, X, D, E> =
    Result<DemandEventsReadReady<T, B, X, D>, ForecastReadDatabaseError<E>>;

/// observe demand events with only exact parent `42P01` as optional
pub async fn observe_demand_events_read<T, B, X, P>(
    pending: DemandEventsReadPending<T, B, X, P::DemandEventsHandle>,
    port: &mut P,
) -> DemandEventsObserveResult<T, B, X, P::DemandEvent, P::Error>
where
    P: ForecastScheduleReadPort<Crossing = X>,
{
    match port.observe_demand_events(pending.handle).await {
        Ok(demand_events) => Ok(DemandEventsReadReady {
            historical: pending.historical,
            demand_events,
            diagnostics: Vec::new(),
        }),
        Err(error) if error.is_missing_optional_table() => Ok(DemandEventsReadReady {
            historical: pending.historical,
            demand_events: Vec::new(),
            diagnostics: vec![OptionalForecastReadDiagnostic::DemandEventsTableMissing],
        }),
        Err(error) => Err(error),
    }
}

/// own one started calibration read after demand-event settlement
#[derive(Debug)]
pub struct ForecastCalibrationsReadPending<T, B, X, D, H> {
    demand: DemandEventsReadReady<T, B, X, D>,
    handle: H,
}

/// start route calibrations only after demand events reach a terminal result
pub fn start_forecast_calibrations_read<T, B, X, D, P>(
    demand: DemandEventsReadReady<T, B, X, D>,
    port: &mut P,
) -> ForecastCalibrationsReadPending<T, B, X, D, P::ForecastCalibrationsHandle>
where
    P: ForecastScheduleReadPort<Crossing = X, DemandEvent = D>,
{
    let handle = port.start_forecast_calibrations(&ForecastCalibrationsReadRequest {
        route: demand.historical.prepared.route.clone(),
        order: ForecastCalibrationReadOrder::YearDescending,
    });
    ForecastCalibrationsReadPending { demand, handle }
}

/// expose the complete prepared read group without reordering source data
#[derive(Debug)]
pub struct ForecastScheduleReadsReady<T, B, X, D, V> {
    pub terminal: Option<T>,
    pub route: ForecastRouteReadKey,
    pub start_time: f64,
    pub crossings: Vec<X>,
    pub record_summary: HistoricalRecordSummary,
    pub demand_events: Vec<D>,
    pub calibration_by_daypart:
        BTreeMap<ForecastCalibrationDaypart, ForecastCalibrationReadValue<V>>,
    pub diagnostics: Vec<OptionalForecastReadDiagnostic>,
    pub calendar_binding: B,
}

/// distinguish required calibration failure from invalid database ordering
#[derive(Debug, Eq, PartialEq)]
pub enum ForecastCalibrationsReadError<E> {
    Database(ForecastReadDatabaseError<E>),
    YearOrder {
        index: usize,
        previous_year: i32,
        observed_year: i32,
    },
}

/// shorten the final calibration terminal outcome
pub type ForecastCalibrationsObserveResult<T, B, X, D, V, E> =
    Result<ForecastScheduleReadsReady<T, B, X, D, V>, ForecastCalibrationsReadError<E>>;

/// observe descending calibrations and retain the first row for each daypart
pub async fn observe_forecast_calibrations_read<T, B, X, D, P>(
    pending: ForecastCalibrationsReadPending<T, B, X, D, P::ForecastCalibrationsHandle>,
    port: &mut P,
) -> ForecastCalibrationsObserveResult<T, B, X, D, P::CalibrationValue, P::Error>
where
    P: ForecastScheduleReadPort<Crossing = X, DemandEvent = D>,
{
    let mut diagnostics = pending.demand.diagnostics;
    let calibrations = match port.observe_forecast_calibrations(pending.handle).await {
        Ok(calibrations) => calibrations,
        Err(error) if error.is_missing_optional_table() => {
            diagnostics.push(OptionalForecastReadDiagnostic::ForecastCalibrationsTableMissing);
            Vec::new()
        }
        Err(error) => return Err(ForecastCalibrationsReadError::Database(error)),
    };
    let mut previous_year = None;
    let mut calibration_by_daypart = BTreeMap::new();
    // preserve database order and the first occurrence for each daypart
    for (index, calibration) in calibrations.into_iter().enumerate() {
        // reject an ascending transition instead of silently sorting it
        if let Some(previous_year) = previous_year
            && calibration.year > previous_year
        {
            return Err(ForecastCalibrationsReadError::YearOrder {
                index,
                previous_year,
                observed_year: calibration.year,
            });
        }
        previous_year = Some(calibration.year);
        calibration_by_daypart
            .entry(calibration.daypart)
            .or_insert(calibration);
    }
    let historical = pending.demand.historical;
    Ok(ForecastScheduleReadsReady {
        terminal: historical.prepared.terminal,
        route: historical.prepared.route,
        start_time: historical.prepared.start_time,
        crossings: historical.crossings,
        record_summary: historical.record_summary,
        demand_events: pending.demand.demand_events,
        calibration_by_daypart,
        diagnostics,
        calendar_binding: historical.prepared.calendar_binding,
    })
}

/// match JavaScript numeric truthiness for the history count guard
fn js_truthy_number(value: f64) -> bool {
    value != 0.0 && !value.is_nan()
}

/// match two-argument JavaScript `Math.max` for history range clamping
fn js_math_max(left: f64, right: f64) -> f64 {
    // any NaN poisons JavaScript Math.max
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // ordinary range values use the greater operand
    if left < right { right } else { left }
}
