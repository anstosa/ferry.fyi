//! Project WSF schedule and route JSON into the existing held job inputs.

use super::{
    wsf_json_shape::{
        WsfJsonActual, WsfJsonExpected, WsfJsonShapeError, actual_kind, array_item, index_path,
        is_json_falsy, optional_field, optional_number, optional_string, required_array,
        required_field, required_i64_field, required_number, required_number_field,
        required_object, required_string, required_string_field, shape_error,
    },
    wsf_normal_route_vessels::{
        WsfNormalRouteSailing, WsfNormalRouteSchedule, WsfNormalRouteTerminalCombo,
    },
    wsf_route_refresh::{WsfRouteDetails, WsfRouteMate},
    wsf_schedule_pair_refresh::{
        WsfScheduleLoadingRule, WsfScheduleResponse, WsfScheduleTime, WsfTerminalSchedule,
        wsf_date_to_timestamp,
    },
    wsf_schedule_refresh::WsfScheduleValidRange,
};
use js_json_text::{Json, Kind};
use js_number_text::number_to_string;

pub const WSF_SCHEDULE_API: &str = "https://www.wsdot.wa.gov/ferries/api/schedule/rest";

/// Return the fixed schedule cache-flush endpoint.
pub const fn wsf_schedule_cache_flush_url() -> &'static str {
    "https://www.wsdot.wa.gov/ferries/api/schedule/rest/cacheflushdate"
}

/// Return the fixed schedule valid-range endpoint.
pub const fn wsf_schedule_valid_range_url() -> &'static str {
    "https://www.wsdot.wa.gov/ferries/api/schedule/rest/validdaterange"
}

/// Build the raw directed schedule endpoint used by the TypeScript caller.
pub fn wsf_schedule_pair_url(date: &str, departing_id: &str, arriving_id: &str) -> String {
    format!("{WSF_SCHEDULE_API}/schedule/{date}/{departing_id}/{arriving_id}")
}

/// Build the raw terminals-and-mates endpoint used by both refreshes.
pub fn wsf_terminals_and_mates_url(date: &str) -> String {
    format!("{WSF_SCHEDULE_API}/terminalsandmates/{date}")
}

/// Build the raw directed route-details endpoint used by the route refresh.
pub fn wsf_route_details_url(date: &str, departing_id: &str, arriving_id: &str) -> String {
    format!("{WSF_SCHEDULE_API}/routedetails/{date}/{departing_id}/{arriving_id}")
}

/// Project a cache-flush payload through the accepted WSF date fallback.
pub fn project_wsf_schedule_cache_flush_date<J: Json>(
    json: &J,
    root: J::Node,
) -> Result<f64, WsfJsonShapeError> {
    // the date helper maps every falsy source value to zero
    if is_json_falsy(json, root) {
        return Ok(0.0);
    }
    match json.kind(root) {
        Kind::String(value) => Ok(wsf_date_to_timestamp(value)),
        _ => Err(shape_error(
            "$",
            WsfJsonExpected::String,
            actual_kind(json, root),
        )),
    }
}

/// Project a nullable WSF valid range without replacing malformed fields.
pub fn project_wsf_schedule_valid_range<J: Json>(
    json: &J,
    root: J::Node,
) -> Result<Option<WsfScheduleValidRange>, WsfJsonShapeError> {
    // a decoded null matches the source's missing-response branch
    if is_json_falsy(json, root) {
        return Ok(None);
    }
    required_object(json, root, "$")?;
    let from = optional_string(json, root, "DateFrom", "$")?.unwrap_or("");
    let to = optional_string(json, root, "DateThru", "$")?.unwrap_or("");
    Ok(Some(WsfScheduleValidRange {
        from: wsf_date_to_timestamp(from),
        to: wsf_date_to_timestamp(to),
    }))
}

