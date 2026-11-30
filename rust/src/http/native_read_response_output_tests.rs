use std::borrow::Cow;

use super::*;
use crate::http::{
    buffered_response_writer::{
        BufferedHeaderName as Name,
        tests::{Event, Sink},
    },
    native_access::config::NativeConfigSuccess,
    native_configuration::{
        AutomaticNativeDetectors, AutomaticNativeEndpointUrls, AutomaticNativeParameters,
    },
    native_policy_status::NativeCredentialExpiryBucket,
};

/// construct a report only through the test-only selected report factory
fn selected_candidate(outcome: NativeCandidateDispatchOutcome) -> NativeCandidateDispatch {
    NativeCandidateDispatch::test_report(outcome)
}

/// create one inert reached limiter result.
fn rate(name: &'static str, window_seconds: u64) -> Draft8Headers {
    Draft8Headers {
        rate_limit: format!("\"{name}\"; r=29; t=60"),
        policy: format!("\"{name}\"; q=30; w={window_seconds}; pk=:fixture:"),
        retry_after: None,
    }
}

/// create the four successful limiter observations in source order.
fn reached_rates() -> [Option<Draft8Headers>; 4] {
    [
        Some(rate("automatic-native-ip-burst", 60)),
        Some(rate("automatic-native-ip-daily", 86_400)),
        Some(rate("automatic-native-enrollment-burst", 60)),
        Some(rate("automatic-native-enrollment-daily", 86_400)),
    ]
}

/// create one sanitized validated configuration fixture.
fn config() -> AutomaticNativeConfiguration<'static> {
    AutomaticNativeConfiguration {
        config_generation: 7,
        content_hash: Cow::Borrowed(
            "dab45c3de35923bea63f9fb19e4b6cc919dfc3091f46f7aa46fbdbb4902fb3de",
        ),
        detectors: AutomaticNativeDetectors {
            terminal_enabled: true,
            vessel_enabled: false,
        },
        generated_at_ms: 1_720_000_000_000,
        parameters: AutomaticNativeParameters {
            candidate_retention_ms: 43_200_000,
            fleet_context_max_age_ms: 120_000,
            future_tolerance_ms: 60_000,
            max_location_accuracy_millimeters: 100_000,
            max_pending_candidates: 24,
        },
        regions: vec![AutomaticTerminalRegion {
            config_generation: 7,
            latitude_e7: 473_000_000,
            longitude_e7: -1_225_000_000,
            radius_millimeters: 304_800,
            terminal_id: Cow::Borrowed("1"),
        }],
        schema_version: 1,
        server_policy_generation: 9,
        server_time_ms: 1_720_000_001_000,
        urls: AutomaticNativeEndpointUrls {
            candidates: Cow::Borrowed("https://ferry.fyi/api/leaderboards/native/candidates"),
            config: Cow::Borrowed("https://ferry.fyi/api/leaderboards/native/config"),
            enrollment: Cow::Borrowed("https://ferry.fyi/api/leaderboards/native/enrollment"),
            status: Cow::Borrowed("https://ferry.fyi/api/leaderboards/native/status"),
        },
    }
}

