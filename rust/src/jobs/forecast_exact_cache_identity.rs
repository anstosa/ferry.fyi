//! Capture and apply forecast-only generated schedule snapshots with JavaScript identity.

use std::{
    cell::OnceCell,
    collections::HashMap,
    hash::{Hash, Hasher},
};

use super::forecast_live_crossing::ForecastEstimateCapacity;
use crate::contract::{CrossingEstimate, Schedule, SlotTide, SlotWeather};

/// Retain only forecast-owned fields and the exact JavaScript sailing-time number.
#[derive(Clone, Debug, PartialEq)]
pub struct ExactForecastSlotSnapshot {
    pub estimate: Option<CrossingEstimate>,
    pub estimate_capacity: Option<ForecastEstimateCapacity>,
    pub tide: Option<SlotTide>,
    pub time: f64,
    pub weather: Option<SlotWeather>,
}

/// Retain one schedule key, exact source revision and source-ordered slot snapshots.
#[derive(Clone, Debug, PartialEq)]
pub struct ExactForecastScheduleSnapshot {
    pub key: String,
    pub slots: Vec<ExactForecastSlotSnapshot>,
    pub source_updated_at: Option<Option<f64>>,
}

/// Make an f64 lawful as a JavaScript Map key under SameValueZero.
#[derive(Clone, Copy, Debug)]
struct SameValueZeroNumber(u64);

impl SameValueZeroNumber {
    /// Canonicalize both zeros and every NaN while retaining every other binary64 value.
    fn new(value: f64) -> Self {
        // SameValueZero considers positive and negative zero identical
        if value == 0.0 {
            return Self(0);
        }
        // every NaN payload compares equal as a JavaScript Map key
        if value.is_nan() {
            return Self(f64::NAN.to_bits());
        }
        Self(value.to_bits())
    }
}

impl PartialEq for SameValueZeroNumber {
    /// Compare the already-canonicalized JavaScript key representation.
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for SameValueZeroNumber {}

impl Hash for SameValueZeroNumber {
    /// Hash the same canonical bits used by equality.
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

/// Compare omitted, null and numeric revisions with JavaScript strict equality.
pub(super) fn same_source_revision(left: Option<Option<f64>>, right: Option<Option<f64>>) -> bool {
    match (left, right) {
        // undefined matches only undefined
        (None, None) => true,
        // null matches only null
        (Some(None), Some(None)) => true,
        // number equality rejects NaN and treats either signed zero as equal
        (Some(Some(left)), Some(Some(right))) => left == right,
        // every cross-kind comparison fails strict equality
        _ => false,
    }
}

/// Retain one winning schedule snapshot and its lazily indexed sailing values.
struct IndexedForecastScheduleSnapshot<'a> {
    snapshot: &'a ExactForecastScheduleSnapshot,
    slots_by_time: OnceCell<HashMap<SameValueZeroNumber, &'a ExactForecastSlotSnapshot>>,
}

impl<'a> IndexedForecastScheduleSnapshot<'a> {
    /// Build one SameValueZero slot map only when a matching live revision needs it.
    fn slots_by_time(&self) -> &HashMap<SameValueZeroNumber, &'a ExactForecastSlotSnapshot> {
        self.slots_by_time.get_or_init(|| {
            let mut slots_by_time = HashMap::with_capacity(self.snapshot.slots.len());
            // JavaScript Map retains the last duplicate sailing time
            for slot in &self.snapshot.slots {
                slots_by_time.insert(SameValueZeroNumber::new(slot.time), slot);
            }
            slots_by_time
        })
    }
}

/// Borrow one revision-matched schedule winner for generic live-slot application.
#[derive(Clone)]
pub(crate) struct ExactForecastSchedulePatch<'index, 'snapshot> {
    indexed: &'index IndexedForecastScheduleSnapshot<'snapshot>,
}

impl ExactForecastSchedulePatch<'_, '_> {
    /// Select the last SameValueZero duplicate for one exact live sailing time.
    pub(crate) fn for_time(&self, time: f64) -> Option<&ExactForecastSlotSnapshot> {
        self.indexed
            .slots_by_time()
            .get(&SameValueZeroNumber::new(time))
            .copied()
    }
}

/// Index one completed response for repeated application to live schedule handles.
pub(crate) struct ExactForecastSnapshotIndex<'a> {
    snapshots_by_key: HashMap<&'a str, IndexedForecastScheduleSnapshot<'a>>,
}

impl<'a> ExactForecastSnapshotIndex<'a> {
    /// Select the last duplicate schedule key without indexing losing snapshots.
    pub(crate) fn new(snapshots: &'a [ExactForecastScheduleSnapshot]) -> Self {
        let mut snapshots_by_key = HashMap::with_capacity(snapshots.len());
        // JavaScript Map construction keeps the last duplicate schedule key
        for snapshot in snapshots {
            snapshots_by_key.insert(
                snapshot.key.as_str(),
                IndexedForecastScheduleSnapshot {
                    snapshot,
                    slots_by_time: OnceCell::new(),
                },
            );
        }
        Self { snapshots_by_key }
    }

    /// Return one generic patch only when the winning snapshot revision matches exactly.
    pub(crate) fn patch_for(
        &self,
        key: &str,
        source_updated_at: Option<Option<f64>>,
    ) -> Option<ExactForecastSchedulePatch<'_, 'a>> {
        let indexed = self.snapshots_by_key.get(key)?;
        // stale or differently-shaped revisions cannot expose forecast fields
        if !same_source_revision(indexed.snapshot.source_updated_at, source_updated_at) {
            return None;
        }
        Some(ExactForecastSchedulePatch { indexed })
    }

    /// Apply the indexed winner to one live schedule behind exact revision fencing.
    pub(super) fn apply_to(&self, schedule: &mut Schedule) {
        let Some(patch) = self.patch_for(schedule.key.as_str(), schedule.source_updated_at) else {
            return;
        };
        // only matching sailing times receive the three forecast-owned fields
        for slot in &mut schedule.slots {
            let Some(forecast) = patch.for_time(slot.time) else {
                continue;
            };
            slot.estimate = forecast.estimate.clone();
            slot.tide = forecast.tide.clone();
            slot.weather = forecast.weather.clone();
        }
    }
}

/// Capture only worker-returned fields from canonical generated schedules.
pub fn capture_exact_forecast_snapshots(
    schedules: &[Schedule],
) -> Vec<ExactForecastScheduleSnapshot> {
    schedules
        .iter()
        .map(|schedule| ExactForecastScheduleSnapshot {
            key: schedule.key.clone(),
            slots: schedule
                .slots
                .iter()
                .map(|slot| ExactForecastSlotSnapshot {
                    estimate: slot.estimate.clone(),
                    estimate_capacity: None,
                    tide: slot.tide.clone(),
                    time: slot.time,
                    weather: slot.weather.clone(),
                })
                .collect(),
            source_updated_at: schedule.source_updated_at,
        })
        .collect()
}

/// Apply last duplicate schedule and sailing values behind exact revision fencing.
pub fn apply_exact_forecast_snapshots(
    schedules: &mut [Schedule],
    snapshots: &[ExactForecastScheduleSnapshot],
) {
    let index = ExactForecastSnapshotIndex::new(snapshots);
    // every live schedule independently reads the completed snapshot map
    for schedule in schedules {
        index.apply_to(schedule);
    }
}

#[cfg(test)]
#[path = "forecast_exact_cache_identity_tests.rs"]
mod tests;
