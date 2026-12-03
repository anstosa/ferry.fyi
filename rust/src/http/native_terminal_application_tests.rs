use super::*;
use crate::http::{
    body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
    body_policy::{BodyMeta, BodyProfile, ContentCoding, DeclaredLength},
    buffered_response_writer::{
        BufferedHeaderName as Name, BufferedHeaderValue,
        tests::{Event, Sink},
    },
    early_policy::PeerTransport,
    ingress_body_handoff::{BodyErrorBoundary, BodyParserOwner},
    ingress_dispatch::{IngressRequest, dispatch_bound},
    ingress_request_body::RequestBodyPreparation,
    native_access::{
        AuthorizedNativeAccess, NativeAccessEffects, NativeAuthenticationResult, NativeRateKey,
        NativeRateObservation,
        candidate::{
            NativeCandidateDecodeFailure, NativeCandidateHandlerResponse, NativeCandidateJsonInput,
            NativeDecodedCandidate,
        },
        config::{NativeConfigEffectFailure, NativeConfigHandlerResponse},
        revoke::{NativeRevokeEffectFailure, NativeRevokeHandlerResponse},
        status::NativeStatusHandlerResponse,
    },
    native_candidate_response::{NativeCandidateHandlerFailure, NativeResponseValue},
    native_candidate_semantics::NativeCandidateValue,
    native_configuration::ParsedNativeConfigurationUrl,
    native_ingress_gate::{NativeIngressHead, NativeIngressPolicy},
    native_policy_status::{NativePolicyStatusHandlerFailure, NativePolicyStatusValue},
    rate_limit::{LimitHit, NativeLimit},
};
use std::{
    future::{Future, ready},
    net::Ipv4Addr,
    pin::pin,
    task::{Context, Poll, Waker},
};

const CANDIDATE_PATH: &str = "/api/leaderboards/native/candidates";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Identity native bodies never construct or feed a codec.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity body reached codec")
    }

    /// Identity native bodies never complete a codec.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity body completed codec")
    }
}

/// Settle only futures backed by immediate inert effects.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // every fixture effect is intentionally ready on first poll
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("inert native fixture unexpectedly pending"),
    }
}

/// Read one optional native response field from the inert sink.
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

/// Compare one actual native writer result with the installed Node row.
fn assert_native_body_wire_row(id: &str, sink: &Sink) {
    let row = include_str!("native_candidate_body_wire_rows.tsv")
        .lines()
        .find(|row| row.split_once('\t').is_some_and(|(found, _)| found == id))
        .unwrap_or_else(|| panic!("missing native body oracle row {id}"));
    let columns: Vec<_> = row.split('\t').collect();
    let [
        _,
        status,
        body,
        cache,
        cdn_cache,
        surrogate,
        robots,
        content_type,
        content_length,
        etag,
    ] = columns.as_slice()
    else {
        panic!("native body oracle row schema changed")
    };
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
            Event::End(Some(value)) => {
                Some(std::str::from_utf8(value).expect("native response utf8"))
            }
            Event::End(None) => Some("-"),
            _ => None,
        })
        .collect();
    assert_eq!(bodies, [*body]);
    // each public field retains one typed writer operation
    for (name, expected) in [
        (Name::CacheControl, cache),
        (Name::CdnCacheControl, cdn_cache),
        (Name::SurrogateControl, surrogate),
        (Name::XRobotsTag, robots),
        (Name::ContentType, content_type),
        (Name::ContentLength, content_length),
        (Name::Etag, etag),
    ] {
        assert_eq!(output_header(&sink.events, name).unwrap_or("-"), *expected);
    }
}

/// Bind one request to the real top-level native selection.
fn ingress(method: &'static str, target: &'static str, tls: bool) -> BoundIngress<'static> {
    dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    })
}

/// Retain inert body metadata suitable for every native route fixture.
fn head(bytes: usize) -> NativeIngressHead<'static> {
    NativeIngressHead {
        browser_origin: None,
        content_encoding: None,
        body: BodyMeta {
            has_body: bytes != 0,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(bytes as u64),
            coding: ContentCoding::Identity,
        },
    }
}

