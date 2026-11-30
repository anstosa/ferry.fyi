//! Exercise the composed raw route without opening providers or a physical database.

use super::*;
use crate::contract::WsfStatus;
use crate::http::{
    body_decode_stream::DecodedChunks,
    body_policy::DeclaredLength,
    buffered_response_writer::{
        BufferedHeaderName as Name,
        tests::{Event, Sink},
    },
    early_policy::PeerTransport,
    framed_request_body::{BodyErrorOutput, BodyOutputReadiness, FramingFailure},
    ingress_dispatch::{IngressRequest, dispatch_bound},
    rate_limit::Draft8Headers,
    revenue_cat_webhook::{PersistedWebhook, WebhookEnvelope},
};
use std::{
    cell::Cell,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

const BODY: &[u8] = b" {\"event\":{\"id\":\"fixture\"}} ";
const PATH: &str = "/api/supporter/revenuecat/webhook/production";
const ENVIRONMENT: WebhookEnvironment = WebhookEnvironment::Production;

/// Select the installed remaining-count spelling for one deterministic hit.
fn rate_limit(blocked: bool) -> &'static str {
    // denied requests expose no remaining capacity
    if blocked {
        "\"revenuecat-webhook\"; r=0; t=60"
    } else {
        "\"revenuecat-webhook\"; r=119; t=60"
    }
}

/// Build one inert limiter receipt whose fields can be traced to the response.
fn rate(blocked: bool) -> Draft8Headers {
    Draft8Headers {
        rate_limit: rate_limit(blocked).into(),
        policy: "\"revenuecat-webhook\"; q=120; w=60; pk=:fixture:".into(),
        retry_after: blocked.then_some(60),
    }
}

/// Admit one request while preserving the exact emitted limiter receipt.
fn allowed() -> WebhookRateDecision {
    WebhookRateDecision::Allowed(rate(false))
}

/// Return one fixed WSF observation for enveloped early failures.
fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// Assert that one retained limiter receipt is appended exactly once.
fn assert_rate_once(sink: &Sink, blocked: bool) {
    assert_eq!(
        sink.events
            .iter()
            .filter(|event| matches!(event, Event::Append(Name::RateLimit, _)))
            .count(),
        1
    );
    assert_eq!(
        sink.events
            .iter()
            .filter(|event| matches!(event, Event::Append(Name::RateLimitPolicy, _)))
            .count(),
        1
    );
    assert!(
        sink.events
            .contains(&Event::Append(Name::RateLimit, rate_limit(blocked).into()))
    );
    assert!(sink.events.contains(&Event::Append(
        Name::RateLimitPolicy,
        "\"revenuecat-webhook\"; q=120; w=60; pk=:fixture:".into()
    )));
    assert_eq!(
        sink.events
            .iter()
            .filter(|event| matches!(event, Event::Set(Name::RetryAfter, _)))
            .count(),
        usize::from(blocked)
    );
    // a denied limiter retains its exact blocking delay
    if blocked {
        assert!(
            sink.events
                .contains(&Event::Set(Name::RetryAfter, "60".into()))
        );
    }
}

/// Read one optional typed header value from the inert output sink.
fn output_header(events: &[Event], name: Name) -> Option<&str> {
    let values: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::Set(found, value) | Event::Append(found, value) if *found == name => {
                Some(value.as_str())
            }
            _ => None,
        })
        .collect();
    assert!(values.len() <= 1, "duplicate {name:?}");
    values.first().copied()
}

