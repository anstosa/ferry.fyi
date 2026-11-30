//! Borrow passive WSF schedule results into the exact public SSR projection input.

use std::rc::Rc;

use crate::{
    api::public_schedule_service::{PublicSchedulePayload, PublicScheduleServiceResult},
    contract,
    jobs::{
        forecast_live_crossing::{
            ForecastEstimateCapacity, ForecastLiveCrossing, LiveCrossingValue,
        },
        public_schedule_historical_read::{
            PublicHistoricalCrossing, PublicHistoricalSchedule, PublicHistoricalVessel,
        },
        wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
        wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
    },
};

use super::snapshot_schedule_projection::{
    CrossingEstimateInput, ForecastConfidence, ForecastFactorImpact, ForecastFactorInput,
    ForecastFullRisk, ForecastRouteClass, ForecastSource, NullableNumber, OptionalBoolean,
    OptionalNumber, OptionalString, PublicScheduleProjectionInput, ScheduleCancellation,
    ScheduleCrossingInput, ScheduleIdentifier, ScheduleResponseProjectionInput,
    ScheduleSlotProjectionInput, ScheduleValidRange, ScheduleVesselInput, SlotTideInput,
    SlotWeatherInput,
};

/// Name a required field whose actual passive payload is not SSR-valid.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActualScheduleRequiredField {
    CrossingDriveUpCapacity,
    CrossingHasDriveUp,
    CrossingHasReservations,
    CrossingIsCancelled,
    CrossingTotalCapacity,
    VesselVehicleCapacity,
}

/// Preserve source absence separately from an explicit database or model null.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActualScheduleRequiredState {
    Missing,
    Null,
}

/// Reject only actual source states that the existing typed SSR input cannot represent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ActualScheduleProjectionGap {
    pub field: ActualScheduleRequiredField,
    pub slot_index: usize,
    pub state: ActualScheduleRequiredState,
}

/// Preserve the four passive service outcomes without assigning HTTP policy.
#[derive(Debug, PartialEq)]
pub enum ActualScheduleProjectionRead<'a> {
    Available(Result<ScheduleResponseProjectionInput<'a>, ActualScheduleProjectionGap>),
    NotFound,
    Refreshing,
    Warming,
}