/// Apply the exact trusted production transport policy.
fn policy() -> NativeIngressPolicy<'static> {
    NativeIngressPolicy {
        enforce_https: true,
        enforce_origin: true,
        normalized_origin: Some("https://ferry.fyi"),
    }
}

/// Assemble all native metadata beside one owned ingress at the trusted fixture boundary.
fn intake(
    method: &'static str,
    target: &'static str,
    tls: bool,
    bytes: usize,
) -> NativeTerminalIntake<'static> {
    intake_with_head(method, target, tls, head(bytes))
}

/// Assemble one intake with explicitly controlled body metadata.
fn intake_with_head(
    method: &'static str,
    target: &'static str,
    tls: bool,
    head: NativeIngressHead<'static>,
) -> NativeTerminalIntake<'static> {
    assemble_native_terminal_intake(
        ingress(method, target, tls),
        NativeTerminalIntakeMetadata {
            head,
            policy: policy(),
            ip: IpPartition::V4(Ipv4Addr::LOCALHOST),
            authorization: None,
            trusted_origin: Some("https://ferry.fyi"),
            freshness: Freshness {
                cache_control: Some("no-cache"),
                ..Freshness::default()
            },
        },
    )
}

/// Produce one body-free terminal only through its owned ingress preparation.
fn body_free_selected(method: &'static str, target: &'static str) -> BoundNativeBodyFree<'static> {
    let prepared = prepare_native_terminal::<NoCodec>(intake(method, target, true, 0), |_| {
        panic!("body-free route constructed codec")
    });
    // only an exact owned body-free route may produce the selected terminal
    match prepared {
        NativeTerminalPreparation::BodyFree(selected) => selected,
        _ => panic!("fixture route did not produce a body-free permit"),
    }
}

/// Complete one accepted candidate through the real selected frame reader.
fn native_candidate(bytes: &[u8]) -> BoundNativeCandidateBody<'static> {
    native_candidate_with_head(head(bytes.len()), bytes)
}

/// Complete one candidate while retaining explicit media and charset metadata.
fn native_candidate_with_head(
    head: NativeIngressHead<'static>,
    bytes: &[u8],
) -> BoundNativeCandidateBody<'static> {
    let prepared = prepare_native_terminal::<NoCodec>(
        intake_with_head("POST", CANDIDATE_PATH, true, head),
        |_| panic!("identity route constructed codec"),
    );
    let NativeTerminalPreparation::Candidate(reader) = prepared else {
        panic!("candidate fixture did not produce its reader")
    };
    let reader = match reader.frame(RequestBodyFrame::Data(bytes)) {
        Ok(reader) => reader,
        Err(_) => panic!("candidate fixture rejected its complete frame"),
    };
    // verified EOF is required before dispatch can observe bytes
    match reader.end() {
        NativeCandidateReadCompletion::Accepted(body) => body,
        _ => panic!("candidate fixture did not complete"),
    }
}

#[derive(Default)]
struct DeniedEffects {
    trace: Vec<&'static str>,
}

impl NativeAccessEffects for DeniedEffects {
    /// Observe only the two pre-authentication limiter effects.
    fn take_slot(&mut self, stage: NativeLimit, _: NativeRateKey<'_>) -> NativeRateObservation {
        self.trace.push(match stage {
            NativeLimit::IpBurst => "ip-burst",
            NativeLimit::IpDaily => "ip-daily",
            NativeLimit::EnrollmentBurst => "enrollment-burst",
            NativeLimit::EnrollmentDaily => "enrollment-daily",
        });
        NativeRateObservation {
            hit: LimitHit {
                limit: 10,
                used: 1,
                reset_at_ms: 60_000,
            },
            now_ms: 1_000,
            effective_window_ms: 60_000,
            key_digest_prefix: [1; 6],
        }
    }

    /// Missing bearer input must stop before the verifier.
    fn authenticate(
        &mut self,
        _: crate::native_checkin_policy::AutomaticCheckinNativeScope,
        _: &str,
    ) -> impl Future<Output = NativeAuthenticationResult> + Send {
        self.trace.push("authenticate");
        ready(NativeAuthenticationResult::Unavailable)
    }
}

