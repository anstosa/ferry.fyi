//! Project bounded Google provider values from the shared decoded-JSON view.

use js_json_text::{Json, Kind};

use super::{
    google_places_provider::{
        GooglePlacePrediction, GooglePlacesEntry, GooglePlacesResponse, GooglePlacesSuggestions,
    },
    google_routes_provider::{
        GoogleGeocoderStatus, GoogleManualOriginEvidence, GoogleRouteCandidate, GoogleRouteLeg,
        GoogleRouteStep, GoogleRouteTraversal, GoogleRouteWarning, GoogleRoutesBodyOutcome,
        GoogleRoutesResponse,
    },
};

/// Reject only decoded-view inconsistencies that cannot occur in ordinary JSON.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GoogleProviderJsonError {
    InvalidView,
    UnexpectedNormalization,
}

/// Preserve whether source flatMap would throw before producing route steps.
enum ProjectedLegs {
    Value(Option<Vec<GoogleRouteLeg>>),
    Throws,
}

/// Project one successful Google Routes body without retaining unneeded raw fields.
pub fn project_google_routes_response<J: Json>(
    json: &J,
    root: J::Node,
) -> Result<GoogleRoutesResponse, GoogleProviderJsonError> {
    // null is the only ordinary json top level whose direct property read throws
    if matches!(json.kind(root), Kind::Null) {
        return Err(GoogleProviderJsonError::UnexpectedNormalization);
    }
    Ok(GoogleRoutesResponse {
        fallback_routing_mode: nested_string(json, root, &["fallbackInfo", "routingMode"]),
        manual_origin: project_manual_origin(json, root),
        routes: project_routes(json, json.field(root, "routes"))?,
    })
}

/// Classify one decoded body into the provider's exact post-settlement outcome.
pub fn project_google_routes_body_outcome<E, J: Json>(
    json: &J,
    root: J::Node,
) -> GoogleRoutesBodyOutcome<E> {
    match project_google_routes_response(json, root) {
        Ok(response) => GoogleRoutesBodyOutcome::Decoded(response),
        Err(GoogleProviderJsonError::UnexpectedNormalization) => {
            GoogleRoutesBodyOutcome::UnexpectedNormalization
        }
        Err(GoogleProviderJsonError::InvalidView) => GoogleRoutesBodyOutcome::Invalid,
    }
}

/// Project one successful Google Places body while preserving array-vs-other state.
pub fn project_google_places_response<J: Json>(
    json: &J,
    root: J::Node,
) -> Result<GooglePlacesResponse, GoogleProviderJsonError> {
    // TypeScript rejects null, arrays, and primitives before reading suggestions
    if !matches!(json.kind(root), Kind::Object) {
        return Ok(GooglePlacesResponse::Other);
    }
    let suggestions = match json.field(root, "suggestions") {
        None => None,
        Some(node) if matches!(json.kind(node), Kind::Null) => None,
        Some(node) if matches!(json.kind(node), Kind::Array) => {
            let count = json
                .array_len(node)
                .ok_or(GoogleProviderJsonError::InvalidView)?;
            // the canonical provider rejects more than five entries without reading them
            if count > 5 {
                return Ok(GooglePlacesResponse::Object {
                    suggestions: Some(GooglePlacesSuggestions::Other),
                });
            }
            let mut entries = Vec::with_capacity(count);
            // preserve every dense array entry for the provider's five-item bound
            for index in 0..count {
                let entry = json
                    .array_item(node, index)
                    .ok_or(GoogleProviderJsonError::InvalidView)?;
                entries.push(project_place_entry(json, entry));
            }
            Some(GooglePlacesSuggestions::Array(entries))
        }
        Some(_) => Some(GooglePlacesSuggestions::Other),
    };
    Ok(GooglePlacesResponse::Object { suggestions })
}

/// Project `routes` only when the source's `Array.isArray` test succeeds.
fn project_routes<J: Json>(
    json: &J,
    node: Option<J::Node>,
) -> Result<Option<Vec<GoogleRouteCandidate>>, GoogleProviderJsonError> {
    let Some(node) = node else {
        return Ok(None);
    };
    // nonarrays match the source's failed Array.isArray branch
    if !matches!(json.kind(node), Kind::Array) {
        return Ok(None);
    }
    let count = json
        .array_len(node)
        .ok_or(GoogleProviderJsonError::InvalidView)?;
    let mut routes = Vec::with_capacity(count);
    // preserve provider alternative order for the first land-only selection
    for index in 0..count {
        let route = json
            .array_item(node, index)
            .ok_or(GoogleProviderJsonError::InvalidView)?;
        // defer null route access until find reaches this alternative
        if matches!(json.kind(route), Kind::Null) {
            routes.push(malformed_route());
            continue;
        }
        let legs = match project_legs(json, json.field(route, "legs"))? {
            ProjectedLegs::Value(legs) => legs,
            // flatMap failure belongs to this alternative's deferred traversal
            ProjectedLegs::Throws => {
                routes.push(malformed_route());
                continue;
            }
        };
        routes.push(GoogleRouteCandidate {
            duration: string_field(json, route, "duration"),
            legs,
            static_duration: string_field(json, route, "staticDuration"),
            traversal: GoogleRouteTraversal::Decoded,
            warnings: project_warnings(json, json.field(route, "warnings"))?,
        });
    }
    Ok(Some(routes))
}

