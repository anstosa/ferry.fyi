//! Replay bounded OSPI school-break response witnesses against the Rust planner.

use ospi_school_breaks::{self as school_breaks, Limits};
use std::collections::HashSet;
use std::io::{self, Read};
use std::process::ExitCode;

const MAX_WITNESS_BYTES: usize = 64 * 1024;
const MAX_RESPONSE_BYTES: usize = 4 * 1024;
const MAX_DECODED_BYTES: usize = MAX_RESPONSE_BYTES * 3;
const MAX_CASES: usize = 64;
const MAX_RANGES: usize = 3;
const MAX_EVENTS: usize = 16 * 1024;
const MAX_ATTRIBUTES: usize = 8 * 1024;
const MAX_FORMAT_BYTES: usize = 256 * 1024;
type ReplayResult<T> = Result<T, Box<dyn std::error::Error>>;

struct ExpectedRange<'a> {
    kind: &'a str,
    source: &'a str,
    start: &'a str,
    end: &'a str,
}

enum Expected<'a> {
    Success {
        official_count: usize,
        ranges: Vec<ExpectedRange<'a>>,
    },
    MarkerError,
}

struct Case<'a> {
    label: &'a str,
    start_year: i32,
    body: Vec<u8>,
    expected: Option<Expected<'a>>,
}

// decode one canonical lowercase hexadecimal digit
fn nibble(byte: u8) -> Result<u8, &'static str> {
    // admit only the spelling emitted by the pinned witness
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err("invalid hexadecimal digit"),
    }
}

// decode one complete bounded raw response body
fn response_body(field: &str) -> ReplayResult<Vec<u8>> {
    // reject oversized or partial encodings before allocating decoded storage
    if field.len() > MAX_RESPONSE_BYTES * 2 || !field.len().is_multiple_of(2) {
        return Err("invalid or excessive response body".into());
    }
    let bytes = field
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect::<Result<Vec<_>, &'static str>>()?;
    Ok(bytes)
}

// parse one canonical signed decimal school-year start
fn start_year(field: &str) -> ReplayResult<i32> {
    let value = field
        .parse::<i32>()
        .map_err(|_| "invalid school-year start")?;
    // reject signs, leading zeroes, and other alternate decimal spellings
    if field != value.to_string() {
        return Err("noncanonical school-year start".into());
    }
    Ok(value)
}

// parse one canonical bounded official range count
fn official_count(field: &str) -> ReplayResult<usize> {
    let value = field
        .parse::<usize>()
        .map_err(|_| "invalid official range count")?;
    // selected school-break plans expose at most one range per known kind
    if field != value.to_string() || value > MAX_RANGES {
        return Err("noncanonical or excessive official range count".into());
    }
    Ok(value)
}

// recognize one canonical calendar date without interpreting witness payloads
fn iso_date(field: &str) -> bool {
    let bytes = field.as_bytes();
    // ordinary and expanded years use different fixed separator offsets
    let (year, month_at, day_at) = match bytes {
        [year @ .., b'-', _, _, b'-', _, _] if year.len() == 4 => {
            // ordinary years contain exactly four unsigned digits
            if !year.iter().all(u8::is_ascii_digit) {
                return false;
            }
            let Ok(year) = field[..4].parse::<i32>() else {
                return false;
            };
            (year, 5, 8)
        }
        [sign @ (b'+' | b'-'), year @ .., b'-', _, _, b'-', _, _] if year.len() == 6 => {
            // expanded years require all six magnitude digits and their canonical sign range
            if !year.iter().all(u8::is_ascii_digit) {
                return false;
            }
            let Ok(magnitude) = field[1..7].parse::<i32>() else {
                return false;
            };
            // apply the already validated explicit sign without normalization
            let year = if *sign == b'-' { -magnitude } else { magnitude };
            // four-digit years must not use the expanded spelling
            if (*sign == b'+' && year < 10_000) || (*sign == b'-' && magnitude == 0) {
                return false;
            }
            (year, 8, 11)
        }
        _ => return false,
    };
    // month and day fields retain exactly two decimal digits
    if !bytes[month_at..month_at + 2]
        .iter()
        .chain(&bytes[day_at..day_at + 2])
        .all(u8::is_ascii_digit)
    {
        return false;
    }
    let month = field[month_at..month_at + 2].parse::<u8>().ok();
    let day = field[day_at..day_at + 2].parse::<u8>().ok();
    // reject nonexistent calendar days independently of the candidate
    let last_day = match month {
        Some(1 | 3 | 5 | 7 | 8 | 10 | 12) => 31,
        Some(4 | 6 | 9 | 11) => 30,
        Some(2) => 28 + u8::from(year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)),
        _ => return false,
    };
    day.is_some_and(|day| (1..=last_day).contains(&day))
}

