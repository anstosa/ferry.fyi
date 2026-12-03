//! Bind the async capacity actor to the existing generation-safe WSF schedule cache.

use crate::{contract::Vessel, persistence::wsf_capacity_crossing_sql::WsfCapacityCrossingRow};

use super::{
    forecast_live_crossing::{ForecastLiveCrossing, LiveCrossingValue},
    forecast_postgres_crossing::{ForecastPostgresCrossingError, ForecastPostgresCrossingRow},
    forecast_public_request::PublicForecastLiveSchedule,
    forecast_worker_input::ForecastCapacityReportingStartedAtObservation,
    wsf_capacity_group_async::{
        WsfCapacityCachedCrossing, WsfCapacityCachedPredecessorRow, WsfCapacityGroupCache,
    },
    wsf_capacity_refresh_async::WsfCapacityRefreshAsyncCache,
    wsf_capacity_schedule_cache::{
        WsfCapacityScheduleCacheError, WsfCapacityScheduleReceiptPort, WsfCapacityScheduleTarget,
        WsfCommittedCapacityCrossing, capacity_schedule_receipt, capacity_vessel_snapshot,
    },
    wsf_capacity_transaction::{CapacityScheduleReceipt, CapacityVesselSnapshot},
    wsf_public_schedule_cache::{
        WsfPublicScheduleCache, WsfPublicScheduleCrossingTarget, WsfPublicScheduleHandle,
    },
    wsf_schedule_pair_refresh::{wsf_date_to_timestamp, wsf_schedule_key},
};

/// Name a cached number that cannot be represented by the installed PostgreSQL model.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfCapacityCachedField {
    ArrivalId,
    CapacityReportingStartedAt,
    DepartureDelta,
    DepartureId,
    DepartureTime,
    DriveUpCapacity,
    ReservableCapacity,
    TotalCapacity,
}

impl<P: WsfCapacityAsyncCachePort> WsfCapacityRefreshAsyncCache for WsfCapacityAsyncCache<'_, P> {
    type AffectedSchedule = WsfPublicScheduleHandle;
    type Schedule = WsfCapacityScheduleTarget;
    type Vessel = P::VesselHandle;

    /// Delegate the receive clock to the narrow actor authority.
    fn now_ms(&mut self) -> i64 {
        WsfCapacityAsyncCache::now_ms(self)
    }

    /// Preserve UUID allocation in outer actor order.
    fn next_uuid(&mut self) -> String {
        WsfCapacityAsyncCache::next_uuid(self)
    }

    /// Preserve every provider vessel lookup, including zero.
    fn find_capacity_vessel(&mut self, provider_vessel_id: &str) -> Option<Self::Vessel> {
        WsfCapacityAsyncCache::find_capacity_vessel(self, provider_vessel_id)
    }

    /// Delegate the exact vessel snapshot conversion.
    fn capacity_vessel_snapshot(
        &mut self,
        vessel: &Self::Vessel,
    ) -> Result<CapacityVesselSnapshot, Self::Error> {
        WsfCapacityAsyncCache::capacity_vessel_snapshot(self, vessel)
    }

    /// Decode through the accepted WSF date helper.
    fn parse_capacity_departure(&mut self, departure: &str) -> Result<i64, Self::Error> {
        WsfCapacityAsyncCache::parse_capacity_departure(self, departure)
    }

    /// Delegate exact cache receipt capture.
    fn capacity_schedule_receipt(
        &mut self,
        departure_id: &str,
        arrival_id: &str,
        departure_time: i64,
    ) -> Result<Option<CapacityScheduleReceipt<Self::Schedule>>, Self::Error> {
        WsfCapacityAsyncCache::capacity_schedule_receipt(
            self,
            departure_id,
            arrival_id,
            departure_time,
        )
    }

    /// Publish only the retained predecessor identity.
    fn publish_capacity_repair(&mut self, repaired: Self::RepairHandle) -> Result<(), Self::Error> {
        WsfCapacityAsyncCache::publish_capacity_repair(self, repaired)
    }

    /// Read the original directed schedule key.
    fn capacity_schedule_key(&mut self, schedule: &Self::Schedule) -> String {
        WsfCapacityAsyncCache::capacity_schedule_key(self, schedule)
    }

    /// Link one committed row only to its retained slot target.
    fn link_capacity_slot(
        &mut self,
        schedule: &Self::Schedule,
        crossing: &WsfCapacityCrossingRow,
        vessel: Option<&Self::Vessel>,
    ) -> Result<(), Self::Error> {
        WsfCapacityAsyncCache::link_capacity_slot(self, schedule, crossing, vessel)
    }

    /// Move the captured logical schedule into fanout ownership.
    fn take_affected_schedule(&mut self, schedule: Self::Schedule) -> Self::AffectedSchedule {
        WsfCapacityAsyncCache::take_affected_schedule(self, schedule)
    }
}

