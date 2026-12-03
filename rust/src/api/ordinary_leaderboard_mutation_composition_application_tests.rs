use std::{
    cell::Cell,
    convert::Infallible,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        authenticated_leaderboard_route::AuthenticatedLeaderboardPreferencesUpdate,
        leaderboard_ordinary_dispatch::LeaderboardOrdinaryDispatchBody,
    },
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::tests::Sink,
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryRepresentation, OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder,
            OrdinaryJsonDecodeFailure, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const TRUSTED_ORIGINS: &[&str] = &["https://ferry.fyi"];

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec work because the fixture representation is identity encoded.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity fixture selected a codec")
    }

    /// Reject codec completion because identity input bypasses the codec.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity fixture selected a codec")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// Return one inert common JSON root after bounded framing completes.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        Ok(())
    }
}

/// Complete ordinary framing and policy for one actual registered mutation.
fn parsed<'request>(
    method: &'request str,
    target: &'request str,
) -> OrdinaryParsedDispatch<'request, ()> {
    let bytes = b"{}";
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Read(mut reader) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(bytes.len() as u64),
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("identity body needs no codec") },
    ) else {
        panic!("ordinary mutation fixture needs its common reader")
    };
    reader.frame(RequestBodyFrame::Data(bytes)).unwrap();
    let representation: BoundOrdinaryRepresentation<'request> = reader
        .end()
        .unwrap_or_else(|_| panic!("fixture body must finish"));
    representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("fixture parser must succeed"))
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: TRUSTED_ORIGINS,
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.117").unwrap(),
                now_ms: 117,
                partition_digest: [1; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("admitted mutation must not sample status"),
        )
        .unwrap()
}

/// Poll one source-only future that performs no physical I/O.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert leaderboard composition unexpectedly pending"),
    }
}

struct FixtureBundle<'flag> {
    ran: &'flag Cell<bool>,
}

impl sealed::Bundle for FixtureBundle<'_> {}

impl<'request, T, O> OrdinaryLeaderboardMutationTerminalBundle<'request, T, O> for FixtureBundle<'_>
where
    O: BufferedResponseSink,
{
    const FAMILY: LeaderboardOrdinaryRouteFamily =
        LeaderboardOrdinaryRouteFamily::PreferencesUpdate;

    /// Record selected execution without invoking a physical effect.
    fn run_selected(
        self,
        _: LeaderboardMutationSelectionProof,
        _: OrdinaryParsedDispatch<'request, T>,
        _: OrdinaryRuntimeEnvironment,
        _: LeaderboardOrdinaryDispatchInput<'request>,
        _: Freshness<'_>,
        _: &mut O,
    ) -> impl Future<Output = Result<(), OrdinaryTerminalError<O::Error>>> {
        self.ran.set(true);
        ready(Ok(()))
    }
}

/// A request-local intake failure retains the admitted head without terminal effects.
#[test]
fn intake_failure_retains_original_admitted_request() {
    let mut sink = Sink::default();
    let outcome = settle(execute_ordinary_leaderboard_mutation_composition_terminal(
        parsed("PUT", "/api/leaderboards/preferences"),
        OrdinaryRuntimeEnvironment::Production,
        async |_| Err::<(LeaderboardOrdinaryDispatchInput<'_>, FixtureBundle<'_>), _>("intake"),
        Freshness::default(),
        &mut sink,
    ));
    let Err(OrdinaryLeaderboardMutationCompositionError::Intake { dispatch, error }) = outcome
    else {
        panic!("intake must retain the admitted request")
    };
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        panic!("intake failure lost admitted request")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/leaderboards/preferences"
    );
    assert_eq!(error, "intake");
    assert!(sink.events.is_empty());
}

/// A different registered family retains its unopened async factory.
#[test]
fn unrelated_family_never_invokes_request_local_factory() {
    let called = Cell::new(false);
    let ran = Cell::new(false);
    let mut sink = Sink::default();
    let outcome = settle(execute_ordinary_leaderboard_mutation_composition_terminal(
        parsed("POST", "/api/leaderboards/checkins/vessels"),
        OrdinaryRuntimeEnvironment::Production,
        async |_| {
            called.set(true);
            Ok::<_, Infallible>((
                LeaderboardOrdinaryDispatchInput::without_body(),
                FixtureBundle { ran: &ran },
            ))
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(
        outcome,
        OrdinaryLeaderboardMutationCompositionOutcome::Other { .. }
    ));
    assert!(!called.get());
    assert!(!ran.get());
    assert!(sink.events.is_empty());
}

/// Decoder-profile mismatch retains both exact input and built sidecar bundle without effects.
#[test]
fn selected_family_retains_mismatched_decoded_input_and_bundle() {
    let ran = Cell::new(false);
    let mut sink = Sink::default();
    let outcome = settle(execute_ordinary_leaderboard_mutation_composition_terminal(
        parsed("PUT", "/api/leaderboards/preferences"),
        OrdinaryRuntimeEnvironment::Production,
        async |_| {
            Ok::<_, Infallible>((
                LeaderboardOrdinaryDispatchInput::without_body(),
                FixtureBundle { ran: &ran },
            ))
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    let OrdinaryLeaderboardMutationCompositionOutcome::DecodedHandoff {
        dispatch,
        input,
        bundle,
    } = outcome
    else {
        panic!("mismatched preference body did not retain custody")
    };
    assert!(matches!(dispatch, OrdinaryParsedDispatch::Admitted(_)));
    assert!(matches!(input.body, LeaderboardOrdinaryDispatchBody::None));
    assert!(!bundle.ran.get());
    assert!(!ran.get());
    assert!(sink.events.is_empty());
}

/// Exact registration and body profile invoke the selected terminal once.
#[test]
fn exact_family_and_profile_invoke_selected_bundle_once() {
    let ran = Cell::new(false);
    let mut sink = Sink::default();
    let outcome = settle(execute_ordinary_leaderboard_mutation_composition_terminal(
        parsed("PUT", "/api/leaderboards/preferences"),
        OrdinaryRuntimeEnvironment::Production,
        async |_| {
            Ok::<_, Infallible>((
                LeaderboardOrdinaryDispatchInput {
                    body: LeaderboardOrdinaryDispatchBody::Preferences(
                        AuthenticatedLeaderboardPreferencesUpdate::default(),
                    ),
                },
                FixtureBundle { ran: &ran },
            ))
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(
        outcome,
        OrdinaryLeaderboardMutationCompositionOutcome::Completed
    ));
    assert!(ran.get());
    assert!(sink.events.is_empty());
}
