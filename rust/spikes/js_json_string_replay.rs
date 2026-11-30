//! Replay bounded Node JSON-string witnesses against the Rust decoder.

use js_json_string::{Error, Limits, ProjectError, Projection, decode_token};
use std::collections::HashSet;
use std::io::{self, Read};
use std::process::ExitCode;

const MAX_WITNESS_BYTES: usize = 1024 * 1024;
const MAX_TOKEN_BYTES: usize = MAX_WITNESS_BYTES / 2;
const MAX_UNITS: usize = MAX_TOKEN_BYTES;
const MAX_OUTPUT_BYTES: usize = MAX_WITNESS_BYTES;
const MIN_CASES: usize = 2_048;
const MAX_CASES: usize = 8_192;
const MAX_NAME_BYTES: usize = 96;
type ReplayResult<T> = Result<T, String>;

#[derive(Default, Debug, Eq, PartialEq)]
struct Counts {
    cases: usize,
    valid: usize,
    invalid: usize,
    well_formed: usize,
    unpaired: usize,
}

enum Expected {
    Valid {
        units: Vec<u16>,
        lossy: Vec<u8>,
        well_formed: bool,
        quoted: Vec<u8>,
    },
    Invalid,
}

// decode one canonical lowercase hexadecimal digit
fn nibble(byte: u8) -> Option<u8> {
    // admit only the spelling emitted by the node oracle
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

// decode one bounded canonical hexadecimal byte field
fn bytes_from_hex(
    field: &str,
    allow_empty: bool,
    max_bytes: usize,
    case_index: usize,
    field_name: &str,
) -> ReplayResult<Vec<u8>> {
    let encoded = field.as_bytes();
    // reject missing required data, partial bytes, and excessive decoded storage
    if (!allow_empty && encoded.is_empty())
        || !encoded.len().is_multiple_of(2)
        || encoded.len() / 2 > max_bytes
    {
        return Err(format!("case {case_index}: invalid {field_name}"));
    }
    let mut decoded = Vec::new();
    decoded
        .try_reserve_exact(encoded.len() / 2)
        .map_err(|_| format!("case {case_index}: {field_name} allocation failed"))?;
    // retain every byte while rejecting uppercase and nonhexadecimal aliases
    for pair in encoded.chunks_exact(2) {
        let high =
            nibble(pair[0]).ok_or_else(|| format!("case {case_index}: invalid {field_name}"))?;
        let low =
            nibble(pair[1]).ok_or_else(|| format!("case {case_index}: invalid {field_name}"))?;
        decoded.push((high << 4) | low);
    }
    Ok(decoded)
}

// decode exact four-digit lowercase UTF-16 units
fn units_from_hex(field: &str, case_index: usize) -> ReplayResult<Vec<u16>> {
    let encoded = field.as_bytes();
    // each unit has exactly four digits and empty denotes the empty string
    if !encoded.len().is_multiple_of(4) || encoded.len() / 4 > MAX_UNITS {
        return Err(format!("case {case_index}: invalid UTF-16 units"));
    }
    let mut units = Vec::new();
    units
        .try_reserve_exact(encoded.len() / 4)
        .map_err(|_| format!("case {case_index}: UTF-16 allocation failed"))?;
    // accumulate each complete unit without normalizing surrogate values
    for digits in encoded.chunks_exact(4) {
        let mut unit = 0u16;
        // preserve leading zeroes while admitting only canonical digits
        for digit in digits {
            unit = (unit << 4)
                | u16::from(
                    nibble(*digit)
                        .ok_or_else(|| format!("case {case_index}: invalid UTF-16 units"))?,
                );
        }
        units.push(unit);
    }
    Ok(units)
}

// determine whether UTF-16 units contain only complete surrogate pairs
fn units_are_well_formed(units: &[u16]) -> bool {
    let mut index = 0;
    // inspect every unit while consuming valid pairs together
    while index < units.len() {
        let unit = units[index];
        // a high surrogate must have one adjacent low surrogate
        if (0xd800..=0xdbff).contains(&unit) {
            // reject a missing or nonlow second half
            if units
                .get(index + 1)
                .is_none_or(|next| !(0xdc00..=0xdfff).contains(next))
            {
                return false;
            }
            index += 2;
        // a low surrogate cannot begin a pair
        } else if (0xdc00..=0xdfff).contains(&unit) {
            return false;
        } else {
            index += 1;
        }
    }
    true
}

// admit bounded inert names used only in synthetic diagnostics
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':'))
}

