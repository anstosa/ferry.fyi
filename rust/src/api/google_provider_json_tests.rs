use super::*;

enum Item<'a> {
    Null,
    Bool(bool),
    Number(f64),
    String(&'a str),
    Array(&'a [usize]),
    Object(&'a [(&'a str, usize)]),
}

struct Graph<'a>(&'a [Item<'a>]);

impl Json for Graph<'_> {
    type Node = usize;

    // classify one ordinary decoded fixture node
    fn kind(&self, node: usize) -> Kind<'_> {
        match self.0[node] {
            Item::Null => Kind::Null,
            Item::Bool(value) => Kind::Bool(value),
            Item::Number(value) => Kind::Number(value),
            Item::String(value) => Kind::String(value),
            Item::Array(_) => Kind::Array,
            Item::Object(_) => Kind::Object,
        }
    }

    // expose only one object's own decoded fields
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        match self.0[node] {
            Item::Object(fields) => fields
                .iter()
                .find_map(|(field, value)| (*field == name).then_some(*value)),
            _ => None,
        }
    }

    // report the exact dense-array length
    fn array_len(&self, node: usize) -> Option<usize> {
        match self.0[node] {
            Item::Array(items) => Some(items.len()),
            _ => None,
        }
    }

    // preserve one dense-array item's position
    fn array_item(&self, node: usize, index: usize) -> Option<usize> {
        match self.0[node] {
            Item::Array(items) => items.get(index).copied(),
            _ => None,
        }
    }
}

#[test]
// retain exactly the nested route evidence consumed by normalization
fn projects_nested_routes_without_raw_fields() {
    let graph = Graph(&[
        Item::Object(&[
            ("routes", 1),
            ("fallbackInfo", 2),
            ("geocodingResults", 3),
            ("unreviewedRaw", 30),
        ]),
        Item::Array(&[4]),
        Item::Object(&[("routingMode", 5), ("reason", 30)]),
        Item::Object(&[("origin", 6)]),
        Item::Object(&[
            ("duration", 7),
            ("staticDuration", 8),
            ("warnings", 9),
            ("legs", 10),
            ("polyline", 30),
        ]),
        Item::String("FALLBACK_TRAFFIC_UNAWARE"),
        Item::Object(&[
            ("partialMatch", 11),
            ("geocoderStatus", 12),
            ("placeId", 30),
        ]),
        Item::String("600.25s"),
        Item::String("540s"),
        Item::Array(&[13, 14]),
        Item::Array(&[15, 16]),
        Item::Bool(false),
        Item::Object(&[("code", 17)]),
        Item::String("Use caution"),
        Item::Number(7.0),
        Item::Object(&[("steps", 18)]),
        Item::Object(&[("steps", 19)]),
        Item::Number(0.0),
        Item::Array(&[20]),
        Item::Array(&[21]),
        Item::Object(&[("navigationInstruction", 22), ("travelMode", 23)]),
        Item::Object(&[("travelMode", 24), ("transitDetails", 25)]),
        Item::Object(&[("maneuver", 26)]),
        Item::String("DRIVE"),
        Item::String("TRANSIT"),
        Item::Object(&[("transitLine", 27)]),
        Item::String("TURN_LEFT"),
        Item::Object(&[("vehicle", 28)]),
        Item::Object(&[("type", 29)]),
        Item::String("BUS"),
        Item::String("must not survive"),
    ]);

    assert_eq!(
        project_google_routes_response(&graph, 0),
        Ok(GoogleRoutesResponse {
            fallback_routing_mode: Some("FALLBACK_TRAFFIC_UNAWARE".into()),
            manual_origin: Some(GoogleManualOriginEvidence {
                partial_match: Some(false),
                status: Some(GoogleGeocoderStatus::Object { code: Some(0.0) }),
            }),
            routes: Some(vec![GoogleRouteCandidate {
                duration: Some("600.25s".into()),
                legs: Some(vec![
                    GoogleRouteLeg {
                        steps: Some(vec![GoogleRouteStep {
                            maneuver: Some("TURN_LEFT".into()),
                            traversal: GoogleRouteTraversal::Decoded,
                            transit_vehicle_type: None,
                            travel_mode: Some("DRIVE".into()),
                        }]),
                    },
                    GoogleRouteLeg {
                        steps: Some(vec![GoogleRouteStep {
                            maneuver: None,
                            traversal: GoogleRouteTraversal::Decoded,
                            transit_vehicle_type: Some("BUS".into()),
                            travel_mode: Some("TRANSIT".into()),
                        }]),
                    },
                ]),
                static_duration: Some("540s".into()),
                traversal: GoogleRouteTraversal::Decoded,
                warnings: Some(vec![
                    GoogleRouteWarning::Text("Use caution".into()),
                    GoogleRouteWarning::Other,
                ]),
            }]),
        })
    );
}

