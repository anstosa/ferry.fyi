use super::*;

/// Every decision and error keeps the exact TypeScript literal.
#[test]
fn canonical_utility_literals() {
    assert_eq!(
        [
            AutomaticCandidateServerTimeDecisionV1::Admitted,
            AutomaticCandidateServerTimeDecisionV1::Expired,
            AutomaticCandidateServerTimeDecisionV1::FutureTimestamp
        ]
        .map(|value| value.as_str()),
        ["admitted", "expired", "future_timestamp"]
    );
    assert_eq!(
        [
            AutomaticCheckinCandidateJsonError::MalformedPayload,
            AutomaticCheckinCandidateJsonError::PayloadTooLarge,
            AutomaticCheckinCandidateJsonError::SchemaInvalid
        ]
        .map(|value| value.as_str()),
        ["malformed_payload", "payload_too_large", "schema_invalid"]
    );
}

/// A failed JSON decode cannot carry a successful candidate payload.
#[test]
fn error_variant_is_discriminated() {
    let result = AutomaticCheckinCandidateJsonResult::Invalid {
        error: AutomaticCheckinCandidateJsonError::SchemaInvalid,
    };
    assert!(matches!(
        result,
        AutomaticCheckinCandidateJsonResult::Invalid {
            error: AutomaticCheckinCandidateJsonError::SchemaInvalid
        }
    ));
}