// parse one complete expected projection without conflating empty data with a sentinel
fn expected(fields: &[&str], case_index: usize) -> ReplayResult<Expected> {
    let [status, units, lossy, well_formed, quoted] = fields else {
        return Err(format!("case {case_index}: invalid record"));
    };
    // invalid cases have no successful value projection
    if *status == "invalid" {
        // require every unavailable output to use the explicit sentinel
        if [*units, *lossy, *well_formed, *quoted]
            .into_iter()
            .any(|field| field != "-")
        {
            return Err(format!("case {case_index}: invalid sentinel fields"));
        }
        return Ok(Expected::Invalid);
    }
    // reject unknown status vocabulary before decoding output fields
    if *status != "ok" {
        return Err(format!("case {case_index}: invalid status"));
    }
    let units = units_from_hex(units, case_index)?;
    let lossy = bytes_from_hex(lossy, true, MAX_OUTPUT_BYTES, case_index, "lossy UTF-8")?;
    // node UTF-8 projection is always valid after surrogate replacement
    if std::str::from_utf8(&lossy).is_err() {
        return Err(format!("case {case_index}: invalid lossy UTF-8"));
    }
    let well_formed = match *well_formed {
        "0" => false,
        "1" => true,
        _ => return Err(format!("case {case_index}: invalid well-formed flag")),
    };
    // independently reject internally contradictory oracle metadata
    if units_are_well_formed(&units) != well_formed {
        return Err(format!("case {case_index}: inconsistent well-formed flag"));
    }
    let quoted = bytes_from_hex(quoted, false, MAX_OUTPUT_BYTES, case_index, "quoted UTF-8")?;
    // a quoted JSON string must itself be valid UTF-8
    if std::str::from_utf8(&quoted).is_err() {
        return Err(format!("case {case_index}: invalid quoted UTF-8"));
    }
    Ok(Expected::Valid {
        units,
        lossy,
        well_formed,
        quoted,
    })
}

// compare one oracle row with every stable string projection
fn compare(token: &str, expected: Expected, case_index: usize) -> ReplayResult<(bool, bool)> {
    let actual = decode_token(
        token,
        Limits {
            input_bytes: MAX_TOKEN_BYTES,
            units: MAX_UNITS,
        },
    );
    // invalid witnesses accept only lexical syntax rejection
    if matches!(expected, Expected::Invalid) {
        // resource limits and allocation failures are not syntax parity
        return match actual {
            Err(Error::Syntax { .. }) => Ok((false, false)),
            Ok(_) => Err(format!("case {case_index}: invalid token was accepted")),
            Err(_) => Err(format!(
                "case {case_index}: invalid token produced a nonsyntax error"
            )),
        };
    }
    let Expected::Valid {
        units,
        lossy,
        well_formed,
        quoted,
    } = expected
    else {
        return Err(format!("case {case_index}: unreachable expectation"));
    };
    let value = actual.map_err(|_| format!("case {case_index}: valid token was rejected"))?;
    let view = value.view();
    let actual_units: Vec<u16> = view.units().collect();
    // exact code units preserve escaped unpaired surrogates
    if actual_units != units {
        return Err(format!("case {case_index}: UTF-16 units differ"));
    }
    let actual_lossy = view
        .project(Projection::Lossy, MAX_OUTPUT_BYTES)
        .map_err(|_| format!("case {case_index}: lossy projection failed"))?;
    // compare bytes so empty strings and replacement characters remain exact
    if actual_lossy.as_bytes() != lossy {
        return Err(format!("case {case_index}: lossy UTF-8 differs"));
    }
    let strict = view.project(Projection::Strict, MAX_OUTPUT_BYTES);
    // strict projection succeeds exactly for well-formed UTF-16
    if well_formed {
        let strict = strict.map_err(|_| format!("case {case_index}: strict projection failed"))?;
        // strict and lossy output coincide when no surrogate is unpaired
        if strict.as_bytes() != lossy {
            return Err(format!("case {case_index}: strict UTF-8 differs"));
        }
    } else if !matches!(strict, Err(ProjectError::UnpairedSurrogate)) {
        return Err(format!(
            "case {case_index}: strict projection did not reject an unpaired surrogate"
        ));
    }
    let actual_quoted = view
        .quote(MAX_OUTPUT_BYTES)
        .map_err(|_| format!("case {case_index}: quoting failed"))?;
    // compare the complete JSON spelling including delimiters and escapes
    if actual_quoted.as_bytes() != quoted {
        return Err(format!("case {case_index}: quoted UTF-8 differs"));
    }
    Ok((true, well_formed))
}

