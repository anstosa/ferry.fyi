//! Own the actual WSF publication without erasing partial-vessel field presence.

use std::{
    cell::RefCell,
    cmp::Ordering,
    collections::HashMap,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering as AtomicOrdering},
};

#[cfg(test)]
use crate::contract::Crossing;
use crate::contract::Vessel;

use super::{
    forecast_exact_async_custody::{
        ExactForecastCompletionOwner, ExactForecastLiveSource, ExactForecastSourceCapture,
    },
    forecast_exact_cache_identity::{ExactForecastSnapshotIndex, same_source_revision},
    forecast_live_crossing::ForecastLiveCrossing,
    forecast_public_readiness::public_forecast_ready_for,
    forecast_public_request::PublicForecastLiveSchedule,
    forecast_worker_input::{
        ForecastWorkSchedule, ForecastWorkSlot, ForecastWorkVessel,
        ForecastWorkerPrivateCrossingObservation,
    },
    wsf_owned_schedule_crossing::{WsfOwnedScheduleCrossing, WsfOwnedSchedulePhysicalCrossing},
    wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
    wsf_schedule_pair_refresh::{
        ReadyWsfSchedulePair, WsfSchedulePairData, WsfSchedulePairEffects, WsfScheduleSlotVessel,
    },
};

static NEXT_CORRECTED_CROSSING_IDENTITY: AtomicU64 = AtomicU64::new(1);

/// Retain the same source object while allowing each response to freeze its own observation.
#[derive(Clone)]
pub struct WsfPublicScheduleHandle(Rc<RefCell<WsfPublicScheduleState>>);

/// Separate source slot-array replacement from response-only copy-on-write publication.
struct WsfPublicScheduleState {
    corrected_crossing_identities: HashMap<usize, u64>,
    crossing_generations: HashMap<usize, u64>,
    physical_crossings: HashMap<usize, WsfOwnedSchedulePhysicalCrossing>,
    private_crossings: HashMap<usize, ForecastWorkerPrivateCrossingObservation>,
    publication: Rc<WsfPublicScheduleRecord>,
    slot_generation: u64,
}

/// Retain one actual pre-transaction slot identity without exposing cache storage.
#[derive(Clone)]
pub(crate) struct WsfPublicScheduleSlotTarget {
    generation: u64,
    schedule: WsfPublicScheduleHandle,
    slot_index: usize,
}

/// Retain one cached crossing identity for post-commit in-place predecessor repair.
#[derive(Clone)]
pub(crate) struct WsfPublicScheduleCrossingTarget {
    crossing_generation: u64,
    slot: WsfPublicScheduleSlotTarget,
}

/// Carry the original cached crossing fields and its mutation target together.
pub(crate) struct WsfPublicScheduleCachedPredecessor {
    pub crossing: ForecastLiveCrossing,
    pub private: Option<ForecastWorkerPrivateCrossingObservation>,
    pub target: WsfPublicScheduleCrossingTarget,
}

/// Retain one live Crossing object, its physical row, and its exact schedule-slot target.
#[derive(Clone)]
pub struct WsfPublicScheduleCorrectedCrossing {
    assigned_vessel_id: Option<String>,
    crossing: ForecastLiveCrossing,
    identity: u64,
    physical: WsfOwnedSchedulePhysicalCrossing,
    target: WsfPublicScheduleCorrectedCrossingTarget,
}

/// Keep synchronous in-memory correction scoped to one unchanged provider slot array.
#[derive(Clone)]
struct WsfPublicScheduleCorrectedCrossingTarget {
    generation: u64,
    identity: u64,
    schedule: WsfPublicScheduleHandle,
    slot_index: usize,
}

impl WsfPublicScheduleCorrectedCrossing {
    /// Borrow the assigned vessel ID from the live source slot.
    pub fn assigned_vessel_id(&self) -> Option<&str> {
        self.assigned_vessel_id.as_deref()
    }

    /// Borrow the current public crossing projection captured from the source object.
    pub fn crossing(&self) -> &ForecastLiveCrossing {
        &self.crossing
    }

    /// Return stable reference identity for duplicate correction discovery.
    pub const fn object_identity(&self) -> u64 {
        self.identity
    }

    /// Return the exact physical database row selected for this model object.
    pub const fn physical(&self) -> WsfOwnedSchedulePhysicalCrossing {
        self.physical
    }

    /// Publish the synchronous instance field assignment before its SQL task settles.
    pub fn publish_departure_delta(&self, departure_delta: i32) -> bool {
        self.target.publish_departure_delta(departure_delta)
    }
}

