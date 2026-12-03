//! Preserve WSF terminal coordinate presence through source arithmetic and public wire boundaries.

use js_json_text::{Json, Kind};

use super::super::wsf_json_shape::{WsfJsonShapeError, optional_field, optional_number};

use super::super::wsf_terminal_refresh::WsfTerminalCoordinatePresence;

#[cfg(test)]
use super::super::wsf_terminal_refresh::WsfTerminalCoordinateWireValue;

/// Decode one optional terminal coordinate without collapsing missing and explicit null.
pub fn project_wsf_terminal_coordinate<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    object_path: &str,
) -> Result<WsfTerminalCoordinatePresence, WsfJsonShapeError> {
    match optional_field(json, object, field, object_path)? {
        None => Ok(WsfTerminalCoordinatePresence::Absent),
        Some(node) if matches!(json.kind(node), Kind::Null) => {
            Ok(WsfTerminalCoordinatePresence::Null)
        }
        Some(_) => {
            let value = optional_number(json, object, field, object_path)?
                .expect("a present non-null coordinate validated as a number");
            Ok(WsfTerminalCoordinatePresence::Value(value))
        }
    }
}

#[cfg(test)]
#[path = "wsf_terminal_coordinate_presence_tests.rs"]
mod tests;
