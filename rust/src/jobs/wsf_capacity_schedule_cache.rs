//! Bind physical capacity transactions to their original WSF schedule slots.

use crate::contract::Vessel;

use super::{
    forecast_live_crossing::ForecastLiveCrossing,
    forecast_pacific_calendar::{ForecastPacificCalendar, ForecastPacificCalendarError},
    forecast_postgres_crossing::{ForecastPostgresCrossingError, ForecastPostgresCrossingRow},
    forecast_public_request::PublicForecastLiveSchedule,
    forecast_worker_input::{
        ForecastCapacityReportingStartedAtObservation, ForecastWorkerPrivateCrossingObservation,
    },
    public_schedule_historical_read::PublicHistoricalCrossing,
    wsf_capacity_projected_timing::{
        WsfCapacityProjectedTimingClock, WsfCapacityProjectedTimingError,
        wsf_capacity_projected_departure,
    },
    wsf_capacity_refresh::{
        CapacityGroupCommit, CapacityGroupInput, WsfCapacityRefreshEffects,
        WsfCapacityRefreshError, WsfCapacityRefreshResult, WsfCapacityTerminal,
        refresh_wsf_capacity,
    },
    wsf_capacity_transaction::{
        CapacityScheduleReceipt, CapacitySlotReceipt, CapacityVesselSnapshot,
        PreparedCapacityGroup, try_prepare_capacity_group,
    },
    wsf_owned_schedule_crossing::WsfOwnedScheduleCrossing,
    wsf_public_schedule_cache::{
        WsfPublicScheduleCache, WsfPublicScheduleHandle, WsfPublicScheduleSlotTarget,
    },
    wsf_schedule_pair_refresh::wsf_schedule_key,
};

#[path = "../../spikes/js_number_text.rs"]
mod js_number_text;

/// Retain the original schedule even when it had no matching slot at receipt.
#[derive(Clone)]
pub struct WsfCapacityScheduleTarget(CapacityTarget);

#[derive(Clone)]
enum CapacityTarget {
    ScheduleOnly(WsfPublicScheduleHandle),
    Slot(WsfPublicScheduleSlotTarget),
}

impl WsfCapacityScheduleTarget {
    /// Borrow the actual schedule for affected-key ordering without cloning its publication.
    pub fn schedule(&self) -> &WsfPublicScheduleHandle {
        match &self.0 {
            CapacityTarget::ScheduleOnly(schedule) => schedule,
            CapacityTarget::Slot(target) => target.schedule(),
        }
    }

    /// Move only the original source handle into the worker batch.
    pub fn into_schedule(self) -> WsfPublicScheduleHandle {
        match self.0 {
            CapacityTarget::ScheduleOnly(schedule) => schedule,
            CapacityTarget::Slot(target) => target.into_schedule(),
        }
    }

    /// Publish one decoded durable row only to the originally captured source slot.
    pub fn publish_committed(
        &self,
        crossing: &WsfCommittedCapacityCrossing,
        vessel: Option<&Vessel>,
    ) -> bool {
        match &self.0 {
            CapacityTarget::ScheduleOnly(_) => false,
            CapacityTarget::Slot(slot) => slot.publish_committed_crossing(&crossing.0, vessel),
        }
    }
}

/// Keep the verified crossing projections behind the committed row adapter's own boundary.
pub struct WsfCommittedCapacityCrossing(WsfOwnedScheduleCrossing);

pub use super::wsf_owned_schedule_crossing::WsfOwnedScheduleCrossingError as WsfCapacityCrossingRowError;

impl WsfCommittedCapacityCrossing {
    /// Decode the exact database-backed columns used by public schedule publication.
    pub fn from_postgres_row(
        row: ForecastPostgresCrossingRow,
    ) -> Result<Self, ForecastPostgresCrossingError> {
        WsfOwnedScheduleCrossing::from_postgres_row(row).map(Self)
    }

    /// Admit typed committed rows without substituting numbers or flags for a SQL NULL.
    pub fn from_decoded_row(
        row: PublicHistoricalCrossing,
        private: ForecastWorkerPrivateCrossingObservation,
    ) -> Result<Self, WsfCapacityCrossingRowError> {
        WsfOwnedScheduleCrossing::from_decoded_row(row, private).map(Self)
    }

    /// Admit a committed raw crossing while preserving never-present fields.
    pub fn from_live(
        public: ForecastLiveCrossing,
        private: ForecastWorkerPrivateCrossingObservation,
    ) -> Result<Self, WsfCapacityCrossingRowError> {
        WsfOwnedScheduleCrossing::from_live(public, private).map(Self)
    }
}