// replay every unique strictly framed oracle row
fn replay(input: &[u8]) -> ReplayResult<Counts> {
    let text = std::str::from_utf8(input).map_err(|_| "witness is not UTF-8".to_owned())?;
    // reject alternate line endings rather than hiding carriage returns in fields
    if text.as_bytes().contains(&b'\r') {
        return Err("witness contains a carriage return".to_owned());
    }
    let body = text
        .strip_suffix('\n')
        .ok_or_else(|| "missing final terminator".to_owned())?;
    // reject empty witnesses and a second final terminator as explicit framing failures
    if body.is_empty() || body.ends_with('\n') {
        return Err("empty witness record".to_owned());
    }
    let mut names = HashSet::with_capacity(MAX_CASES);
    let mut counts = Counts::default();
    // process each complete row in oracle order
    for (offset, record) in body.split('\n').enumerate() {
        let case_index = offset + 1;
        // retain at most the agreed bounded number of unique identities
        if counts.cases == MAX_CASES {
            return Err("excessive string cases".to_owned());
        }
        let fields: Vec<_> = record.split('\t').collect();
        let [
            tag,
            name,
            token_hex,
            status,
            units,
            lossy,
            well_formed,
            quoted,
        ] = fields.as_slice()
        else {
            return Err(format!("case {case_index}: invalid record"));
        };
        // enforce the closed record tag and bounded unique diagnostic identity
        if *tag != "case" || !valid_name(name) || !names.insert(*name) {
            return Err(format!("case {case_index}: invalid or duplicate name"));
        }
        let token = bytes_from_hex(token_hex, true, MAX_TOKEN_BYTES, case_index, "input UTF-8")?;
        let token = std::str::from_utf8(&token)
            .map_err(|_| format!("case {case_index}: invalid input UTF-8"))?;
        let expected = expected(
            &[*status, *units, *lossy, *well_formed, *quoted],
            case_index,
        )?;
        let (valid, well_formed) = compare(token, expected, case_index)?;
        counts.cases += 1;
        counts.valid += usize::from(valid);
        counts.invalid += usize::from(!valid);
        counts.well_formed += usize::from(valid && well_formed);
        counts.unpaired += usize::from(valid && !well_formed);
    }
    // require the exhaustive surrogate corpus rather than a partial successful prefix
    if counts.cases < MIN_CASES {
        return Err(format!(
            "insufficient string cases: expected {MIN_CASES}..={MAX_CASES}, received {}",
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
    // keep witness payloads out of successful and failed output
    match run() {
        Ok(counts) => {
            println!(
                "matched {} JS string cases: {} valid ({} well-formed, {} unpaired), {} invalid",
                counts.cases, counts.valid, counts.well_formed, counts.unpaired, counts.invalid
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("JS string replay failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    // reject a truncated final row before candidate evaluation
    fn rejects_truncated_input() {
        assert_eq!(
            replay(b"case\ttruncated\t2222\tok\t\t\t1\t2222").unwrap_err(),
            "missing final terminator"
        );
    }

    #[test]
    // reject crlf framing instead of treating carriage return as oracle data
    fn rejects_crlf_input() {
        assert_eq!(
            replay(b"case\tcrlf\t2222\tok\t\t\t1\t2222\r\n").unwrap_err(),
            "witness contains a carriage return"
        );
    }

    #[test]
    // reject a hidden extra field before candidate evaluation
    fn rejects_extra_column() {
        assert_eq!(
            replay(b"case\textra\t2222\tok\t\t\t1\t2222\thidden\n").unwrap_err(),
            "case 1: invalid record"
        );
    }

    #[test]
    // reject uppercase hexadecimal aliases in the source identity
    fn rejects_noncanonical_input_hex() {
        assert_eq!(
            replay(b"case\tuppercase\t2A\tinvalid\t-\t-\t-\t-\n").unwrap_err(),
            "case 1: invalid input UTF-8"
        );
    }

    #[test]
    // reject output data attached to a syntax-error witness
    fn rejects_invalid_case_projection() {
        assert_eq!(
            replay(b"case\tsentinel\t22\tinvalid\t\t-\t-\t-\n").unwrap_err(),
            "case 1: invalid sentinel fields"
        );
    }
}
