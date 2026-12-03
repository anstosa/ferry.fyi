use super::super::ordinary_ingress_policy_wire::finalize_ordinary_before_wrapper;
use super::*;
use crate::{
    contract::WsfStatus,
    http::{
        api_policy::{ApiClass, ChallengeHint, ErrorHints, ResponseStage, api_error},
        buffered_response_writer::{
            BufferedHeaderName as Name,
            tests::{Event, Sink},
        },
        early_policy::PeerTransport,
        framed_request_body::BodyOutputReadiness,
        ingress_dispatch::{IngressRequest, dispatch_bound},
    },
};

/// Build one existing source-owned ordinary error using inert admitted head fields.
fn error_response(
    method: &'static str,
    target: &'static str,
    class: ApiClass,
) -> OrdinaryIngressPolicyResponse<'static> {
    let ingress = dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    finalize_ordinary_before_wrapper(
        BodyOutputReadiness::Drained
            .drained()
            .expect("fixture output"),
        &ingress,
        api_error(
            class,
            ResponseStage::BeforeApiWrapper,
            ErrorHints {
                status: Some(400.0),
                status_code: None,
                canonical_challenge: ChallengeHint::Nullish,
                lowercase_challenge: ChallengeHint::Nullish,
            },
        ),
        || WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        },
    )
    .unwrap()
}

/// The finalized ordinary error reaches the sink with its original strong tag and bytes.
#[test]
fn ordinary_error_output_uses_existing_finalized_fields() {
    let response = error_response("GET", "/api/terminals", ApiClass::AnonymousRead);
    let mut sink = Sink::default();
    response.write(None, &mut sink).unwrap();
    assert_eq!(sink.events.first(), Some(&Event::Status(400)));
    assert!(
        sink.events
            .contains(&Event::Set(Name::Etag, response.etag.clone().unwrap()))
    );
    assert!(sink.events.contains(&Event::Set(
        Name::ContentLength,
        response.content_length.unwrap().to_string()
    )));
    assert_eq!(sink.events.last(), Some(&Event::End(response.body.clone())));
}

/// The raw OTA error keeps its raw representation and has no invented outer rate fields.
#[test]
fn ota_error_output_keeps_raw_body() {
    let response = error_response("POST", "/api/ota/manifest", ApiClass::Ota);
    let mut sink = Sink::default();
    response.write(None, &mut sink).unwrap();
    assert_eq!(sink.events.first(), Some(&Event::Status(400)));
    assert!(
        sink.events
            .contains(&Event::Set(Name::CacheControl, "no-store".into()))
    );
    assert!(
        !sink
            .events
            .iter()
            .any(|event| matches!(event, Event::Append(Name::RateLimit, _)))
    );
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(
            br#"{"error":"invalid_request"}"#.to_vec()
        )))
    );
}