/// Match optional chaining followed by `flatMap` on the optional legs field.
fn project_legs<J: Json>(
    json: &J,
    node: Option<J::Node>,
) -> Result<ProjectedLegs, GoogleProviderJsonError> {
    let Some(node) = node else {
        return Ok(ProjectedLegs::Value(None));
    };
    // nullish legs produce the source's empty flattened step list
    if matches!(json.kind(node), Kind::Null) {
        return Ok(ProjectedLegs::Value(None));
    }
    // present nonarray legs lack the required flatMap method
    if !matches!(json.kind(node), Kind::Array) {
        return Ok(ProjectedLegs::Throws);
    }
    let count = json
        .array_len(node)
        .ok_or(GoogleProviderJsonError::InvalidView)?;
    let mut legs = Vec::with_capacity(count);
    // preserve each leg because every returned step contributes evidence
    for index in 0..count {
        let leg = json
            .array_item(node, index)
            .ok_or(GoogleProviderJsonError::InvalidView)?;
        // a direct steps property read from null throws
        if matches!(json.kind(leg), Kind::Null) {
            return Ok(ProjectedLegs::Throws);
        }
        legs.push(GoogleRouteLeg {
            steps: project_steps(json, json.field(leg, "steps"))?,
        });
    }
    Ok(ProjectedLegs::Value(Some(legs)))
}

/// Preserve every typed step needed by the ferry-recursion policy.
fn project_steps<J: Json>(
    json: &J,
    node: Option<J::Node>,
) -> Result<Option<Vec<GoogleRouteStep>>, GoogleProviderJsonError> {
    let Some(node) = node else {
        return Ok(None);
    };
    // nullish callback results flatten to no steps
    if matches!(json.kind(node), Kind::Null) {
        return Ok(None);
    }
    if !matches!(json.kind(node), Kind::Array) {
        // flatMap retains one nonarray callback result as the step value itself
        return Ok(Some(vec![project_step(json, node)]));
    }
    let count = json
        .array_len(node)
        .ok_or(GoogleProviderJsonError::InvalidView)?;
    let mut steps = Vec::with_capacity(count);
    // preserve every dense step because ferry evidence may appear anywhere
    for index in 0..count {
        let step = json
            .array_item(node, index)
            .ok_or(GoogleProviderJsonError::InvalidView)?;
        steps.push(project_step(json, step));
    }
    Ok(Some(steps))
}

/// Project one flattened step value or its deferred null-access failure.
fn project_step<J: Json>(json: &J, step: J::Node) -> GoogleRouteStep {
    // defer a null step property failure until a source scan reaches it
    if matches!(json.kind(step), Kind::Null) {
        return GoogleRouteStep {
            traversal: GoogleRouteTraversal::Throws,
            ..GoogleRouteStep::default()
        };
    }
    GoogleRouteStep {
        maneuver: nested_string(json, step, &["navigationInstruction", "maneuver"]),
        traversal: GoogleRouteTraversal::Decoded,
        transit_vehicle_type: nested_string(
            json,
            step,
            &["transitDetails", "transitLine", "vehicle", "type"],
        ),
        travel_mode: string_field(json, step, "travelMode"),
    }
}

/// Build one field-free route whose direct source traversal throws.
fn malformed_route() -> GoogleRouteCandidate {
    GoogleRouteCandidate {
        traversal: GoogleRouteTraversal::Throws,
        ..GoogleRouteCandidate::default()
    }
}

/// Keep string warnings and mark every other dense array entry as ignored.
fn project_warnings<J: Json>(
    json: &J,
    node: Option<J::Node>,
) -> Result<Option<Vec<GoogleRouteWarning>>, GoogleProviderJsonError> {
    let Some(node) = node else {
        return Ok(None);
    };
    // only arrays reach the source warning string filter
    if !matches!(json.kind(node), Kind::Array) {
        return Ok(None);
    }
    let count = json
        .array_len(node)
        .ok_or(GoogleProviderJsonError::InvalidView)?;
    let mut warnings = Vec::with_capacity(count);
    // preserve array order while discarding each nonstring warning value
    for index in 0..count {
        let item = json
            .array_item(node, index)
            .ok_or(GoogleProviderJsonError::InvalidView)?;
        warnings.push(match json.kind(item) {
            Kind::String(value) => GoogleRouteWarning::Text(value.to_owned()),
            _ => GoogleRouteWarning::Other,
        });
    }
    Ok(Some(warnings))
}

