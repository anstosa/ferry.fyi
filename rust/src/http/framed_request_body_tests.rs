//! Exercise framed wire length separately from admitted representation length.

use super::super::{
    body_decode_stream::DecodedChunks,
    body_policy::{BodyMeta, BodyProfile, BodyRefusal, DeclaredLength},
    early_policy::PeerTransport,
    ingress_body_handoff::{IngressBodyAdmission, IngressBodyPlan, prepare_body},
    ingress_dispatch::{IngressRequest, dispatch},
};
use super::*;
use std::cell::Cell;

struct FixtureDecoder<'a> {
    reads: &'a Cell<usize>,
    finished: &'a Cell<usize>,
    dropped: &'a Cell<usize>,
}

impl BodyDecoder for FixtureDecoder<'_> {
    /// Emit a known decoded fragment with a different size than the wire fragment.
    fn feed(&mut self, input: &[u8], sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        self.reads.set(self.reads.get() + input.len());
        sink.emit(b"xyz")
    }

    /// Emit one final byte and count any attempted codec finalization.
    fn finish(self, sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        self.finished.set(self.finished.get() + 1);
        sink.emit(b"!")
    }
}

impl Drop for FixtureDecoder<'_> {
    /// Report when transport releases decoder resources.
    fn drop(&mut self) {
        self.dropped.set(self.dropped.get() + 1);
    }
}

/// Admit a body using the real route and representation policy.
fn budget(coding: ContentCoding, declared: DeclaredLength) -> IngressBodyBudget {
    let selected = dispatch(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: false },
        method: "POST",
        target: "/api/ads/exposure",
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let IngressBodyPlan::Immediate(capability) = prepare_body(&selected) else {
        panic!("fixture must dispatch to the ordinary ads parser");
    };
    let IngressBodyAdmission::Read(budget) = capability.admit(BodyMeta {
        has_body: true,
        application_json: true,
        charset: None,
        declared,
        coding,
    }) else {
        panic!("fixture body must be admitted");
    };
    budget
}

/// Keep wire-framing errors under the ads route's ordinary API boundary.
fn error(reason: FramingFailure) -> RequestBodyFailure {
    RequestBodyFailure::Framing {
        boundary: BodyErrorBoundary::OrdinaryApi,
        reason,
    }
}

/// Demonstrate one wire body whose decoded length differs from the header.
#[test]
fn fixed_compressed_length_counts_wire_bytes_before_decoder_completion() {
    let (reads, finished, dropped) = (Cell::new(0), Cell::new(0), Cell::new(0));
    let mut reader = FramedRequestBody::new(
        budget(ContentCoding::Gzip, DeclaredLength::Decimal(5)),
        |coding| {
            assert_eq!(coding, ContentCoding::Gzip);
            Ok(FixtureDecoder {
                reads: &reads,
                finished: &finished,
                dropped: &dropped,
            })
        },
    )
    .unwrap();
    reader.frame(RequestBodyFrame::Data(b"ab")).unwrap();
    reader.frame(RequestBodyFrame::Data(b"cde")).unwrap();
    assert_eq!(finished.get(), 0);
    assert_eq!(reader.end().unwrap().bytes(), b"xyzxyz!");
    assert_eq!((reads.get(), finished.get(), dropped.get()), (5, 1, 1));
}

/// A fixed wire shortfall must never finalize even an otherwise valid decoder.
#[test]
fn short_wire_and_interruption_do_not_finalize_codec() {
    let (reads, finished, dropped) = (Cell::new(0), Cell::new(0), Cell::new(0));
    // exercise clean truncated EOF and an explicit transport interruption
    for (interrupted, reason) in [
        (false, FramingFailure::LengthShort),
        (true, FramingFailure::Interrupted),
    ] {
        let mut reader = FramedRequestBody::new(
            budget(ContentCoding::Gzip, DeclaredLength::Decimal(2)),
            |_| {
                Ok(FixtureDecoder {
                    reads: &reads,
                    finished: &finished,
                    dropped: &dropped,
                })
            },
        )
        .unwrap();
        reader.frame(RequestBodyFrame::Data(b"a")).unwrap();
        // match without exposing a successful byte result to diagnostics
        if interrupted {
            assert_eq!(reader.interrupted(), error(reason));
        } else {
            assert!(matches!(reader.end(), Err(failure) if failure == error(reason)));
        }
    }
    assert_eq!((reads.get(), finished.get(), dropped.get()), (2, 0, 2));
}