impl NativeConfigEffects for DeniedEffects {
    /// A denied config request cannot reach its service.
    fn get_config(
        &mut self,
        _: AuthorizedNativeAccess,
    ) -> impl Future<Output = Result<NativeConfigHandlerResponse, NativeConfigEffectFailure>> + Send
    {
        self.trace.push("config");
        ready(Err(NativeConfigEffectFailure::Statusless))
    }
}

struct StatusOutput;

impl NativeStatusHandlerResponse for StatusOutput {
    /// A denied status request never borrows service output.
    fn as_status_value(&self) -> NativePolicyStatusValue<'_> {
        panic!("denied status exposed output")
    }
}

impl NativeStatusEffects for DeniedEffects {
    type Output = StatusOutput;

    /// A denied status request cannot reach its service.
    fn get_status(
        &mut self,
        _: AuthorizedNativeAccess,
    ) -> impl Future<Output = Result<Self::Output, NativePolicyStatusHandlerFailure>> + Send {
        self.trace.push("status");
        ready(Err(NativePolicyStatusHandlerFailure::Unavailable))
    }
}

struct RevokeOutput;

impl NativeRevokeHandlerResponse for RevokeOutput {
    /// A denied revoke request never borrows service output.
    fn as_response_value(&self) -> NativeResponseValue<'_> {
        panic!("denied revoke exposed output")
    }
}

impl NativeRevokeEffects for DeniedEffects {
    type Output = RevokeOutput;

    /// A denied revoke request cannot reach its mutation.
    fn revoke(
        &mut self,
        _: AuthorizedNativeAccess,
    ) -> impl Future<Output = Result<Self::Output, NativeRevokeEffectFailure>> + Send {
        self.trace.push("revoke");
        ready(Err(NativeRevokeEffectFailure::Unavailable))
    }
}

struct NoConfigPorts;

impl NativeConfigurationPorts for NoConfigPorts {
    type DigestError = ();

    /// Denied config requests cannot parse returned URLs.
    fn parse_url(&self, _: &str) -> Option<ParsedNativeConfigurationUrl> {
        panic!("denied config parsed URL")
    }

    /// Denied config requests cannot hash returned regions.
    fn sha256(&self, _: &[u8]) -> Result<[u8; 32], Self::DigestError> {
        panic!("denied config hashed regions")
    }
}

/// All three body-free permits select only their named dispatch and exact writer method.
#[test]
fn selected_body_free_endpoints_stop_after_their_access_refusal() {
    let cases = [
        ("GET", "/api/leaderboards/native/config"),
        ("GET", "/api/leaderboards/native/status"),
        ("DELETE", "/api/leaderboards/native/enrollment"),
    ];
    // exercise each sealed permit without sharing mutable effect owners
    for (method, target) in cases {
        let selected = body_free_selected(method, target);
        assert_eq!(selected.ingress().request().method, method);
        assert_eq!(selected.intake().ip(), IpPartition::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(selected.intake().authorization(), None);
        let (mut config, mut status, mut revoke): (DeniedEffects, DeniedEffects, DeniedEffects) =
            Default::default();
        let mut sink = Sink::default();
        assert!(matches!(
            settle(run_native_body_free_terminal(
                selected,
                BodyOutputReadiness::WritableBeforeDrain,
                &NoConfigPorts,
                NativeBodyFreeEffects {
                    config: &mut config,
                    status: &mut status,
                    revoke: &mut revoke,
                },
                &mut sink,
            ))
            .unwrap(),
            BodyErrorOutput::Written
        ));
        let traces = [&config.trace, &status.trace, &revoke.trace];
        assert_eq!(traces.iter().filter(|trace| !trace.is_empty()).count(), 1);
        assert!(
            traces
                .iter()
                .any(|trace| trace.as_slice() == ["ip-burst", "ip-daily"])
        );
        assert_eq!(sink.events.first(), Some(&Event::Status(401)));
        assert!(
            sink.events
                .contains(&Event::Set(Name::WwwAuthenticate, "Bearer".into(),))
        );
        assert!(
            sink.events
                .contains(&Event::Set(Name::CacheControl, "no-store".into(),))
        );
        assert!(
            sink.events
                .contains(&Event::Set(Name::XRobotsTag, "noindex, noarchive".into(),))
        );
        assert_eq!(
            sink.events.last(),
            Some(&Event::End(Some(
                br#"{"error":"authentication_failed","schemaVersion":1,"serverPolicyGeneration":null}"#
                    .to_vec(),
            )))
        );
    }
}

struct NeverDecoded;

impl NativeDecodedCandidate for NeverDecoded {
    /// Malformed fixtures never produce a decoded semantic view.
    fn as_value(&self) -> NativeCandidateValue<'_> {
        panic!("malformed fixture exposed decoded value")
    }
}

