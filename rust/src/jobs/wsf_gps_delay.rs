//! WSF vessel departure rollover and GPS delay projection.

use crate::contract::{
    GpsDelayConfidence, GpsDelayDetails, GpsDelayDetailsSource, GpsDelaySignals, MapPoint,
};
use js_number_text::AsciiNumber;

const EARTH_LATITUDE_MILES: f64 = 69.0;
const MIN_ROUTE_MILES: f64 = 0.1;
const LOW_CONFIDENCE_DISTANCE_MILES: f64 = 1.0;
const MAX_SCHEDULE_MATCH_SECONDS: f64 = 2.0 * 60.0 * 60.0;
const MAX_DOCK_DISTANCE_MILES: f64 = 0.5;
pub const EARLY_DEPARTURE_TOLERANCE_SECONDS: f64 = 5.0 * 60.0;

/// Preserve the source's number-or-string terminal identity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GpsDelayTerminalId<'a> {
    Number(f64),
    String(&'a str),
}

/// Carry only schedule-slot fields read by GPS reconciliation.
#[derive(Clone, Debug, PartialEq)]
pub struct GpsDelayScheduleSlot {
    pub arrival_time: Option<f64>,
    pub departure_delta: Option<f64>,
    pub time: f64,
    pub vessel_id: Option<String>,
}

/// Carry one directed cached schedule in source order.
#[derive(Clone, Debug, PartialEq)]
pub struct GpsDelaySchedule {
    pub mate_id: String,
    pub slots: Vec<GpsDelayScheduleSlot>,
    pub terminal_id: String,
}

/// Carry one terminal location used by rollover and leg matching.
#[derive(Clone, Debug, PartialEq)]
pub struct GpsDelayTerminal {
    pub id: String,
    pub location: MapPoint,
}

/// Borrow the complete context used to resolve an overdue departure.
#[derive(Clone, Copy, Debug)]
pub struct ResolveVesselDepartureInput<'a> {
    pub arrival_terminal_id: Option<GpsDelayTerminalId<'a>>,
    pub departed_time: Option<f64>,
    pub departure_terminal_id: Option<GpsDelayTerminalId<'a>>,
    pub is_at_dock: Option<bool>,
    pub now: Option<f64>,
    pub scheduled_departure_time: Option<f64>,
    pub schedules: &'a [GpsDelaySchedule],
    pub terminals: &'a [GpsDelayTerminal],
    pub vessel_id: &'a str,
    pub vessel_location: Option<&'a MapPoint>,
}

/// Borrow the route context used to find one active GPS leg.
#[derive(Clone, Copy, Debug)]
pub struct FindGpsDelayLegInput<'a> {
    pub arrival_terminal_id: Option<GpsDelayTerminalId<'a>>,
    pub departure_terminal_id: Option<GpsDelayTerminalId<'a>>,
    pub scheduled_departure_time: Option<f64>,
    pub schedules: &'a [GpsDelaySchedule],
    pub terminals: &'a [GpsDelayTerminal],
    pub vessel_id: &'a str,
}

/// Own the terminal coordinates and schedule times for one matched leg.
#[derive(Clone, Debug, PartialEq)]
pub struct GpsDelayLeg {
    pub arrival_location: MapPoint,
    pub departure_location: MapPoint,
    pub scheduled_arrival_time: f64,
    pub scheduled_departure_time: f64,
}

/// Borrow every source value consumed by the GPS calculation.
#[derive(Clone, Copy, Debug)]
pub struct GpsDelayInput<'a> {
    pub arrival_location: Option<&'a MapPoint>,
    pub departure_location: Option<&'a MapPoint>,
    pub dock_delay_seconds: Option<f64>,
    pub eta_delay_seconds: Option<f64>,
    pub now: f64,
    pub scheduled_arrival_time: f64,
    pub scheduled_departure_time: f64,
    pub vessel_location: Option<&'a MapPoint>,
}

