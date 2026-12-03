//! Replay a bounded, static Node byte-decoding fixture on standard input.

use html_ingress_utf8::{DecodeLimits, HtmlByteSource, decode};
use std::io::{self, Read};
use std::process::ExitCode;

const MAX_WITNESS: usize = 64 * 1024;

// decode only the emitted lowercase fixture hexadecimal
fn nibble(byte: u8) -> Result<u8, &'static str> {
    // reject noncanonical spellings instead of masking fixture drift
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err("invalid hexadecimal"),
    }
}

// preserve every byte including empty fields
fn from_hex(field: &str) -> Result<Vec<u8>, &'static str> {
    let bytes = field.as_bytes();
    // no partial final byte is valid
    if !bytes.len().is_multiple_of(2) {
        return Err("odd hexadecimal");
    }
    bytes
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect()
}

// compare each exact node output with the matching source policy
fn replay(input: &str) -> Result<usize, Box<dyn std::error::Error>> {
    let body = input.strip_suffix('\n').ok_or("missing final terminator")?;
    let mut count = 0;
    // compare one received-byte vector and two outputs per record
    for line in body.split('\n') {
        let [name, raw, ticket, tide] = line.split('\t').collect::<Vec<_>>()[..] else {
            return Err("wrong fixture column count".into());
        };
        // labels are bounded inert diagnostics rather than decoded data
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            return Err("invalid vector label".into());
        }
        let bytes = from_hex(raw)?;
        // compare both policies without introducing a production capacity assumption
        for (source, expected) in [
            (HtmlByteSource::Wave2GoStdout, ticket),
            (HtmlByteSource::FetchBodyText, tide),
        ] {
            let expected = from_hex(expected)?;
            let actual = decode(
                &bytes,
                source,
                DecodeLimits {
                    received_bytes: bytes.len(),
                    text_bytes: expected.len(),
                },
            )
            .map_err(|error| format!("{name} {source:?}: adapter error {error:?}"))?;
            // compare exact UTF-8 bytes including any leading or interior marker
            if actual.as_bytes() != expected {
                return Err(format!("{name} {source:?}: reference bytes differ").into());
            }
        }
        count += 1;
    }
    Ok(count)
}

// reject oversized or invalid evidence before reporting success
fn run() -> Result<usize, Box<dyn std::error::Error>> {
    let mut input = Vec::new();
    io::stdin()
        .take((MAX_WITNESS + 1) as u64)
        .read_to_end(&mut input)
        .map_err(|_| "witness read failed")?;
    // read the overflow byte rather than accepting truncation
    if input.len() > MAX_WITNESS {
        return Err("witness exceeds cap".into());
    }
    replay(std::str::from_utf8(&input).map_err(|_| "witness is not UTF-8")?)
}

// preserve a distinct mismatch status for the fixture checker
fn main() -> ExitCode {
    // do not print decoded page content or a partial success result
    match run() {
        Ok(count) => {
            println!("matched {count} vectors for both HTML ingress paths");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