struct MalformedDecoder;

impl NativeCandidateDecoder for MalformedDecoder {
    type Decoded<'body>
        = NeverDecoded
    where
        Self: 'body;

    /// Reject the exact complete malformed representation before access effects.
    fn decode<'body>(
        &'body mut self,
        input: NativeCandidateJsonInput<'body>,
    ) -> Result<Self::Decoded<'body>, NativeCandidateDecodeFailure> {
        assert_eq!(input.bytes, b"{");
        assert_eq!(input.charset, "utf-8");
        Err(NativeCandidateDecodeFailure::MalformedPayload)
    }
}

struct EmptyCandidateDecoded;

impl NativeDecodedCandidate for EmptyCandidateDecoded {
    /// Expose only the empty object produced from the UTF-16 fixture.
    fn as_value(&self) -> NativeCandidateValue<'_> {
        NativeCandidateValue::Object(&[])
    }
}

#[derive(Clone, Copy)]
enum WireDecode {
    Never,
    EmptyObject,
    Malformed,
}

struct WireDecoder {
    expected_bytes: &'static [u8],
    expected_charset: &'static str,
    outcome: WireDecode,
    calls: usize,
}

impl NativeCandidateDecoder for WireDecoder {
    type Decoded<'body>
        = EmptyCandidateDecoded
    where
        Self: 'body;

    /// Decode only the exact raw bytes and selected charset for one oracle row.
    fn decode<'body>(
        &'body mut self,
        input: NativeCandidateJsonInput<'body>,
    ) -> Result<Self::Decoded<'body>, NativeCandidateDecodeFailure> {
        self.calls += 1;
        assert_eq!(input.bytes, self.expected_bytes);
        assert!(input.charset.eq_ignore_ascii_case(self.expected_charset));
        match self.outcome {
            WireDecode::Never => panic!("default empty UTF-8 invoked the decoder"),
            WireDecode::EmptyObject => Ok(EmptyCandidateDecoded),
            WireDecode::Malformed => Err(NativeCandidateDecodeFailure::MalformedPayload),
        }
    }
}

/// Write one pre-access candidate result through the real native terminal.
fn write_candidate_wire(
    body: BoundNativeCandidateBody<'static>,
    decoder: &mut WireDecoder,
) -> Sink {
    let mut effects = DeniedEffects::default();
    let mut sink = Sink::default();
    assert!(matches!(
        settle(run_native_candidate_terminal(
            body,
            BodyOutputReadiness::Drained.drained().unwrap(),
            decoder,
            &mut effects,
            &mut sink,
        ))
        .unwrap(),
        NativeCandidateTerminalOutput::Written
    ));
    assert!(effects.trace.is_empty());
    sink
}

struct CandidateOutput;

impl NativeCandidateHandlerResponse for CandidateOutput {
    /// Pre-access candidate failures never expose service output.
    fn as_response_value(&self) -> NativeResponseValue<'_> {
        panic!("invalid candidate exposed output")
    }
}

impl NativeCandidateEffects for DeniedEffects {
    type Output = CandidateOutput;

    /// Pre-access candidate failures cannot reach their handler.
    fn handle_candidate(
        &mut self,
        _: AuthorizedNativeAccess,
        _: crate::http::native_candidate_semantics::NativeCheckinCandidate<'_>,
    ) -> impl Future<Output = Result<Self::Output, NativeCandidateHandlerFailure>> + Send {
        self.trace.push("candidate");
        ready(Err(NativeCandidateHandlerFailure::Unavailable))
    }
}