impl WsfPublicScheduleHandle {
    /// Borrow the current publication in constant time without cloning any slots.
    pub fn snapshot(&self) -> Rc<WsfPublicScheduleRecord> {
        Rc::clone(&self.0.borrow().publication)
    }

    /// Compare logical source objects, not their current publication revisions.
    pub fn same_object(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// Read the first live correction slot without cloning the schedule or its slot array.
    pub fn corrected_departure_slot(
        &self,
        departure_time: f64,
    ) -> Option<WsfPublicScheduleCorrectedCrossing> {
        let state = self.0.borrow();
        let slot_index = state
            .publication
            .slots
            .iter()
            .position(|slot| slot.time == departure_time)?;
        let slot = &state.publication.slots[slot_index];
        let crossing = slot.crossing.clone()?;
        let physical = state.physical_crossings.get(&slot_index).copied()?;
        let identity = state
            .corrected_crossing_identities
            .get(&slot_index)
            .copied()?;
        let assigned_vessel_id = match &slot.vessel {
            WsfScheduleSlotVessel::Cached(vessel) => Some(vessel.id.clone()),
            WsfScheduleSlotVessel::Fallback { id, .. } => Some(id.clone()),
        };
        Some(WsfPublicScheduleCorrectedCrossing {
            assigned_vessel_id,
            crossing,
            identity,
            physical,
            target: WsfPublicScheduleCorrectedCrossingTarget {
                generation: state.slot_generation,
                identity,
                schedule: self.clone(),
                slot_index,
            },
        })
    }

    /// Inspect the first JavaScript-strict slot match and retain its source generation.
    pub(crate) fn with_capacity_slot<R>(
        &self,
        departure_time: f64,
        inspect: impl FnOnce(
            &WsfPublicScheduleRecord,
            Option<(
                WsfPublicScheduleSlotTarget,
                &WsfPublicScheduleSlot,
                Option<&ForecastWorkerPrivateCrossingObservation>,
            )>,
        ) -> R,
    ) -> R {
        let state = self.0.borrow();
        // JavaScript find selects the first strict numeric time match
        let match_index = state
            .publication
            .slots
            .iter()
            .position(|slot| slot.time == departure_time);
        // only a matched source slot receives a mutation target
        let matched = match_index.map(|slot_index| {
            let target = WsfPublicScheduleSlotTarget {
                generation: state.slot_generation,
                schedule: self.clone(),
                slot_index,
            };
            (
                target,
                &state.publication.slots[slot_index],
                state.private_crossings.get(&slot_index),
            )
        });
        inspect(&state.publication, matched)
    }

    /// Select the source's sorted predecessor while retaining its exact crossing revision.
    pub(crate) fn capacity_predecessor(
        &self,
        departure_time: f64,
    ) -> Option<WsfPublicScheduleCachedPredecessor> {
        let state = self.0.borrow();
        let mut departure_times: Vec<f64> = state
            .publication
            .slots
            .iter()
            .map(|slot| slot.time)
            .collect();
        // match JavaScript numeric sort for admitted finite provider timestamps
        departure_times.sort_by(|left, right| left.partial_cmp(right).unwrap_or(Ordering::Equal));
        let departure_index = departure_times
            .iter()
            .position(|time| *time == departure_time)?;
        // the first sorted element has no predecessor
        if departure_index == 0 {
            return None;
        }
        let previous_time = departure_times[departure_index - 1];
        let slot_index = state
            .publication
            .slots
            .iter()
            .position(|slot| slot.time == previous_time)?;
        let crossing = state.publication.slots[slot_index].crossing.clone()?;
        let slot = WsfPublicScheduleSlotTarget {
            generation: state.slot_generation,
            schedule: self.clone(),
            slot_index,
        };
        Some(WsfPublicScheduleCachedPredecessor {
            crossing,
            private: state.private_crossings.get(&slot_index).cloned(),
            target: WsfPublicScheduleCrossingTarget {
                crossing_generation: state
                    .crossing_generations
                    .get(&slot_index)
                    .copied()
                    .unwrap_or(0),
                slot,
            },
        })
    }
}

impl WsfPublicScheduleCorrectedCrossingTarget {
    /// Mutate only the same retained Crossing object and keep its identity stable.
    fn publish_departure_delta(&self, departure_delta: i32) -> bool {
        let mut state = self.schedule.0.borrow_mut();
        // provider replacement or crossing replacement invalidates this captured source object
        if state.slot_generation != self.generation
            || state
                .corrected_crossing_identities
                .get(&self.slot_index)
                .copied()
                != Some(self.identity)
            || self.slot_index >= state.publication.slots.len()
        {
            return false;
        }
        // a persisted model object must retain both public and private physical projections
        let Some(physical) = state.physical_crossings.get_mut(&self.slot_index) else {
            return false;
        };
        physical.departure_delta = Some(departure_delta);
        let Some(crossing) = Rc::make_mut(&mut state.publication).slots[self.slot_index]
            .crossing
            .as_mut()
        else {
            return false;
        };
        crossing.departure_delta = Some(f64::from(departure_delta));
        true
    }
}

impl WsfPublicScheduleSlotTarget {
    /// Return the original logical schedule for affected-schedule fanout.
    pub(crate) fn schedule(&self) -> &WsfPublicScheduleHandle {
        &self.schedule
    }

