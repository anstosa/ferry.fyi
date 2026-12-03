//! Bind vessel-status projection to retained Vessel, Schedule, and Terminal model caches.

use super::{
    leaderboard_vessel_snapshot_ingestion::LeaderboardVesselSnapshotMetadata,
    wsf_corrected_departure::{CorrectedDepartureEffects, CorrectedDepartureSlot},
    wsf_gps_delay::{GpsDelaySchedule, GpsDelayScheduleSlot, GpsDelayTerminal},
    wsf_public_schedule_cache::{
        WsfPublicScheduleCache, WsfPublicScheduleCorrectedCrossing, WsfPublicScheduleHandle,
    },
    wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
    wsf_terminal_model_cache::WsfTerminalModelCache,
    wsf_vessel_model_cache::{WsfVesselHandle, WsfVesselModelCache},
    wsf_vessel_status_async::WsfVesselStatusAsyncCache,
    wsf_vessel_status_projection::{
        WsfCachedVesselStatus, WsfVesselStatusProjectionEffects, WsfVesselStatusSchedules,
        WsfVesselStatusUpdate,
    },
};

use crate::contract::MapPoint;

/// Supply the one receive-clock sample owned by the outer vessel-status actor.
pub trait WsfVesselStatusClock {
    /// Return the current epoch-millisecond observation without caching it here.
    fn now_ms(&mut self) -> i64;
}

/// Freeze one actual schedule publication beside its retained cache identity.
#[derive(Clone)]
pub struct WsfVesselStatusCachedSchedule {
    source: WsfPublicScheduleHandle,
    terminal_id: String,
}

impl WsfVesselStatusCachedSchedule {
    /// Borrow the exact terminal ID used by corrected-departure discovery.
    pub fn terminal_id(&self) -> &str {
        &self.terminal_id
    }

    /// Read the current first correction slot from the retained source object.
    pub fn corrected_departure_slot(
        &self,
        departure_time: f64,
    ) -> Option<WsfPublicScheduleCorrectedCrossing> {
        self.source.corrected_departure_slot(departure_time)
    }

    /// Compare the retained source object without exposing mutable cache storage.
    pub fn same_source(&self, other: &WsfPublicScheduleHandle) -> bool {
        self.source.same_object(other)
    }
}

/// Borrow actual model caches while delegating corrected departures to their existing owner.
pub struct WsfVesselStatusCacheEffects<'a, C, B, K, R> {
    clock: &'a mut dyn WsfVesselStatusClock,
    corrections: &'a mut C,
    schedules: &'a WsfPublicScheduleCache,
    terminals: &'a WsfTerminalModelCache<B, K, R>,
    vessels: &'a mut WsfVesselModelCache,
}

impl<'a, C, B, K, R> WsfVesselStatusCacheEffects<'a, C, B, K, R> {
    /// Bind current cache and authority owners without introducing parallel state.
    pub fn new(
        vessels: &'a mut WsfVesselModelCache,
        schedules: &'a WsfPublicScheduleCache,
        terminals: &'a WsfTerminalModelCache<B, K, R>,
        corrections: &'a mut C,
        clock: &'a mut dyn WsfVesselStatusClock,
    ) -> Self {
        Self {
            clock,
            corrections,
            schedules,
            terminals,
            vessels,
        }
    }
}

impl<C, B, K, R> CorrectedDepartureEffects for WsfVesselStatusCacheEffects<'_, C, B, K, R>
where
    C: CorrectedDepartureEffects<Schedule = WsfVesselStatusCachedSchedule>,
{
    type Crossing = C::Crossing;
    type CrossingObjectIdentity = C::CrossingObjectIdentity;
    type Error = C::Error;
    type Schedule = WsfVesselStatusCachedSchedule;
    type UpdateTask = C::UpdateTask;

    /// Delegate the source schedule origin to the existing correction authority.
    fn schedule_terminal_id<'a>(&mut self, schedule: &'a Self::Schedule) -> &'a str {
        self.corrections.schedule_terminal_id(schedule)
    }

    /// Delegate exact source-slot lookup without projecting another schedule representation.
    fn corrected_slot(
        &mut self,
        schedule: &Self::Schedule,
        departure_time_seconds: i64,
    ) -> Option<CorrectedDepartureSlot<Self::Crossing>> {
        self.corrections
            .corrected_slot(schedule, departure_time_seconds)
    }

    /// Delegate object identity to the correction owner that owns crossing references.
    fn crossing_object_identity(
        &mut self,
        crossing: &Self::Crossing,
    ) -> Self::CrossingObjectIdentity {
        self.corrections.crossing_object_identity(crossing)
    }

    /// Delegate the current persisted delta read without copying crossing state.
    fn crossing_departure_delta(&mut self, crossing: &Self::Crossing) -> Option<i64> {
        self.corrections.crossing_departure_delta(crossing)
    }

    /// Delegate update initiation so the existing authority retains task custody.
    fn start_crossing_update(
        &mut self,
        crossing: Self::Crossing,
        departure_delta_seconds: i64,
    ) -> Result<Self::UpdateTask, Self::Error> {
        self.corrections
            .start_crossing_update(crossing, departure_delta_seconds)
    }

    /// Delegate the legacy synchronous join hook without replaying any task.
    fn await_crossing_updates(&mut self, tasks: Vec<Self::UpdateTask>) -> Result<(), Self::Error> {
        self.corrections.await_crossing_updates(tasks)
    }
}

