//! Typed public SSR schedule and schedule-slot projection.

use super::snapshot_scalars::{js_number_text, push_json_string};
use std::borrow::Cow;

/// Preserve the JavaScript missing, null, and numeric input states.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OptionalNumber {
    Missing,
    Null,
    Number(f64),
}

impl OptionalNumber {
    /// Retain only values accepted by `Number.isFinite`.
    const fn finite(self) -> Option<f64> {
        // the TypeScript spread includes only finite numeric values
        match self {
            Self::Number(value) if value.is_finite() => Some(value),
            Self::Missing | Self::Null | Self::Number(_) => None,
        }
    }
}

/// Preserve the JavaScript missing, null, and boolean input states.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OptionalBoolean {
    Missing,
    Null,
    Boolean(bool),
}

impl OptionalBoolean {
    /// Retain only values accepted by the TypeScript boolean type guard.
    const fn boolean(self) -> Option<bool> {
        // the TypeScript spread includes only actual booleans
        match self {
            Self::Boolean(value) => Some(value),
            Self::Missing | Self::Null => None,
        }
    }
}

/// Preserve the JavaScript missing, null, and string input states.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OptionalString<'a> {
    Missing,
    Null,
    String(&'a str),
}

/// Admit the string and numeric terminal IDs observed by the current producer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScheduleIdentifier<'a> {
    String(&'a str),
    Number(f64),
}

/// Retain the exact cancellation value admitted by the public projector.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleCancellation<'a> {
    Tidal,
    Other(&'a str),
}

/// Preserve one required null-or-number schedule scalar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NullableNumber {
    Null,
    Number(f64),
}

/// Exact public forecast confidence values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastConfidence {
    Low,
    Medium,
    High,
}

/// Exact public forecast factor impacts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastFactorImpact {
    Higher,
    Lower,
    Neutral,
}

/// Exact public forecast fullness risk values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastFullRisk {
    Low,
    Unlikely,
    Likely,
    High,
}

/// Exact public forecast route classes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastRouteClass {
    HighVariance,
    Reservation,
    Standard,
}

/// Exact public forecast source values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastSource {
    Blended,
    Disruption,
    Historical,
    Live,
}

/// Input fields copied from one forecast factor allow-list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastFactorInput<'a> {
    pub detail: &'a str,
    pub impact: ForecastFactorImpact,
    pub label: &'a str,
}

/// Input fields admitted by the current crossing-estimate projector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrossingEstimateInput<'a> {
    pub confidence: Option<ForecastConfidence>,
    pub drive_up_capacity: OptionalNumber,
    pub factors: Option<&'a [ForecastFactorInput<'a>]>,
    pub full_probability: OptionalNumber,
    pub full_risk: Option<ForecastFullRisk>,
    pub reservable_capacity: OptionalNumber,
    pub route_class: Option<ForecastRouteClass>,
    pub sample_size: OptionalNumber,
    pub source: Option<ForecastSource>,
}

/// Input fields copied from the slot tide allow-list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotTideInput<'a> {
    pub arrival_station_id: OptionalString<'a>,
    pub arrival_water_level_m: OptionalNumber,
    pub lowest_water_level_m: OptionalNumber,
    pub station_id: &'a str,
    pub water_level_m: NullableNumber,
}

/// Input fields copied from the slot weather allow-list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotWeatherInput {
    pub cloud_cover_percent: NullableNumber,
    pub high_temperature_c: NullableNumber,
    pub precipitation_mm: NullableNumber,
    pub temperature_c: NullableNumber,
    pub wind_gust_kmh: NullableNumber,
    pub wind_speed_kmh: NullableNumber,
}

/// Input fields copied from the slot vessel allow-list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduleVesselInput<'a> {
    pub abbreviation: &'a str,
    pub id: &'a str,
    pub is_at_dock: OptionalBoolean,
    pub name: &'a str,
    pub scheduled_departure_time: OptionalNumber,
    pub speed: f64,
    pub tall_vehicle_capacity: f64,
    pub vehicle_capacity: f64,
    pub vessel_watch_url: &'a str,
}

