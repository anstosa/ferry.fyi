//! Project decoded WSF metadata JSON into the accepted held refresh models.

use js_json_text::{Json, Kind};

#[path = "wsf_terminal_coordinate_presence.rs"]
mod terminal_coordinate_presence;

use super::{
    wsf_camera_refresh::{WsfCamera, WsfCameraFeedEntry, WsfCameraOwnerUrl, WsfCamerasResponse},
    wsf_json_shape::{
        WsfJsonExpected, WsfJsonShapeError, actual_kind, array_item, field_path, index_path,
        optional_field, optional_string, required_array, required_bool_field, required_field,
        required_i64_field, required_number_field, required_object,
        required_string_field as required_borrowed_string_field, shape_error,
    },
    wsf_schedule_pair_refresh::wsf_date_to_timestamp,
    wsf_terminal_refresh::{
        WsfTerminalBulletin, WsfTerminalTextPresence, WsfTerminalWaitTime, WsfVerboseTerminal,
    },
    wsf_vessel_metadata_refresh::{WsfVerboseVessel, WsfVesselMetadataNumber, WsfVesselStatus},
};

use terminal_coordinate_presence::project_wsf_terminal_coordinate;

/// Use the fixed camera feed URL selected by the current source.
pub const WSF_CAMERAS_URL: &str = "https://www.wsdot.wa.gov/ferries/vesselwatch/Cameras.ashx";
/// Use the uncredentialed vessel generation endpoint selected by the common provider.
pub const WSF_VESSEL_CACHE_URL: &str =
    "https://www.wsdot.wa.gov/ferries/api/vessels/rest/cacheflushdate";
/// Use the credentialed verbose-vessel endpoint selected by the common provider.
pub const WSF_VESSEL_VERBOSE_URL: &str =
    "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose";
/// Use the uncredentialed terminal generation endpoint selected by the common provider.
pub const WSF_TERMINAL_CACHE_URL: &str =
    "https://www.wsdot.wa.gov/ferries/api/terminals/rest/cacheflushdate";
/// Use the credentialed verbose-terminal endpoint selected by the common provider.
pub const WSF_TERMINAL_VERBOSE_URL: &str =
    "https://www.wsdot.wa.gov/ferries/api/terminals/rest/terminalverbose";

/// Project every camera feed row in provider order.
pub fn project_wsf_cameras<J: Json>(
    json: &J,
    root: J::Node,
) -> Result<Option<WsfCamerasResponse>, WsfJsonShapeError> {
    // decoded null preserves the source's missing-response skip
    if matches!(json.kind(root), Kind::Null) {
        return Ok(None);
    }
    let path = "$";
    required_object(json, root, path)?;
    let rows_path = field_path(path, "FeedContentList");
    let rows = required_field(json, root, "FeedContentList", path)?;
    let row_count = required_array(json, rows, &rows_path)?;
    let mut feed_content_list = Vec::with_capacity(row_count);
    // preserve every provider row and its original order
    for index in 0..row_count {
        let row_path = index_path(&rows_path, index);
        let row = array_item(json, rows, index, &rows_path)?;
        required_object(json, row, &row_path)?;
        let terminal_id = required_i64_field(json, row, "TerminalID", &row_path)?;
        let camera_path = field_path(&row_path, "FerryCamera");
        let camera = required_field(json, row, "FerryCamera", &row_path)?;
        required_object(json, camera, &camera_path)?;
        feed_content_list.push(WsfCameraFeedEntry {
            camera: WsfCamera {
                id: required_i64_field(json, camera, "CamID", &camera_path)?,
                image_height: required_number_field(json, camera, "ImgHeight", &camera_path)?,
                image_url: required_owned_string_field(json, camera, "ImgURL", &camera_path)?,
                image_width: required_number_field(json, camera, "ImgWidth", &camera_path)?,
                is_active: required_bool_field(json, camera, "IsActive", &camera_path)?,
                latitude: required_number_field(json, camera, "Lat", &camera_path)?,
                longitude: required_number_field(json, camera, "Lon", &camera_path)?,
                owner_name: optional_owned_string(json, camera, "CamOwner", &camera_path)?,
                owner_url: optional_camera_owner_url(json, camera, "OwnerURL", &camera_path)?,
                title: required_owned_string_field(json, camera, "Title", &camera_path)?,
            },
            terminal_id,
        });
    }
    Ok(Some(WsfCamerasResponse { feed_content_list }))
}

