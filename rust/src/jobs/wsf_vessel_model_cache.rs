//! Retain Vessel model identity across long metadata and short status publications.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use crate::contract::{Vessel, VesselInfo};

use super::{
    wsf_short_refresh_json::WsfOptionalNullable,
    wsf_vessel_metadata_refresh::{VesselMetadataRecord, WsfVesselMetadataNumber},
    wsf_vessel_status_projection::{
        WsfCachedVesselStatus, WsfRawVesselSourceStatus, WsfVesselStatusInfo, WsfVesselStatusUpdate,
    },
};

/// Preserve every status-owned model field, including pre-status absence.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfVesselStatusPublication {
    pub arriving_terminal_id: WsfOptionalNullable<i64>,
    pub departing_terminal_id: WsfOptionalNullable<i64>,
    pub departed_time: WsfOptionalNullable<f64>,
    pub departure_delta: WsfOptionalNullable<f64>,
    pub scheduled_departure_time: WsfOptionalNullable<f64>,
    pub gps_delay: WsfOptionalNullable<crate::contract::GpsDelayDetails>,
    pub docked_time: WsfOptionalNullable<i64>,
    pub estimated_arrival_time: WsfOptionalNullable<f64>,
    pub heading: WsfOptionalNullable<f64>,
    pub info: WsfVesselStatusInfo,
    pub is_at_dock: WsfOptionalNullable<bool>,
    pub location: WsfOptionalNullable<crate::contract::MapPoint>,
    pub mmsi: WsfOptionalNullable<f64>,
    pub speed: WsfOptionalNullable<f64>,
    pub status_updated_at: WsfOptionalNullable<i64>,
    pub raw_source_status: Option<WsfRawVesselSourceStatus>,
}

impl WsfVesselStatusPublication {
    /// Construct the model fields produced by metadata before any short refresh.
    fn from_metadata(metadata: &VesselMetadataRecord) -> Self {
        Self {
            arriving_terminal_id: WsfOptionalNullable::Absent,
            departing_terminal_id: WsfOptionalNullable::Absent,
            departed_time: WsfOptionalNullable::Absent,
            departure_delta: WsfOptionalNullable::Absent,
            scheduled_departure_time: WsfOptionalNullable::Absent,
            gps_delay: WsfOptionalNullable::Absent,
            docked_time: WsfOptionalNullable::Absent,
            estimated_arrival_time: WsfOptionalNullable::Absent,
            heading: WsfOptionalNullable::Absent,
            info: metadata_info(metadata),
            is_at_dock: WsfOptionalNullable::Absent,
            location: WsfOptionalNullable::Absent,
            mmsi: WsfOptionalNullable::Absent,
            speed: metadata_status_number(metadata.speed),
            status_updated_at: WsfOptionalNullable::Absent,
            raw_source_status: None,
        }
    }

    /// Apply a long metadata Object.assign while retaining non-overlapping status fields.
    fn with_metadata(&self, metadata: &VesselMetadataRecord) -> Self {
        let mut next = self.clone();
        next.info = metadata_info(metadata);
        next.speed = metadata_status_number(metadata.speed);
        next
    }

    /// Apply every field explicitly assigned by the accepted short status projection.
    fn from_update(update: WsfVesselStatusUpdate) -> Self {
        Self {
            arriving_terminal_id: update.arriving_terminal_id,
            departing_terminal_id: WsfOptionalNullable::Value(update.departing_terminal_id),
            departed_time: update.departed_time,
            departure_delta: update.departure_delta,
            scheduled_departure_time: WsfOptionalNullable::Value(update.scheduled_departure_time),
            gps_delay: update.gps_delay,
            docked_time: update.docked_time,
            estimated_arrival_time: WsfOptionalNullable::Value(update.estimated_arrival_time),
            heading: WsfOptionalNullable::Value(update.heading),
            info: update.info,
            is_at_dock: WsfOptionalNullable::Value(update.is_at_dock),
            location: WsfOptionalNullable::Value(update.location),
            mmsi: update.mmsi,
            speed: WsfOptionalNullable::Value(update.speed),
            status_updated_at: WsfOptionalNullable::Value(update.status_updated_at),
            raw_source_status: update.raw_source_status,
        }
    }
}

/// Publish metadata and effective status field groups by cheap shared reference.
pub struct WsfVesselPublication {
    pub metadata: Rc<VesselMetadataRecord>,
    pub status: Rc<WsfVesselStatusPublication>,
}

struct WsfVesselModelState {
    id: String,
    publication: Rc<WsfVesselPublication>,
}

/// Retain one JavaScript Vessel identity across long and short refreshes.
pub struct WsfVesselHandle(Rc<RefCell<WsfVesselModelState>>);

