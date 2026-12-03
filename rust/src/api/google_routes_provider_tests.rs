use std::{
    collections::VecDeque,
    future::ready,
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;

/// Poll one fixture future that contains no external I/O.
fn block_on<Output>(future: impl Future<Output = Output>) -> Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        // fixture futures are ready without a runtime, but tolerate internal yields
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
    }
}

#[derive(Default)]
struct Effects {
    events: Vec<&'static str>,
    open_fails: bool,
    complete_fails: bool,
    requests: Vec<GoogleRoutesHttpRequest>,
    outcomes: VecDeque<GoogleRoutesTransportOutcome<(), ()>>,
    body_outcomes: VecDeque<GoogleRoutesBodyOutcome<()>>,
}

impl GoogleRoutesUsageEffects for Effects {
    type Error = ();
    type Instant = i64;

    fn usage_instant(&mut self) -> Self::Instant {
        self.events.push("usage-instant");
        1
    }

    fn open_usage(
        &mut self,
        sku: GoogleRoutesSku,
        _at: Self::Instant,
    ) -> impl Future<Output = Result<GoogleRoutesUsageHandle, Self::Error>> {
        self.events.push("open");
        ready(if self.open_fails {
            Err(())
        } else {
            Ok(GoogleRoutesUsageHandle {
                month: "2026-10".into(),
                sku,
            })
        })
    }

    fn complete_usage(
        &mut self,
        _handle: &GoogleRoutesUsageHandle,
        outcome: GoogleRoutesUsageOutcome,
    ) -> impl Future<Output = Result<(), Self::Error>> {
        self.events.push(match outcome {
            GoogleRoutesUsageOutcome::KnownFailure => "complete-failure",
            GoogleRoutesUsageOutcome::Success => "complete-success",
        });
        ready(if self.complete_fails { Err(()) } else { Ok(()) })
    }
}

impl GoogleRoutesProviderEffects for Effects {
    type TransportError = ();
    type Body = ();

    fn route_requested_at(&mut self) -> f64 {
        self.events.push("route-time");
        1_790_985_600.0
    }

    fn send_google_routes(
        &mut self,
        request: GoogleRoutesHttpRequest,
    ) -> impl Future<Output = GoogleRoutesTransportOutcome<Self::TransportError, Self::Body>> {
        self.events.push("send");
        self.requests.push(request);
        ready(self.outcomes.pop_front().expect("scripted route outcome"))
    }

    fn read_google_routes_body(
        &mut self,
        _body: Self::Body,
    ) -> impl Future<Output = GoogleRoutesBodyOutcome<Self::TransportError>> {
        self.events.push("read-body");
        ready(
            self.body_outcomes
                .pop_front()
                .expect("scripted route body outcome"),
        )
    }
}

fn request(mode: TravelMode) -> GoogleRouteRequest {
    GoogleRouteRequest {
        mode,
        origin: RecommendationOrigin::Coordinates {
            latitude: 47.6,
            longitude: -122.3,
        },
    }
}

fn land_route(duration: &str) -> GoogleRouteCandidate {
    GoogleRouteCandidate {
        duration: Some(duration.into()),
        legs: Some(vec![GoogleRouteLeg {
            steps: Some(vec![GoogleRouteStep {
                maneuver: Some("TURN_LEFT".into()),
                traversal: GoogleRouteTraversal::Decoded,
                transit_vehicle_type: None,
                travel_mode: Some("DRIVE".into()),
            }]),
        }]),
        static_duration: Some("540.25s".into()),
        traversal: GoogleRouteTraversal::Decoded,
        warnings: Some(vec![
            GoogleRouteWarning::Text("Use caution".into()),
            GoogleRouteWarning::Other,
        ]),
    }
}

fn success_response() -> GoogleRoutesTransportOutcome<(), ()> {
    GoogleRoutesTransportOutcome::Response(GoogleRoutesHttpResponse {
        body: (),
        status: 200,
    })
}

/// Return one decoded route body for the post-settlement parser boundary.
fn decoded_routes(routes: Vec<GoogleRouteCandidate>) -> GoogleRoutesBodyOutcome<()> {
    GoogleRoutesBodyOutcome::Decoded(GoogleRoutesResponse {
        fallback_routing_mode: None,
        manual_origin: None,
        routes: Some(routes),
    })
}