// admit only the planner's stable public range vocabulary
fn expected_range<'a>(fields: &[&'a str]) -> ReplayResult<ExpectedRange<'a>> {
    let [kind, source, start, end] = fields else {
        return Err("invalid range record".into());
    };
    // kinds are closed because the candidate exposes a closed enum
    if !matches!(*kind, "winter" | "mid-winter" | "spring") {
        return Err("invalid range kind".into());
    }
    // sources are closed because selection is all official or all generated
    if !matches!(*source, "ospi-school-breaks" | "generated-school-breaks") {
        return Err("invalid range source".into());
    }
    // dates must already use the candidate's public display shape
    if !iso_date(start) || !iso_date(end) {
        return Err("invalid range date".into());
    }
    Ok(ExpectedRange {
        kind,
        source,
        start,
        end,
    })
}

// keep every candidate stage bounded above the complete synthetic response case
fn limits() -> Limits {
    Limits {
        ingress: html_ingress_utf8::DecodeLimits {
            received_bytes: MAX_RESPONSE_BYTES,
            text_bytes: MAX_DECODED_BYTES,
        },
        formatter: html_native_formatter::Limits {
            lexer: html_native_lexer::Limits {
                input_bytes: MAX_DECODED_BYTES,
                events: MAX_EVENTS,
                attributes: MAX_ATTRIBUTES,
                retained_bytes: MAX_FORMAT_BYTES,
            },
            postlexical: html_formatter_postlexical::Limits {
                stack: html_text_stack::Limits {
                    tokens: MAX_EVENTS,
                    input_bytes: MAX_FORMAT_BYTES,
                    callbacks: MAX_EVENTS * 2,
                    open_tags: MAX_EVENTS,
                    foreign_contexts: MAX_EVENTS,
                },
                tree: html_formatter_home_tree::Limits {
                    events: MAX_EVENTS * 2,
                    nodes: MAX_EVENTS,
                    bytes: MAX_FORMAT_BYTES,
                    attributes: MAX_ATTRIBUTES,
                    depth: MAX_EVENTS,
                },
            },
            document: html_nowrap_document::Limits {
                visits: MAX_EVENTS * 2,
                depth: MAX_EVENTS,
                layout: html_nowrap_layout::Limits {
                    events: MAX_EVENTS * 4,
                    input_bytes: MAX_FORMAT_BYTES,
                    output_bytes: MAX_FORMAT_BYTES,
                    depth: MAX_EVENTS,
                },
            },
        },
        matches: MAX_EVENTS,
        unique_ranges: MAX_EVENTS,
    }
}

