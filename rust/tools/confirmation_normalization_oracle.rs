//! Emit the Rust projection for inert local differential fixtures.

#![forbid(unsafe_code)]

use std::io::{self, BufRead, BufWriter, Write};

#[path = "../src/http/admin_confirmation_normalization.rs"]
mod normalization;

use normalization::normalize_confirmation_ascii;

/// Produce the exact result for each Unicode scalar, omitting rejections.
fn scalars(mut output: impl Write) -> io::Result<()> {
    let mut utf8 = [0; 4];
    // char rejects only the unpaired UTF-16 range
    for code in 0..=0x10_ffff {
        if let Some(character) = char::from_u32(code)
            && let Some(value) = normalize_confirmation_ascii(character.encode_utf8(&mut utf8))
        {
            writeln!(output, "{code:x}:\t{value}")?;
        }
    }
    output.flush()
}

/// Parse ASCII hex fixtures without reading the expected answer.
fn decode_hex(hex: &str) -> Vec<u8> {
    assert!(hex.is_ascii() && hex.len().is_multiple_of(2));
    (0..hex.len())
        .step_by(2)
        .map(|position| u8::from_str_radix(&hex[position..position + 2], 16).unwrap())
        .collect()
}

/// Compare real multi-scalar input, preserving empty output versus rejection.
fn corpus(input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    // the fixture driver passes only inputs, never expected output
    for line in input.lines() {
        let hex = line?;
        let decoded = decode_hex(&hex);
        let text = std::str::from_utf8(&decoded).expect("valid UTF-8 fixture");
        write!(output, "{hex}\t")?;
        if let Some(value) = normalize_confirmation_ascii(text) {
            // use hex so whitespace and empty values remain unambiguous
            for byte in value.as_bytes() {
                write!(output, "{byte:02x}")?;
            }
        } else {
            write!(output, "-")?;
        }
        writeln!(output)?;
    }
    output.flush()
}

/// Check one fixture mode without reading any environment or live input.
fn main() -> io::Result<()> {
    let output = BufWriter::new(io::stdout().lock());
    let mode = std::env::args().nth(1);
    match mode.as_deref() {
        Some("--scalars") => scalars(output),
        Some("--corpus") => corpus(io::stdin().lock(), output),
        _ => panic!("expected --scalars or --corpus"),
    }
}