#[test]
fn opens_usage_before_the_one_exact_drive_request_and_settles_success() {
    let mut effects = Effects {
        outcomes: VecDeque::from([success_response()]),
        body_outcomes: VecDeque::from([decoded_routes(vec![land_route("600s")])]),
        ..Effects::default()
    };
    let result = block_on(get_google_route(
        &mut effects,
        "server-key",
        &request(TravelMode::Drive),
        GoogleRouteDestination {
            latitude: 47.975,
            longitude: -122.349,
        },
    ));
    assert_eq!(
        result,
        Ok(GoogleRouteResult::Completed(GoogleRouteSuccess {
            duration_seconds: 600.0,
            partial_match: false,
            route_requested_at: 1_790_985_600.0,
            static_duration_seconds: Some(541.0),
            traffic_aware: true,
            warnings: vec!["Use caution".into()],
        }))
    );
    assert_eq!(
        effects.events,
        [
            "usage-instant",
            "open",
            "route-time",
            "send",
            "complete-success",
            "read-body"
        ]
    );
    let sent = &effects.requests[0];
    assert_eq!(sent.endpoint, GOOGLE_ROUTES_ENDPOINT);
    assert_eq!(sent.timeout_ms, 2_500);
    assert_eq!(sent.field_mask, GOOGLE_ROUTES_BASE_FIELD_MASK);
    assert_eq!(
        sent.body,
        "{\"destination\":{\"location\":{\"latLng\":{\"latitude\":47.975,\"longitude\":-122.349}}},\"origin\":{\"location\":{\"latLng\":{\"latitude\":47.6,\"longitude\":-122.3}}},\"travelMode\":\"DRIVE\",\"routingPreference\":\"TRAFFIC_AWARE\",\"routeModifiers\":{\"avoidFerries\":true}}"
    );
}

#[test]
fn invalid_configuration_and_input_stop_before_usage() {
    let destination = GoogleRouteDestination {
        latitude: 47.0,
        longitude: -122.0,
    };
    let mut effects = Effects::default();
    assert_eq!(
        block_on(get_google_route(
            &mut effects,
            "",
            &request(TravelMode::Drive),
            destination,
        )),
        Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::ConfigurationUnavailable
        ))
    );
    let invalid = GoogleRouteRequest {
        mode: TravelMode::Drive,
        origin: RecommendationOrigin::Place {
            place_id: "invalid\nidentifier".into(),
        },
    };
    assert_eq!(
        block_on(get_google_route(&mut effects, "key", &invalid, destination)),
        Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::InvalidRequest
        ))
    );
    assert!(effects.events.is_empty());
}

#[test]
fn received_status_settles_before_status_or_decode_failure() {
    for (status, body_outcome, expected, event) in [
        (
            429,
            None,
            RecommendationFailureReason::ProviderQuotaUnavailable,
            "complete-failure",
        ),
        (
            200,
            Some(GoogleRoutesBodyOutcome::Invalid),
            RecommendationFailureReason::ProviderUnavailable,
            "complete-success",
        ),
    ] {
        let response =
            GoogleRoutesTransportOutcome::Response(GoogleRoutesHttpResponse { body: (), status });
        let mut effects = Effects {
            outcomes: VecDeque::from([response]),
            body_outcomes: body_outcome.into_iter().collect(),
            ..Effects::default()
        };
        assert_eq!(
            block_on(get_google_route(
                &mut effects,
                "key",
                &request(TravelMode::Drive),
                GoogleRouteDestination {
                    latitude: 47.0,
                    longitude: -122.0
                },
            )),
            Ok(GoogleRouteResult::Failed(expected))
        );
        let settlement_index = effects
            .events
            .iter()
            .position(|candidate| candidate == &event)
            .expect("received status must settle usage");
        if status == 200 {
            let body_index = effects
                .events
                .iter()
                .position(|candidate| candidate == &"read-body")
                .expect("successful status must read its body");
            assert!(settlement_index < body_index);
        } else {
            assert!(!effects.events.contains(&"read-body"));
        }
    }
}