/// Borrow one passive service result while all narrow adapter vectors remain alive.
pub fn with_actual_schedule_projection<T>(
    result: &PublicScheduleServiceResult<Rc<WsfPublicScheduleRecord>>,
    use_read: impl FnOnce(ActualScheduleProjectionRead<'_>) -> T,
) -> T {
    match result {
        PublicScheduleServiceResult::Available {
            schedule: PublicSchedulePayload::Live(schedule),
            timestamp,
        } => with_live_schedule(schedule, *timestamp, use_read),
        PublicScheduleServiceResult::Available {
            schedule: PublicSchedulePayload::Historical(schedule),
            timestamp,
        } => with_historical_schedule(schedule, *timestamp, use_read),
        PublicScheduleServiceResult::NotFound => use_read(ActualScheduleProjectionRead::NotFound),
        PublicScheduleServiceResult::Refreshing => {
            use_read(ActualScheduleProjectionRead::Refreshing)
        }
        PublicScheduleServiceResult::Warming => use_read(ActualScheduleProjectionRead::Warming),
    }
}

/// Retain one current live publication and its forecast-factor borrows through the callback.
fn with_live_schedule<T>(
    schedule: &WsfPublicScheduleRecord,
    timestamp: f64,
    use_read: impl FnOnce(ActualScheduleProjectionRead<'_>) -> T,
) -> T {
    let factor_sets = schedule
        .slots
        .iter()
        .map(|slot| forecast_factors(slot.estimate.as_ref()))
        .collect::<Vec<_>>();
    let mut slots = Vec::with_capacity(schedule.slots.len());
    // preserve published slot order while borrowing every actual child in place
    for (slot_index, (slot, factors)) in schedule.slots.iter().zip(&factor_sets).enumerate() {
        match live_slot(slot_index, slot, factors.as_deref()) {
            Ok(slot) => slots.push(slot),
            Err(gap) => {
                return use_read(ActualScheduleProjectionRead::Available(Err(gap)));
            }
        }
    }
    use_read(ActualScheduleProjectionRead::Available(Ok(
        ScheduleResponseProjectionInput {
            schedule: PublicScheduleProjectionInput {
                date: &schedule.date,
                key: &schedule.key,
                mate_id: &schedule.mate_id,
                slots: &slots,
                source_updated_at: optional_nullable_number(schedule.source_updated_at),
                terminal_id: &schedule.terminal_id,
                valid_range: schedule.valid_range.as_ref().map(valid_range),
            },
            timestamp,
        },
    )))
}

/// Retain one historical payload and its deliberately narrower slot shape.
fn with_historical_schedule<T>(
    schedule: &PublicHistoricalSchedule,
    timestamp: f64,
    use_read: impl FnOnce(ActualScheduleProjectionRead<'_>) -> T,
) -> T {
    let mut slots = Vec::with_capacity(schedule.slots.len());
    // preserve the historical query's ascending source order
    for (slot_index, slot) in schedule.slots.iter().enumerate() {
        match historical_slot(slot_index, slot) {
            Ok(slot) => slots.push(slot),
            Err(gap) => {
                return use_read(ActualScheduleProjectionRead::Available(Err(gap)));
            }
        }
    }
    use_read(ActualScheduleProjectionRead::Available(Ok(
        ScheduleResponseProjectionInput {
            schedule: PublicScheduleProjectionInput {
                date: &schedule.date,
                key: &schedule.key,
                mate_id: &schedule.mate_id,
                slots: &slots,
                source_updated_at: OptionalNumber::Missing,
                terminal_id: &schedule.terminal_id,
                valid_range: schedule.valid_range.as_ref().map(valid_range),
            },
            timestamp,
        },
    )))
}

/// Borrow one actual live slot without completing a fallback vessel or crossing.
fn live_slot<'a>(
    slot_index: usize,
    slot: &'a WsfPublicScheduleSlot,
    factors: Option<&'a [ForecastFactorInput<'a>]>,
) -> Result<ScheduleSlotProjectionInput<'a>, ActualScheduleProjectionGap> {
    Ok(ScheduleSlotProjectionInput {
        allows_passengers: slot.allows_passengers,
        allows_vehicles: slot.allows_vehicles,
        arrival_time: optional_number(slot.arrival_time),
        cancellation_reason: slot
            .cancellation_reason
            .map(|_| ScheduleCancellation::Tidal),
        crossing: slot
            .crossing
            .as_ref()
            .map(|crossing| live_crossing(slot_index, crossing))
            .transpose()?,
        estimate: slot
            .estimate
            .as_ref()
            .map(|estimate| estimate_input(estimate, slot.estimate_capacity.as_ref(), factors)),
        has_passed: slot.has_passed,
        mate_id: &slot.mate_id,
        time: slot.time,
        tide: slot.tide.as_ref().map(tide_input),
        vessel: live_vessel(&slot.vessel),
        vessel_position: optional_number(slot.vessel_position),
        weather: slot.weather.as_ref().map(weather_input),
        wuid: &slot.wuid,
    })
}

/// Borrow one historical slot while rejecting nullable required SQL fields explicitly.
fn historical_slot(
    slot_index: usize,
    slot: &crate::jobs::public_schedule_historical_read::PublicHistoricalSlot,
) -> Result<ScheduleSlotProjectionInput<'_>, ActualScheduleProjectionGap> {
    Ok(ScheduleSlotProjectionInput {
        allows_passengers: slot.allows_passengers,
        allows_vehicles: slot.allows_vehicles,
        arrival_time: OptionalNumber::Missing,
        cancellation_reason: None,
        crossing: Some(historical_crossing(slot_index, &slot.crossing)?),
        estimate: None,
        has_passed: slot.has_passed,
        mate_id: &slot.mate_id,
        time: slot.time,
        tide: None,
        vessel: historical_vessel(slot_index, &slot.vessel)?,
        vessel_position: OptionalNumber::Missing,
        weather: None,
        wuid: &slot.wuid,
    })
}

