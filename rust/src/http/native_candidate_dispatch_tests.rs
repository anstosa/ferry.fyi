//! Join the real guarded ingress and semantic parser to the native access ports.

use super::super::super::{
    body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
    body_policy::{
        BodyMeta, ContentCoding, DeclaredLength, native_checkin_policy::AutomaticCheckinNativeScope,
    },
    early_policy::PeerTransport,
    framed_request_body::{BodyOutputReadiness, DrainedBodyOutput, RequestBodyFrame},
    ingress_dispatch::{IngressRequest, dispatch_bound},
    ingress_request_body::{RequestBodyPreparation, prepare_request_body},
    native_candidate_response::{NativeResponseField, NativeResponseString},
    native_candidate_semantics::{NativeCandidateField, NativeCandidateString},
    native_ingress_gate::{NativeIngressHead, NativeIngressPolicy},
    rate_limit::{LimitHit, NativeLimit},
};
use super::super::{
    NativeAccessCode, NativeAuthenticationContext, NativeAuthenticationResult, NativePlatform,
    NativeRateKey, NativeRateObservation,
};
use super::*;
use crate::native_candidate_receipt_service::{
    CommittedNativeCandidateReceiptResponse, tests as receipt_fixture,
};
use std::{
    cell::{Cell, RefCell},
    future::ready,
    pin::pin,
    task::{Context, Poll, Waker},
};

const VALID: &[u8] = br#"{"kind":"terminal","schemaVersion":1,"candidateId":"abcdefghijklmnopqrstuA","capturedAtMs":1,"latitudeE7":2,"longitudeE7":3,"accuracyMillimeters":4,"configGeneration":5,"terminalId":"5"}"#;
const BEARER: &str = "Bearer abcdefghijklmnopqrstuvwxyzabcdefghijklmnopq";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Identity handling must never instantiate this codec.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity only")
    }
    /// Identity handling must never finalize this codec.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity only")
    }
}

/// Produce only full representations through the actual admitted reader.
fn complete_body(path: &str, bytes: &[u8]) -> AcceptedBodyRepresentation {
    let selected = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method: "POST",
        target: path,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let RequestBodyPreparation::Read(mut reader) = prepare_request_body::<NoCodec>(
        &selected,
        NativeIngressHead {
            browser_origin: None,
            content_encoding: None,
            body: BodyMeta {
                has_body: true,
                application_json: true,
                charset: None,
                declared: DeclaredLength::Decimal(bytes.len() as u64),
                coding: ContentCoding::Identity,
            },
        },
        NativeIngressPolicy {
            enforce_https: true,
            enforce_origin: true,
            normalized_origin: Some("https://ferry.fyi"),
        },
        |_| panic!("codec on identity route"),
    ) else {
        panic!("fixture body should be admitted");
    };
    reader.frame(RequestBodyFrame::Data(bytes)).unwrap();
    reader.end().unwrap()
}

struct DecodedFixture {
    fields: [NativeCandidateField<'static>; 9],
}

impl NativeDecodedCandidate for DecodedFixture {
    /// Borrow the exact synthetic JSON object's fields without cloning strings.
    fn as_value(&self) -> NativeCandidateValue<'_> {
        NativeCandidateValue::Object(&self.fields)
    }
}

struct FixtureDecoder<'a>(&'a RefCell<Vec<&'static str>>);

