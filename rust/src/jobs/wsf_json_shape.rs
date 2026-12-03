//! Validate typed WSF job fields from an already-decoded JSON view.

use js_json_text::{Json, Kind};
use std::fmt;

const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// Name the value shape required at one provider path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfJsonExpected {
    Present,
    Object,
    Array,
    String,
    Number,
    Boolean,
    Integer,
}

/// Name the decoded value shape actually observed at one provider path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfJsonActual {
    Missing,
    Null,
    Object,
    Array,
    String,
    Number,
    Boolean,
}

/// Keep malformed job data separate from HTTP and JSON-syntax failures.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfJsonShapeError {
    pub path: String,
    pub expected: WsfJsonExpected,
    pub actual: WsfJsonActual,
}

impl fmt::Display for WsfJsonShapeError {
    /// Render one stable diagnostic without copying provider values.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "invalid WSF JSON at {}: expected {:?}, found {:?}",
            self.path, self.expected, self.actual
        )
    }
}

impl std::error::Error for WsfJsonShapeError {}

/// Append one object field to a diagnostic path.
pub fn field_path(path: &str, field: &str) -> String {
    format!("{path}.{field}")
}

/// Append one array index to a diagnostic path.
pub fn index_path(path: &str, index: usize) -> String {
    format!("{path}[{index}]")
}

/// Classify one decoded JSON node without retaining borrowed data.
pub fn actual_kind<J: Json>(json: &J, node: J::Node) -> WsfJsonActual {
    match json.kind(node) {
        Kind::Null => WsfJsonActual::Null,
        Kind::Bool(_) => WsfJsonActual::Boolean,
        Kind::Number(_) => WsfJsonActual::Number,
        Kind::String(_) => WsfJsonActual::String,
        Kind::Array => WsfJsonActual::Array,
        Kind::Object => WsfJsonActual::Object,
    }
}

/// Report JavaScript falsiness for every decoded JSON scalar.
pub fn is_json_falsy<J: Json>(json: &J, node: J::Node) -> bool {
    match json.kind(node) {
        Kind::Null | Kind::Bool(false) | Kind::String("") => true,
        Kind::Number(value) => value == 0.0 || value.is_nan(),
        Kind::Bool(true) | Kind::String(_) | Kind::Array | Kind::Object => false,
    }
}

/// Construct one path-aware shape failure.
pub fn shape_error(
    path: &str,
    expected: WsfJsonExpected,
    actual: WsfJsonActual,
) -> WsfJsonShapeError {
    WsfJsonShapeError {
        path: path.to_owned(),
        expected,
        actual,
    }
}

/// Require an object and return the validated node.
pub fn required_object<J: Json>(
    json: &J,
    node: J::Node,
    path: &str,
) -> Result<J::Node, WsfJsonShapeError> {
    // reject primitives before any own-field lookup
    if !matches!(json.kind(node), Kind::Object) {
        return Err(shape_error(
            path,
            WsfJsonExpected::Object,
            actual_kind(json, node),
        ));
    }
    Ok(node)
}

/// Require an array and return its dense decoded length.
pub fn required_array<J: Json>(
    json: &J,
    node: J::Node,
    path: &str,
) -> Result<usize, WsfJsonShapeError> {
    // validate both the node kind and dense-array view contract
    if !matches!(json.kind(node), Kind::Array) {
        return Err(shape_error(
            path,
            WsfJsonExpected::Array,
            actual_kind(json, node),
        ));
    }
    json.array_len(node)
        .ok_or_else(|| shape_error(path, WsfJsonExpected::Array, WsfJsonActual::Array))
}

/// Require one own object field without assigning a business default.
pub fn required_field<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    path: &str,
) -> Result<J::Node, WsfJsonShapeError> {
    required_object(json, object, path)?;
    json.field(object, field).ok_or_else(|| {
        shape_error(
            &field_path(path, field),
            WsfJsonExpected::Present,
            WsfJsonActual::Missing,
        )
    })
}

/// Read one optional own object field while preserving explicit null.
pub fn optional_field<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    path: &str,
) -> Result<Option<J::Node>, WsfJsonShapeError> {
    required_object(json, object, path)?;
    Ok(json.field(object, field))
}

/// Require one present dense array item.
pub fn array_item<J: Json>(
    json: &J,
    array: J::Node,
    index: usize,
    path: &str,
) -> Result<J::Node, WsfJsonShapeError> {
    let length = required_array(json, array, path)?;
    // reject out-of-range and invalid sparse views identically
    if index >= length {
        return Err(shape_error(
            &index_path(path, index),
            WsfJsonExpected::Present,
            WsfJsonActual::Missing,
        ));
    }
    json.array_item(array, index).ok_or_else(|| {
        shape_error(
            &index_path(path, index),
            WsfJsonExpected::Present,
            WsfJsonActual::Missing,
        )
    })
}