/// The candidate endpoint consumes one accepted body and stops before every access effect.
#[test]
fn selected_candidate_dispatches_and_writes_before_access() {
    let body = native_candidate(b"{");
    assert_eq!(body.ingress().request().method, "POST");
    assert_eq!(body.ingress().request().target, CANDIDATE_PATH);
    assert_eq!(body.intake().ip(), IpPartition::V4(Ipv4Addr::LOCALHOST));
    assert_eq!(body.intake().trusted_origin(), Some("https://ferry.fyi"));
    assert_eq!(body.intake().freshness().cache_control, Some("no-cache"));
    assert_eq!(body.bytes(), b"{");
    let mut effects = DeniedEffects::default();
    let mut sink = Sink::default();
    assert!(matches!(
        settle(run_native_candidate_terminal(
            body,
            BodyOutputReadiness::Drained.drained().unwrap(),
            &mut MalformedDecoder,
            &mut effects,
            &mut sink,
        ))
        .unwrap(),
        NativeCandidateTerminalOutput::Written
    ));
    assert!(effects.trace.is_empty());
    assert_eq!(sink.events.first(), Some(&Event::Status(400)));
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(
            br#"{"credited":false,"disposition":"final","outcome":"malformed_payload","schemaVersion":1,"serverPolicyGeneration":null}"#
                .to_vec(),
        )))
    );
}

/// Native candidate body outcomes match the installed strict JSON sender.
#[test]
fn native_candidate_body_wire_matches_installed_node() {
    let mut zero = head(0);
    zero.body.has_body = true;
    let mut decoder = WireDecoder {
        expected_bytes: b"",
        expected_charset: "utf-8",
        outcome: WireDecode::Never,
        calls: 0,
    };
    let sink = write_candidate_wire(native_candidate_with_head(zero, b""), &mut decoder);
    assert_eq!(decoder.calls, 0);
    assert_native_body_wire_row("declared-zero-json", &sink);

    let mut absent = head(0);
    absent.body.application_json = false;
    let NativeTerminalPreparation::Refused(refusal) = prepare_native_terminal::<NoCodec>(
        intake_with_head("POST", CANDIDATE_PATH, true, absent),
        |_| panic!("absent media constructed codec"),
    ) else {
        panic!("absent media did not select a native guard")
    };
    let mut sink = Sink::default();
    assert!(matches!(
        refusal
            .settle(BodyOutputReadiness::WritableBeforeDrain, &mut sink)
            .unwrap(),
        BodyErrorOutput::Written
    ));
    assert_native_body_wire_row("absent-media-body", &sink);

    let mut charset = head(2);
    charset.body.charset = Some("us-ascii");
    let NativeTerminalPreparation::Refused(refusal) = prepare_native_terminal::<NoCodec>(
        intake_with_head("POST", CANDIDATE_PATH, true, charset),
        |_| panic!("unsupported charset constructed codec"),
    ) else {
        panic!("unsupported charset did not select parser refusal")
    };
    let mut sink = Sink::default();
    assert!(matches!(
        refusal
            .settle(BodyOutputReadiness::Drained, &mut sink)
            .unwrap(),
        BodyErrorOutput::Written
    ));
    assert_native_body_wire_row("unsupported-charset", &sink);

    const UTF16_EMPTY: &[u8] = b"{\0}\0";
    let mut utf16 = head(UTF16_EMPTY.len());
    utf16.body.charset = Some("utf-16le");
    let mut decoder = WireDecoder {
        expected_bytes: UTF16_EMPTY,
        expected_charset: "utf-16le",
        outcome: WireDecode::EmptyObject,
        calls: 0,
    };
    let sink = write_candidate_wire(native_candidate_with_head(utf16, UTF16_EMPTY), &mut decoder);
    assert_eq!(decoder.calls, 1);
    assert_native_body_wire_row("utf16le-empty-object", &sink);

    const MALFORMED: &[u8] = br#"{"incomplete":"#;
    let mut decoder = WireDecoder {
        expected_bytes: MALFORMED,
        expected_charset: "utf-8",
        outcome: WireDecode::Malformed,
        calls: 0,
    };
    let sink = write_candidate_wire(native_candidate(MALFORMED), &mut decoder);
    assert_eq!(decoder.calls, 1);
    assert_native_body_wire_row("malformed-strict-json", &sink);

    let mut chunked = head(0);
    chunked.body.has_body = true;
    chunked.body.declared = DeclaredLength::Absent;
    let NativeTerminalPreparation::Candidate(reader) = prepare_native_terminal::<NoCodec>(
        intake_with_head("POST", CANDIDATE_PATH, true, chunked),
        |_| panic!("chunked identity constructed codec"),
    ) else {
        panic!("chunked candidate did not select its reader")
    };
    let bytes = vec![b' '; 4_097];
    let rejection = match reader.frame(RequestBodyFrame::Data(&bytes)) {
        Err(rejection) => rejection,
        Ok(_) => panic!("chunked overflow retained a live reader"),
    };
    let NativeCandidateRejection::Refused(refusal) = rejection else {
        panic!("chunked overflow did not select parser refusal")
    };
    let mut sink = Sink::default();
    assert!(matches!(
        refusal
            .settle(BodyOutputReadiness::Drained, &mut sink)
            .unwrap(),
        BodyErrorOutput::Written
    ));
    assert_native_body_wire_row("chunked-over-limit", &sink);

    let NativeTerminalPreparation::Refused(refusal) =
        prepare_native_terminal::<NoCodec>(intake("POST", CANDIDATE_PATH, true, 4_097), |_| {
            panic!("declared overflow constructed codec")
        })
    else {
        panic!("declared overflow did not select native guard")
    };
    let mut sink = Sink::default();
    assert!(matches!(
        refusal
            .settle(BodyOutputReadiness::WritableBeforeDrain, &mut sink)
            .unwrap(),
        BodyErrorOutput::Written
    ));
    assert_native_body_wire_row("declared-over-limit", &sink);
}

