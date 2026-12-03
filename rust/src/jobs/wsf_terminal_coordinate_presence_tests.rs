use std::collections::HashMap;

use js_json_text::{Json, Kind};

use super::super::super::wsf_json_shape::{WsfJsonActual, WsfJsonExpected};
use super::*;

const LIFECYCLE_SOURCE: &str = include_str!("../../../server/lib/sailingLifecycleNotifications.ts");
const TERMINAL_SOURCE: &str = include_str!("../../../server/lib/wsf/updateTerminals.ts");
const TYPES_SOURCE: &str = include_str!("../../../server/typings/wsf.ts");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Node(usize);

enum Value {
    Null,
    Number(f64),
    String(String),
    Object(HashMap<String, Node>),
}

#[derive(Default)]
struct Fixture {
    values: Vec<Value>,
}

impl Fixture {
    /// Store one decoded fixture value.
    fn push(&mut self, value: Value) -> Node {
        let node = Node(self.values.len());
        self.values.push(value);
        node
    }

    /// Store one explicit JSON null.
    fn null(&mut self) -> Node {
        self.push(Value::Null)
    }

    /// Store one decoded JSON number, including overflow evidence.
    fn number(&mut self, value: f64) -> Node {
        self.push(Value::Number(value))
    }

    /// Store one decoded JSON string.
    fn string(&mut self, value: &str) -> Node {
        self.push(Value::String(value.to_owned()))
    }

    /// Store one own-field-only JSON object.
    fn object(&mut self, fields: Vec<(&str, Node)>) -> Node {
        self.push(Value::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        ))
    }
}

impl Json for Fixture {
    type Node = Node;

    /// Return one scripted decoded kind.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match &self.values[node.0] {
            Value::Null => Kind::Null,
            Value::Number(value) => Kind::Number(*value),
            Value::String(value) => Kind::String(value),
            Value::Object(_) => Kind::Object,
        }
    }

    /// Read one scripted own object field.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match &self.values[node.0] {
            Value::Object(fields) => fields.get(name).copied(),
            Value::Null | Value::Number(_) | Value::String(_) => None,
        }
    }

    /// Non-array fixtures expose no dense length.
    fn array_len(&self, _node: Self::Node) -> Option<usize> {
        None
    }

    /// Non-array fixtures expose no dense items.
    fn array_item(&self, _node: Self::Node, _index: usize) -> Option<Self::Node> {
        None
    }
}

/// Preserve absent, explicit-null, and finite coordinate states independently.
#[test]
fn decoded_coordinate_retains_exact_source_presence() {
    let mut json = Fixture::default();
    let latitude = json.null();
    let longitude = json.number(-122.5);
    let root = json.object(vec![("Latitude", latitude), ("Longitude", longitude)]);
    assert_eq!(
        project_wsf_terminal_coordinate(&json, root, "Missing", "$[0]").unwrap(),
        WsfTerminalCoordinatePresence::Absent
    );
    assert_eq!(
        project_wsf_terminal_coordinate(&json, root, "Latitude", "$[0]").unwrap(),
        WsfTerminalCoordinatePresence::Null
    );
    assert_eq!(
        project_wsf_terminal_coordinate(&json, root, "Longitude", "$[0]").unwrap(),
        WsfTerminalCoordinatePresence::Value(-122.5)
    );
}

/// Reject malformed and nonfinite coordinates with the shared optional-number shape contract.
#[test]
fn decoded_coordinate_retains_strict_optional_number_validation() {
    let mut json = Fixture::default();
    let text = json.string("47.6");
    let overflow = json.number(f64::INFINITY);
    let root = json.object(vec![("Latitude", text), ("Longitude", overflow)]);
    let text_error =
        project_wsf_terminal_coordinate(&json, root, "Latitude", "$").expect_err("string");
    assert_eq!(text_error.path, "$.Latitude");
    assert_eq!(text_error.expected, WsfJsonExpected::Number);
    assert_eq!(text_error.actual, WsfJsonActual::String);
    let overflow_error =
        project_wsf_terminal_coordinate(&json, root, "Longitude", "$").expect_err("overflow");
    assert_eq!(overflow_error.path, "$.Longitude");
    assert_eq!(overflow_error.expected, WsfJsonExpected::Number);
    assert_eq!(overflow_error.actual, WsfJsonActual::Number);
}

/// Match JavaScript subtraction coercion without assigning a reusable coordinate default.
#[test]
fn lifecycle_arithmetic_coercion_matches_undefined_null_and_number() {
    assert!(
        WsfTerminalCoordinatePresence::Absent
            .js_arithmetic_number()
            .is_nan()
    );
    assert_eq!(
        WsfTerminalCoordinatePresence::Null.js_arithmetic_number(),
        0.0
    );
    assert_eq!(
        WsfTerminalCoordinatePresence::Value(-122.5).js_arithmetic_number(),
        -122.5
    );
}

/// Expose the exact omit, null, and number actions used by source JSON serialization.
#[test]
fn wire_projection_retains_exact_property_presence() {
    assert_eq!(
        WsfTerminalCoordinatePresence::Absent.wire_value(),
        WsfTerminalCoordinateWireValue::Omit
    );
    assert_eq!(
        WsfTerminalCoordinatePresence::Null.wire_value(),
        WsfTerminalCoordinateWireValue::Null
    );
    assert_eq!(
        WsfTerminalCoordinatePresence::Value(47.6).wire_value(),
        WsfTerminalCoordinateWireValue::Value(47.6)
    );
}

/// Ground projection and arithmetic behavior in the actual TypeScript owners.
#[test]
fn actual_sources_assign_raw_coordinates_and_subtract_them_without_defaults() {
    assert!(TERMINAL_SOURCE.contains("latitude: TerminalData.Latitude"));
    assert!(TERMINAL_SOURCE.contains("longitude: TerminalData.Longitude"));
    assert!(LIFECYCLE_SOURCE.contains("second.latitude - first.latitude"));
    assert!(LIFECYCLE_SOURCE.contains("second.longitude - first.longitude"));
    assert!(TYPES_SOURCE.contains("Latitude?: number;"));
    assert!(TYPES_SOURCE.contains("Longitude?: number;"));
}
