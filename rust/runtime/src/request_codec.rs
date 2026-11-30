//! Decode supported wire codings through the existing bounded body sink.

use base64::{
    Engine, alphabet,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
};
use ferry_application::http::{
    body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
    body_policy::{ContentCoding, JsonCharset},
};
use flate2::{Decompress, FlushDecompress, Status};
use std::{borrow::Cow, io::Read};

pub(super) const MAX_WIRE_BYTES: usize = 128 * 1024;
const ZSTD_WINDOW_LOG: u32 = 20;

pub(super) struct RequestCodec {
    coding: ContentCoding,
    wire: Vec<u8>,
}

impl RequestCodec {
    /// Admit only the compressed representations installed by the common parser.
    pub(super) fn new(coding: ContentCoding) -> Result<Self, DecodeFailure> {
        if !matches!(
            coding,
            ContentCoding::Gzip
                | ContentCoding::Deflate
                | ContentCoding::Brotli
                | ContentCoding::Zstd
        ) {
            return Err(DecodeFailure);
        }
        Ok(Self {
            coding,
            wire: Vec::new(),
        })
    }
}

impl BodyDecoder for RequestCodec {
    /// Retain at most the transport's bounded compressed representation.
    fn feed(&mut self, input: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        if self.wire.len().saturating_add(input.len()) > MAX_WIRE_BYTES {
            return Err(DecodeFailure);
        }
        self.wire.extend_from_slice(input);
        Ok(())
    }

    /// Check end-of-stream integrity before releasing a complete representation.
    fn finish(self, sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        let mut input = self.wire.as_slice();
        match self.coding {
            ContentCoding::Brotli => {
                emit_reader(brotli_decompressor::Decompressor::new(input, 4096), sink)
            }
            ContentCoding::Zstd => {
                let mut reader =
                    zstd::stream::read::Decoder::new(input).map_err(|_| DecodeFailure)?;
                // bound the history independently of the decoded body limit
                reader
                    .window_log_max(ZSTD_WINDOW_LOG)
                    .map_err(|_| DecodeFailure)?;
                emit_reader(reader, sink)
            }
            ContentCoding::Deflate => {
                // node inflate consumes one zlib stream and ignores trailing bytes
                inflate(Decompress::new(true), input, sink)?;
                Ok(())
            }
            ContentCoding::Gzip => loop {
                // accept concatenated gzip members and zero-prefixed trailing padding
                input = inflate(Decompress::new_gzip(15), input, sink)?;
                if input.first().is_none_or(|byte| *byte == 0) {
                    return Ok(());
                }
            },
            _ => Err(DecodeFailure),
        }
    }
}

/// Keep stream output behind the same small fragments and decoded byte budget.
fn emit_reader(mut reader: impl Read, sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
    let mut bytes = [0; 4096];
    loop {
        let size = reader.read(&mut bytes).map_err(|_| DecodeFailure)?;
        if size == 0 {
            return Ok(());
        }
        sink.emit(&bytes[..size])?;
    }
}

/// Emit small fragments and require a complete member rather than accepting partial output.
fn inflate<'a>(
    mut decoder: Decompress,
    mut input: &'a [u8],
    sink: &mut DecodedChunks<'_>,
) -> Result<&'a [u8], DecodeFailure> {
    let mut bytes = [0; 4096];
    loop {
        let read_before = decoder.total_in();
        let written_before = decoder.total_out();
        let status = decoder.decompress(input, &mut bytes, FlushDecompress::None);
        let read = (decoder.total_in() - read_before) as usize;
        let written = (decoder.total_out() - written_before) as usize;
        input = input.get(read..).ok_or(DecodeFailure)?;
        // the existing decoded-byte limit wins over a later integrity failure
        if written > 0 {
            sink.emit(bytes.get(..written).ok_or(DecodeFailure)?)?;
        }
        if status.map_err(|_| DecodeFailure)? == Status::StreamEnd {
            return Ok(input);
        }
        // missing an end marker or footer must never return partial JSON
        if read == 0 && written == 0 {
            return Err(DecodeFailure);
        }
    }
}

/// Decode strict JSON shared by browser, ordinary and paid body owners.
pub(super) fn json_value(bytes: &[u8], charset: Option<&str>) -> Option<serde_json::Value> {
    json_value_with_charset(bytes, JsonCharset::from_label(charset)?)
}

/// Parse normalized metadata without lending request headers across effects.
pub(super) fn json_value_with_charset(
    bytes: &[u8],
    charset: JsonCharset,
) -> Option<serde_json::Value> {
    let text = decode_json_text(bytes, charset);
    // strict body-parser exposes only objects and arrays
    if text.is_empty() {
        return Some(serde_json::Value::Object(serde_json::Map::new()));
    }
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    (value.is_object() || value.is_array()).then_some(value)
}