/// An interrupted selected reader retains the same intake without creating a response owner.
#[test]
fn candidate_read_failure_retains_bound_intake_metadata() {
    let prepared =
        prepare_native_terminal::<NoCodec>(intake("POST", CANDIDATE_PATH, true, 2), |_| {
            panic!("identity route constructed codec")
        });
    let NativeTerminalPreparation::Candidate(reader) = prepared else {
        panic!("candidate fixture did not produce its reader")
    };
    let failure = reader.interrupted();
    assert_eq!(failure.ingress().request().target, CANDIDATE_PATH);
    assert_eq!(failure.intake().ip(), IpPartition::V4(Ipv4Addr::LOCALHOST));
    assert_eq!(failure.intake().authorization(), None);
    assert_eq!(
        failure.intake().head().body.declared,
        DeclaredLength::Decimal(2)
    );
}

/// A streamed native overflow owns a parser response only after input drain.
#[test]
fn streamed_candidate_overflow_waits_for_drain_before_refusal() {
    let mut streamed = head(0);
    streamed.body.has_body = true;
    streamed.body.declared = DeclaredLength::Absent;
    let prepared = prepare_native_terminal::<NoCodec>(
        intake_with_head("POST", CANDIDATE_PATH, true, streamed),
        |_| panic!("identity overflow constructed codec"),
    );
    let NativeTerminalPreparation::Candidate(reader) = prepared else {
        panic!("chunked candidate did not produce its reader")
    };
    let bytes = vec![b' '; 4_097];
    let rejection = match reader.frame(RequestBodyFrame::Data(&bytes)) {
        Err(rejection) => rejection,
        Ok(_) => panic!("native budget overflow retained a live reader"),
    };
    let NativeCandidateRejection::Refused(refusal) = rejection else {
        panic!("native budget overflow escaped parser ownership")
    };
    let mut sink = Sink::default();
    let BodyErrorOutput::AwaitDrain(refusal) = refusal
        .settle(BodyOutputReadiness::WritableBeforeDrain, &mut sink)
        .unwrap()
    else {
        panic!("streaming parser refusal wrote before drain")
    };
    assert!(sink.events.is_empty());
    assert!(matches!(
        refusal
            .settle(BodyOutputReadiness::Drained, &mut sink)
            .unwrap(),
        BodyErrorOutput::Written
    ));
    assert_eq!(sink.events.first(), Some(&Event::Status(413)));
}