impl NativeCandidateDecoder for FixtureDecoder<'_> {
    type Decoded<'body>
        = DecodedFixture
    where
        Self: 'body;

    /// Spy on the exact complete body and project only the closed fixture inputs.
    fn decode<'body>(
        &'body mut self,
        input: NativeCandidateJsonInput<'body>,
    ) -> Result<Self::Decoded<'body>, NativeCandidateDecodeFailure> {
        assert_eq!(input.charset, "utf-8");
        let body = input.bytes;
        self.0.borrow_mut().push("json");
        // a syntax failure returns before any semantic or access step
        if body == b"{" {
            return Err(NativeCandidateDecodeFailure::MalformedPayload);
        }
        assert!(body == VALID || body == b"{}");
        let text = |text| NativeCandidateValue::String(NativeCandidateString::Utf8(text));
        let fields = [
            ("kind", text("terminal")),
            (
                "schemaVersion",
                NativeCandidateValue::Number(if body == VALID { 1.0 } else { 0.0 }),
            ),
            ("candidateId", text("abcdefghijklmnopqrstuA")),
            ("capturedAtMs", NativeCandidateValue::Number(1.0)),
            ("latitudeE7", NativeCandidateValue::Number(2.0)),
            ("longitudeE7", NativeCandidateValue::Number(3.0)),
            ("accuracyMillimeters", NativeCandidateValue::Number(4.0)),
            ("configGeneration", NativeCandidateValue::Number(5.0)),
            ("terminalId", text("5")),
        ]
        .map(|(key, value)| NativeCandidateField { key, value });
        Ok(DecodedFixture { fields })
    }
}

struct EmptyDecoded;

impl NativeDecodedCandidate for EmptyDecoded {
    /// Expose the decoded empty object used by Express for empty JSON text.
    fn as_value(&self) -> NativeCandidateValue<'_> {
        NativeCandidateValue::Object(&[])
    }
}

struct CharsetDecoder<'a> {
    trace: &'a RefCell<Vec<&'static str>>,
    bytes: &'static [u8],
    charset: &'static str,
    unavailable: bool,
}

impl NativeCandidateDecoder for CharsetDecoder<'_> {
    type Decoded<'body>
        = EmptyDecoded
    where
        Self: 'body;

    /// Confirm that selected charset metadata remains attached to exact raw bytes.
    fn decode<'body>(
        &'body mut self,
        input: NativeCandidateJsonInput<'body>,
    ) -> Result<Self::Decoded<'body>, NativeCandidateDecodeFailure> {
        self.trace.borrow_mut().push("json");
        assert_eq!(input.bytes, self.bytes);
        assert!(input.charset.eq_ignore_ascii_case(self.charset));
        if self.unavailable {
            return Err(NativeCandidateDecodeFailure::Unavailable);
        }
        Ok(EmptyDecoded)
    }
}

/// Produce the transport proof required by low-level candidate dispatch.
fn drained() -> DrainedBodyOutput {
    BodyOutputReadiness::Drained
        .drained()
        .expect("fixture output is drained")
}

struct FixtureEffects<'a> {
    trace: &'a RefCell<Vec<&'static str>>,
    handler_calls: &'a Cell<u64>,
    block: bool,
    response: HandlerFixture,
}

#[derive(Clone, Copy)]
enum HandlerFixture {
    Credited,
    Final,
    Malformed,
    NullGeneration,
    Unavailable,
    MalformedEffect,
    OversizeEffect,
}

struct ResponseFixture {
    fields: [NativeResponseField<'static>; 5],
}

impl NativeCandidateHandlerResponse for ResponseFixture {
    /// Borrow the synthetic handler output until dispatch finishes validation.
    fn as_response_value(&self) -> NativeResponseValue<'_> {
        NativeResponseValue::Object(&self.fields)
    }
}