/// Compare one Rust response with the exact installed Node pre-controller row.
fn assert_wire_row(id: &str, sink: &Sink) {
    let row = include_str!("webhook_precontroller_wire_rows.tsv")
        .lines()
        .find(|row| row.split_once('\t').is_some_and(|(found, _)| found == id))
        .unwrap_or_else(|| panic!("missing oracle row {id}"));
    let columns: Vec<_> = row.split('\t').collect();
    let [
        _,
        status,
        body,
        cache,
        robots,
        rate,
        policy,
        retry,
        content_type,
        content_length,
        etag,
        _trace,
    ] = columns.as_slice()
    else {
        panic!("oracle row schema changed");
    };
    assert_eq!(columns.len(), 12);
    assert_eq!(
        sink.events
            .iter()
            .filter_map(|event| match event {
                Event::Status(value) => Some(*value),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [status.parse::<u16>().expect("oracle status")]
    );
    let bodies: Vec<_> = sink
        .events
        .iter()
        .filter_map(|event| match event {
            Event::End(Some(value)) => Some(std::str::from_utf8(value).expect("response utf8")),
            Event::End(None) => Some("-"),
            _ => None,
        })
        .collect();
    assert_eq!(bodies, [*body]);
    // compare every reviewed header column with its sole typed operation
    for (name, expected) in [
        (Name::CacheControl, cache),
        (Name::XRobotsTag, robots),
        (Name::RateLimit, rate),
        (Name::RateLimitPolicy, policy),
        (Name::RetryAfter, retry),
        (Name::ContentType, content_type),
        (Name::ContentLength, content_length),
        (Name::Etag, etag),
    ] {
        assert_eq!(output_header(&sink.events, name).unwrap_or("-"), *expected);
    }
}

/// Construct one sealed, non-production fixture request.
fn ingress<'a>(method: &'a str, target: &'a str) -> BoundIngress<'a> {
    dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: false },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    })
}

/// Preserve exact wire metadata for identity or compressed representations.
const fn meta(coding: ContentCoding, wire_length: u64) -> BodyMeta<'static> {
    BodyMeta {
        has_body: true,
        application_json: true,
        charset: None,
        declared: DeclaredLength::Decimal(wire_length),
        coding,
    }
}

/// Consume the inert composed route without a physical task runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture effects must settle immediately"),
    }
}

struct Codec<'a> {
    reads: &'a Cell<usize>,
    finishes: &'a Cell<usize>,
}

impl BodyDecoder for Codec<'_> {
    /// Count arbitrary fixture wire bytes without forwarding them as raw JSON.
    fn feed(&mut self, input: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        self.reads.set(self.reads.get() + input.len());
        Ok(())
    }

    /// Emit the exact fixture representation only when the decoder completes.
    fn finish(self, sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        self.finishes.set(self.finishes.get() + 1);
        sink.emit(BODY)
    }
}

struct FailingCodec;

impl BodyDecoder for FailingCodec {
    /// reject the first admitted compressed fragment without emitting bytes
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        Err(DecodeFailure)
    }

    /// a failed compressed stream must never reach completion
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("failed codec reached completion")
    }
}

/// Identity requests must not construct any codec.
fn no_codec(_: ContentCoding) -> Result<Codec<'static>, DecodeFailure> {
    panic!("unexpected decoder selection")
}

#[derive(Clone, Copy, Default)]
enum Scenario {
    #[default]
    Success,
    InvalidSignature,
    InvalidEvent,
    IngestFailure,
    AckFailure,
}

#[derive(Default)]
struct Effects {
    scenario: Scenario,
    trace: Vec<&'static str>,
}

impl WebhookEffects for Effects {
    type DurableId = &'static str;
    type Error = &'static str;

    /// Observe exact decoded bytes and the sealed sandbox route.
    fn verify(
        &mut self,
        environment: WebhookEnvironment,
        headers: WebhookHeaders<'_>,
        body: &[u8],
    ) -> Result<bool, Self::Error> {
        assert_eq!(environment, ENVIRONMENT);
        assert_eq!(headers.authorization, Some("inert fixture"));
        assert_eq!(body, BODY);
        self.trace.push("verify");
        Ok(!matches!(self.scenario, Scenario::InvalidSignature))
    }

