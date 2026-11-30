//! Strict framing and transport-token validation for the Node renderer bridge.

extern crate alloc;

use alloc::vec::Vec;
use core::cmp::min;
use core::mem;

// share the generated contract across framing and request construction
#[path = "generated_renderer_contract.rs"]
pub mod generated_renderer_contract;

// use the compiler-derived protocol version as the framing authority
pub use generated_renderer_contract::SSR_RENDERER_PROTOCOL_VERSION;
pub const SSR_RENDERER_MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
pub const SSR_RENDERER_MAX_CORRELATION_ID_BYTES: usize = 128;

/// Counts the fixed canonical request-envelope bytes around one render input.
pub const fn render_request_overhead(correlation_id_length: usize) -> usize {
    br#"{"correlationId":""#.len()
        + correlation_id_length
        + br#"","input":"#.len()
        + br#","kind":"render","protocolVersion":1}"#.len()
}

/// Returns the exact input-byte budget inside one bounded renderer frame.
pub const fn maximum_render_input_bytes(correlation_id_length: usize) -> usize {
    SSR_RENDERER_MAX_FRAME_BYTES.saturating_sub(render_request_overhead(correlation_id_length))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProtocolError {
    DecoderFailed,
    EmptyFrame,
    FrameTooLarge,
    InvalidCorrelationId,
    TruncatedFrame,
    UnsupportedVersion,
}

#[derive(Debug, Default)]
pub struct FrameDecoder {
    body: Vec<u8>,
    expected_body_length: Option<usize>,
    failed: bool,
    header: [u8; 4],
    header_length: usize,
}

impl FrameDecoder {
    /// Creates an empty decoder that retains at most one bounded partial frame.
    pub const fn new() -> Self {
        Self {
            body: Vec::new(),
            expected_body_length: None,
            failed: false,
            header: [0; 4],
            header_length: 0,
        }
    }

    /// Decodes every complete frame without assuming pipe chunk boundaries.
    pub fn push(&mut self, mut input: &[u8]) -> Result<Vec<Vec<u8>>, ProtocolError> {
        // fail closed after the first framing violation
        if self.failed {
            return Err(ProtocolError::DecoderFailed);
        }
        let mut frames = Vec::new();
        // consume all supplied bytes and emit any number of complete frames
        while !input.is_empty() {
            // finish the fixed header before allocating the claimed body
            if self.expected_body_length.is_none() {
                let copied = min(4 - self.header_length, input.len());
                self.header[self.header_length..self.header_length + copied]
                    .copy_from_slice(&input[..copied]);
                self.header_length += copied;
                input = &input[copied..];
                // retain an incomplete header for the next pipe read
                if self.header_length < 4 {
                    continue;
                }
                let frame_length = u32::from_be_bytes(self.header) as usize;
                // zero bytes cannot contain a JSON envelope
                if frame_length == 0 {
                    return self.fail(ProtocolError::EmptyFrame);
                }
                // refuse oversized allocation from an untrusted prefix
                if frame_length > SSR_RENDERER_MAX_FRAME_BYTES {
                    return self.fail(ProtocolError::FrameTooLarge);
                }
                self.body = Vec::with_capacity(frame_length);
                self.expected_body_length = Some(frame_length);
            }
            let expected = self
                .expected_body_length
                .expect("body length exists after header validation");
            let copied = min(expected - self.body.len(), input.len());
            self.body.extend_from_slice(&input[..copied]);
            input = &input[copied..];
            // retain the bounded body until its final bytes arrive
            if self.body.len() < expected {
                continue;
            }
            frames.push(mem::take(&mut self.body));
            self.expected_body_length = None;
            self.header_length = 0;
        }
        Ok(frames)
    }

    /// Certifies that the byte stream ended exactly between frames.
    pub fn finish(&mut self) -> Result<(), ProtocolError> {
        // a failed decoder cannot certify a clean boundary
        if self.failed {
            return Err(ProtocolError::DecoderFailed);
        }
        // retained header or body bytes prove a truncated frame
        if self.header_length != 0 || self.expected_body_length.is_some() {
            return self.fail(ProtocolError::TruncatedFrame);
        }
        Ok(())
    }

    /// Poisons the decoder because protocol violations require child restart.
    fn fail<T>(&mut self, error: ProtocolError) -> Result<T, ProtocolError> {
        self.failed = true;
        Err(error)
    }
}

/// Encodes one nonempty bounded payload with a big-endian u32 length.
pub fn encode_frame(payload: &[u8]) -> Result<Vec<u8>, ProtocolError> {
    // refuse invalid sizes before allocating an output buffer
    if payload.is_empty() {
        return Err(ProtocolError::EmptyFrame);
    }
    // keep the same explicit bound as the Node child
    if payload.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge);
    }
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(payload);
    Ok(frame)
}

/// Accepts only the exact renderer protocol version with no fallback.
pub const fn validate_protocol_version(version: u16) -> Result<(), ProtocolError> {
    // compatibility must be introduced as a reviewed protocol revision
    if version != SSR_RENDERER_PROTOCOL_VERSION {
        return Err(ProtocolError::UnsupportedVersion);
    }
    Ok(())
}

/// Accepts a bounded printable ASCII token safe for metrics and logs.
pub fn validate_correlation_id(value: &str) -> Result<(), ProtocolError> {
    let bytes = value.as_bytes();
    // require one through 128 bytes and keep byte/character counts identical
    if bytes.is_empty() || bytes.len() > SSR_RENDERER_MAX_CORRELATION_ID_BYTES {
        return Err(ProtocolError::InvalidCorrelationId);
    }
    // the first byte must be alphanumeric to prevent punctuation-only tokens
    if !bytes[0].is_ascii_alphanumeric() {
        return Err(ProtocolError::InvalidCorrelationId);
    }
    // accept only the transport token grammar shared with Node
    for byte in &bytes[1..] {
        // reject whitespace, controls, Unicode, and unreviewed punctuation
        if !(byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-')) {
            return Err(ProtocolError::InvalidCorrelationId);
        }
    }
    Ok(())
}