/// Keep receipt authority, cache evidence and committed-row decoding failures distinct.
#[derive(Debug, PartialEq)]
pub enum WsfCapacityAsyncCacheError<E> {
    CachedNumber(WsfCapacityCachedField),
    CommittedRow(ForecastPostgresCrossingError),
    InvalidDepartureTime { value_bits: u64 },
    Receipt(WsfCapacityScheduleCacheError<E>),
}

/// Supply only non-cache authorities needed by the held async refresh actor.
pub trait WsfCapacityAsyncCachePort: WsfCapacityScheduleReceiptPort {
    type VesselHandle;

    /// Sample capacity receipt time at the source call site.
    fn now_ms(&mut self) -> i64;

    /// Allocate one source-compatible UUID in caller order.
    fn next_uuid(&mut self) -> String;

    /// Look up every provider vessel string, including the source's zero identifier.
    fn find_capacity_vessel(&mut self, provider_vessel_id: &str) -> Option<Self::VesselHandle>;

    /// Borrow the complete cached vessel represented by an actor-owned handle.
    fn capacity_vessel<'a>(&self, vessel: &'a Self::VesselHandle) -> &'a Vessel;
}

/// Retain the exact cached predecessor identity until its physical group commits.
pub struct WsfCapacityCachedRepairTarget(WsfPublicScheduleCrossingTarget);

/// Join actor-owned effects to the existing in-memory schedule cache without live I/O.
pub struct WsfCapacityAsyncCache<'a, P> {
    cache: &'a WsfPublicScheduleCache,
    port: &'a mut P,
}

impl<'a, P: WsfCapacityAsyncCachePort> WsfCapacityAsyncCache<'a, P> {
    /// Borrow the installed cache and actor-owned clock/provider authority.
    pub fn new(cache: &'a WsfPublicScheduleCache, port: &'a mut P) -> Self {
        Self { cache, port }
    }

    /// Sample capacity receipt time without consulting the schedule cache.
    pub fn now_ms(&mut self) -> i64 {
        self.port.now_ms()
    }

    /// Allocate the next source identity in actor order.
    pub fn next_uuid(&mut self) -> String {
        self.port.next_uuid()
    }

    /// Resolve the actual cached vessel without completing an unknown provider shape.
    pub fn find_capacity_vessel(&mut self, id: &str) -> Option<P::VesselHandle> {
        self.port.find_capacity_vessel(id)
    }

    /// Freeze the vessel fields persisted by the physical capacity transaction.
    pub fn capacity_vessel_snapshot(
        &self,
        vessel: &P::VesselHandle,
    ) -> Result<CapacityVesselSnapshot, WsfCapacityAsyncCacheError<P::Error>> {
        capacity_vessel_snapshot(self.port.capacity_vessel(vessel))
            .map_err(WsfCapacityAsyncCacheError::Receipt)
    }

    /// Parse one provider departure without introducing an alternate date parser.
    pub fn parse_capacity_departure(
        &mut self,
        departure: &str,
    ) -> Result<i64, WsfCapacityAsyncCacheError<P::Error>> {
        checked_capacity_departure(departure)
    }

    /// Capture one schedule receipt through the accepted timing and slot helper.
    pub fn capacity_schedule_receipt(
        &mut self,
        departure_id: &str,
        arrival_id: &str,
        departure_time: i64,
    ) -> Result<
        Option<CapacityScheduleReceipt<WsfCapacityScheduleTarget>>,
        WsfCapacityAsyncCacheError<P::Error>,
    > {
        capacity_schedule_receipt(
            self.cache,
            self.port,
            departure_id,
            arrival_id,
            departure_time,
        )
        .map_err(WsfCapacityAsyncCacheError::Receipt)
    }

    /// Publish the committed predecessor repair only to the captured crossing identity.
    pub fn publish_capacity_repair(
        &mut self,
        target: WsfCapacityCachedRepairTarget,
    ) -> Result<(), WsfCapacityAsyncCacheError<P::Error>> {
        let _published_to_current = target.0.publish_repaired_crossing();
        Ok(())
    }

