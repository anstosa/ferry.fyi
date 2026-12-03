use crate::api::sailing_recommendations::{
    RecommendationOrigin, RecommendationOriginCandidate,
    SAILING_RECOMMENDATION_REQUEST_SCHEMA_SHA256, SAILING_RECOMMENDATION_REQUEST_SOURCE_SHA256,
    SailingRecommendationAdmission, SailingRecommendationApiEnvelope,
    SailingRecommendationComputeOutcome, SailingRecommendationErrorBody,
    SailingRecommendationProtocolVersion, SailingRecommendationRequestCandidate,
    SailingRecommendationRequestDecision, SailingRecommendationResponseBody, TravelMode,
    begin_post_sailing_recommendation, complete_post_sailing_recommendation, quota_travel_mode,
};

use crate::contract::WsfStatus;

/// compact compute-owned payload used to prove controller transport decisions
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RecommendationPayload {
    mode: TravelMode,
    reason: &'static str,
}

// admit the one canonical fixture direction without duplicating route data
fn is_fixture_direction(departure_id: &str, arrival_id: &str) -> bool {
    departure_id == "14" && arrival_id == "5"
}

// construct one exact structured request candidate
fn request_candidate(kind: &str) -> SailingRecommendationRequestCandidate {
    let mut candidate = SailingRecommendationRequestCandidate {
        arriving_terminal_id: Some("5".into()),
        buffer_minutes: Some(5.0),
        departing_terminal_id: Some("14".into()),
        has_unknown_keys: false,
        key_count: 5,
        mode: Some("drive".into()),
        origin: RecommendationOriginCandidate::Address {
            address: Some("  Synthetic origin  ".into()),
            has_unknown_keys: false,
            key_count: 2,
        },
    };
    match kind {
        "address" => {}
        "address-walk" => candidate.mode = Some("walk".into()),
        "bad-address" => {
            candidate.origin = RecommendationOriginCandidate::Address {
                address: Some("bad\ninput".into()),
                has_unknown_keys: false,
                key_count: 2,
            };
        }
        "bad-coordinates" => {
            candidate.origin = RecommendationOriginCandidate::Coordinates {
                has_unknown_keys: false,
                key_count: 3,
                latitude: Some(0.0),
                longitude: Some(0.0),
            };
        }
        "bad-place" => {
            candidate.origin = RecommendationOriginCandidate::Place {
                has_unknown_keys: false,
                key_count: 2,
                place_id: Some("bad\nidentifier".into()),
            };
        }
        "coordinates" => {
            candidate.mode = Some("walk".into());
            candidate.origin = RecommendationOriginCandidate::Coordinates {
                has_unknown_keys: false,
                key_count: 3,
                latitude: Some(47.95),
                longitude: Some(-122.3),
            };
        }
        "extra" => {
            candidate.has_unknown_keys = true;
            candidate.key_count = 6;
        }
        "fractional-buffer" => candidate.buffer_minutes = Some(1.5),
        "place" => {
            candidate.mode = Some("transit".into());
            candidate.origin = RecommendationOriginCandidate::Place {
                has_unknown_keys: false,
                key_count: 2,
                place_id: Some("ChIJ_synthetic".into()),
            };
        }
        "route" => candidate.departing_terminal_id = Some("999".into()),
        _ => panic!("unknown recommendation request fixture"),
    }
    candidate
}