/// Borrow one matched leg beside its current observation signals.
#[derive(Clone, Copy, Debug)]
pub struct GpsDelayForLegInput<'a> {
    pub dock_delay_seconds: Option<f64>,
    pub eta_delay_seconds: Option<f64>,
    pub leg: &'a GpsDelayLeg,
    pub now: f64,
    pub vessel_location: Option<&'a MapPoint>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ProjectedProgress {
    distance_from_route: f64,
    progress: f64,
}

enum TerminalIdText<'a> {
    Borrowed(&'a str),
    Number(AsciiNumber),
}

impl TerminalIdText<'_> {
    /// Borrow the exact JavaScript terminal-ID spelling.
    fn as_str(&self) -> &str {
        match self {
            Self::Borrowed(value) => value,
            Self::Number(value) => value.as_str(),
        }
    }
}

impl<'a> GpsDelayTerminalId<'a> {
    /// Preserve JavaScript truthiness before normalizing the terminal ID.
    fn is_truthy(self) -> bool {
        match self {
            Self::Number(value) => value != 0.0 && !value.is_nan(),
            Self::String(value) => !value.is_empty(),
        }
    }

    /// Produce JavaScript `String` text without heap allocation for numbers.
    fn text(self) -> Option<TerminalIdText<'a>> {
        match self {
            Self::Number(value) => js_number_text::number_to_string(value)
                .ok()
                .map(TerminalIdText::Number),
            Self::String(value) => Some(TerminalIdText::Borrowed(value)),
        }
    }
}

/// Resolve a WSF timestamp rolled forward from an overdue vessel sailing.
pub fn resolve_vessel_departure_time(input: ResolveVesselDepartureInput<'_>) -> Option<f64> {
    let actual_departure_time = input.departed_time.unwrap_or(f64::NAN);
    let reported_departure_time = input.scheduled_departure_time.unwrap_or(f64::NAN);
    let observation_time = input.now.unwrap_or(f64::NAN);
    // missing route identity keeps the reported provider time
    let Some(arrival_terminal_id) = input.arrival_terminal_id else {
        return input.scheduled_departure_time;
    };
    let Some(departure_terminal_id) = input.departure_terminal_id else {
        return input.scheduled_departure_time;
    };
    // require a route and a valid reported sailing
    if !reported_departure_time.is_finite()
        || !arrival_terminal_id.is_truthy()
        || !departure_terminal_id.is_truthy()
    {
        return input.scheduled_departure_time;
    }
    // require a materially early dock event when underway
    if input.is_at_dock == Some(false)
        && (!actual_departure_time.is_finite()
            || actual_departure_time >= reported_departure_time - EARLY_DEPARTURE_TOLERANCE_SECONDS)
    {
        return input.scheduled_departure_time;
    }
    // require a vessel still waiting at its departure terminal
    if input.is_at_dock == Some(true) {
        let departure_location = find_terminal_location(input.terminals, departure_terminal_id);
        let dock_distance = match (departure_location, input.vessel_location) {
            (Some(departure_location), Some(vessel_location)) => {
                dock_distance_miles(departure_location, vessel_location)
            }
            _ => f64::NAN,
        };
        // reject stale or off-terminal dock status
        if !observation_time.is_finite()
            || !dock_distance.is_finite()
            || dock_distance > MAX_DOCK_DISTANCE_MILES
        {
            return input.scheduled_departure_time;
        }
    } else if input.is_at_dock != Some(false) {
        // unknown dock state cannot establish the current sailing
        return input.scheduled_departure_time;
    }
    // formatter refusal cannot create a different sailing identity
    let Some(departure_id) = departure_terminal_id.text() else {
        return input.scheduled_departure_time;
    };
    let Some(arrival_id) = arrival_terminal_id.text() else {
        return input.scheduled_departure_time;
    };
    let mut reported_slot_exists = false;
    let mut latest_prior_slot = None;
    // scan matching schedules without materializing or sorting their slots
    for schedule in input.schedules {
        // preserve the reported directed route
        if schedule.terminal_id != departure_id.as_str() || schedule.mate_id != arrival_id.as_str()
        {
            continue;
        }
        // retain the first latest eligible prior slot across duplicate schedules
        for slot in &schedule.slots {
            // match WSF's exact reported next slot before considering rollover
            if slot.time == reported_departure_time {
                reported_slot_exists = true;
            }
            // require a matching vessel and plausible earlier departure
            if slot.vessel_id.as_deref() != Some(input.vessel_id)
                || !is_prior_slot_eligible(
                    slot,
                    input.is_at_dock == Some(true),
                    actual_departure_time,
                    observation_time,
                    reported_departure_time,
                )
            {
                continue;
            }
            // stable descending time order keeps the first exact tie
            if latest_prior_slot.is_none_or(|time| slot.time > time) {
                latest_prior_slot = Some(slot.time);
            }
        }
    }
    // require WSF's reported next slot to exist locally
    if !reported_slot_exists {
        return input.scheduled_departure_time;
    }
    latest_prior_slot.or(input.scheduled_departure_time)
}

