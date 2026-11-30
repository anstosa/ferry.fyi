use super::*;
use crate::http::{
    body_policy::BodyRefusal,
    buffered_response_writer::{
        BufferedHeaderName as Name,
        tests::{Event, Sink},
    },
    cache::CachePolicy,
    ingress_webhook_handoff::IngressWebhookFailure,
    revenue_cat_webhook::{WebhookEnvironment, WebhookRejection},
};

/// construct the inert selected outer fields used by both output paths.
fn headers(rate: &Draft8Headers) -> RevenueCatResponseHeaders<'_> {
    RevenueCatResponseHeaders {
        cache: CachePolicy::Live.headers(),
        strict_transport_security: Some("max-age=15552000"),
        rate: Some(rate),
    }
}

/// emit the exact acknowledgement bytes through the existing buffered sender.
#[test]
fn selected_acknowledgement_writes_exact_controller_response() {
    let rate = Draft8Headers {
        rate_limit: "\"revenuecat-webhook\"; r=119; t=60".into(),
        policy: "\"revenuecat-webhook\"; q=120; w=60; pk=:fixture:".into(),
        retry_after: None,
    };
    let mut sink = Sink::default();
    write_revenuecat_acknowledgement(
        RevenueCatWebhookAcknowledgement {
            duplicate: false,
            received: true,
        },
        headers(&rate),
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
    assert!(sink.events.contains(&Event::Set(
        Name::Etag,
        "\"23-0+mNVOpz+LcfjHdPA7RR9pI6W/A\"".into(),
    )));
    assert!(sink.events.contains(&Event::Append(
        Name::RateLimit,
        "\"revenuecat-webhook\"; r=119; t=60".into(),
    )));
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(
            br#"{"duplicate":false,"received":true}"#.to_vec()
        )))
    );
}

/// write the limiter response while returning the ordinary early parser unchanged.
#[test]
fn quota_writes_and_early_parser_remains_pending() {
    let rate = Draft8Headers {
        rate_limit: "\"revenuecat-webhook\"; r=0; t=60".into(),
        policy: "\"revenuecat-webhook\"; q=120; w=60; pk=:fixture:".into(),
        retry_after: Some(60),
    };
    let quota = IngressWebhookRefusal {
        environment: WebhookEnvironment::Production,
        failure: IngressWebhookFailure::Route(WebhookRejection::RateLimited),
    };
    let mut quota_sink = Sink::default();
    assert_eq!(
        write_revenuecat_refusal(quota, headers(&rate), &mut quota_sink).unwrap(),
        RevenueCatRefusalOutput::Written
    );
    assert_eq!(quota_sink.events.first(), Some(&Event::Status(429)));
    assert!(
        quota_sink
            .events
            .contains(&Event::Set(Name::RetryAfter, "60".into(),))
    );
    assert_eq!(
        quota_sink.events.last(),
        Some(&Event::End(Some(br#"{"error":"rate_limited"}"#.to_vec())))
    );

    let early = IngressWebhookRefusal {
        environment: WebhookEnvironment::Sandbox,
        failure: IngressWebhookFailure::OrdinaryApi(BodyRefusal::PayloadTooLarge),
    };
    let mut early_sink = Sink::default();
    assert_eq!(
        write_revenuecat_refusal(early, headers(&rate), &mut early_sink).unwrap(),
        RevenueCatRefusalOutput::Pending(early)
    );
    assert!(early_sink.events.is_empty());
}

/// an incomplete typed acknowledgement never produces an invented success response.
#[test]
fn unreceived_acknowledgement_has_no_output() {
    let rate = Draft8Headers {
        rate_limit: "fixture".into(),
        policy: "fixture".into(),
        retry_after: None,
    };
    let mut sink = Sink::default();
    assert_eq!(
        write_revenuecat_acknowledgement(
            RevenueCatWebhookAcknowledgement {
                duplicate: false,
                received: false
            },
            headers(&rate),
            &mut sink,
        ),
        Err(RevenueCatAcknowledgementOutputError::NotReceived)
    );
    assert!(sink.events.is_empty());
}
