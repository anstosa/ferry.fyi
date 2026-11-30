//! Exercise warmed Rust marker documents on framed differential templates.

#![forbid(unsafe_code)]

pub mod marker_document;

use marker_document::{
    MarkerTemplateError, PUBLIC_SSR_MARKER_MODES, compile_public_ssr_marker_documents,
};
use std::io::{self, Read, Write};

/// decode complete big-endian template frames
fn decode_frames(input: &[u8]) -> Vec<&[u8]> {
    let mut frames = Vec::new();
    let mut cursor = 0;
    // consume every complete input frame
    while cursor < input.len() {
        let length_bytes: [u8; 4] = input[cursor..cursor + 4]
            .try_into()
            .expect("complete frame length");
        cursor += 4;
        let length = u32::from_be_bytes(length_bytes) as usize;
        frames.push(&input[cursor..cursor + length]);
        cursor += length;
    }
    frames
}

/// append one opaque output frame
fn push_frame(output: &mut Vec<u8>, payload: &[u8]) {
    output.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    output.extend_from_slice(payload);
}

/// encode one successful warmed result without copying between requests
fn success(template: &str) -> Result<Vec<u8>, MarkerTemplateError> {
    let documents = compile_public_ssr_marker_documents(template)?;
    let mut payload = vec![b'S'];
    // emit all four canonical marker modes
    for mode in PUBLIC_SSR_MARKER_MODES {
        let document = documents.bytes(mode);
        payload.extend_from_slice(&(document.len() as u32).to_be_bytes());
        payload.extend_from_slice(document);
    }
    Ok(payload)
}

/// compare one template using stable controlled-failure tags
fn observe(template: &str) -> Vec<u8> {
    match success(template) {
        Ok(payload) => payload,
        Err(MarkerTemplateError::MissingDocumentBoundary) => vec![b'B'],
        Err(MarkerTemplateError::MissingRootClosingTag) => vec![b'R'],
    }
}

/// read framed templates and emit framed observations
fn main() -> io::Result<()> {
    let mut input = Vec::new();
    io::stdin().lock().read_to_end(&mut input)?;
    let mut output = Vec::new();
    // reject invalid fixture text before invoking the planner
    for frame in decode_frames(&input) {
        let template = std::str::from_utf8(frame).expect("UTF-8 template fixture");
        push_frame(&mut output, &observe(template));
    }
    io::stdout().lock().write_all(&output)
}