/// Borrow the seven schedule-vessel fields from either actual live representation.
fn live_vessel(vessel: &WsfScheduleSlotVessel<contract::Vessel>) -> ScheduleVesselInput<'_> {
    match vessel {
        WsfScheduleSlotVessel::Cached(vessel) => complete_vessel(vessel),
        WsfScheduleSlotVessel::Fallback {
            abbreviation,
            id,
            name,
            speed,
            tall_vehicle_capacity,
            vehicle_capacity,
            vessel_watch_url,
        } => ScheduleVesselInput {
            abbreviation,
            id,
            is_at_dock: OptionalBoolean::Missing,
            name,
            scheduled_departure_time: OptionalNumber::Missing,
            speed: *speed,
            tall_vehicle_capacity: *tall_vehicle_capacity,
            vehicle_capacity: *vehicle_capacity,
            vessel_watch_url,
        },
    }
}

/// Borrow one historical cached vessel or its exact partial fallback.
fn historical_vessel(
    slot_index: usize,
    vessel: &PublicHistoricalVessel,
) -> Result<ScheduleVesselInput<'_>, ActualScheduleProjectionGap> {
    match vessel {
        PublicHistoricalVessel::Cached(vessel) => Ok(complete_vessel(vessel)),
        PublicHistoricalVessel::Unknown(vessel) => {
            let vehicle_capacity = vessel.vehicle_capacity.ok_or(ActualScheduleProjectionGap {
                field: ActualScheduleRequiredField::VesselVehicleCapacity,
                slot_index,
                state: ActualScheduleRequiredState::Null,
            })?;
            Ok(ScheduleVesselInput {
                abbreviation: &vessel.abbreviation,
                id: &vessel.id,
                is_at_dock: OptionalBoolean::Missing,
                name: &vessel.name,
                scheduled_departure_time: OptionalNumber::Missing,
                speed: vessel.speed,
                tall_vehicle_capacity: vessel.tall_vehicle_capacity,
                vehicle_capacity,
                vessel_watch_url: &vessel.vessel_watch_url,
            })
        }
    }
}

/// Borrow only schedule-visible fields from one complete public vessel.
fn complete_vessel(vessel: &contract::Vessel) -> ScheduleVesselInput<'_> {
    ScheduleVesselInput {
        abbreviation: &vessel.abbreviation,
        id: &vessel.id,
        is_at_dock: vessel
            .is_at_dock
            .map_or(OptionalBoolean::Missing, OptionalBoolean::Boolean),
        name: &vessel.name,
        scheduled_departure_time: optional_number(vessel.scheduled_departure_time),
        speed: vessel.speed,
        tall_vehicle_capacity: vessel.tall_vehicle_capacity,
        vehicle_capacity: vessel.vehicle_capacity,
        vessel_watch_url: &vessel.vessel_watch_url,
    }
}