    /// Move the retained logical schedule into committed affected fanout.
    pub(crate) fn into_schedule(self) -> WsfPublicScheduleHandle {
        self.schedule
    }

    /// Publish committed fields only while the captured source slot array still exists.
    pub(crate) fn publish_committed_crossing(
        &self,
        crossing: &WsfOwnedScheduleCrossing,
        vessel: Option<&Vessel>,
    ) -> bool {
        let mut state = self.schedule.0.borrow_mut();
        // a full provider publication invalidates every target into the replaced slot array
        if state.slot_generation != self.generation
            || self.slot_index >= state.publication.slots.len()
        {
            return false;
        }
        let next_crossing_generation = state
            .crossing_generations
            .get(&self.slot_index)
            .copied()
            .unwrap_or(0)
            .checked_add(1)
            .expect("WSF public schedule crossing generation exhausted");
        state
            .crossing_generations
            .insert(self.slot_index, next_crossing_generation);
        // capacity commits replace the Sequelize object even when its physical row is unchanged
        if let Some(physical) = crossing.physical() {
            state.physical_crossings.insert(self.slot_index, physical);
            state.corrected_crossing_identities.insert(
                self.slot_index,
                NEXT_CORRECTED_CROSSING_IDENTITY.fetch_add(1, AtomicOrdering::Relaxed),
            );
        } else {
            // a projection without physical authority cannot inherit the previous object's row
            state.physical_crossings.remove(&self.slot_index);
            state.corrected_crossing_identities.remove(&self.slot_index);
        }
        // publish all three projections from the same committed row under one cache borrow
        state
            .private_crossings
            .insert(self.slot_index, crossing.private().clone());
        let slot = &mut Rc::make_mut(&mut state.publication).slots[self.slot_index];
        slot.crossing = Some(crossing.public().clone());
        // an unknown capacity vessel preserves the schedule provider's existing vessel shape
        if let Some(vessel) = vessel {
            slot.vessel = WsfScheduleSlotVessel::Cached(vessel.clone());
        }
        true
    }
}

impl WsfPublicScheduleCrossingTarget {
    /// Zero only the same cached crossing object captured before the database commit.
    pub(crate) fn publish_repaired_crossing(&self) -> bool {
        let mut state = self.slot.schedule.0.borrow_mut();
        // reject a replaced slot array or any later crossing assignment in this slot
        if state.slot_generation != self.slot.generation
            || state
                .crossing_generations
                .get(&self.slot.slot_index)
                .copied()
                .unwrap_or(0)
                != self.crossing_generation
            || self.slot.slot_index >= state.publication.slots.len()
        {
            return false;
        }
        // require the retained crossing object to remain present in its original slot
        let Some(crossing) = Rc::make_mut(&mut state.publication).slots[self.slot.slot_index]
            .crossing
            .as_mut()
        else {
            return false;
        };
        crossing.drive_up_capacity = super::forecast_live_crossing::LiveCrossingValue::Value(0.0);
        crossing.reservable_capacity = super::forecast_live_crossing::LiveCrossingValue::Value(0.0);
        true
    }
}

impl ExactForecastLiveSource for WsfPublicScheduleHandle {
    /// Copy worker input and retain the actual source allocation, not its old revision.
    fn capture_forecast_work(&self) -> ExactForecastSourceCapture {
        let state = self.0.borrow();
        let record = &state.publication;
        let work = ForecastWorkSchedule {
            date: record.date.clone(),
            key: record.key.clone(),
            mate_id: record.mate_id.clone(),
            terminal_id: record.terminal_id.clone(),
            slots: record.slots.iter().map(forecast_work_slot).collect(),
            source_updated_at: record.source_updated_at,
            valid_range: record.valid_range.clone(),
        };
        ExactForecastSourceCapture::with_owned_private(
            work,
            self.0.clone(),
            state.private_crossings.clone(),
        )
    }
}

/// Freeze the worker slot without inventing fields for a provider fallback.
fn forecast_work_slot(slot: &WsfPublicScheduleSlot) -> ForecastWorkSlot {
    let vessel = match &slot.vessel {
        WsfScheduleSlotVessel::Cached(vessel) => vessel.clone().into(),
        WsfScheduleSlotVessel::Fallback {
            abbreviation,
            id,
            name,
            speed,
            tall_vehicle_capacity,
            vehicle_capacity,
            vessel_watch_url,
        } => ForecastWorkVessel::Partial {
            abbreviation: abbreviation.clone(),
            id: id.clone(),
            name: name.clone(),
            speed: *speed,
            tall_vehicle_capacity: *tall_vehicle_capacity,
            vehicle_capacity: *vehicle_capacity,
            vessel_watch_url: vessel_watch_url.clone(),
        },
    };
    ForecastWorkSlot {
        allows_passengers: slot.allows_passengers,
        allows_vehicles: slot.allows_vehicles,
        arrival_time: slot.arrival_time,
        cancellation_reason: slot.cancellation_reason,
        crossing: slot.crossing.clone(),
        estimate: slot.estimate.clone(),
        estimate_capacity: slot.estimate_capacity,
        has_passed: slot.has_passed,
        mate_id: slot.mate_id.clone(),
        time: slot.time,
        vessel,
        vessel_position: slot.vessel_position,
        tide: slot.tide.clone(),
        weather: slot.weather.clone(),
        wuid: slot.wuid.clone(),
    }
}

impl ExactForecastCompletionOwner for RefCell<WsfPublicScheduleState> {
    /// Retain response snapshots while publishing only matched forecast slot fields.
    fn apply_forecast_patch(&self, snapshots: &ExactForecastSnapshotIndex<'_>) {
        let mut state = self.borrow_mut();
        let record = &mut state.publication;
        // reject a different key or revision without copying the current publication
        let Some(patch) = snapshots.patch_for(&record.key, record.source_updated_at) else {
            return;
        };
        // avoid copying a shared revision when no current slot actually matches
        if Rc::strong_count(record) != 1
            && !record
                .slots
                .iter()
                .any(|slot| patch.for_time(slot.time).is_some())
        {
            return;
        }
        // preserve all provider fields and the original order
        for slot in &mut Rc::make_mut(record).slots {
            // lookup uses the same source time identity as the canonical owner
            if let Some(next) = patch.for_time(slot.time) {
                slot.estimate = next.estimate.clone();
                slot.estimate_capacity = next.estimate_capacity;
                slot.tide = next.tide.clone();
                slot.weather = next.weather.clone();
            }
        }
    }