/// Candidate metadata guards write early while charset parsing waits for drain.
#[test]
fn candidate_guard_writes_early_while_charset_refusal_waits_for_drain() {
    let prepared =
        prepare_native_terminal::<NoCodec>(intake("POST", CANDIDATE_PATH, true, 4_097), |_| {
            panic!("declared guard constructed codec")
        });
    let NativeTerminalPreparation::Refused(guard) = prepared else {
        panic!("oversized declaration did not select the native guard")
    };
    let mut guard_sink = Sink::default();
    assert!(matches!(
        guard
            .settle(BodyOutputReadiness::WritableBeforeDrain, &mut guard_sink)
            .unwrap(),
        BodyErrorOutput::Written
    ));
    assert_eq!(guard_sink.events.first(), Some(&Event::Status(413)));

    let mut charset = head(1);
    charset.body.charset = Some("iso-8859-1");
    let prepared = prepare_native_terminal::<NoCodec>(
        intake_with_head("POST", CANDIDATE_PATH, true, charset),
        |_| panic!("charset refusal constructed codec"),
    );
    let NativeTerminalPreparation::Refused(parser) = prepared else {
        panic!("unsupported charset did not retain parser refusal")
    };
    let mut parser_sink = Sink::default();
    let BodyErrorOutput::AwaitDrain(parser) = parser
        .settle(BodyOutputReadiness::WritableBeforeDrain, &mut parser_sink)
        .unwrap()
    else {
        panic!("charset parser refusal wrote before drain")
    };
    assert!(parser_sink.events.is_empty());
    assert!(matches!(
        parser
            .settle(BodyOutputReadiness::Drained, &mut parser_sink)
            .unwrap(),
        BodyErrorOutput::Written
    ));
    assert_eq!(parser_sink.events.first(), Some(&Event::Status(503)));
}

/// An ordinary reader remains paired with its own ingress and cannot become selected native input.
#[test]
fn mismatched_custody_stays_in_the_linear_handoff() {
    let prepared =
        prepare_native_terminal::<NoCodec>(intake("POST", "/api/ads/exposure", true, 2), |_| {
            panic!("ordinary identity body constructed codec")
        });
    let NativeTerminalPreparation::Handoff(handoff) = prepared else {
        panic!("ordinary ingress entered the native terminal")
    };
    assert_eq!(handoff.ingress().request().target, "/api/ads/exposure");
    let (original, preparation) = handoff.into_parts();
    assert_eq!(original.ip(), IpPartition::V4(Ipv4Addr::LOCALHOST));
    assert_eq!(original.authorization(), None);
    assert_eq!(original.trusted_origin(), Some("https://ferry.fyi"));
    assert_eq!(original.head().body.declared, DeclaredLength::Decimal(2));
    assert_eq!(original.freshness().cache_control, Some("no-cache"));
    let RequestBodyPreparation::Read(mut reader) = preparation else {
        panic!("ordinary fixture did not retain its reader")
    };
    reader.frame(RequestBodyFrame::Data(b"{}")).unwrap();
    let body = reader.end().unwrap();
    assert_eq!(original.ingress().request().target, "/api/ads/exposure");
    assert_eq!(body.accepted().profile, BodyProfile::AdsJson);
    assert_eq!(body.accepted().parser_owner, BodyParserOwner::Global);
    assert_eq!(
        body.accepted().error_boundary,
        BodyErrorBoundary::OrdinaryApi
    );
    assert_eq!(body.bytes(), b"{}");
}

/// Guard refusal writes directly and exposes no route-effect parameter or later handoff.
#[test]
fn gate_refusal_finishes_without_any_effect() {
    let prepared =
        prepare_native_terminal::<NoCodec>(intake("POST", CANDIDATE_PATH, false, 1), |_| {
            panic!("guard refusal constructed codec")
        });
    let NativeTerminalPreparation::Refused(refusal) = prepared else {
        panic!("insecure candidate did not stop at the gate")
    };
    assert_eq!(refusal.ingress().request().method, "POST");
    assert_eq!(refusal.intake().trusted_origin(), Some("https://ferry.fyi"));
    let effects = DeniedEffects::default();
    let mut sink = Sink::default();
    assert!(matches!(
        refusal
            .settle(BodyOutputReadiness::WritableBeforeDrain, &mut sink)
            .unwrap(),
        BodyErrorOutput::Written
    ));
    assert!(effects.trace.is_empty());
    assert_eq!(sink.events.first(), Some(&Event::Status(403)));
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(
            br#"{"credited":false,"disposition":"final","outcome":"authentication_failed","schemaVersion":1,"serverPolicyGeneration":null}"#
                .to_vec(),
        )))
    );
}