/// Project the first terminal combo and preserve an empty `Times` array.
pub fn project_wsf_schedule_response<J: Json>(
    json: &J,
    root: J::Node,
) -> Result<Option<WsfScheduleResponse>, WsfJsonShapeError> {
    // a decoded null matches the source's missing-response branch
    if is_json_falsy(json, root) {
        return Ok(None);
    }
    required_object(json, root, "$")?;
    let combos = required_field(json, root, "TerminalCombos", "$")?;
    let combo_count = required_array(json, combos, "$.TerminalCombos")?;
    // destructuring the first combo throws for a missing or empty list
    if combo_count == 0 {
        return Err(shape_error(
            "$.TerminalCombos[0]",
            WsfJsonExpected::Present,
            WsfJsonActual::Missing,
        ));
    }
    let combo = array_item(json, combos, 0, "$.TerminalCombos")?;
    required_object(json, combo, "$.TerminalCombos[0]")?;
    let times = required_field(json, combo, "Times", "$.TerminalCombos[0]")?;
    let time_count = required_array(json, times, "$.TerminalCombos[0].Times")?;
    let mut projected = Vec::with_capacity(time_count);
    // preserve the provider's time order inside the one consumed combo
    for index in 0..time_count {
        let path = index_path("$.TerminalCombos[0].Times", index);
        let time = array_item(json, times, index, "$.TerminalCombos[0].Times")?;
        required_object(json, time, &path)?;
        let departing_time = required_string_field(json, time, "DepartingTime", &path)?;
        let vessel_id = required_i64_field(json, time, "VesselID", &path)?;
        let loading_rule = required_i64_field(json, time, "LoadingRule", &path)?;
        projected.push(WsfScheduleTime {
            arriving_time: optional_string(json, time, "ArrivingTime", &path)?.map(str::to_owned),
            departing_time: departing_time.to_owned(),
            loading_rule: project_loading_rule(loading_rule),
            vessel_id,
            vessel_name: optional_string(json, time, "VesselName", &path)?.map(str::to_owned),
            vessel_position: optional_number(json, time, "VesselPositionNum", &path)?,
        });
    }
    Ok(Some(WsfScheduleResponse {
        terminal_combos: vec![WsfTerminalSchedule { times: projected }],
    }))
}

/// Project the distinct first-combo fields consumed by daily normal-route inference.
pub fn project_wsf_normal_route_schedule<J: Json>(
    json: &J,
    root: J::Node,
    target_route_id: f64,
) -> Result<Option<WsfNormalRouteSchedule>, WsfJsonShapeError> {
    // a decoded null matches the source's missing-response branch
    if is_json_falsy(json, root) {
        return Ok(None);
    }
    required_object(json, root, "$")?;
    let combos = required_field(json, root, "TerminalCombos", "$")?;
    let combo_count = required_array(json, combos, "$.TerminalCombos")?;
    // source destructuring treats an empty combo list as an empty observation day
    if combo_count == 0 {
        return Ok(Some(WsfNormalRouteSchedule {
            terminal_combos: Vec::new(),
        }));
    }
    let combo = array_item(json, combos, 0, "$.TerminalCombos")?;
    required_object(json, combo, "$.TerminalCombos[0]")?;
    let times = required_field(json, combo, "Times", "$.TerminalCombos[0]")?;
    let time_count = required_array(json, times, "$.TerminalCombos[0].Times")?;
    let mut sailings = Vec::with_capacity(time_count);
    // apply route membership before reading fields the source short-circuits on mismatch
    for index in 0..time_count {
        let path = index_path("$.TerminalCombos[0].Times", index);
        let time = array_item(json, times, index, "$.TerminalCombos[0].Times")?;
        required_object(json, time, &path)?;
        let routes_path = format!("{path}.Routes");
        let routes_node = required_field(json, time, "Routes", &path)?;
        let routes_count = required_array(json, routes_node, &routes_path)?;
        let mut route_ids = Vec::new();
        // nonnumeric members cannot match the numeric source target and remain ignored
        for route_index in 0..routes_count {
            let route = array_item(json, routes_node, route_index, &routes_path)?;
            if let Kind::Number(value) = json.kind(route) {
                route_ids.push(value);
            }
        }
        // unmatched rows never inspect malformed vessel or position fields
        if !route_ids.contains(&target_route_id) {
            continue;
        }
        let Some(vessel_id_node) = optional_field(json, time, "VesselID", &path)? else {
            continue;
        };
        // the source placeholder guard precedes numeric use
        if is_json_falsy(json, vessel_id_node) {
            continue;
        }
        let vessel_id = required_number(json, vessel_id_node, &format!("{path}.VesselID"))?;
        let Some(vessel_name_node) = optional_field(json, time, "VesselName", &path)? else {
            continue;
        };
        // the source placeholder guard also rejects empty names
        if is_json_falsy(json, vessel_name_node) {
            continue;
        }
        let vessel_name = required_string(json, vessel_name_node, &format!("{path}.VesselName"))?;
        sailings.push(WsfNormalRouteSailing {
            position: normal_route_position(json, time, &path)?,
            route_ids,
            vessel_id: Some(vessel_id),
            vessel_name: Some(vessel_name.to_owned()),
        });
    }
    Ok(Some(WsfNormalRouteSchedule {
        terminal_combos: vec![WsfNormalRouteTerminalCombo { sailings }],
    }))
}

/// Preserve nullish and falsey position semantics while retaining finite binary64 values.
fn normal_route_position<J: Json>(
    json: &J,
    object: J::Node,
    path: &str,
) -> Result<Option<f64>, WsfJsonShapeError> {
    match optional_field(json, object, "VesselPositionNum", path)? {
        None => Ok(None),
        Some(node) if matches!(json.kind(node), Kind::Null) => Ok(None),
        Some(node) if is_json_falsy(json, node) => Ok(Some(0.0)),
        Some(node) => required_number(json, node, &format!("{path}.VesselPositionNum")).map(Some),
    }
}