/// Input fields copied from the crossing allow-list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduleCrossingInput<'a> {
    pub arrival_id: ScheduleIdentifier<'a>,
    pub capacity_report_updated_at: OptionalNumber,
    pub departure_delta: Option<f64>,
    pub departure_id: ScheduleIdentifier<'a>,
    pub departure_time: f64,
    pub drive_up_capacity: f64,
    pub has_drive_up: bool,
    pub has_reservations: bool,
    pub is_cancelled: bool,
    pub reservable_capacity: OptionalNumber,
    pub total_capacity: f64,
    pub vessel_id: OptionalString<'a>,
    pub vessel_name: OptionalString<'a>,
}

/// Complete typed input allow-list for one public schedule slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduleSlotProjectionInput<'a> {
    pub allows_passengers: bool,
    pub allows_vehicles: bool,
    pub arrival_time: OptionalNumber,
    pub cancellation_reason: Option<ScheduleCancellation<'a>>,
    pub crossing: Option<ScheduleCrossingInput<'a>>,
    pub estimate: Option<CrossingEstimateInput<'a>>,
    pub has_passed: bool,
    pub mate_id: &'a str,
    pub time: f64,
    pub tide: Option<SlotTideInput<'a>>,
    pub vessel: ScheduleVesselInput<'a>,
    pub vessel_position: OptionalNumber,
    pub weather: Option<SlotWeatherInput>,
    pub wuid: &'a str,
}

/// Exact optional valid-range object carried by a public schedule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduleValidRange {
    pub from: f64,
    pub to: f64,
}

/// Complete typed input allow-list for one public schedule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PublicScheduleProjectionInput<'a> {
    pub date: &'a str,
    pub key: &'a str,
    pub mate_id: &'a str,
    pub slots: &'a [ScheduleSlotProjectionInput<'a>],
    pub source_updated_at: OptionalNumber,
    pub terminal_id: &'a str,
    pub valid_range: Option<ScheduleValidRange>,
}

/// Exact input envelope returned by the public schedule service.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduleResponseProjectionInput<'a> {
    pub schedule: PublicScheduleProjectionInput<'a>,
    pub timestamp: f64,
}

/// Nullable string value retained after the TypeScript string guard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectedNullableString<'a> {
    Null,
    String(&'a str),
}

/// Exact public vessel allow-list for one schedule slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectedScheduleVessel<'a> {
    pub abbreviation: &'a str,
    pub id: &'a str,
    pub is_at_dock: Option<bool>,
    pub name: &'a str,
    pub scheduled_departure_time: Option<f64>,
    pub speed: f64,
    pub tall_vehicle_capacity: f64,
    pub vehicle_capacity: f64,
    pub vessel_watch_url: &'a str,
}

/// Exact public crossing allow-list for one schedule slot.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedScheduleCrossing<'a> {
    pub arrival_id: Cow<'a, str>,
    pub capacity_report_updated_at: Option<f64>,
    pub departure_delta: Option<f64>,
    pub departure_id: Cow<'a, str>,
    pub departure_time: f64,
    pub drive_up_capacity: f64,
    pub has_drive_up: bool,
    pub has_reservations: bool,
    pub is_cancelled: bool,
    pub reservable_capacity: f64,
    pub total_capacity: f64,
    pub vessel_id: Option<ProjectedNullableString<'a>>,
    pub vessel_name: Option<ProjectedNullableString<'a>>,
}

/// Exact public crossing-estimate projection for one schedule slot.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedCrossingEstimate<'a> {
    pub confidence: Option<ForecastConfidence>,
    pub drive_up_capacity: f64,
    pub factors: Option<&'a [ForecastFactorInput<'a>]>,
    pub full_probability: Option<f64>,
    pub full_risk: Option<ForecastFullRisk>,
    pub reservable_capacity: NullableNumber,
    pub route_class: Option<ForecastRouteClass>,
    pub sample_size: Option<f64>,
    pub source: Option<ForecastSource>,
}

/// Exact public tide projection for one schedule slot.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedSlotTide<'a> {
    pub arrival_station_id: Option<&'a str>,
    pub arrival_water_level_m: Option<NullableNumber>,
    pub lowest_water_level_m: Option<NullableNumber>,
    pub station_id: &'a str,
    pub water_level_m: NullableNumber,
}