impl NativeAccessEffects for FixtureEffects<'_> {
    /// Track only reached stages; a blocked IP request cannot verify credentials.
    fn take_slot(&mut self, stage: NativeLimit, _: NativeRateKey<'_>) -> NativeRateObservation {
        let step = match stage {
            NativeLimit::IpBurst => "ip-burst",
            NativeLimit::IpDaily => "ip-daily",
            NativeLimit::EnrollmentBurst => "enrollment-burst",
            NativeLimit::EnrollmentDaily => "enrollment-daily",
        };
        self.trace.borrow_mut().push(step);
        NativeRateObservation {
            hit: LimitHit {
                limit: 1,
                used: 1 + u64::from(self.block),
                reset_at_ms: 10_000,
            },
            now_ms: 0,
            effective_window_ms: 10_000,
            key_digest_prefix: [0; 6],
        }
    }

    /// Verify only the actual generated candidate scope using inert data.
    fn authenticate(
        &mut self,
        scope: AutomaticCheckinNativeScope,
        _: &str,
    ) -> impl Future<Output = NativeAuthenticationResult> + Send {
        assert_eq!(scope, AutomaticCheckinNativeScope::CandidatesWrite);
        self.trace.borrow_mut().push("verify");
        ready(NativeAuthenticationResult::Authenticated(
            NativeAuthenticationContext {
                enrollment_id: "enrollment".into(),
                limiter_digest: "a".repeat(64),
                platform: Some(NativePlatform::Android),
                scopes: vec![scope],
                server_policy_generation: Some(7.0),
                subject: "subject".into(),
            },
        ))
    }
}

impl NativeCandidateEffects for FixtureEffects<'_> {
    type Output = ResponseFixture;

    /// Check that the exact same parsed candidate reaches the authorized handler.
    fn handle_candidate(
        &mut self,
        authorization: AuthorizedNativeAccess,
        candidate: NativeCheckinCandidate<'_>,
    ) -> impl Future<Output = Result<Self::Output, NativeCandidateHandlerFailure>> + Send {
        let NativeCheckinCandidate::Terminal {
            base,
            config_generation,
            terminal_id,
        } = candidate
        else {
            panic!("terminal candidate expected");
        };
        assert_eq!(
            (base.captured_at_ms, config_generation, terminal_id.as_ref()),
            (1.0, 5.0, "5")
        );
        assert_eq!(authorization.operation(), NativeAccessOperation::Candidate);
        assert_eq!(authorization.generation(), 7);
        // consume the context so dispatch must have retained its verified generation
        let context = authorization.into_context();
        assert_eq!(context.server_policy_generation, Some(7.0));
        self.handler_calls.set(self.handler_calls.get() + 1);
        self.trace.borrow_mut().push("handle");
        // service failures expose no raw error or response shape
        match self.response {
            HandlerFixture::Unavailable => {
                return ready(Err(NativeCandidateHandlerFailure::Unavailable));
            }
            HandlerFixture::MalformedEffect => {
                return ready(Err(NativeCandidateHandlerFailure::MalformedPayload));
            }
            HandlerFixture::OversizeEffect => {
                return ready(Err(NativeCandidateHandlerFailure::PayloadTooLarge));
            }
            _ => {}
        }
        let (credited, disposition, outcome, schema_version, generation) = match self.response {
            HandlerFixture::Credited => (true, "final", "credited", 1.0, Some(9.0)),
            HandlerFixture::Final => (false, "final", "outside_terminal", 1.0, Some(9.0)),
            HandlerFixture::Malformed => (false, "final", "outside_terminal", 2.0, Some(99.0)),
            HandlerFixture::NullGeneration => (false, "final", "authentication_failed", 1.0, None),
            HandlerFixture::Unavailable
            | HandlerFixture::MalformedEffect
            | HandlerFixture::OversizeEffect => unreachable!("returned before response projection"),
        };
        let text = |value| NativeResponseValue::String(NativeResponseString::Utf8(value));
        ready(Ok(ResponseFixture {
            fields: [
                NativeResponseField {
                    key: "credited",
                    value: NativeResponseValue::Boolean(credited),
                },
                NativeResponseField {
                    key: "disposition",
                    value: text(disposition),
                },
                NativeResponseField {
                    key: "outcome",
                    value: text(outcome),
                },
                NativeResponseField {
                    key: "schemaVersion",
                    value: NativeResponseValue::Number(schema_version),
                },
                NativeResponseField {
                    key: "serverPolicyGeneration",
                    value: generation
                        .map_or(NativeResponseValue::Null, NativeResponseValue::Number),
                },
            ],
        }))
    }
}

