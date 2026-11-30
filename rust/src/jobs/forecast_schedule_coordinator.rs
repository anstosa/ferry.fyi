//! Compute one complete owned forecast snapshot from held schedule inputs.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    convert::Infallible,
    future::{Future, ready},
};

use crate::{
    contract::Crossing,
    jobs::{
        forecast_candidate_telemetry::ForecastCandidateTelemetry,
        forecast_capacity_reporting::CapacityReportingGate,
        forecast_demand_shock_adjustment::DemandShockAdjustmentHistory,
        forecast_demand_shock_cohorts::DemandShockCohortCalendarPort,
        forecast_demand_shock_history::{
            DemandShockHistoryError, create_demand_shock_history_index,
        },
        forecast_demand_shock_signal::ForecastDemandShockPow2Port,
        forecast_exact_cache_identity::{ExactForecastScheduleSnapshot, ExactForecastSlotSnapshot},
        forecast_historical_candidates::{
            ForecastHistoricalCandidatesError, ForecastLocalCalendarProjection, ForecastLocalDate,
            get_comparable_crossings_from_candidates, get_historical_crossing_candidates,
        },
        forecast_historical_sample_preparation::{
            ForecastHistoricalComparableObservation, ForecastHistoricalWeightOccurrence,
            ForecastHistoricalWeightProjection,
        },
        forecast_historical_sample_weight::ForecastHistoricalSampleWeightCrossing,
        forecast_historical_scheduled_pair::ForecastHistoricalScheduledProfile,
        forecast_operational_factors::OperationalForecastSlot,
        forecast_schedule_environment::{
            HeldScheduleEnvironment, HeldScheduleEnvironmentInput, HeldTideForecastRow,
            build_held_schedule_environment,
        },
        forecast_schedule_held_slot::{
            HeldForecastScheduleAuthorities, HeldForecastScheduleHistoricalInput,
            HeldForecastScheduleSlotError, HeldForecastScheduleSlotInput,
            run_held_forecast_schedule_slot,
        },
        forecast_schedule_history_inputs::{
            ForecastScheduleHistoryInputError, prepare_forecast_schedule_history_inputs,
        },
        forecast_schedule_read_prepare::{
            ForecastCalibrationDaypart, ForecastScheduleMetadata, ForecastScheduleReadsReady,
        },
        forecast_schedule_slot_mode::{
            ForecastScheduleDemandShockMode, ForecastScheduleSlotModeOutcome,
            ForecastScheduleSlotModeState,
        },
        forecast_slot_pipeline::HeldForecastSlot,
        forecast_weather_capacity_adjustment::{HeldWeatherAdjustmentRule, HeldWeatherForecastRow},
        forecast_worker_input::{ForecastWorkSchedule, ForecastWorkerScheduleInput},
    },
};

/// Carry exact local-time edge projections without inventing an hour or offset rule.
#[derive(Clone, Copy, Debug)]
pub struct HeldForecastSlotClock {
    pub time_milliseconds: f64,
    pub hour_seconds: f64,
    pub local_hour: f64,
    pub local_minute: f64,
}

/// Supply stable route inputs for both target and crossing demand profile preparation.
pub struct HeldForecastProfileInput<'a, T, D> {
    pub terminal: Option<&'a T>,
    pub departure_id: &'a str,
    pub arrival_id: &'a str,
    pub events: &'a [D],
    pub holidays: &'a BTreeSet<ForecastLocalDate>,
    pub clock: HeldForecastSlotClock,
}

/// Borrow the complete route context once for all target and history profiles.
pub struct HeldForecastRouteProfileInput<'a, T, D> {
    pub terminal: Option<&'a T>,
    pub departure_id: &'a str,
    pub arrival_id: &'a str,
    pub events: &'a [D],
    pub holidays: &'a BTreeSet<ForecastLocalDate>,
}

/// Share the source demand-profile cache between target and historical departures.
#[derive(Default)]
pub struct HeldForecastRouteProfileCache<'a> {
    entries: HashMap<u64, ForecastHistoricalScheduledProfile<'a>>,
}

