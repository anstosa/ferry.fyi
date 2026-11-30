use super::super::sailing_recommendations::generated_request::*;
use super::*;

#[path = "sailing_recommendation_wire_node_cases.rs"]
mod node_cases;

use node_cases::{
    node_disabled_response, node_provider_error_response, node_v1_response, node_v2_response,
};

/// return one exact actual-source Node oracle line.
fn fixture(name: &str) -> &'static str {
    include_str!("sailing_recommendation_wire_cases.tsv")
        .lines()
        .find_map(|line| line.split_once('\t').filter(|(key, _)| *key == name))
        .map(|(_, value)| value)
        .expect("wire fixture")
}

/// prove complete v2 bytes match the actual TypeScript service.
#[test]
fn v2_payload_matches_actual_node_service() {
    let bytes = write_sailing_recommendation_payload(&node_v2_response()).expect("serialize v2");
    assert_eq!(String::from_utf8(bytes).as_deref(), Ok(fixture("v2")));
}

/// prove v1 omission matches the actual legacy service projection.
#[test]
fn v1_payload_matches_actual_node_service() {
    let bytes = write_sailing_recommendation_payload(&node_v1_response()).expect("serialize v1");
    assert_eq!(String::from_utf8(bytes).as_deref(), Ok(fixture("v1")));
}

/// prove the disabled service's present-null response matches Node.
#[test]
fn disabled_payload_matches_actual_node_service() {
    let bytes = write_sailing_recommendation_payload(&node_disabled_response())
        .expect("serialize disabled");
    assert_eq!(String::from_utf8(bytes).as_deref(), Ok(fixture("disabled")));
}

/// prove a paid-provider error response matches the actual service.
#[test]
fn provider_error_payload_matches_actual_node_service() {
    let bytes = write_sailing_recommendation_payload(&node_provider_error_response())
        .expect("serialize provider error");
    assert_eq!(
        String::from_utf8(bytes).as_deref(),
        Ok(fixture("provider-error"))
    );
}

/// prove JSON.stringify scalar normalization and escaping on an actual response.
#[test]
fn scalar_edges_match_actual_node_json_stringify() {
    let mut response = node_v2_response();
    response.arrival_at = Some(f64::NAN);
    response.capacity_watermark = Some(f64::INFINITY);
    response.duration_seconds = Some(-0.0);
    response.valid_until = f64::NEG_INFINITY;
    response.warnings = vec!["control\n\"quote\"\u{1}\u{2028}".into()];
    let bytes = write_sailing_recommendation_payload(&response).expect("serialize scalar edges");
    assert_eq!(
        String::from_utf8(bytes).as_deref(),
        Ok(fixture("scalar-edge"))
    );
}

/// prove append retains its caller-owned prefix.
#[test]
fn append_preserves_existing_prefix() {
    let mut output = b"prefix:".to_vec();
    append_sailing_recommendation_payload(&mut output, &node_disabled_response())
        .expect("append payload");
    assert_eq!(&output[..7], b"prefix:");
    assert_eq!(&output[7..], fixture("disabled").as_bytes());
}

/// prove generated constructor plans cover the key source distinctions.
#[test]
fn generated_plan_tracks_source_orders() {
    assert_eq!(
        generated_schema::SAILING_RECOMMENDATION_RESPONSE_FIELDS.len(),
        20
    );
    assert_eq!(generated_schema::FILL_TIMING_CAPACITY_FIELDS.len(), 11);
    assert_eq!(generated_schema::SAILING_ASSESSMENT_FIELDS.len(), 12);
    assert_eq!(AVAILABLE_FILL_TIMING_CAPACITY_FIELDS[3], "modelVersion");
    assert_eq!(UNAVAILABLE_FILL_TIMING_CAPACITY_FIELDS[3], "fillAt");
    assert_eq!(SAILING_ASSESSMENT_SOURCE_FIELDS[2], "eligibilityReason");
    assert_eq!(SAILING_DEPLETION_RATE_RANGE_FIELDS[0], "maximum");
    assert_eq!(
        generated_schema::SAILING_RECOMMENDATION_WIRE_SCHEMA_SHA256.len(),
        64
    );
}