    /// Preserve affected-schedule deduplication by the original exact key.
    pub fn capacity_schedule_key(&self, schedule: &WsfCapacityScheduleTarget) -> String {
        schedule.schedule().with_forecast_key(str::to_owned)
    }

    /// Decode and link one committed SQL row only to its captured source slot.
    pub fn link_capacity_slot(
        &self,
        schedule: &WsfCapacityScheduleTarget,
        row: &WsfCapacityCrossingRow,
        vessel: Option<&P::VesselHandle>,
    ) -> Result<(), WsfCapacityAsyncCacheError<P::Error>> {
        let crossing = committed_crossing(row).map_err(WsfCapacityAsyncCacheError::CommittedRow)?;
        let vessel = vessel.map(|vessel| self.port.capacity_vessel(vessel));
        let _published_to_current = schedule.publish_committed(&crossing, vessel);
        Ok(())
    }

    /// Move the captured logical schedule into affected-schedule fanout.
    pub fn take_affected_schedule(
        &self,
        schedule: WsfCapacityScheduleTarget,
    ) -> WsfPublicScheduleHandle {
        schedule.into_schedule()
    }
}

/// Preserve the source's malformed-date zero while rejecting unrepresentable timestamps.
fn checked_capacity_departure<E>(departure: &str) -> Result<i64, WsfCapacityAsyncCacheError<E>> {
    let timestamp = wsf_date_to_timestamp(departure);
    // Rust conversion is admitted only inside the exact JavaScript safe-integer domain
    if !timestamp.is_finite()
        || timestamp.fract() != 0.0
        || timestamp.abs() > 9_007_199_254_740_991.0
    {
        return Err(WsfCapacityAsyncCacheError::InvalidDepartureTime {
            value_bits: timestamp.to_bits(),
        });
    }
    Ok(timestamp as i64)
}

impl<P: WsfCapacityAsyncCachePort> WsfCapacityGroupCache for WsfCapacityAsyncCache<'_, P> {
    type Error = WsfCapacityAsyncCacheError<P::Error>;
    type RepairHandle = WsfCapacityCachedRepairTarget;

    /// Delegate the model method clock read to the actor authority.
    fn now_seconds(&mut self) -> f64 {
        self.port.local_now_seconds()
    }

    /// Reproduce sorted cache predecessor selection without a persistence read.
    fn previous_crossing(
        &mut self,
        departure_id: &str,
        arrival_id: &str,
        departure_time: i64,
    ) -> Result<Option<WsfCapacityCachedCrossing<Self::RepairHandle>>, Self::Error> {
        // the source date helper samples a fresh local clock for its zero sentinel
        let lookup_seconds = if departure_time == 0 {
            self.port.local_now_seconds()
        } else {
            departure_time as f64
        };
        let date = self
            .port
            .pacific_service_date(lookup_seconds)
            .map_err(|error| {
                WsfCapacityAsyncCacheError::Receipt(
                    WsfCapacityScheduleCacheError::ResolveServiceDate(error),
                )
            })?;
        // a cache miss matches the source's null predecessor result
        let Some(schedule) = self
            .cache
            .get(&wsf_schedule_key(departure_id, arrival_id, &date))
        else {
            return Ok(None);
        };
        // a first or unmatched slot has no prior cached crossing
        let Some(previous) = schedule.capacity_predecessor(departure_time as f64) else {
            return Ok(None);
        };
        // only pre-capacity records need the original model resolver fallback
        let fallback_reporting_started_at = if previous.private.is_none() {
            self.port.reporting_started_at(&previous.crossing)
        } else {
            None
        };
        let row = cached_predecessor(
            &previous.crossing,
            previous.private.as_ref(),
            fallback_reporting_started_at,
        )?;
        Ok(Some(WsfCapacityCachedCrossing {
            handle: WsfCapacityCachedRepairTarget(previous.target),
            row,
        }))
    }
}

/// Decode the committed row through the shared historical crossing authority.
fn committed_crossing(
    row: &WsfCapacityCrossingRow,
) -> Result<WsfCommittedCapacityCrossing, ForecastPostgresCrossingError> {
    WsfCommittedCapacityCrossing::from_postgres_row(ForecastPostgresCrossingRow {
        id: row.id,
        arrival_id: row.arrival_id,
        departure_delta: row.departure_delta,
        departure_id: row.departure_id,
        departure_time: row.departure_time,
        drive_up_capacity: row.drive_up_capacity,
        capacity_report_updated_at: row.capacity_report_updated_at,
        capacity_reporting_started_at: row.capacity_reporting_started_at,
        has_drive_up: row.has_drive_up,
        has_reservations: row.has_reservations,
        is_cancelled: row.is_cancelled,
        reservable_capacity: row.reservable_capacity,
        total_capacity: row.total_capacity,
        vessel_id: row.vessel_id.clone(),
        vessel_name: row.vessel_name.clone(),
    })
}