    /// Decode only after successful verification.
    fn parse(
        &mut self,
        environment: WebhookEnvironment,
        body: &[u8],
    ) -> Result<Option<WebhookEnvelope>, Self::Error> {
        assert_eq!(environment, ENVIRONMENT);
        assert_eq!(body, BODY);
        self.trace.push("parse");
        Ok(
            (!matches!(self.scenario, Scenario::InvalidEvent)).then(|| WebhookEnvelope {
                app_id: None,
                app_user_ids: Vec::new(),
                environment,
                event_id: "fixture".into(),
                event_timestamp_ms: 1,
                event_type: "fixture".into(),
            }),
        )
    }

    /// Hash the same exact representation.
    fn hash_body(&mut self, body: &[u8]) -> [u8; 32] {
        assert_eq!(body, BODY);
        self.trace.push("hash");
        [7; 32]
    }

    /// Represent the existing durable inbox terminal with an inert receipt.
    fn ingest(
        &mut self,
        envelope: WebhookEnvelope,
        digest: [u8; 32],
    ) -> impl Future<Output = Result<PersistedWebhook<Self::DurableId>, Self::Error>> + Send {
        assert_eq!(envelope.environment, ENVIRONMENT);
        assert_eq!(digest, [7; 32]);
        self.trace.push("ingest");
        ready(if matches!(self.scenario, Scenario::IngestFailure) {
            Err("commit")
        } else {
            Ok(PersistedWebhook {
                event_id: "fixture",
                duplicate: false,
            })
        })
    }

    /// Record the response handoff after the durable receipt.
    fn acknowledge(&mut self, duplicate: bool) -> Result<(), Self::Error> {
        assert!(!duplicate);
        self.trace.push("ack");
        if matches!(self.scenario, Scenario::AckFailure) {
            Err("output")
        } else {
            Ok(())
        }
    }

    /// Admit deferred reconciliation only after a successful acknowledgement.
    fn defer_reconciliation(&mut self, environment: WebhookEnvironment, event_id: Self::DurableId) {
        assert_eq!(environment, ENVIRONMENT);
        assert_eq!(event_id, "fixture");
        self.trace.push("defer");
    }
}

/// Pass only inert header values to the verifier fixture.
const fn headers() -> WebhookHeaders<'static> {
    WebhookHeaders {
        authorization: Some("inert fixture"),
        signature: None,
    }
}

/// Obtain one read-capability through real ingress selection and admission.
fn identity_reader() -> BoundWebhookReader<'static, Codec<'static>> {
    match prepare_webhook_application(
        ingress("POST", PATH),
        meta(ContentCoding::Identity, BODY.len() as u64),
        allowed,
        no_codec,
    ) {
        WebhookApplicationPreparation::Ready(reader) => reader,
        _ => panic!("fixture must reach the raw framed reader"),
    }
}

/// Verify a clean identity body crosses every actual effect boundary once.
#[test]
fn identity_frames_dispatch_exact_bytes_after_completion() {
    let reader = identity_reader();
    let mut effects = Effects::default();
    let reader = reader
        .frame(RequestBodyFrame::Data(&BODY[..5]))
        .unwrap_or_else(|_| panic!("first identity frame failed"));
    let reader = reader
        .frame(RequestBodyFrame::Data(&BODY[5..]))
        .unwrap_or_else(|_| panic!("second identity frame failed"));
    assert!(effects.trace.is_empty());
    assert!(matches!(
        settle(reader.end(headers(), &mut effects)),
        WebhookApplicationCompletion::Acknowledged
    ));
    assert_eq!(
        effects.trace,
        ["verify", "parse", "hash", "ingest", "ack", "defer"]
    );
}

