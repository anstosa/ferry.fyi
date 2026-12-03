//! Project decoded WSF short-cycle JSON into held capacity and vessel inputs.

use js_json_text::{Json, Kind};

use super::{
    wsf_capacity_refresh::{WsfCapacityDeparture, WsfCapacitySpace, WsfCapacityTerminal},
    wsf_json_shape::{
        WsfJsonShapeError, array_item, field_path, index_path, is_json_falsy, optional_field,
        required_array, required_bool_field, required_field, required_i64, required_i64_field,
        required_number, required_number_field, required_object, required_string,
        required_string_field,
    },
};

/// Use the credentialed terminal sailing-space endpoint selected by the source.
pub const WSF_CAPACITY_URL: &str =
    "https://www.wsdot.wa.gov/ferries/api/terminals/rest/terminalsailingspace";
/// Use the credentialed vessel-locations endpoint selected by the source.
pub const WSF_VESSEL_LOCATIONS_URL: &str =
    "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vessellocations";

/// Preserve the three states of a field declared both optional and nullable.
#[derive(Clone, Debug, PartialEq)]
pub enum WsfOptionalNullable<T> {
    Absent,
    Null,
    Value(T),
}

impl<T> WsfOptionalNullable<T> {
    /// Borrow a present value while treating both nullish states as no value.
    pub const fn as_option(&self) -> Option<&T> {
        // collapse nullish states only at an explicit consumer boundary
        match self {
            Self::Value(value) => Some(value),
            Self::Absent | Self::Null => None,
        }
    }
}

/// Carry every vessel-location field consumed by status and snapshot projection.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfVesselLocation {
    pub arriving_terminal_id: WsfOptionalNullable<i64>,
    pub at_dock: bool,
    pub departing_terminal_id: i64,
    pub eta: Option<String>,
    pub eta_basis: WsfOptionalNullable<String>,
    pub heading: f64,
    pub in_service: bool,
    pub latitude: f64,
    pub left_dock: Option<String>,
    pub longitude: f64,
    pub mmsi: Option<f64>,
    pub scheduled_departure: Option<String>,
    pub speed: f64,
    pub time_stamp: String,
    pub vessel_id: i64,
}

/// Project every terminal sailing-space record in provider order.
pub fn project_wsf_capacity<J: Json>(
    json: &J,
    root: J::Node,
) -> Result<Option<Vec<WsfCapacityTerminal>>, WsfJsonShapeError> {
    // preserve every falsey provider response as the source skip branch
    if is_json_falsy(json, root) {
        return Ok(None);
    }
    let path = "$";
    let terminal_count = required_array(json, root, path)?;
    let mut terminals = Vec::with_capacity(terminal_count);
    // materialize the complete provider batch before any refresh effect
    for terminal_index in 0..terminal_count {
        let terminal_path = index_path(path, terminal_index);
        let terminal = array_item(json, root, terminal_index, path)?;
        required_object(json, terminal, &terminal_path)?;
        let departures_path = field_path(&terminal_path, "DepartingSpaces");
        let departures_node = required_field(json, terminal, "DepartingSpaces", &terminal_path)?;
        let departure_count = required_array(json, departures_node, &departures_path)?;
        let mut departures = Vec::with_capacity(departure_count);
        // retain departure ordering inside each terminal
        for departure_index in 0..departure_count {
            let departure_path = index_path(&departures_path, departure_index);
            let departure = array_item(json, departures_node, departure_index, &departures_path)?;
            required_object(json, departure, &departure_path)?;
            departures.push(project_capacity_departure(
                json,
                departure,
                &departure_path,
            )?);
        }
        terminals.push(WsfCapacityTerminal {
            departures,
            terminal_id: required_i64_field(json, terminal, "TerminalID", &terminal_path)?,
        });
    }
    Ok(Some(terminals))
}

