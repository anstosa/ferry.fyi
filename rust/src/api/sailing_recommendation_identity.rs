//! Material sailing recommendation identity and protocol response projection.

use std::string::FromUtf8Error;

use crate::{
    jobs::{
        forecast_live_crossing::LiveCrossingValue,
        forecast_pacific_calendar::{ForecastPacificCalendar, ForecastPacificCalendarError},
        wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
        wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
    },
    ssr::snapshot_scalars::{js_number_text, push_json_string},
};

use super::sailing_recommendations::generated_request::{
    FillTimingCapacity, RecommendationFailureReason, RecommendationOutcome,
    RecommendationOutcomeResult, SailingRecommendationResponse,
    SailingRecommendationResponseAttribution, SailingRecommendationResponseSource, TravelMode,
};

/// Separate unsupported scalar values from impossible UTF-8 assembly failures.
#[derive(Debug)]
pub enum SailingRecommendationRevisionError {
    Number(js_number_text::Error),
    Utf8(FromUtf8Error),
}

/// Return the reviewed Pacific ferry service date used by the TypeScript source.
pub fn recommendation_service_date(
    epoch_seconds: f64,
) -> Result<String, ForecastPacificCalendarError> {
    Ok(ForecastPacificCalendar::project_service_date(epoch_seconds)?.unwrap_or_default())
}

/// Preserve the exact pre-forecast material schedule fingerprint.
pub fn legacy_sailing_recommendation_revision(
    schedule: &WsfPublicScheduleRecord,
) -> Result<String, SailingRecommendationRevisionError> {
    serialize_sailing_recommendation_revision(schedule, false)
}

/// Compare every current material public schedule input, including forecast risk.
pub fn sailing_recommendation_revision(
    schedule: &WsfPublicScheduleRecord,
) -> Result<String, SailingRecommendationRevisionError> {
    serialize_sailing_recommendation_revision(schedule, true)
}

/// Preserve the freshest finite positive public capacity receipt.
pub fn capacity_watermark(schedule: &WsfPublicScheduleRecord) -> Option<f64> {
    let mut watermark = 0.0;
    // scan each slot exactly once without changing provider ordering
    for slot in &schedule.slots {
        let value = slot
            .crossing
            .as_ref()
            .and_then(|crossing| crossing.capacity_report_updated_at.flatten())
            .unwrap_or(0.0);
        // match `filter(Number.isFinite)` before `Math.max`
        if value.is_finite() {
            watermark = javascript_max(watermark, value);
        }
    }
    (watermark > 0.0).then_some(watermark)
}

/// Construct one sanitized unavailable response with no retained rider input.
pub fn unavailable_recommendation(
    mode: TravelMode,
    reason: RecommendationFailureReason,
    as_of: f64,
) -> SailingRecommendationResponse {
    SailingRecommendationResponse {
        arrival_at: None,
        attribution: SailingRecommendationResponseAttribution::GoogleMaps,
        buffer_outcome_bands: Vec::new(),
        capacity_watermark: None,
        duration_seconds: None,
        mode,
        outcome: RecommendationOutcome {
            reason: Some(reason),
            result: if reason == RecommendationFailureReason::ScheduleUnavailable {
                RecommendationOutcomeResult::ScheduleUnavailable
            } else {
                RecommendationOutcomeResult::RoutingUnavailable
            },
            sailing: None,
            skipped: Vec::new(),
        },
        partial_match: false,
        recommendation_as_of: as_of,
        revision: None,
        route_requested_at: as_of,
        source: SailingRecommendationResponseSource::GoogleRoutes,
        sailing_assessments: Some(Vec::new()),
        static_duration_seconds: Some(None),
        traffic_aware: None,
        traffic_delay_seconds: Some(None),
        traffic_level: Some(None),
        travel_uncertainty: Some(None),
        valid_until: as_of,
        warnings: Vec::new(),
    }
}

/// Remove only the nested v2 response extensions from an owned response.
pub fn into_legacy_sailing_recommendation_response(
    mut response: SailingRecommendationResponse,
) -> SailingRecommendationResponse {
    // project every compressed outcome independently
    for band in &mut response.buffer_outcome_bands {
        remove_outcome_projection(&mut band.outcome);
    }
    remove_outcome_projection(&mut response.outcome);
    // omit forecast chance and capacity projection from every assessment
    if let Some(assessments) = &mut response.sailing_assessments {
        for assessment in assessments {
            remove_capacity_projection(assessment.capacity.as_mut());
            assessment.chance.forecast_full_probability = None;
        }
    }
    response
}