/// Find the active scheduled leg for one reported vessel route.
pub fn find_gps_delay_leg(input: FindGpsDelayLegInput<'_>) -> Option<GpsDelayLeg> {
    let arrival_terminal_id = input.arrival_terminal_id?;
    let departure_terminal_id = input.departure_terminal_id?;
    let scheduled_departure_time = input.scheduled_departure_time?;
    // preserve the source's numeric and terminal-ID truthiness guard
    if !arrival_terminal_id.is_truthy()
        || !departure_terminal_id.is_truthy()
        || !number_is_truthy(scheduled_departure_time)
    {
        return None;
    }
    let departure_location = find_terminal_location(input.terminals, departure_terminal_id)?;
    let arrival_location = find_terminal_location(input.terminals, arrival_terminal_id)?;
    let departure_id = departure_terminal_id.text()?;
    let arrival_id = arrival_terminal_id.text()?;
    let mut closest_slot: Option<(&GpsDelayScheduleSlot, f64)> = None;
    // scan route schedules and slots in their original stable order
    for schedule in input.schedules {
        // ignore schedules for the reverse or another route
        if schedule.terminal_id != departure_id.as_str() || schedule.mate_id != arrival_id.as_str()
        {
            continue;
        }
        // choose the first slot at each minimum distance
        for slot in &schedule.slots {
            let arrival_is_truthy = slot.arrival_time.is_some_and(number_is_truthy);
            // exact live departures take precedence over stale vessel assignments
            if (slot.time != scheduled_departure_time
                && slot.vessel_id.as_deref() != Some(input.vessel_id))
                || !arrival_is_truthy
            {
                continue;
            }
            let distance = time_distance(scheduled_departure_time, slot);
            // source sorting moves only a strictly closer finite candidate forward
            if closest_slot.is_none_or(|(_, current_distance)| distance - current_distance < 0.0) {
                closest_slot = Some((slot, distance));
            }
        }
    }
    let (slot, distance) = closest_slot?;
    // reject a closest slot beyond the two-hour source window
    if distance > MAX_SCHEDULE_MATCH_SECONDS {
        return None;
    }
    Some(GpsDelayLeg {
        arrival_location: arrival_location.clone(),
        departure_location: departure_location.clone(),
        scheduled_arrival_time: slot.arrival_time?,
        scheduled_departure_time: slot.time,
    })
}

/// Calculate GPS delay details for one previously matched active leg.
pub fn calculate_gps_delay_for_leg(input: GpsDelayForLegInput<'_>) -> Option<GpsDelayDetails> {
    calculate_gps_delay(GpsDelayInput {
        arrival_location: Some(&input.leg.arrival_location),
        departure_location: Some(&input.leg.departure_location),
        dock_delay_seconds: input.dock_delay_seconds,
        eta_delay_seconds: input.eta_delay_seconds,
        now: input.now,
        scheduled_arrival_time: input.leg.scheduled_arrival_time,
        scheduled_departure_time: input.leg.scheduled_departure_time,
        vessel_location: input.vessel_location,
    })
}

