//! Exact capacity-receipt departure projection from the canonical schedule source.

use std::{cmp::Ordering, ptr};

use crate::contract::Vessel;

use super::{
    forecast_live_crossing::ForecastLiveCrossing,
    wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
    wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
};

const DELAY_RECOVERY_RATIO: f64 = 0.42;
const EARLY_DEPARTURE_TOLERANCE_SECONDS: f64 = 5.0 * 60.0;
const FULLNESS_RECOVERY_PENALTY: f64 = 0.08;
const FULLNESS_RECOVERY_THRESHOLD: f64 = 70.0;
const MAX_SPEED_RECOVERY_ADJUSTMENT: f64 = 2.0;
const REFERENCE_POWER_TO_WEIGHT: f64 = 2.4;
const REFERENCE_SAILING_MINUTES: f64 = 20.0;
const REVIEWED_FRACTIONAL_WSF_MIN_SECONDS: f64 = 1_000_000_000.0;
const SAILING_RECOVERY_WEIGHT: f64 = 0.01;
const SPEED_RECOVERY_WEIGHT: f64 = 1.5;
const TIME_CLIP_LIMIT_MILLIS: f64 = 8_640_000_000_000_000.0;

/// distinguish trusted authority failure from rejected source number domains.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfCapacityProjectedTimingError<E> {
    /// retain the trusted projection failure.
    Authority(E),
    /// reject the source's throwing duration domain.
    InvalidDelayMinutes,
    /// reject unreviewed default-zone fractional clipping.
    UnsupportedFractionalScheduledSeconds,
}

/// provide source clock observations and trusted Pacific service-date projection.
pub trait WsfCapacityProjectedTimingClock {
    type Error;
    type PacificServiceDate: PartialEq;

    /// observe local epoch seconds at the source call site.
    fn local_now_seconds(&mut self) -> f64;