/// Project every verbose vessel row in provider order.
pub fn project_wsf_verbose_vessels<J: Json>(
    json: &J,
    root: J::Node,
) -> Result<Option<Vec<WsfVerboseVessel>>, WsfJsonShapeError> {
    // decoded null preserves optional-chain no-data handling
    if matches!(json.kind(root), Kind::Null) {
        return Ok(None);
    }
    let path = "$";
    let row_count = required_array(json, root, path)?;
    let mut vessels = Vec::with_capacity(row_count);
    // materialize the whole batch before any refresh mutation can begin
    for index in 0..row_count {
        let row_path = index_path(path, index);
        let row = array_item(json, root, index, path)?;
        required_object(json, row, &row_path)?;
        let class_path = field_path(&row_path, "Class");
        let class = required_field(json, row, "Class", &row_path)?;
        required_object(json, class, &class_path)?;
        let status = required_i64_field(json, row, "Status", &row_path)?;
        vessels.push(WsfVerboseVessel {
            abbreviation: required_owned_string_field(json, row, "VesselAbbrev", &row_path)?,
            ada_accessible: required_bool_field(json, row, "ADAAccessible", &row_path)?,
            ada_info: optional_owned_string(json, row, "ADAInfo", &row_path)?,
            beam: required_owned_string_field(json, row, "Beam", &row_path)?,
            car_deck_restroom: required_bool_field(json, row, "CarDeckRestroom", &row_path)?,
            class_id: required_i64_field(json, class, "ClassID", &class_path)?,
            elevator: required_bool_field(json, row, "Elevator", &row_path)?,
            horsepower: optional_vessel_number(json, row, "Horsepower", &row_path)?,
            length: required_owned_string_field(json, row, "Length", &row_path)?,
            main_cabin_galley: required_bool_field(json, row, "MainCabinGalley", &row_path)?,
            main_cabin_restroom: required_bool_field(json, row, "MainCabinRestroom", &row_path)?,
            max_passenger_count: optional_vessel_number(json, row, "MaxPassengerCount", &row_path)?,
            public_wifi: required_bool_field(json, row, "PublicWifi", &row_path)?,
            regular_deck_space: optional_vessel_number(json, row, "RegDeckSpace", &row_path)?,
            speed_in_knots: optional_vessel_number(json, row, "SpeedInKnots", &row_path)?,
            status: project_vessel_status(status),
            tall_deck_clearance: optional_vessel_number(json, row, "TallDeckClearance", &row_path)?,
            tall_deck_space: optional_vessel_number(json, row, "TallDeckSpace", &row_path)?,
            tonnage: optional_vessel_number(json, row, "Tonnage", &row_path)?,
            vessel_id: required_i64_field(json, row, "VesselID", &row_path)?,
            vessel_name: required_owned_string_field(json, row, "VesselName", &row_path)?,
            year_built: optional_vessel_number(json, row, "YearBuilt", &row_path)?,
            year_rebuilt: optional_vessel_number(json, row, "YearRebuilt", &row_path)?,
        });
    }
    Ok(Some(vessels))
}