#[test]
// distinguish an absent status code from present null exactly like typescript
fn preserves_manual_geocoder_missing_null_and_array_statuses() {
    let missing = Graph(&[
        Item::Object(&[("geocodingResults", 1)]),
        Item::Object(&[("origin", 2)]),
        Item::Object(&[("geocoderStatus", 3)]),
        Item::Object(&[]),
    ]);
    let null = Graph(&[
        Item::Object(&[("geocodingResults", 1)]),
        Item::Object(&[("origin", 2)]),
        Item::Object(&[("geocoderStatus", 3)]),
        Item::Object(&[("code", 4)]),
        Item::Null,
    ]);
    let array = Graph(&[
        Item::Object(&[("geocodingResults", 1)]),
        Item::Object(&[("origin", 2)]),
        Item::Object(&[("geocoderStatus", 3)]),
        Item::Array(&[]),
    ]);

    assert!(matches!(
        project_google_routes_response(&missing, 0)
            .unwrap()
            .manual_origin
            .unwrap()
            .status,
        Some(GoogleGeocoderStatus::Object { code: None })
    ));
    assert!(matches!(
        project_google_routes_response(&null, 0)
            .unwrap()
            .manual_origin
            .unwrap()
            .status,
        Some(GoogleGeocoderStatus::Other)
    ));
    assert!(matches!(
        project_google_routes_response(&array, 0)
            .unwrap()
            .manual_origin
            .unwrap()
            .status,
        Some(GoogleGeocoderStatus::Object { code: None })
    ));
}

#[test]
// defer ordinary malformed property failures to their exact traversal point
fn projects_malformed_route_collections_as_typed_sentinels() {
    let null_route = Graph(&[
        Item::Object(&[("routes", 1)]),
        Item::Array(&[2]),
        Item::Null,
    ]);
    let object_legs = Graph(&[
        Item::Object(&[("routes", 1)]),
        Item::Array(&[2]),
        Item::Object(&[("legs", 3)]),
        Item::Object(&[]),
    ]);
    let null_leg = Graph(&[
        Item::Object(&[("routes", 1)]),
        Item::Array(&[2]),
        Item::Object(&[("legs", 3)]),
        Item::Array(&[4]),
        Item::Null,
    ]);
    let null_step = Graph(&[
        Item::Object(&[("routes", 1)]),
        Item::Array(&[2]),
        Item::Object(&[("legs", 3)]),
        Item::Array(&[4]),
        Item::Object(&[("steps", 5)]),
        Item::Array(&[6]),
        Item::Null,
    ]);

    assert_eq!(
        project_google_routes_response(&null_route, 0)
            .unwrap()
            .routes
            .unwrap()[0]
            .traversal,
        GoogleRouteTraversal::Throws
    );
    assert_eq!(
        project_google_routes_response(&object_legs, 0)
            .unwrap()
            .routes
            .unwrap()[0]
            .traversal,
        GoogleRouteTraversal::Throws
    );
    assert_eq!(
        project_google_routes_response(&null_leg, 0)
            .unwrap()
            .routes
            .unwrap()[0]
            .traversal,
        GoogleRouteTraversal::Throws
    );
    let projected_step = project_google_routes_response(&null_step, 0)
        .unwrap()
        .routes
        .unwrap()
        .remove(0)
        .legs
        .unwrap()
        .remove(0)
        .steps
        .unwrap()
        .remove(0);
    assert_eq!(projected_step.traversal, GoogleRouteTraversal::Throws);
}

