//! Project paid public POST bodies from an ordinary decoded-JSON view.

use js_json_text::{Json, Kind};

use super::{
    address_suggestions::AddressSuggestionInputCandidate,
    sailing_recommendations::{
        RecommendationOriginCandidate, SailingRecommendationRequestCandidate,
    },
};

/// Add exact own-key counts without widening the shared provider JSON trait.
pub trait PaidPublicRequestJson: Json {
    /// Return the number of own enumerable keys for one decoded object.
    fn object_len(&self, node: Self::Node) -> Option<usize>;
}

/// Reject inconsistent decoded views rather than silently accepting unknown fields.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaidPublicRequestJsonError {
    InvalidObjectView,
}

/// Preserve exact object shape and string state for the address route validator.
pub fn project_address_suggestion_candidate<J: PaidPublicRequestJson>(
    json: &J,
    root: J::Node,
) -> Result<AddressSuggestionInputCandidate, PaidPublicRequestJsonError> {
    let is_object = matches!(json.kind(root), Kind::Object);
    // arrays null and primitives all fail the canonical object gate
    if !is_object {
        return Ok(AddressSuggestionInputCandidate {
            has_unknown_keys: false,
            input: None,
            is_object: false,
            key_count: 0,
        });
    }
    let key_count = json
        .object_len(root)
        .ok_or(PaidPublicRequestJsonError::InvalidObjectView)?;
    let input_node = json.field(root, "input");
    Ok(AddressSuggestionInputCandidate {
        has_unknown_keys: compare_key_count(key_count, usize::from(input_node.is_some()))?,
        input: input_node.and_then(|node| exact_string(json, node)),
        is_object: true,
        key_count,
    })
}

/// Preserve all top-level and discriminated-origin shape evidence for validation.
pub fn project_sailing_recommendation_candidate<J: PaidPublicRequestJson>(
    json: &J,
    root: J::Node,
) -> Result<SailingRecommendationRequestCandidate, PaidPublicRequestJsonError> {
    // nonobjects become a candidate that canonical validation rejects
    if !matches!(json.kind(root), Kind::Object) {
        return Ok(empty_sailing_candidate());
    }
    let key_count = json
        .object_len(root)
        .ok_or(PaidPublicRequestJsonError::InvalidObjectView)?;
    const FIELDS: [&str; 5] = [
        "arrivingTerminalId",
        "bufferMinutes",
        "departingTerminalId",
        "mode",
        "origin",
    ];
    let known_count = FIELDS
        .iter()
        .filter(|field| json.field(root, field).is_some())
        .count();
    Ok(SailingRecommendationRequestCandidate {
        arriving_terminal_id: string_field(json, root, "arrivingTerminalId"),
        buffer_minutes: number_field(json, root, "bufferMinutes"),
        departing_terminal_id: string_field(json, root, "departingTerminalId"),
        has_unknown_keys: compare_key_count(key_count, known_count)?,
        key_count,
        mode: string_field(json, root, "mode"),
        origin: project_origin(json, json.field(root, "origin"))?,
    })
}

/// Project one exact discriminated origin without retaining undeclared fields.
fn project_origin<J: PaidPublicRequestJson>(
    json: &J,
    node: Option<J::Node>,
) -> Result<RecommendationOriginCandidate, PaidPublicRequestJsonError> {
    let Some(node) = node else {
        return Ok(RecommendationOriginCandidate::Invalid);
    };
    // arrays null and primitives do not satisfy an origin discriminator
    if !matches!(json.kind(node), Kind::Object) {
        return Ok(RecommendationOriginCandidate::Invalid);
    }
    let key_count = json
        .object_len(node)
        .ok_or(PaidPublicRequestJsonError::InvalidObjectView)?;
    let kind = string_field(json, node, "kind");
    Ok(match kind.as_deref() {
        Some("address") => {
            let known = ["address", "kind"]
                .iter()
                .filter(|field| json.field(node, field).is_some())
                .count();
            RecommendationOriginCandidate::Address {
                address: string_field(json, node, "address"),
                has_unknown_keys: compare_key_count(key_count, known)?,
                key_count,
            }
        }
        Some("coordinates") => {
            let known = ["kind", "latitude", "longitude"]
                .iter()
                .filter(|field| json.field(node, field).is_some())
                .count();
            RecommendationOriginCandidate::Coordinates {
                has_unknown_keys: compare_key_count(key_count, known)?,
                key_count,
                latitude: number_field(json, node, "latitude"),
                longitude: number_field(json, node, "longitude"),
            }
        }
        Some("place") => {
            let known = ["kind", "placeId"]
                .iter()
                .filter(|field| json.field(node, field).is_some())
                .count();
            RecommendationOriginCandidate::Place {
                has_unknown_keys: compare_key_count(key_count, known)?,
                key_count,
                place_id: string_field(json, node, "placeId"),
            }
        }
        _ => RecommendationOriginCandidate::Invalid,
    })
}

/// Build a rejected nonobject/missing-body candidate without invented fields.
fn empty_sailing_candidate() -> SailingRecommendationRequestCandidate {
    SailingRecommendationRequestCandidate {
        arriving_terminal_id: None,
        buffer_minutes: None,
        departing_terminal_id: None,
        has_unknown_keys: false,
        key_count: 0,
        mode: None,
        origin: RecommendationOriginCandidate::Invalid,
    }
}

/// Reject an internally inconsistent object view before deriving unknown keys.
fn compare_key_count(
    key_count: usize,
    known_count: usize,
) -> Result<bool, PaidPublicRequestJsonError> {
    // a view cannot expose more known own fields than its total own-field count
    if known_count > key_count {
        return Err(PaidPublicRequestJsonError::InvalidObjectView);
    }
    Ok(key_count > known_count)
}

/// Read one exact string value.
fn exact_string<J: Json>(json: &J, node: J::Node) -> Option<String> {
    match json.kind(node) {
        Kind::String(value) => Some(value.to_owned()),
        _ => None,
    }
}

/// Read one exact string field.
fn string_field<J: Json>(json: &J, root: J::Node, field: &str) -> Option<String> {
    json.field(root, field)
        .and_then(|node| exact_string(json, node))
}

/// Read one exact number field.
fn number_field<J: Json>(json: &J, root: J::Node, field: &str) -> Option<f64> {
    let node = json.field(root, field)?;
    match json.kind(node) {
        Kind::Number(value) => Some(value),
        _ => None,
    }
}

#[cfg(test)]
#[path = "paid_public_request_json_tests.rs"]
mod tests;