/// Exact public weather projection for one schedule slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectedSlotWeather {
    pub cloud_cover_percent: NullableNumber,
    pub high_temperature_c: NullableNumber,
    pub precipitation_mm: NullableNumber,
    pub temperature_c: NullableNumber,
    pub wind_gust_kmh: NullableNumber,
    pub wind_speed_kmh: NullableNumber,
}

/// Exact public projection for one typed schedule slot.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedScheduleSlot<'a> {
    pub allows_passengers: bool,
    pub allows_vehicles: bool,
    pub arrival_time: Option<f64>,
    pub cancellation_reason: bool,
    pub crossing: Option<ProjectedScheduleCrossing<'a>>,
    pub estimate: Option<ProjectedCrossingEstimate<'a>>,
    pub has_passed: bool,
    pub mate_id: &'a str,
    pub time: f64,
    pub tide: Option<ProjectedSlotTide<'a>>,
    pub vessel: ProjectedScheduleVessel<'a>,
    pub vessel_position: Option<f64>,
    pub weather: Option<ProjectedSlotWeather>,
    pub wuid: &'a str,
}

/// Exact projected public schedule with owned projected slots.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedPublicSchedule<'a> {
    pub date: &'a str,
    pub key: &'a str,
    pub mate_id: &'a str,
    pub slots: Vec<ProjectedScheduleSlot<'a>>,
    pub source_updated_at: Option<NullableNumber>,
    pub terminal_id: &'a str,
    pub valid_range: Option<ScheduleValidRange>,
}

/// Exact projected public schedule response envelope.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedScheduleResponse<'a> {
    pub schedule: ProjectedPublicSchedule<'a>,
    pub timestamp: f64,
}

/// Fail only when the pinned JavaScript number formatter cannot encode an ID.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleProjectionError {
    NumberFormatting,
}

/// Project one complete typed slot allow-list without adding schedule defaults.
pub fn project_schedule_slot(
    input: ScheduleSlotProjectionInput<'_>,
) -> Result<ProjectedScheduleSlot<'_>, ScheduleProjectionError> {
    let vessel = ProjectedScheduleVessel {
        abbreviation: input.vessel.abbreviation,
        id: input.vessel.id,
        is_at_dock: input.vessel.is_at_dock.boolean(),
        name: input.vessel.name,
        scheduled_departure_time: input.vessel.scheduled_departure_time.finite(),
        speed: input.vessel.speed,
        tall_vehicle_capacity: input.vessel.tall_vehicle_capacity,
        vehicle_capacity: input.vessel.vehicle_capacity,
        vessel_watch_url: input.vessel.vessel_watch_url,
    };
    let crossing = input.crossing.map(project_crossing).transpose()?;
    let estimate = input.estimate.and_then(project_estimate);
    Ok(ProjectedScheduleSlot {
        allows_passengers: input.allows_passengers,
        allows_vehicles: input.allows_vehicles,
        arrival_time: input.arrival_time.finite(),
        cancellation_reason: matches!(input.cancellation_reason, Some(ScheduleCancellation::Tidal)),
        crossing,
        estimate,
        has_passed: input.has_passed,
        mate_id: input.mate_id,
        time: input.time,
        tide: input.tide.map(project_tide),
        vessel,
        vessel_position: input.vessel_position.finite(),
        weather: input.weather.map(project_weather),
        wuid: input.wuid,
    })
}

/// Project one complete schedule response and map every slot in source order.
pub fn project_schedule_response(
    input: ScheduleResponseProjectionInput<'_>,
) -> Result<ProjectedScheduleResponse<'_>, ScheduleProjectionError> {
    let slots = input
        .schedule
        .slots
        .iter()
        .copied()
        .map(project_schedule_slot)
        .collect::<Result<Vec<_>, _>>()?;
    let source_updated_at = project_optional_nullable_number(input.schedule.source_updated_at);
    Ok(ProjectedScheduleResponse {
        schedule: ProjectedPublicSchedule {
            date: input.schedule.date,
            key: input.schedule.key,
            mate_id: input.schedule.mate_id,
            slots,
            source_updated_at,
            terminal_id: input.schedule.terminal_id,
            valid_range: input.schedule.valid_range,
        },
        timestamp: input.timestamp,
    })
}