#[test]
fn body_timeout_happens_after_success_settlement() {
    let mut effects = Effects {
        outcomes: VecDeque::from([success_response()]),
        body_outcomes: VecDeque::from([GoogleRoutesBodyOutcome::Timeout]),
        ..Effects::default()
    };
    assert_eq!(
        block_on(get_google_route(
            &mut effects,
            "key",
            &request(TravelMode::Drive),
            GoogleRouteDestination {
                latitude: 47.0,
                longitude: -122.0,
            },
        )),
        Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::ProviderTimeout
        ))
    );
    let settlement_index = effects
        .events
        .iter()
        .position(|event| event == &"complete-success")
        .expect("successful response must settle usage");
    let body_index = effects
        .events
        .iter()
        .position(|event| event == &"read-body")
        .expect("successful response must await its body");
    assert!(settlement_index < body_index);
}

#[test]
fn completion_failure_stops_before_body_decoding() {
    for status in [200, 429] {
        let mut effects = Effects {
            complete_fails: true,
            outcomes: VecDeque::from([GoogleRoutesTransportOutcome::Response(
                GoogleRoutesHttpResponse { body: (), status },
            )]),
            body_outcomes: VecDeque::from([decoded_routes(vec![land_route("600s")])]),
            ..Effects::default()
        };
        assert_eq!(
            block_on(get_google_route(
                &mut effects,
                "key",
                &request(TravelMode::Drive),
                GoogleRouteDestination {
                    latitude: 47.0,
                    longitude: -122.0,
                },
            )),
            Ok(GoogleRouteResult::Failed(
                RecommendationFailureReason::ProviderUnavailable
            ))
        );
        assert!(!effects.events.contains(&"read-body"));
    }
}

#[test]
fn unresolved_transport_never_completes_usage() {
    for (outcome, expected) in [
        (
            GoogleRoutesTransportOutcome::Timeout,
            RecommendationFailureReason::ProviderTimeout,
        ),
        (
            GoogleRoutesTransportOutcome::Failed(()),
            RecommendationFailureReason::ProviderUnavailable,
        ),
    ] {
        let mut effects = Effects {
            outcomes: VecDeque::from([outcome]),
            ..Effects::default()
        };
        assert_eq!(
            block_on(get_google_route(
                &mut effects,
                "key",
                &request(TravelMode::Drive),
                GoogleRouteDestination {
                    latitude: 47.0,
                    longitude: -122.0
                },
            )),
            Ok(GoogleRouteResult::Failed(expected))
        );
        assert!(
            !effects
                .events
                .iter()
                .any(|event| event.starts_with("complete"))
        );
    }
}

#[test]
fn selects_the_first_land_route_and_rejects_ambiguous_transit() {
    let mut ferry = land_route("300s");
    ferry.legs.as_mut().unwrap()[0].steps.as_mut().unwrap()[0].maneuver = Some("FERRY".into());
    let mut effects = Effects {
        outcomes: VecDeque::from([success_response()]),
        body_outcomes: VecDeque::from([decoded_routes(vec![ferry, land_route("720s")])]),
        ..Effects::default()
    };
    let result = block_on(get_google_route(
        &mut effects,
        "key",
        &request(TravelMode::Walk),
        GoogleRouteDestination {
            latitude: 47.0,
            longitude: -122.0,
        },
    ));
    assert!(matches!(
        result,
        Ok(GoogleRouteResult::Completed(GoogleRouteSuccess {
            duration_seconds: 720.0,
            ..
        }))
    ));

    let mut transit = land_route("600s");
    let step = &mut transit.legs.as_mut().unwrap()[0].steps.as_mut().unwrap()[0];
    step.travel_mode = Some("TRANSIT".into());
    step.transit_vehicle_type = Some("OTHER".into());
    let mut effects = Effects {
        outcomes: VecDeque::from([success_response()]),
        body_outcomes: VecDeque::from([decoded_routes(vec![transit])]),
        ..Effects::default()
    };
    assert_eq!(
        block_on(get_google_route(
            &mut effects,
            "key",
            &request(TravelMode::Transit),
            GoogleRouteDestination {
                latitude: 47.0,
                longitude: -122.0
            },
        )),
        Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::FerryRouteRecursion
        ))
    );
}

