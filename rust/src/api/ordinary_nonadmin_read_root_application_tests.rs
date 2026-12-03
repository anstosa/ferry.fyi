use std::{
    cell::Cell,
    convert::Infallible,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::http::{
    body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
    body_policy::{BodyMeta, ContentCoding, DeclaredLength},
    buffered_response_writer::tests::Sink,
    early_policy::PeerTransport,
    ingress_dispatch::{IngressRequest, dispatch_bound},
    ordinary_ingress_policy::{
        OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
    },
    ordinary_request_body::{
        OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
        prepare_ordinary_request_body,
    },
    rate_limit::IpPartition,
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Body-free fixtures must never enter a compression decoder.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("body-free fixture selected a codec")
    }

    /// Body-free fixtures must never finish a compression decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("body-free fixture selected a codec")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// Body-free fixtures retain common-parser fallthrough without JSON decoding.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("body-free fixture invoked JSON decoding")
    }
}

/// Admit one normal body-free ordinary read through the existing common policy.
fn parsed(target: &'static str) -> OrdinaryParsedDispatch<'static, ()> {
    parsed_in(target, OrdinaryRuntimeEnvironment::Production)
}

/// Admit one body-free ordinary read under the matching runtime registration environment.
fn parsed_in(
    target: &'static str,
    environment: OrdinaryRuntimeEnvironment,
) -> OrdinaryParsedDispatch<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: environment == OrdinaryRuntimeEnvironment::Production,
        transport: PeerTransport::Direct { tls: true },
        method: "GET",
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
    });
    let OrdinaryBodyPreparation::Complete(representation) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("body-free fixture selected a codec") },
    ) else {
        panic!("body-free read must retain common parser fallthrough")
    };
    representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("body-free read parser fallthrough failed"))
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &["https://ferry.fyi"],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.117").unwrap(),
                now_ms: 117,
                partition_digest: [1; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("admitted read must not sample final status"),
        )
        .unwrap()
}

/// The staged root admits exactly its three selected existing read owners.
#[test]
fn selector_admits_the_three_exact_read_owners() {
    assert_eq!(
        select_nonadmin_read_owner(&parsed("/api/user"), OrdinaryRuntimeEnvironment::Production),
        Some(NonAdminOrdinaryOwner::AuthenticatedRead)
    );
    assert_eq!(
        select_nonadmin_read_owner(
            &parsed("/api/leaderboards/automatic/enrollments"),
            OrdinaryRuntimeEnvironment::Production
        ),
        Some(NonAdminOrdinaryOwner::EnrollmentList)
    );
    assert_eq!(
        select_nonadmin_read_owner(
            &parsed_in(
                "/api/debug/camera-detection/camera-detection-areas.json",
                OrdinaryRuntimeEnvironment::Development,
            ),
            OrdinaryRuntimeEnvironment::Development,
        ),
        Some(NonAdminOrdinaryOwner::DevelopmentCamera)
    );
}

/// Poll one source-only future with no physical I/O.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert read-root fixture unexpectedly pending"),
    }
}

struct FixtureBundle<'flag> {
    handoff: bool,
    ran: &'flag Cell<bool>,
}

impl sealed::Bundle for FixtureBundle<'_> {}

impl<'request, T, O> OrdinaryNonAdminReadTerminalBundle<'request, T, O> for FixtureBundle<'_>
where
    O: BufferedResponseSink,
{
    const OWNER: NonAdminOrdinaryOwner = NonAdminOrdinaryOwner::AuthenticatedRead;
    type Error = OrdinaryTerminalError<O::Error>;

    /// Record exact selection and optionally return the original dispatch with this bundle.
    fn run_selected(
        self,
        _: NonAdminReadSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        _: OrdinaryRuntimeEnvironment,
        _: Freshness<'_>,
        _: &mut O,
    ) -> impl Future<Output = Result<OrdinaryNonAdminReadRootOutcome<'request, T, Self, ()>, Self::Error>>
    {
        self.ran.set(true);
        // exercise both terminal completion and the exact defensive handoff
        ready(Ok(if self.handoff {
            OrdinaryNonAdminReadRootOutcome::LeafHandoff {
                dispatch,
                bundle: self,
            }
        } else {
            OrdinaryNonAdminReadRootOutcome::Completed
        }))
    }
}

