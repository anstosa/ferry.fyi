//! Replay a bounded Node `String(Number)` witness against the Rust formatter.

use js_number_text::number_to_string;
use std::collections::HashSet;
use std::io::{self, Read};
use std::num::FpCategory;
use std::process::ExitCode;

const MAX_WITNESS_BYTES: usize = 1024 * 1024;
const MIN_CASES: usize = 12_000;
const MAX_CASES: usize = 18_000;
const MAX_TEXT_BYTES: usize = 32;
type ReplayResult<T> = Result<T, String>;

#[derive(Default, Debug, Eq, PartialEq)]
struct Counts {
    cases: usize,
    nan: usize,
    infinite: usize,
    zero: usize,
    subnormal: usize,
    normal: usize,
    fixed: usize,
    scientific: usize,
    special: usize,
}

// decode one canonical lowercase hexadecimal digit
fn hex_digit(byte: u8) -> Option<u64> {
    match byte {
        b'0'..=b'9' => Some(u64::from(byte - b'0')),
        b'a'..=b'f' => Some(u64::from(byte - b'a' + 10)),
        _ => None,
    }
}

// decode exactly one lowercase sixteen-digit bit pattern
fn bits(field: &[u8], case_index: usize) -> ReplayResult<u64> {
    // reject aliases and malformed widths before accumulating the value
    if field.len() != 16 {
        return Err(format!("case {case_index}: invalid bit pattern"));
    }
    let mut value = 0u64;
    // retain all leading zeroes while rejecting uppercase spellings
    for byte in field {
        value = (value << 4)
            | hex_digit(*byte).ok_or_else(|| format!("case {case_index}: invalid bit pattern"))?;
    }
    Ok(value)
}

// admit only bounded ascii characters used by node number spellings
fn valid_text(field: &[u8]) -> bool {
    !field.is_empty()
        && field.len() <= MAX_TEXT_BYTES
        && field.iter().all(|byte| {
            byte.is_ascii_digit()
                || matches!(
                    byte,
                    b'.' | b'+'
                        | b'-'
                        | b'e'
                        | b'N'
                        | b'a'
                        | b'I'
                        | b'n'
                        | b'f'
                        | b'i'
                        | b't'
                        | b'y'
                )
        })
}

// count the exact ieee class represented by one bit pattern
fn count_class(counts: &mut Counts, value: f64) {
    match value.classify() {
        FpCategory::Nan => counts.nan += 1,
        FpCategory::Infinite => counts.infinite += 1,
        FpCategory::Zero => counts.zero += 1,
        FpCategory::Subnormal => counts.subnormal += 1,
        FpCategory::Normal => counts.normal += 1,
    }
}

// count the spelling family after exact candidate comparison
fn count_spelling(counts: &mut Counts, value: f64, text: &str) {
    // nonfinite values have node keywords rather than decimal notation
    if !value.is_finite() {
        counts.special += 1;
    } else if text.as_bytes().contains(&b'e') {
        counts.scientific += 1;
    } else {
        counts.fixed += 1;
    }
}

// compare one observed node spelling and its independent float roundtrip
fn compare(bits: u64, expected: &[u8], case_index: usize) -> ReplayResult<()> {
    let value = f64::from_bits(bits);
    let actual = number_to_string(value)
        .map_err(|_| format!("case {case_index} bits {bits:016x}: formatter failed"))?;
    // exact bytes are the primary compatibility contract
    if actual.as_str().as_bytes() != expected {
        return Err(format!("case {case_index} bits {bits:016x}: text differs"));
    }
    // nan payloads and signed zero cannot roundtrip through node text identity
    if !value.is_nan() && value != 0.0 {
        let reparsed = actual
            .as_str()
            .parse::<f64>()
            .map_err(|_| format!("case {case_index} bits {bits:016x}: text did not parse"))?;
        // preserve the exact nonzero ieee value as an independent extra check
        if reparsed.to_bits() != bits {
            return Err(format!(
                "case {case_index} bits {bits:016x}: text did not roundtrip"
            ));
        }
    }
    Ok(())
}

