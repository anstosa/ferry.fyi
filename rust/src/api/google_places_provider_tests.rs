use std::{
    collections::VecDeque,
    future::ready,
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::api::google_routes_provider::{GoogleRoutesUsageHandle, GoogleRoutesUsageOutcome};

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
    clock: i64,
    events: Vec<&'static str>,
    open_fails: bool,
    complete_fails: bool,
    requests: Vec<GooglePlacesHttpRequest>,
    outcomes: VecDeque<GooglePlacesTransportOutcome<(), ()>>,
    body_outcomes: VecDeque<GooglePlacesBodyOutcome<()>>,
    telemetry: Vec<GooglePlacesTelemetry>,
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

impl GooglePlacesProviderEffects for Effects {
    type TransportError = ();
    type Body = ();

    fn now_millis(&mut self) -> i64 {
        self.clock += 5;
        self.clock
    }

    fn send_google_places(
        &mut self,
        request: GooglePlacesHttpRequest,
    ) -> impl Future<Output = GooglePlacesTransportOutcome<Self::TransportError, Self::Body>> {
        self.events.push("send");
        self.requests.push(request);
        ready(self.outcomes.pop_front().expect("scripted places outcome"))
    }

    fn read_google_places_body(
        &mut self,
        _body: Self::Body,
    ) -> impl Future<Output = GooglePlacesBodyOutcome<Self::TransportError>> {
        self.events.push("read-body");
        ready(
            self.body_outcomes
                .pop_front()
                .expect("scripted places body outcome"),
        )
    }

    fn record_google_places(&mut self, telemetry: GooglePlacesTelemetry) {
        self.events.push("telemetry");
        self.telemetry.push(telemetry);
    }
}

fn prediction(place_id: &str) -> GooglePlacesEntry {
    GooglePlacesEntry::Place(GooglePlacePrediction {
        address: Some("Synthetic address, Seattle, WA".into()),
        place_id: Some(place_id.into()),
        primary_text: Some("Synthetic address".into()),
        secondary_text: Some("Seattle, WA".into()),
    })
}

/// Return one received response header with an opaque fixture body.
fn response(status: u16) -> GooglePlacesTransportOutcome<(), ()> {
    GooglePlacesTransportOutcome::Response(GooglePlacesHttpResponse { body: (), status })
}

/// Return one decoded Places body for the post-settlement parser boundary.
fn decoded(payload: GooglePlacesResponse) -> GooglePlacesBodyOutcome<()> {
    GooglePlacesBodyOutcome::Decoded(payload)
}

#[test]
fn sends_one_closed_request_after_usage_and_normalizes_distinct_places() {
    let payload = GooglePlacesResponse::Object {
        suggestions: Some(GooglePlacesSuggestions::Array(vec![
            prediction("ChIJ_synthetic"),
            prediction("ChIJ_synthetic"),
            GooglePlacesEntry::Other,
            prediction("invalid\nidentifier"),
        ])),
    };
    let mut effects = Effects {
        outcomes: VecDeque::from([response(200)]),
        body_outcomes: VecDeque::from([decoded(payload)]),
        ..Effects::default()
    };
    let result = block_on(autocomplete_google_places(
        &mut effects,
        true,
        "server-key",
        "Seattle",
    ));
    assert_eq!(
        result,
        AddressSuggestionsResponse {
            available: true,
            suggestions: vec![AddressSuggestion {
                address: "Synthetic address, Seattle, WA".into(),
                place_id: "ChIJ_synthetic".into(),
                primary_text: "Synthetic address".into(),
                secondary_text: "Seattle, WA".into(),
            }],
        }
    );
    assert_eq!(
        effects.events,
        [
            "usage-instant",
            "open",
            "send",
            "complete-success",
            "read-body",
            "telemetry"
        ]
    );
    let sent = &effects.requests[0];
    assert_eq!(sent.endpoint, GOOGLE_PLACES_ENDPOINT);
    assert_eq!(sent.timeout_ms, 2_500);
    assert_eq!(sent.field_mask, GOOGLE_PLACES_FIELD_MASK);
    assert_eq!(
        sent.body,
        "{\"input\":\"Seattle\",\"includeQueryPredictions\":false,\"languageCode\":\"en-US\",\"regionCode\":\"us\",\"locationBias\":{\"rectangle\":{\"low\":{\"latitude\":45,\"longitude\":-125},\"high\":{\"latitude\":50,\"longitude\":-119}}}}"
    );
    assert_eq!(
        effects.telemetry[0].stage,
        GooglePlacesStage::ProviderResponse
    );
    assert!(effects.telemetry[0].available);
}

#[test]
fn disabled_invalid_and_unconfigured_calls_do_no_external_work() {
    for (enabled, key, input) in [
        (false, "key", "Seattle"),
        (true, "", "Seattle"),
        (true, "key", "ab"),
        (true, "key", "abc\n"),
    ] {
        let mut effects = Effects::default();
        assert_eq!(
            block_on(autocomplete_google_places(
                &mut effects,
                enabled,
                key,
                input
            )),
            AddressSuggestionsResponse {
                available: false,
                suggestions: Vec::new()
            }
        );
        assert!(effects.events.is_empty());
    }
}

#[test]
fn failure_stage_is_fixed_and_contains_no_query_or_provider_data() {
    let cases = [
        (true, false, None, None, GooglePlacesStage::AccountingOpen),
        (
            false,
            false,
            Some(GooglePlacesTransportOutcome::Failed(())),
            None,
            GooglePlacesStage::ProviderRequest,
        ),
        (
            false,
            true,
            Some(response(200)),
            None,
            GooglePlacesStage::AccountingComplete,
        ),
        (
            false,
            false,
            Some(response(200)),
            Some(GooglePlacesBodyOutcome::Invalid),
            GooglePlacesStage::ProviderResponse,
        ),
    ];
    for (open_fails, complete_fails, outcome, body_outcome, expected_stage) in cases {
        let mut effects = Effects {
            open_fails,
            complete_fails,
            outcomes: outcome.into_iter().collect(),
            body_outcomes: body_outcome.into_iter().collect(),
            ..Effects::default()
        };
        let result = block_on(autocomplete_google_places(
            &mut effects,
            true,
            "private-key",
            "Sensitive starting address",
        ));
        assert!(!result.available);
        assert_eq!(effects.telemetry[0].stage, expected_stage);
        assert!(!effects.telemetry[0].available);
    }
}

#[test]
fn non_success_settles_known_failure_and_timeout_remains_unresolved() {
    let mut effects = Effects {
        outcomes: VecDeque::from([response(429)]),
        ..Effects::default()
    };
    assert!(
        !block_on(autocomplete_google_places(
            &mut effects,
            true,
            "key",
            "Seattle"
        ))
        .available
    );
    assert!(effects.events.contains(&"complete-failure"));
    assert!(!effects.events.contains(&"read-body"));

    let mut effects = Effects {
        outcomes: VecDeque::from([GooglePlacesTransportOutcome::Timeout]),
        ..Effects::default()
    };
    assert!(
        !block_on(autocomplete_google_places(
            &mut effects,
            true,
            "key",
            "Seattle"
        ))
        .available
    );
    assert!(
        !effects
            .events
            .iter()
            .any(|event| event.starts_with("complete"))
    );
    assert_eq!(
        effects.telemetry[0].stage,
        GooglePlacesStage::ProviderRequest
    );
}

#[test]
fn body_timeout_is_classified_after_success_settlement() {
    let mut effects = Effects {
        outcomes: VecDeque::from([response(200)]),
        body_outcomes: VecDeque::from([GooglePlacesBodyOutcome::Timeout]),
        ..Effects::default()
    };
    assert!(
        !block_on(autocomplete_google_places(
            &mut effects,
            true,
            "key",
            "Seattle"
        ))
        .available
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
    assert_eq!(
        effects.telemetry[0].stage,
        GooglePlacesStage::ProviderResponse
    );
}

#[test]
fn empty_object_is_available_but_malformed_or_oversized_suggestions_are_not() {
    let payloads = [
        (GooglePlacesResponse::Object { suggestions: None }, true),
        (
            GooglePlacesResponse::Object {
                suggestions: Some(GooglePlacesSuggestions::Other),
            },
            false,
        ),
        (
            GooglePlacesResponse::Object {
                suggestions: Some(GooglePlacesSuggestions::Array(vec![
                    GooglePlacesEntry::Other;
                    6
                ])),
            },
            false,
        ),
        (GooglePlacesResponse::Other, false),
    ];
    for (payload, expected) in payloads {
        let mut effects = Effects {
            outcomes: VecDeque::from([response(200)]),
            body_outcomes: VecDeque::from([decoded(payload)]),
            ..Effects::default()
        };
        assert_eq!(
            block_on(autocomplete_google_places(
                &mut effects,
                true,
                "key",
                "Seattle"
            ))
            .available,
            expected
        );
    }
}

#[test]
fn direct_typescript_oracle_retains_all_places_rows() {
    let rows = include_str!("google_provider_cases.tsv")
        .lines()
        .filter(|row| row.starts_with("places-"))
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 3);
    assert!(rows[0].contains("ChIJ_synthetic"));
    assert_eq!(
        rows[0].split('\t').nth(2),
        Some("open,send,complete-success,body")
    );
    assert_eq!(
        rows[1].split('\t').nth(2),
        Some("open,send,complete-known-failure")
    );
    assert_eq!(
        rows[2].split('\t').nth(2),
        Some("open,send,complete-success,body")
    );
}