/// emit the exact validated config body and installed native metadata.
#[test]
fn writes_config_contract_and_metadata() {
    let report = NativeConfigDispatchReport::test_report(
        Ok(NativeConfigSuccess { config: config() }),
        reached_rates(),
    );
    let mut sink = Sink::default();
    write_native_config_read(
        report,
        Freshness::default(),
        Some("max-age=15552000"),
        &mut sink,
    )
    .unwrap();
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert!(
        sink.events
            .contains(&Event::Set(Name::CacheControl, "no-store".into()))
    );
    assert!(sink.events.contains(&Event::Set(
        Name::StrictTransportSecurity,
        "max-age=15552000".into(),
    )));
    assert!(
        sink.events
            .contains(&Event::Set(Name::XRobotsTag, "noindex, noarchive".into(),))
    );
    assert!(sink.events.iter().any(|event| matches!(
        event,
        Event::Set(Name::Etag, value) if value.starts_with('"')
    )));
    let rate_events: Vec<_> = sink
        .events
        .iter()
        .filter(|event| matches!(event, Event::Append(_, _)))
        .collect();
    assert_eq!(
        rate_events,
        [
            &Event::Append(
                Name::RateLimit,
                "\"automatic-native-ip-burst\"; r=29; t=60".into(),
            ),
            &Event::Append(
                Name::RateLimitPolicy,
                "\"automatic-native-ip-burst\"; q=30; w=60; pk=:fixture:".into(),
            ),
            &Event::Append(
                Name::RateLimit,
                "\"automatic-native-ip-daily\"; r=29; t=60".into(),
            ),
            &Event::Append(
                Name::RateLimitPolicy,
                "\"automatic-native-ip-daily\"; q=30; w=86400; pk=:fixture:".into(),
            ),
            &Event::Append(
                Name::RateLimit,
                "\"automatic-native-enrollment-burst\"; r=29; t=60".into(),
            ),
            &Event::Append(
                Name::RateLimitPolicy,
                "\"automatic-native-enrollment-burst\"; q=30; w=60; pk=:fixture:".into(),
            ),
            &Event::Append(
                Name::RateLimit,
                "\"automatic-native-enrollment-daily\"; r=29; t=60".into(),
            ),
            &Event::Append(
                Name::RateLimitPolicy,
                "\"automatic-native-enrollment-daily\"; q=30; w=86400; pk=:fixture:".into(),
            ),
        ]
    );
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(
            concat!(
                "{\"configGeneration\":7,",
                "\"contentHash\":\"dab45c3de35923bea63f9fb19e4b6cc919dfc3091f46f7aa46fbdbb4902fb3de\",",
                "\"detectors\":{\"terminalEnabled\":true,\"vesselEnabled\":false},",
                "\"generatedAtMs\":1720000000000,",
                "\"parameters\":{\"candidateRetentionMs\":43200000,",
                "\"fleetContextMaxAgeMs\":120000,\"futureToleranceMs\":60000,",
                "\"maxLocationAccuracyMillimeters\":100000,\"maxPendingCandidates\":24},",
                "\"regions\":[{\"configGeneration\":7,\"latitudeE7\":473000000,",
                "\"longitudeE7\":-1225000000,\"radiusMillimeters\":304800,",
                "\"terminalId\":\"1\"}],\"schemaVersion\":1,",
                "\"serverPolicyGeneration\":9,\"serverTimeMs\":1720000001000,",
                "\"urls\":{\"candidates\":\"https://ferry.fyi/api/leaderboards/native/candidates\",",
                "\"config\":\"https://ferry.fyi/api/leaderboards/native/config\",",
                "\"enrollment\":\"https://ferry.fyi/api/leaderboards/native/enrollment\",",
                "\"status\":\"https://ferry.fyi/api/leaderboards/native/status\"}}"
            )
            .as_bytes()
            .to_vec(),
        )))
    );
}

/// emit the exact validated status body through the shared buffered sender.
#[test]
fn writes_status_contract_in_shared_order() {
    let report = NativeStatusDispatchReport::test_report(
        Ok(NativePolicyStatusHttpResponse {
            status: 200,
            body: NativePolicyStatusHttpBody::Status(ValidatedNativePolicyStatus {
                automatic_enabled: true,
                credential_expiry_bucket: NativeCredentialExpiryBucket::SevenDaysOrMore,
                rotate_recommended: false,
                schema_version: 1,
                server_policy_generation: 9.0,
            }),
        }),
        reached_rates(),
    );
    let mut sink = Sink::default();
    write_native_status_read(report, Freshness::default(), None, &mut sink).unwrap();
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert!(sink.events.contains(&Event::Set(
        Name::ContentType,
        "application/json; charset=utf-8".into(),
    )));
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(
            br#"{"automaticEnabled":true,"credentialExpiryBucket":"seven_days_or_more","rotateRecommended":false,"schemaVersion":1,"serverPolicyGeneration":9}"#
                .to_vec(),
        )))
    );
}

/// keep config denials private and preserve the exact bearer challenge
#[test]
fn writes_config_refusal_with_reached_limits_only() {
    let refusal = NativeAccessRefusal {
        status: 401,
        code: NativeAccessCode::NativeOutcome(AutomaticCheckinOutcome::AuthenticationFailed),
        server_policy_generation: None,
        bearer_challenge: true,
    };
    let report = NativeConfigDispatchReport::test_report(
        Err(refusal),
        [Some(rate("ip-burst", 60)), None, None, None],
    );
    let mut sink = Sink::default();
    write_native_config_read(report, Freshness::default(), None, &mut sink).unwrap();
    assert_eq!(sink.events.first(), Some(&Event::Status(401)));
    assert!(
        sink.events
            .contains(&Event::Set(Name::WwwAuthenticate, "Bearer".into()))
    );
    assert_eq!(
        sink.events
            .iter()
            .filter(|event| matches!(event, Event::Append(_, _)))
            .count(),
        2
    );
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(
            br#"{"error":"authentication_failed","schemaVersion":1,"serverPolicyGeneration":null}"#
                .to_vec()
        )))
    );
}