// replay every strictly framed unique witness row
fn replay(input: &[u8]) -> ReplayResult<Counts> {
    let body = input
        .strip_suffix(b"\n")
        .ok_or_else(|| "missing final terminator".to_owned())?;
    // a second final newline would introduce an empty replay case
    if body.ends_with(b"\n") {
        return Err("empty trailing record".to_owned());
    }
    let mut seen = HashSet::with_capacity(MAX_CASES);
    let mut counts = Counts::default();
    // parse and compare the complete bounded input in witness order
    for (offset, record) in body.split(|byte| *byte == b'\n').enumerate() {
        let case_index = offset + 1;
        // bound retained identities before attempting another candidate call
        if counts.cases == MAX_CASES {
            return Err("excessive number cases".to_owned());
        }
        let mut fields = record.split(|byte| *byte == b'\t');
        let bit_field = fields
            .next()
            .ok_or_else(|| format!("case {case_index}: invalid record"))?;
        let expected = fields
            .next()
            .ok_or_else(|| format!("case {case_index}: invalid record"))?;
        // require exactly two fields without accepting hidden suffixes
        if fields.next().is_some() || !valid_text(expected) {
            return Err(format!("case {case_index}: invalid record"));
        }
        let raw_bits = bits(bit_field, case_index)?;
        // duplicated bit patterns could conceal a missing observed value
        if !seen.insert(raw_bits) {
            return Err(format!(
                "case {case_index} bits {raw_bits:016x}: duplicate bit pattern"
            ));
        }
        compare(raw_bits, expected, case_index)?;
        let value = f64::from_bits(raw_bits);
        let expected = std::str::from_utf8(expected)
            .map_err(|_| format!("case {case_index}: invalid record"))?;
        count_class(&mut counts, value);
        count_spelling(&mut counts, value, expected);
        counts.cases += 1;
    }
    // require the agreed corpus scale after consuming every complete row
    if counts.cases < MIN_CASES {
        return Err(format!(
            "insufficient number cases: expected {MIN_CASES}..={MAX_CASES}, received {}",
            counts.cases
        ));
    }
    Ok(counts)
}

// read one capped witness without accepting a truncated prefix
fn run() -> ReplayResult<Counts> {
    let mut input = Vec::new();
    io::stdin()
        .take((MAX_WITNESS_BYTES + 1) as u64)
        .read_to_end(&mut input)
        .map_err(|_| "witness read failed".to_owned())?;
    // the overflow byte distinguishes complete evidence from truncation
    if input.len() > MAX_WITNESS_BYTES {
        return Err("witness exceeds input cap".to_owned());
    }
    replay(&input)
}

// print only aggregate synthetic coverage after exact comparisons
fn main() -> ExitCode {
    match run() {
        Ok(counts) => {
            println!(
                "matched {} JS number strings: {} NaN, {} infinite, {} zero, {} subnormal, {} normal; spellings {} fixed, {} scientific, {} special",
                counts.cases,
                counts.nan,
                counts.infinite,
                counts.zero,
                counts.subnormal,
                counts.normal,
                counts.fixed,
                counts.scientific,
                counts.special
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("JS number replay failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    // reject a truncated final row before reporting corpus coverage
    fn rejects_truncated_input() {
        assert_eq!(
            replay(b"3ff0000000000000\t1").unwrap_err(),
            "missing final terminator"
        );
    }

    #[test]
    // reject an observed spelling mutation with synthetic diagnostics
    fn rejects_mutated_text() {
        assert_eq!(
            replay(b"3ff0000000000000\t2\n").unwrap_err(),
            "case 1 bits 3ff0000000000000: text differs"
        );
    }

    #[test]
    // reject repeated bit identities before accepting duplicate evidence
    fn rejects_duplicate_bits() {
        assert_eq!(
            replay(b"3ff0000000000000\t1\n3ff0000000000000\t1\n").unwrap_err(),
            "case 2 bits 3ff0000000000000: duplicate bit pattern"
        );
    }

    #[test]
    // reject uppercase hexadecimal aliases in the witness identity
    fn rejects_invalid_bits() {
        assert_eq!(
            replay(b"3FF0000000000000\t1\n").unwrap_err(),
            "case 1: invalid bit pattern"
        );
    }
}
