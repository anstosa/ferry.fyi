// Standalone differential replay over generated ordinary decoded-JSON fixtures.

use js_json_text::{Json, Kind};

use crate::api::{
    address_suggestions::{AddressSuggestionsResponse, parse_address_suggestion_input},
    google_places_provider::normalize_suggestions,
    google_provider_json::{
        GoogleProviderJsonError, project_google_places_response, project_google_routes_response,
    },
    google_routes_provider::{
        GoogleRouteRequest, GoogleRouteResult, GoogleRouteSuccess,
        normalize_response_with_traversal,
    },
    paid_public_request_json::{
        PaidPublicRequestJson, project_address_suggestion_candidate,
        project_sailing_recommendation_candidate,
    },
    sailing_recommendations::{
        generated_request::{RecommendationOrigin, SailingRecommendationRequest, TravelMode},
        parse_sailing_recommendation_request,
    },
};
use crate::ssr::snapshot_scalars::{js_number_text::number_to_string, push_json_string};

enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

enum Node {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<usize>),
    Object(Vec<(String, usize)>),
}

struct Graph {
    nodes: Vec<Node>,
    root: usize,
}

impl Graph {
    /// Flatten one generated value tree into stable decoded-view node handles.
    fn new(value: Value) -> Self {
        let mut graph = Self {
            nodes: Vec::new(),
            root: 0,
        };
        graph.root = graph.push(value);
        graph
    }

    /// Append children before their owner and return its stable arena index.
    fn push(&mut self, value: Value) -> usize {
        let node = match value {
            Value::Null => Node::Null,
            Value::Bool(value) => Node::Bool(value),
            Value::Number(value) => Node::Number(value),
            Value::String(value) => Node::String(value),
            Value::Array(values) => {
                let mut items = Vec::with_capacity(values.len());
                // preserve the generated dense-array order
                for value in values {
                    items.push(self.push(value));
                }
                Node::Array(items)
            }
            Value::Object(values) => {
                let mut fields = Vec::with_capacity(values.len());
                // preserve decoded own-field names and insertion order
                for (name, value) in values {
                    fields.push((name, self.push(value)));
                }
                Node::Object(fields)
            }
        };
        let index = self.nodes.len();
        self.nodes.push(node);
        index
    }
}

impl Json for Graph {
    type Node = usize;

    /// Classify one generated ordinary decoded-JSON node.
    fn kind(&self, node: usize) -> Kind<'_> {
        match &self.nodes[node] {
            Node::Null => Kind::Null,
            Node::Bool(value) => Kind::Bool(*value),
            Node::Number(value) => Kind::Number(*value),
            Node::String(value) => Kind::String(value),
            Node::Array(_) => Kind::Array,
            Node::Object(_) => Kind::Object,
        }
    }

    /// Read only one decoded object's own field.
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        match &self.nodes[node] {
            Node::Object(fields) => fields
                .iter()
                .find_map(|(field, value)| (field == name).then_some(*value)),
            _ => None,
        }
    }

    /// Return the exact length of one dense decoded array.
    fn array_len(&self, node: usize) -> Option<usize> {
        match &self.nodes[node] {
            Node::Array(items) => Some(items.len()),
            _ => None,
        }
    }

    /// Return one dense decoded array item by position.
    fn array_item(&self, node: usize, index: usize) -> Option<usize> {
        match &self.nodes[node] {
            Node::Array(items) => items.get(index).copied(),
            _ => None,
        }
    }
}

impl PaidPublicRequestJson for Graph {
    /// Count one decoded object's exact own fields.
    fn object_len(&self, node: usize) -> Option<usize> {
        match &self.nodes[node] {
            Node::Object(fields) => Some(fields.len()),
            _ => None,
        }
    }
}

enum RouteRequestKind {
    Address,
    Coordinate,
}

enum Fixture {
    Route {
        name: &'static str,
        request: RouteRequestKind,
        body: Value,
    },
    Places {
        name: &'static str,
        body: Value,
    },
    Address {
        name: &'static str,
        body: Value,
    },
    Sailing {
        name: &'static str,
        body: Value,
    },
}

/// Render one string with the actual shared JSON scalar writer.
fn json_string(value: &str) -> String {
    let mut output = Vec::new();
    push_json_string(&mut output, value);
    String::from_utf8(output).expect("shared JSON writer emits UTF-8")
}

/// Render one finite fixture number with the actual ECMAScript formatter.
fn json_number(value: f64) -> String {
    number_to_string(value)
        .expect("normalized fixture numbers are finite")
        .as_str()
        .to_owned()
}

/// Construct the exact route request paired with one generated response body.
fn route_request(kind: RouteRequestKind) -> GoogleRouteRequest {
    match kind {
        RouteRequestKind::Address => GoogleRouteRequest {
            mode: TravelMode::Drive,
            origin: RecommendationOrigin::Address {
                address: "Synthetic origin".into(),
            },
        },
        RouteRequestKind::Coordinate => GoogleRouteRequest {
            mode: TravelMode::Drive,
            origin: RecommendationOrigin::Coordinates {
                latitude: 47.6,
                longitude: -122.3,
            },
        },
    }
}

/// Serialize one canonical route result in the source object's field order.
fn route_json(result: GoogleRouteResult) -> String {
    match result {
        GoogleRouteResult::Failed(reason) => format!(
            "{{\"ok\":false,\"reason\":{}}}",
            json_string(reason.as_str())
        ),
        GoogleRouteResult::Completed(route) => route_success_json(route),
    }
}