/// Project every verbose terminal row in provider order.
pub fn project_wsf_verbose_terminals<J: Json>(
    json: &J,
    root: J::Node,
) -> Result<Option<Vec<WsfVerboseTerminal>>, WsfJsonShapeError> {
    // decoded null preserves the source's missing-terminals skip
    if matches!(json.kind(root), Kind::Null) {
        return Ok(None);
    }
    let path = "$";
    let row_count = required_array(json, root, path)?;
    let mut terminals = Vec::with_capacity(row_count);
    // materialize the whole batch before any refresh mutation can begin
    for index in 0..row_count {
        let row_path = index_path(path, index);
        let row = array_item(json, root, index, path)?;
        required_object(json, row, &row_path)?;
        terminals.push(WsfVerboseTerminal {
            abbreviation: required_owned_string_field(json, row, "TerminalAbbrev", &row_path)?,
            ada_info: optional_terminal_text(json, row, "AdaInfo", &row_path)?,
            address_city: optional_terminal_text(json, row, "City", &row_path)?,
            address_line_one: optional_terminal_text(json, row, "AddressLineOne", &row_path)?,
            address_line_two: optional_terminal_text(json, row, "AddressLineTwo", &row_path)?,
            address_state: optional_terminal_text(json, row, "State", &row_path)?,
            address_zip: optional_terminal_text(json, row, "ZipCode", &row_path)?,
            airport_info: optional_terminal_text(json, row, "AirportInfo", &row_path)?,
            airport_shuttle_info: optional_terminal_text(
                json,
                row,
                "AirportShuttleInfo",
                &row_path,
            )?,
            bicycle_info: optional_terminal_text(json, row, "BikeInfo", &row_path)?,
            bulletins: project_terminal_bulletins(json, row, &row_path)?,
            construction_info: optional_terminal_text(json, row, "ConstructionInfo", &row_path)?,
            elevator: required_bool_field(json, row, "Elevator", &row_path)?,
            food_service: required_bool_field(json, row, "FoodService", &row_path)?,
            food_service_info: optional_terminal_text(json, row, "FoodServiceInfo", &row_path)?,
            latitude: project_wsf_terminal_coordinate(json, row, "Latitude", &row_path)?,
            longitude: project_wsf_terminal_coordinate(json, row, "Longitude", &row_path)?,
            lost_and_found_info: optional_terminal_text(json, row, "LostAndFoundInfo", &row_path)?,
            map_link: optional_terminal_text(json, row, "MapLink", &row_path)?,
            motorcycle_info: optional_terminal_text(json, row, "MotorcycleInfo", &row_path)?,
            overhead_passenger_loading: required_bool_field(
                json,
                row,
                "OverheadPassengerLoading",
                &row_path,
            )?,
            parking_info: optional_terminal_text(json, row, "ParkingInfo", &row_path)?,
            parking_shuttle_info: optional_terminal_text(
                json,
                row,
                "ParkingShuttleInfo",
                &row_path,
            )?,
            restroom: required_bool_field(json, row, "Restroom", &row_path)?,
            security_info: optional_terminal_text(json, row, "SecurityInfo", &row_path)?,
            terminal_id: required_i64_field(json, row, "TerminalID", &row_path)?,
            terminal_name: required_owned_string_field(json, row, "TerminalName", &row_path)?,
            train_info: optional_terminal_text(json, row, "TrainInfo", &row_path)?,
            truck_info: optional_terminal_text(json, row, "TruckInfo", &row_path)?,
            wait_times: project_terminal_wait_times(json, row, &row_path)?,
            waiting_room: required_bool_field(json, row, "WaitingRoom", &row_path)?,
        });
    }
    Ok(Some(terminals))
}

/// Own one required string only after the shared shape check succeeds.
fn required_owned_string_field<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    object_path: &str,
) -> Result<String, WsfJsonShapeError> {
    required_borrowed_string_field(json, object, field, object_path).map(str::to_owned)
}

/// Own one optional string only after the shared shape check succeeds.
fn optional_owned_string<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    object_path: &str,
) -> Result<Option<String>, WsfJsonShapeError> {
    optional_string(json, object, field, object_path).map(|value| value.map(str::to_owned))
}

/// Preserve an unset provider URL even when the surrounding owner name is truthy.
fn optional_camera_owner_url<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    object_path: &str,
) -> Result<WsfCameraOwnerUrl, WsfJsonShapeError> {
    match optional_field(json, object, field, object_path)? {
        None => Ok(WsfCameraOwnerUrl::Absent),
        Some(node) if matches!(json.kind(node), Kind::Null) => Ok(WsfCameraOwnerUrl::Null),
        Some(_) => required_owned_string_field(json, object, field, object_path)
            .map(WsfCameraOwnerUrl::Value),
    }
}