/// Run completely in-memory effects with an immediately ready fixture future.
fn dispatch(
    path: &str,
    body: &[u8],
    trace: &RefCell<Vec<&'static str>>,
    block: bool,
    response: HandlerFixture,
) -> NativeCandidateDispatch {
    let handler_calls = Cell::new(0);
    dispatch_with_handler_counter(path, body, trace, block, response, &handler_calls)
}

/// Run one fixture while exposing the handler invocation count to its caller.
fn dispatch_with_handler_counter(
    path: &str,
    body: &[u8],
    trace: &RefCell<Vec<&'static str>>,
    block: bool,
    response: HandlerFixture,
    handler_calls: &Cell<u64>,
) -> NativeCandidateDispatch {
    let mut decoder = FixtureDecoder(trace);
    let mut effects = FixtureEffects {
        trace,
        handler_calls,
        block,
        response,
    };
    let ip = IpPartition::from_trusted_text("192.0.2.21").unwrap();
    let mut future = pin!(dispatch_native_candidate(
        drained(),
        complete_body(path, body),
        None,
        ip,
        Some(BEARER),
        &mut decoder,
        &mut effects
    ));
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("fixture must complete without a scheduler"),
    }
}

/// Consume one canonically selected fixture result for focused assertions.
fn selected_outcome(dispatch: NativeCandidateDispatch) -> NativeCandidateDispatchOutcome {
    let outcome = dispatch.into_outcome();
    let dispatch = NativeCandidateDispatch::test_report(outcome);
    let outcome = dispatch.into_outcome();
    // selected assertions cannot silently accept restored foreign custody
    if matches!(outcome, NativeCandidateDispatchOutcome::UnownedBody(_)) {
        panic!("selected candidate outcome expected");
    }
    outcome
}

const NATIVE: &str = "/api/leaderboards/native/candidates";

struct GuardedReceiptFixture<'a> {
    access: FixtureEffects<'a>,
    unknown_commit: bool,
}

impl NativeAccessEffects for GuardedReceiptFixture<'_> {
    /// Reuse the actual ordered ingress limiter fixture.
    fn take_slot(&mut self, stage: NativeLimit, key: NativeRateKey<'_>) -> NativeRateObservation {
        self.access.take_slot(stage, key)
    }

    /// Supply the addressed synthetic receipt identity only for the exact scope.
    fn authenticate(
        &mut self,
        scope: AutomaticCheckinNativeScope,
        _: &str,
    ) -> impl Future<Output = NativeAuthenticationResult> + Send {
        assert_eq!(scope, AutomaticCheckinNativeScope::CandidatesWrite);
        self.access.trace.borrow_mut().push("verify");
        ready(NativeAuthenticationResult::Authenticated(
            NativeAuthenticationContext {
                enrollment_id: receipt_fixture::ID.into(),
                subject: receipt_fixture::SUBJECT.into(),
                limiter_digest: "a".repeat(64),
                platform: Some(NativePlatform::Android),
                scopes: vec![scope],
                server_policy_generation: Some(7.0),
            },
        ))
    }
}

impl NativeCandidateEffects for GuardedReceiptFixture<'_> {
    type Output = CommittedNativeCandidateReceiptResponse;

    /// Hand only the admitted semantic input and scoped capability to the real receipt service.
    fn handle_candidate(
        &mut self,
        authorization: AuthorizedNativeAccess,
        candidate: NativeCheckinCandidate<'_>,
    ) -> impl Future<Output = Result<Self::Output, NativeCandidateHandlerFailure>> + Send {
        ready(
            receipt_fixture::run_guarded_candidate_fixture(
                authorization,
                &candidate,
                self.unknown_commit,
                self.access.trace,
            )
            .map_err(|_| NativeCandidateHandlerFailure::Unavailable),
        )
    }
}

