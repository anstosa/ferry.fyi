//! reproduce the source demand-calendar pressure profile from explicit observations.
use std::string::String;

use super::forecast_historical_candidates::{ForecastLocalCalendar, ForecastLocalDate};

const SCHOOL_BREAK_PRESSURE: f64 = 0.08;
const SPORTS_EVENT_PRESSURE: f64 = 0.1;
const SUMMER_WEEKEND_PRESSURE: f64 = 0.12;

/// identify the exact persisted demand-event variants accepted by the source model.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandCalendarEventType {
    SchoolBreak,
    Sports,
    SummerWeekend,
}

/// hold one demand event without retaining an ORM row or JavaScript object.
#[derive(Clone, Debug, PartialEq)]
pub struct DemandCalendarEvent {
    pub ends_at: f64,
    pub event_type: DemandCalendarEventType,
    pub pressure: f64,
    pub starts_at: f64,
    pub title: String,
}

/// hold the timestamp and explicit local fields observed from the same Luxon value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemandCalendarTime {
    epoch_seconds: f64,
    local_calendar: Option<ForecastLocalCalendar>,
}

impl DemandCalendarTime {
    /// construct one valid local observation supplied by a caller-owned calendar authority.
    pub const fn valid(epoch_seconds: f64, local_calendar: ForecastLocalCalendar) -> Self {
        Self {
            epoch_seconds,
            local_calendar: Some(local_calendar),
        }
    }

    /// preserve an invalid Luxon observation without fabricating local fields.
    pub const fn invalid(epoch_seconds: f64) -> Self {
        Self {
            epoch_seconds,
            local_calendar: None,
        }
    }

    /// return the source timestamp in binary64 seconds.
    pub const fn epoch_seconds(self) -> f64 {
        self.epoch_seconds
    }

    /// return the caller-authorized local projection when Luxon was valid.
    pub const fn local_calendar(self) -> Option<ForecastLocalCalendar> {
        self.local_calendar
    }
}

/// borrow one route and its held event records for a single profile calculation.
#[derive(Clone, Copy, Debug)]
pub struct DemandCalendarInput<'a> {
    pub arrival_id: &'a str,
    pub departure_id: &'a str,
    pub events: &'a [DemandCalendarEvent],
    pub time: DemandCalendarTime,
}

/// retain the four source pressure components before forecast integration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemandCalendarProfile {
    pub school_break_pressure: f64,
    pub sports_event_pressure: f64,
    pub summer_weekend_pressure: f64,
    pub total_pressure: f64,
}

/// classify only the two route directions recognized by demand-calendar logic.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandRouteDirection {
    GatewayToRecreation,
    RecreationToGateway,
    Other,
}

/// calculate the source calendar pressures without a clock, timezone or database read.
pub fn get_demand_calendar_profile(input: DemandCalendarInput<'_>) -> DemandCalendarProfile {
    let school_break_pressure = school_break_pressure(input.events, input.time);
    let sports_event_pressure = sports_event_pressure(
        input.events,
        input.time.epoch_seconds,
        input.departure_id,
        input.arrival_id,
    );
    let summer_weekend_pressure = summer_weekend_pressure(
        input.time.local_calendar,
        input.departure_id,
        input.arrival_id,
    );
    let total_pressure = js_constrain(
        js_round(
            school_break_pressure + sports_event_pressure + summer_weekend_pressure,
            2,
        ),
        0.0,
        0.35,
    );
    DemandCalendarProfile {
        school_break_pressure,
        sports_event_pressure,
        summer_weekend_pressure,
        total_pressure,
    }
}