/// Borrow one live crossing while retaining missing and null source evidence.
fn live_crossing(
    slot_index: usize,
    crossing: &ForecastLiveCrossing,
) -> Result<ScheduleCrossingInput<'_>, ActualScheduleProjectionGap> {
    Ok(ScheduleCrossingInput {
        arrival_id: ScheduleIdentifier::String(&crossing.arrival_id),
        capacity_report_updated_at: optional_nullable_number(crossing.capacity_report_updated_at),
        departure_delta: crossing.departure_delta,
        departure_id: ScheduleIdentifier::String(&crossing.departure_id),
        departure_time: crossing.departure_time,
        drive_up_capacity: required_live_number(
            slot_index,
            ActualScheduleRequiredField::CrossingDriveUpCapacity,
            crossing.drive_up_capacity,
        )?,
        has_drive_up: required_live_boolean(
            slot_index,
            ActualScheduleRequiredField::CrossingHasDriveUp,
            crossing.has_drive_up,
        )?,
        has_reservations: required_live_boolean(
            slot_index,
            ActualScheduleRequiredField::CrossingHasReservations,
            crossing.has_reservations,
        )?,
        is_cancelled: required_live_boolean(
            slot_index,
            ActualScheduleRequiredField::CrossingIsCancelled,
            crossing.is_cancelled,
        )?,
        reservable_capacity: live_optional_number(crossing.reservable_capacity),
        total_capacity: required_live_number(
            slot_index,
            ActualScheduleRequiredField::CrossingTotalCapacity,
            crossing.total_capacity,
        )?,
        vessel_id: optional_string(crossing.vessel_id.as_ref()),
        vessel_name: optional_string(crossing.vessel_name.as_ref()),
    })
}

/// Borrow one historical crossing without inventing values for SQL NULL.
fn historical_crossing(
    slot_index: usize,
    crossing: &PublicHistoricalCrossing,
) -> Result<ScheduleCrossingInput<'_>, ActualScheduleProjectionGap> {
    Ok(ScheduleCrossingInput {
        arrival_id: ScheduleIdentifier::String(&crossing.arrival_id),
        capacity_report_updated_at: optional_nullable_number(crossing.capacity_report_updated_at),
        departure_delta: crossing.departure_delta,
        departure_id: ScheduleIdentifier::String(&crossing.departure_id),
        departure_time: crossing.departure_time,
        drive_up_capacity: required_historical_number(
            slot_index,
            ActualScheduleRequiredField::CrossingDriveUpCapacity,
            crossing.drive_up_capacity,
        )?,
        has_drive_up: required_historical_boolean(
            slot_index,
            ActualScheduleRequiredField::CrossingHasDriveUp,
            crossing.has_drive_up,
        )?,
        has_reservations: required_historical_boolean(
            slot_index,
            ActualScheduleRequiredField::CrossingHasReservations,
            crossing.has_reservations,
        )?,
        is_cancelled: required_historical_boolean(
            slot_index,
            ActualScheduleRequiredField::CrossingIsCancelled,
            crossing.is_cancelled,
        )?,
        reservable_capacity: crossing
            .reservable_capacity
            .map_or(OptionalNumber::Null, OptionalNumber::Number),
        total_capacity: required_historical_number(
            slot_index,
            ActualScheduleRequiredField::CrossingTotalCapacity,
            crossing.total_capacity,
        )?,
        vessel_id: optional_string(crossing.vessel_id.as_ref()),
        vessel_name: optional_string(crossing.vessel_name.as_ref()),
    })
}

/// Borrow one estimate through its actual capacity-presence override.
fn estimate_input<'a>(
    estimate: &'a contract::CrossingEstimate,
    capacity: Option<&ForecastEstimateCapacity>,
    factors: Option<&'a [ForecastFactorInput<'a>]>,
) -> CrossingEstimateInput<'a> {
    let (drive_up_capacity, reservable_capacity) = capacity.map_or_else(
        || {
            (
                OptionalNumber::Number(estimate.drive_up_capacity),
                estimate
                    .reservable_capacity
                    .map_or(OptionalNumber::Null, OptionalNumber::Number),
            )
        },
        |capacity| {
            (
                live_optional_number(capacity.drive_up),
                live_optional_number(capacity.reservable),
            )
        },
    );
    CrossingEstimateInput {
        confidence: estimate.confidence.map(forecast_confidence),
        drive_up_capacity,
        factors,
        full_probability: optional_number(estimate.full_probability),
        full_risk: estimate.full_risk.map(forecast_full_risk),
        reservable_capacity,
        route_class: estimate.route_class.map(forecast_route_class),
        sample_size: optional_number(estimate.sample_size),
        source: estimate.source.map(forecast_source),
    }
}