/// Serialize one versioned schedule fingerprint with ECMAScript scalar behavior.
fn serialize_sailing_recommendation_revision(
    schedule: &WsfPublicScheduleRecord,
    include_forecast: bool,
) -> Result<String, SailingRecommendationRevisionError> {
    let mut output = Vec::new();
    output.extend_from_slice(b"[");
    push_json_string(&mut output, &schedule.key);
    output.extend_from_slice(b",[");
    // retain public slot order as part of the material fingerprint
    for (index, slot) in schedule.slots.iter().enumerate() {
        // separate adjacent slot arrays without a trailing comma
        if index > 0 {
            output.push(b',');
        }
        append_revision_slot(&mut output, slot, include_forecast)?;
    }
    output.extend_from_slice(b"]]");
    String::from_utf8(output).map_err(SailingRecommendationRevisionError::Utf8)
}

/// Append every material field in the exact TypeScript array order.
fn append_revision_slot(
    output: &mut Vec<u8>,
    slot: &WsfPublicScheduleSlot,
    include_forecast: bool,
) -> Result<(), SailingRecommendationRevisionError> {
    output.push(b'[');
    append_number(output, slot.time)?;
    append_nullable_number_field(output, slot.arrival_time)?;
    append_boolean_field(output, slot.has_passed);
    append_boolean_field(output, slot.allows_passengers);
    append_boolean_field(output, slot.allows_vehicles);
    append_boolean_field(
        output,
        slot.crossing
            .as_ref()
            .is_some_and(|crossing| crossing.is_cancelled.is_truthy()),
    );
    append_nullable_string_field(
        output,
        slot.cancellation_reason.map(|reason| reason.as_str()),
    );
    append_nullable_number_field(
        output,
        slot.crossing
            .as_ref()
            .and_then(|crossing| crossing.departure_delta),
    )?;
    append_nullable_number_field(
        output,
        slot.crossing
            .as_ref()
            .and_then(|crossing| crossing.capacity_report_updated_at.flatten()),
    )?;
    append_nullable_number_field(
        output,
        slot.crossing
            .as_ref()
            .and_then(|crossing| nullish_number(crossing.drive_up_capacity)),
    )?;
    append_nullable_number_field(
        output,
        slot.crossing
            .as_ref()
            .and_then(|crossing| nullish_number(crossing.reservable_capacity)),
    )?;
    append_nullable_number_field(
        output,
        slot.crossing
            .as_ref()
            .and_then(|crossing| nullish_number(crossing.total_capacity)),
    )?;
    append_nullable_number_field(
        output,
        slot.estimate
            .as_ref()
            .map(|estimate| estimate.drive_up_capacity),
    )?;
    append_nullable_number_field(
        output,
        slot.estimate
            .as_ref()
            .and_then(|estimate| estimate.reservable_capacity),
    )?;
    // v2 identity includes the forecast probability extension
    if include_forecast {
        append_nullable_number_field(
            output,
            slot.estimate
                .as_ref()
                .and_then(|estimate| estimate.full_probability),
        )?;
    }
    append_string_field(output, vessel_id(slot));
    append_string_field(output, vessel_name(slot));
    let fields = vessel_revision_numbers(slot);
    append_nullable_number_field(output, fields.horsepower)?;
    append_nullable_number_field(output, fields.weight)?;
    append_nullable_number_field(output, fields.vehicle_capacity)?;
    append_nullable_number_field(output, fields.tall_vehicle_capacity)?;
    append_nullable_boolean_field(output, fields.is_at_dock);
    append_nullable_number_field(output, fields.departed_time)?;
    append_nullable_number_field(output, fields.scheduled_departure_time)?;
    append_nullable_number_field(output, fields.departure_delta)?;
    append_nullable_number_field(output, fields.gps_delay_seconds)?;
    append_nullable_number_field(output, fields.gps_scheduled_departure_time)?;
    output.push(b']');
    Ok(())
}

/// Borrow the nullable cached-vessel fields used by revision identity.
struct VesselRevisionNumbers {
    horsepower: Option<f64>,
    weight: Option<f64>,
    vehicle_capacity: Option<f64>,
    tall_vehicle_capacity: Option<f64>,
    is_at_dock: Option<bool>,
    departed_time: Option<f64>,
    scheduled_departure_time: Option<f64>,
    departure_delta: Option<f64>,
    gps_delay_seconds: Option<f64>,
    gps_scheduled_departure_time: Option<f64>,
}