/// return the exact gateway/recreation direction shared by both source call sites.
pub fn demand_route_direction(departure_id: &str, arrival_id: &str) -> DemandRouteDirection {
    let departure_gateway = is_gateway_terminal(departure_id);
    let arrival_gateway = is_gateway_terminal(arrival_id);
    let departure_recreation = is_recreation_terminal(departure_id);
    let arrival_recreation = is_recreation_terminal(arrival_id);
    // preserve the outbound check before the reverse direction
    if departure_gateway && arrival_recreation {
        return DemandRouteDirection::GatewayToRecreation;
    }
    // preserve the inbound check after the outbound direction
    if departure_recreation && arrival_gateway {
        return DemandRouteDirection::RecreationToGateway;
    }
    DemandRouteDirection::Other
}

/// apply the inclusive event-window thresholds shared with forecast profile naming.
pub fn is_sports_travel_window(
    epoch_seconds: f64,
    departure_id: &str,
    arrival_id: &str,
    event_start_seconds: f64,
) -> bool {
    let hours_from_start = (epoch_seconds - event_start_seconds) / (60.0 * 60.0);
    // apply only the threshold pair selected by the exact route direction
    match demand_route_direction(departure_id, arrival_id) {
        DemandRouteDirection::RecreationToGateway => (-4.0..=1.0).contains(&hours_from_start),
        DemandRouteDirection::GatewayToRecreation => (2.0..=7.0).contains(&hours_from_start),
        DemandRouteDirection::Other => false,
    }
}

/// return the greatest active positive school-event pressure or the generic fallback.
fn school_break_pressure(events: &[DemandCalendarEvent], time: DemandCalendarTime) -> f64 {
    let mut event_pressure = 0.0;
    // retain event occurrence order so a later NaN poisons math max identically
    for event in events {
        // ignore every non-school event before inspecting its window
        if event.event_type != DemandCalendarEventType::SchoolBreak {
            continue;
        }
        // use the source half-open school-event interval
        if time.epoch_seconds >= event.starts_at && time.epoch_seconds < event.ends_at {
            event_pressure = js_math_max(event_pressure, event.pressure);
        }
    }
    // only a strictly positive event pressure suppresses the generic calendar
    if event_pressure > 0.0 {
        return event_pressure;
    }
    // preserve invalid Luxon formatting as the source's lexicographic winter match
    if is_generic_school_break(time.local_calendar) {
        return SCHOOL_BREAK_PRESSURE;
    }
    0.0
}

/// match the source winter, spring and third-February-Monday calendar.
fn is_generic_school_break(local: Option<ForecastLocalCalendar>) -> bool {
    let Some(local) = local else {
        return true;
    };
    let date = local.date();
    // compare the zero-padded month-day string without allocating it
    if date.month() == 12 && date.day() >= 20 || date.month() == 1 && date.day() <= 3 {
        return true;
    }
    // preserve the inclusive broad April fallback
    if date.month() == 4 && date.day() >= 5 && date.day() <= 18 {
        return true;
    }
    // no other month can fall inside the February interval
    if date.month() != 2 {
        return false;
    }
    let third_monday = third_monday_day(date);
    date.day() >= third_monday && date.day() < third_monday + 5
}

/// derive the third Monday day number from the checked proleptic Gregorian date.
fn third_monday_day(date: ForecastLocalDate) -> u8 {
    let first_weekday = ForecastLocalCalendar::new(date.year(), 2, 1, 0)
        .expect("February first is valid for every checked local year")
        .weekday();
    1 + (8 - first_weekday) % 7 + 14
}

/// sum sports pressure in occurrence order and apply the source cap.
fn sports_event_pressure(
    events: &[DemandCalendarEvent],
    epoch_seconds: f64,
    departure_id: &str,
    arrival_id: &str,
) -> f64 {
    let mut pressure = 0.0;
    // preserve source event order because binary64 addition is not associative
    for event in events {
        // ignore non-sports events before calculating a travel window
        if event.event_type != DemandCalendarEventType::Sports {
            continue;
        }
        // add only events within the direction-specific inclusive window
        if is_sports_travel_window(epoch_seconds, departure_id, arrival_id, event.starts_at) {
            pressure += js_truthy_pressure(event.pressure);
        }
    }
    js_constrain(js_round(pressure, 2), 0.0, 0.25)
}