/// Project every vessel-location record in provider order.
pub fn project_wsf_vessel_locations<J: Json>(
    json: &J,
    root: J::Node,
) -> Result<Option<Vec<WsfVesselLocation>>, WsfJsonShapeError> {
    // preserve every falsey provider response as the source skip branch
    if is_json_falsy(json, root) {
        return Ok(None);
    }
    let path = "$";
    let location_count = required_array(json, root, path)?;
    let mut locations = Vec::with_capacity(location_count);
    // materialize the complete provider batch before any vessel mutation
    for index in 0..location_count {
        let location_path = index_path(path, index);
        let location = array_item(json, root, index, path)?;
        required_object(json, location, &location_path)?;
        locations.push(WsfVesselLocation {
            arriving_terminal_id: optional_nullable_i64_field(
                json,
                location,
                "ArrivingTerminalID",
                &location_path,
            )?,
            at_dock: required_bool_field(json, location, "AtDock", &location_path)?,
            departing_terminal_id: required_i64_field(
                json,
                location,
                "DepartingTerminalID",
                &location_path,
            )?,
            eta: optional_date_string_field(json, location, "Eta", &location_path)?,
            eta_basis: optional_nullable_string_field(json, location, "EtaBasis", &location_path)?,
            heading: required_number_field(json, location, "Heading", &location_path)?,
            in_service: required_bool_field(json, location, "InService", &location_path)?,
            latitude: required_number_field(json, location, "Latitude", &location_path)?,
            left_dock: optional_date_string_field(json, location, "LeftDock", &location_path)?,
            longitude: required_number_field(json, location, "Longitude", &location_path)?,
            mmsi: optional_number_field(json, location, "Mmsi", &location_path)?,
            scheduled_departure: optional_date_string_field(
                json,
                location,
                "ScheduledDeparture",
                &location_path,
            )?,
            speed: required_number_field(json, location, "Speed", &location_path)?,
            time_stamp: required_owned_string_field(json, location, "TimeStamp", &location_path)?,
            vessel_id: required_i64_field(json, location, "VesselID", &location_path)?,
        });
    }
    Ok(Some(locations))
}

/// Project one departure and every nested physical capacity group.
fn project_capacity_departure<J: Json>(
    json: &J,
    departure: J::Node,
    departure_path: &str,
) -> Result<WsfCapacityDeparture, WsfJsonShapeError> {
    let spaces_path = field_path(departure_path, "SpaceForArrivalTerminals");
    let spaces_node = required_field(json, departure, "SpaceForArrivalTerminals", departure_path)?;
    let space_count = required_array(json, spaces_node, &spaces_path)?;
    let mut spaces = Vec::with_capacity(space_count);
    // retain physical allocation-group ordering inside each departure
    for space_index in 0..space_count {
        let space_path = index_path(&spaces_path, space_index);
        let space = array_item(json, spaces_node, space_index, &spaces_path)?;
        required_object(json, space, &space_path)?;
        spaces.push(project_capacity_space(json, space, &space_path)?);
    }
    Ok(WsfCapacityDeparture {
        departure: required_owned_string_field(json, departure, "Departure", departure_path)?,
        is_cancelled: required_bool_field(json, departure, "IsCancelled", departure_path)?,
        spaces,
        vessel_id: required_i64_field(json, departure, "VesselID", departure_path)?,
    })
}

/// Project one physical arrival allocation group without deriving capacity.
fn project_capacity_space<J: Json>(
    json: &J,
    space: J::Node,
    space_path: &str,
) -> Result<WsfCapacitySpace, WsfJsonShapeError> {
    let arrival_ids_path = field_path(space_path, "ArrivalTerminalIDs");
    let arrival_ids_node = required_field(json, space, "ArrivalTerminalIDs", space_path)?;
    let arrival_id_count = required_array(json, arrival_ids_node, &arrival_ids_path)?;
    let mut arrival_terminal_ids = Vec::with_capacity(arrival_id_count);
    // retain every route destination in provider order
    for arrival_index in 0..arrival_id_count {
        let arrival_path = index_path(&arrival_ids_path, arrival_index);
        let arrival = array_item(json, arrival_ids_node, arrival_index, &arrival_ids_path)?;
        arrival_terminal_ids.push(required_i64(json, arrival, &arrival_path)?);
    }
    Ok(WsfCapacitySpace {
        arrival_terminal_ids,
        display_drive_up_space: required_bool_field(
            json,
            space,
            "DisplayDriveUpSpace",
            space_path,
        )?,
        display_reservable_space: required_bool_field(
            json,
            space,
            "DisplayReservableSpace",
            space_path,
        )?,
        drive_up_space_count: optional_capacity_count(
            json,
            space,
            "DriveUpSpaceCount",
            space_path,
        )?,
        max_space_count: required_number_field(json, space, "MaxSpaceCount", space_path)?,
        reservable_space_count: optional_capacity_count(
            json,
            space,
            "ReservableSpaceCount",
            space_path,
        )?,
    })
}