/// preserve the distinct sanitized status-handler failure
#[test]
fn writes_status_handler_failure() {
    use crate::http::native_policy_status::{NativePolicyStatusError, NativePolicyStatusFailure};
    let report = NativeStatusDispatchReport::test_report(
        Ok(NativePolicyStatusHttpResponse {
            status: 500,
            body: NativePolicyStatusHttpBody::Failure(NativePolicyStatusFailure {
                error: NativePolicyStatusError::InternalError,
                schema_version: 1,
                server_policy_generation: Some(9.0),
            }),
        }),
        reached_rates(),
    );
    let mut sink = Sink::default();
    write_native_status_read(report, Freshness::default(), None, &mut sink).unwrap();
    assert_eq!(sink.events.first(), Some(&Event::Status(500)));
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(
            br#"{"error":"internal_error","schemaVersion":1,"serverPolicyGeneration":9}"#.to_vec()
        )))
    );
}

/// emit the committed revoke response using the mutation sender
#[test]
fn writes_revoke_success_and_failure() {
    use crate::http::native_access::revoke::NativeRevokeSuccess;
    let mut sink = Sink::default();
    write_native_revoke(
        NativeRevokeDispatch::test_report(
            Ok(NativeRevokeSuccess {
                schema_version: 1,
                server_policy_generation: 19,
            }),
            reached_rates(),
        ),
        Freshness {
            if_none_match: Some("*"),
            ..Freshness::default()
        },
        None,
        &mut sink,
    )
    .unwrap();
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(
            br#"{"revoked":true,"schemaVersion":1,"serverPolicyGeneration":19}"#.to_vec()
        )))
    );
    let mut sink = Sink::default();
    write_native_revoke(
        NativeRevokeDispatch::test_report(
            Err(NativeAccessRefusal {
                status: 503,
                code: NativeAccessCode::NativeInternalError,
                server_policy_generation: Some(19),
                bearer_challenge: false,
            }),
            reached_rates(),
        ),
        Freshness::default(),
        None,
        &mut sink,
    )
    .unwrap();
    assert_eq!(sink.events.first(), Some(&Event::Status(503)));
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(
            br#"{"error":"internal_error","schemaVersion":1,"serverPolicyGeneration":19}"#.to_vec()
        )))
    );
}