impl<'a> HeldForecastRouteProfileCache<'a> {
    /// Reuse one profile on each exact source DateTime seconds key.
    pub fn get_or_project<E>(
        &mut self,
        source_seconds: f64,
        project: impl FnOnce() -> Result<ForecastHistoricalScheduledProfile<'a>, E>,
    ) -> Result<ForecastHistoricalScheduledProfile<'a>, E> {
        match self.entries.entry(profile_key(source_seconds)) {
            std::collections::hash_map::Entry::Occupied(entry) => Ok(*entry.get()),
            std::collections::hash_map::Entry::Vacant(entry) => {
                // a failed projection leaves the source key unused
                Ok(*entry.insert(project()?))
            }
        }
    }
}

/// Bind per-slot weights and cached demand profiles to one route lifetime.
pub trait HeldForecastRouteEstimator<'a>: ForecastHistoricalWeightProjection {
    /// Access the shared route profile cache.
    fn profile_cache(&mut self) -> &mut HeldForecastRouteProfileCache<'a>;
}

/// Establish exactly one estimator for a nonempty route and its admitted calendar.
pub trait HeldForecastRouteEstimatorSource<T, D, L> {
    type Error;
    type Route<'a>: HeldForecastRouteEstimator<'a, Error = Self::Error>
    where
        Self: 'a,
        T: 'a,
        D: 'a;

    /// Open fresh route custody without reading or allocating upstream resources.
    fn bind_route<'a>(
        &'a mut self,
        input: HeldForecastRouteProfileInput<'a, T, D>,
        local_calendar: &L,
    ) -> Self::Route<'a>
    where
        T: 'a,
        D: 'a;
}

/// Adapt caller-supplied held weight observations without duplicating public estimator paths.
pub struct HeldForecastBorrowedRouteEstimator<'a, Q> {
    profiles: HeldForecastRouteProfileCache<'a>,
    projection: &'a mut Q,
}

impl<Q: ForecastHistoricalWeightProjection> ForecastHistoricalWeightProjection
    for HeldForecastBorrowedRouteEstimator<'_, Q>
{
    type Error = Q::Error;

    /// Forward only the misses admitted by the existing per-slot weight cache.
    fn project_weight_crossing(
        &mut self,
        target_departure_time: f64,
        occurrence: ForecastHistoricalWeightOccurrence<'_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
        self.projection
            .project_weight_crossing(target_departure_time, occurrence)
    }
}

impl<'a, Q: ForecastHistoricalWeightProjection> HeldForecastRouteEstimator<'a>
    for HeldForecastBorrowedRouteEstimator<'a, Q>
{
    /// Keep the legacy held route profile cache scoped to this route.
    fn profile_cache(&mut self) -> &mut HeldForecastRouteProfileCache<'a> {
        &mut self.profiles
    }
}

impl<T, D, L, Q: ForecastHistoricalWeightProjection> HeldForecastRouteEstimatorSource<T, D, L>
    for Q
{
    type Error = Q::Error;
    type Route<'a>
        = HeldForecastBorrowedRouteEstimator<'a, Q>
    where
        Q: 'a,
        T: 'a,
        D: 'a;

    /// Borrow the explicitly injected held projection for one route only.
    fn bind_route<'a>(
        &'a mut self,
        _: HeldForecastRouteProfileInput<'a, T, D>,
        _: &L,
    ) -> Self::Route<'a>
    where
        T: 'a,
        D: 'a,
    {
        HeldForecastBorrowedRouteEstimator {
            profiles: HeldForecastRouteProfileCache::default(),
            projection: self,
        }
    }
}

/// Keep local observations and the original yield boundary behind held authorities.
pub trait HeldForecastScheduleProjection<T, D, Binding> {
    type Error;

    /// Identify the same local-calendar authority used for route reads and history.
    fn binding(&self) -> Binding;

    /// Project the original departure timestamp to its exact local forecast hour.
    fn slot_time(
        &mut self,
        departure_time_seconds: f64,
    ) -> Result<HeldForecastSlotClock, Self::Error>;

    /// Preserve the original scheduler yield before each route and sailing.
    fn yield_estimate_refresh(&mut self) -> impl Future<Output = ()>;

    /// Provide the held target profile for the original route, date and event inputs.
    fn profile<'a>(
        &mut self,
        input: HeldForecastProfileInput<'a, T, D>,
    ) -> Result<ForecastHistoricalScheduledProfile<'a>, Self::Error>;

    /// Produce the original local clock text only for a completed cancelled sailing.
    fn format_cancelled_label(&mut self, clock: HeldForecastSlotClock) -> String;
}