/// Chunked transport trailers settle the same raw representation without becoming headers.
#[test]
fn chunked_trailers_do_not_change_the_verified_representation() {
    let prepared = prepare_webhook_application(
        ingress("POST", PATH),
        BodyMeta {
            declared: DeclaredLength::Absent,
            ..meta(ContentCoding::Identity, 0)
        },
        allowed,
        no_codec,
    );
    let WebhookApplicationPreparation::Ready(reader) = prepared else {
        panic!("chunked fixture must admit framing");
    };
    let mut effects = Effects::default();
    let reader = reader
        .frame(RequestBodyFrame::Data(BODY))
        .unwrap_or_else(|_| panic!("chunked identity frame failed"));
    let reader = reader
        .frame(RequestBodyFrame::Trailers)
        .unwrap_or_else(|_| panic!("chunked trailer failed"));
    assert!(matches!(
        settle(reader.end(headers(), &mut effects)),
        WebhookApplicationCompletion::Acknowledged
    ));
    assert_eq!(
        effects.trace,
        ["verify", "parse", "hash", "ingest", "ack", "defer"]
    );
}

/// Fixed compressed wire length is independent of the exact decoded bytes.
#[test]
fn compressed_frames_verify_only_the_completed_representation() {
    let (reads, finishes, slots) = (Cell::new(0), Cell::new(0), Cell::new(0));
    let prepared = prepare_webhook_application(
        ingress("POST", PATH),
        meta(ContentCoding::Gzip, 3),
        || {
            slots.set(slots.get() + 1);
            allowed()
        },
        |coding| {
            assert_eq!(coding, ContentCoding::Gzip);
            assert_eq!(slots.get(), 1);
            Ok(Codec {
                reads: &reads,
                finishes: &finishes,
            })
        },
    );
    let WebhookApplicationPreparation::Ready(reader) = prepared else {
        panic!("compressed fixture must admit framing");
    };
    let mut effects = Effects::default();
    let reader = reader
        .frame(RequestBodyFrame::Data(b"a"))
        .unwrap_or_else(|_| panic!("first compressed frame failed"));
    let reader = reader
        .frame(RequestBodyFrame::Data(b"bc"))
        .unwrap_or_else(|_| panic!("second compressed frame failed"));
    assert_eq!(finishes.get(), 0);
    assert!(effects.trace.is_empty());
    assert!(matches!(
        settle(reader.end(headers(), &mut effects)),
        WebhookApplicationCompletion::Acknowledged
    ));
    assert_eq!((reads.get(), finishes.get(), slots.get()), (3, 1, 1));
    assert_eq!(
        effects.trace,
        ["verify", "parse", "hash", "ingest", "ack", "defer"]
    );
}

/// Other owners, automatic options and rate refusals cannot start the codec.
#[test]
fn unselected_options_and_rate_failure_preserve_original_owner() {
    let slots = Cell::new(0);
    let take = || {
        slots.set(slots.get() + 1);
        WebhookRateDecision::Denied(rate(true))
    };
    let unrelated = prepare_webhook_application(
        ingress("GET", "/api/cameras"),
        meta(ContentCoding::Gzip, 2),
        take,
        no_codec,
    );
    let WebhookApplicationPreparation::Handoff(original) = unrelated else {
        panic!("unrelated request must be untouched");
    };
    assert_eq!(original.request().target, "/api/cameras");
    let options = prepare_webhook_application(
        ingress("OPTIONS", PATH),
        meta(ContentCoding::Gzip, 2),
        take,
        no_codec,
    );
    let WebhookApplicationPreparation::Options(options) = options else {
        panic!("raw webhook OPTIONS lost router ownership")
    };
    assert_eq!(options.ingress().request().method, "OPTIONS");
    assert_eq!(slots.get(), 0);
    let mut options_sink = Sink::default();
    assert!(matches!(
        options.settle(BodyOutputReadiness::WritableBeforeDrain, &mut options_sink),
        Ok(BodyErrorOutput::Written)
    ));
    assert_eq!(
        options_sink.events,
        [
            Event::Status(200),
            Event::Set(Name::CacheControl, "no-store".into()),
            Event::Set(Name::CdnCacheControl, "no-store".into()),
            Event::Set(Name::SurrogateControl, "no-store".into()),
            Event::Set(Name::Allow, "POST".into()),
            Event::Set(Name::ContentLength, "4".into()),
            Event::Set(Name::ContentType, "text/plain".into()),
            Event::Set(Name::XContentTypeOptions, "nosniff".into()),
            Event::End(Some(b"POST".to_vec())),
        ]
    );
    let rejected = prepare_webhook_application(
        ingress("POST", PATH),
        meta(ContentCoding::Gzip, u64::MAX),
        take,
        no_codec,
    );
    let WebhookApplicationPreparation::Rejected(refusal) = rejected else {
        panic!("denied rate slot must retain its route refusal");
    };
    assert_eq!(refusal.refusal.environment, ENVIRONMENT);
    assert_eq!(
        refusal.refusal.failure,
        IngressWebhookFailure::Route(WebhookRejection::RateLimited)
    );
    assert_eq!(slots.get(), 1);
    let mut sink = Sink::default();
    assert!(matches!(
        refusal.settle(
            BodyOutputReadiness::WritableBeforeDrain,
            || panic!("bare rate refusal sampled WSF"),
            &mut sink,
        ),
        Ok(BodyErrorOutput::Written)
    ));
    assert_eq!(sink.events.first(), Some(&Event::Status(429)));
    assert_rate_once(&sink, true);
    assert_wire_row("limiter-denied", &sink);
}

