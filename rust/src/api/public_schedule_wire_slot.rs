use crate::{
    contract::{Crossing, CrossingEstimate, ForecastFactor, Slot, SlotTide, SlotWeather},
    jobs::{
        forecast_live_crossing::{
            ForecastEstimateCapacity, ForecastLiveCrossing, LiveCrossingValue,
        },
        public_schedule_historical_read::PublicHistoricalCrossing,
    },
};

use super::public_schedule_json::{ScheduleJsonObject, ScheduleJsonWriter, ScheduleWireError};
use super::public_schedule_wire_vessel::{PublicScheduleVesselView, write_public_schedule_vessel};

/// one slot input for the public schedule wire projection
#[derive(Clone, Copy, Debug)]
pub struct PublicScheduleSlotView<'a> {
    pub allows_passengers: bool,
    pub allows_vehicles: bool,
    pub arrival_time: Option<f64>,
    pub cancellation_reason: Option<&'a str>,
    pub crossing: Option<&'a Crossing>,
    pub estimate: Option<&'a CrossingEstimate>,
    pub estimate_capacity: Option<&'a ForecastEstimateCapacity>,
    pub has_passed: bool,
    pub mate_id: &'a str,
    pub time: f64,
    pub vessel: PublicScheduleVesselView<'a>,
    pub vessel_position: Option<f64>,
    pub tide: Option<&'a SlotTide>,
    pub weather: Option<&'a SlotWeather>,
    pub wuid: &'a str,
}

impl<'a> From<&'a Slot> for PublicScheduleSlotView<'a> {
    /// borrow one generated slot as a complete public slot
    fn from(value: &'a Slot) -> Self {
        Self {
            allows_passengers: value.allows_passengers,
            allows_vehicles: value.allows_vehicles,
            arrival_time: value.arrival_time,
            cancellation_reason: value.cancellation_reason.map(|reason| reason.as_str()),
            crossing: value.crossing.as_ref(),
            estimate: value.estimate.as_ref(),
            estimate_capacity: None,
            has_passed: value.has_passed,
            mate_id: &value.mate_id,
            time: value.time,
            vessel: PublicScheduleVesselView::Complete(&value.vessel),
            vessel_position: value.vessel_position,
            tide: value.tide.as_ref(),
            weather: value.weather.as_ref(),
            wuid: &value.wuid,
        }
    }
}

/// write one public schedule slot in typescript projection order
pub(super) fn write_public_schedule_slot(
    writer: &mut ScheduleJsonWriter,
    slot: PublicScheduleSlotView<'_>,
) -> Result<(), ScheduleWireError> {
    write_schedule_slot(writer, slot, slot.crossing.map(CrossingFields::from))
}

/// Retain nullable database values instead of converting them to canonical numbers/flags.
pub(super) fn write_public_historical_schedule_slot(
    writer: &mut ScheduleJsonWriter,
    slot: PublicScheduleSlotView<'_>,
    crossing: &PublicHistoricalCrossing,
) -> Result<(), ScheduleWireError> {
    write_schedule_slot(writer, slot, Some(CrossingFields::from(crossing)))
}

/// Write one producer slot without erasing missing live crossing properties.
pub(super) fn write_public_live_schedule_slot(
    writer: &mut ScheduleJsonWriter,
    slot: PublicScheduleSlotView<'_>,
    crossing: Option<&ForecastLiveCrossing>,
) -> Result<(), ScheduleWireError> {
    write_schedule_slot(writer, slot, crossing.map(CrossingFields::from))
}

