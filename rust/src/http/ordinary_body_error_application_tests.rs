use super::*;
use crate::http::{
    body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
    body_policy::{BodyMeta, ContentCoding, DeclaredLength},
    buffered_response_writer::{
        BufferedHeaderName as Name,
        tests::{Event, Sink},
    },
    early_policy::PeerTransport,
    ingress_dispatch::{IngressRequest, dispatch_bound},
    ordinary_request_body::prepare_ordinary_request_body,
};

struct UnavailableCodec;
impl BodyDecoder for UnavailableCodec {
    /// This fixture never constructs a physical codec.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected codec")
    }
    /// This fixture never completes a physical codec.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected codec finish")
    }
}

/// Construct one ordinary request without a live transport.
fn bound(target: &'static str) -> BoundIngress<'static> {
    dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method: "POST",
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    })
}

/// Use a regular short JSON representation metadata fixture.
fn meta() -> BodyMeta<'static> {
    BodyMeta {
        has_body: true,
        application_json: true,
        charset: None,
        declared: DeclaredLength::Decimal(16),
        coding: ContentCoding::Identity,
    }
}

/// Fixed inert WSF observation for the ordinary API envelope.
fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// The existing unsupported-charset normalization reaches the bare OTA response owner.
#[test]
fn normalized_metadata_refusal_keeps_ota_protocol() {
    let admission = prepare_ordinary_request_body(
        bound("/api/ota/manifest"),
        BodyMeta {
            charset: Some("us-ascii"),
            ..meta()
        },
        |_| -> Result<UnavailableCodec, DecodeFailure> {
            panic!("metadata refusal constructed codec")
        },
    );
    let mut sink = Sink::default();
    let OrdinaryBodyErrorOutput::AwaitDrain(admission) = settle_ordinary_body_preparation(
        admission,
        BodyOutputReadiness::DrainRequired,
        || panic!("bare OTA error sampled WSF"),
        &mut sink,
    )
    .unwrap() else {
        panic!("ordinary metadata refusal did not wait for transport")
    };
    assert!(sink.events.is_empty());
    let OrdinaryBodyErrorOutput::AwaitDrain(admission) = settle_ordinary_body_preparation(
        admission,
        BodyOutputReadiness::WritableBeforeDrain,
        || panic!("bare ota parser refusal sampled wsf"),
        &mut sink,
    )
    .unwrap() else {
        panic!("ordinary parser refusal must still wait for drain");
    };
    assert!(sink.events.is_empty());
    assert!(matches!(
        settle_ordinary_body_preparation(
            admission,
            BodyOutputReadiness::Drained,
            || panic!("bare OTA error sampled WSF"),
            &mut sink,
        ),
        Ok(OrdinaryBodyErrorOutput::Written)
    ));
    assert_eq!(sink.events.first(), Some(&Event::Status(415)));
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(
            br#"{"error":"unsupported_media_type"}"#.to_vec()
        )))
    );
    assert!(sink.events.iter().all(|event| !matches!(
        event,
        Event::Set(Name::AccessControlAllowOrigin, _) | Event::Append(Name::RateLimit, _)
    )));
}

/// A held codec construction failure uses the existing generic ordinary error sender.
#[test]
fn decoder_unavailable_finalizes_ordinary_error() {
    let admission = prepare_ordinary_request_body(
        bound("/api/ads/exposures"),
        BodyMeta {
            coding: ContentCoding::Gzip,
            ..meta()
        },
        |_| -> Result<UnavailableCodec, DecodeFailure> { Err(DecodeFailure) },
    );
    let mut sink = Sink::default();
    assert!(matches!(
        settle_ordinary_body_preparation(
            admission,
            BodyOutputReadiness::Drained,
            status,
            &mut sink
        ),
        Ok(OrdinaryBodyErrorOutput::Written)
    ));
    assert_eq!(sink.events.first(), Some(&Event::Status(500)));
    assert!(matches!(sink.events.last(),
        Some(Event::End(Some(body))) if body.starts_with(b"{\"body\":{\"error\":\"internal_error\"}")));
    assert!(
        sink.events
            .iter()
            .all(|event| !matches!(event, Event::Append(Name::RateLimit, _)))
    );
}

/// Transport interruption remains an explicit handoff without sampling WSF status.
#[test]
fn interrupted_reader_stays_transport_owned() {
    let OrdinaryBodyPreparation::Read(reader) = prepare_ordinary_request_body(
        bound("/api/ads/exposures"),
        meta(),
        |_| -> Result<UnavailableCodec, DecodeFailure> {
            panic!("identity fixture constructed codec")
        },
    ) else {
        panic!("normal body reader not admitted")
    };
    let failure = reader.interrupted();
    let mut sink = Sink::default();
    let OrdinaryBodyErrorOutput::Handoff(retained) = settle_ordinary_body_read_failure(
        failure,
        BodyOutputReadiness::DrainRequired,
        || panic!("interrupted reader sampled WSF"),
        &mut sink,
    )
    .unwrap() else {
        panic!("interrupted transport got wire response")
    };
    assert!(matches!(
        retained.failure,
        RequestBodyFailure::Framing { .. }
    ));
    assert_eq!(retained.ingress.request().target, "/api/ads/exposures");
    assert!(sink.events.is_empty());
}

struct FailingCodec;
impl BodyDecoder for FailingCodec {
    /// Model a normal codec failure without interpreting fixture bytes.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        Err(DecodeFailure)
    }
    /// The reader retains the original failure and never calls completion.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("failed codec completed")
    }
}

/// A decoder refusal after transport admission still reaches the pre-wrapper error owner.
#[test]
fn decoder_read_failure_retains_original_error_stage() {
    use crate::http::framed_request_body::RequestBodyFrame;
    let OrdinaryBodyPreparation::Read(mut reader) = prepare_ordinary_request_body(
        bound("/api/ads/exposures"),
        BodyMeta {
            coding: ContentCoding::Gzip,
            ..meta()
        },
        |_| Ok(FailingCodec),
    ) else {
        panic!("codec reader not admitted")
    };
    assert!(reader.frame(RequestBodyFrame::Data(b"fixture")).is_err());
    let failure = match reader.end() {
        Err(failure) => failure,
        Ok(_) => panic!("failed codec completed"),
    };
    let mut sink = Sink::default();
    let OrdinaryBodyErrorOutput::AwaitDrain(failure) = settle_ordinary_body_read_failure(
        failure,
        BodyOutputReadiness::DrainRequired,
        || panic!("undrained reader sampled WSF"),
        &mut sink,
    )
    .unwrap() else {
        panic!("decoder failure did not wait for drain")
    };
    assert!(sink.events.is_empty());
    assert_eq!(failure.ingress.request().target, "/api/ads/exposures");
    assert!(matches!(
        settle_ordinary_body_read_failure(failure, BodyOutputReadiness::Drained, status, &mut sink),
        Ok(OrdinaryBodyErrorOutput::Written)
    ));
    assert_eq!(sink.events.first(), Some(&Event::Status(400)));
    assert!(matches!(sink.events.last(),
        Some(Event::End(Some(body))) if body.starts_with(b"{\"body\":{\"error\":\"invalid_request\"}")));
}