    /// Stamp only the unchanged revision, without modifying any held response.
    fn stamp_forecast_if_current(&self, captured_revision: Option<Option<f64>>) -> bool {
        let mut state = self.borrow_mut();
        let record = &mut state.publication;
        // a refresh received during compute must remain unstamped
        if !same_source_revision(record.source_updated_at, captured_revision) {
            return false;
        }
        // an equal stamp needs no copy even when held by a response
        if record.forecast_source_updated_at != captured_revision {
            Rc::make_mut(record).forecast_source_updated_at = captured_revision;
        }
        true
    }
}

impl PublicForecastLiveSchedule for WsfPublicScheduleHandle {
    /// Inspect the exact keyed worker identity without cloning a response.
    fn with_forecast_key<R>(&self, inspect: impl FnOnce(&str) -> R) -> R {
        inspect(&self.0.borrow().publication.key)
    }

    /// Inspect the source service date without reformatting it.
    fn with_forecast_date<R>(&self, inspect: impl FnOnce(&str) -> R) -> R {
        inspect(&self.0.borrow().publication.date)
    }

    /// Share the exact finite revision and vehicle-slot readiness guard.
    fn is_forecast_ready(&self) -> bool {
        let state = self.0.borrow();
        let record = &state.publication;
        public_forecast_ready_for(
            record.source_updated_at,
            record.forecast_source_updated_at,
            || {
                record
                    .slots
                    .iter()
                    .all(|slot| !slot.allows_vehicles || slot.estimate.is_some())
            },
        )
    }
}

/// Preserve the original cache owner's exact directed schedule keys.
#[derive(Clone, Default)]
pub struct WsfPublicScheduleCache {
    state: Rc<RefCell<WsfPublicScheduleCacheState>>,
}

/// Keep constant-time indexing beside JavaScript object creation order.
#[derive(Default)]
struct WsfPublicScheduleCacheState {
    ordered_handles: Vec<WsfPublicScheduleHandle>,
    schedules: HashMap<String, WsfPublicScheduleHandle>,
}

/// Return the retained object and whether this publication created it.
pub struct WsfPublicSchedulePublication {
    pub schedule: WsfPublicScheduleHandle,
    pub was_created: bool,
}

impl WsfPublicScheduleCache {
    /// Retain the currently indexed schedule without starting any work.
    pub fn get(&self, key: &str) -> Option<WsfPublicScheduleHandle> {
        self.state.borrow().schedules.get(key).cloned()
    }