#[test]
// box nonnull primitive roots and retain nonarray flatmap results like javascript
fn preserves_primitive_root_and_nonarray_steps_semantics() {
    let primitive_root = Graph(&[Item::Number(7.0)]);
    let scalar_steps = Graph(&[
        Item::Object(&[("routes", 1)]),
        Item::Array(&[2]),
        Item::Object(&[("legs", 3)]),
        Item::Array(&[4]),
        Item::Object(&[("steps", 5)]),
        Item::Number(7.0),
    ]);
    let object_step = Graph(&[
        Item::Object(&[("routes", 1)]),
        Item::Array(&[2]),
        Item::Object(&[("legs", 3)]),
        Item::Array(&[4]),
        Item::Object(&[("steps", 5)]),
        Item::Object(&[("navigationInstruction", 6), ("travelMode", 7)]),
        Item::Object(&[("maneuver", 8)]),
        Item::String("DRIVE"),
        Item::String("FERRY"),
    ]);
    let null_root = Graph(&[Item::Null]);

    assert_eq!(
        project_google_routes_response(&primitive_root, 0),
        Ok(GoogleRoutesResponse::default())
    );
    assert_eq!(
        project_google_routes_response(&scalar_steps, 0)
            .unwrap()
            .routes
            .unwrap()[0]
            .legs
            .as_ref()
            .unwrap()[0]
            .steps,
        Some(vec![GoogleRouteStep::default()])
    );
    assert_eq!(
        project_google_routes_response(&object_step, 0)
            .unwrap()
            .routes
            .unwrap()[0]
            .legs
            .as_ref()
            .unwrap()[0]
            .steps
            .as_ref()
            .unwrap()[0]
            .maneuver
            .as_deref(),
        Some("FERRY")
    );
    assert_eq!(
        project_google_routes_response(&null_root, 0),
        Err(GoogleProviderJsonError::UnexpectedNormalization)
    );
    assert!(matches!(
        project_google_routes_body_outcome::<(), _>(&null_root, 0),
        GoogleRoutesBodyOutcome::UnexpectedNormalization
    ));
}

#[test]
// retain place prediction fields while discarding query and raw provider data
fn projects_places_predictions_and_ignored_entries() {
    let graph = Graph(&[
        Item::Object(&[("suggestions", 1), ("raw", 15)]),
        Item::Array(&[2, 3, 4]),
        Item::Object(&[("placePrediction", 5)]),
        Item::Object(&[("queryPrediction", 15)]),
        Item::Null,
        Item::Object(&[
            ("placeId", 6),
            ("text", 7),
            ("structuredFormat", 8),
            ("types", 15),
        ]),
        Item::String("ChIJ_synthetic"),
        Item::Object(&[("text", 9)]),
        Item::Object(&[("mainText", 10), ("secondaryText", 11)]),
        Item::String("Synthetic address, Seattle, WA"),
        Item::Object(&[("text", 12)]),
        Item::Object(&[("text", 13)]),
        Item::String("Synthetic address"),
        Item::String("Seattle, WA"),
        Item::Null,
        Item::String("must not survive"),
    ]);

    assert_eq!(
        project_google_places_response(&graph, 0),
        Ok(GooglePlacesResponse::Object {
            suggestions: Some(GooglePlacesSuggestions::Array(vec![
                GooglePlacesEntry::Place(GooglePlacePrediction {
                    address: Some("Synthetic address, Seattle, WA".into()),
                    place_id: Some("ChIJ_synthetic".into()),
                    primary_text: Some("Synthetic address".into()),
                    secondary_text: Some("Seattle, WA".into()),
                }),
                GooglePlacesEntry::Other,
                GooglePlacesEntry::Other,
            ])),
        })
    );
}