/// match JavaScript numeric truthiness for the sports default expression.
fn js_truthy_pressure(pressure: f64) -> f64 {
    // both signed zero and NaN are falsy JavaScript numbers
    if pressure == 0.0 || pressure.is_nan() {
        SPORTS_EVENT_PRESSURE
    } else {
        pressure
    }
}

/// apply the source summer route, weekday and inclusive hour thresholds.
fn summer_weekend_pressure(
    local: Option<ForecastLocalCalendar>,
    departure_id: &str,
    arrival_id: &str,
) -> f64 {
    let Some(local) = local else {
        return 0.0;
    };
    let month = local.date().month();
    // reject every month outside June through September
    if !(6..=9).contains(&month) {
        return 0.0;
    }
    // apply only the weekday windows for the classified direction
    match demand_route_direction(departure_id, arrival_id) {
        DemandRouteDirection::GatewayToRecreation => {
            let friday_outbound = local.weekday() == 5 && local.hour() >= 12;
            let saturday_outbound = local.weekday() == 6 && local.hour() <= 13;
            // preserve the source disjunction after direction classification
            if friday_outbound || saturday_outbound {
                return SUMMER_WEEKEND_PRESSURE;
            }
        }
        DemandRouteDirection::RecreationToGateway => {
            let sunday_inbound = local.weekday() == 7 && local.hour() >= 10;
            let monday_inbound = local.weekday() == 1 && local.hour() <= 13;
            // preserve the source disjunction after direction classification
            if sunday_inbound || monday_inbound {
                return SUMMER_WEEKEND_PRESSURE;
            }
        }
        DemandRouteDirection::Other => {}
    }
    0.0
}

/// match the exact source gateway terminal string set.
fn is_gateway_terminal(terminal_id: &str) -> bool {
    matches!(terminal_id, "1" | "7" | "8" | "9" | "14" | "16" | "17")
}

/// match the exact source recreation terminal string set.
fn is_recreation_terminal(terminal_id: &str) -> bool {
    matches!(
        terminal_id,
        "3" | "4" | "5" | "10" | "11" | "12" | "13" | "15" | "18" | "20" | "21" | "22"
    )
}

/// match JavaScript math max including NaN propagation and signed-zero precedence.
fn js_math_max(left: f64, right: f64) -> f64 {
    // either NaN makes the complete JavaScript result NaN
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // positive zero wins whenever both operands compare equal at zero
    if left == 0.0 && right == 0.0 {
        return 0.0;
    }
    left.max(right)
}

/// match JavaScript math min including NaN propagation and signed-zero precedence.
fn js_math_min(left: f64, right: f64) -> f64 {
    // either NaN makes the complete JavaScript result NaN
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // negative zero wins whenever both operands compare equal at zero
    if left == 0.0 && right == 0.0 {
        return -0.0;
    }
    left.min(right)
}

/// match the shared TypeScript constrain helper's ordered min and max calls.
fn js_constrain(input: f64, minimum: f64, maximum: f64) -> f64 {
    js_math_min(js_math_max(input, minimum), maximum)
}

/// match JavaScript math round including positive ties and negative zero.
fn js_math_round(value: f64) -> f64 {
    // preserve exceptional values and already-signed zero
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let floor = value.floor();
    let fraction = value - floor;
    // choose the upper integer at JavaScript's positive tie boundary
    let rounded = if fraction < 0.5 { floor } else { floor + 1.0 };
    // retain negative zero for values in JavaScript's negative half interval
    if rounded == 0.0 && value < 0.0 {
        -0.0
    } else {
        rounded
    }
}

/// match the shared decimal round helper's addition and scaling order.
fn js_round(input: f64, decimals: i32) -> f64 {
    let scale = 10.0_f64.powi(decimals);
    js_math_round((input + f64::EPSILON) * scale) / scale
}

#[cfg(test)]
#[path = "forecast_source_demand_calendar_tests.rs"]
mod tests;