/// Write both slot sources through the same property order and omission rules.
fn write_schedule_slot(
    writer: &mut ScheduleJsonWriter,
    slot: PublicScheduleSlotView<'_>,
    crossing: Option<CrossingFields<'_>>,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.boolean("allowsPassengers", slot.allows_passengers)?;
        object.boolean("allowsVehicles", slot.allows_vehicles)?;
        object.boolean("hasPassed", slot.has_passed)?;
        object.string("mateId", slot.mate_id)?;
        object.number("time", slot.time)?;
        object.field("vessel", |writer| {
            write_public_schedule_vessel(writer, slot.vessel)
        })?;
        object.string("wuid", slot.wuid)?;
        object.finite_number("arrivalTime", slot.arrival_time)?;

        // preserve truthy cancellation reasons
        if let Some(reason) = slot.cancellation_reason.filter(|reason| !reason.is_empty()) {
            object.string("cancellationReason", reason)?;
        }

        // preserve present crossing details
        if let Some(crossing) = crossing {
            object.field("crossing", |writer| write_public_crossing(writer, crossing))?;
        }

        // preserve present forecast details
        if let Some(estimate) = slot.estimate {
            object.field("estimate", |writer| {
                write_public_estimate(writer, estimate, slot.estimate_capacity)
            })?;
        }

        // preserve present tide details
        if let Some(tide) = slot.tide {
            object.field("tide", |writer| write_public_tide(writer, tide))?;
        }

        object.finite_number("vesselPosition", slot.vessel_position)?;

        // preserve present weather details
        if let Some(weather) = slot.weather {
            object.field("weather", |writer| write_public_weather(writer, weather))?;
        }

        Ok(())
    })
}

/// Borrow the shared crossing fields and retain the exact required-null distinctions.
struct CrossingFields<'a> {
    arrival_id: &'a str,
    departure_delta: Option<f64>,
    departure_id: &'a str,
    departure_time: f64,
    drive_up_capacity: LiveCrossingValue<f64>,
    capacity_report_updated_at: Option<Option<f64>>,
    has_drive_up: LiveCrossingValue<bool>,
    has_reservations: LiveCrossingValue<bool>,
    is_cancelled: LiveCrossingValue<bool>,
    reservable_capacity: LiveCrossingValue<f64>,
    total_capacity: LiveCrossingValue<f64>,
    vessel_id: Option<Option<&'a str>>,
    vessel_name: Option<Option<&'a str>>,
}

impl<'a> From<&'a Crossing> for CrossingFields<'a> {
    /// Borrow generated crossing data without widening any observed required field to null.
    fn from(crossing: &'a Crossing) -> Self {
        Self {
            arrival_id: &crossing.arrival_id,
            departure_delta: crossing.departure_delta,
            departure_id: &crossing.departure_id,
            departure_time: crossing.departure_time,
            drive_up_capacity: LiveCrossingValue::Value(crossing.drive_up_capacity),
            capacity_report_updated_at: crossing.capacity_report_updated_at,
            has_drive_up: LiveCrossingValue::Value(crossing.has_drive_up),
            has_reservations: LiveCrossingValue::Value(crossing.has_reservations),
            is_cancelled: LiveCrossingValue::Value(crossing.is_cancelled),
            reservable_capacity: LiveCrossingValue::Value(crossing.reservable_capacity),
            total_capacity: LiveCrossingValue::Value(crossing.total_capacity),
            vessel_id: crossing.vessel_id.as_ref().map(|value| value.as_deref()),
            vessel_name: crossing.vessel_name.as_ref().map(|value| value.as_deref()),
        }
    }
}

impl<'a> From<&'a PublicHistoricalCrossing> for CrossingFields<'a> {
    /// Borrow raw persisted crossings without erasing any observed null.
    fn from(crossing: &'a PublicHistoricalCrossing) -> Self {
        Self {
            arrival_id: &crossing.arrival_id,
            departure_delta: crossing.departure_delta,
            departure_id: &crossing.departure_id,
            departure_time: crossing.departure_time,
            drive_up_capacity: LiveCrossingValue::from_nullable(crossing.drive_up_capacity),
            capacity_report_updated_at: crossing.capacity_report_updated_at,
            has_drive_up: LiveCrossingValue::from_nullable(crossing.has_drive_up),
            has_reservations: LiveCrossingValue::from_nullable(crossing.has_reservations),
            is_cancelled: LiveCrossingValue::from_nullable(crossing.is_cancelled),
            reservable_capacity: LiveCrossingValue::from_nullable(crossing.reservable_capacity),
            total_capacity: LiveCrossingValue::from_nullable(crossing.total_capacity),
            vessel_id: crossing.vessel_id.as_ref().map(|value| value.as_deref()),
            vessel_name: crossing.vessel_name.as_ref().map(|value| value.as_deref()),
        }
    }
}