/// Keep a missing terminal string distinct from the provider's explicit null.
fn optional_terminal_text<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    object_path: &str,
) -> Result<WsfTerminalTextPresence, WsfJsonShapeError> {
    match optional_field(json, object, field, object_path)? {
        None => Ok(WsfTerminalTextPresence::Absent),
        Some(node) if matches!(json.kind(node), Kind::Null) => Ok(WsfTerminalTextPresence::Null),
        Some(_) => required_owned_string_field(json, object, field, object_path)
            .map(WsfTerminalTextPresence::Value),
    }
}

/// Preserve exact optional numeric own-field presence while rejecting malformed values.
fn optional_vessel_number<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    object_path: &str,
) -> Result<WsfVesselMetadataNumber, WsfJsonShapeError> {
    match optional_field(json, object, field, object_path)? {
        None => Ok(WsfVesselMetadataNumber::Absent),
        Some(node) => match json.kind(node) {
            Kind::Null => Ok(WsfVesselMetadataNumber::Null),
            Kind::Number(value) if value.is_finite() => Ok(WsfVesselMetadataNumber::Value(value)),
            _ => Err(shape_error(
                &field_path(object_path, field),
                WsfJsonExpected::Number,
                actual_kind(json, node),
            )),
        },
    }
}

/// Preserve source status comparisons for known and future numeric enum values.
fn project_vessel_status(status: i64) -> WsfVesselStatus {
    match status {
        1 => WsfVesselStatus::InService,
        2 => WsfVesselStatus::InMaintenance,
        // every other value is neither service nor maintenance in the source
        _ => WsfVesselStatus::OutOfService,
    }
}

/// Project terminal bulletins without reordering the provider array.
fn project_terminal_bulletins<J: Json>(
    json: &J,
    terminal: J::Node,
    terminal_path: &str,
) -> Result<Vec<WsfTerminalBulletin>, WsfJsonShapeError> {
    let rows_path = field_path(terminal_path, "Bulletins");
    let rows = required_field(json, terminal, "Bulletins", terminal_path)?;
    let row_count = required_array(json, rows, &rows_path)?;
    let mut bulletins = Vec::with_capacity(row_count);
    // preserve bulletin source order for the downstream serial persistence pass
    for index in 0..row_count {
        let row_path = index_path(&rows_path, index);
        let row = array_item(json, rows, index, &rows_path)?;
        required_object(json, row, &row_path)?;
        let updated_at = optional_string(json, row, "BulletinLastUpdated", &row_path)?;
        bulletins.push(WsfTerminalBulletin {
            body_html: required_owned_string_field(json, row, "BulletinText", &row_path)?,
            source_updated_at_seconds: updated_at.map_or(0.0, wsf_date_to_timestamp),
            title: required_owned_string_field(json, row, "BulletinTitle", &row_path)?,
        });
    }
    Ok(bulletins)
}

/// Project terminal wait-time rows without reordering the provider array.
fn project_terminal_wait_times<J: Json>(
    json: &J,
    terminal: J::Node,
    terminal_path: &str,
) -> Result<Vec<WsfTerminalWaitTime>, WsfJsonShapeError> {
    let rows_path = field_path(terminal_path, "WaitTimes");
    let rows = required_field(json, terminal, "WaitTimes", terminal_path)?;
    let row_count = required_array(json, rows, &rows_path)?;
    let mut wait_times = Vec::with_capacity(row_count);
    // preserve wait-time source order for the terminal cache projection
    for index in 0..row_count {
        let row_path = index_path(&rows_path, index);
        let row = array_item(json, rows, index, &rows_path)?;
        required_object(json, row, &row_path)?;
        let updated_at = optional_string(json, row, "WaitTimeLastUpdated", &row_path)?;
        wait_times.push(WsfTerminalWaitTime {
            description: required_owned_string_field(json, row, "WaitTimeNotes", &row_path)?,
            source_updated_at_seconds: updated_at.map_or(0.0, wsf_date_to_timestamp),
            title: optional_terminal_text(json, row, "RouteName", &row_path)?,
        });
    }
    Ok(wait_times)
}