/// Decode and framing failures retain their distinct output and transport gates.
#[test]
fn decode_and_framing_failures_preserve_output_gates() {
    let mut effects = Effects::default();
    let short = identity_reader()
        .frame(RequestBodyFrame::Data(&BODY[..3]))
        .unwrap_or_else(|_| panic!("short frame failed early"));
    let WebhookApplicationCompletion::ReaderFailed(short) =
        settle(short.end(headers(), &mut effects))
    else {
        panic!("short body must retain its reader failure");
    };
    assert_eq!(short.ingress().request().target, PATH);
    assert_eq!(
        short.failure(),
        RequestBodyFailure::Framing {
            boundary: BodyErrorBoundary::OrdinaryApi,
            reason: FramingFailure::LengthShort,
        }
    );
    let mut framing_sink = Sink::default();
    assert!(matches!(
        short.settle(
            BodyOutputReadiness::Drained,
            || panic!("short framing sampled WSF"),
            &mut framing_sink,
        ),
        Ok(BodyErrorOutput::Handoff(_))
    ));
    assert!(framing_sink.events.is_empty());
    let excess = identity_reader()
        .frame(RequestBodyFrame::Data(BODY))
        .unwrap_or_else(|_| panic!("complete fixed frame failed"));
    let Err(excess) = excess.frame(RequestBodyFrame::Data(b"x")) else {
        panic!("excess frame must consume the reader");
    };
    assert_eq!(
        excess.failure(),
        RequestBodyFailure::Framing {
            boundary: BodyErrorBoundary::OrdinaryApi,
            reason: FramingFailure::LengthExceeded,
        }
    );
    assert!(matches!(
        excess.settle(
            BodyOutputReadiness::Drained,
            || panic!("excess framing sampled WSF"),
            &mut framing_sink,
        ),
        Ok(BodyErrorOutput::Handoff(_))
    ));
    let (reads, finishes) = (Cell::new(0), Cell::new(0));
    let prepared = prepare_webhook_application(
        ingress("POST", PATH),
        meta(ContentCoding::Gzip, 3),
        allowed,
        |_| {
            Ok(Codec {
                reads: &reads,
                finishes: &finishes,
            })
        },
    );
    let WebhookApplicationPreparation::Ready(interrupted) = prepared else {
        panic!("fixture must admit framing");
    };
    let interrupted = interrupted
        .frame(RequestBodyFrame::Data(b"a"))
        .unwrap_or_else(|_| panic!("interrupted frame failed early"));
    let failure = interrupted.interrupted();
    assert_eq!(
        failure.failure(),
        RequestBodyFailure::Framing {
            boundary: BodyErrorBoundary::OrdinaryApi,
            reason: FramingFailure::Interrupted
        }
    );
    assert_eq!(finishes.get(), 0);
    assert!(effects.trace.is_empty());
    let mut interrupted_sink = Sink::default();
    assert!(matches!(
        failure.settle(
            BodyOutputReadiness::TransportUnowned,
            || panic!("lost interrupted transport sampled WSF"),
            &mut interrupted_sink,
        ),
        Ok(BodyErrorOutput::TransportUnowned)
    ));
    assert!(interrupted_sink.events.is_empty());

    let prepared = prepare_webhook_application(
        ingress("POST", PATH),
        meta(ContentCoding::Gzip, 2),
        allowed,
        |_| Ok(FailingCodec),
    );
    let WebhookApplicationPreparation::Ready(decoded) = prepared else {
        panic!("failing codec fixture must admit framing");
    };
    let Err(decoded) = decoded.frame(RequestBodyFrame::Data(b"ok")) else {
        panic!("decode failure must consume its reader");
    };
    let samples = Cell::new(0);
    let mut decoded_sink = Sink::default();
    let BodyErrorOutput::AwaitDrain(decoded) = decoded
        .settle(
            BodyOutputReadiness::WritableBeforeDrain,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut decoded_sink,
        )
        .unwrap_or_else(|_| panic!("hold undrained decode failure"))
    else {
        panic!("enveloped decode failure must wait for drain");
    };
    assert_eq!(samples.get(), 0);
    assert!(decoded_sink.events.is_empty());
    assert!(matches!(
        decoded.settle(
            BodyOutputReadiness::Drained,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut decoded_sink,
        ),
        Ok(BodyErrorOutput::Written)
    ));
    assert_eq!(samples.get(), 1);
    assert_eq!(decoded_sink.events.first(), Some(&Event::Status(400)));
    assert_rate_once(&decoded_sink, false);
    assert_wire_row("corrupt-gzip", &decoded_sink);
}