impl<C, B, K, R> WsfVesselStatusProjectionEffects for WsfVesselStatusCacheEffects<'_, C, B, K, R>
where
    C: CorrectedDepartureEffects<Schedule = WsfVesselStatusCachedSchedule>,
{
    type Vessel = WsfVesselHandle;

    /// Resolve the actual same-object Vessel retained by the long metadata cache.
    fn find_cached_vessel(&mut self, vessel_id: &str) -> Option<Self::Vessel> {
        self.vessels.get(vessel_id)
    }

    /// Snapshot only the three status fields read before the accepted projection.
    fn cached_vessel_status(&mut self, vessel: &Self::Vessel) -> WsfCachedVesselStatus {
        vessel.cached_status()
    }

    /// Apply the complete status patch and fail loudly if the accepted ID invariant is violated.
    fn update_cached_vessel(&mut self, vessel: &mut Self::Vessel, update: WsfVesselStatusUpdate) {
        let expected = vessel.id();
        // the projection derives update.id from the same lookup key used to obtain this handle
        assert_eq!(
            update.id, expected,
            "vessel-status projection changed retained cache identity"
        );
        // validated same-object status updates cannot fail at the cache boundary
        if let Err(source) = self.vessels.update_status(vessel, update) {
            panic!("validated vessel-status cache update failed: {source:?}");
        }
    }

    /// Save the already-mutated same-object handle and reject an impossible empty identity.
    fn save_cached_vessel(&mut self, vessel: &mut Self::Vessel) {
        // every hydrated metadata record has already passed the cache's nonempty-ID save guard
        if let Err(source) = self.vessels.save(vessel) {
            panic!("validated vessel-status cache save failed: {source:?}");
        }
    }

    /// Refresh only mutable crossing deltas after a prior synchronous update start.
    fn refresh_gps_schedule_deltas(
        &mut self,
        schedules: &mut WsfVesselStatusSchedules<Self::Schedule>,
    ) {
        assert_eq!(
            schedules.correction_schedules.len(),
            schedules.gps_schedules.len(),
            "vessel-status schedule projections lost source pairing"
        );
        // status processing is synchronous, so only corrected crossing fields can change here
        for (source, gps) in schedules
            .correction_schedules
            .iter()
            .zip(&mut schedules.gps_schedules)
        {
            let publication = source.source.snapshot();
            assert_eq!(
                publication.slots.len(),
                gps.slots.len(),
                "vessel-status schedule slots changed during a synchronous batch"
            );
            // update scalar deltas in place without cloning schedule strings or slot arrays
            for (source_slot, gps_slot) in publication.slots.iter().zip(&mut gps.slots) {
                gps_slot.departure_delta = source_slot
                    .crossing
                    .as_ref()
                    .and_then(|crossing| crossing.departure_delta);
            }
        }
    }
}

impl<C, B, K, R> LeaderboardVesselSnapshotMetadata for WsfVesselStatusCacheEffects<'_, C, B, K, R> {
    /// Read maintenance from the current metadata publication for one exact cache identity.
    fn in_maintenance(&mut self, vessel_id: &str) -> Option<bool> {
        self.vessels
            .get(vessel_id)
            .map(|vessel| vessel.publication().metadata.in_maintenance)
    }
}

impl<C, B, K, R> WsfVesselStatusAsyncCache for WsfVesselStatusCacheEffects<'_, C, B, K, R>
where
    C: CorrectedDepartureEffects<Schedule = WsfVesselStatusCachedSchedule>,
{
    /// Sample the injected receive clock exactly when the outer actor requests it.
    fn now_ms(&mut self) -> i64 {
        self.clock.now_ms()
    }

    /// Snapshot actual public Schedule handles before projecting their GPS read view.
    fn vessel_status_schedules(&mut self) -> WsfVesselStatusSchedules<Self::Schedule> {
        let correction_schedules = self
            .schedules
            .ordered_handles()
            .into_iter()
            .map(|source| {
                let terminal_id = source.snapshot().terminal_id.clone();
                WsfVesselStatusCachedSchedule {
                    source,
                    terminal_id,
                }
            })
            .collect::<Vec<_>>();
        let gps_schedules = correction_schedules
            .iter()
            .map(project_gps_schedule)
            .collect();
        WsfVesselStatusSchedules {
            correction_schedules,
            gps_schedules,
        }
    }

    /// Snapshot actual Terminal publications in JavaScript Object.values order.
    fn vessel_status_terminals(&mut self) -> Vec<GpsDelayTerminal> {
        self.terminals
            .ordered_handles()
            .into_iter()
            .map(|terminal| {
                let publication = terminal.publication();
                GpsDelayTerminal {
                    id: terminal.id().to_owned(),
                    location: MapPoint {
                        // the source GPS arithmetic coerces absent to NaN and null to zero
                        latitude: publication.record.latitude.js_arithmetic_number(),
                        longitude: publication.record.longitude.js_arithmetic_number(),
                    },
                }
            })
            .collect()
    }
}

/// Project the GPS helper's read-only schedule shape from one retained source publication.
fn project_gps_schedule(schedule: &WsfVesselStatusCachedSchedule) -> GpsDelaySchedule {
    let publication = schedule.source.snapshot();
    GpsDelaySchedule {
        mate_id: publication.mate_id.clone(),
        slots: publication
            .slots
            .iter()
            .map(|slot| GpsDelayScheduleSlot {
                arrival_time: slot.arrival_time,
                departure_delta: slot
                    .crossing
                    .as_ref()
                    .and_then(|crossing| crossing.departure_delta),
                time: slot.time,
                vessel_id: Some(match &slot.vessel {
                    WsfScheduleSlotVessel::Cached(vessel) => vessel.id.clone(),
                    WsfScheduleSlotVessel::Fallback { id, .. } => id.clone(),
                }),
            })
            .collect(),
        terminal_id: publication.terminal_id.clone(),
    }
}

#[cfg(test)]
#[path = "wsf_vessel_status_cache_effects_tests.rs"]
mod tests;