/// A different root family retains its async factory without constructing read sidecars.
#[test]
fn unrelated_owner_keeps_request_local_factory_unopened() {
    let called = Cell::new(false);
    let ran = Cell::new(false);
    let mut sink = Sink::default();
    let result = settle(execute_ordinary_nonadmin_read_root_terminal(
        parsed("/api/terminals"),
        OrdinaryRuntimeEnvironment::Production,
        async |_| {
            called.set(true);
            Ok::<_, Infallible>(FixtureBundle {
                handoff: false,
                ran: &ran,
            })
        },
        Freshness::default(),
        &mut sink,
    ));
    assert!(matches!(
        result,
        Ok(OrdinaryNonAdminReadRootOutcome::Other { .. })
    ));
    assert!(!called.get());
    assert!(!ran.get());
    assert!(sink.events.is_empty());
}

/// Intake failure retains the exact admitted request and performs no terminal work.
#[test]
fn intake_failure_retains_admitted_dispatch() {
    let ran = Cell::new(false);
    let mut sink = Sink::default();
    let result = settle(execute_ordinary_nonadmin_read_root_terminal(
        parsed("/api/user"),
        OrdinaryRuntimeEnvironment::Production,
        async |_| Err::<FixtureBundle<'_>, _>("intake"),
        Freshness::default(),
        &mut sink,
    ));
    let Err(OrdinaryNonAdminReadRootError::Intake { dispatch, error }) = result else {
        panic!("intake failure must retain its admitted request")
    };
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        panic!("intake failure lost admitted request")
    };
    assert_eq!(request.ingress().request().target, "/api/user");
    assert_eq!(error, "intake");
    assert!(!ran.get());
    assert!(sink.events.is_empty());
}

/// Exact owner selection invokes one bundle and preserves a defensive leaf handoff.
#[test]
fn selected_leaf_handoff_retains_dispatch_and_bundle() {
    let ran = Cell::new(false);
    let mut sink = Sink::default();
    let result = settle(execute_ordinary_nonadmin_read_root_terminal(
        parsed("/api/user"),
        OrdinaryRuntimeEnvironment::Production,
        async |_| {
            Ok::<_, Infallible>(FixtureBundle {
                handoff: true,
                ran: &ran,
            })
        },
        Freshness::default(),
        &mut sink,
    ));
    let Ok(OrdinaryNonAdminReadRootOutcome::LeafHandoff { dispatch, bundle }) = result else {
        panic!("defensive leaf handoff lost its typed bundle")
    };
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        panic!("leaf handoff lost admitted request")
    };
    assert_eq!(request.ingress().request().target, "/api/user");
    assert!(bundle.ran.get());
    assert!(ran.get());
    assert!(sink.events.is_empty());
}

/// Exact owner selection invokes one terminal bundle once and reports completion.
#[test]
fn selected_owner_invokes_terminal_bundle_once() {
    let ran = Cell::new(false);
    let mut sink = Sink::default();
    let result = settle(execute_ordinary_nonadmin_read_root_terminal(
        parsed("/api/user"),
        OrdinaryRuntimeEnvironment::Production,
        async |_| {
            Ok::<_, Infallible>(FixtureBundle {
                handoff: false,
                ran: &ran,
            })
        },
        Freshness::default(),
        &mut sink,
    ));
    assert!(matches!(
        result,
        Ok(OrdinaryNonAdminReadRootOutcome::Completed)
    ));
    assert!(ran.get());
    assert!(sink.events.is_empty());
}