/// Serialize one successful route without retaining any provider-only fields.
fn route_success_json(route: GoogleRouteSuccess) -> String {
    let static_duration = route
        .static_duration_seconds
        .map_or_else(|| "null".into(), json_number);
    let mut warnings = String::from("[");
    // preserve normalized warning order
    for (index, warning) in route.warnings.iter().enumerate() {
        // separators belong between existing normalized warnings only
        if index > 0 {
            warnings.push(',');
        }
        warnings.push_str(&json_string(warning));
    }
    warnings.push(']');
    format!(
        "{{\"ok\":true,\"value\":{{\"durationSeconds\":{},\"partialMatch\":{},\"routeRequestedAt\":{},\"staticDurationSeconds\":{},\"trafficAware\":{},\"warnings\":{}}}}}",
        json_number(route.duration_seconds),
        route.partial_match,
        json_number(route.route_requested_at),
        static_duration,
        route.traffic_aware,
        warnings,
    )
}

/// Serialize one canonical Places response in its source field order.
fn places_json(response: AddressSuggestionsResponse) -> String {
    let mut suggestions = String::from("[");
    // preserve normalized suggestion order
    for (index, suggestion) in response.suggestions.iter().enumerate() {
        // separators belong between existing normalized suggestions only
        if index > 0 {
            suggestions.push(',');
        }
        suggestions.push_str(&format!(
            "{{\"address\":{},\"placeId\":{},\"primaryText\":{},\"secondaryText\":{}}}",
            json_string(&suggestion.address),
            json_string(&suggestion.place_id),
            json_string(&suggestion.primary_text),
            json_string(&suggestion.secondary_text),
        ));
    }
    suggestions.push(']');
    format!(
        "{{\"available\":{},\"suggestions\":{suggestions}}}",
        response.available
    )
}

/// Serialize one parsed sailing request in its source field order.
fn sailing_json(request: SailingRecommendationRequest) -> String {
    let origin = match request.origin {
        RecommendationOrigin::Address { address } => format!(
            "{{\"kind\":\"address\",\"address\":{}}}",
            json_string(&address)
        ),
        RecommendationOrigin::Coordinates {
            latitude,
            longitude,
        } => format!(
            "{{\"kind\":\"coordinates\",\"latitude\":{},\"longitude\":{}}}",
            json_number(latitude),
            json_number(longitude),
        ),
        RecommendationOrigin::Place { place_id } => format!(
            "{{\"kind\":\"place\",\"placeId\":{}}}",
            json_string(&place_id)
        ),
    };
    format!(
        "{{\"arrivingTerminalId\":{},\"bufferMinutes\":{},\"departingTerminalId\":{},\"mode\":{},\"origin\":{origin}}}",
        json_string(&request.arriving_terminal_id),
        json_number(request.buffer_minutes),
        json_string(&request.departing_terminal_id),
        json_string(request.mode.as_str()),
    )
}

/// Replay one generated fixture through the actual Rust owner chain.
fn replay(fixture: Fixture) -> (&'static str, String) {
    match fixture {
        Fixture::Route {
            name,
            request,
            body,
        } => {
            let graph = Graph::new(body);
            let output = match project_google_routes_response(&graph, graph.root) {
                Ok(response) => match normalize_response_with_traversal(
                    &route_request(request),
                    response,
                    1_790_985_600.0,
                ) {
                    Ok(result) => route_json(result),
                    Err(_) => "throws:TypeError".into(),
                },
                Err(GoogleProviderJsonError::UnexpectedNormalization) => "throws:TypeError".into(),
                Err(GoogleProviderJsonError::InvalidView) => {
                    panic!("generated ordinary route fixture exposed an invalid view")
                }
            };
            (name, output)
        }
        Fixture::Places { name, body } => {
            let graph = Graph::new(body);
            let response = project_google_places_response(&graph, graph.root)
                .expect("generated ordinary Places fixture has a valid view");
            (name, places_json(normalize_suggestions(response)))
        }
        Fixture::Address { name, body } => {
            let graph = Graph::new(body);
            let candidate = project_address_suggestion_candidate(&graph, graph.root)
                .expect("generated ordinary address fixture has a valid view");
            let output = parse_address_suggestion_input(&candidate)
                .map_or_else(|| "null".into(), json_string);
            (name, output)
        }
        Fixture::Sailing { name, body } => {
            let graph = Graph::new(body);
            let candidate = project_sailing_recommendation_candidate(&graph, graph.root)
                .expect("generated ordinary sailing fixture has a valid view");
            let output = parse_sailing_recommendation_request(candidate, |departure, arrival| {
                departure == "14" && arrival == "5"
            })
            .map_or_else(|| "null".into(), sailing_json);
            (name, output)
        }
    }
}

/// Emit byte-comparable rows for every generated fixture.
pub fn run() {
    let fixtures = generated::generated_fixtures();
    assert_eq!(fixtures.len(), 23, "generated differential fixture count");
    let mut output = String::new();
    // preserve the exact shared fixture row order
    for fixture in fixtures {
        let (name, result) = replay(fixture);
        output.push_str(name);
        output.push('\t');
        output.push_str(&result);
        output.push('\n');
    }
    print!("{output}");
}