// require success rows to describe exactly one selected source policy
fn coherent_success(official_count: usize, ranges: &[ExpectedRange<'_>]) -> bool {
    // a successful plan always selects at least one and at most three kinds
    if ranges.is_empty() || ranges.len() > MAX_RANGES {
        return false;
    }
    // official selection publishes every selected range as official
    if official_count > 0 {
        return official_count == ranges.len()
            && ranges
                .iter()
                .all(|range| range.source == "ospi-school-breaks");
    }
    ranges
        .iter()
        .all(|range| range.source == "generated-school-breaks")
}

// compare one complete case without printing response or range payloads
fn compare(case: Case<'_>) -> ReplayResult<(usize, bool)> {
    let actual = school_breaks::plan_year(&case.body, case.start_year, limits());
    let expected = case.expected.ok_or("missing terminal expectation")?;
    // preserve the marker failure as a distinct exact boundary
    match expected {
        Expected::MarkerError => {
            // no other parser, formatter, or planning failure satisfies this witness
            if !matches!(
                actual,
                Err(school_breaks::Error::Formatter(
                    html_native_formatter::Error::Document(
                        html_nowrap_document::Error::InvalidListMarker
                    )
                ))
            ) {
                return Err(format!("{}: marker rejection differs", case.label).into());
            }
            Ok((0, true))
        }
        Expected::Success {
            official_count,
            ranges,
        } => {
            let actual =
                actual.map_err(|_| format!("{}: school-break planning failed", case.label))?;
            // counts and row cardinality must agree before any indexed comparison
            if actual.official_count != official_count || actual.ranges.len() != ranges.len() {
                return Err(format!("{}: school-break range count differs", case.label).into());
            }
            // compare the stable ordered public projection only
            for (index, (actual, expected)) in actual.ranges.iter().zip(&ranges).enumerate() {
                if actual.kind.as_str() != expected.kind
                    || actual.source.as_str() != expected.source
                    || actual.start.to_string() != expected.start
                    || actual.end.to_string() != expected.end
                {
                    return Err(format!("{}: range differs at {index}", case.label).into());
                }
            }
            Ok((ranges.len(), false))
        }
    }
}

// parse and replay one strictly framed multi-case witness
fn replay(input: &str) -> ReplayResult<(usize, usize, usize)> {
    let body = input.strip_suffix('\n').ok_or("missing final terminator")?;
    let mut active = None::<Case<'_>>;
    let mut labels = HashSet::new();
    let (mut cases, mut ranges, mut rejected) = (0usize, 0usize, 0usize);
    // process every record so empty and post-terminal records remain observable
    for record in body.split('\n') {
        let fields: Vec<_> = record.split('\t').collect();
        // framing decides which payload shape is legal at each point
        match fields.as_slice() {
            ["CASE", label, year, response] if active.is_none() => {
                // labels are bounded inert diagnostics and unique case identities
                if cases == MAX_CASES
                    || label.is_empty()
                    || label.len() > 64
                    || !label.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'
                    })
                    || !labels.insert(*label)
                {
                    return Err("invalid, duplicate, or excessive case label".into());
                }
                active = Some(Case {
                    label,
                    start_year: start_year(year)?,
                    body: response_body(response)?,
                    expected: None,
                });
            }
            ["COUNT", count] => {
                let case = active.as_mut().ok_or("count outside case")?;
                // one count record opens the ordered success range section
                if case.expected.is_some() {
                    return Err("duplicate or misplaced count record".into());
                }
                case.expected = Some(Expected::Success {
                    official_count: official_count(count)?,
                    ranges: Vec::new(),
                });
            }
            ["R", row @ ..] => {
                let case = active.as_mut().ok_or("range outside case")?;
                let expected = expected_range(row)?;
                let Some(Expected::Success { ranges, .. }) = case.expected.as_mut() else {
                    return Err("range before count or after error".into());
                };
                // cap rows and reject duplicate projections before comparison
                if ranges.len() == MAX_RANGES
                    || ranges.iter().any(|range| {
                        range.kind == expected.kind
                            && range.source == expected.source
                            && range.start == expected.start
                            && range.end == expected.end
                    })
                {
                    return Err("duplicate or excessive range record".into());
                }
                ranges.push(expected);
            }
            ["ERR", "roman-typeerror"] => {
                let case = active.as_mut().ok_or("error outside case")?;
                // errors are terminal alternatives to a success count and its rows
                if case.expected.is_some() {
                    return Err("duplicate or misplaced error record".into());
                }
                case.expected = Some(Expected::MarkerError);
            }
            ["END"] => {
                let case = active.take().ok_or("end outside case")?;
                // enforce source/count coherence before calling the candidate
                if let Some(Expected::Success {
                    official_count,
                    ranges,
                }) = case.expected.as_ref()
                    && !coherent_success(*official_count, ranges)
                {
                    return Err("incoherent success records".into());
                }
                let (range_count, was_rejected) = compare(case)?;
                cases += 1;
                ranges += range_count;
                rejected += usize::from(was_rejected);
            }
            _ => return Err("invalid witness record or framing".into()),
        }
    }
    // never publish counts from an empty or truncated witness
    if active.is_some() || cases == 0 {
        return Err("incomplete school-break witness".into());
    }
    Ok((cases, ranges, rejected))
}

// read capped UTF-8 framing and report only aggregate comparison counts
fn run() -> ReplayResult<(usize, usize, usize)> {
    let mut input = Vec::new();
    io::stdin()
        .take((MAX_WITNESS_BYTES + 1) as u64)
        .read_to_end(&mut input)
        .map_err(|_| "witness read failed")?;
    // the overflow byte distinguishes complete evidence from a truncated prefix
    if input.len() > MAX_WITNESS_BYTES {
        return Err("witness exceeds input cap".into());
    }
    replay(std::str::from_utf8(&input).map_err(|_| "witness is not UTF-8")?)
}

// retain a distinct nonzero status for malformed evidence or mismatches
fn main() -> ExitCode {
    // no failure path prints response bodies, dates, or expected rows
    match run() {
        Ok((cases, ranges, rejected)) => {
            println!(
                "matched {cases} OSPI school-year plans, {ranges} selected ranges and {rejected} marker errors"
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
