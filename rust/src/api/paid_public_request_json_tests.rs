use super::*;

enum Item<'a> {
    Null,
    Number(f64),
    String(&'a str),
    Array(&'a [usize]),
    Object(&'a [(&'a str, usize)]),
}

struct Graph<'a>(&'a [Item<'a>]);

impl Json for Graph<'_> {
    type Node = usize;

    // classify one ordinary decoded request node
    fn kind(&self, node: usize) -> Kind<'_> {
        match self.0[node] {
            Item::Null => Kind::Null,
            Item::Number(value) => Kind::Number(value),
            Item::String(value) => Kind::String(value),
            Item::Array(_) => Kind::Array,
            Item::Object(_) => Kind::Object,
        }
    }

    // expose only one request object's own decoded fields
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

impl PaidPublicRequestJson for Graph<'_> {
    // report one ordinary object's exact own-field count
    fn object_len(&self, node: usize) -> Option<usize> {
        match self.0[node] {
            Item::Object(fields) => Some(fields.len()),
            _ => None,
        }
    }
}

#[test]
// project exact address shape without coalescing missing null or unknown fields
fn projects_address_candidate_shape_evidence() {
    let exact = Graph(&[Item::Object(&[("input", 1)]), Item::String(" Seattle ")]);
    let null = Graph(&[Item::Object(&[("input", 1)]), Item::Null]);
    let missing = Graph(&[Item::Object(&[])]);
    let expanded = Graph(&[
        Item::Object(&[("input", 1), ("other", 2)]),
        Item::String("Seattle"),
        Item::Number(1.0),
    ]);
    let array = Graph(&[Item::Array(&[])]);

    assert_eq!(
        project_address_suggestion_candidate(&exact, 0),
        Ok(AddressSuggestionInputCandidate {
            has_unknown_keys: false,
            input: Some(" Seattle ".into()),
            is_object: true,
            key_count: 1,
        })
    );
    assert_eq!(
        project_address_suggestion_candidate(&null, 0),
        Ok(AddressSuggestionInputCandidate {
            has_unknown_keys: false,
            input: None,
            is_object: true,
            key_count: 1,
        })
    );
    assert_eq!(
        project_address_suggestion_candidate(&missing, 0),
        Ok(AddressSuggestionInputCandidate {
            has_unknown_keys: false,
            input: None,
            is_object: true,
            key_count: 0,
        })
    );
    assert!(
        project_address_suggestion_candidate(&expanded, 0)
            .unwrap()
            .has_unknown_keys
    );
    assert!(
        !project_address_suggestion_candidate(&array, 0)
            .unwrap()
            .is_object
    );
}

#[test]
// retain an exact coordinate origin and all five top-level request fields
fn projects_sailing_coordinate_candidate() {
    let graph = Graph(&[
        Item::Object(&[
            ("arrivingTerminalId", 1),
            ("bufferMinutes", 2),
            ("departingTerminalId", 3),
            ("mode", 4),
            ("origin", 5),
        ]),
        Item::String("7"),
        Item::Number(15.0),
        Item::String("3"),
        Item::String("drive"),
        Item::Object(&[("kind", 6), ("latitude", 7), ("longitude", 8)]),
        Item::String("coordinates"),
        Item::Number(47.6),
        Item::Number(-122.3),
    ]);

    assert_eq!(
        project_sailing_recommendation_candidate(&graph, 0),
        Ok(SailingRecommendationRequestCandidate {
            arriving_terminal_id: Some("7".into()),
            buffer_minutes: Some(15.0),
            departing_terminal_id: Some("3".into()),
            has_unknown_keys: false,
            key_count: 5,
            mode: Some("drive".into()),
            origin: RecommendationOriginCandidate::Coordinates {
                has_unknown_keys: false,
                key_count: 3,
                latitude: Some(47.6),
                longitude: Some(-122.3),
            },
        })
    );
}

#[test]
// preserve address place and invalid origin distinctions without coercion
fn projects_sailing_origin_variants_and_unknown_keys() {
    let address = Graph(&[
        Item::Object(&[("origin", 1)]),
        Item::Object(&[("kind", 2), ("address", 3), ("raw", 4)]),
        Item::String("address"),
        Item::String(" Seattle "),
        Item::Null,
    ]);
    let place = Graph(&[
        Item::Object(&[("origin", 1)]),
        Item::Object(&[("kind", 2), ("placeId", 3)]),
        Item::String("place"),
        Item::String("ChIJ_synthetic"),
    ]);
    let null = Graph(&[Item::Object(&[("origin", 1)]), Item::Null]);

    assert!(matches!(
        project_sailing_recommendation_candidate(&address, 0)
            .unwrap()
            .origin,
        RecommendationOriginCandidate::Address {
            address: Some(_),
            has_unknown_keys: true,
            key_count: 3,
        }
    ));
    assert!(matches!(
        project_sailing_recommendation_candidate(&place, 0)
            .unwrap()
            .origin,
        RecommendationOriginCandidate::Place {
            place_id: Some(_),
            has_unknown_keys: false,
            key_count: 2,
        }
    ));
    assert!(matches!(
        project_sailing_recommendation_candidate(&null, 0)
            .unwrap()
            .origin,
        RecommendationOriginCandidate::Invalid
    ));
}

struct Inconsistent(Graph<'static>);

impl Json for Inconsistent {
    type Node = usize;

    // delegate fixture classification while exposing a bad key count separately
    fn kind(&self, node: usize) -> Kind<'_> {
        self.0.kind(node)
    }

    // delegate exact fixture field lookup
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        self.0.field(node, name)
    }

    // delegate fixture array length
    fn array_len(&self, node: usize) -> Option<usize> {
        self.0.array_len(node)
    }

    // delegate fixture array access
    fn array_item(&self, node: usize, index: usize) -> Option<usize> {
        self.0.array_item(node, index)
    }
}

impl PaidPublicRequestJson for Inconsistent {
    // deliberately contradict the exposed own field to exercise fail-closed handling
    fn object_len(&self, _node: usize) -> Option<usize> {
        Some(0)
    }
}

#[test]
// fail closed when a decoded view contradicts its own field count
fn rejects_inconsistent_object_views() {
    static ITEMS: &[Item<'static>] = &[Item::Object(&[("input", 1)]), Item::String("Seattle")];
    let graph = Inconsistent(Graph(ITEMS));

    assert_eq!(
        project_address_suggestion_candidate(&graph, 0),
        Err(PaidPublicRequestJsonError::InvalidObjectView)
    );
}
