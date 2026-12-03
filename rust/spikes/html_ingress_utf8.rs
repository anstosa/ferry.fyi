//! Bounded UTF-8 decoding at the current ticket and tidal HTML ingress paths.

use std::borrow::Cow;
use std::str;

const UTF8_BOM: &[u8] = b"\xef\xbb\xbf";
const REPLACEMENT: char = '\u{fffd}';

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HtmlByteSource {
    Wave2GoStdout,
    FetchBodyText,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DecodeLimits {
    pub received_bytes: usize,
    pub text_bytes: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecodeError {
    ReceivedLimit,
    TextLimit,
    Allocation,
}

// decode a collected body without assigning a new transport or production limit
pub fn decode(
    bytes: &[u8],
    source: HtmlByteSource,
    limits: DecodeLimits,
) -> Result<Cow<'_, str>, DecodeError> {
    // count received bytes before dropping any leading marker
    if bytes.len() > limits.received_bytes {
        return Err(DecodeError::ReceivedLimit);
    }
    // node 24.16.0 undici strips one bom and its default textdecoder strips one more
    let bytes = match source {
        HtmlByteSource::Wave2GoStdout => bytes,
        HtmlByteSource::FetchBodyText => strip_bom(strip_bom(bytes)),
    };
    // valid pages keep their original storage
    if let Ok(valid) = str::from_utf8(bytes) {
        // enforce the same decoded byte cap on the borrowed path
        if valid.len() > limits.text_bytes {
            return Err(DecodeError::TextLimit);
        }
        return Ok(Cow::Borrowed(valid));
    }
    repair(bytes, limits.text_bytes).map(Cow::Owned)
}

// each pinned node stage consumes a marker only at the start of its own input
fn strip_bom(bytes: &[u8]) -> &[u8] {
    // partial or later bytes belong to utf-8 decoding, not bom handling
    if bytes.starts_with(UTF8_BOM) {
        &bytes[UTF8_BOM.len()..]
    } else {
        bytes
    }
}

// bound invalid data before allocating or publishing any owned decoded output
fn repair(bytes: &[u8], limit: usize) -> Result<String, DecodeError> {
    let mut len = 0usize;
    // let the standard utf-8 validator choose the replacement boundaries
    for chunk in bytes.utf8_chunks() {
        let extra = usize::from(!chunk.invalid().is_empty()) * REPLACEMENT.len_utf8();
        len = len
            .checked_add(chunk.valid().len())
            .and_then(|valid_end| valid_end.checked_add(extra))
            .ok_or(DecodeError::TextLimit)?;
        // fail before reserving storage when replacements exceed the cap
        if len > limit {
            return Err(DecodeError::TextLimit);
        }
    }
    let mut output = String::new();
    output
        .try_reserve_exact(len)
        .map_err(|_| DecodeError::Allocation)?;
    // write only already measured valid segments and one replacement per invalid segment
    for chunk in bytes.utf8_chunks() {
        output.push_str(chunk.valid());
        // a final valid segment does not need a replacement
        if !chunk.invalid().is_empty() {
            output.push(REPLACEMENT);
        }
    }
    Ok(output)
}

#[cfg(test)]
#[path = "html_ingress_utf8_tests.rs"]
mod tests;