/// Build narrow factor inputs while retaining their source strings by reference.
fn forecast_factors(
    estimate: Option<&contract::CrossingEstimate>,
) -> Option<Vec<ForecastFactorInput<'_>>> {
    estimate.and_then(|estimate| {
        estimate.factors.as_ref().map(|factors| {
            factors
                .iter()
                .map(|factor| ForecastFactorInput {
                    detail: &factor.detail,
                    impact: forecast_factor_impact(factor.impact),
                    label: &factor.label,
                })
                .collect()
        })
    })
}

/// Borrow one actual tide and preserve all nullable levels.
fn tide_input(tide: &contract::SlotTide) -> SlotTideInput<'_> {
    SlotTideInput {
        arrival_station_id: tide
            .arrival_station_id
            .as_deref()
            .filter(|value| !value.is_empty())
            .map_or(OptionalString::Missing, OptionalString::String),
        arrival_water_level_m: optional_nullable_number(tide.arrival_water_level_m),
        lowest_water_level_m: optional_nullable_number(tide.lowest_water_level_m),
        station_id: &tide.station_id,
        water_level_m: tide
            .water_level_m
            .map_or(NullableNumber::Null, NullableNumber::Number),
    }
}

/// Copy one actual weather value set without defaulting nullable fields.
fn weather_input(weather: &contract::SlotWeather) -> SlotWeatherInput {
    SlotWeatherInput {
        cloud_cover_percent: nullable_number(weather.cloud_cover_percent),
        high_temperature_c: nullable_number(weather.high_temperature_c),
        precipitation_mm: nullable_number(weather.precipitation_mm),
        temperature_c: nullable_number(weather.temperature_c),
        wind_gust_kmh: nullable_number(weather.wind_gust_kmh),
        wind_speed_kmh: nullable_number(weather.wind_speed_kmh),
    }
}

/// Convert one exact valid-range pair by value.
fn valid_range(range: &contract::ValidRange) -> ScheduleValidRange {
    ScheduleValidRange {
        from: range.from,
        to: range.to,
    }
}

/// Preserve absent, null, and present optional numeric states.
fn optional_nullable_number(value: Option<Option<f64>>) -> OptionalNumber {
    match value {
        None => OptionalNumber::Missing,
        Some(None) => OptionalNumber::Null,
        Some(Some(value)) => OptionalNumber::Number(value),
    }
}

/// Preserve an optional model number as absent or present.
fn optional_number(value: Option<f64>) -> OptionalNumber {
    value.map_or(OptionalNumber::Missing, OptionalNumber::Number)
}

/// Preserve a required nullable contract number.
fn nullable_number(value: Option<f64>) -> NullableNumber {
    value.map_or(NullableNumber::Null, NullableNumber::Number)
}

/// Preserve one optional nullable string field by reference.
fn optional_string(value: Option<&Option<String>>) -> OptionalString<'_> {
    match value {
        None => OptionalString::Missing,
        Some(None) => OptionalString::Null,
        Some(Some(value)) => OptionalString::String(value),
    }
}

/// Preserve every raw live presence state accepted by an optional numeric guard.
fn live_optional_number(value: LiveCrossingValue<f64>) -> OptionalNumber {
    match value {
        LiveCrossingValue::Missing => OptionalNumber::Missing,
        LiveCrossingValue::Null => OptionalNumber::Null,
        LiveCrossingValue::Value(value) => OptionalNumber::Number(value),
    }
}

/// Require one raw live number without equating null and absence.
fn required_live_number(
    slot_index: usize,
    field: ActualScheduleRequiredField,
    value: LiveCrossingValue<f64>,
) -> Result<f64, ActualScheduleProjectionGap> {
    match value {
        LiveCrossingValue::Value(value) => Ok(value),
        LiveCrossingValue::Missing => Err(required_gap(
            slot_index,
            field,
            ActualScheduleRequiredState::Missing,
        )),
        LiveCrossingValue::Null => Err(required_gap(
            slot_index,
            field,
            ActualScheduleRequiredState::Null,
        )),
    }
}