/// Route rejection, commit failure and sink refusal remain terminal without deferred work.
#[test]
fn selected_dispatch_failures_stop_at_the_original_effect_boundary() {
    for (scenario, expected) in [
        (Scenario::InvalidSignature, &["verify"][..]),
        (Scenario::InvalidEvent, &["verify", "parse"][..]),
        (
            Scenario::IngestFailure,
            &["verify", "parse", "hash", "ingest"][..],
        ),
        (
            Scenario::AckFailure,
            &["verify", "parse", "hash", "ingest", "ack"][..],
        ),
    ] {
        let reader = identity_reader()
            .frame(RequestBodyFrame::Data(BODY))
            .unwrap_or_else(|_| panic!("dispatch frame failed"));
        let mut effects = Effects {
            scenario,
            ..Effects::default()
        };
        let result = settle(reader.end(headers(), &mut effects));
        match (scenario, result) {
            (Scenario::InvalidSignature, WebhookApplicationCompletion::Rejected(refusal)) => {
                assert_eq!(refusal.ingress().request().target, PATH);
                assert_eq!(
                    refusal.refusal.failure,
                    IngressWebhookFailure::Route(WebhookRejection::InvalidSignature)
                );
            }
            (Scenario::InvalidEvent, WebhookApplicationCompletion::Rejected(refusal)) => {
                assert_eq!(
                    refusal.refusal.failure,
                    IngressWebhookFailure::Route(WebhookRejection::InvalidEvent)
                );
            }
            (
                Scenario::IngestFailure,
                WebhookApplicationCompletion::DispatchFailed(WebhookApplicationDispatchFailure {
                    error: WebhookDispatchError::Ingest("commit"),
                    ..
                }),
            )
            | (
                Scenario::AckFailure,
                WebhookApplicationCompletion::DispatchFailed(WebhookApplicationDispatchFailure {
                    error: WebhookDispatchError::Acknowledge("output"),
                    ..
                }),
            ) => {}
            _ => panic!("unexpected original terminal"),
        }
        assert_eq!(effects.trace, expected);
    }
}