/// Calculate GPS delay details from route progress and optional support signals.
pub fn calculate_gps_delay(input: GpsDelayInput<'_>) -> Option<GpsDelayDetails> {
    let departure_location = input.departure_location?;
    let arrival_location = input.arrival_location?;
    let vessel_location = input.vessel_location?;
    let scheduled_duration = input.scheduled_arrival_time - input.scheduled_departure_time;
    // reject zero or negative scheduled durations while retaining source NaN behavior
    if scheduled_duration <= 0.0 {
        return None;
    }
    let projected = project_progress(departure_location, arrival_location, vessel_location)?;
    let expected_time_at_progress =
        input.scheduled_departure_time + projected.progress * scheduled_duration;
    let delay_seconds = round(input.now - expected_time_at_progress, 0);
    let has_supporting_signal =
        input.eta_delay_seconds.is_some() && input.dock_delay_seconds.is_some();
    Some(GpsDelayDetails {
        confidence: confidence(projected, has_supporting_signal),
        delay_seconds,
        explanation:
            "GPS delay compares the vessel's current route progress with scheduled progress."
                .to_owned(),
        signals: GpsDelaySignals {
            dock_delay_seconds: input.dock_delay_seconds,
            eta_delay_seconds: input.eta_delay_seconds,
            progress: round(projected.progress, 4),
            scheduled_arrival_time: input.scheduled_arrival_time,
            scheduled_departure_time: input.scheduled_departure_time,
        },
        source: GpsDelayDetailsSource::Gps,
    })
}

/// Test one prior slot against the exact docked or underway rollover rules.
fn is_prior_slot_eligible(
    slot: &GpsDelayScheduleSlot,
    is_at_dock: bool,
    actual_departure_time: f64,
    observation_time: f64,
    reported_departure_time: f64,
) -> bool {
    // docked and underway observations use distinct prior-slot evidence
    let dock_state_matches = if is_at_dock {
        slot.time <= observation_time
            && !slot.departure_delta.is_some_and(f64::is_finite)
            && (!actual_departure_time.is_finite()
                || actual_departure_time < slot.time - EARLY_DEPARTURE_TOLERANCE_SECONDS)
    } else {
        slot.time <= actual_departure_time
    };
    dock_state_matches
        && slot.time < reported_departure_time
        && reported_departure_time - slot.time <= MAX_SCHEDULE_MATCH_SECONDS
}

/// Find the first terminal whose normalized ID matches the source identity.
fn find_terminal_location<'a>(
    terminals: &'a [GpsDelayTerminal],
    terminal_id: GpsDelayTerminalId<'_>,
) -> Option<&'a MapPoint> {
    let terminal_id = terminal_id.text()?;
    terminals
        .iter()
        .find(|terminal| terminal.id == terminal_id.as_str())
        .map(|terminal| &terminal.location)
}

/// Calculate planar terminal distance using the source latitude projection.
fn dock_distance_miles(left: &MapPoint, right: &MapPoint) -> f64 {
    let average_latitude = ((left.latitude + right.latitude) / 2.0).to_radians();
    let latitude_miles = (left.latitude - right.latitude) * EARTH_LATITUDE_MILES;
    let longitude_miles =
        (left.longitude - right.longitude) * EARTH_LATITUDE_MILES * average_latitude.cos();
    latitude_miles.hypot(longitude_miles)
}

/// Calculate absolute time distance for source slot ordering.
fn time_distance(scheduled_departure_time: f64, slot: &GpsDelayScheduleSlot) -> f64 {
    (slot.time - scheduled_departure_time).abs()
}