/// Exercise guard, crypto binding, scoped SQL intent and HTTP response through one actual path.
#[test]
fn guarded_candidate_receipt_only_exposes_committed_outcomes() {
    // a lost COMMIT cannot expose the transaction's provisional generation
    for (unknown_commit, status, generation) in [(false, 201, 17.0), (true, 503, 7.0)] {
        let trace = RefCell::new(vec![]);
        let calls = Cell::new(0);
        let mut decoder = FixtureDecoder(&trace);
        let mut effects = GuardedReceiptFixture {
            access: FixtureEffects {
                trace: &trace,
                handler_calls: &calls,
                block: false,
                response: HandlerFixture::Credited,
            },
            unknown_commit,
        };
        let mut future = pin!(dispatch_native_candidate(
            drained(),
            complete_body(NATIVE, VALID),
            None,
            IpPartition::from_trusted_text("192.0.2.21").unwrap(),
            Some(BEARER),
            &mut decoder,
            &mut effects,
        ));
        let Poll::Ready(dispatch) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        else {
            panic!("the real guarded receipt must complete in the isolated fixture")
        };
        let NativeCandidateDispatchOutcome::Handled {
            response,
            rate_headers,
        } = selected_outcome(dispatch)
        else {
            panic!("the real guarded receipt must select a handled response")
        };
        assert_eq!(response.status, status);
        assert_eq!(response.body.server_policy_generation, Some(generation));
        assert_eq!(response.body.credited, !unknown_commit);
        assert_eq!(rate_headers.iter().flatten().count(), 4);
        let trace = trace.borrow();
        assert_eq!(
            &trace[..9],
            &[
                "json",
                "ip-burst",
                "ip-daily",
                "verify",
                "enrollment-burst",
                "enrollment-daily",
                "candidate-key",
                "payload-digest",
                "begin",
            ]
        );
        assert_eq!(trace.iter().filter(|&&step| step == "persist").count(), 1);
        assert!(trace.windows(6).any(|steps| steps
            == [
                "proof",
                "history",
                "crossings",
                "checkin",
                "entry",
                "persist"
            ]));
        let last = match unknown_commit {
            true => "discard-commit",
            false => "commit",
        };
        assert_eq!(trace.last(), Some(&last));
    }
}

/// Refuse foreign custody without touching any effect, including decoding.
#[test]
fn ordinary_body_cannot_enter_native_dispatch() {
    let trace = RefCell::new(vec![]);
    let handler_calls = Cell::new(0);
    let mut decoder = FixtureDecoder(&trace);
    let mut effects = FixtureEffects {
        trace: &trace,
        handler_calls: &handler_calls,
        block: false,
        response: HandlerFixture::Credited,
    };
    let body = complete_body("/api/user", VALID);
    let accepted = body.accepted();
    let bytes = body.bytes().as_ptr();
    let mut future = pin!(dispatch_native_candidate(
        drained(),
        body,
        None,
        IpPartition::from_trusted_text("192.0.2.21").unwrap(),
        Some(BEARER),
        &mut decoder,
        &mut effects,
    ));
    let Poll::Ready(dispatch) = future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("unowned fixture must complete without a scheduler")
    };
    let NativeCandidateDispatchOutcome::UnownedBody(body) = dispatch.into_outcome() else {
        panic!("ordinary body must retain unowned custody")
    };
    assert_eq!(body.accepted(), accepted);
    assert_eq!(body.bytes(), VALID);
    assert_eq!(body.bytes().as_ptr(), bytes);
    assert!(trace.borrow().is_empty());
    assert_eq!(handler_calls.get(), 0);
}

/// Scope-specific JSON and semantic failures remain before every limiter and verifier.
#[test]
fn malformed_and_invalid_candidates_stop_before_access() {
    for (body, status, outcome) in [
        (&b"{"[..], 400, AutomaticCheckinOutcome::MalformedPayload),
        (&b"{}"[..], 422, AutomaticCheckinOutcome::InvalidCandidate),
    ] {
        let trace = RefCell::new(vec![]);
        assert!(
            matches!(selected_outcome(dispatch(NATIVE, body, &trace, false, HandlerFixture::Credited)), NativeCandidateDispatchOutcome::InvalidBody(refusal)
            if refusal.status == status && refusal.code == NativeAccessCode::Candidate(outcome))
        );
        assert_eq!(*trace.borrow(), ["json"]);
    }
}