    /// Clone handles in the exact creation order returned by `Object.values`.
    pub fn ordered_handles(&self) -> Vec<WsfPublicScheduleHandle> {
        self.state.borrow().ordered_handles.clone()
    }

    /// Clear both the schedule index and its source creation order.
    pub fn purge(&self) {
        let mut state = self.state.borrow_mut();
        state.schedules.clear();
        state.ordered_handles.clear();
    }

    /// Keep canonical-only fixtures without exposing a provider path that loses row observations.
    #[cfg(test)]
    pub fn publish(
        &self,
        data: WsfSchedulePairData<Crossing, Vessel>,
    ) -> WsfPublicSchedulePublication {
        self.publish_record(
            WsfPublicScheduleRecord::from(data),
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
        )
    }

    /// Install raw crossing values and private observations in final provider slot order.
    pub fn publish_owned(
        &self,
        data: WsfSchedulePairData<WsfOwnedScheduleCrossing, Vessel>,
    ) -> WsfPublicSchedulePublication {
        let mut corrected_crossing_identities = HashMap::new();
        let mut physical_crossings = HashMap::new();
        let mut private_crossings = HashMap::new();
        let record = WsfPublicScheduleRecord::from_pair_data(data, |slot_index, crossing| {
            let (public, private, physical) = crossing.into_parts();
            private_crossings.insert(slot_index, private);
            // only selected PostgreSQL instances can start physical correction SQL
            if let Some(physical) = physical {
                physical_crossings.insert(slot_index, physical);
                corrected_crossing_identities.insert(
                    slot_index,
                    NEXT_CORRECTED_CROSSING_IDENTITY.fetch_add(1, AtomicOrdering::Relaxed),
                );
            }
            public
        });
        self.publish_record(
            record,
            corrected_crossing_identities,
            physical_crossings,
            private_crossings,
        )
    }

    /// Replace a slot array and its associated observations under the same cache borrow.
    fn publish_record(
        &self,
        record: WsfPublicScheduleRecord,
        corrected_crossing_identities: HashMap<usize, u64>,
        physical_crossings: HashMap<usize, WsfOwnedSchedulePhysicalCrossing>,
        private_crossings: HashMap<usize, ForecastWorkerPrivateCrossingObservation>,
    ) -> WsfPublicSchedulePublication {
        let record = Rc::new(record);
        let mut state = self.state.borrow_mut();
        // getOrCreate/update/save is synchronous and retains the existing model identity
        if let Some(schedule) = state.schedules.get(&record.key) {
            let mut schedule_state = schedule.0.borrow_mut();
            let next_generation = schedule_state
                .slot_generation
                .checked_add(1)
                .expect("WSF public schedule slot generation exhausted");
            schedule_state.publication = record;
            schedule_state.corrected_crossing_identities = corrected_crossing_identities;
            schedule_state.crossing_generations = HashMap::new();
            schedule_state.physical_crossings = physical_crossings;
            // private observations belong only to slots in the replaced source array
            schedule_state.private_crossings = private_crossings;
            schedule_state.slot_generation = next_generation;
            return WsfPublicSchedulePublication {
                schedule: schedule.clone(),
                was_created: false,
            };
        }
        let key = record.key.clone();
        let schedule = WsfPublicScheduleHandle(Rc::new(RefCell::new(WsfPublicScheduleState {
            corrected_crossing_identities,
            crossing_generations: HashMap::new(),
            physical_crossings,
            private_crossings,
            publication: record,
            slot_generation: 1,
        })));
        // hyphenated directed schedule keys are non-index JavaScript object properties
        state.ordered_handles.push(schedule.clone());
        state.schedules.insert(key, schedule.clone());
        WsfPublicSchedulePublication {
            schedule,
            was_created: true,
        }
    }