/// Project only fields consumed by the cached predecessor predicates and repair evidence.
fn cached_predecessor<E>(
    crossing: &ForecastLiveCrossing,
    private: Option<&super::forecast_worker_input::ForecastWorkerPrivateCrossingObservation>,
    fallback_reporting_started_at: Option<f64>,
) -> Result<WsfCapacityCachedPredecessorRow, WsfCapacityAsyncCacheError<E>> {
    // reject private route evidence from a different cached crossing
    if private.is_some_and(|private| !private.arrival_id.matches_canonical(&crossing.arrival_id)) {
        return Err(WsfCapacityAsyncCacheError::CachedNumber(
            WsfCapacityCachedField::ArrivalId,
        ));
    }
    // keep departure validation separate for precise held-boundary diagnostics
    if private.is_some_and(|private| {
        !private
            .departure_id
            .matches_canonical(&crossing.departure_id)
    }) {
        return Err(WsfCapacityAsyncCacheError::CachedNumber(
            WsfCapacityCachedField::DepartureId,
        ));
    }
    Ok(WsfCapacityCachedPredecessorRow {
        arrival_id: Some(exact_text_i32(
            &crossing.arrival_id,
            WsfCapacityCachedField::ArrivalId,
        )?),
        capacity_reporting_started_at: match private
            .map(|private| &private.capacity_reporting_started_at)
        {
            Some(ForecastCapacityReportingStartedAtObservation::Number(value)) => Some(
                exact_f64_i32(*value, WsfCapacityCachedField::CapacityReportingStartedAt)?,
            ),
            Some(
                ForecastCapacityReportingStartedAtObservation::Absent
                | ForecastCapacityReportingStartedAtObservation::Null,
            ) => None,
            None => fallback_reporting_started_at
                .map(|value| {
                    exact_f64_i32(value, WsfCapacityCachedField::CapacityReportingStartedAt)
                })
                .transpose()?,
        },
        departure_delta: crossing
            .departure_delta
            .map(|value| exact_f64_i32(value, WsfCapacityCachedField::DepartureDelta))
            .transpose()?,
        departure_id: Some(exact_text_i32(
            &crossing.departure_id,
            WsfCapacityCachedField::DepartureId,
        )?),
        departure_time: Some(exact_f64_i32(
            crossing.departure_time,
            WsfCapacityCachedField::DepartureTime,
        )?),
        drive_up_capacity: exact_live_i32(
            crossing.drive_up_capacity,
            WsfCapacityCachedField::DriveUpCapacity,
        )?,
        has_drive_up: crossing.has_drive_up.non_null(),
        has_reservations: crossing.has_reservations.non_null(),
        is_cancelled: crossing.is_cancelled.non_null(),
        reservable_capacity: exact_live_i32(
            crossing.reservable_capacity,
            WsfCapacityCachedField::ReservableCapacity,
        )?,
        total_capacity: exact_live_i32(
            crossing.total_capacity,
            WsfCapacityCachedField::TotalCapacity,
        )?,
        vessel_id: crossing.vessel_id.clone().flatten(),
    })
}

/// Parse a canonical route string only within the PostgreSQL integer domain.
fn exact_text_i32<E>(
    value: &str,
    field: WsfCapacityCachedField,
) -> Result<i32, WsfCapacityAsyncCacheError<E>> {
    value
        .parse::<i32>()
        .map_err(|_| WsfCapacityAsyncCacheError::CachedNumber(field))
}

/// Preserve explicit null or absence while validating a present numeric model field.
fn exact_live_i32<E>(
    value: LiveCrossingValue<f64>,
    field: WsfCapacityCachedField,
) -> Result<Option<i32>, WsfCapacityAsyncCacheError<E>> {
    match value {
        LiveCrossingValue::Missing | LiveCrossingValue::Null => Ok(None),
        LiveCrossingValue::Value(value) => exact_f64_i32(value, field).map(Some),
    }
}