/// Decode one admitted charset with iconv-compatible replacement and BOM handling.
pub(super) fn json_text<'a>(bytes: &'a [u8], charset: Option<&str>) -> Option<Cow<'a, str>> {
    Some(decode_json_text(bytes, JsonCharset::from_label(charset)?))
}

/// Decode bytes after common policy selects an exact Unicode codec.
fn decode_json_text(bytes: &[u8], charset: JsonCharset) -> Cow<'_, str> {
    let text = match charset {
        JsonCharset::Utf8 => {
            return String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes));
        }
        JsonCharset::Utf16 => utf16(bytes, big_endian(bytes, 2)),
        JsonCharset::Utf16Le => utf16(bytes, false),
        JsonCharset::Utf16Be => utf16(bytes, true),
        JsonCharset::Utf32 => utf32(bytes, big_endian(bytes, 4)),
        JsonCharset::Utf32Le => utf32(bytes, false),
        JsonCharset::Utf32Be => utf32(bytes, true),
        JsonCharset::Utf7 => utf7(bytes, b'+'),
        JsonCharset::Utf7Imap => utf7(bytes, b'&'),
    };
    Cow::Owned(
        text.strip_prefix('\u{feff}')
            .map(str::to_owned)
            .unwrap_or(text),
    )
}

/// Select byte order using the BOM then the installed scorer's first 100 code units.
fn big_endian(bytes: &[u8], width: usize) -> bool {
    match (width, bytes) {
        (2, [0xfe, 0xff, ..]) | (4, [0, 0, 0xfe, 0xff, ..]) => return true,
        (2, [0xff, 0xfe, ..]) | (4, [0xff, 0xfe, 0, 0, ..]) => return false,
        _ => {}
    }
    let mut score = 0i16;
    // prefer more ascii or bmp characters and fewer invalid utf-32 scalars
    for unit in bytes.chunks_exact(width).take(100) {
        match unit {
            [a, b] => {
                score += i16::from(*a == 0 && *b != 0) - i16::from(*a != 0 && *b == 0);
            }
            [a, b, c, d] => {
                score += i16::from(*a == 0 && *b == 0 && (*c != 0 || *d != 0))
                    - i16::from(*a != 0 || *b > 0x10)
                    - i16::from((*a != 0 || *b != 0) && *c == 0 && *d == 0)
                    + i16::from(*d != 0 || *c > 0x10);
            }
            _ => unreachable!("supported unicode unit width"),
        }
    }
    score > 0
}

/// Decode complete utf-16 units and discard the same odd trailing byte as iconv.
fn utf16(bytes: &[u8], big: bool) -> String {
    char::decode_utf16(bytes.as_chunks::<2>().0.iter().map(|unit| {
        if big {
            u16::from_be_bytes(*unit)
        } else {
            u16::from_le_bytes(*unit)
        }
    }))
    .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
    .collect()
}

/// Decode complete utf-32 units with a finite replacement for invalid scalars.
fn utf32(bytes: &[u8], big: bool) -> String {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|unit| {
            let code = if big {
                u32::from_be_bytes(*unit)
            } else {
                u32::from_le_bytes(*unit)
            };
            char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER)
        })
        .collect()
}

/// Decode iconv's two legacy UTF-7 shift alphabets without reading beyond the admitted body.
fn utf7(mut bytes: &[u8], shift: u8) -> String {
    let decoder = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true)
            .with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    let mut text = String::new();
    // ascii runs and shifted utf-16 runs share the bounded decoded input
    while let Some((byte, tail)) = bytes.split_first() {
        bytes = tail;
        if *byte != shift {
            text.push(char::from(*byte & 0x7f));
            continue;
        }
        let count = bytes
            .iter()
            .take_while(|byte| {
                byte.is_ascii_alphanumeric()
                    || matches!(byte, b'+')
                    || **byte == if shift == b'+' { b'/' } else { b',' }
            })
            .count();
        let (encoded, rest) = bytes.split_at(count);
        bytes = rest.strip_prefix(b"-").unwrap_or(rest);
        if count == 0 && rest.starts_with(b"-") {
            text.push(char::from(shift));
        } else {
            // node base64 discards a solitary trailing digit
            let mut encoded = encoded[..count - usize::from(count % 4 == 1)].to_vec();
            for byte in &mut encoded {
                if *byte == b',' {
                    *byte = b'/';
                }
            }
            if let Ok(decoded) = decoder.decode(encoded) {
                text.push_str(&utf16(&decoded, true));
            }
        }
    }
    text
}
