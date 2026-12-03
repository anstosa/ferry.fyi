//! Serialize live Vessel model publications without requiring a fabricated complete Vessel.

use crate::jobs::{
    wsf_short_refresh_json::WsfOptionalNullable,
    wsf_vessel_metadata_refresh::WsfVesselMetadataNumber,
    wsf_vessel_model_cache::{
        WsfVesselHandle, WsfVesselModelCache, WsfVesselModelCacheRead, WsfVesselPublication,
    },
};

use super::{
    public_schedule_json::{ScheduleJsonObject, ScheduleJsonWriter, ScheduleWireError},
    public_schedule_wire_vessel::{write_gps_delay, write_location},
};

/// Encode one current live model using Vessel.serialize's exact source property order.
pub fn encode_wsf_vessel_public_wire(
    vessel: &WsfVesselHandle,
) -> Result<Vec<u8>, ScheduleWireError> {
    let publication = vessel.publication();
    let mut writer = ScheduleJsonWriter::new();
    write_wsf_vessel_publication(&mut writer, &publication)?;
    Ok(writer.finish())
}

/// Preserve the source service's available, warming and not-found observations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WsfPublicVesselWireResult {
    Available(Vec<u8>),
    NotFound,
    Warming,
}

/// Resolve a current cached model before consulting core readiness on a miss.
pub fn read_wsf_public_vessel_wire(
    cache: &WsfVesselModelCache,
    vessel_id: &str,
    core_ready: impl FnOnce() -> bool,
) -> Result<WsfPublicVesselWireResult, ScheduleWireError> {
    // a metadata-only current model is available even before the fleet is ready
    if let Some(vessel) = cache.get(vessel_id) {
        return encode_wsf_vessel_public_wire(&vessel).map(WsfPublicVesselWireResult::Available);
    }
    Ok(if core_ready() {
        WsfPublicVesselWireResult::NotFound
    } else {
        WsfPublicVesselWireResult::Warming
    })
}

/// Encode one coherent fleet publication in the source Object.entries order.
pub fn encode_wsf_vessel_snapshot_wire(
    cache: &WsfVesselModelCache,
) -> Result<Vec<u8>, ScheduleWireError> {
    encode_snapshot_handles(cache.ordered_handles())
}

/// Read one fleet from the same live index while the writer retains its actor custody.
pub fn encode_wsf_vessel_snapshot_wire_from_view(
    cache: &WsfVesselModelCacheRead,
) -> Result<Vec<u8>, ScheduleWireError> {
    encode_snapshot_handles(cache.ordered_handles())
}

/// Freeze only the selected current publications before serializing the common wire shape.
fn encode_snapshot_handles(handles: Vec<WsfVesselHandle>) -> Result<Vec<u8>, ScheduleWireError> {
    let publications = handles
        .into_iter()
        .map(|handle| handle.publication())
        .collect::<Vec<_>>();
    // sample the earliest finite model freshness in seconds, including a real zero
    let source_updated_at = publications
        .iter()
        .filter_map(|publication| {
            publication
                .status
                .status_updated_at
                .as_option()
                .map(|millis| *millis as f64 / 1000.0)
        })
        .reduce(f64::min);
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| {
        // the source always emits sourceUpdatedAt, explicitly null when absent
        if let Some(source_updated_at) = source_updated_at {
            object.number("sourceUpdatedAt", source_updated_at)?;
        } else {
            object.null("sourceUpdatedAt")?;
        }
        object.field("vessels", |writer| {
            writer.object(|entries| {
                // the cache already retains JavaScript numeric-key then insertion order
                for publication in &publications {
                    entries.field(&publication.metadata.id, |writer| {
                        write_wsf_vessel_publication(writer, publication)
                    })?;
                }
                Ok(())
            })
        })
    })?;
    Ok(writer.finish())
}