/// Supply only the clock and retained-crossing fields needed to capture a schedule receipt.
pub trait WsfCapacityScheduleReceiptPort:
    WsfCapacityProjectedTimingClock<PacificServiceDate = String>
{
    /// Observe the reporting stamp on this exact retained crossing object.
    fn reporting_started_at(&mut self, crossing: &ForecastLiveCrossing) -> Option<f64>;
}

/// Keep live provider, timing, private model and committed row authorities explicit.
pub trait WsfCapacityScheduleCachePort:
    WsfCapacityProjectedTimingClock<PacificServiceDate = String>
{
    type Crossing;

    /// Fetch the bounded terminal capacity response.
    fn fetch_capacity(&mut self) -> Result<Option<Vec<WsfCapacityTerminal>>, Self::Error>;

    /// Sample the source clock after a present response.
    fn now_ms(&mut self) -> i64;

    /// Provide distinct source poll and group identities.
    fn next_uuid(&mut self) -> String;

    /// Read the original cached vessel, including the provider's zero ID lookup.
    fn find_vessel(&mut self, provider_vessel_id: &str) -> Option<Vessel>;

    /// Resolve the provider timestamp within the admitted integer database domain.
    fn parse_departure_time(&mut self, departure: &str) -> i64;

    /// Observe the reporting stamp on this exact retained crossing object, not a fresh row.
    fn reporting_started_at(&mut self, crossing: &ForecastLiveCrossing) -> Option<f64>;

    /// Return only after the physical group commits; failed attempts must not publish their links.
    fn commit_capacity_group(
        &mut self,
        prepared: &PreparedCapacityGroup<WsfCapacityScheduleTarget>,
        vessel: Option<&CapacityVesselSnapshot>,
    ) -> Result<CapacityGroupCommit<WsfCapacityScheduleTarget, Self::Crossing>, Self::Error>;

    /// Publish a committed predecessor repair to the actual retained crossing authority.
    fn publish_repaired_crossing(
        &mut self,
        crossing: &mut Self::Crossing,
    ) -> Result<(), Self::Error>;

    /// Borrow the admitted public and private crossing from the same committed object.
    ///
    /// The bound row adapter must not disguise nullable fields as canonical numbers.
    fn committed_crossing<'a>(
        &self,
        crossing: &'a Self::Crossing,
    ) -> &'a WsfCommittedCapacityCrossing;
}

impl<P: WsfCapacityScheduleCachePort> WsfCapacityScheduleReceiptPort for P {
    /// Delegate receipt observation to the installed synchronous cache boundary.
    fn reporting_started_at(&mut self, crossing: &ForecastLiveCrossing) -> Option<f64> {
        WsfCapacityScheduleCachePort::reporting_started_at(self, crossing)
    }
}

/// Preserve provider failures separately from a departure identity formatting fault.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfCapacityScheduleCacheError<E> {
    Port(E),
    ResolveServiceDate(E),
    ResolveProjectedTiming(WsfCapacityProjectedTimingError<E>),
    VesselTerminalFormatting,
}

type RefreshResult<E> = Result<
    WsfCapacityRefreshResult<WsfPublicScheduleHandle>,
    WsfCapacityRefreshError<WsfCapacityScheduleCacheError<E>>,
>;

/// Feed actual committed affected handles to the short refresh in first-key order.
pub fn refresh_wsf_capacity_for_schedule_cache<P: WsfCapacityScheduleCachePort>(
    cache: &WsfPublicScheduleCache,
    port: &mut P,
) -> RefreshResult<P::Error> {
    let result = refresh_wsf_capacity(&mut CapacityCacheEffects { cache, port })?;
    // only the transaction-local slot target is dropped before forecast fanout
    Ok(match result {
        WsfCapacityRefreshResult::SkippedNoResponse => WsfCapacityRefreshResult::SkippedNoResponse,
        WsfCapacityRefreshResult::Refreshed {
            affected_schedules,
            committed_groups,
            linked_slots,
            stats,
            terminals,
        } => WsfCapacityRefreshResult::Refreshed {
            affected_schedules: affected_schedules
                .into_iter()
                .map(WsfCapacityScheduleTarget::into_schedule)
                .collect(),
            committed_groups,
            linked_slots,
            stats,
            terminals,
        },
    })
}

struct CapacityCacheEffects<'a, P> {
    cache: &'a WsfPublicScheduleCache,
    port: &'a mut P,
}

