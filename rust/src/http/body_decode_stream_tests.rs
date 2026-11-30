//! Verify the decoder boundary with an inert, deliberately adversarial codec stub.

use super::super::{
    body_policy::{BodyMeta, BodyRefusal, DeclaredLength},
    early_policy::PeerTransport,
    ingress_body_handoff::{IngressBodyAdmission, IngressBodyPlan, prepare_body},
    ingress_dispatch::{IngressRequest, dispatch},
};
use super::*;
use std::cell::Cell;

struct FixtureDecoder<'a> {
    calls: &'a Cell<usize>,
    dropped: &'a Cell<bool>,
    tail_size: usize,
    invalid_tail: bool,
}

impl BodyDecoder for FixtureDecoder<'_> {
    /// Simulate bounded decoded output and an adapter ignoring one refusal.
    fn feed(&mut self, input: &[u8], sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        self.calls.set(self.calls.get() + 1);
        match input {
            b"first" => sink.emit(b"{ "),
            b"bad" => Err(DecodeFailure),
            b"ignore" => {
                let _ = sink.emit(&[b' '; 4_097]);
                Ok(())
            }
            _ => panic!("unrecognized codec fixture input"),
        }
    }

    /// Produce tail bytes, then optionally fail the integrity check.
    fn finish(self, sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        self.calls.set(self.calls.get() + 1);
        sink.emit(&[b'}'; 4_097][..self.tail_size])?;
        // model a codec detecting invalid final integrity after output
        if self.invalid_tail {
            return Err(DecodeFailure);
        }
        Ok(())
    }
}

impl Drop for FixtureDecoder<'_> {
    /// Observe that a failed request releases the decoder immediately.
    fn drop(&mut self) {
        self.dropped.set(true);
    }
}

/// Derive the exact route-owned budget rather than fabricating one in the test.
fn budget(path: &str, coding: ContentCoding, declared: u64) -> IngressBodyBudget {
    let selection = dispatch(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: false },
        method: "POST",
        target: path,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let IngressBodyPlan::Immediate(capability) = prepare_body(&selection) else {
        panic!("fixture needs an immediate parser");
    };
    let IngressBodyAdmission::Read(budget) = capability.admit(BodyMeta {
        has_body: true,
        application_json: true,
        charset: None,
        declared: DeclaredLength::Decimal(declared),
        coding,
    }) else {
        panic!("fixture body admission failed");
    };
    budget
}

/// Build the codec once for the selected encoding.
fn stream<'a>(
    budget: IngressBodyBudget,
    coding: ContentCoding,
    calls: &'a Cell<usize>,
    dropped: &'a Cell<bool>,
    tail_size: usize,
    invalid_tail: bool,
) -> BodyDecodeStream<FixtureDecoder<'a>> {
    BodyDecodeStream::new(budget, |selected| {
        assert_eq!(selected, coding);
        Ok(FixtureDecoder {
            calls,
            dropped,
            tail_size,
            invalid_tail,
        })
    })
    .unwrap()
}

/// Identity avoids codec setup and preserves the accepted bytes unchanged.
#[test]
fn identity_does_not_start_a_codec() {
    let mut reader = BodyDecodeStream::<FixtureDecoder<'_>>::new(
        budget("/api/ads/exposure", ContentCoding::Identity, 3),
        |_| panic!("identity has no codec"),
    )
    .unwrap();
    reader.feed(b"{").unwrap();
    reader.feed(b" }").unwrap();
    assert_eq!(reader.finish().unwrap().bytes(), b"{ }");
}

/// The codec's last bytes are released only after it completes successfully.
#[test]
fn retains_decoded_output_not_compressed_input() {
    let calls = Cell::new(0);
    let dropped = Cell::new(false);
    // all four deployed codings go through the same selected custody path
    for coding in [
        ContentCoding::Gzip,
        ContentCoding::Deflate,
        ContentCoding::Brotli,
        ContentCoding::Zstd,
    ] {
        calls.set(0);
        dropped.set(false);
        let mut reader = stream(
            budget("/api/ads/exposure", coding, 10),
            coding,
            &calls,
            &dropped,
            1,
            false,
        );
        reader.feed(b"first").unwrap();
        assert_eq!(calls.get(), 1);
        assert!(!dropped.get());
        assert_eq!(reader.finish().unwrap().bytes(), b"{ }");
        assert_eq!(calls.get(), 2);
        assert!(dropped.get());
    }
}

/// A swallowed sink refusal remains terminal and releases the codec immediately.
#[test]
fn overflow_wins_over_false_codec_success() {
    let calls = Cell::new(0);
    let dropped = Cell::new(false);
    let mut reader = stream(
        budget("/api/ads/exposure", ContentCoding::Gzip, 1),
        ContentCoding::Gzip,
        &calls,
        &dropped,
        1,
        false,
    );
    reader.feed(b"first").unwrap();
    let failure = reader.feed(b"ignore").unwrap_err();
    assert!(
        matches!(failure, BodyStreamFailure::LimitOrLength(refusal) if refusal.reason == BodyRefusal::PayloadTooLarge)
    );
    assert!(dropped.get());
    assert_eq!(reader.feed(b"first"), Err(failure));
    assert!(matches!(reader.finish(), Err(observed) if observed == failure));
    assert_eq!(calls.get(), 2);
}

/// Setup, data and trailer failures preserve the nested report's true error boundary.
#[test]
fn decoder_errors_keep_original_boundary_and_hide_retained_bytes() {
    const PATH: &str = "/ad-reports/report-data";
    let coding = ContentCoding::Deflate;
    let calls = Cell::new(0);
    let dropped = Cell::new(false);
    assert!(matches!(
        BodyDecodeStream::<FixtureDecoder<'_>>::new(budget(PATH, coding, 1), |_| Err(
            DecodeFailure
        )),
        Err(BodyStreamFailure::DecoderUnavailable(
            BodyErrorBoundary::OuterDefault
        ))
    ));
    let invalid = BodyStreamFailure::InvalidEncoding(BodyErrorBoundary::OuterDefault);
    let mut corrupt = stream(budget(PATH, coding, 1), coding, &calls, &dropped, 1, false);
    corrupt.feed(b"first").unwrap();
    assert_eq!(corrupt.feed(b"bad"), Err(invalid));
    assert!(dropped.get());
    assert!(matches!(corrupt.finish(), Err(observed) if observed == invalid));
    let mut corrupt = stream(budget(PATH, coding, 1), coding, &calls, &dropped, 1, true);
    corrupt.feed(b"first").unwrap();
    assert!(matches!(corrupt.finish(), Err(observed) if observed == invalid));
}

/// End-of-stream bytes cannot move a strictly bounded body above its cap.
#[test]
fn limit_is_enforced_on_codec_finalization() {
    let calls = Cell::new(0);
    let dropped = Cell::new(false);
    let coding = ContentCoding::Gzip;
    let mut reader = stream(
        budget("/api/ads/exposure", coding, 1),
        coding,
        &calls,
        &dropped,
        2_047,
        false,
    );
    reader.feed(b"first").unwrap();
    assert!(
        matches!(reader.finish(), Err(BodyStreamFailure::LimitOrLength(refusal)) if refusal.reason == BodyRefusal::PayloadTooLarge)
    );
    assert!(dropped.get());
}