    /// project one epoch instant to its 03:00-boundary Pacific service date.
    fn pacific_service_date(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error>;
}

/// project the source departure instant used by a capacity receipt.
pub fn wsf_capacity_projected_departure<C>(
    record: &WsfPublicScheduleRecord,
    slot: &WsfPublicScheduleSlot,
    clock: &mut C,
) -> Result<f64, WsfCapacityProjectedTimingError<C::Error>>
where
    C: WsfCapacityProjectedTimingClock,
{
    let delay_mins = wsf_projected_delay_minutes(record, slot, clock)
        .map_err(WsfCapacityProjectedTimingError::Authority)?;
    luxon_departure_seconds(slot.time, delay_mins)
}

/// Project the exact delay minutes selected by the canonical shared timing source.
pub fn wsf_projected_delay_minutes<C>(
    record: &WsfPublicScheduleRecord,
    slot: &WsfPublicScheduleSlot,
    clock: &mut C,
) -> Result<f64, C::Error>
where
    C: WsfCapacityProjectedTimingClock,
{
    let recorded_delay_mins = get_recorded_delay_mins(slot);
    let gps_delay_mins = get_gps_delay_mins(slot);
    let observed_vessel_delay_mins = get_observed_vessel_delay_mins(slot, clock);
    // passed slots use direct observations instead of recovery
    if slot.has_passed {
        Ok(observed_vessel_delay_mins
            .or(gps_delay_mins)
            .or(recorded_delay_mins)
            .unwrap_or(0.0))
    } else {
        get_projected_delay_mins(record, slot, clock)
    }
}

/// reproduce installed Luxon clip-add-divide behavior for reviewed WSF epochs.
fn luxon_departure_seconds<E>(
    scheduled_seconds: f64,
    delay_minutes: f64,
) -> Result<f64, WsfCapacityProjectedTimingError<E>> {
    let scheduled_millis = scheduled_seconds * 1_000.0;
    // invalid source DateTimes short-circuit before duration parsing
    if !scheduled_millis.is_finite() || scheduled_millis.abs() > TIME_CLIP_LIMIT_MILLIS {
        return Ok(f64::NAN);
    }
    // a valid source DateTime rejects a nonfinite duration
    if !delay_minutes.is_finite() {
        return Err(WsfCapacityProjectedTimingError::InvalidDelayMinutes);
    }
    // avoid claiming unreviewed default-zone clipping near the Unix epoch
    if scheduled_millis.fract() != 0.0 && scheduled_seconds < REVIEWED_FRACTIONAL_WSF_MIN_SECONDS {
        return Err(WsfCapacityProjectedTimingError::UnsupportedFractionalScheduledSeconds);
    }
    let clipped_millis = scheduled_millis.trunc();
    let projected_millis = clipped_millis + delay_minutes * 60_000.0;
    // an out-of-range result becomes an invalid Luxon DateTime
    if !projected_millis.is_finite() || projected_millis.abs() > TIME_CLIP_LIMIT_MILLIS {
        return Ok(f64::NAN);
    }
    Ok(projected_millis / 1_000.0)
}

/// read the complete vessel without completing a fallback shape.
fn cached_vessel(slot: &WsfPublicScheduleSlot) -> Option<&Vessel> {
    // preserve source field absence
    match &slot.vessel {
        WsfScheduleSlotVessel::Cached(vessel) => Some(vessel),
        WsfScheduleSlotVessel::Fallback { .. } => None,
    }
}

/// read identity from either canonical vessel representation.
fn vessel_id(slot: &WsfPublicScheduleSlot) -> &str {
    // preserve the represented identity
    match &slot.vessel {
        WsfScheduleSlotVessel::Cached(vessel) => &vessel.id,
        WsfScheduleSlotVessel::Fallback { id, .. } => id,
    }
}

/// read vehicle capacities from either canonical vessel representation.
fn vessel_capacities(slot: &WsfPublicScheduleSlot) -> (f64, f64) {
    // preserve the represented capacities
    match &slot.vessel {
        WsfScheduleSlotVessel::Cached(vessel) => {
            (vessel.vehicle_capacity, vessel.tall_vehicle_capacity)
        }
        WsfScheduleSlotVessel::Fallback {
            tall_vehicle_capacity,
            vehicle_capacity,
            ..
        } => (*vehicle_capacity, *tall_vehicle_capacity),
    }
}

/// reproduce the shared epsilon-adjusted integer rounding helper.
fn round(input: f64) -> f64 {
    javascript_math_round(input + f64::EPSILON)
}

/// reproduce JavaScript `Math.round` including negative zero and positive ties.
fn javascript_math_round(input: f64) -> f64 {
    // preserve exceptional and already integral values
    if !input.is_finite() || input == 0.0 || input.fract() == 0.0 {
        return input;
    }
    let lower = input.floor();
    let rounded = if input - lower < 0.5 {
        lower
    } else {
        lower + 1.0
    };
    // preserve JavaScript negative zero
    if rounded == 0.0 && input.is_sign_negative() {
        -0.0
    } else {
        rounded
    }
}

/// reproduce JavaScript `Math.max` NaN and signed-zero behavior.
fn javascript_math_max(left: f64, right: f64) -> f64 {
    // propagate any invalid number
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // select positive zero for equal zero operands
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    // select the ordered maximum
    if left > right { left } else { right }
}

/// reproduce JavaScript `Math.min` NaN and signed-zero behavior.
fn javascript_math_min(left: f64, right: f64) -> f64 {
    // propagate any invalid number
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // select negative zero for equal zero operands
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_negative() || right.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    // select the ordered minimum
    if left < right { left } else { right }
}

/// reproduce the shared constrain helper.
fn constrain(input: f64, minimum: f64, maximum: f64) -> f64 {
    javascript_math_min(javascript_math_max(input, minimum), maximum)
}

/// read the crossing-recorded delay.
fn get_recorded_delay_mins(slot: &WsfPublicScheduleSlot) -> Option<f64> {
    let departure_delta = slot.crossing.as_ref()?.departure_delta?;
    Some(round(departure_delta / 60.0))
}

/// read GPS delay only for its exact scheduled leg.
fn get_gps_delay_mins(slot: &WsfPublicScheduleSlot) -> Option<f64> {
    let gps_delay = cached_vessel(slot)?.gps_delay.as_ref()?;
    // reject a signal for another leg
    if gps_delay.signals.scheduled_departure_time != slot.time {
        return None;
    }
    Some(round(gps_delay.delay_seconds / 60.0))
}

/// compare one slot against the clock's current Pacific service date.
fn is_current_service_day_slot<C>(
    slot: &WsfPublicScheduleSlot,
    clock: &mut C,
) -> Result<bool, C::Error>
where
    C: WsfCapacityProjectedTimingClock,
{
    let slot_service_date = clock.pacific_service_date(slot.time)?;
    let observed_at = clock.local_now_seconds();
    let current_service_date = clock.pacific_service_date(observed_at)?;
    Ok(slot_service_date == current_service_date)
}

/// read live vessel delay after the source service-day gate.
fn get_vessel_delay_mins<C>(
    slot: &WsfPublicScheduleSlot,
    clock: &mut C,
) -> Result<Option<f64>, C::Error>
where
    C: WsfCapacityProjectedTimingClock,
{
    // reject a noncurrent service day before reading vessel fields
    if !is_current_service_day_slot(slot, clock)? {
        return Ok(None);
    }
    let departure_delta = cached_vessel(slot).and_then(|vessel| vessel.departure_delta);
    Ok(departure_delta.map(|value| round(value / 60.0)))
}

/// validate one observed departure against its exact sailing and clock sample.
fn is_valid_departure_observation(
    departed_time: Option<f64>,
    scheduled_time: f64,
    observed_at: f64,
) -> bool {
    let Some(departed_time) = departed_time else {
        return false;
    };
    departed_time.is_finite()
        && departed_time > 0.0
        && departed_time >= scheduled_time - EARLY_DEPARTURE_TOLERANCE_SECONDS
        && departed_time <= observed_at
}

/// read an observed departure for the exact live sailing.
fn get_observed_vessel_delay_mins<C>(slot: &WsfPublicScheduleSlot, clock: &mut C) -> Option<f64>
where
    C: WsfCapacityProjectedTimingClock,
{
    let vessel = cached_vessel(slot)?;
    // reject another scheduled leg before observing the clock
    if vessel.scheduled_departure_time != Some(slot.time) {
        return None;
    }
    let observed_at = clock.local_now_seconds();
    // reject an invalid dock observation
    if !is_valid_departure_observation(vessel.departed_time, slot.time, observed_at) {
        return None;
    }
    Some(round(
        (vessel.departed_time.expect("validated departure") - slot.time) / 60.0,
    ))
}

/// select the active delay with authoritative GPS precedence.
fn get_active_delay_mins<C>(slot: &WsfPublicScheduleSlot, clock: &mut C) -> Result<f64, C::Error>
where
    C: WsfCapacityProjectedTimingClock,
{
    // use even a negative or invalid matching GPS observation
    if let Some(gps_delay_mins) = get_gps_delay_mins(slot) {
        return Ok(javascript_math_max(gps_delay_mins, 0.0));
    }
    let recorded_delay_mins = get_recorded_delay_mins(slot).unwrap_or(0.0);
    let vessel_delay_mins = get_vessel_delay_mins(slot, clock)?.unwrap_or(0.0);
    Ok(javascript_math_max(
        javascript_math_max(recorded_delay_mins, vessel_delay_mins),
        0.0,
    ))
}

/// calculate fullness only for usable numeric capacity.
fn get_fullness_percent(total_capacity: f64, spaces_left: f64) -> Option<f64> {
    // reject unusable capacity values
    if !total_capacity.is_finite() || total_capacity <= 0.0 || !spaces_left.is_finite() {
        return None;
    }
    Some(((total_capacity - spaces_left) / total_capacity) * 100.0)
}

/// select actual, forecast, or live fullness in source order.
fn get_slot_fullness(slot: &WsfPublicScheduleSlot) -> Option<f64> {
    // prefer actual fullness for a passed slot
    if let Some(crossing) = slot.crossing.as_ref().filter(|_| slot.has_passed) {
        return get_live_crossing_fullness(crossing);
    }
    // use forecast capacity for a future slot
    if let Some(estimate) = slot.estimate.as_ref().filter(|_| !slot.has_passed) {
        let (vehicle_capacity, tall_vehicle_capacity) = vessel_capacities(slot);
        let total_capacity = vehicle_capacity - tall_vehicle_capacity;
        let spaces_left = match slot.estimate_capacity {
            Some(capacity) => {
                capacity.drive_up.as_js_number() + capacity.reservable.non_null().unwrap_or(0.0)
            }
            None => estimate.drive_up_capacity + estimate.reservable_capacity.unwrap_or(0.0),
        };
        return get_fullness_percent(total_capacity, spaces_left);
    }
    // fall back to a live crossing
    if let Some(crossing) = &slot.crossing {
        return get_live_crossing_fullness(crossing);
    }
    None
}

/// Apply JavaScript arithmetic only at the live fullness use site.
fn get_live_crossing_fullness(crossing: &ForecastLiveCrossing) -> Option<f64> {
    let spaces_left =
        crossing.drive_up_capacity.as_js_number() + crossing.reservable_capacity.as_js_number();
    get_fullness_percent(crossing.total_capacity.non_null()?, spaces_left)
}

/// find a matching GPS leg before the first future sailing.
fn get_current_delay_slot<'a>(
    sorted_slots: &[&'a WsfPublicScheduleSlot],
) -> Option<&'a WsfPublicScheduleSlot> {
    // search every scoped slot for GPS authority
    if let Some(gps_slot) = sorted_slots
        .iter()
        .copied()
        .find(|schedule_slot| get_gps_delay_mins(schedule_slot).is_some())
    {
        return Some(gps_slot);
    }
    // select the first unpassed sailing
    sorted_slots
        .iter()
        .copied()
        .find(|schedule_slot| !schedule_slot.has_passed)
}