impl Clone for WsfVesselHandle {
    /// Clone only the stable process-local model identity.
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl WsfVesselHandle {
    /// Return one immutable metadata/status publication without cloning payloads.
    pub fn publication(&self) -> Rc<WsfVesselPublication> {
        Rc::clone(&self.0.borrow().publication)
    }

    /// Copy the stable public cache identity.
    pub fn id(&self) -> String {
        self.0.borrow().id.clone()
    }

    /// Compare retained Vessel identity rather than publication values.
    pub fn same_object(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// Snapshot exactly the fields read before one short status mutation.
    pub fn cached_status(&self) -> WsfCachedVesselStatus {
        let publication = self.publication();
        WsfCachedVesselStatus {
            departure_delta: publication.status.departure_delta.clone(),
            info: publication.status.info.clone(),
            is_at_dock: publication.status.is_at_dock.clone(),
        }
    }

    /// Project the public contract only when all required model fields are representable.
    pub fn public_vessel(&self) -> Result<Vessel, WsfVesselPublicProjectionError> {
        project_public_vessel(&self.publication())
    }
}

/// Return one metadata get-or-create result and its exact constructor branch.
pub struct WsfVesselModelCacheUpdate {
    pub vessel: WsfVesselHandle,
    pub was_created: bool,
}

/// Reject missing and mutated cache identities without changing retained state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WsfVesselModelCacheError {
    MissingIdentity,
    IdentityMismatch { expected: String, actual: String },
}

/// Name a required public field that the source model currently leaves nullish.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfVesselPublicField {
    Horsepower,
    MaxClearance,
    PassengerCapacity,
    Speed,
    TallVehicleCapacity,
    Weight,
    YearBuilt,
}

/// Fail closed instead of inventing a required public contract value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfVesselPublicProjectionError {
    pub field: WsfVesselPublicField,
}

/// Hold the one mutable Vessel index shared with read-only lookup facades.
struct VesselIndex {
    vessels: HashMap<String, WsfVesselHandle>,
    insertion_order: Vec<String>,
}

impl VesselIndex {
    /// Clone current handles in JavaScript Object.values own-key order.
    fn ordered_handles(&self) -> Vec<WsfVesselHandle> {
        let mut indexed = self
            .vessels
            .iter()
            .filter_map(|(key, vessel)| js_array_index(key).map(|index| (index, vessel.clone())))
            .collect::<Vec<_>>();
        indexed.sort_by_key(|(index, _)| *index);
        let mut ordered = indexed
            .into_iter()
            .map(|(_, vessel)| vessel)
            .collect::<Vec<_>>();
        // non-index own keys retain their first-insertion order after numeric keys
        for key in &self.insertion_order {
            // numeric keys were already emitted in ascending index order
            if js_array_index(key).is_none()
                && let Some(vessel) = self.vessels.get(key)
            {
                ordered.push(vessel.clone());
            }
        }
        ordered
    }
}

/// Read current Vessel identities without borrowing the mutable cache owner.
#[derive(Clone)]
pub struct WsfVesselModelCacheRead {
    index: Rc<RefCell<VesselIndex>>,
}

impl WsfVesselModelCacheRead {
    /// Clone one current handle while releasing the index borrow before returning.
    pub fn get(&self, vessel_id: &str) -> Option<WsfVesselHandle> {
        self.index.borrow().vessels.get(vessel_id).cloned()
    }

    /// Snapshot only retained handle identities in source own-key order.
    pub fn ordered_handles(&self) -> Vec<WsfVesselHandle> {
        self.index.borrow().ordered_handles()
    }
}

/// Own Vessel's process-local cache and JavaScript own-key creation order.
pub struct WsfVesselModelCache {
    index: Rc<RefCell<VesselIndex>>,
}

impl WsfVesselModelCache {
    /// Construct an empty Vessel cache.
    pub fn new() -> Self {
        Self {
            index: Rc::new(RefCell::new(VesselIndex {
                vessels: HashMap::new(),
                insertion_order: Vec::new(),
            })),
        }
    }

    /// Clone a lookup-only view without duplicating any Vessel index state.
    pub fn read_view(&self) -> WsfVesselModelCacheRead {
        WsfVesselModelCacheRead {
            index: Rc::clone(&self.index),
        }
    }

    /// Construct one uncached Vessel before CacheableModel's initial save.
    pub fn construct_metadata(
        &self,
        metadata: VesselMetadataRecord,
    ) -> Result<WsfVesselHandle, WsfVesselModelCacheError> {
        let id = metadata.id.clone();
        let status = Rc::new(WsfVesselStatusPublication::from_metadata(&metadata));
        Ok(WsfVesselHandle(Rc::new(RefCell::new(
            WsfVesselModelState {
                id,
                publication: Rc::new(WsfVesselPublication {
                    metadata: Rc::new(metadata),
                    status,
                }),
            },
        ))))
    }