/// Project cached and fallback vessels through the same optional field order.
fn vessel_revision_numbers(slot: &WsfPublicScheduleSlot) -> VesselRevisionNumbers {
    match &slot.vessel {
        WsfScheduleSlotVessel::Cached(vessel) => VesselRevisionNumbers {
            horsepower: Some(vessel.horsepower),
            weight: Some(vessel.weight),
            vehicle_capacity: Some(vessel.vehicle_capacity),
            tall_vehicle_capacity: Some(vessel.tall_vehicle_capacity),
            is_at_dock: vessel.is_at_dock,
            departed_time: vessel.departed_time,
            scheduled_departure_time: vessel.scheduled_departure_time,
            departure_delta: vessel.departure_delta,
            gps_delay_seconds: vessel.gps_delay.as_ref().map(|delay| delay.delay_seconds),
            gps_scheduled_departure_time: vessel
                .gps_delay
                .as_ref()
                .map(|delay| delay.signals.scheduled_departure_time),
        },
        WsfScheduleSlotVessel::Fallback {
            tall_vehicle_capacity,
            vehicle_capacity,
            ..
        } => VesselRevisionNumbers {
            horsepower: None,
            weight: None,
            vehicle_capacity: Some(*vehicle_capacity),
            tall_vehicle_capacity: Some(*tall_vehicle_capacity),
            is_at_dock: None,
            departed_time: None,
            scheduled_departure_time: None,
            departure_delta: None,
            gps_delay_seconds: None,
            gps_scheduled_departure_time: None,
        },
    }
}

/// Collapse source missing and explicit null like JavaScript nullish coalescing.
fn nullish_number(value: LiveCrossingValue<f64>) -> Option<f64> {
    match value {
        LiveCrossingValue::Value(value) => Some(value),
        LiveCrossingValue::Missing | LiveCrossingValue::Null => None,
    }
}

/// Append one JSON array number, converting nonfinite values to null.
fn append_number(
    output: &mut Vec<u8>,
    value: f64,
) -> Result<(), SailingRecommendationRevisionError> {
    // JSON.stringify converts every nonfinite array number to null
    if !value.is_finite() {
        output.extend_from_slice(b"null");
        return Ok(());
    }
    let rendered = js_number_text::number_to_string(value)
        .map_err(SailingRecommendationRevisionError::Number)?;
    output.extend_from_slice(rendered.as_str().as_bytes());
    Ok(())
}

/// Append one comma-prefixed nullable JSON number.
fn append_nullable_number_field(
    output: &mut Vec<u8>,
    value: Option<f64>,
) -> Result<(), SailingRecommendationRevisionError> {
    output.push(b',');
    // preserve null for absent source fields
    if let Some(value) = value {
        append_number(output, value)
    } else {
        output.extend_from_slice(b"null");
        Ok(())
    }
}

/// Append one comma-prefixed JSON boolean.
fn append_boolean_field(output: &mut Vec<u8>, value: bool) {
    output.push(b',');
    output.extend_from_slice(if value { b"true" } else { b"false" });
}

/// Append one comma-prefixed nullable JSON boolean.
fn append_nullable_boolean_field(output: &mut Vec<u8>, value: Option<bool>) {
    output.push(b',');
    match value {
        Some(true) => output.extend_from_slice(b"true"),
        Some(false) => output.extend_from_slice(b"false"),
        None => output.extend_from_slice(b"null"),
    }
}

/// Append one comma-prefixed JSON string.
fn append_string_field(output: &mut Vec<u8>, value: &str) {
    output.push(b',');
    push_json_string(output, value);
}

/// Append one comma-prefixed nullable JSON string.
fn append_nullable_string_field(output: &mut Vec<u8>, value: Option<&str>) {
    output.push(b',');
    // preserve null for absent source fields
    if let Some(value) = value {
        push_json_string(output, value);
    } else {
        output.extend_from_slice(b"null");
    }
}

/// Remove one capacity's optional v2 projection.
fn remove_capacity_projection(capacity: Option<&mut FillTimingCapacity>) {
    // preserve null capacity values and otherwise omit only the projection field
    if let Some(capacity) = capacity {
        capacity.projection = None;
    }
}

/// Remove the nested capacity extension from one selected outcome.
fn remove_outcome_projection(outcome: &mut RecommendationOutcome) {
    // preserve a null sailing while projecting present capacity
    if let Some(sailing) = &mut outcome.sailing {
        remove_capacity_projection(sailing.capacity.as_mut());
    }
}

/// Reproduce two-argument JavaScript Math.max including signed zero.
fn javascript_max(left: f64, right: f64) -> f64 {
    // return positive zero when either equal zero operand is positive
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    if left > right { left } else { right }
}

/// Return the exact vessel identifier from either actual schedule representation.
fn vessel_id(slot: &WsfPublicScheduleSlot) -> &str {
    match &slot.vessel {
        WsfScheduleSlotVessel::Cached(vessel) => &vessel.id,
        WsfScheduleSlotVessel::Fallback { id, .. } => id,
    }
}

/// Return the exact vessel name from either actual schedule representation.
fn vessel_name(slot: &WsfPublicScheduleSlot) -> &str {
    match &slot.vessel {
        WsfScheduleSlotVessel::Cached(vessel) => &vessel.name,
        WsfScheduleSlotVessel::Fallback { name, .. } => name,
    }
}

#[cfg(test)]
#[path = "sailing_recommendation_identity_tests.rs"]
mod tests;