#[test]
// defer malformed property access until source traversal actually reaches it
fn malformed_routes_preserve_manual_find_and_step_short_circuits() {
    let malformed_route = GoogleRouteCandidate {
        traversal: GoogleRouteTraversal::Throws,
        ..GoogleRouteCandidate::default()
    };
    let address_request = GoogleRouteRequest {
        mode: TravelMode::Drive,
        origin: RecommendationOrigin::Address {
            address: "Synthetic origin".into(),
        },
    };
    assert_eq!(
        normalize_response(
            &address_request,
            GoogleRoutesResponse {
                fallback_routing_mode: None,
                manual_origin: None,
                routes: Some(vec![malformed_route.clone()]),
            },
            1.0,
        ),
        Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::OriginNeedsCorrection
        ))
    );
    assert!(matches!(
        normalize_response(
            &request(TravelMode::Drive),
            GoogleRoutesResponse {
                fallback_routing_mode: None,
                manual_origin: None,
                routes: Some(vec![land_route("600s"), malformed_route.clone()]),
            },
            1.0,
        ),
        Ok(GoogleRouteResult::Completed(_))
    ));
    assert_eq!(
        normalize_response(
            &request(TravelMode::Drive),
            GoogleRoutesResponse {
                fallback_routing_mode: None,
                manual_origin: None,
                routes: Some(vec![malformed_route, land_route("600s")]),
            },
            1.0,
        ),
        Err(GoogleRouteUnexpectedNormalization)
    );

    let mut ferry_then_malformed = land_route("600s");
    let steps = ferry_then_malformed.legs.as_mut().unwrap()[0]
        .steps
        .as_mut()
        .unwrap();
    steps[0].maneuver = Some("FERRY".into());
    steps.push(GoogleRouteStep {
        traversal: GoogleRouteTraversal::Throws,
        ..GoogleRouteStep::default()
    });
    assert_eq!(
        normalize_response(
            &request(TravelMode::Drive),
            GoogleRoutesResponse {
                fallback_routing_mode: None,
                manual_origin: None,
                routes: Some(vec![ferry_then_malformed]),
            },
            1.0,
        ),
        Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::FerryRouteRecursion
        ))
    );
}

#[test]
// keep a decoded normalization throw separate from syntax and transport failures
fn unexpected_normalization_survives_the_settled_body_boundary() {
    let mut effects = Effects {
        outcomes: VecDeque::from([success_response()]),
        body_outcomes: VecDeque::from([GoogleRoutesBodyOutcome::UnexpectedNormalization]),
        ..Effects::default()
    };
    assert_eq!(
        block_on(get_google_route(
            &mut effects,
            "key",
            &request(TravelMode::Drive),
            GoogleRouteDestination {
                latitude: 47.0,
                longitude: -122.0,
            },
        )),
        Err(GoogleRouteUnexpectedNormalization)
    );
    assert_eq!(
        effects.events,
        [
            "usage-instant",
            "open",
            "route-time",
            "send",
            "complete-success",
            "read-body",
        ]
    );
}

#[test]
fn manual_origins_require_complete_geocoding_and_use_the_address_mask() {
    let request = GoogleRouteRequest {
        mode: TravelMode::Bicycle,
        origin: RecommendationOrigin::Address {
            address: "Mulkiteo".into(),
        },
    };
    let mut effects = Effects {
        outcomes: VecDeque::from([success_response()]),
        body_outcomes: VecDeque::from([decoded_routes(vec![land_route("600s")])]),
        ..Effects::default()
    };
    assert_eq!(
        block_on(get_google_route(
            &mut effects,
            "key",
            &request,
            GoogleRouteDestination {
                latitude: 47.0,
                longitude: -122.0
            },
        )),
        Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::OriginNeedsCorrection
        ))
    );
    assert!(
        effects.requests[0]
            .field_mask
            .ends_with(GOOGLE_ROUTES_ADDRESS_FIELD_MASK)
    );
    assert!(effects.requests[0].body.ends_with("\"regionCode\":\"us\"}"));
}

#[test]
fn direct_typescript_oracle_retains_all_route_rows() {
    let rows = include_str!("google_provider_cases.tsv")
        .lines()
        .filter(|row| row.starts_with("routes-"))
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 3);
    assert!(rows[0].contains("\"durationSeconds\":600"));
    assert_eq!(
        rows[0].split('\t').nth(2),
        Some("open,send,complete-success,body")
    );
    assert!(rows[1].contains("provider-quota-unavailable"));
    assert_eq!(
        rows[1].split('\t').nth(2),
        Some("open,send,complete-known-failure")
    );
    assert_eq!(
        rows[2].split('\t').nth(2),
        Some("open,send,complete-success,body")
    );
}