impl<'a> From<&'a ForecastLiveCrossing> for CrossingFields<'a> {
    /// Borrow raw live properties without conflating missing and null values.
    fn from(crossing: &'a ForecastLiveCrossing) -> Self {
        Self {
            arrival_id: &crossing.arrival_id,
            departure_delta: crossing.departure_delta,
            departure_id: &crossing.departure_id,
            departure_time: crossing.departure_time,
            drive_up_capacity: crossing.drive_up_capacity,
            capacity_report_updated_at: crossing.capacity_report_updated_at,
            has_drive_up: crossing.has_drive_up,
            has_reservations: crossing.has_reservations,
            is_cancelled: crossing.is_cancelled,
            reservable_capacity: crossing.reservable_capacity,
            total_capacity: crossing.total_capacity,
            vessel_id: crossing.vessel_id.as_ref().map(|value| value.as_deref()),
            vessel_name: crossing.vessel_name.as_ref().map(|value| value.as_deref()),
        }
    }
}

/// Write a required-present nullable boolean in source property order.
fn nullable_boolean(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    value: LiveCrossingValue<bool>,
) -> Result<(), ScheduleWireError> {
    match value {
        LiveCrossingValue::Value(value) => object.boolean(key, value),
        LiveCrossingValue::Null => object.null(key),
        LiveCrossingValue::Missing => Ok(()),
    }
}

/// write one public crossing in typescript projection order
fn write_public_crossing(
    writer: &mut ScheduleJsonWriter,
    crossing: CrossingFields<'_>,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("arrivalId", crossing.arrival_id)?;
        object.field("departureDelta", |writer| {
            write_nullable_number(writer, crossing.departure_delta)
        })?;
        object.string("departureId", crossing.departure_id)?;
        object.number("departureTime", crossing.departure_time)?;
        live_number(object, "driveUpCapacity", crossing.drive_up_capacity)?;
        nullable_boolean(object, "hasDriveUp", crossing.has_drive_up)?;
        nullable_boolean(object, "hasReservations", crossing.has_reservations)?;
        nullable_boolean(object, "isCancelled", crossing.is_cancelled)?;
        live_number(object, "reservableCapacity", crossing.reservable_capacity)?;
        live_number(object, "totalCapacity", crossing.total_capacity)?;

        // preserve only null or finite freshness
        if let Some(updated_at) = crossing.capacity_report_updated_at {
            // mirror the null-or-finite typescript guard
            match updated_at {
                Some(updated_at) if updated_at.is_finite() => {
                    object.number("capacityReportUpdatedAt", updated_at)?;
                }
                Some(_) => {}
                None => object.null("capacityReportUpdatedAt")?,
            }
        }

        // preserve explicit vessel identity nulls
        if let Some(vessel_id) = crossing.vessel_id {
            object.field("vesselId", |writer| {
                write_nullable_string(writer, vessel_id)
            })?;
        }

        // preserve explicit vessel identity nulls
        if let Some(vessel_name) = crossing.vessel_name {
            object.field("vesselName", |writer| {
                write_nullable_string(writer, vessel_name)
            })?;
        }

        Ok(())
    })
}

/// Write an optional live number while retaining explicit null and source absence.
fn live_number(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    value: LiveCrossingValue<f64>,
) -> Result<(), ScheduleWireError> {
    match value {
        LiveCrossingValue::Value(value) => object.number(key, value),
        LiveCrossingValue::Null => object.null(key),
        LiveCrossingValue::Missing => Ok(()),
    }
}

