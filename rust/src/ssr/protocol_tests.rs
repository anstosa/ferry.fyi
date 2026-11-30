pub mod protocol;

use protocol::{
    FrameDecoder, ProtocolError, SSR_RENDERER_MAX_FRAME_BYTES, encode_frame,
    maximum_render_input_bytes, render_request_overhead, validate_correlation_id,
    validate_protocol_version,
};

// keep the Rust input budget identical to the canonical serialized request envelope
#[test]
fn derives_exact_render_input_budget() {
    let correlation_id = "render:budget-1";
    let expected = format!(
        r#"{{"correlationId":"{correlation_id}","input":,"kind":"render","protocolVersion":1}}"#
    )
    .len();
    assert_eq!(render_request_overhead(correlation_id.len()), expected);
    assert_eq!(
        maximum_render_input_bytes(correlation_id.len()),
        SSR_RENDERER_MAX_FRAME_BYTES - expected
    );
}

// prove arbitrary pipe chunks and multiple frames preserve exact payloads
#[test]
fn decodes_chunk_independent_frames() {
    let first = encode_frame(br#"{"first":true}"#).expect("encode first frame");
    let second = encode_frame(br#"{"second":true}"#).expect("encode second frame");
    let mut decoder = FrameDecoder::new();
    assert!(
        decoder
            .push(&first[..2])
            .expect("partial header")
            .is_empty()
    );
    assert!(decoder.push(&first[2..7]).expect("partial body").is_empty());
    let mut tail = first[7..].to_vec();
    tail.extend_from_slice(&second);
    let frames = decoder.push(&tail).expect("complete frames");
    assert_eq!(
        frames,
        [
            br#"{"first":true}"#.to_vec(),
            br#"{"second":true}"#.to_vec()
        ]
    );
    assert_eq!(decoder.finish(), Ok(()));
}

// prove length validation happens before any claimed body allocation
#[test]
fn rejects_empty_oversized_and_truncated_frames() {
    let mut empty = FrameDecoder::new();
    assert_eq!(empty.push(&[0, 0, 0, 0]), Err(ProtocolError::EmptyFrame));
    assert_eq!(empty.push(&[]), Err(ProtocolError::DecoderFailed));

    let mut oversized = FrameDecoder::new();
    let prefix = ((SSR_RENDERER_MAX_FRAME_BYTES + 1) as u32).to_be_bytes();
    assert_eq!(oversized.push(&prefix), Err(ProtocolError::FrameTooLarge));

    let mut truncated = FrameDecoder::new();
    assert_eq!(truncated.push(&[0, 0, 0]), Ok(Vec::new()));
    assert_eq!(truncated.finish(), Err(ProtocolError::TruncatedFrame));
}

// prove the Rust validator matches the exact Node version and token grammar
#[test]
fn validates_version_and_correlation() {
    assert_eq!(validate_protocol_version(1), Ok(()));
    assert_eq!(
        validate_protocol_version(2),
        Err(ProtocolError::UnsupportedVersion)
    );
    assert_eq!(validate_correlation_id("render:abc-1"), Ok(()));
    assert_eq!(
        validate_correlation_id("bad id"),
        Err(ProtocolError::InvalidCorrelationId)
    );
    assert_eq!(
        validate_correlation_id(&"x".repeat(129)),
        Err(ProtocolError::InvalidCorrelationId)
    );
}

// prove the encoder enforces the same hard payload bounds
#[test]
fn encoder_enforces_bounds() {
    assert_eq!(encode_frame(&[]), Err(ProtocolError::EmptyFrame));
    assert_eq!(
        encode_frame(&vec![0; SSR_RENDERER_MAX_FRAME_BYTES + 1]),
        Err(ProtocolError::FrameTooLarge)
    );
}