/// subtract one sailing's predicted recovery.
fn get_recovered_delay_mins(delay_mins: f64, slot: &WsfPublicScheduleSlot) -> f64 {
    let recovery_mins = get_delay_recovery_mins(delay_mins, slot);
    javascript_math_max(0.0, delay_mins - recovery_mins)
}

/// identify JavaScript-falsy numeric capability values.
fn is_falsy_number(value: f64) -> bool {
    value == 0.0 || value.is_nan()
}

/// calculate scheduled sailing minutes with the source fallback.
fn get_scheduled_sailing_mins(slot: &WsfPublicScheduleSlot) -> f64 {
    let Some(arrival_time) = slot.arrival_time else {
        return REFERENCE_SAILING_MINUTES;
    };
    // treat zero and invalid arrival values as absent
    if is_falsy_number(arrival_time) {
        return REFERENCE_SAILING_MINUTES;
    }
    javascript_math_max(0.0, (arrival_time - slot.time) / 60.0)
}

/// calculate recovery from complete vessel performance fields only.
fn get_speed_recovery_mins(slot: &WsfPublicScheduleSlot) -> f64 {
    let Some(vessel) = cached_vessel(slot) else {
        return 0.0;
    };
    // treat zero and invalid capability values as absent
    if is_falsy_number(vessel.horsepower) || is_falsy_number(vessel.weight) {
        return 0.0;
    }
    let power_to_weight = vessel.horsepower / vessel.weight;
    constrain(
        (power_to_weight - REFERENCE_POWER_TO_WEIGHT) * SPEED_RECOVERY_WEIGHT,
        -MAX_SPEED_RECOVERY_ADJUSTMENT,
        MAX_SPEED_RECOVERY_ADJUSTMENT,
    )
}