    /// Find the current same-object Vessel by stable string ID.
    pub fn get(&self, vessel_id: &str) -> Option<WsfVesselHandle> {
        self.index.borrow().vessels.get(vessel_id).cloned()
    }

    /// Match metadata CacheableModel.getOrCreate including its initial save.
    pub fn get_or_create_metadata(
        &mut self,
        metadata: VesselMetadataRecord,
    ) -> Result<WsfVesselModelCacheUpdate, WsfVesselModelCacheError> {
        let vessel_id = metadata.id.clone();
        // existing getOrCreate ignores new metadata until the caller explicitly updates
        if let Some(vessel) = self.get(&vessel_id) {
            return Ok(WsfVesselModelCacheUpdate {
                vessel,
                was_created: false,
            });
        }
        let vessel = self.construct_metadata(metadata)?;
        self.save(&vessel)?;
        Ok(WsfVesselModelCacheUpdate {
            vessel,
            was_created: true,
        })
    }

    /// Apply a long metadata Object.assign and its overlapping info and speed writes.
    pub fn update_metadata(
        &self,
        vessel: &WsfVesselHandle,
        metadata: VesselMetadataRecord,
    ) -> Result<(), WsfVesselModelCacheError> {
        validate_identity(vessel, &metadata.id)?;
        let current = vessel.publication();
        let status = Rc::new(current.status.with_metadata(&metadata));
        vessel.0.borrow_mut().publication = Rc::new(WsfVesselPublication {
            metadata: Rc::new(metadata),
            status,
        });
        Ok(())
    }

    /// Apply one accepted short status patch while preserving long metadata.
    pub fn update_status(
        &self,
        vessel: &WsfVesselHandle,
        update: WsfVesselStatusUpdate,
    ) -> Result<(), WsfVesselModelCacheError> {
        validate_identity(vessel, &update.id)?;
        let current = vessel.publication();
        vessel.0.borrow_mut().publication = Rc::new(WsfVesselPublication {
            metadata: Rc::clone(&current.metadata),
            status: Rc::new(WsfVesselStatusPublication::from_update(update)),
        });
        Ok(())
    }

    /// Publish the same stable handle through CacheableModel's save boundary.
    pub fn save(&mut self, vessel: &WsfVesselHandle) -> Result<(), WsfVesselModelCacheError> {
        let vessel_id = vessel.id();
        // CacheableModel.getIndex treats the empty string as a missing index
        if vessel_id.is_empty() {
            return Err(WsfVesselModelCacheError::MissingIdentity);
        }
        let mut index = self.index.borrow_mut();
        // non-index keys join creation order only on their first successful save
        if !index.vessels.contains_key(&vessel_id) {
            index.insertion_order.push(vessel_id.clone());
        }
        index.vessels.insert(vessel_id, vessel.clone());
        Ok(())
    }

    /// Clone current handles in JavaScript Object.values own-key order.
    pub fn ordered_handles(&self) -> Vec<WsfVesselHandle> {
        self.index.borrow().ordered_handles()
    }

    /// Return the number of currently cached Vessel identities.
    pub fn len(&self) -> usize {
        self.index.borrow().vessels.len()
    }

    /// Report whether no Vessel identities are cached.
    pub fn is_empty(&self) -> bool {
        self.index.borrow().vessels.is_empty()
    }

    /// Purge the complete model cache while retained reader handles stay valid.
    pub fn purge_all(&mut self) {
        let mut index = self.index.borrow_mut();
        index.vessels.clear();
        index.insertion_order.clear();
    }
}

impl Default for WsfVesselModelCache {
    /// Construct the source's initially empty Vessel cache.
    fn default() -> Self {
        Self::new()
    }
}

/// Replace the source info object with its long-metadata ADA field only.
fn metadata_info(metadata: &VesselMetadataRecord) -> WsfVesselStatusInfo {
    WsfVesselStatusInfo {
        ada: metadata
            .info_ada
            .clone()
            .map_or(WsfOptionalNullable::Absent, WsfOptionalNullable::Value),
        crossing: WsfOptionalNullable::Absent,
    }
}

/// Reject an Object.assign attempt that would mutate the retained cache identity.
fn validate_identity(
    vessel: &WsfVesselHandle,
    actual: &str,
) -> Result<(), WsfVesselModelCacheError> {
    let expected = vessel.id();
    // the accepted long and short inputs use the same string-coerced public ID
    if actual != expected {
        return Err(WsfVesselModelCacheError::IdentityMismatch {
            expected,
            actual: actual.to_owned(),
        });
    }
    Ok(())
}