/// Empty UTF-8 bypasses JSON while other UTF labels stay decoder-owned.
#[test]
fn empty_utf8_short_circuits_while_utf_charsets_reach_decoder() {
    struct Case {
        bytes: &'static [u8],
        charset: Option<&'static str>,
        decoder_charset: &'static str,
        unavailable: bool,
        status: u16,
        outcome: AutomaticCheckinOutcome,
        trace: &'static [&'static str],
    }

    let cases = [
        Case {
            bytes: b"",
            charset: None,
            decoder_charset: "utf-8",
            unavailable: false,
            status: 422,
            outcome: AutomaticCheckinOutcome::InvalidCandidate,
            trace: &[],
        },
        Case {
            bytes: b"{\0}\0",
            charset: Some("UTF-16LE"),
            decoder_charset: "utf-16le",
            unavailable: false,
            status: 422,
            outcome: AutomaticCheckinOutcome::InvalidCandidate,
            trace: &["json"],
        },
        Case {
            bytes: b"{}",
            charset: Some("utf-32"),
            decoder_charset: "utf-32",
            unavailable: true,
            status: 503,
            outcome: AutomaticCheckinOutcome::TemporarilyUnavailable,
            trace: &["json"],
        },
    ];
    // isolate decoder and access observations for each charset branch
    for case in cases {
        let trace = RefCell::new(vec![]);
        let handler_calls = Cell::new(0);
        let mut decoder = CharsetDecoder {
            trace: &trace,
            bytes: case.bytes,
            charset: case.decoder_charset,
            unavailable: case.unavailable,
        };
        let mut effects = FixtureEffects {
            trace: &trace,
            handler_calls: &handler_calls,
            block: false,
            response: HandlerFixture::Credited,
        };
        let mut future = pin!(dispatch_native_candidate(
            drained(),
            complete_body(NATIVE, case.bytes),
            case.charset,
            IpPartition::from_trusted_text("192.0.2.21").unwrap(),
            Some(BEARER),
            &mut decoder,
            &mut effects,
        ));
        let Poll::Ready(dispatch) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        else {
            panic!("charset fixture must complete without a scheduler")
        };
        assert!(matches!(
            selected_outcome(dispatch),
            NativeCandidateDispatchOutcome::InvalidBody(refusal)
                if refusal.status == case.status
                    && refusal.code == NativeAccessCode::Candidate(case.outcome)
        ));
        assert_eq!(&*trace.borrow(), case.trace);
        assert_eq!(handler_calls.get(), 0);
    }
}

/// A valid candidate is still subject to all native access stages before handling.
#[test]
fn valid_native_candidate_enters_exact_access_order() {
    let trace = RefCell::new(vec![]);
    assert!(
        matches!(selected_outcome(dispatch(NATIVE, VALID, &trace, true, HandlerFixture::Credited)), NativeCandidateDispatchOutcome::AccessDenied { refusal, rate_headers }
        if refusal.status == 429 && rate_headers.iter().flatten().count() == 1)
    );
    assert_eq!(*trace.borrow(), ["json", "ip-burst"]);
    trace.borrow_mut().clear();
    assert!(
        matches!(selected_outcome(dispatch(NATIVE, VALID, &trace, false, HandlerFixture::Credited)), NativeCandidateDispatchOutcome::Handled { response, rate_headers }
        if response.status == 201
            && response.body.credited
            && response.body.server_policy_generation == Some(9.0)
            && rate_headers.iter().flatten().count() == 4)
    );
    assert_eq!(
        *trace.borrow(),
        [
            "json",
            "ip-burst",
            "ip-daily",
            "verify",
            "enrollment-burst",
            "enrollment-daily",
            "handle"
        ]
    );
}