/// Preserve every numeric loading-rule value consumed by the schedule job.
const fn project_loading_rule(value: i64) -> WsfScheduleLoadingRule {
    match value {
        1 => WsfScheduleLoadingRule::Passenger,
        2 => WsfScheduleLoadingRule::Vehicle,
        3 => WsfScheduleLoadingRule::Both,
        value => WsfScheduleLoadingRule::Unknown(value),
    }
}

/// Project nullable terminals-and-mates data in provider source order.
pub fn project_wsf_route_mates<J: Json>(
    json: &J,
    root: J::Node,
) -> Result<Option<Vec<WsfRouteMate>>, WsfJsonShapeError> {
    // a decoded null matches the source's missing-mates branch
    if is_json_falsy(json, root) {
        return Ok(None);
    }
    let count = required_array(json, root, "$")?;
    let mut mates = Vec::with_capacity(count);
    // retain source order for the bounded route worker pool
    for index in 0..count {
        let path = index_path("$", index);
        let mate = array_item(json, root, index, "$")?;
        required_object(json, mate, &path)?;
        let departing = required_number_field(json, mate, "DepartingTerminalID", &path)?;
        let arriving = required_number_field(json, mate, "ArrivingTerminalID", &path)?;
        mates.push(WsfRouteMate {
            arriving_terminal_id: javascript_number_text(arriving, &path)?,
            departing_terminal_id: javascript_number_text(departing, &path)?,
        });
    }
    Ok(Some(mates))
}

/// Project only the first truthy route identifier consumed by daily normal-route discovery.
pub fn project_wsf_normal_route_id<J: Json>(
    json: &J,
    root: J::Node,
) -> Result<Option<String>, WsfJsonShapeError> {
    // null becomes the source's nullish empty-array fallback
    if matches!(json.kind(root), Kind::Null) {
        return Ok(None);
    }
    let count = required_array(json, root, "$")?;
    // destructuring an empty response yields the missing-route branch
    if count == 0 {
        return Ok(None);
    }
    let route = array_item(json, root, 0, "$")?;
    // the source ignores every JSON-representable falsey first row
    if is_json_falsy(json, route) {
        return Ok(None);
    }
    required_object(json, route, "$[0]")?;
    let route_id = required_number_field(json, route, "RouteID", "$[0]")?;
    javascript_number_text(route_id, "$[0].RouteID").map(Some)
}

/// Project only the first truthy route row consumed by the source.
pub fn project_wsf_route_details<J: Json>(
    json: &J,
    root: J::Node,
) -> Result<Option<WsfRouteDetails>, WsfJsonShapeError> {
    // null matches the source's missing response branch
    if matches!(json.kind(root), Kind::Null) {
        return Ok(None);
    }
    let count = required_array(json, root, "$")?;
    // destructuring an empty array yields the source's missing first row
    if count == 0 {
        return Ok(None);
    }
    let route = array_item(json, root, 0, "$")?;
    // preserve the JavaScript guard for every JSON-representable falsy value
    if is_json_falsy(json, route) {
        return Ok(None);
    }
    required_object(json, route, "$[0]")?;
    let route_id = required_number_field(json, route, "RouteID", "$[0]")?;
    let abbreviation = required_string_field(json, route, "RouteAbbrev", "$[0]")?;
    let description = required_string_field(json, route, "Description", "$[0]")?;
    let crossing_time = project_crossing_time(json, route)?;
    Ok(Some(WsfRouteDetails {
        abbreviation: abbreviation.to_owned(),
        crossing_time,
        description: description.to_owned(),
        route_id: javascript_number_text(route_id, "$[0].RouteID")?,
    }))
}

/// Apply JavaScript `Number` only to declared route crossing-time shapes.
fn project_crossing_time<J: Json>(json: &J, route: J::Node) -> Result<f64, WsfJsonShapeError> {
    let Some(value) = json.field(route, "CrossingTime") else {
        return Ok(f64::NAN);
    };
    match json.kind(value) {
        Kind::Null => Ok(0.0),
        Kind::Number(number) => Ok(number),
        Kind::String(text) => js_string_number::coerce(text, text.len()).map_err(|_| {
            shape_error(
                "$[0].CrossingTime",
                WsfJsonExpected::Number,
                WsfJsonActual::String,
            )
        }),
        _ => Err(shape_error(
            "$[0].CrossingTime",
            WsfJsonExpected::Number,
            actual_kind(json, value),
        )),
    }
}

/// Format one numeric provider ID with exact ECMAScript `String` spelling.
fn javascript_number_text(value: f64, path: &str) -> Result<String, WsfJsonShapeError> {
    number_to_string(value)
        .map(|number| number.as_str().to_owned())
        .map_err(|_| shape_error(path, WsfJsonExpected::Number, WsfJsonActual::Number))
}