/// Bind separately prefetched observations to the canonical ready route reads.
pub struct HeldForecastScheduleRouteInput<'a, T, B, D> {
    pub reads: &'a ForecastScheduleReadsReady<T, B, Crossing, D, Option<f64>>,
    pub historical_observations: &'a [ForecastHistoricalComparableObservation],
    pub holidays: &'a BTreeSet<ForecastLocalDate>,
    pub weather_forecast_rows: &'a [HeldWeatherForecastRow],
    pub weather_rule_rows: &'a [HeldWeatherAdjustmentRule<'a>],
    pub tide_forecast_rows: &'a [HeldTideForecastRow<'a>],
}

/// Borrow one detached schedule and optional ready data for a nonempty route.
pub struct HeldForecastScheduleInput<'a, T, B, D> {
    pub worker_schedule: &'a ForecastWorkerScheduleInput,
    pub route: Option<HeldForecastScheduleRouteInput<'a, T, B, D>>,
    pub mode: ForecastScheduleDemandShockMode,
    pub gate: CapacityReportingGate,
    pub now_milliseconds: f64,
}

/// Borrow independently held local, Pacific, weight and exponent authorities.
pub struct HeldForecastScheduleCoordinatorPorts<'a, L, P, C, W, Q> {
    pub local_calendar: &'a mut L,
    pub projection: &'a mut P,
    pub pacific_calendar: &'a mut C,
    pub pow2: &'a mut W,
    /// Bind historical weights and the profile cache to each admitted route.
    pub weight_projection: &'a mut Q,
}

/// Preserve source groups and per-slot failures without returning a partial snapshot.
#[derive(Debug, PartialEq)]
pub enum HeldForecastScheduleError<
    Local,
    Projection,
    Pacific,
    Environment = Infallible,
    Weight = Infallible,
> {
    MissingRoute,
    RouteIdentityMismatch,
    CalendarIdentityMismatch,
    HistoryInputs(ForecastScheduleHistoryInputError),
    HistoricalCandidates(ForecastHistoricalCandidatesError<Local>),
    DemandHistory(DemandShockHistoryError<Pacific>),
    Environment(Environment),
    SlotClock {
        index: usize,
        error: Projection,
    },
    SlotProfile {
        index: usize,
        error: Projection,
    },
    SlotBuild {
        index: usize,
        error: HeldForecastScheduleSlotError<Pacific, Weight>,
    },
}

/// Carry the original environment query after history and clock preparation.
#[derive(Clone, Copy)]
pub(super) struct ForecastEnvironmentRequest<'schedule, 'hours> {
    pub schedule: &'schedule ForecastWorkSchedule,
    pub hours: &'hours [f64],
    pub terminal_present: bool,
    pub now_milliseconds: f64,
}

impl<'schedule> ForecastEnvironmentRequest<'schedule, '_> {
    /// Build one environment from the exact acquired or prefetched rows.
    pub(super) fn build<'rows>(
        self,
        weather_rows: &[HeldWeatherForecastRow],
        weather_rules: &[HeldWeatherAdjustmentRule<'rows>],
        tide_rows: &[HeldTideForecastRow<'rows>],
    ) -> HeldScheduleEnvironment<'rows>
    where
        'schedule: 'rows,
    {
        let mut seen = HashSet::new();
        let terminals = std::iter::once(self.schedule.terminal_id())
            .chain(self.schedule.slot_mate_ids())
            .filter(|terminal| seen.insert(*terminal))
            .collect::<Vec<_>>();
        build_held_schedule_environment(HeldScheduleEnvironmentInput {
            terminal_present: self.terminal_present,
            slot_hour_seconds: self.hours,
            weather_forecast_rows: weather_rows,
            weather_rule_rows: weather_rules,
            tide_terminal_ids: &terminals,
            tide_forecast_rows: tide_rows,
        })
    }
}

/// Own or borrow environment data for exactly one schedule computation.
pub(super) trait ForecastEnvironmentRows {
    /// Project rows through the shared weather and tide owner.
    fn build<'rows>(
        &'rows self,
        request: ForecastEnvironmentRequest<'rows, '_>,
    ) -> HeldScheduleEnvironment<'rows>;
}

/// Settle one environment only after the original history and clock preparation.
pub(super) trait ForecastEnvironmentSource<'schedule> {
    type Error;
    type Rows: ForecastEnvironmentRows;

    /// Acquire weather and tide observations before the first slot.
    fn read(
        &mut self,
        request: ForecastEnvironmentRequest<'schedule, '_>,
    ) -> impl Future<Output = Result<Self::Rows, Self::Error>>;
}