/// Reject fractional, nonfinite or out-of-range cached numbers without truncation.
fn exact_f64_i32<E>(
    value: f64,
    field: WsfCapacityCachedField,
) -> Result<i32, WsfCapacityAsyncCacheError<E>> {
    // the cast is safe only after the exact integer and range guards
    if !value.is_finite()
        || value.fract() != 0.0
        || value < f64::from(i32::MIN)
        || value > f64::from(i32::MAX)
    {
        return Err(WsfCapacityAsyncCacheError::CachedNumber(field));
    }
    Ok(value as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        contract::Crossing,
        jobs::{
            forecast_postgres_crossing::ForecastPostgresCrossingField,
            forecast_worker_input::{
                ForecastWorkerPrivateCrossingObservation, ForecastWorkerRawRouteId,
            },
            wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
            wsf_schedule_pair_refresh::{
                WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel,
            },
        },
        persistence::wsf_capacity_crossing_sql::WsfCapacityCrossingTimestamp,
    };

    /// Record clock use while supplying inert non-cache authorities.
    struct TestPort {
        date_inputs: Vec<f64>,
        local_calls: usize,
    }

    impl WsfCapacityProjectedTimingClock for TestPort {
        type Error = ();
        type PacificServiceDate = String;

        /// Return the synthetic current instant used by the zero sentinel.
        fn local_now_seconds(&mut self) -> f64 {
            self.local_calls += 1;
            1_795_571_600.0
        }

        /// Record the instant used to resolve the cache service date.
        fn pacific_service_date(&mut self, epoch_seconds: f64) -> Result<String, Self::Error> {
            self.date_inputs.push(epoch_seconds);
            Ok("2026-11-24".to_owned())
        }
    }

    impl WsfCapacityScheduleReceiptPort for TestPort {
        /// This fixture has no pre-capacity retained reporting stamp.
        fn reporting_started_at(&mut self, _crossing: &ForecastLiveCrossing) -> Option<f64> {
            None
        }
    }

    impl WsfCapacityAsyncCachePort for TestPort {
        type VesselHandle = Vessel;

        /// The predecessor test does not sample receive time.
        fn now_ms(&mut self) -> i64 {
            0
        }

        /// The predecessor test does not allocate identities.
        fn next_uuid(&mut self) -> String {
            String::new()
        }

        /// The predecessor test has no vessel cache.
        fn find_capacity_vessel(
            &mut self,
            _provider_vessel_id: &str,
        ) -> Option<Self::VesselHandle> {
            None
        }

        /// Return the supplied fixture vessel without changing its shape.
        fn capacity_vessel<'a>(&self, vessel: &'a Self::VesselHandle) -> &'a Vessel {
            vessel
        }
    }

    /// Build one complete cached crossing for held-boundary projections.
    fn crossing() -> ForecastLiveCrossing {
        ForecastLiveCrossing {
            arrival_id: "8".to_owned(),
            departure_delta: Some(60.0),
            departure_id: "7".to_owned(),
            departure_time: 100.0,
            drive_up_capacity: LiveCrossingValue::Value(12.0),
            capacity_report_updated_at: Some(Some(99.0)),
            has_drive_up: LiveCrossingValue::Value(true),
            has_reservations: LiveCrossingValue::Value(false),
            is_cancelled: LiveCrossingValue::Value(false),
            reservable_capacity: LiveCrossingValue::Null,
            total_capacity: LiveCrossingValue::Value(144.0),
            vessel_id: Some(Some("4".to_owned())),
            vessel_name: Some(Some("Tacoma".to_owned())),
        }
    }

    /// Build the current-date cache fixture with a zero slot and one earlier crossing.
    fn zero_departure_pair() -> WsfSchedulePairData<Crossing, Vessel> {
        let slot = |time, crossing| WsfSchedulePairSlot {
            allows_passengers: true,
            allows_vehicles: true,
            arrival_time: None,
            cancellation_reason: None,
            crossing,
            has_passed: false,
            mate_id: "8".to_owned(),
            time,
            vessel: WsfScheduleSlotVessel::Fallback {
                abbreviation: "fallback".to_owned(),
                id: "0".to_owned(),
                name: "Fallback".to_owned(),
                speed: 0.0,
                tall_vehicle_capacity: 0.0,
                vehicle_capacity: 0.0,
                vessel_watch_url: String::new(),
            },
            vessel_position: None,
            wuid: format!("slot-{time}"),
        };
        WsfSchedulePairData {
            date: "2026-11-24".to_owned(),
            forecast_source_updated_at: None,
            key: "7-8-2026-11-24".to_owned(),
            mate_id: "8".to_owned(),
            slots: vec![
                slot(
                    -100.0,
                    Some(Crossing {
                        arrival_id: "8".to_owned(),
                        departure_delta: None,
                        departure_id: "7".to_owned(),
                        departure_time: -100.0,
                        drive_up_capacity: 12.0,
                        capacity_report_updated_at: Some(Some(-90.0)),
                        has_drive_up: true,
                        has_reservations: false,
                        is_cancelled: false,
                        reservable_capacity: 0.0,
                        total_capacity: 144.0,
                        vessel_id: None,
                        vessel_name: None,
                    }),
                ),
                slot(0.0, None),
            ],
            source_updated_at: 10.0,
            terminal_id: "7".to_owned(),
            valid_range: None,
        }
    }

    /// Resolve a zero departure against the fresh current date before selecting its predecessor.
    #[test]
    fn zero_departure_predecessor_uses_fresh_local_date() {
        let cache = WsfPublicScheduleCache::default();
        cache.publish(zero_departure_pair());
        let mut port = TestPort {
            date_inputs: Vec::new(),
            local_calls: 0,
        };
        // end the adapter borrow before inspecting the recorded clock evidence
        let previous = {
            let mut adapter = WsfCapacityAsyncCache::new(&cache, &mut port);
            WsfCapacityGroupCache::previous_crossing(&mut adapter, "7", "8", 0)
                .unwrap()
                .expect("zero slot has a cached predecessor")
        };
        assert_eq!(previous.row.departure_time, Some(-100));
        assert_eq!(port.local_calls, 1);
        assert_eq!(port.date_inputs, vec![1_795_571_600.0]);
    }

    /// Reuse the actual crossing decoder and preserve required SQL null rejection.
    #[test]
    fn committed_projection_rejects_required_null() {
        let row = WsfCapacityCrossingRow {
            id: 1,
            arrival_id: None,
            departure_delta: None,
            departure_id: Some(7),
            departure_time: Some(100),
            drive_up_capacity: Some(12),
            capacity_report_updated_at: Some(99),
            capacity_reporting_started_at: None,
            has_drive_up: Some(true),
            has_reservations: Some(false),
            is_cancelled: Some(false),
            reservable_capacity: None,
            total_capacity: Some(144),
            vessel_id: Some("4".to_owned()),
            vessel_name: Some("Tacoma".to_owned()),
            created_at: WsfCapacityCrossingTimestamp { unix_micros: 1 },
            updated_at: WsfCapacityCrossingTimestamp { unix_micros: 2 },
        };
        assert!(matches!(
            committed_crossing(&row),
            Err(ForecastPostgresCrossingError::RequiredNull {
                field: ForecastPostgresCrossingField::ArrivalId,
            }),
        ));
    }

    /// Use the retained model resolver only when no private observation exists.
    #[test]
    fn predecessor_projection_preserves_fallback_and_explicit_null() {
        let crossing = crossing();
        let fallback = cached_predecessor::<()>(&crossing, None, Some(44.0)).unwrap();
        assert_eq!(fallback.capacity_reporting_started_at, Some(44));
        assert_eq!(fallback.reservable_capacity, None);
        let private = ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(8),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Null,
            departure_id: ForecastWorkerRawRouteId::Int4(7),
        };
        let explicit_null =
            cached_predecessor::<()>(&crossing, Some(&private), Some(44.0)).unwrap();
        assert_eq!(explicit_null.capacity_reporting_started_at, None);
    }

    /// Reject private route evidence from a different cached crossing.
    #[test]
    fn predecessor_projection_rejects_private_route_mismatch() {
        let private = ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(9),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Absent,
            departure_id: ForecastWorkerRawRouteId::Int4(7),
        };
        assert!(matches!(
            cached_predecessor::<()>(&crossing(), Some(&private), None),
            Err(WsfCapacityAsyncCacheError::CachedNumber(
                WsfCapacityCachedField::ArrivalId,
            )),
        ));
    }

    /// Preserve the accepted malformed fallback but reject a saturating Rust conversion.
    #[test]
    fn departure_projection_is_checked_before_integer_conversion() {
        assert_eq!(checked_capacity_departure::<()>("malformed"), Ok(0));
        let huge = format!("/Date({}-0000)/", "9".repeat(400));
        assert!(matches!(
            checked_capacity_departure::<()>(&huge),
            Err(WsfCapacityAsyncCacheError::InvalidDepartureTime { .. }),
        ));
    }
}
