//! Replay the pinned Node string-number and tidal scalar observations.

use std::collections::HashSet;
use std::io::{self, Read};
use std::process::ExitCode;

const MAX_WITNESS: usize = 1024 * 1024;
const MAX_TEXT: usize = 4096;
const MAX_RECORDS: usize = 16_384;

#[derive(Default, Debug)]
struct Counts {
    number: usize,
    nan: usize,
    tide: usize,
}

// accept only canonical lowercase hex digits
fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

// recover one explicitly encoded utf8 fixture field under the record cap
fn text(field: &str) -> Result<String, &'static str> {
    let hex = field.as_bytes();
    // reject odd or excessive input without collecting it
    if hex.len() > 2 * MAX_TEXT || !hex.len().is_multiple_of(2) {
        return Err("invalid text field length");
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    // allow an explicitly empty string, but never an alternate hex spelling
    for pair in hex.chunks_exact(2) {
        let high = nibble(pair[0]).ok_or("invalid hex text")?;
        let low = nibble(pair[1]).ok_or("invalid hex text")?;
        bytes.push(high << 4 | low);
    }
    String::from_utf8(bytes).map_err(|_| "invalid utf8 fixture")
}

// compare the exact value including the sign of zero and a stable nan category
fn check_number(expected: &str, observed: f64) -> Result<(), &'static str> {
    // nan payload and sign are not the contract
    if expected == "nan" {
        return observed.is_nan().then_some(()).ok_or("expected nan");
    }
    // require exact binary64 hex and no alternative spelling of nan
    if expected.len() != 16 || !expected.bytes().all(|byte| nibble(byte).is_some()) {
        return Err("invalid binary64 field");
    }
    let bits = u64::from_str_radix(expected, 16).map_err(|_| "invalid binary64 field")?;
    // retain every bit for all finite/infinite non-nan comparisons
    if f64::from_bits(bits).is_nan() || bits != observed.to_bits() {
        return Err("binary64 mismatch");
    }
    Ok(())
}

// spell an observed decimal capture without a missing-value ambiguity
fn check_year(expected: &str, found: Option<u16>) -> bool {
    match found {
        Some(year) => expected == year.to_string(),
        None => expected == "-",
    }
}

// compare both digits by value and order, not by a substring search
fn check_pair(expected: &str, found: Option<(u8, u8)>) -> bool {
    match found {
        Some((left, right)) => expected == format!("{left}:{right}"),
        None => expected == "-",
    }
}

// verify a number or tidal observation independently of the reference values
fn compare(kind: &str, fields: &[&str], counts: &mut Counts) -> Result<(), &'static str> {
    match (kind, fields) {
        ("num", [input_hex, expected]) => {
            let input = text(input_hex)?;
            let result = js_string_number::coerce(&input, MAX_TEXT)
                .map_err(|_| "number parser rejected a bounded fixture")?;
            check_number(expected, result)?;
            counts.number += 1;
            counts.nan += usize::from(result.is_nan());
        }
        (
            "tide",
            [
                input_hex,
                pm,
                normalized_hex,
                year,
                date,
                clock,
                vessel,
                position,
            ],
        ) => {
            let input = text(input_hex)?;
            let normalized =
                wsf_tide_scalar::normalize(&input, MAX_TEXT).map_err(|_| "tidal text ceiling")?;
            let is_pm = match *pm {
                "0" => false,
                "1" => true,
                _ => return Err("invalid tide period"),
            };
            // compare lexical and structural scalars before numeric publication
            if normalized != text(normalized_hex)?
                || !check_year(year, wsf_tide_scalar::year(&normalized))
                || !check_pair(date, wsf_tide_scalar::month_day(&normalized))
                || !check_pair(clock, wsf_tide_scalar::clock(&normalized, is_pm))
                || *vessel != wsf_tide_scalar::vessel_id(&input).unwrap_or("-")
            {
                return Err("tidal capture mismatch");
            }
            let result = wsf_tide_scalar::vessel_position(&normalized, MAX_TEXT)
                .map_err(|_| "tidal number ceiling")?;
            match result {
                Some(result) => check_number(position, result)?,
                None => {
                    // whitespace-only input produces absence rather than zero
                    if *position != "-" {
                        return Err("expected missing vessel position");
                    }
                }
            }
            counts.tide += 1;
        }
        _ => return Err("invalid record kind or arity"),
    }
    Ok(())
}