/// Serialize one complete slot projection in current TypeScript insertion order.
pub fn projected_schedule_slot_json(
    slot: &ProjectedScheduleSlot<'_>,
) -> Result<Vec<u8>, ScheduleProjectionError> {
    let mut bytes = Vec::new();
    push_projected_schedule_slot(&mut bytes, slot)?;
    Ok(bytes)
}

/// Serialize one complete schedule response in current TypeScript insertion order.
pub fn projected_schedule_response_json(
    response: &ProjectedScheduleResponse<'_>,
) -> Result<Vec<u8>, ScheduleProjectionError> {
    let mut output = Vec::new();
    push_projected_schedule_response(&mut output, response)?;
    Ok(output)
}

/// Append the complete response to an existing owned public snapshot allocation.
pub(super) fn push_projected_schedule_response(
    output: &mut Vec<u8>,
    response: &ProjectedScheduleResponse<'_>,
) -> Result<(), ScheduleProjectionError> {
    let schedule = &response.schedule;
    output.extend_from_slice(br#"{"schedule":{"date":"#);
    push_json_string(output, schedule.date);
    output.extend_from_slice(br#","key":"#);
    push_json_string(output, schedule.key);
    output.extend_from_slice(br#","mateId":"#);
    push_json_string(output, schedule.mate_id);
    output.extend_from_slice(br#","slots":["#);
    // preserve current schedule slot order
    for (index, slot) in schedule.slots.iter().enumerate() {
        // delimit slots after the first item
        if index > 0 {
            output.push(b',');
        }
        push_projected_schedule_slot(output, slot)?;
    }
    output.extend_from_slice(br#"],"terminalId":"#);
    push_json_string(output, schedule.terminal_id);
    output.extend_from_slice(br#","validRange":"#);
    // valid range remains explicitly null when absent
    match schedule.valid_range {
        Some(range) => {
            output.extend_from_slice(br#"{"from":"#);
            push_json_number(output, range.from)?;
            output.extend_from_slice(br#","to":"#);
            push_json_number(output, range.to)?;
            output.push(b'}');
        }
        None => output.extend_from_slice(b"null"),
    }
    // source freshness is present only for null or finite input values
    if let Some(source_updated_at) = schedule.source_updated_at {
        output.extend_from_slice(br#","sourceUpdatedAt":"#);
        push_nullable_number(output, source_updated_at)?;
    }
    output.extend_from_slice(br#"},"timestamp":"#);
    push_json_number(output, response.timestamp)?;
    output.push(b'}');
    Ok(())
}

/// Append one complete slot through the shared schedule writer.
fn push_projected_schedule_slot(
    output: &mut Vec<u8>,
    slot: &ProjectedScheduleSlot<'_>,
) -> Result<(), ScheduleProjectionError> {
    output.extend_from_slice(br#"{"allowsPassengers":"#);
    push_bool(output, slot.allows_passengers);
    output.extend_from_slice(br#","allowsVehicles":"#);
    push_bool(output, slot.allows_vehicles);
    output.extend_from_slice(br#","hasPassed":"#);
    push_bool(output, slot.has_passed);
    output.extend_from_slice(br#","mateId":"#);
    push_json_string(output, slot.mate_id);
    output.extend_from_slice(br#","time":"#);
    push_json_number(output, slot.time)?;
    output.extend_from_slice(br#","vessel":{"abbreviation":"#);
    push_json_string(output, slot.vessel.abbreviation);
    output.extend_from_slice(br#","id":"#);
    push_json_string(output, slot.vessel.id);
    output.extend_from_slice(br#","name":"#);
    push_json_string(output, slot.vessel.name);
    output.extend_from_slice(br#","speed":"#);
    push_json_number(output, slot.vessel.speed)?;
    output.extend_from_slice(br#","tallVehicleCapacity":"#);
    push_json_number(output, slot.vessel.tall_vehicle_capacity)?;
    output.extend_from_slice(br#","vehicleCapacity":"#);
    push_json_number(output, slot.vessel.vehicle_capacity)?;
    output.extend_from_slice(br#","vesselWatchUrl":"#);
    push_json_string(output, slot.vessel.vessel_watch_url);
    // optional live dock state follows the seven required vessel fields
    if let Some(is_at_dock) = slot.vessel.is_at_dock {
        output.extend_from_slice(br#","isAtDock":"#);
        push_bool(output, is_at_dock);
    }
    // optional scheduled departure requires finite numeric evidence
    if let Some(scheduled) = slot.vessel.scheduled_departure_time {
        output.extend_from_slice(br#","scheduledDepartureTime":"#);
        push_json_number(output, scheduled)?;
    }
    output.extend_from_slice(br#"},"wuid":"#);
    push_json_string(output, slot.wuid);
    // slot arrival time is inserted after the required slot fields
    if let Some(arrival) = slot.arrival_time {
        output.extend_from_slice(br#","arrivalTime":"#);
        push_json_number(output, arrival)?;
    }
    // only the exact tidal cancellation literal crosses the boundary
    if slot.cancellation_reason {
        output.extend_from_slice(br#","cancellationReason":"tidal""#);
    }
    // crossing projection remains absent when the source crossing is absent or null
    if let Some(crossing) = &slot.crossing {
        output.extend_from_slice(br#","crossing":"#);
        push_crossing(output, crossing)?;
    }
    // valid estimates follow the crossing field and retain optional forecast order
    if let Some(estimate) = &slot.estimate {
        output.extend_from_slice(br#","estimate":"#);
        push_estimate(output, estimate)?;
    }
    // present tide data follows the projected estimate
    if let Some(tide) = &slot.tide {
        output.extend_from_slice(br#","tide":"#);
        push_tide(output, tide)?;
    }
    // slot vessel position is inserted after the tide field
    if let Some(position) = slot.vessel_position {
        output.extend_from_slice(br#","vesselPosition":"#);
        push_json_number(output, position)?;
    }
    // present weather data remains the final optional slot field
    if let Some(weather) = slot.weather {
        output.extend_from_slice(br#","weather":"#);
        push_weather(output, weather)?;
    }
    output.push(b'}');
    Ok(())
}

/// Project one estimate only when both required capacity fields are valid.
fn project_estimate(estimate: CrossingEstimateInput<'_>) -> Option<ProjectedCrossingEstimate<'_>> {
    let OptionalNumber::Number(drive_up_capacity) = estimate.drive_up_capacity else {
        return None;
    };
    // an invalid required drive-up capacity drops the entire estimate
    if !drive_up_capacity.is_finite() {
        return None;
    }
    let reservable_capacity = match estimate.reservable_capacity {
        OptionalNumber::Null => NullableNumber::Null,
        OptionalNumber::Number(value) if value.is_finite() => NullableNumber::Number(value),
        OptionalNumber::Missing | OptionalNumber::Number(_) => return None,
    };
    // the typed factor slice already excludes every non-public source field
    let factors = estimate.factors;
    Some(ProjectedCrossingEstimate {
        confidence: estimate.confidence,
        drive_up_capacity,
        factors,
        full_probability: estimate.full_probability.finite(),
        full_risk: estimate.full_risk,
        reservable_capacity,
        route_class: estimate.route_class,
        sample_size: estimate.sample_size.finite(),
        source: estimate.source,
    })
}

/// Project one present tide through its string and finite-number guards.
fn project_tide(tide: SlotTideInput<'_>) -> ProjectedSlotTide<'_> {
    let arrival_station_id = match tide.arrival_station_id {
        OptionalString::String(value) => Some(value),
        OptionalString::Missing | OptionalString::Null => None,
    };
    ProjectedSlotTide {
        arrival_station_id,
        arrival_water_level_m: project_optional_nullable_number(tide.arrival_water_level_m),
        lowest_water_level_m: project_optional_nullable_number(tide.lowest_water_level_m),
        station_id: tide.station_id,
        water_level_m: tide.water_level_m,
    }
}

/// Copy the six required public weather fields without adding defaults.
const fn project_weather(weather: SlotWeatherInput) -> ProjectedSlotWeather {
    ProjectedSlotWeather {
        cloud_cover_percent: weather.cloud_cover_percent,
        high_temperature_c: weather.high_temperature_c,
        precipitation_mm: weather.precipitation_mm,
        temperature_c: weather.temperature_c,
        wind_gust_kmh: weather.wind_gust_kmh,
        wind_speed_kmh: weather.wind_speed_kmh,
    }
}

/// Retain an optional number only when it is null or finite.
const fn project_optional_nullable_number(value: OptionalNumber) -> Option<NullableNumber> {
    // missing and nonfinite values fail the TypeScript spread predicate
    match value {
        OptionalNumber::Null => Some(NullableNumber::Null),
        OptionalNumber::Number(value) if value.is_finite() => Some(NullableNumber::Number(value)),
        OptionalNumber::Missing | OptionalNumber::Number(_) => None,
    }
}

/// Project one present crossing through the exact public allow-list.
fn project_crossing(
    crossing: ScheduleCrossingInput<'_>,
) -> Result<ProjectedScheduleCrossing<'_>, ScheduleProjectionError> {
    Ok(ProjectedScheduleCrossing {
        arrival_id: stringify_identifier(crossing.arrival_id)?,
        capacity_report_updated_at: crossing.capacity_report_updated_at.finite(),
        departure_delta: crossing.departure_delta,
        departure_id: stringify_identifier(crossing.departure_id)?,
        departure_time: crossing.departure_time,
        drive_up_capacity: crossing.drive_up_capacity,
        has_drive_up: crossing.has_drive_up,
        has_reservations: crossing.has_reservations,
        is_cancelled: crossing.is_cancelled,
        // the current TypeScript projector alone owns this nullish default
        reservable_capacity: match crossing.reservable_capacity {
            OptionalNumber::Number(value) => value,
            OptionalNumber::Missing | OptionalNumber::Null => 0.0,
        },
        total_capacity: crossing.total_capacity,
        vessel_id: project_optional_string(crossing.vessel_id),
        vessel_name: project_optional_string(crossing.vessel_name),
    })
}

/// Convert the supported producer ID shapes with JavaScript `String` semantics.
fn stringify_identifier(
    identifier: ScheduleIdentifier<'_>,
) -> Result<Cow<'_, str>, ScheduleProjectionError> {
    // strings remain borrowed while observed numeric IDs use the pinned formatter
    match identifier {
        ScheduleIdentifier::String(value) => Ok(Cow::Borrowed(value)),
        ScheduleIdentifier::Number(value) => js_number_text::number_to_string(value)
            .map(|value| Cow::Owned(value.as_str().to_owned()))
            .map_err(|_| ScheduleProjectionError::NumberFormatting),
    }
}

/// Retain only null or string values from one optional crossing identity field.
const fn project_optional_string(value: OptionalString<'_>) -> Option<ProjectedNullableString<'_>> {
    // missing values are omitted while explicit null remains observable
    match value {
        OptionalString::Missing => None,
        OptionalString::Null => Some(ProjectedNullableString::Null),
        OptionalString::String(value) => Some(ProjectedNullableString::String(value)),
    }
}

/// Append one JSON boolean literal.
fn push_bool(output: &mut Vec<u8>, value: bool) {
    output.extend_from_slice(if value { b"true" } else { b"false" });
}

/// Append one number with `JSON.stringify` nonfinite handling.
fn push_json_number(output: &mut Vec<u8>, value: f64) -> Result<(), ScheduleProjectionError> {
    // JSON.stringify replaces nonfinite object values with null
    if !value.is_finite() {
        output.extend_from_slice(b"null");
        return Ok(());
    }
    let text = js_number_text::number_to_string(value)
        .map_err(|_| ScheduleProjectionError::NumberFormatting)?;
    output.extend_from_slice(text.as_str().as_bytes());
    Ok(())
}

/// Append one crossing object in the current TypeScript insertion order.
fn push_crossing(
    output: &mut Vec<u8>,
    crossing: &ProjectedScheduleCrossing<'_>,
) -> Result<(), ScheduleProjectionError> {
    output.extend_from_slice(br#"{"arrivalId":"#);
    push_json_string(output, crossing.arrival_id.as_ref());
    output.extend_from_slice(br#","departureDelta":"#);
    // required departure delta preserves explicit null
    match crossing.departure_delta {
        Some(value) => push_json_number(output, value)?,
        None => output.extend_from_slice(b"null"),
    }
    output.extend_from_slice(br#","departureId":"#);
    push_json_string(output, crossing.departure_id.as_ref());
    output.extend_from_slice(br#","departureTime":"#);
    push_json_number(output, crossing.departure_time)?;
    output.extend_from_slice(br#","driveUpCapacity":"#);
    push_json_number(output, crossing.drive_up_capacity)?;
    output.extend_from_slice(br#","hasDriveUp":"#);
    push_bool(output, crossing.has_drive_up);
    output.extend_from_slice(br#","hasReservations":"#);
    push_bool(output, crossing.has_reservations);
    output.extend_from_slice(br#","isCancelled":"#);
    push_bool(output, crossing.is_cancelled);
    output.extend_from_slice(br#","reservableCapacity":"#);
    push_json_number(output, crossing.reservable_capacity)?;
    output.extend_from_slice(br#","totalCapacity":"#);
    push_json_number(output, crossing.total_capacity)?;
    // report timestamps are admitted only when finite
    if let Some(updated_at) = crossing.capacity_report_updated_at {
        output.extend_from_slice(br#","capacityReportUpdatedAt":"#);
        push_json_number(output, updated_at)?;
    }
    // explicit null and string vessel IDs remain distinct from omission
    if let Some(vessel_id) = crossing.vessel_id {
        output.extend_from_slice(br#","vesselId":"#);
        push_nullable_string(output, vessel_id);
    }
    // explicit null and string vessel names remain distinct from omission
    if let Some(vessel_name) = crossing.vessel_name {
        output.extend_from_slice(br#","vesselName":"#);
        push_nullable_string(output, vessel_name);
    }
    output.push(b'}');
    Ok(())
}

/// Append one valid crossing estimate in current TypeScript insertion order.
fn push_estimate(
    output: &mut Vec<u8>,
    estimate: &ProjectedCrossingEstimate<'_>,
) -> Result<(), ScheduleProjectionError> {
    output.extend_from_slice(br#"{"driveUpCapacity":"#);
    push_json_number(output, estimate.drive_up_capacity)?;
    output.extend_from_slice(br#","reservableCapacity":"#);
    push_nullable_number(output, estimate.reservable_capacity)?;
    // confidence is the first optional estimate field
    if let Some(confidence) = estimate.confidence {
        output.extend_from_slice(br#","confidence":"#);
        push_json_string(output, forecast_confidence_name(confidence));
    }
    // an explicitly present empty factor list remains observable
    if let Some(factors) = &estimate.factors {
        output.extend_from_slice(br#","factors":["#);
        // retain current source factor order
        for (index, factor) in factors.iter().enumerate() {
            // delimit factors after the first item
            if index > 0 {
                output.push(b',');
            }
            output.extend_from_slice(br#"{"detail":"#);
            push_json_string(output, factor.detail);
            output.extend_from_slice(br#","impact":"#);
            push_json_string(output, forecast_factor_impact_name(factor.impact));
            output.extend_from_slice(br#","label":"#);
            push_json_string(output, factor.label);
            output.push(b'}');
        }
        output.push(b']');
    }
    // optional probability requires finite numeric evidence
    if let Some(probability) = estimate.full_probability {
        output.extend_from_slice(br#","fullProbability":"#);
        push_json_number(output, probability)?;
    }
    // preserve one exact typed fullness risk
    if let Some(risk) = estimate.full_risk {
        output.extend_from_slice(br#","fullRisk":"#);
        push_json_string(output, forecast_full_risk_name(risk));
    }
    // preserve one exact typed route class
    if let Some(route_class) = estimate.route_class {
        output.extend_from_slice(br#","routeClass":"#);
        push_json_string(output, forecast_route_class_name(route_class));
    }
    // optional sample size requires finite numeric evidence
    if let Some(sample_size) = estimate.sample_size {
        output.extend_from_slice(br#","sampleSize":"#);
        push_json_number(output, sample_size)?;
    }
    // preserve one exact typed forecast source
    if let Some(source) = estimate.source {
        output.extend_from_slice(br#","source":"#);
        push_json_string(output, forecast_source_name(source));
    }
    output.push(b'}');
    Ok(())
}

/// Append one tide projection in current TypeScript insertion order.
fn push_tide(
    output: &mut Vec<u8>,
    tide: &ProjectedSlotTide<'_>,
) -> Result<(), ScheduleProjectionError> {
    output.extend_from_slice(br#"{"stationId":"#);
    push_json_string(output, tide.station_id);
    output.extend_from_slice(br#","waterLevelM":"#);
    push_nullable_number(output, tide.water_level_m)?;
    // optional arrival station requires a string value
    if let Some(station_id) = tide.arrival_station_id {
        output.extend_from_slice(br#","arrivalStationId":"#);
        push_json_string(output, station_id);
    }
    // optional arrival level retains explicit null or a finite number
    if let Some(water_level) = tide.arrival_water_level_m {
        output.extend_from_slice(br#","arrivalWaterLevelM":"#);
        push_nullable_number(output, water_level)?;
    }
    // optional lowest level retains explicit null or a finite number
    if let Some(water_level) = tide.lowest_water_level_m {
        output.extend_from_slice(br#","lowestWaterLevelM":"#);
        push_nullable_number(output, water_level)?;
    }
    output.push(b'}');
    Ok(())
}

/// Append one weather projection in current TypeScript insertion order.
fn push_weather(
    output: &mut Vec<u8>,
    weather: ProjectedSlotWeather,
) -> Result<(), ScheduleProjectionError> {
    output.extend_from_slice(br#"{"cloudCoverPercent":"#);
    push_nullable_number(output, weather.cloud_cover_percent)?;
    output.extend_from_slice(br#","highTemperatureC":"#);
    push_nullable_number(output, weather.high_temperature_c)?;
    output.extend_from_slice(br#","precipitationMm":"#);
    push_nullable_number(output, weather.precipitation_mm)?;
    output.extend_from_slice(br#","temperatureC":"#);
    push_nullable_number(output, weather.temperature_c)?;
    output.extend_from_slice(br#","windGustKmh":"#);
    push_nullable_number(output, weather.wind_gust_kmh)?;
    output.extend_from_slice(br#","windSpeedKmh":"#);
    push_nullable_number(output, weather.wind_speed_kmh)?;
    output.push(b'}');
    Ok(())
}

/// Append one required null-or-number scalar.
fn push_nullable_number(
    output: &mut Vec<u8>,
    value: NullableNumber,
) -> Result<(), ScheduleProjectionError> {
    // explicit null remains distinct from numeric zero
    match value {
        NullableNumber::Null => output.extend_from_slice(b"null"),
        NullableNumber::Number(value) => push_json_number(output, value)?,
    }
    Ok(())
}

/// Name one exact forecast confidence value.
const fn forecast_confidence_name(value: ForecastConfidence) -> &'static str {
    match value {
        ForecastConfidence::Low => "low",
        ForecastConfidence::Medium => "medium",
        ForecastConfidence::High => "high",
    }
}

/// Name one exact forecast factor impact.
const fn forecast_factor_impact_name(value: ForecastFactorImpact) -> &'static str {
    match value {
        ForecastFactorImpact::Higher => "higher",
        ForecastFactorImpact::Lower => "lower",
        ForecastFactorImpact::Neutral => "neutral",
    }
}

/// Name one exact forecast fullness risk.
const fn forecast_full_risk_name(value: ForecastFullRisk) -> &'static str {
    match value {
        ForecastFullRisk::Low => "low",
        ForecastFullRisk::Unlikely => "unlikely",
        ForecastFullRisk::Likely => "likely",
        ForecastFullRisk::High => "high",
    }
}

/// Name one exact forecast route class.
const fn forecast_route_class_name(value: ForecastRouteClass) -> &'static str {
    match value {
        ForecastRouteClass::HighVariance => "high-variance",
        ForecastRouteClass::Reservation => "reservation",
        ForecastRouteClass::Standard => "standard",
    }
}

/// Name one exact forecast source.
const fn forecast_source_name(value: ForecastSource) -> &'static str {
    match value {
        ForecastSource::Blended => "blended",
        ForecastSource::Disruption => "disruption",
        ForecastSource::Historical => "historical",
        ForecastSource::Live => "live",
    }
}

/// Append one projected nullable string.
fn push_nullable_string(output: &mut Vec<u8>, value: ProjectedNullableString<'_>) {
    // preserve explicit null instead of treating it as a missing property
    match value {
        ProjectedNullableString::Null => output.extend_from_slice(b"null"),
        ProjectedNullableString::String(value) => push_json_string(output, value),
    }
}