/// emit the canonical receipt field order including the optional retry hint
#[test]
fn writes_candidate_receipt_with_optional_hint() {
    use crate::http::native_candidate_response::NativeCandidateHttpResponse;
    let report = selected_candidate(NativeCandidateDispatchOutcome::Handled {
        response: NativeCandidateHttpResponse {
            status: 200,
            body: ValidatedNativeCandidateResponse {
                credited: false,
                disposition: NativeCandidateDisposition::Retryable,
                outcome: AutomaticCheckinOutcome::HistoryWarming,
                retry_after_seconds: Some(23.0),
                schema_version: 1,
                server_policy_generation: Some(19.0),
            },
        },
        rate_headers: reached_rates(),
    });
    let mut sink = Sink::default();
    assert!(
        write_native_candidate(
            report,
            Freshness {
                if_none_match: Some("*"),
                ..Freshness::default()
            },
            None,
            &mut sink
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert_eq!(sink.events.last(), Some(&Event::End(Some(
        br#"{"credited":false,"disposition":"retryable","outcome":"history_warming","retryAfterSeconds":23,"schemaVersion":1,"serverPolicyGeneration":19}"#.to_vec()
    ))));
}

/// construct a real completed ordinary representation for the unowned handoff
fn ordinary_representation(
    bytes: &[u8],
) -> crate::http::bounded_body_buffer::AcceptedBodyRepresentation {
    use crate::http::{
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        bounded_body_buffer::BoundedBodyBuffer,
        early_policy::PeerTransport,
        ingress_body_handoff::{IngressBodyAdmission, IngressBodyPlan, prepare_body},
        ingress_dispatch::{IngressRequest, dispatch},
    };
    let selected = dispatch(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: false },
        method: "POST",
        target: "/api/ads/exposure",
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let IngressBodyPlan::Immediate(capability) = prepare_body(&selected) else {
        panic!("ordinary fixture needs a directly admitted parser");
    };
    let IngressBodyAdmission::Read(budget) = capability.admit(BodyMeta {
        has_body: true,
        application_json: true,
        charset: None,
        declared: DeclaredLength::Decimal(bytes.len() as u64),
        coding: ContentCoding::Identity,
    }) else {
        panic!("ordinary fixture metadata should be accepted");
    };
    let mut buffer = BoundedBodyBuffer::new(budget);
    buffer.append_representation(bytes).unwrap();
    buffer.finish().unwrap()
}

/// keep unowned input unhandled and distinguish candidate denial before access
#[test]
fn writes_only_owned_candidate_reports() {
    let mut sink = Sink::default();
    let body = ordinary_representation(b"{ }");
    let original_pointer = body.bytes().as_ptr();
    let original_owner = body.accepted();
    let unowned = write_native_candidate(
        NativeCandidateDispatch::unowned(body),
        Freshness::default(),
        None,
        &mut sink,
    )
    .unwrap()
    .unwrap();
    let NativeCandidateDispatchOutcome::UnownedBody(body) = unowned.into_outcome() else {
        panic!("unowned representation must remain unselected");
    };
    assert_eq!(body.accepted(), original_owner);
    assert_eq!(body.bytes(), b"{ }");
    assert_eq!(body.bytes().as_ptr(), original_pointer);
    assert!(sink.events.is_empty());
    assert!(
        write_native_candidate(
            selected_candidate(NativeCandidateDispatchOutcome::InvalidBody(
                NativeAccessRefusal {
                    status: 422,
                    code: NativeAccessCode::Candidate(AutomaticCheckinOutcome::InvalidCandidate),
                    server_policy_generation: None,
                    bearer_challenge: false,
                }
            )),
            Freshness::default(),
            None,
            &mut sink
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(sink.events.first(), Some(&Event::Status(422)));
    assert_eq!(sink.events.last(), Some(&Event::End(Some(
        br#"{"credited":false,"disposition":"final","outcome":"invalid_candidate","schemaVersion":1,"serverPolicyGeneration":null}"#.to_vec()
    ))));
    assert!(
        !sink
            .events
            .iter()
            .any(|event| matches!(event, Event::Append(_, _)))
    );
}

/// preserve the candidate-specific denial and reached blocking limit metadata
#[test]
fn writes_candidate_rate_refusal() {
    let mut blocked = rate("ip-burst", 60);
    blocked.retry_after = Some(17);
    let report = selected_candidate(NativeCandidateDispatchOutcome::AccessDenied {
        refusal: NativeAccessRefusal {
            status: 429,
            code: NativeAccessCode::Candidate(AutomaticCheckinOutcome::RateLimited),
            server_policy_generation: None,
            bearer_challenge: false,
        },
        rate_headers: [Some(blocked), None, None, None],
    });
    let mut sink = Sink::default();
    assert!(
        write_native_candidate(report, Freshness::default(), None, &mut sink)
            .unwrap()
            .is_none()
    );
    assert_eq!(sink.events.first(), Some(&Event::Status(429)));
    assert!(
        sink.events
            .contains(&Event::Set(Name::RetryAfter, "17".into()))
    );
    assert_eq!(sink.events.last(), Some(&Event::End(Some(
        br#"{"credited":false,"disposition":"retryable","outcome":"rate_limited","schemaVersion":1,"serverPolicyGeneration":null}"#.to_vec()
    ))));
}

/// reject invalid numeric report values before writing any sink event
#[test]
fn rejects_noncanonical_native_report_numbers() {
    use crate::http::native_candidate_response::NativeCandidateHttpResponse;
    use crate::http::native_policy_status::{NativePolicyStatusError, NativePolicyStatusFailure};
    // each invalid generation remains a terminal writer error rather than a coerced integer
    for generation in [f64::NAN, f64::INFINITY, -1.0, 1.5, 9_007_199_254_740_992.0] {
        let mut sink = Sink::default();
        let status = NativeStatusDispatchReport::test_report(
            Ok(NativePolicyStatusHttpResponse {
                status: 500,
                body: NativePolicyStatusHttpBody::Failure(NativePolicyStatusFailure {
                    error: NativePolicyStatusError::InternalError,
                    schema_version: 1,
                    server_policy_generation: Some(generation),
                }),
            }),
            reached_rates(),
        );
        assert_eq!(
            write_native_status_read(status, Freshness::default(), None, &mut sink),
            Err(NativeReportOutputError::InvalidReport)
        );
        assert!(sink.events.is_empty());
    }
    // reject hints outside the exact positive unsigned 32-bit range before output
    for hint in [0.0, -1.0, 0.5, f64::NAN, f64::INFINITY, 4_294_967_296.0] {
        let mut sink = Sink::default();
        let candidate = selected_candidate(NativeCandidateDispatchOutcome::Handled {
            response: NativeCandidateHttpResponse {
                status: 200,
                body: ValidatedNativeCandidateResponse {
                    credited: false,
                    disposition: NativeCandidateDisposition::Retryable,
                    outcome: AutomaticCheckinOutcome::HistoryWarming,
                    retry_after_seconds: Some(hint),
                    schema_version: 1,
                    server_policy_generation: Some(19.0),
                },
            },
            rate_headers: reached_rates(),
        });
        assert!(matches!(
            write_native_candidate(candidate, Freshness::default(), None, &mut sink),
            Err(NativeReportOutputError::InvalidReport)
        ));
        assert!(sink.events.is_empty());
    }
}