/// write one public forecast estimate in typescript projection order
fn write_public_estimate(
    writer: &mut ScheduleJsonWriter,
    estimate: &CrossingEstimate,
    capacity: Option<&ForecastEstimateCapacity>,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        // cancelled SQL output retains missing and null instead of canonical placeholders
        if let Some(capacity) = capacity {
            live_number(object, "driveUpCapacity", capacity.drive_up)?;
            live_number(object, "reservableCapacity", capacity.reservable)?;
        } else {
            object.number("driveUpCapacity", estimate.drive_up_capacity)?;
            object.field("reservableCapacity", |writer| {
                write_nullable_number(writer, estimate.reservable_capacity)
            })?;
        }

        // preserve present confidence metadata
        if let Some(confidence) = estimate.confidence {
            object.string("confidence", confidence.as_str())?;
        }

        // preserve present factor arrays including empty arrays
        if let Some(factors) = estimate.factors.as_deref() {
            object.field("factors", |writer| {
                writer.array(factors, write_public_factor)
            })?;
        }

        object.finite_number("fullProbability", estimate.full_probability)?;

        // preserve present risk metadata
        if let Some(full_risk) = estimate.full_risk {
            object.string("fullRisk", full_risk.as_str())?;
        }

        // preserve present route metadata
        if let Some(route_class) = estimate.route_class {
            object.string("routeClass", route_class.as_str())?;
        }

        object.finite_number("sampleSize", estimate.sample_size)?;

        // preserve present source metadata
        if let Some(source) = estimate.source {
            object.string("source", source.as_str())?;
        }

        Ok(())
    })
}

/// write one public forecast factor in typescript projection order
fn write_public_factor(
    writer: &mut ScheduleJsonWriter,
    factor: &ForecastFactor,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("detail", &factor.detail)?;
        object.string("impact", factor.impact.as_str())?;
        object.string("label", &factor.label)?;
        Ok(())
    })
}

/// write one public tide snapshot in typescript projection order
fn write_public_tide(
    writer: &mut ScheduleJsonWriter,
    tide: &SlotTide,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("stationId", &tide.station_id)?;
        object.field("waterLevelM", |writer| {
            write_nullable_number(writer, tide.water_level_m)
        })?;

        // preserve only truthy arrival station identifiers
        if let Some(station_id) = tide
            .arrival_station_id
            .as_deref()
            .filter(|station_id| !station_id.is_empty())
        {
            object.string("arrivalStationId", station_id)?;
        }

        // preserve only null or finite arrival levels
        if let Some(level) = tide.arrival_water_level_m {
            // mirror the null-or-finite typescript guard
            match level {
                Some(level) if level.is_finite() => {
                    object.number("arrivalWaterLevelM", level)?;
                }
                Some(_) => {}
                None => object.null("arrivalWaterLevelM")?,
            }
        }

        // preserve only null or finite lowest levels
        if let Some(level) = tide.lowest_water_level_m {
            // mirror the null-or-finite typescript guard
            match level {
                Some(level) if level.is_finite() => {
                    object.number("lowestWaterLevelM", level)?;
                }
                Some(_) => {}
                None => object.null("lowestWaterLevelM")?,
            }
        }

        Ok(())
    })
}

/// write one public weather snapshot in typescript projection order
fn write_public_weather(
    writer: &mut ScheduleJsonWriter,
    weather: &SlotWeather,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("cloudCoverPercent", |writer| {
            write_nullable_number(writer, weather.cloud_cover_percent)
        })?;
        object.field("highTemperatureC", |writer| {
            write_nullable_number(writer, weather.high_temperature_c)
        })?;
        object.field("precipitationMm", |writer| {
            write_nullable_number(writer, weather.precipitation_mm)
        })?;
        object.field("temperatureC", |writer| {
            write_nullable_number(writer, weather.temperature_c)
        })?;
        object.field("windGustKmh", |writer| {
            write_nullable_number(writer, weather.wind_gust_kmh)
        })?;
        object.field("windSpeedKmh", |writer| {
            write_nullable_number(writer, weather.wind_speed_kmh)
        })?;
        Ok(())
    })
}

/// write a required nullable number with json numeric semantics
fn write_nullable_number(
    writer: &mut ScheduleJsonWriter,
    value: Option<f64>,
) -> Result<(), ScheduleWireError> {
    // select the required null or numeric representation
    match value {
        Some(value) => writer.number(value),
        None => writer.null(),
    }
}

/// write one explicit nullable string
fn write_nullable_string(
    writer: &mut ScheduleJsonWriter,
    value: Option<&str>,
) -> Result<(), ScheduleWireError> {
    // select the explicit null or string representation
    match value {
        Some(value) => writer.string(value),
        None => writer.null(),
    }
}