/// Project the effective metadata and status fields into the shared public contract.
fn project_public_vessel(
    publication: &WsfVesselPublication,
) -> Result<Vessel, WsfVesselPublicProjectionError> {
    let metadata = &publication.metadata;
    let status = &publication.status;
    Ok(Vessel {
        abbreviation: metadata.abbreviation.clone(),
        arriving_terminal_id: nullable_value(&status.arriving_terminal_id)
            .map(|value| *value as f64),
        departing_terminal_id: nullable_value(&status.departing_terminal_id)
            .map(|value| *value as f64),
        beam: metadata.beam.clone(),
        class_id: metadata.class_id.clone(),
        departed_time: nullable_value(&status.departed_time).copied(),
        departure_delta: nullable_value(&status.departure_delta).copied(),
        scheduled_departure_time: nullable_value(&status.scheduled_departure_time).copied(),
        gps_delay: nullable_value(&status.gps_delay).cloned(),
        docked_time: nullable_value(&status.docked_time).map(|value| *value as f64),
        estimated_arrival_time: nullable_value(&status.estimated_arrival_time).copied(),
        has_car_deck_restroom: metadata.has_car_deck_restroom,
        has_elevator: metadata.has_elevator,
        has_galley: metadata.has_galley,
        has_restroom: metadata.has_restroom,
        has_wi_fi: metadata.has_wifi,
        heading: nullable_value(&status.heading).copied(),
        horsepower: required_metadata(&metadata.horsepower, WsfVesselPublicField::Horsepower)?,
        id: metadata.id.clone(),
        in_maintenance: metadata.in_maintenance,
        in_service: metadata.in_service,
        info: VesselInfo {
            ada: nullable_value(&status.info.ada).cloned(),
            crossing: nullable_value(&status.info.crossing).cloned(),
        },
        is_ada_accessible: metadata.is_ada_accessible,
        is_at_dock: nullable_value(&status.is_at_dock).copied(),
        length: Some(metadata.length.clone()),
        location: nullable_value(&status.location).cloned(),
        max_clearance: required_metadata(
            &metadata.max_clearance,
            WsfVesselPublicField::MaxClearance,
        )?,
        mmsi: nullable_value(&status.mmsi).copied(),
        name: metadata.name.clone(),
        passenger_capacity: required_metadata(
            &metadata.passenger_capacity,
            WsfVesselPublicField::PassengerCapacity,
        )?,
        speed: required(
            nullable_value(&status.speed).copied(),
            WsfVesselPublicField::Speed,
        )?,
        tall_vehicle_capacity: required_metadata(
            &metadata.tall_vehicle_capacity,
            WsfVesselPublicField::TallVehicleCapacity,
        )?,
        vessel_watch_url: metadata.vessel_watch_url.clone(),
        vehicle_capacity: metadata.vehicle_capacity,
        weight: required_metadata(&metadata.weight, WsfVesselPublicField::Weight)?,
        year_built: required_metadata(&metadata.year_built, WsfVesselPublicField::YearBuilt)?,
        year_rebuilt: metadata.year_rebuilt.as_option().copied(),
    })
}

/// Borrow a present tri-state value while treating both nullish states as omitted.
fn nullable_value<T>(field: &WsfOptionalNullable<T>) -> Option<&T> {
    field.as_option()
}

/// Preserve metadata speed's absent, explicit-null, and finite states in live publication.
const fn metadata_status_number(field: WsfVesselMetadataNumber) -> WsfOptionalNullable<f64> {
    match field {
        WsfVesselMetadataNumber::Absent => WsfOptionalNullable::Absent,
        WsfVesselMetadataNumber::Null => WsfOptionalNullable::Null,
        WsfVesselMetadataNumber::Value(value) => WsfOptionalNullable::Value(value),
    }
}

/// Require one presence-sensitive metadata number without inventing a public value.
fn required_metadata(
    value: &WsfVesselMetadataNumber,
    field: WsfVesselPublicField,
) -> Result<f64, WsfVesselPublicProjectionError> {
    value
        .as_option()
        .copied()
        .ok_or(WsfVesselPublicProjectionError { field })
}

/// Require one public contract number without synthesizing a default.
fn required(
    value: Option<f64>,
    field: WsfVesselPublicField,
) -> Result<f64, WsfVesselPublicProjectionError> {
    value.ok_or(WsfVesselPublicProjectionError { field })
}

/// Parse one canonical ECMAScript array-index property key.
fn js_array_index(key: &str) -> Option<u32> {
    // only zero itself may use a leading zero in canonical integer spelling
    if key.len() > 1 && key.starts_with('0') {
        return None;
    }
    let index = key.parse::<u32>().ok()?;
    // 2^32-1 is excluded from ECMAScript array-index property ordering
    if index == u32::MAX || index.to_string() != key {
        return None;
    }
    Some(index)
}

#[cfg(test)]
#[path = "wsf_vessel_model_cache_tests.rs"]
mod tests;