/// Require one string node and borrow its decoded text.
pub fn required_string<'a, J: Json>(
    json: &'a J,
    node: J::Node,
    path: &str,
) -> Result<&'a str, WsfJsonShapeError> {
    match json.kind(node) {
        Kind::String(value) => Ok(value),
        _ => Err(shape_error(
            path,
            WsfJsonExpected::String,
            actual_kind(json, node),
        )),
    }
}

/// Read a missing-or-null string field without accepting another type.
pub fn optional_string<'a, J: Json>(
    json: &'a J,
    object: J::Node,
    field: &str,
    path: &str,
) -> Result<Option<&'a str>, WsfJsonShapeError> {
    match optional_field(json, object, field, path)? {
        None => Ok(None),
        Some(node) if matches!(json.kind(node), Kind::Null) => Ok(None),
        Some(node) => match json.kind(node) {
            Kind::String(value) => Ok(Some(value)),
            _ => Err(shape_error(
                &field_path(path, field),
                WsfJsonExpected::String,
                actual_kind(json, node),
            )),
        },
    }
}

/// Require one finite decoded JSON number.
pub fn required_number<J: Json>(
    json: &J,
    node: J::Node,
    path: &str,
) -> Result<f64, WsfJsonShapeError> {
    match json.kind(node) {
        Kind::Number(value) if value.is_finite() => Ok(value),
        _ => Err(shape_error(
            path,
            WsfJsonExpected::Number,
            actual_kind(json, node),
        )),
    }
}

/// Read a missing-or-null finite number field without coercion.
pub fn optional_number<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    path: &str,
) -> Result<Option<f64>, WsfJsonShapeError> {
    match optional_field(json, object, field, path)? {
        None => Ok(None),
        Some(node) if matches!(json.kind(node), Kind::Null) => Ok(None),
        Some(node) => match json.kind(node) {
            Kind::Number(value) if value.is_finite() => Ok(Some(value)),
            _ => Err(shape_error(
                &field_path(path, field),
                WsfJsonExpected::Number,
                actual_kind(json, node),
            )),
        },
    }
}

/// Require one exact JavaScript-safe signed integer JSON number.
pub fn required_i64<J: Json>(
    json: &J,
    node: J::Node,
    path: &str,
) -> Result<i64, WsfJsonShapeError> {
    let value = required_number(json, node, path)?;
    // downstream integer text must retain the source's exact number identity
    if value.fract() != 0.0 || value.abs() > MAX_SAFE_INTEGER {
        return Err(shape_error(
            path,
            WsfJsonExpected::Integer,
            WsfJsonActual::Number,
        ));
    }
    Ok(value as i64)
}

/// Require one decoded JSON boolean.
pub fn required_bool<J: Json>(
    json: &J,
    node: J::Node,
    path: &str,
) -> Result<bool, WsfJsonShapeError> {
    match json.kind(node) {
        Kind::Bool(value) => Ok(value),
        _ => Err(shape_error(
            path,
            WsfJsonExpected::Boolean,
            actual_kind(json, node),
        )),
    }
}

/// Require one string own field and borrow its decoded text.
pub fn required_string_field<'a, J: Json>(
    json: &'a J,
    object: J::Node,
    field: &str,
    path: &str,
) -> Result<&'a str, WsfJsonShapeError> {
    let node = required_field(json, object, field, path)?;
    match json.kind(node) {
        Kind::String(value) => Ok(value),
        _ => Err(shape_error(
            &field_path(path, field),
            WsfJsonExpected::String,
            actual_kind(json, node),
        )),
    }
}

/// Require one finite numeric own field without coercion.
pub fn required_number_field<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    path: &str,
) -> Result<f64, WsfJsonShapeError> {
    let node = required_field(json, object, field, path)?;
    match json.kind(node) {
        Kind::Number(value) if value.is_finite() => Ok(value),
        _ => Err(shape_error(
            &field_path(path, field),
            WsfJsonExpected::Number,
            actual_kind(json, node),
        )),
    }
}

/// Require one exact JavaScript-safe signed integer own field.
pub fn required_i64_field<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    path: &str,
) -> Result<i64, WsfJsonShapeError> {
    let node = required_field(json, object, field, path)?;
    let value = match json.kind(node) {
        Kind::Number(value) if value.is_finite() => value,
        _ => {
            return Err(shape_error(
                &field_path(path, field),
                WsfJsonExpected::Number,
                actual_kind(json, node),
            ));
        }
    };
    // downstream integer text must retain the source's exact number identity
    if value.fract() != 0.0 || value.abs() > MAX_SAFE_INTEGER {
        return Err(shape_error(
            &field_path(path, field),
            WsfJsonExpected::Integer,
            WsfJsonActual::Number,
        ));
    }
    Ok(value as i64)
}

/// Require one boolean own field without coercion.
pub fn required_bool_field<J: Json>(
    json: &J,
    object: J::Node,
    field: &str,
    path: &str,
) -> Result<bool, WsfJsonShapeError> {
    let node = required_field(json, object, field, path)?;
    match json.kind(node) {
        Kind::Bool(value) => Ok(value),
        _ => Err(shape_error(
            &field_path(path, field),
            WsfJsonExpected::Boolean,
            actual_kind(json, node),
        )),
    }
}