#[test]
// reject a nonstring secondary text instead of defaulting a present malformed value
fn distinguishes_nullish_from_wrong_typed_optional_place_text() {
    let nullish = Graph(&[
        Item::Object(&[("suggestions", 1)]),
        Item::Array(&[2]),
        Item::Object(&[("placePrediction", 3)]),
        Item::Object(&[("placeId", 4), ("text", 5), ("structuredFormat", 6)]),
        Item::String("ChIJ_synthetic"),
        Item::Object(&[("text", 7)]),
        Item::Object(&[("mainText", 8), ("secondaryText", 9)]),
        Item::String("Synthetic address, Seattle, WA"),
        Item::Object(&[("text", 10)]),
        Item::Object(&[("text", 11)]),
        Item::String("Synthetic address"),
        Item::Null,
    ]);
    let malformed = Graph(&[
        Item::Object(&[("suggestions", 1)]),
        Item::Array(&[2]),
        Item::Object(&[("placePrediction", 3)]),
        Item::Object(&[("placeId", 4), ("text", 5), ("structuredFormat", 6)]),
        Item::String("ChIJ_synthetic"),
        Item::Object(&[("text", 7)]),
        Item::Object(&[("mainText", 8), ("secondaryText", 9)]),
        Item::String("Synthetic address, Seattle, WA"),
        Item::Object(&[("text", 10)]),
        Item::Object(&[("text", 11)]),
        Item::String("Synthetic address"),
        Item::Number(7.0),
    ]);

    assert!(matches!(
        project_google_places_response(&nullish, 0).unwrap(),
        GooglePlacesResponse::Object {
            suggestions: Some(GooglePlacesSuggestions::Array(ref entries)),
        } if matches!(entries[0], GooglePlacesEntry::Place(_))
    ));
    assert!(matches!(
        project_google_places_response(&malformed, 0).unwrap(),
        GooglePlacesResponse::Object {
            suggestions: Some(GooglePlacesSuggestions::Array(ref entries)),
        } if matches!(entries[0], GooglePlacesEntry::Other)
    ));
}

#[test]
// preserve places missing-null-other distinctions used by normalization
fn distinguishes_places_top_level_and_suggestions_shapes() {
    let missing = Graph(&[Item::Object(&[])]);
    let null = Graph(&[Item::Object(&[("suggestions", 1)]), Item::Null]);
    let malformed = Graph(&[Item::Object(&[("suggestions", 1)]), Item::Object(&[])]);
    let top_array = Graph(&[Item::Array(&[])]);
    let over_limit = Graph(&[
        Item::Object(&[("suggestions", 1)]),
        Item::Array(&[2, 2, 2, 2, 2, 2]),
        Item::Object(&[]),
    ]);

    assert_eq!(
        project_google_places_response(&missing, 0),
        Ok(GooglePlacesResponse::Object { suggestions: None })
    );
    assert_eq!(
        project_google_places_response(&null, 0),
        Ok(GooglePlacesResponse::Object { suggestions: None })
    );
    assert_eq!(
        project_google_places_response(&malformed, 0),
        Ok(GooglePlacesResponse::Object {
            suggestions: Some(GooglePlacesSuggestions::Other),
        })
    );
    assert_eq!(
        project_google_places_response(&top_array, 0),
        Ok(GooglePlacesResponse::Other)
    );
    assert_eq!(
        project_google_places_response(&over_limit, 0),
        Ok(GooglePlacesResponse::Object {
            suggestions: Some(GooglePlacesSuggestions::Other),
        })
    );
}