/// Retain existing prefetched rows without performing another read.
#[derive(Clone, Copy)]
struct PrefetchedEnvironment<'a> {
    weather: &'a [HeldWeatherForecastRow],
    rules: &'a [HeldWeatherAdjustmentRule<'a>],
    tides: &'a [HeldTideForecastRow<'a>],
}

impl ForecastEnvironmentRows for PrefetchedEnvironment<'_> {
    /// Borrow supplied rows into the same indexed environment as read-backed compute.
    fn build<'rows>(
        &'rows self,
        request: ForecastEnvironmentRequest<'rows, '_>,
    ) -> HeldScheduleEnvironment<'rows> {
        request.build(self.weather, self.rules, self.tides)
    }
}

impl ForecastEnvironmentSource<'_> for PrefetchedEnvironment<'_> {
    type Error = Infallible;
    type Rows = Self;

    /// Return the rows already supplied by the caller.
    fn read(
        &mut self,
        _: ForecastEnvironmentRequest<'_, '_>,
    ) -> impl Future<Output = Result<Self, Infallible>> {
        ready(Ok(*self))
    }
}

/// Hold exact nonempty schedule history independently from environment acquisition.
pub(super) struct ForecastScheduleComputeInput<'worker, 'route, T, B, D> {
    pub worker_schedule: &'worker ForecastWorkerScheduleInput,
    pub reads: &'route ForecastScheduleReadsReady<T, B, Crossing, D, Option<f64>>,
    pub historical_observations: &'route [ForecastHistoricalComparableObservation],
    pub holidays: &'route BTreeSet<ForecastLocalDate>,
    pub mode: ForecastScheduleDemandShockMode,
    pub gate: CapacityReportingGate,
    pub now_milliseconds: f64,
}

/// Preserve exact identity for a schedule snapshot before attaching any slot fields.
pub(super) fn forecast_snapshot_shell(
    schedule: &ForecastWorkSchedule,
) -> ExactForecastScheduleSnapshot {
    ExactForecastScheduleSnapshot {
        key: schedule.key().to_owned(),
        source_updated_at: schedule.source_updated_at(),
        slots: Vec::with_capacity(schedule.slot_count()),
    }
}

/// Select the exact TS daypart used for persisted calibration.
const fn calibration_daypart(hour: f64) -> ForecastCalibrationDaypart {
    // invalid local hours fail these numeric comparisons and enter evening
    if hour < 5.0 {
        ForecastCalibrationDaypart::Overnight
    } else if hour < 11.0 {
        ForecastCalibrationDaypart::Morning
    } else if hour < 16.0 {
        ForecastCalibrationDaypart::Midday
    } else {
        ForecastCalibrationDaypart::Evening
    }
}

/// Key the profile cache by JavaScript Map numeric equality.
fn profile_key(seconds: f64) -> u64 {
    // all zero representations use a single key
    if seconds == 0.0 {
        return 0;
    }
    // JavaScript Map equates all NaN forms
    if seconds.is_nan() {
        return f64::NAN.to_bits();
    }
    seconds.to_bits()
}

/// Compute every detached sailing through the real scheduled estimator in original order.
pub async fn run_held_forecast_schedule<T, D, L, P, C, W, Q>(
    input: HeldForecastScheduleInput<'_, T, L::Identity, D>,
    ports: HeldForecastScheduleCoordinatorPorts<'_, L, P, C, W, Q>,
    telemetry: &mut ForecastCandidateTelemetry,
) -> Result<
    ExactForecastScheduleSnapshot,
    HeldForecastScheduleError<L::Error, P::Error, C::Error, Infallible, Q::Error>,
>
where
    L: ForecastLocalCalendarProjection,
    P: HeldForecastScheduleProjection<T, D, L::Identity>,
    C: DemandShockCohortCalendarPort,
    W: ForecastDemandShockPow2Port,
    Q: HeldForecastRouteEstimatorSource<T, D, L>,
{
    ports.projection.yield_estimate_refresh().await;
    let schedule = input.worker_schedule.shared();
    // empty detached schedules never consume route observations
    if schedule.slots.is_empty() {
        return Ok(forecast_snapshot_shell(schedule));
    }
    let route = input.route.ok_or(HeldForecastScheduleError::MissingRoute)?;
    compute_forecast_schedule_after_yield(
        ForecastScheduleComputeInput {
            worker_schedule: input.worker_schedule,
            reads: route.reads,
            historical_observations: route.historical_observations,
            holidays: route.holidays,
            mode: input.mode,
            gate: input.gate,
            now_milliseconds: input.now_milliseconds,
        },
        ports,
        &mut PrefetchedEnvironment {
            weather: route.weather_forecast_rows,
            rules: route.weather_rule_rows,
            tides: route.tide_forecast_rows,
        },
        telemetry,
    )
    .await
}