/// Route and parser refusals settle once with their original protocol and limiter receipt.
#[test]
fn route_and_parser_refusals_settle_once_with_retained_rate() {
    let reader = identity_reader()
        .frame(RequestBodyFrame::Data(BODY))
        .unwrap_or_else(|_| panic!("signature frame failed"));
    let mut effects = Effects {
        scenario: Scenario::InvalidSignature,
        ..Effects::default()
    };
    let WebhookApplicationCompletion::Rejected(refusal) =
        settle(reader.end(headers(), &mut effects))
    else {
        panic!("signature fixture must reach the route refusal");
    };
    let samples = Cell::new(0);
    let mut sink = Sink::default();
    let BodyErrorOutput::AwaitDrain(refusal) = refusal
        .settle(
            BodyOutputReadiness::WritableBeforeDrain,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        )
        .unwrap_or_else(|_| panic!("hold signature refusal"))
    else {
        panic!("signature refusal must wait for body drain");
    };
    assert_eq!(samples.get(), 0);
    assert!(sink.events.is_empty());
    assert!(matches!(
        refusal.settle(
            BodyOutputReadiness::Drained,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        ),
        Ok(BodyErrorOutput::Written)
    ));
    assert_eq!(samples.get(), 0);
    assert_eq!(sink.events.first(), Some(&Event::Status(401)));
    assert_rate_once(&sink, false);
    assert_wire_row("invalid-signature", &sink);
    assert_eq!(effects.trace, ["verify"]);
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(
            br#"{"error":"invalid_webhook_signature"}"#.to_vec()
        )))
    );
    let prepared = prepare_webhook_application(
        ingress("POST", PATH),
        meta(ContentCoding::Identity, u64::MAX),
        allowed,
        no_codec,
    );
    let WebhookApplicationPreparation::Rejected(refusal) = prepared else {
        panic!("oversized fixture must reach the outer parser owner");
    };
    assert_eq!(refusal.ingress().request().target, PATH);
    assert!(matches!(
        refusal.refusal.failure,
        IngressWebhookFailure::OrdinaryApi(_)
    ));
    let mut parser_sink = Sink::default();
    let BodyErrorOutput::AwaitDrain(refusal) = refusal
        .settle(
            BodyOutputReadiness::WritableBeforeDrain,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut parser_sink,
        )
        .unwrap_or_else(|_| panic!("hold parser refusal"))
    else {
        panic!("enveloped parser refusal must wait for drain");
    };
    assert_eq!(samples.get(), 0);
    assert!(parser_sink.events.is_empty());
    assert!(matches!(
        refusal.settle(
            BodyOutputReadiness::Drained,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut parser_sink,
        ),
        Ok(BodyErrorOutput::Written)
    ));
    assert_eq!(samples.get(), 1);
    assert_eq!(parser_sink.events.first(), Some(&Event::Status(413)));
    assert_rate_once(&parser_sink, false);
    assert_wire_row("declared-over-limit", &parser_sink);
    let Event::End(Some(body)) = parser_sink.events.last().expect("parser refusal body") else {
        panic!("enveloped parser refusal must write JSON");
    };
    assert!(body.starts_with(b"{\"body\":{\"error\":\"payload_too_large\"}"));

    let prepared = prepare_webhook_application(
        ingress("POST", PATH),
        meta(ContentCoding::Identity, u64::MAX),
        allowed,
        no_codec,
    );
    let WebhookApplicationPreparation::Rejected(unowned) = prepared else {
        panic!("lost-output parser fixture must retain refusal");
    };
    let mut unowned_sink = Sink::default();
    assert!(matches!(
        unowned.settle(
            BodyOutputReadiness::TransportUnowned,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut unowned_sink,
        ),
        Ok(BodyErrorOutput::TransportUnowned)
    ));
    assert_eq!(samples.get(), 1);
    assert!(unowned_sink.events.is_empty());
}
