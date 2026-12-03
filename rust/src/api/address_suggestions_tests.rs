#![forbid(unsafe_code)]

// provide only the generated api status dependency used by this isolated slice
mod contract {
    /// stable ferry status carried by the ordinary api wrapper
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

#[path = "address_suggestions.rs"]
mod address_suggestions;

use address_suggestions::{
    ADDRESS_SUGGESTIONS_SCHEMA_SHA256, ADDRESS_SUGGESTIONS_SOURCE_SHA256, AddressSuggestion,
    AddressSuggestionApiEnvelope, AddressSuggestionDailyAdmission, AddressSuggestionErrorBody,
    AddressSuggestionInputCandidate, AddressSuggestionProcessAdmission,
    AddressSuggestionProcessDecision, AddressSuggestionProviderOutcome,
    AddressSuggestionRequestDecision, AddressSuggestionResponseBody, AddressSuggestionsResponse,
    begin_post_address_suggestions, complete_address_suggestion_process_admission,
    complete_post_address_suggestions,
};
use contract::WsfStatus;

// construct one exact structured request candidate
fn input_candidate(kind: &str) -> AddressSuggestionInputCandidate {
    let mut candidate = AddressSuggestionInputCandidate {
        has_unknown_keys: false,
        input: Some(" Seattle ".into()),
        is_object: true,
        key_count: 1,
    };
    match kind {
        "control" => candidate.input = Some("abc\n".into()),
        "extra" => {
            candidate.has_unknown_keys = true;
            candidate.key_count = 2;
        }
        "null" => {
            candidate.input = None;
            candidate.is_object = false;
            candidate.key_count = 0;
        }
        "short" => candidate.input = Some("ab".into()),
        "unicode-199" => candidate.input = Some(format!("{}abc", "😀".repeat(98))),
        "unicode-201" => candidate.input = Some(format!("{}abc", "😀".repeat(99))),
        "valid" => {}
        _ => panic!("unknown address input fixture"),
    }
    candidate
}

// construct one sanitized provider response fixture
fn available_response() -> AddressSuggestionsResponse {
    AddressSuggestionsResponse {
        available: true,
        suggestions: vec![AddressSuggestion {
            address: "Synthetic address, Seattle, WA".into(),
            place_id: "ChIJ_synthetic".into(),
            primary_text: "Synthetic address".into(),
            secondary_text: "Seattle, WA".into(),
        }],
    }
}

// compare validation, limiter ordering, provider effects, and response decisions
#[test]
fn matches_address_suggestion_wire_decisions() {
    let fixture = include_str!("address_suggestion_cases.tsv");
    // visit each data row after the fixed header
    for line in fixture.lines().skip(1) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 11);
        let daily_admission = match fields[1] {
            "admitted" => AddressSuggestionDailyAdmission::Admitted,
            "failed" => AddressSuggestionDailyAdmission::Failed,
            "limited" => AddressSuggestionDailyAdmission::Limited,
            _ => panic!("unknown address daily admission fixture"),
        };
        let wsf_status = WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        };
        let first = begin_post_address_suggestions(
            &input_candidate(fields[3]),
            daily_admission,
            wsf_status,
        );
        let mut process_checks = 0;
        let mut provider_calls = 0;
        let response = match first {
            AddressSuggestionRequestDecision::Respond(response) => response,
            AddressSuggestionRequestDecision::CheckProcessAdmission(input) => {
                process_checks += 1;
                let expected = if fields[10] == "unicode-199" {
                    format!("{}abc", "😀".repeat(98))
                } else {
                    fields[10].into()
                };
                assert_eq!(input, expected, "{}", fields[0]);
                let process_admission = match fields[2] {
                    "admitted" => AddressSuggestionProcessAdmission::Admitted,
                    "failed" => AddressSuggestionProcessAdmission::Failed,
                    "limited" => AddressSuggestionProcessAdmission::Limited,
                    _ => panic!("unknown address process admission fixture"),
                };
                match complete_address_suggestion_process_admission(
                    input,
                    process_admission,
                    wsf_status,
                ) {
                    AddressSuggestionProcessDecision::Respond(response) => response,
                    AddressSuggestionProcessDecision::QueryProvider(input) => {
                        provider_calls += 1;
                        assert_eq!(input, expected, "{}", fields[0]);
                        let outcome = match fields[4] {
                            "available" => {
                                AddressSuggestionProviderOutcome::Completed(available_response())
                            }
                            "empty" => AddressSuggestionProviderOutcome::Completed(
                                AddressSuggestionsResponse {
                                    available: true,
                                    suggestions: Vec::new(),
                                },
                            ),
                            "failed" => AddressSuggestionProviderOutcome::Failed,
                            "unavailable" => AddressSuggestionProviderOutcome::Completed(
                                AddressSuggestionsResponse {
                                    available: false,
                                    suggestions: Vec::new(),
                                },
                            ),
                            _ => panic!("provider effect reached by unused fixture"),
                        };
                        complete_post_address_suggestions(outcome, wsf_status)
                    }
                }
            }
        };
        assert_eq!(process_checks.to_string(), fields[8], "{}", fields[0]);
        assert_eq!(provider_calls.to_string(), fields[9], "{}", fields[0]);
        assert_eq!(
            response.metadata.status.to_string(),
            fields[5],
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
        assert_eq!(response.metadata.x_robots_tag, "noindex, noarchive");
        let body = match (fields[7], response.envelope) {
            (
                "route",
                AddressSuggestionApiEnvelope::Route {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            (
                "error-handler",
                AddressSuggestionApiEnvelope::ErrorHandler {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            _ => panic!("address fixture envelope did not match rust response"),
        };
        match (fields[6], body) {
            ("available", AddressSuggestionResponseBody::Suggestions(response)) => {
                assert_eq!(response, available_response());
            }
            ("empty", AddressSuggestionResponseBody::Suggestions(response)) => {
                assert!(response.available);
                assert!(response.suggestions.is_empty());
            }
            ("unavailable", AddressSuggestionResponseBody::Suggestions(response)) => {
                assert!(!response.available);
                assert!(response.suggestions.is_empty());
            }
            ("internal-error", AddressSuggestionResponseBody::Error(error)) => {
                assert_eq!(error, AddressSuggestionErrorBody::InternalError);
            }
            ("invalid-request", AddressSuggestionResponseBody::Error(error)) => {
                assert_eq!(error.value(), "invalid_request");
            }
            _ => panic!("address fixture body did not match rust response"),
        }
    }
    assert_eq!(ADDRESS_SUGGESTIONS_SCHEMA_SHA256.len(), 64);
    assert_eq!(ADDRESS_SUGGESTIONS_SOURCE_SHA256.len(), 64);
}