/// Preserve the manual-geocoder status cases used by the source admission rule.
fn project_manual_origin<J: Json>(json: &J, root: J::Node) -> Option<GoogleManualOriginEvidence> {
    let geocoding = json.field(root, "geocodingResults")?;
    // optional chaining treats null geocoding results as missing
    if matches!(json.kind(geocoding), Kind::Null) {
        return None;
    }
    let origin = json.field(geocoding, "origin")?;
    // `if (!origin)` rejects every JSON-falsy origin before status inspection
    if json_falsy(json.kind(origin)) {
        return None;
    }
    let status = json
        .field(origin, "geocoderStatus")
        .map(|node| match json.kind(node) {
            Kind::String(value) => GoogleGeocoderStatus::String(value.to_owned()),
            // arrays are objects in JavaScript and expose an absent `code` property
            Kind::Object | Kind::Array => match json.field(node, "code") {
                None => GoogleGeocoderStatus::Object { code: None },
                Some(code) => match json.kind(code) {
                    Kind::Number(value) => GoogleGeocoderStatus::Object { code: Some(value) },
                    // present null and nonnumber codes fail the exact undefined-or-zero test
                    _ => GoogleGeocoderStatus::Other,
                },
            },
            Kind::Null | Kind::Bool(_) | Kind::Number(_) => GoogleGeocoderStatus::Other,
        });
    Some(GoogleManualOriginEvidence {
        partial_match: bool_field(json, origin, "partialMatch"),
        status,
    })
}

/// Ignore query predictions and retain only bounded place-prediction fields.
fn project_place_entry<J: Json>(json: &J, entry: J::Node) -> GooglePlacesEntry {
    // entry optional chaining turns null into an ignored prediction
    if matches!(json.kind(entry), Kind::Null) {
        return GooglePlacesEntry::Other;
    }
    let Some(prediction) = json.field(entry, "placePrediction") else {
        return GooglePlacesEntry::Other;
    };
    // prediction optional chaining turns null into absent fields
    if matches!(json.kind(prediction), Kind::Null) {
        return GooglePlacesEntry::Other;
    }
    let secondary_text = match nested_nullable_string(
        json,
        prediction,
        &["structuredFormat", "secondaryText", "text"],
    ) {
        Ok(value) => value,
        // typescript defaults only nullish text and rejects a present nonstring value
        Err(()) => return GooglePlacesEntry::Other,
    };
    GooglePlacesEntry::Place(GooglePlacePrediction {
        address: nested_string(json, prediction, &["text", "text"]),
        place_id: string_field(json, prediction, "placeId"),
        primary_text: nested_string(json, prediction, &["structuredFormat", "mainText", "text"]),
        secondary_text,
    })
}

/// Preserve a nullish optional string while rejecting a present wrong terminal type.
fn nested_nullable_string<J: Json>(
    json: &J,
    root: J::Node,
    path: &[&str],
) -> Result<Option<String>, ()> {
    let mut current = root;
    // optional chaining turns every missing or null intermediate into undefined
    for field in path {
        let Some(node) = json.field(current, field) else {
            return Ok(None);
        };
        // a null intermediate short-circuits the remaining optional chain
        if matches!(json.kind(node), Kind::Null) {
            return Ok(None);
        }
        current = node;
    }
    match json.kind(current) {
        Kind::String(value) => Ok(Some(value.to_owned())),
        _ => Err(()),
    }
}

/// Walk an optional property chain and retain only a final string.
fn nested_string<J: Json>(json: &J, root: J::Node, path: &[&str]) -> Option<String> {
    let mut current = root;
    // walk only reviewed provider fields in their source access order
    for field in path {
        current = json.field(current, field)?;
        // a null intermediate short-circuits the remaining optional chain
        if matches!(json.kind(current), Kind::Null) {
            return None;
        }
    }
    match json.kind(current) {
        Kind::String(value) => Some(value.to_owned()),
        _ => None,
    }
}

/// Read one exact string field without JavaScript coercion.
fn string_field<J: Json>(json: &J, root: J::Node, field: &str) -> Option<String> {
    let node = json.field(root, field)?;
    match json.kind(node) {
        Kind::String(value) => Some(value.to_owned()),
        _ => None,
    }
}

/// Read one exact boolean field without JavaScript coercion.
fn bool_field<J: Json>(json: &J, root: J::Node, field: &str) -> Option<bool> {
    let node = json.field(root, field)?;
    match json.kind(node) {
        Kind::Bool(value) => Some(value),
        _ => None,
    }
}

/// Apply JavaScript truthiness to ordinary decoded JSON values.
fn json_falsy(kind: Kind<'_>) -> bool {
    matches!(kind, Kind::Null | Kind::Bool(false) | Kind::String(""))
        || matches!(kind, Kind::Number(value) if value == 0.0 || value.is_nan())
}

#[cfg(test)]
#[path = "google_provider_json_tests.rs"]
mod tests;
