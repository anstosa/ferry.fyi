//! Replay the isolated installed-Node entity oracle against the Rust decoder.

#[path = "html_lexer_entities.rs"]
mod html_lexer_entities;

use html_lexer_entities::{Decoded, decode};
use std::io::{self, BufRead};

// decode one lowercase hexadecimal byte string without external crates
fn decode_hex(value: &str) -> Vec<u8> {
    // the oracle uses one dash for an empty input
    if value == "-" {
        return Vec::new();
    }
    assert!(value.len().is_multiple_of(2), "odd input hex length");
    let mut bytes = Vec::with_capacity(value.len() / 2);
    // parse exactly two ascii digits per source byte
    for chunk in value.as_bytes().chunks_exact(2) {
        let digits = std::str::from_utf8(chunk).expect("oracle hex is ascii");
        bytes.push(u8::from_str_radix(digits, 16).expect("oracle byte hex"));
    }
    bytes
}

// parse one optional hexadecimal unicode scalar
fn parse_scalar(value: &str) -> Option<char> {
    // one dash represents an absent scalar
    if value == "-" {
        return None;
    }
    let scalar = u32::from_str_radix(value, 16).expect("oracle scalar hex");
    Some(char::from_u32(scalar).expect("oracle scalar is valid unicode"))
}

// compare every tab record produced by the pinned Node implementation
fn main() {
    let stdin = io::stdin();
    let mut cases = 0usize;
    // keep line allocation bounded by the oracle runner's file-size cap
    for (line_index, line) in stdin.lock().lines().enumerate() {
        let line = line.expect("read oracle record");
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 5, "record {} field count", line_index + 1);
        let in_attribute = match fields[0] {
            "0" => false,
            "2" => true,
            _ => panic!("record {} decoding mode", line_index + 1),
        };
        let input_bytes = decode_hex(fields[1]);
        let input = std::str::from_utf8(&input_bytes).expect("oracle input is valid utf8");
        let expected = if fields[2] == "-" {
            assert_eq!(fields[3], "-");
            assert_eq!(fields[4], "-");
            None
        } else {
            Some(Decoded {
                consumed: fields[2].parse().expect("oracle consumed bytes"),
                first: parse_scalar(fields[3]).expect("oracle first scalar"),
                second: parse_scalar(fields[4]),
            })
        };
        let actual = decode(input, in_attribute);
        assert_eq!(
            actual,
            expected,
            "record {} mode={} input={input:?}",
            line_index + 1,
            fields[0]
        );
        cases += 1;
    }
    assert!(cases > 0, "oracle corpus is empty");
}