// require unique stable labels for bounded deterministic fixture failures
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

// validate one complete tape, not a successful prefix
fn replay(input: &[u8]) -> Result<Counts, String> {
    // keep physical line and tab framing exact
    if input.is_empty()
        || input.len() > MAX_WITNESS
        || input.contains(&b'\r')
        || !input.ends_with(b"\n")
    {
        return Err("invalid witness framing".into());
    }
    let records = std::str::from_utf8(input)
        .map_err(|_| "invalid witness encoding")?
        .strip_suffix('\n')
        .ok_or("missing witness terminator")?;
    let mut names = HashSet::new();
    let mut counts = Counts::default();
    // constrain both record shape and total work
    for (index, record) in records.split('\n').enumerate() {
        // pre-admit field count before populating the small comparison array
        if index >= MAX_RECORDS || record.bytes().filter(|&byte| byte == b'\t').count() > 9 {
            return Err("excessive witness records or fields".into());
        }
        let fields: Vec<_> = record.split('\t').collect();
        let [kind, name, rest @ ..] = fields.as_slice() else {
            return Err(format!("record {}: missing label", index + 1));
        };
        // never substitute a prior value or compare a duplicate observation
        if !valid_name(name) || !names.insert((*kind, *name)) {
            return Err(format!("record {}: invalid or duplicate label", index + 1));
        }
        compare(kind, rest, &mut counts).map_err(|error| format!("case {name}: {error}"))?;
    }
    // both sets must contribute evidence
    if counts.number == 0 || counts.tide == 0 {
        return Err("incomplete witness classes".into());
    }
    Ok(counts)
}

// read one bounded fixture and print only its aggregate
fn run() -> Result<Counts, String> {
    let mut input = Vec::new();
    io::stdin()
        .take((MAX_WITNESS + 1) as u64)
        .read_to_end(&mut input)
        .map_err(|_| "witness read failed")?;
    replay(&input)
}

// fail the differential on any malformed expectation or mismatch
fn main() -> ExitCode {
    match run() {
        Ok(counts) => {
            println!(
                "matched {} JS string numbers ({} NaN) and {} WSF tidal scalar cases",
                counts.number, counts.nan, counts.tide
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("WSF scalar replay failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "num\tblank\t\t0000000000000000\ntide\tblank\t\t0\t\t-\t-\t-\t-\t-\n";

    // prove the minimum two-class fixture verifies empty-string semantics
    #[test]
    fn accepts_complete_tape() {
        let result = replay(GOOD.as_bytes()).unwrap();
        assert_eq!((result.number, result.tide, result.nan), (1, 1, 0));
    }

    // reject even one different sign or a noncanonical nan payload field
    #[test]
    fn rejects_incorrect_number_bits() {
        assert!(
            replay(
                GOOD.replace("0000000000000000", "8000000000000000")
                    .as_bytes()
            )
            .is_err()
        );
        assert!(check_number("7ff8000000000000", f64::NAN).is_err());
        assert!(check_number("nan", f64::NAN).is_ok());
    }

    // reject truncated, duplicated and malformed records
    #[test]
    fn rejects_malformed_tape() {
        // keep each negative distinct from a legitimate missing field
        for mutant in [
            GOOD.trim_end().to_owned(),
            GOOD.replace('\n', "\r\n"),
            GOOD.replace("blank\t\t0", "blank\t\t2"),
            GOOD.replace("blank\t\t0", "blank\tFF\t0"),
            format!("{GOOD}num\tblank\t\t0000000000000000\n"),
            "num\tblank\t\t0000000000000000\n".to_owned(),
        ] {
            assert!(replay(mutant.as_bytes()).is_err(), "{mutant:?}");
        }
    }
}
