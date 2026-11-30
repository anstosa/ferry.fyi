//! Project the current retained Vessel model into lifecycle-only fields.

use std::rc::Rc;

use crate::contract::{GpsDelayDetails, MapPoint, Vessel};

use super::{
    wsf_short_refresh_json::WsfOptionalNullable,
    wsf_vessel_model_cache::{WsfVesselHandle, WsfVesselPublication},
};

/// preserve one coherent lifecycle-only Vessel view.
#[derive(Clone)]
pub struct WsfLifecycleVesselObservation {
    source: WsfLifecycleVesselObservationSource,
}

/// retain current publications cheaply and legacy contract fields narrowly.
#[derive(Clone)]
enum WsfLifecycleVesselObservationSource {
    Current(Rc<WsfVesselPublication>),
    Contract(Box<WsfLifecycleContractVessel>),
}

/// own only fields read from a complete cached schedule Vessel.
#[derive(Clone)]
struct WsfLifecycleContractVessel {
    id: String,
    name: String,
    arriving_terminal_id: WsfOptionalNullable<f64>,
    departing_terminal_id: WsfOptionalNullable<f64>,
    departed_time: WsfOptionalNullable<f64>,
    docked_time: WsfOptionalNullable<f64>,
    estimated_arrival_time: WsfOptionalNullable<f64>,
    gps_delay: WsfOptionalNullable<GpsDelayDetails>,
    is_at_dock: WsfOptionalNullable<bool>,
    location: WsfOptionalNullable<MapPoint>,
}

impl WsfLifecycleVesselObservation {
    /// retain one coherent current publication without cloning its payloads.
    pub fn current(vessel: &WsfVesselHandle) -> Self {
        Self {
            source: WsfLifecycleVesselObservationSource::Current(vessel.publication()),
        }
    }

    /// adapt an already-complete shared Vessel used by cached schedule records.
    pub fn from_contract(vessel: &Vessel) -> Self {
        Self {
            // legacy fixture ownership stays boxed so the frequent live Rc variant remains small
            source: WsfLifecycleVesselObservationSource::Contract(Box::new(
                WsfLifecycleContractVessel {
                    id: vessel.id.clone(),
                    name: vessel.name.clone(),
                    arriving_terminal_id: from_contract_optional(vessel.arriving_terminal_id),
                    departing_terminal_id: from_contract_optional(vessel.departing_terminal_id),
                    departed_time: from_contract_optional(vessel.departed_time),
                    docked_time: from_contract_optional(vessel.docked_time),
                    estimated_arrival_time: from_contract_optional(vessel.estimated_arrival_time),
                    gps_delay: vessel
                        .gps_delay
                        .clone()
                        .map_or(WsfOptionalNullable::Absent, WsfOptionalNullable::Value),
                    is_at_dock: vessel
                        .is_at_dock
                        .map_or(WsfOptionalNullable::Absent, WsfOptionalNullable::Value),
                    location: vessel
                        .location
                        .clone()
                        .map_or(WsfOptionalNullable::Absent, WsfOptionalNullable::Value),
                },
            )),
        }
    }

    /// borrow the current or cached vessel identifier.
    pub fn id(&self) -> &str {
        match &self.source {
            WsfLifecycleVesselObservationSource::Current(publication) => &publication.metadata.id,
            WsfLifecycleVesselObservationSource::Contract(vessel) => &vessel.id,
        }
    }

    /// borrow the current or cached vessel display name.
    pub fn name(&self) -> &str {
        match &self.source {
            WsfLifecycleVesselObservationSource::Current(publication) => &publication.metadata.name,
            WsfLifecycleVesselObservationSource::Contract(vessel) => &vessel.name,
        }
    }

    /// preserve the raw arrival-terminal field state.
    pub fn arriving_terminal_id_state(&self) -> WsfOptionalNullable<f64> {
        match &self.source {
            WsfLifecycleVesselObservationSource::Current(publication) => {
                map_nullable(&publication.status.arriving_terminal_id, |value| {
                    *value as f64
                })
            }
            WsfLifecycleVesselObservationSource::Contract(vessel) => {
                vessel.arriving_terminal_id.clone()
            }
        }
    }

    /// borrow a present arrival-terminal value while retaining zero.
    pub fn arriving_terminal_id(&self) -> Option<f64> {
        nullable_copied(self.arriving_terminal_id_state())
    }

    /// preserve the raw departure-terminal field state.
    pub fn departing_terminal_id_state(&self) -> WsfOptionalNullable<f64> {
        match &self.source {
            WsfLifecycleVesselObservationSource::Current(publication) => {
                map_nullable(&publication.status.departing_terminal_id, |value| {
                    *value as f64
                })
            }
            WsfLifecycleVesselObservationSource::Contract(vessel) => {
                vessel.departing_terminal_id.clone()
            }
        }
    }

    /// borrow a present departure-terminal value while retaining zero.
    pub fn departing_terminal_id(&self) -> Option<f64> {
        nullable_copied(self.departing_terminal_id_state())
    }

    /// preserve the raw departure timestamp field state.
    pub fn departed_time_state(&self) -> WsfOptionalNullable<f64> {
        match &self.source {
            WsfLifecycleVesselObservationSource::Current(publication) => {
                publication.status.departed_time.clone()
            }
            WsfLifecycleVesselObservationSource::Contract(vessel) => vessel.departed_time.clone(),
        }
    }