// compare the request, admission, compute, and response boundary with node closures
#[test]
fn matches_sailing_recommendation_wire_decisions() {
    let fixture = include_str!("sailing_recommendation_cases.tsv");
    // visit each data row after the fixed header
    for line in fixture.lines().skip(1) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 12);
        let candidate = request_candidate(fields[3]);
        let admission = match fields[2] {
            "admitted" => SailingRecommendationAdmission::Admitted,
            "limited" => SailingRecommendationAdmission::Limited(RecommendationPayload {
                mode: quota_travel_mode(&candidate, is_fixture_direction),
                reason: "provider-quota-unavailable",
            }),
            "limiter-error" => SailingRecommendationAdmission::Failed,
            _ => panic!("unknown recommendation admission fixture"),
        };
        let wsf_status = WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        };
        let decision = begin_post_sailing_recommendation(
            candidate,
            fields[1]
                .strip_prefix("/api/sailing-recommendations")
                .expect("fixture path should retain its mount"),
            admission,
            is_fixture_direction,
            wsf_status,
        );
        let mut compute_calls = 0;
        let response = match decision {
            SailingRecommendationRequestDecision::Respond(response) => response,
            SailingRecommendationRequestDecision::Compute(compute) => {
                compute_calls += 1;
                assert_eq!(compute.request.mode.as_str(), fields[9], "{}", fields[0]);
                let expected_version = match fields[10] {
                    "v1" => SailingRecommendationProtocolVersion::V1,
                    "v2" => SailingRecommendationProtocolVersion::V2,
                    _ => panic!("compute fixture should declare its protocol"),
                };
                assert_eq!(compute.version, expected_version, "{}", fields[0]);
                match &compute.request.origin {
                    RecommendationOrigin::Address { address } => {
                        assert_eq!(address, fields[11], "{}", fields[0]);
                    }
                    RecommendationOrigin::Coordinates {
                        latitude,
                        longitude,
                    } => {
                        assert_eq!(
                            format!("{latitude},{longitude}"),
                            fields[11],
                            "{}",
                            fields[0]
                        );
                    }
                    RecommendationOrigin::Place { place_id } => {
                        assert_eq!(place_id, fields[11], "{}", fields[0]);
                    }
                }
                // normalize a rejected compute effect through the shared error handler
                if fields[6] == "internal-error" {
                    complete_post_sailing_recommendation(
                        SailingRecommendationComputeOutcome::Failed,
                        wsf_status,
                    )
                } else {
                    complete_post_sailing_recommendation(
                        SailingRecommendationComputeOutcome::Completed(RecommendationPayload {
                            mode: compute.request.mode,
                            reason: "configuration-unavailable",
                        }),
                        wsf_status,
                    )
                }
            }
        };
        assert_eq!(compute_calls.to_string(), fields[8], "{}", fields[0]);
        assert_eq!(
            response.metadata.status.to_string(),
            fields[4],
            "{}",
            fields[0]
        );
        assert_eq!(response.metadata.cache_control, "no-store");
        assert_eq!(response.metadata.cdn_cache_control, "no-store");
        assert_eq!(response.metadata.surrogate_control, "no-store");
        assert_eq!(
            response.metadata.content_type,
            "application/json; charset=utf-8"
        );
        assert_eq!(response.metadata.x_robots_tag, fields[5]);
        let body = match (fields[7], response.envelope) {
            (
                "route",
                SailingRecommendationApiEnvelope::Route {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            (
                "error-handler",
                SailingRecommendationApiEnvelope::ErrorHandler {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            _ => panic!("recommendation fixture envelope did not match rust response"),
        };
        match (fields[6], body) {
            ("internal-error", SailingRecommendationResponseBody::Error(error)) => {
                assert_eq!(error, SailingRecommendationErrorBody::InternalError);
            }
            ("invalid-request", SailingRecommendationResponseBody::Error(error)) => {
                assert_eq!(error.value(), "invalid_request");
            }
            ("quota", SailingRecommendationResponseBody::Recommendation(payload)) => {
                assert_eq!(payload.mode.as_str(), fields[9]);
                assert_eq!(payload.reason, "provider-quota-unavailable");
            }
            ("recommendation", SailingRecommendationResponseBody::Recommendation(payload)) => {
                assert_eq!(payload.mode.as_str(), fields[9]);
                assert_eq!(payload.reason, "configuration-unavailable");
            }
            _ => panic!("recommendation fixture body did not match rust response"),
        }
    }
    assert_eq!(SAILING_RECOMMENDATION_REQUEST_SCHEMA_SHA256.len(), 64);
    assert_eq!(SAILING_RECOMMENDATION_REQUEST_SOURCE_SHA256.len(), 64);
}

// bind parser-only invalid states that json fixtures cannot distinguish safely
#[test]
fn rejects_non_object_and_non_finite_origin_states() {
    let mut candidate = request_candidate("address");
    candidate.origin = RecommendationOriginCandidate::Invalid;
    assert_eq!(
        quota_travel_mode(&candidate, is_fixture_direction),
        TravelMode::Drive
    );
    let mut candidate = request_candidate("coordinates");
    candidate.origin = RecommendationOriginCandidate::Coordinates {
        has_unknown_keys: false,
        key_count: 3,
        latitude: Some(f64::NAN),
        longitude: Some(-122.3),
    };
    assert_eq!(
        quota_travel_mode(&candidate, is_fixture_direction),
        TravelMode::Drive
    );
}