/// calculate the fullness recovery penalty.
fn get_fullness_recovery_penalty_mins(slot: &WsfPublicScheduleSlot) -> f64 {
    let Some(fullness) = get_slot_fullness(slot) else {
        return 0.0;
    };
    javascript_math_max(
        0.0,
        (fullness - FULLNESS_RECOVERY_THRESHOLD) * FULLNESS_RECOVERY_PENALTY,
    )
}

/// calculate one sailing's source recovery prediction.
fn get_delay_recovery_mins(delay_mins: f64, slot: &WsfPublicScheduleSlot) -> f64 {
    // preserve nonpositive delays without further reads
    if delay_mins <= 0.0 {
        return 0.0;
    }
    let sailing_recovery =
        (get_scheduled_sailing_mins(slot) - REFERENCE_SAILING_MINUTES) * SAILING_RECOVERY_WEIGHT;
    let raw_recovery =
        delay_mins * DELAY_RECOVERY_RATIO + sailing_recovery + get_speed_recovery_mins(slot)
            - get_fullness_recovery_penalty_mins(slot);
    round(constrain(raw_recovery, 0.0, delay_mins))
}

/// compare slot times like the source numeric sort callback.
fn compare_slot_times(left: &&WsfPublicScheduleSlot, right: &&WsfPublicScheduleSlot) -> Ordering {
    let difference = left.time - right.time;
    // place a strictly earlier slot first
    if difference < 0.0 {
        return Ordering::Less;
    }
    // place a strictly later slot last
    if difference > 0.0 {
        return Ordering::Greater;
    }
    Ordering::Equal
}