    /// borrow a present departure timestamp while retaining zero for source truthiness checks.
    pub fn departed_time(&self) -> Option<f64> {
        nullable_copied(self.departed_time_state())
    }

    /// preserve the raw dock timestamp field state.
    pub fn docked_time_state(&self) -> WsfOptionalNullable<f64> {
        match &self.source {
            WsfLifecycleVesselObservationSource::Current(publication) => {
                map_nullable(&publication.status.docked_time, |value| *value as f64)
            }
            WsfLifecycleVesselObservationSource::Contract(vessel) => vessel.docked_time.clone(),
        }
    }

    /// borrow a present dock timestamp while retaining zero for source truthiness checks.
    pub fn docked_time(&self) -> Option<f64> {
        nullable_copied(self.docked_time_state())
    }

    /// preserve the raw ETA field state.
    pub fn estimated_arrival_time_state(&self) -> WsfOptionalNullable<f64> {
        match &self.source {
            WsfLifecycleVesselObservationSource::Current(publication) => {
                publication.status.estimated_arrival_time.clone()
            }
            WsfLifecycleVesselObservationSource::Contract(vessel) => {
                vessel.estimated_arrival_time.clone()
            }
        }
    }

    /// borrow a present provider ETA while retaining zero for source truthiness checks.
    pub fn estimated_arrival_time(&self) -> Option<f64> {
        nullable_copied(self.estimated_arrival_time_state())
    }

    /// preserve the raw GPS delay field state by reference.
    pub fn gps_delay_state(&self) -> WsfOptionalNullable<&GpsDelayDetails> {
        match &self.source {
            WsfLifecycleVesselObservationSource::Current(publication) => {
                borrow_nullable(&publication.status.gps_delay)
            }
            WsfLifecycleVesselObservationSource::Contract(vessel) => {
                borrow_nullable(&vessel.gps_delay)
            }
        }
    }

    /// borrow present GPS delay details without synthesizing a fallback projection.
    pub fn gps_delay(&self) -> Option<&GpsDelayDetails> {
        nullable_reference(self.gps_delay_state())
    }

    /// preserve the raw dock flag field state.
    pub fn is_at_dock_state(&self) -> WsfOptionalNullable<bool> {
        match &self.source {
            WsfLifecycleVesselObservationSource::Current(publication) => {
                publication.status.is_at_dock.clone()
            }
            WsfLifecycleVesselObservationSource::Contract(vessel) => vessel.is_at_dock.clone(),
        }
    }

    /// borrow a present dock flag while distinguishing false from nullish absence.
    pub fn is_at_dock(&self) -> Option<bool> {
        nullable_copied(self.is_at_dock_state())
    }

    /// preserve the raw location field state by reference.
    pub fn location_state(&self) -> WsfOptionalNullable<&MapPoint> {
        match &self.source {
            WsfLifecycleVesselObservationSource::Current(publication) => {
                borrow_nullable(&publication.status.location)
            }
            WsfLifecycleVesselObservationSource::Contract(vessel) => {
                borrow_nullable(&vessel.location)
            }
        }
    }

    /// borrow a present location without substituting a prior or scheduled point.
    pub fn location(&self) -> Option<&MapPoint> {
        nullable_reference(self.location_state())
    }
}

/// preserve optional shared-contract fields as absent own properties.
fn from_contract_optional<T>(value: Option<T>) -> WsfOptionalNullable<T> {
    value.map_or(WsfOptionalNullable::Absent, WsfOptionalNullable::Value)
}

/// map one live tri-state field without collapsing absent and explicit null.
fn map_nullable<T, U>(
    value: &WsfOptionalNullable<T>,
    map: impl FnOnce(&T) -> U,
) -> WsfOptionalNullable<U> {
    // preserve the publication's exact own-field state
    match value {
        WsfOptionalNullable::Absent => WsfOptionalNullable::Absent,
        WsfOptionalNullable::Null => WsfOptionalNullable::Null,
        WsfOptionalNullable::Value(value) => WsfOptionalNullable::Value(map(value)),
    }
}

/// borrow a tri-state payload without collapsing its nullish state.
fn borrow_nullable<T>(value: &WsfOptionalNullable<T>) -> WsfOptionalNullable<&T> {
    // preserve the publication's exact own-field state
    match value {
        WsfOptionalNullable::Absent => WsfOptionalNullable::Absent,
        WsfOptionalNullable::Null => WsfOptionalNullable::Null,
        WsfOptionalNullable::Value(value) => WsfOptionalNullable::Value(value),
    }
}

/// collapse one scalar tri-state only at an explicit lifecycle consumer boundary.
fn nullable_copied<T: Copy>(value: WsfOptionalNullable<T>) -> Option<T> {
    match value {
        WsfOptionalNullable::Value(value) => Some(value),
        WsfOptionalNullable::Absent | WsfOptionalNullable::Null => None,
    }
}

/// collapse one borrowed tri-state only at an explicit lifecycle consumer boundary.
fn nullable_reference<T>(value: WsfOptionalNullable<&T>) -> Option<&T> {
    match value {
        WsfOptionalNullable::Value(value) => Some(value),
        WsfOptionalNullable::Absent | WsfOptionalNullable::Null => None,
    }
}

#[cfg(test)]
#[path = "wsf_lifecycle_vessel_observation_tests.rs"]
mod tests;
