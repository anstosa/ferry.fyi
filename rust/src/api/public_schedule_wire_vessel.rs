//! exact public schedule vessel JSON projection

use crate::contract;

use super::public_schedule_json::{ScheduleJsonWriter, ScheduleWireError};

/// one accepted public schedule vessel shape
#[derive(Clone, Copy, Debug)]
pub enum PublicScheduleVesselView<'a> {
    Complete(&'a contract::Vessel),
    Partial(PublicPartialVessel<'a>),
}

/// seven fields retained by current fallbacks
#[derive(Clone, Copy, Debug)]
pub struct PublicPartialVessel<'a> {
    pub abbreviation: &'a str,
    pub id: &'a str,
    pub name: &'a str,
    pub speed: f64,
    pub tall_vehicle_capacity: f64,
    pub vehicle_capacity: Option<f64>,
    pub vessel_watch_url: &'a str,
}

/// write one exact public vessel projection
pub(super) fn write_public_schedule_vessel(
    writer: &mut ScheduleJsonWriter,
    vessel: PublicScheduleVesselView<'_>,
) -> Result<(), ScheduleWireError> {
    // preserve the source shape without fabricating missing fallback fields
    match vessel {
        PublicScheduleVesselView::Complete(vessel) => write_complete_vessel(writer, vessel),
        PublicScheduleVesselView::Partial(vessel) => write_partial_vessel(writer, vessel),
    }
}

/// write complete fields in projection order
fn write_complete_vessel(
    writer: &mut ScheduleJsonWriter,
    vessel: &contract::Vessel,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("abbreviation", &vessel.abbreviation)?;
        object.string("beam", &vessel.beam)?;
        object.string("classId", &vessel.class_id)?;
        object.opt_number("departingTerminalId", vessel.departing_terminal_id)?;
        object.opt_number("departedTime", vessel.departed_time)?;
        object.opt_number("departureDelta", vessel.departure_delta)?;
        object.opt_number("dockedTime", vessel.docked_time)?;
        object.opt_number("estimatedArrivalTime", vessel.estimated_arrival_time)?;
        object.boolean("hasCarDeckRestroom", vessel.has_car_deck_restroom)?;
        object.boolean("hasElevator", vessel.has_elevator)?;
        object.boolean("hasGalley", vessel.has_galley)?;
        object.boolean("hasRestroom", vessel.has_restroom)?;
        object.boolean("hasWiFi", vessel.has_wi_fi)?;
        object.opt_number("heading", vessel.heading)?;
        object.number("horsepower", vessel.horsepower)?;
        object.string("id", &vessel.id)?;
        object.boolean("inMaintenance", vessel.in_maintenance)?;
        object.boolean("inService", vessel.in_service)?;
        object.field("info", |writer| write_vessel_info(writer, &vessel.info))?;
        object.boolean("isAdaAccessible", vessel.is_ada_accessible)?;
        // retain even an explicitly empty optional string
        if let Some(length) = vessel.length.as_deref() {
            object.string("length", length)?;
        }
        object.number("maxClearance", vessel.max_clearance)?;
        object.opt_number("mmsi", vessel.mmsi)?;
        object.string("name", &vessel.name)?;
        object.number("passengerCapacity", vessel.passenger_capacity)?;
        object.number("speed", vessel.speed)?;
        object.number("tallVehicleCapacity", vessel.tall_vehicle_capacity)?;
        object.string("vesselWatchUrl", &vessel.vessel_watch_url)?;
        object.number("vehicleCapacity", vessel.vehicle_capacity)?;
        object.number("weight", vessel.weight)?;
        object.number("yearBuilt", vessel.year_built)?;
        object.finite_number("arrivingTerminalId", vessel.arriving_terminal_id)?;
        object.finite_number("scheduledDepartureTime", vessel.scheduled_departure_time)?;
        // append GPS detail only when the source property exists
        if let Some(gps_delay) = vessel.gps_delay.as_ref() {
            object.field("gpsDelay", |writer| write_gps_delay(writer, gps_delay))?;
        }
        // preserve false as an explicitly present live-state value
        if let Some(is_at_dock) = vessel.is_at_dock {
            object.boolean("isAtDock", is_at_dock)?;
        }
        // append location only when the source property exists
        if let Some(location) = vessel.location.as_ref() {
            object.field("location", |writer| write_location(writer, location))?;
        }
        object.finite_number("yearRebuilt", vessel.year_rebuilt)?;
        Ok(())
    })
}

/// write only fallback fields surviving projection
fn write_partial_vessel(
    writer: &mut ScheduleJsonWriter,
    vessel: PublicPartialVessel<'_>,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("abbreviation", vessel.abbreviation)?;
        object.string("id", vessel.id)?;
        object.field("info", |writer| writer.object(|_info| Ok(())))?;
        object.string("name", vessel.name)?;
        object.number("speed", vessel.speed)?;
        object.number("tallVehicleCapacity", vessel.tall_vehicle_capacity)?;
        object.string("vesselWatchUrl", vessel.vessel_watch_url)?;
        // historical fallbacks retain a SQL NULL capacity from their crossing
        match vessel.vehicle_capacity {
            Some(value) => object.number("vehicleCapacity", value)?,
            None => object.null("vehicleCapacity")?,
        }
        Ok(())
    })
}

/// write supported nonempty informational strings
fn write_vessel_info(
    writer: &mut ScheduleJsonWriter,
    info: &contract::VesselInfo,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        // match JavaScript string truthiness for optional ADA detail
        if let Some(ada) = info.ada.as_deref().filter(|value| !value.is_empty()) {
            object.string("ada", ada)?;
        }
        // match JavaScript string truthiness for optional crossing detail
        if let Some(crossing) = info.crossing.as_deref().filter(|value| !value.is_empty()) {
            object.string("crossing", crossing)?;
        }
        Ok(())
    })
}

/// write one present GPS delay projection
pub(super) fn write_gps_delay(
    writer: &mut ScheduleJsonWriter,
    gps_delay: &contract::GpsDelayDetails,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("confidence", gps_delay.confidence.as_str())?;
        object.number("delaySeconds", gps_delay.delay_seconds)?;
        object.string("explanation", &gps_delay.explanation)?;
        object.field("signals", |writer| {
            write_gps_delay_signals(writer, &gps_delay.signals)
        })?;
        object.string("source", gps_delay.source.as_str())?;
        Ok(())
    })
}

/// write required nullable GPS signal properties
fn write_gps_delay_signals(
    writer: &mut ScheduleJsonWriter,
    signals: &contract::GpsDelaySignals,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        // retain the contract-required nullable dock delay key
        if let Some(dock_delay_seconds) = signals.dock_delay_seconds {
            object.number("dockDelaySeconds", dock_delay_seconds)?;
        } else {
            object.null("dockDelaySeconds")?;
        }
        // retain the contract-required nullable ETA delay key
        if let Some(eta_delay_seconds) = signals.eta_delay_seconds {
            object.number("etaDelaySeconds", eta_delay_seconds)?;
        } else {
            object.null("etaDelaySeconds")?;
        }
        object.number("progress", signals.progress)?;
        object.number("scheduledArrivalTime", signals.scheduled_arrival_time)?;
        object.number("scheduledDepartureTime", signals.scheduled_departure_time)?;
        Ok(())
    })
}

/// write one present public vessel location
pub(super) fn write_location(
    writer: &mut ScheduleJsonWriter,
    location: &contract::MapPoint,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.number("latitude", location.latitude)?;
        object.number("longitude", location.longitude)?;
        Ok(())
    })
}