/// Reject unreadable excess bytes before passing the fragment to a codec.
#[test]
fn fixed_overflow_drops_all_state_before_decoding_that_frame() {
    let (reads, finished, dropped) = (Cell::new(0), Cell::new(0), Cell::new(0));
    let mut reader = FramedRequestBody::new(
        budget(ContentCoding::Gzip, DeclaredLength::Decimal(2)),
        |_| {
            Ok(FixtureDecoder {
                reads: &reads,
                finished: &finished,
                dropped: &dropped,
            })
        },
    )
    .unwrap();
    reader.frame(RequestBodyFrame::Data(b"a")).unwrap();
    let failure = error(FramingFailure::LengthExceeded);
    assert_eq!(reader.frame(RequestBodyFrame::Data(b"bc")), Err(failure));
    assert_eq!((reads.get(), finished.get(), dropped.get()), (1, 0, 1));
    assert_eq!(reader.frame(RequestBodyFrame::Data(b"d")), Err(failure));
    assert_eq!(reader.interrupted(), failure);
}

/// A trailer frame closes the data phase without touching the parsed representation.
#[test]
fn chunked_trailers_are_single_terminal_markers() {
    let open = || {
        FramedRequestBody::<FixtureDecoder<'_>>::new(
            budget(ContentCoding::Identity, DeclaredLength::Absent),
            |_| panic!("identity must not open a codec"),
        )
        .unwrap()
    };
    let mut good = open();
    good.frame(RequestBodyFrame::Data(b"{ }")).unwrap();
    good.frame(RequestBodyFrame::Trailers).unwrap();
    assert_eq!(good.end().unwrap().bytes(), b"{ }");
    // do not combine later data or a second trailer with accepted bytes
    for frame in [RequestBodyFrame::Data(b"x"), RequestBodyFrame::Trailers] {
        let mut bad = open();
        bad.frame(RequestBodyFrame::Data(b"{ }")).unwrap();
        bad.frame(RequestBodyFrame::Trailers).unwrap();
        let expected = error(FramingFailure::UnexpectedFrame);
        assert_eq!(bad.frame(frame), Err(expected));
        assert!(matches!(bad.end(), Err(failure) if failure == expected));
    }
}

/// Fixed zero bytes can finish without a data frame, but never with a trailer.
#[test]
fn fixed_zero_bytes_have_no_trailers() {
    let open = || {
        FramedRequestBody::<FixtureDecoder<'_>>::new(
            budget(ContentCoding::Identity, DeclaredLength::Decimal(0)),
            |_| panic!("identity must not open a codec"),
        )
        .unwrap()
    };
    assert!(open().end().unwrap().bytes().is_empty());
    let mut bad = open();
    assert_eq!(
        bad.frame(RequestBodyFrame::Trailers),
        Err(error(FramingFailure::UnexpectedFrame))
    );
}

/// Reject an impossible declaration from the transport before starting a codec.
#[test]
fn invalid_wire_length_never_constructs_decoder() {
    // compressed admission retains both bad declarations instead of treating them as chunked
    for declared in [DeclaredLength::Malformed, DeclaredLength::IntegerTooLarge] {
        assert!(matches!(FramedRequestBody::<FixtureDecoder<'_>>::new(
            budget(ContentCoding::Gzip, declared),
            |_| panic!("invalid wire length cannot construct a decoder"),
        ), Err(failure) if failure == error(FramingFailure::InvalidDeclaration)));
    }
}

/// Preserve a representation rejection even if transport also subsequently fails.
#[test]
fn representation_refusal_remains_the_first_failure() {
    let mut reader = FramedRequestBody::<FixtureDecoder<'_>>::new(
        budget(ContentCoding::Identity, DeclaredLength::Absent),
        |_| panic!("identity must not open a codec"),
    )
    .unwrap();
    reader.frame(RequestBodyFrame::Data(&[0; 2_048])).unwrap();
    let failure = reader.frame(RequestBodyFrame::Data(b"x")).unwrap_err();
    assert!(
        matches!(failure, RequestBodyFailure::Decode(BodyStreamFailure::LimitOrLength(refusal))
        if refusal.profile == BodyProfile::AdsJson && refusal.reason == BodyRefusal::PayloadTooLarge)
    );
    assert_eq!(reader.interrupted(), failure);
}