/// Require one raw live boolean without fabricating false.
fn required_live_boolean(
    slot_index: usize,
    field: ActualScheduleRequiredField,
    value: LiveCrossingValue<bool>,
) -> Result<bool, ActualScheduleProjectionGap> {
    match value {
        LiveCrossingValue::Value(value) => Ok(value),
        LiveCrossingValue::Missing => Err(required_gap(
            slot_index,
            field,
            ActualScheduleRequiredState::Missing,
        )),
        LiveCrossingValue::Null => Err(required_gap(
            slot_index,
            field,
            ActualScheduleRequiredState::Null,
        )),
    }
}

/// Require one historical SQL number that is present but nullable.
fn required_historical_number(
    slot_index: usize,
    field: ActualScheduleRequiredField,
    value: Option<f64>,
) -> Result<f64, ActualScheduleProjectionGap> {
    value.ok_or(required_gap(
        slot_index,
        field,
        ActualScheduleRequiredState::Null,
    ))
}

/// Require one historical SQL boolean that is present but nullable.
fn required_historical_boolean(
    slot_index: usize,
    field: ActualScheduleRequiredField,
    value: Option<bool>,
) -> Result<bool, ActualScheduleProjectionGap> {
    value.ok_or(required_gap(
        slot_index,
        field,
        ActualScheduleRequiredState::Null,
    ))
}

/// Construct one precise deferred integrity gap without allocating diagnostics.
const fn required_gap(
    slot_index: usize,
    field: ActualScheduleRequiredField,
    state: ActualScheduleRequiredState,
) -> ActualScheduleProjectionGap {
    ActualScheduleProjectionGap {
        field,
        slot_index,
        state,
    }
}

/// Map the generated forecast confidence without string parsing.
const fn forecast_confidence(value: contract::ForecastConfidence) -> ForecastConfidence {
    match value {
        contract::ForecastConfidence::Low => ForecastConfidence::Low,
        contract::ForecastConfidence::Medium => ForecastConfidence::Medium,
        contract::ForecastConfidence::High => ForecastConfidence::High,
    }
}

/// Map the generated factor impact without string parsing.
const fn forecast_factor_impact(value: contract::ForecastFactorImpact) -> ForecastFactorImpact {
    match value {
        contract::ForecastFactorImpact::Higher => ForecastFactorImpact::Higher,
        contract::ForecastFactorImpact::Lower => ForecastFactorImpact::Lower,
        contract::ForecastFactorImpact::Neutral => ForecastFactorImpact::Neutral,
    }
}

/// Map the generated fullness risk without string parsing.
const fn forecast_full_risk(value: contract::ForecastFullRisk) -> ForecastFullRisk {
    match value {
        contract::ForecastFullRisk::Low => ForecastFullRisk::Low,
        contract::ForecastFullRisk::Unlikely => ForecastFullRisk::Unlikely,
        contract::ForecastFullRisk::Likely => ForecastFullRisk::Likely,
        contract::ForecastFullRisk::High => ForecastFullRisk::High,
    }
}

/// Map the generated route class without string parsing.
const fn forecast_route_class(value: contract::ForecastRouteClass) -> ForecastRouteClass {
    match value {
        contract::ForecastRouteClass::HighVariance => ForecastRouteClass::HighVariance,
        contract::ForecastRouteClass::Reservation => ForecastRouteClass::Reservation,
        contract::ForecastRouteClass::Standard => ForecastRouteClass::Standard,
    }
}

/// Map the generated forecast source without string parsing.
const fn forecast_source(value: contract::ForecastSource) -> ForecastSource {
    match value {
        contract::ForecastSource::Blended => ForecastSource::Blended,
        contract::ForecastSource::Disruption => ForecastSource::Disruption,
        contract::ForecastSource::Historical => ForecastSource::Historical,
        contract::ForecastSource::Live => ForecastSource::Live,
    }
}

#[cfg(test)]
#[path = "snapshot_actual_schedule_read_tests.rs"]
mod tests;