/// Use the same slot estimator for prefetched and read-backed route execution.
pub(super) async fn compute_forecast_schedule_after_yield<'worker, T, D, L, P, C, W, Q, E>(
    input: ForecastScheduleComputeInput<'worker, '_, T, L::Identity, D>,
    ports: HeldForecastScheduleCoordinatorPorts<'_, L, P, C, W, Q>,
    environment_source: &mut E,
    telemetry: &mut ForecastCandidateTelemetry,
) -> Result<
    ExactForecastScheduleSnapshot,
    HeldForecastScheduleError<L::Error, P::Error, C::Error, E::Error, Q::Error>,
>
where
    L: ForecastLocalCalendarProjection,
    P: HeldForecastScheduleProjection<T, D, L::Identity>,
    C: DemandShockCohortCalendarPort,
    W: ForecastDemandShockPow2Port,
    Q: HeldForecastRouteEstimatorSource<T, D, L>,
    E: ForecastEnvironmentSource<'worker>,
{
    let schedule = input.worker_schedule.shared();
    let mut snapshot = forecast_snapshot_shell(schedule);
    let ready = input.reads;
    // the route must be identical to the immutable detached schedule
    if ready.route.departure_id != schedule.terminal_id
        || ready.route.arrival_id != schedule.mate_id
    {
        return Err(HeldForecastScheduleError::RouteIdentityMismatch);
    }
    // slot clocks and historical selection must share the original local authority
    if ready.calendar_binding != ports.local_calendar.identity()
        || ready.calendar_binding != ports.projection.binding()
    {
        return Err(HeldForecastScheduleError::CalendarIdentityMismatch);
    }
    let history = prepare_forecast_schedule_history_inputs(ready, input.historical_observations)
        .map_err(HeldForecastScheduleError::HistoryInputs)?;
    let candidates = get_historical_crossing_candidates(
        history.crossings(),
        input.now_milliseconds / 1000.0,
        input.holidays,
        ports.local_calendar,
    )
    .map_err(HeldForecastScheduleError::HistoricalCandidates)?;
    // only shadow and on prepare the independently indexed demand-shock history
    let demand_index = (input.mode != ForecastScheduleDemandShockMode::Off)
        .then(|| {
            create_demand_shock_history_index(
                history.demand_shock_crossings(),
                ports.pacific_calendar,
            )
        })
        .transpose()
        .map_err(HeldForecastScheduleError::DemandHistory)?;
    let mut route_estimator = ports.weight_projection.bind_route(
        HeldForecastRouteProfileInput {
            terminal: ready.terminal.as_ref(),
            departure_id: &schedule.terminal_id,
            arrival_id: &schedule.mate_id,
            events: &ready.demand_events,
            holidays: input.holidays,
        },
        ports.local_calendar,
    );
    let clocks = schedule
        .slots
        .iter()
        .enumerate()
        .map(|(index, slot)| {
            // keep projected times aligned to source order even for duplicate sailings
            ports
                .projection
                .slot_time(slot.time)
                .map_err(|error| HeldForecastScheduleError::SlotClock { index, error })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let hours = clocks
        .iter()
        .map(|clock| clock.hour_seconds)
        .collect::<Vec<_>>();
    let request = ForecastEnvironmentRequest {
        schedule,
        hours: &hours,
        terminal_present: ready.terminal.is_some(),
        now_milliseconds: input.now_milliseconds,
    };
    let acquired = environment_source
        .read(request)
        .await
        .map_err(HeldForecastScheduleError::Environment)?;
    let environment = acquired.build(request);
    let mut state = ForecastScheduleSlotModeState::new(0.0, 0.0, Vec::new());
    // rollover and cancellation labels require original sequential settlement
    for (index, (worker_slot, clock)) in input.worker_schedule.slots().zip(clocks).enumerate() {
        ports.projection.yield_estimate_refresh().await;
        let slot = worker_slot.shared();
        let projected =
            environment.project_slot(&schedule.terminal_id, &slot.mate_id, clock.hour_seconds);
        let private_crossing = worker_slot.crossing();
        let total_capacity = slot
            .crossing
            .as_ref()
            .and_then(|crossing| crossing.total_capacity.non_null())
            .unwrap_or_else(|| {
                slot.vessel.vehicle_capacity() - slot.vessel.tall_vehicle_capacity()
            });
        let daypart = calibration_daypart(clock.local_hour);
        let persisted_full_bias = ready
            .calibration_by_daypart
            .get(&daypart)
            .or_else(|| {
                ready
                    .calibration_by_daypart
                    .get(&ForecastCalibrationDaypart::All)
            })
            .and_then(|row| row.value);
        let comparable =
            get_comparable_crossings_from_candidates(slot.time, &candidates, ports.local_calendar)
                .map_err(HeldForecastScheduleError::HistoricalCandidates)?;
        let comparable = history
            .comparables(comparable)
            .map_err(HeldForecastScheduleError::HistoryInputs)?;
        let profile = route_estimator
            .profile_cache()
            .get_or_project(clock.time_milliseconds / 1000.0, || {
                ports.projection.profile(HeldForecastProfileInput {
                    terminal: ready.terminal.as_ref(),
                    departure_id: &schedule.terminal_id,
                    arrival_id: &schedule.mate_id,
                    events: &ready.demand_events,
                    holidays: input.holidays,
                    clock,
                })
            })
            .map_err(|error| HeldForecastScheduleError::SlotProfile { index, error })?;
        let held_slot = HeldForecastSlot {
            capacity_reporting_started_at_seconds: private_crossing
                .as_ref()
                .and_then(|crossing| crossing.capacity_reporting_started_at().wire_value()),
            departure_terminal_id: &schedule.terminal_id,
            gate: input.gate,
            now_milliseconds: input.now_milliseconds,
            slot: OperationalForecastSlot {
                cancellation_reason: slot.cancellation_reason,
                crossing: slot.crossing.as_ref(),
                has_passed: slot.has_passed,
                mate_id: &slot.mate_id,
                tide: projected.tide.as_ref(),
                weather: projected.weather.as_ref(),
            },
            slot_hour_seconds: clock.hour_seconds,
            slot_time_milliseconds: clock.time_milliseconds,
            terminal_present: ready.terminal.is_some(),
            total_capacity,
            weather_context: environment.weather_adjustment_index(),
        };
        // off mode never reads history; any reachable candidate uses the settled index
        let demand_history = demand_index.as_ref().map_or(
            DemandShockAdjustmentHistory::Raw(&[]),
            DemandShockAdjustmentHistory::Indexed,
        );
        let outcome = run_held_forecast_schedule_slot(
            &mut state,
            telemetry,
            HeldForecastScheduleSlotInput {
                mode: input.mode,
                held: held_slot,
                historical: HeldForecastScheduleHistoricalInput {
                    comparable,
                    persisted_full_bias,
                    profile,
                    record_summary: history.record_summary(),
                    route_arrival_id: &schedule.mate_id,
                },
                candidate_history: demand_history,
            },
            HeldForecastScheduleAuthorities {
                calendar: ports.pacific_calendar,
                pow2: ports.pow2,
                weight_projection: &mut route_estimator,
            },
            || ports.projection.format_cancelled_label(clock),
        )
        .await
        .map_err(|error| HeldForecastScheduleError::SlotBuild { index, error })?;
        let (estimate, estimate_capacity) = match outcome {
            // the original continue leaves only the previous estimate intact
            ForecastScheduleSlotModeOutcome::SkippedMissingBaseline => {
                (slot.estimate.clone(), slot.estimate_capacity)
            }
            ForecastScheduleSlotModeOutcome::Published { estimate, .. } => (
                Some(estimate.estimate),
                slot.crossing
                    .as_ref()
                    .and_then(|crossing| crossing.cancelled_estimate_capacity()),
            ),
        };
        snapshot.slots.push(ExactForecastSlotSnapshot {
            estimate,
            estimate_capacity,
            time: slot.time,
            tide: projected.tide,
            weather: projected.weather,
        });
    }
    Ok(snapshot)
}

#[cfg(test)]
#[path = "forecast_schedule_coordinator_tests.rs"]
mod tests;