/// Capture the actual directed schedule and first strict-equivalent source slot.
pub fn capacity_schedule_receipt<P: WsfCapacityScheduleReceiptPort>(
    cache: &WsfPublicScheduleCache,
    port: &mut P,
    departure_id: &str,
    arrival_id: &str,
    departure_time: i64,
) -> Result<
    Option<CapacityScheduleReceipt<WsfCapacityScheduleTarget>>,
    WsfCapacityScheduleCacheError<P::Error>,
> {
    // only the source parser's zero timestamp sentinel consults the current clock
    let lookup_seconds = if departure_time == 0 {
        port.local_now_seconds()
    } else {
        departure_time as f64
    };
    let date = port
        .pacific_service_date(lookup_seconds)
        .map_err(WsfCapacityScheduleCacheError::ResolveServiceDate)?;
    // a proved cache miss may affect stats; a date resolution error may not
    let Some(schedule) = cache.get(&wsf_schedule_key(departure_id, arrival_id, &date)) else {
        return Ok(None);
    };
    let (slot, receipt) =
        schedule.with_capacity_slot(departure_time as f64, |record, captured| {
            // an existing schedule without this slot still participates in affected fanout
            let Some((target, slot, private)) = captured else {
                return Ok((None, None));
            };
            let estimate = slot.estimate.as_ref();
            let receipt = CapacitySlotReceipt {
                crossing_reporting_started_at: match private
                    .map(|private| &private.capacity_reporting_started_at)
                {
                    Some(ForecastCapacityReportingStartedAtObservation::Number(value)) => {
                        Some(*value)
                    }
                    Some(
                        ForecastCapacityReportingStartedAtObservation::Null
                        | ForecastCapacityReportingStartedAtObservation::Absent,
                    ) => None,
                    // the pre-capacity provider record retains its original model resolver
                    None => slot
                        .crossing
                        .as_ref()
                        .and_then(|crossing| port.reporting_started_at(crossing)),
                },
                estimate_drive_up_capacity: match slot.estimate_capacity {
                    Some(capacity) => capacity.drive_up.non_null(),
                    None => estimate.map(|estimate| estimate.drive_up_capacity),
                },
                forecast_full_probability: estimate.and_then(|estimate| estimate.full_probability),
                forecast_full_risk: estimate
                    .and_then(|estimate| estimate.full_risk)
                    .map(|risk| risk.as_str().to_owned()),
                forecast_source: estimate
                    .and_then(|estimate| estimate.source)
                    .map(|source| source.as_str().to_owned()),
                projected_departure_at: wsf_capacity_projected_departure(record, slot, port)
                    .map_err(WsfCapacityScheduleCacheError::ResolveProjectedTiming)?,
            };
            Ok((Some(target), Some(receipt)))
        })?;
    let target = match slot {
        Some(slot) => CapacityTarget::Slot(slot),
        None => CapacityTarget::ScheduleOnly(schedule),
    };
    Ok(Some(CapacityScheduleReceipt {
        schedule: WsfCapacityScheduleTarget(target),
        slot: receipt,
    }))
}

impl<P: WsfCapacityScheduleCachePort> CapacityCacheEffects<'_, P> {
    /// Retain the exact directed schedule and first strict-equivalent source slot.
    fn schedule_receipt(
        &mut self,
        departure_id: &str,
        arrival_id: &str,
        departure_time: i64,
    ) -> Result<
        Option<CapacityScheduleReceipt<WsfCapacityScheduleTarget>>,
        WsfCapacityScheduleCacheError<P::Error>,
    > {
        capacity_schedule_receipt(
            self.cache,
            self.port,
            departure_id,
            arrival_id,
            departure_time,
        )
    }
}