/// Project a vessel point onto the clamped terminal route segment.
fn project_progress(
    departure_location: &MapPoint,
    arrival_location: &MapPoint,
    vessel_location: &MapPoint,
) -> Option<ProjectedProgress> {
    let average_latitude =
        ((departure_location.latitude + arrival_location.latitude) / 2.0).to_radians();
    let longitude_miles = EARTH_LATITUDE_MILES * average_latitude.cos();
    let route_x = (arrival_location.longitude - departure_location.longitude) * longitude_miles;
    let route_y = (arrival_location.latitude - departure_location.latitude) * EARTH_LATITUDE_MILES;
    let vessel_x = (vessel_location.longitude - departure_location.longitude) * longitude_miles;
    let vessel_y = (vessel_location.latitude - departure_location.latitude) * EARTH_LATITUDE_MILES;
    let route_length_squared = route_x * route_x + route_y * route_y;
    // reject routes shorter than one tenth mile
    if route_length_squared < MIN_ROUTE_MILES * MIN_ROUTE_MILES {
        return None;
    }
    let raw_progress = (vessel_x * route_x + vessel_y * route_y) / route_length_squared;
    let progress = constrain(raw_progress, 0.0, 1.0);
    let nearest_x = route_x * progress;
    let nearest_y = route_y * progress;
    let distance_from_route = ((vessel_x - nearest_x) * (vessel_x - nearest_x)
        + (vessel_y - nearest_y) * (vessel_y - nearest_y))
        .sqrt();
    Some(ProjectedProgress {
        distance_from_route,
        progress,
    })
}

/// Classify route confidence with off-route distance taking precedence.
fn confidence(projected: ProjectedProgress, has_supporting_signal: bool) -> GpsDelayConfidence {
    // off-route observations always have low confidence
    if projected.distance_from_route > LOW_CONFIDENCE_DISTANCE_MILES {
        return GpsDelayConfidence::Low;
    }
    // both ETA and dock signals establish high confidence
    if has_supporting_signal {
        return GpsDelayConfidence::High;
    }
    GpsDelayConfidence::Medium
}

/// Preserve JavaScript number truthiness for optional numeric fields.
fn number_is_truthy(value: f64) -> bool {
    value != 0.0 && !value.is_nan()
}

/// Reproduce the shared epsilon-adjusted decimal rounding helper.
fn round(input: f64, decimals: i32) -> f64 {
    let scale = 10.0_f64.powi(decimals);
    javascript_math_round((input + f64::EPSILON) * scale) / scale
}

/// Reproduce JavaScript `Math.round` including negative zero and positive ties.
fn javascript_math_round(input: f64) -> f64 {
    // exceptional, integral, and signed-zero values return unchanged
    if !input.is_finite() || input == 0.0 || input.fract() == 0.0 {
        return input;
    }
    let lower = input.floor();
    // ties advance toward positive infinity
    let rounded = if input - lower < 0.5 {
        lower
    } else {
        lower + 1.0
    };
    // negative values rounded to zero retain negative zero
    if rounded == 0.0 && input.is_sign_negative() {
        -0.0
    } else {
        rounded
    }
}

/// Reproduce JavaScript `Math.max` NaN and signed-zero behavior.
fn javascript_math_max(left: f64, right: f64) -> f64 {
    // either NaN poisons the JavaScript maximum
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // either positive zero wins when both operands compare equal to zero
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    // select the greater ordered nonzero value
    if left > right { left } else { right }
}

/// Reproduce JavaScript `Math.min` NaN and signed-zero behavior.
fn javascript_math_min(left: f64, right: f64) -> f64 {
    // either NaN poisons the JavaScript minimum
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // either negative zero wins when both operands compare equal to zero
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_negative() || right.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    // select the smaller ordered nonzero value
    if left < right { left } else { right }
}

/// Reproduce the shared constrain helper with JavaScript numeric behavior.
fn constrain(input: f64, minimum: f64, maximum: f64) -> f64 {
    javascript_math_min(javascript_math_max(input, minimum), maximum)
}