/// Pending or unavailable body-free output performs no access effect.
#[test]
fn body_free_pending_or_unowned_skips_all_effects() {
    // each readiness decision consumes its own sealed body-free permit
    for readiness in [
        BodyOutputReadiness::DrainRequired,
        BodyOutputReadiness::TransportUnowned,
    ] {
        let selected = body_free_selected("GET", "/api/leaderboards/native/status");
        let (mut config, mut status, mut revoke): (DeniedEffects, DeniedEffects, DeniedEffects) =
            Default::default();
        let mut sink = Sink::default();
        let output = settle(run_native_body_free_terminal(
            selected,
            readiness,
            &NoConfigPorts,
            NativeBodyFreeEffects {
                config: &mut config,
                status: &mut status,
                revoke: &mut revoke,
            },
            &mut sink,
        ))
        .unwrap();
        // retain custody only while the transport can still become writable
        match readiness {
            BodyOutputReadiness::DrainRequired => {
                assert!(matches!(output, BodyErrorOutput::AwaitDrain(_)))
            }
            BodyOutputReadiness::TransportUnowned => {
                assert!(matches!(output, BodyErrorOutput::TransportUnowned))
            }
            BodyOutputReadiness::Drained | BodyOutputReadiness::WritableBeforeDrain => {
                unreachable!("fixture contains only non-writable states")
            }
        }
        assert!(config.trace.is_empty());
        assert!(status.trace.is_empty());
        assert!(revoke.trace.is_empty());
        assert!(sink.events.is_empty());
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct OutputFailed;

#[derive(Default)]
struct FailingSink;

impl BufferedResponseSink for FailingSink {
    type Error = OutputFailed;

    /// Fail before a selected report installs response metadata.
    fn status(&mut self, _: u16) -> Result<(), Self::Error> {
        Err(OutputFailed)
    }

    /// No header follows the failed status selection.
    fn set(&mut self, _: Name, _: BufferedHeaderValue<'_>) -> Result<(), Self::Error> {
        panic!("header after failed status")
    }

    /// No rate header follows the failed status selection.
    fn append(&mut self, _: Name, _: BufferedHeaderValue<'_>) -> Result<(), Self::Error> {
        panic!("append after failed status")
    }

    /// Native output has no vary field.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        panic!("vary after failed status")
    }

    /// No removal follows the failed status selection.
    fn remove(&mut self, _: Name) -> Result<(), Self::Error> {
        panic!("remove after failed status")
    }

    /// No body follows the failed status selection.
    fn end(&mut self, _: Option<&[u8]>) -> Result<(), Self::Error> {
        panic!("body after failed status")
    }
}

/// Selected report output failures remain terminal and explicitly typed.
#[test]
fn body_free_terminal_surfaces_output_failure() {
    let selected = body_free_selected("GET", "/api/leaderboards/native/status");
    let (mut config, mut status, mut revoke): (DeniedEffects, DeniedEffects, DeniedEffects) =
        Default::default();
    let mut sink = FailingSink;
    assert!(matches!(
        settle(run_native_body_free_terminal(
            selected,
            BodyOutputReadiness::WritableBeforeDrain,
            &NoConfigPorts,
            NativeBodyFreeEffects {
                config: &mut config,
                status: &mut status,
                revoke: &mut revoke,
            },
            &mut sink,
        )),
        Err(NativeTerminalApplicationError::Output(
            NativeReportOutputError::Sink(OutputFailed),
        ))
    ));
    assert_eq!(status.trace, ["ip-burst", "ip-daily"]);
    assert!(config.trace.is_empty());
    assert!(revoke.trace.is_empty());
}