impl<P: WsfCapacityScheduleCachePort> WsfCapacityRefreshEffects for CapacityCacheEffects<'_, P> {
    type Crossing = P::Crossing;
    type Error = WsfCapacityScheduleCacheError<P::Error>;
    type Schedule = WsfCapacityScheduleTarget;
    type Vessel = Vessel;

    /// Forward the source provider response without looking at cached schedules.
    fn fetch_capacity(&mut self) -> Result<Option<Vec<WsfCapacityTerminal>>, Self::Error> {
        self.port
            .fetch_capacity()
            .map_err(WsfCapacityScheduleCacheError::Port)
    }

    /// Keep capacity receipt time separate from the forecast rate guard.
    fn now_ms(&mut self) -> i64 {
        self.port.now_ms()
    }

    /// Allocate identities in the original poll and group order.
    fn next_uuid(&mut self) -> String {
        self.port.next_uuid()
    }

    /// Resolve the known vessel without filling unknown provider fields.
    fn find_vessel(&mut self, id: &str) -> Option<Vessel> {
        self.port.find_vessel(id)
    }

    /// Keep timestamp conversion explicit at the provider authority.
    fn parse_departure_time(&mut self, departure: &str) -> i64 {
        self.port.parse_departure_time(departure)
    }

    /// Freeze every causal receipt once before handing the group to commit authority.
    fn execute_group_transaction(
        &mut self,
        input: CapacityGroupInput,
        vessel: Option<&Vessel>,
    ) -> Result<CapacityGroupCommit<Self::Schedule, Self::Crossing>, Self::Error> {
        let vessel = vessel.map(capacity_vessel_snapshot).transpose()?;
        let prepared = try_prepare_capacity_group(input, |departure, arrival, time| {
            self.schedule_receipt(departure, arrival, time)
        })?;
        self.port
            .commit_capacity_group(&prepared, vessel.as_ref())
            .map_err(WsfCapacityScheduleCacheError::Port)
    }

    /// Publish durable predecessor repairs before the first committed schedule link.
    fn publish_repaired_crossing(
        &mut self,
        crossing: &mut Self::Crossing,
    ) -> Result<(), Self::Error> {
        self.port
            .publish_repaired_crossing(crossing)
            .map_err(WsfCapacityScheduleCacheError::Port)
    }

    /// Preserve deduplication by original exact directed schedule key.
    fn schedule_key(&mut self, target: &Self::Schedule) -> String {
        target.schedule().with_forecast_key(str::to_owned)
    }

    /// Link to the captured source slot only while that slot stays in the current publication.
    fn link_committed_slot(
        &mut self,
        target: &mut Self::Schedule,
        crossing: &Self::Crossing,
        vessel: Option<&Vessel>,
    ) -> Result<(), Self::Error> {
        // node still counts a successful commit to a detached old slot but never patches its replacement
        if let CapacityTarget::Slot(slot) = &target.0 {
            let crossing = self.port.committed_crossing(crossing);
            let _published_to_current = slot.publish_committed_crossing(&crossing.0, vessel);
        }
        Ok(())
    }
}

/// Distinguish invalid clock evidence from times outside the reviewed Pacific table.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfCapacityServiceDateError {
    InvalidTime,
    Calendar(ForecastPacificCalendarError),
}

/// Use the reviewed Pacific table for a capacity clock's service-date projection.
pub fn reviewed_capacity_pacific_date(
    epoch_seconds: f64,
) -> Result<String, WsfCapacityServiceDateError> {
    ForecastPacificCalendar::project_service_date(epoch_seconds)
        .map_err(WsfCapacityServiceDateError::Calendar)?
        .ok_or(WsfCapacityServiceDateError::InvalidTime)
}

#[cfg(test)]
mod date_tests {
    use super::*;

    /// Match original toWsfDate at the 03:00 boundary on both Pacific transition days.
    #[test]
    fn reviewed_capacity_date_matches_source_dst_boundaries() {
        // replay original source outputs at the second before and at 03:00
        for (seconds, date) in [
            (1_772_963_999.0, "2026-03-07"),
            (1_772_964_000.0, "2026-03-08"),
            (1_793_530_799.0, "2026-10-31"),
            (1_793_530_800.0, "2026-11-01"),
        ] {
            assert_eq!(reviewed_capacity_pacific_date(seconds).as_deref(), Ok(date));
        }
        assert_eq!(
            reviewed_capacity_pacific_date(f64::NAN),
            Err(WsfCapacityServiceDateError::InvalidTime),
        );
    }
}

/// Project the original capacity vessel with ECMAScript terminal-ID spelling.
pub fn capacity_vessel_snapshot<E>(
    vessel: &Vessel,
) -> Result<CapacityVesselSnapshot, WsfCapacityScheduleCacheError<E>> {
    let departing_terminal_id = vessel
        .departing_terminal_id
        .map(js_number_text::number_to_string)
        .transpose()
        .map_err(|_| WsfCapacityScheduleCacheError::VesselTerminalFormatting)?;
    Ok(CapacityVesselSnapshot {
        departed_time: vessel.departed_time,
        departing_terminal_id: departing_terminal_id.map(|text| text.as_str().to_owned()),
        name: vessel.name.clone(),
        scheduled_departure_time: vessel.scheduled_departure_time,
    })
}

#[cfg(test)]
#[path = "wsf_capacity_schedule_cache_tests.rs"]
mod tests;
