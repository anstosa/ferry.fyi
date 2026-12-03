//! Serialize retained Route publications without inventing missing static metadata.

use crate::jobs::{
    wsf_route_model_cache::{WsfRouteHandle, WsfRouteModelCache, WsfRoutePublication},
    wsf_route_static_authority::{WsfRouteStaticGalleyRule, WsfRouteStaticMetadata},
};

use super::public_schedule_json::{ScheduleJsonWriter, ScheduleWireError};

/// Encode one current Route model using Route.serialize's exact source property order.
pub fn encode_wsf_route_public_wire(
    route: &WsfRouteHandle<WsfRouteStaticMetadata>,
) -> Result<Vec<u8>, ScheduleWireError> {
    let publication = route.publication();
    let mut writer = ScheduleJsonWriter::new();
    write_wsf_route_publication(&mut writer, &publication)?;
    Ok(writer.finish())
}

/// Resolve the current cached Route before serializing, preserving null on a miss.
pub fn read_wsf_public_route_wire(
    cache: &WsfRouteModelCache<WsfRouteStaticMetadata>,
    route_id: &str,
) -> Result<Option<Vec<u8>>, ScheduleWireError> {
    cache
        .get(route_id)
        .as_ref()
        .map(encode_wsf_route_public_wire)
        .transpose()
}

/// Encode all source-ordered route models containing one terminal into a keyed object.
pub fn encode_wsf_routes_for_terminal_wire(
    cache: &WsfRouteModelCache<WsfRouteStaticMetadata>,
    terminal_id: &str,
) -> Result<Vec<u8>, ScheduleWireError> {
    let routes = cache.routes_by_terminal(terminal_id);
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|entries| {
        // the actual cache already emits numeric keys then other insertion-ordered keys
        for route in routes {
            let publication = route.publication();
            entries.field(&publication.projection.details.route_id, |writer| {
                write_wsf_route_publication(writer, &publication)
            })?;
        }
        Ok(())
    })?;
    Ok(writer.finish())
}

/// Emit one retained Route publication into an existing aggregate response buffer.
pub(super) fn write_wsf_route_publication(
    writer: &mut ScheduleJsonWriter,
    publication: &WsfRoutePublication<WsfRouteStaticMetadata>,
) -> Result<(), ScheduleWireError> {
    let details = &publication.projection.details;
    let static_data = &publication.projection.static_data;
    writer.object(|object| {
        object.string("id", &details.route_id)?;
        object.string("abbreviation", &details.abbreviation)?;
        // an absent partial static date is undefined and is omitted by JSON.stringify
        if let Some(date) = static_data.date {
            object.string("date", date)?;
        }
        object.string("description", &details.description)?;
        object.number("crossingTime", details.crossing_time)?;
        object.field("terminalIds", |writer| {
            writer.array(&publication.terminal_ids, |writer, terminal_id| {
                writer.string(terminal_id)
            })
        })?;
        object.opt_number(
            "averageVehicleCapacity",
            static_data.average_vehicle_capacity,
        )?;
        // an absent galley schedule is undefined rather than an empty array
        if let Some(galley_hours) = static_data.galley_hours {
            object.field("galleyHours", |writer| {
                writer.array(galley_hours, write_galley_rule)
            })?;
        }
        object.opt_number("normalVehicleCapacity", static_data.normal_vehicle_capacity)?;
        object.opt_number(
            "normalVehicleMaxCapacity",
            static_data.normal_vehicle_max_capacity,
        )?;
        Ok(())
    })
}

/// Preserve each source galley rule's vessel, days, start and end property order.
fn write_galley_rule(
    writer: &mut ScheduleJsonWriter,
    rule: &WsfRouteStaticGalleyRule,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.number("vesselPosition", rule.vessel_position)?;
        object.field("days", |writer| {
            writer.array(rule.days, |writer, day| writer.number(*day))
        })?;
        object.string("startTime", rule.start_time)?;
        object.string("endTime", rule.end_time)?;
        Ok(())
    })
}

#[cfg(test)]
#[path = "wsf_route_public_wire_tests.rs"]
mod tests;