/// Validate every handler result before selecting a public response status and body.
#[test]
fn handler_output_is_validated_before_dispatch_exposes_it() {
    let trace = RefCell::new(vec![]);
    let final_response = dispatch(NATIVE, VALID, &trace, false, HandlerFixture::Final);
    assert!(
        matches!(selected_outcome(final_response), NativeCandidateDispatchOutcome::Handled { response, .. }
        if response.status == 200
            && !response.body.credited
            && response.body.outcome == AutomaticCheckinOutcome::OutsideTerminal
            && response.body.server_policy_generation == Some(9.0))
    );
    trace.borrow_mut().clear();
    // malformed service output cannot expose its body or unverified generation
    let malformed = dispatch(NATIVE, VALID, &trace, false, HandlerFixture::Malformed);
    assert!(
        matches!(selected_outcome(malformed), NativeCandidateDispatchOutcome::Handled { response, .. }
        if response.status == 503
            && !response.body.credited
            && response.body.outcome == AutomaticCheckinOutcome::TemporarilyUnavailable
            && response.body.server_policy_generation == Some(7.0))
    );
    trace.borrow_mut().clear();
    // contract-valid pre-auth redaction is still invalid after authenticated handling
    let redacted = dispatch(NATIVE, VALID, &trace, false, HandlerFixture::NullGeneration);
    assert!(
        matches!(selected_outcome(redacted), NativeCandidateDispatchOutcome::Handled { response, .. }
        if response.status == 503
            && response.body.outcome == AutomaticCheckinOutcome::TemporarilyUnavailable
            && response.body.server_policy_generation == Some(7.0))
    );
}

/// Normalize one failed handler through the same authenticated 503 response boundary.
#[test]
fn handler_failure_retains_verified_generation_headers_and_single_invocation() {
    let trace = RefCell::new(vec![]);
    let handler_calls = Cell::new(0);
    let failed = dispatch_with_handler_counter(
        NATIVE,
        VALID,
        &trace,
        false,
        HandlerFixture::Unavailable,
        &handler_calls,
    );
    assert!(
        matches!(selected_outcome(failed), NativeCandidateDispatchOutcome::Handled { response, rate_headers }
        if response.status == 503
            && !response.body.credited
            && response.body.outcome == AutomaticCheckinOutcome::TemporarilyUnavailable
            && response.body.server_policy_generation == Some(7.0)
            && rate_headers.iter().flatten().count() == 4)
    );
    assert_eq!(handler_calls.get(), 1);
    assert_eq!(
        *trace.borrow(),
        [
            "json",
            "ip-burst",
            "ip-daily",
            "verify",
            "enrollment-burst",
            "enrollment-daily",
            "handle"
        ]
    );
}

/// Exact known 400/413 effect faults hide the generation without dropping limiter custody.
#[test]
fn tagged_handler_failures_preserve_fixed_status_and_null_generation() {
    // both parser-status overrides remain distinct from a statusless 503 failure
    for (fixture, status, outcome) in [
        (
            HandlerFixture::MalformedEffect,
            400,
            AutomaticCheckinOutcome::MalformedPayload,
        ),
        (
            HandlerFixture::OversizeEffect,
            413,
            AutomaticCheckinOutcome::PayloadTooLarge,
        ),
    ] {
        let trace = RefCell::new(vec![]);
        let handler_calls = Cell::new(0);
        let failed =
            dispatch_with_handler_counter(NATIVE, VALID, &trace, false, fixture, &handler_calls);
        assert!(
            matches!(selected_outcome(failed), NativeCandidateDispatchOutcome::Handled { response, rate_headers }
            if response.status == status && response.body.outcome == outcome
                && response.body.server_policy_generation.is_none() && rate_headers.iter().flatten().count() == 4)
        );
        assert_eq!(handler_calls.get(), 1);
    }
}