    /// Run legacy canonical-only fixture reconciliation without changing its inputs.
    #[cfg(test)]
    pub fn publish_ready<E>(
        &self,
        ready: ReadyWsfSchedulePair<Crossing, Vessel>,
        effects: &mut E,
    ) -> WsfPublicSchedulePublication
    where
        E: WsfSchedulePairEffects<Crossing = Crossing, Vessel = Vessel>,
    {
        self.publish(ready.into_publication(effects))
    }

    /// Finish provider reconciliation before indexing private observations by final slot.
    pub fn publish_owned_ready<E>(
        &self,
        ready: ReadyWsfSchedulePair<WsfOwnedScheduleCrossing, Vessel>,
        effects: &mut E,
    ) -> WsfPublicSchedulePublication
    where
        E: WsfSchedulePairEffects<Crossing = WsfOwnedScheduleCrossing, Vessel = Vessel>,
    {
        self.publish_owned(ready.into_publication(effects))
    }
}

#[cfg(test)]
#[path = "wsf_public_schedule_provider_tests.rs"]
mod provider_tests;

#[cfg(test)]
#[path = "wsf_public_schedule_cache_order_tests.rs"]
mod order_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::{
        forecast_worker_input::{
            ForecastCapacityReportingStartedAtObservation, ForecastWorkerRawRouteId,
        },
        wsf_schedule_pair_refresh::WsfSchedulePairSlot,
    };

    /// Build one provider replacement with deliberately stable source identities.
    fn pair_data<C>() -> WsfSchedulePairData<C, Vessel> {
        WsfSchedulePairData {
            date: "2026-11-24".to_owned(),
            forecast_source_updated_at: None,
            key: "7-8-2026-11-24".to_owned(),
            mate_id: "8".to_owned(),
            slots: vec![WsfSchedulePairSlot {
                allows_passengers: true,
                allows_vehicles: true,
                arrival_time: Some(200.0),
                cancellation_reason: None,
                crossing: None,
                has_passed: false,
                mate_id: "8".to_owned(),
                time: 100.0,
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
                wuid: "stable-slot".to_owned(),
            }],
            source_updated_at: 10.0,
            terminal_id: "7".to_owned(),
            valid_range: None,
        }
    }

    /// Build one committed public crossing with a distinguishable capacity value.
    fn crossing(total_capacity: f64) -> ForecastLiveCrossing {
        Crossing {
            arrival_id: "8".to_owned(),
            departure_delta: None,
            departure_id: "7".to_owned(),
            departure_time: 100.0,
            drive_up_capacity: total_capacity,
            capacity_report_updated_at: Some(Some(20.0)),
            has_drive_up: true,
            has_reservations: false,
            is_cancelled: false,
            reservable_capacity: 0.0,
            total_capacity,
            vessel_id: None,
            vessel_name: None,
        }
        .into()
    }