/// Emit one retained live publication into an existing aggregate response buffer.
pub(super) fn write_wsf_vessel_publication(
    writer: &mut ScheduleJsonWriter,
    publication: &WsfVesselPublication,
) -> Result<(), ScheduleWireError> {
    let metadata = &publication.metadata;
    let status = &publication.status;
    writer.object(|object| {
        object.string("abbreviation", &metadata.abbreviation)?;
        // Vessel.serialize guards only nullish arrival, scheduled departure and rebuild
        object.opt_number(
            "arrivingTerminalId",
            status.arriving_terminal_id.as_option().map(|id| *id as f64),
        )?;
        status_integer(object, "departingTerminalId", &status.departing_terminal_id)?;
        object.string("beam", &metadata.beam)?;
        object.string("classId", &metadata.class_id)?;
        status_number(object, "departedTime", &status.departed_time)?;
        status_number(object, "departureDelta", &status.departure_delta)?;
        object.opt_number(
            "scheduledDepartureTime",
            status.scheduled_departure_time.as_option().copied(),
        )?;
        status_field(object, "gpsDelay", &status.gps_delay, |object, key, gps| {
            object.field(key, |writer| write_gps_delay(writer, gps))
        })?;
        status_integer(object, "dockedTime", &status.docked_time)?;
        status_number(
            object,
            "estimatedArrivalTime",
            &status.estimated_arrival_time,
        )?;
        object.boolean("hasCarDeckRestroom", metadata.has_car_deck_restroom)?;
        object.boolean("hasElevator", metadata.has_elevator)?;
        object.boolean("hasGalley", metadata.has_galley)?;
        object.boolean("hasRestroom", metadata.has_restroom)?;
        object.boolean("hasWiFi", metadata.has_wifi)?;
        status_number(object, "heading", &status.heading)?;
        metadata_number(object, "horsepower", &metadata.horsepower)?;
        object.string("id", &metadata.id)?;
        object.boolean("inMaintenance", metadata.in_maintenance)?;
        object.boolean("inService", metadata.in_service)?;
        object.field("info", |writer| {
            writer.object(|info| {
                // nil-only guards preserve a present empty string unlike schedule projection
                if let Some(ada) = status.info.ada.as_option() {
                    info.string("ada", ada)?;
                }
                if let Some(crossing) = status.info.crossing.as_option() {
                    info.string("crossing", crossing)?;
                }
                Ok(())
            })
        })?;
        object.boolean("isAdaAccessible", metadata.is_ada_accessible)?;
        status_field(
            object,
            "isAtDock",
            &status.is_at_dock,
            |object, key, dock| object.boolean(key, *dock),
        )?;
        object.string("length", &metadata.length)?;
        status_field(
            object,
            "location",
            &status.location,
            |object, key, value| object.field(key, |writer| write_location(writer, value)),
        )?;
        metadata_number(object, "maxClearance", &metadata.max_clearance)?;
        status_number(object, "mmsi", &status.mmsi)?;
        object.string("name", &metadata.name)?;
        metadata_number(object, "passengerCapacity", &metadata.passenger_capacity)?;
        status_number(object, "speed", &status.speed)?;
        metadata_number(
            object,
            "tallVehicleCapacity",
            &metadata.tall_vehicle_capacity,
        )?;
        object.string("vesselWatchUrl", &metadata.vessel_watch_url)?;
        object.number("vehicleCapacity", metadata.vehicle_capacity)?;
        metadata_number(object, "weight", &metadata.weight)?;
        metadata_number(object, "yearBuilt", &metadata.year_built)?;
        object.opt_number("yearRebuilt", metadata.year_rebuilt.as_option().copied())?;
        Ok(())
    })
}

/// Serialize a metadata field according to its actual original presence.
fn metadata_number(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    value: &WsfVesselMetadataNumber,
) -> Result<(), ScheduleWireError> {
    match value {
        WsfVesselMetadataNumber::Absent => Ok(()),
        WsfVesselMetadataNumber::Null => object.null(key),
        WsfVesselMetadataNumber::Value(value) => object.number(key, *value),
    }
}

/// Omit undefined status, emit a present null, or write the exact present value.
fn status_field<T>(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    field: &WsfOptionalNullable<T>,
    write: impl FnOnce(&mut ScheduleJsonObject<'_>, &'static str, &T) -> Result<(), ScheduleWireError>,
) -> Result<(), ScheduleWireError> {
    match field {
        WsfOptionalNullable::Absent => Ok(()),
        WsfOptionalNullable::Null => object.null(key),
        WsfOptionalNullable::Value(value) => write(object, key, value),
    }
}

/// Emit an ordinary source numeric status property with exact nullish presence.
fn status_number(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    value: &WsfOptionalNullable<f64>,
) -> Result<(), ScheduleWireError> {
    status_field(object, key, value, |object, key, value| {
        object.number(key, *value)
    })
}

/// Serialize an integral source value as the original JavaScript number.
fn status_integer(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    value: &WsfOptionalNullable<i64>,
) -> Result<(), ScheduleWireError> {
    status_field(object, key, value, |object, key, value| {
        object.number(key, *value as f64)
    })
}

#[cfg(test)]
#[path = "wsf_vessel_public_wire_tests.rs"]
mod tests;