/// Treat explicit null capacity counts like omitted counts, never as zero.
fn optional_capacity_count<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    path: &str,
) -> Result<Option<f64>, WsfJsonShapeError> {
    // the live feed uses null for non-reservable sailings
    match optional_field(json, object, field, path)? {
        None => Ok(None),
        Some(node) if matches!(json.kind(node), Kind::Null) => Ok(None),
        Some(node) => {
            with_field_error_path(required_number(json, node, path), path, field).map(Some)
        }
    }
}

/// Own one required string after the shared shape check succeeds.
fn required_owned_string_field<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    path: &str,
) -> Result<String, WsfJsonShapeError> {
    required_string_field(json, object, field, path).map(str::to_owned)
}

/// Read an optional date string with the source's nullish zero-date fallback.
fn optional_date_string_field<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    path: &str,
) -> Result<Option<String>, WsfJsonShapeError> {
    // both missing and null date inputs reach the source helper's zero fallback
    match optional_field(json, object, field, path)? {
        None => Ok(None),
        Some(node) if matches!(json.kind(node), Kind::Null) => Ok(None),
        Some(node) => with_field_error_path(required_string(json, node, path), path, field)
            .map(str::to_owned)
            .map(Some),
    }
}

/// Read an optional but non-nullable finite number field.
fn optional_number_field<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    path: &str,
) -> Result<Option<f64>, WsfJsonShapeError> {
    // distinguish declared absence from a nonrepresentable explicit null
    match optional_field(json, object, field, path)? {
        None => Ok(None),
        Some(node) => {
            with_field_error_path(required_number(json, node, path), path, field).map(Some)
        }
    }
}

/// Read an optional and nullable exact identifier field.
fn optional_nullable_i64_field<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    path: &str,
) -> Result<WsfOptionalNullable<i64>, WsfJsonShapeError> {
    // preserve absence, explicit null and a present identifier separately
    match optional_field(json, object, field, path)? {
        None => Ok(WsfOptionalNullable::Absent),
        Some(node) if matches!(json.kind(node), Kind::Null) => Ok(WsfOptionalNullable::Null),
        Some(node) => with_field_error_path(required_i64(json, node, path), path, field)
            .map(WsfOptionalNullable::Value),
    }
}

/// Read an optional and nullable string field.
fn optional_nullable_string_field<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    path: &str,
) -> Result<WsfOptionalNullable<String>, WsfJsonShapeError> {
    // preserve absence, explicit null and a present string separately
    match optional_field(json, object, field, path)? {
        None => Ok(WsfOptionalNullable::Absent),
        Some(node) if matches!(json.kind(node), Kind::Null) => Ok(WsfOptionalNullable::Null),
        Some(node) => with_field_error_path(required_string(json, node, path), path, field)
            .map(str::to_owned)
            .map(WsfOptionalNullable::Value),
    }
}

/// Replace a scalar error's parent path only when validation fails.
fn with_field_error_path<T>(
    result: Result<T, WsfJsonShapeError>,
    path: &str,
    field: &str,
) -> Result<T, WsfJsonShapeError> {
    // allocate the full diagnostic path only for a rejected scalar
    result.map_err(|mut error| {
        error.path = field_path(path, field);
        error
    })
}