/// retain only slots for the target's represented vessel identity.
fn get_vessel_scoped_slots<'a>(
    record: &'a WsfPublicScheduleRecord,
    slot: &'a WsfPublicScheduleSlot,
) -> Vec<&'a WsfPublicScheduleSlot> {
    let target_vessel_id = vessel_id(slot);
    // preserve the source singleton for a falsy identity
    if target_vessel_id.is_empty() {
        return vec![slot];
    }
    record
        .slots
        .iter()
        .filter(|schedule_slot| vessel_id(schedule_slot) == target_vessel_id)
        .collect()
}

/// compare source slot allocation identity.
fn same_slot(left: &WsfPublicScheduleSlot, right: &WsfPublicScheduleSlot) -> bool {
    ptr::eq(left, right)
}

/// identify the source's exact docked-state recovery guard.
fn is_at_dock_not_false(slot: &WsfPublicScheduleSlot) -> bool {
    cached_vessel(slot).is_none_or(|vessel| vessel.is_at_dock != Some(false))
}

/// project delay through same-vessel sailings in source order.
fn get_projected_delay_mins<C>(
    record: &WsfPublicScheduleRecord,
    slot: &WsfPublicScheduleSlot,
    clock: &mut C,
) -> Result<f64, C::Error>
where
    C: WsfCapacityProjectedTimingClock,
{
    let mut sorted_slots = get_vessel_scoped_slots(record, slot);
    sorted_slots.sort_by(compare_slot_times);
    let current_delay_slot = get_current_delay_slot(&sorted_slots);
    let current_delay_mins = match current_delay_slot {
        Some(current) => get_active_delay_mins(current, clock)?,
        None => 0.0,
    };
    let mut projected_delay_mins = javascript_math_max(0.0, current_delay_mins);

    // recover through the scoped schedule sequence
    for schedule_slot in sorted_slots {
        // return only at the exact target allocation
        if same_slot(schedule_slot, slot) {
            return Ok(if current_delay_slot.is_some() {
                projected_delay_mins
            } else {
                0.0
            });
        }
        // apply the active-leg recovery guard
        if current_delay_slot.is_some_and(|current| same_slot(schedule_slot, current)) {
            // observe departure only after an explicit undocked state
            if is_at_dock_not_false(schedule_slot)
                || get_observed_vessel_delay_mins(schedule_slot, clock).is_none()
            {
                projected_delay_mins =
                    get_recovered_delay_mins(projected_delay_mins, schedule_slot);
            }
        } else if current_delay_slot.is_some_and(|current| schedule_slot.time > current.time) {
            // recover after each later sailing
            projected_delay_mins = get_recovered_delay_mins(projected_delay_mins, schedule_slot);
        }
    }
    Ok(0.0)
}

#[cfg(test)]
#[path = "wsf_capacity_projected_timing_tests.rs"]
mod tests;