    /// Build the private observation owned by the same committed crossing row.
    fn private_observation(value: f64) -> ForecastWorkerPrivateCrossingObservation {
        ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Text("8".to_owned()),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Number(
                value,
            ),
            departure_id: ForecastWorkerRawRouteId::Text("7".to_owned()),
        }
    }

    /// Build a held fixture without inventing a physical PostgreSQL row ID.
    fn owned_fixture(
        crossing: &ForecastLiveCrossing,
        private: &ForecastWorkerPrivateCrossingObservation,
    ) -> WsfOwnedScheduleCrossing {
        WsfOwnedScheduleCrossing::from_live(crossing.clone(), private.clone()).unwrap()
    }

    /// Replace an indexed provider row without moving its private fields to another occurrence.
    #[test]
    fn owned_provider_replacement_is_occurrence_and_generation_scoped() {
        let cache = WsfPublicScheduleCache::default();
        let first_crossing = crossing(144.0);
        let second_crossing = crossing(188.0);
        let first_private = private_observation(12.0);
        let second_private = private_observation(13.0);
        let mut first = pair_data();
        let mut same_time = first.slots[0].clone();
        first.slots[0].crossing = Some(
            WsfOwnedScheduleCrossing::from_live(first_crossing.clone(), first_private.clone())
                .unwrap(),
        );
        same_time.crossing = Some(
            WsfOwnedScheduleCrossing::from_live(second_crossing.clone(), second_private.clone())
                .unwrap(),
        );
        first.slots.push(same_time);

        let created = cache.publish_owned(first);
        assert!(created.was_created);
        let held = created.schedule.snapshot();
        let target = created.schedule.with_capacity_slot(100.0, |_, matched| {
            let (target, slot, private) = matched.expect("first equal-time slot exists");
            assert_eq!(slot.crossing.as_ref(), Some(&first_crossing));
            assert_eq!(private, Some(&first_private));
            target
        });
        assert_eq!(
            created.schedule.0.borrow().private_crossings.get(&1),
            Some(&second_private)
        );

        let mut replacement = pair_data();
        replacement.slots[0].crossing = Some(
            WsfOwnedScheduleCrossing::from_live(second_crossing.clone(), second_private.clone())
                .unwrap(),
        );
        let replaced = cache.publish_owned(replacement);
        assert!(!replaced.was_created);
        assert!(created.schedule.same_object(&replaced.schedule));
        assert!(
            !target
                .publish_committed_crossing(&owned_fixture(&first_crossing, &first_private), None)
        );
        replaced.schedule.with_capacity_slot(100.0, |_, matched| {
            let (_, slot, private) = matched.expect("replacement retained its new row");
            assert_eq!(slot.crossing.as_ref(), Some(&second_crossing));
            assert_eq!(private, Some(&second_private));
        });
        assert_eq!(replaced.schedule.0.borrow().private_crossings.len(), 1);
        assert_eq!(held.slots[0].crossing.as_ref(), Some(&first_crossing));
        assert_eq!(held.slots[1].crossing.as_ref(), Some(&second_crossing));
    }

    /// Preserve one source target across COW and invalidate it on any provider replacement.
    #[test]
    fn committed_target_is_generation_scoped_and_keeps_private_crossing() {
        let cache = WsfPublicScheduleCache::default();
        let created = cache.publish(pair_data());
        let held_before_commit = created.schedule.snapshot();
        // capture the exact first slot before any committed capacity publication
        let target = created.schedule.with_capacity_slot(100.0, |_, matched| {
            let (target, _, private) = matched.expect("stable provider slot exists");
            assert_eq!(private, None);
            target
        });
        let first_crossing = crossing(144.0);
        let first_private = private_observation(12.0);

        assert!(
            target
                .publish_committed_crossing(&owned_fixture(&first_crossing, &first_private), None)
        );
        assert_eq!(held_before_commit.slots[0].crossing, None);
        // a committed COW retains both the target generation and exact private value
        created.schedule.with_capacity_slot(100.0, |_, matched| {
            let (_, slot, private) = matched.expect("committed source slot exists");
            assert_eq!(slot.crossing.as_ref(), Some(&first_crossing));
            assert_eq!(private, Some(&first_private));
        });
        let held_after_first_commit = created.schedule.snapshot();
        let second_crossing = crossing(188.0);
        let second_private = private_observation(13.0);

        assert!(
            target.publish_committed_crossing(
                &owned_fixture(&second_crossing, &second_private),
                None
            )
        );
        assert_eq!(
            held_after_first_commit.slots[0].crossing.as_ref(),
            Some(&first_crossing)
        );
        // even identical provider identities replace the source slot array and private map
        let replaced = cache.publish(pair_data());
        assert!(created.schedule.same_object(&replaced.schedule));
        assert!(
            !target
                .publish_committed_crossing(&owned_fixture(&first_crossing, &first_private), None)
        );
        replaced.schedule.with_capacity_slot(100.0, |_, matched| {
            let (_, slot, private) = matched.expect("replacement provider slot exists");
            assert_eq!(slot.crossing, None);
            assert_eq!(private, None);
        });
    }

    /// Decode the same physical row projection used by committed capacity persistence.
    fn physical_row(id: i32, delta: Option<i32>) -> WsfOwnedScheduleCrossing {
        WsfOwnedScheduleCrossing::from_postgres_row(
            crate::jobs::forecast_postgres_crossing::ForecastPostgresCrossingRow {
                id,
                arrival_id: Some(8),
                departure_delta: delta,
                departure_id: Some(7),
                departure_time: Some(100),
                drive_up_capacity: Some(12),
                capacity_report_updated_at: Some(20),
                capacity_reporting_started_at: Some(19),
                has_drive_up: Some(true),
                has_reservations: Some(false),
                is_cancelled: Some(false),
                reservable_capacity: Some(0),
                total_capacity: Some(144),
                vessel_id: None,
                vessel_name: None,
            },
        )
        .expect("valid physical crossing")
    }

    /// Capacity creation and replacement rebind correction authority to the exact new object.
    #[test]
    fn committed_capacity_replaces_physical_correction_identity() {
        let cache = WsfPublicScheduleCache::default();
        let schedule = cache.publish(pair_data()).schedule;
        assert!(schedule.corrected_departure_slot(100.0).is_none());
        let target =
            schedule.with_capacity_slot(100.0, |_, matched| matched.expect("provider slot").0);
        assert!(target.publish_committed_crossing(&physical_row(37, None), None));
        let original = schedule
            .corrected_departure_slot(100.0)
            .expect("created row");
        assert_eq!(original.physical().row_id, 37);
        assert!(original.publish_departure_delta(60));
        let corrected = schedule.corrected_departure_slot(100.0).unwrap();
        assert_eq!(corrected.object_identity(), original.object_identity());
        assert_eq!(corrected.physical().departure_delta, Some(60));
        assert_eq!(corrected.crossing().departure_delta, Some(60.0));

        // even a new model object for the same row invalidates its predecessor's correction handle
        assert!(target.publish_committed_crossing(&physical_row(37, Some(60)), None));
        let replaced = schedule.corrected_departure_slot(100.0).unwrap();
        assert_ne!(replaced.object_identity(), corrected.object_identity());
        assert!(!corrected.publish_departure_delta(99));
        // a different physical row now owns both the public and correction projection
        assert!(target.publish_committed_crossing(&physical_row(38, Some(30)), None));
        let latest = schedule.corrected_departure_slot(100.0).unwrap();
        assert_eq!(latest.physical().row_id, 38);
        assert_eq!(latest.physical().departure_delta, Some(30));
        assert!(!replaced.publish_departure_delta(99));
        assert!(latest.publish_departure_delta(40));
        assert_eq!(
            schedule.snapshot().slots[0]
                .crossing
                .as_ref()
                .unwrap()
                .departure_delta,
            Some(40.0)
        );

        // held canonical fixtures cannot accidentally retain authority over an old row
        assert!(target.publish_committed_crossing(
            &owned_fixture(&crossing(144.0), &private_observation(12.0)),
            None
        ));
        assert!(schedule.corrected_departure_slot(100.0).is_none());
        assert!(!latest.publish_departure_delta(99));
    }

    /// Repair only the original predecessor crossing and preserve held response snapshots.
    #[test]
    fn predecessor_repair_is_sorted_and_crossing_identity_scoped() {
        let cache = WsfPublicScheduleCache::default();
        let first_crossing = crossing(144.0);
        let first_private = private_observation(12.0);
        let mut data = pair_data();
        let mut later = data.slots[0].clone();
        later.time = 200.0;
        later.wuid = "later-slot".to_owned();
        data.slots[0].crossing = Some(
            WsfOwnedScheduleCrossing::from_live(first_crossing.clone(), first_private.clone())
                .unwrap(),
        );
        // reverse source order so predecessor selection must sort a detached time list
        data.slots.insert(0, later);
        let created = cache.publish_owned(data);
        let held = created.schedule.snapshot();
        let original = created
            .schedule
            .capacity_predecessor(200.0)
            .expect("sorted predecessor exists");
        assert_eq!(original.crossing, first_crossing);
        let replacement = crossing(188.0);
        let replacement_private = private_observation(13.0);
        let target = created.schedule.with_capacity_slot(100.0, |_, matched| {
            matched.expect("predecessor slot exists").0
        });
        assert!(
            target.publish_committed_crossing(
                &owned_fixture(&replacement, &replacement_private),
                None
            )
        );
        assert!(!original.target.publish_repaired_crossing());
        let current = created
            .schedule
            .capacity_predecessor(200.0)
            .expect("replacement predecessor exists");
        assert_eq!(current.crossing, replacement);
        assert!(current.target.publish_repaired_crossing());
        let repaired = created
            .schedule
            .capacity_predecessor(200.0)
            .expect("repaired predecessor exists");
        assert_eq!(repaired.crossing.drive_up_capacity.as_js_number(), 0.0);
        assert_eq!(repaired.crossing.reservable_capacity.as_js_number(), 0.0);
        assert_eq!(held.slots[1].crossing.as_ref(), Some(&first_crossing));
    }
}
