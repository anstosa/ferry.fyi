//! Compare raw Rust lexical events and final no-wrap text with the pinned Node witness.

use html_native_formatter::{Error as FormatError, Limits, format_lexed};
use html_native_lexer::{self as lexer, Event as LexicalEvent};
use html_nowrap_document::{self as document, Error as DocumentError};
use html_nowrap_layout::{self as layout, Mode};
use html_text_stack as stack;
use std::collections::HashSet;
use std::io::{self, Read};

const MAX_WITNESS: usize = 256 * 1024;
const MAX_SOURCE: usize = 8 * 1024;
const MAX_EVENTS: usize = 1024;
const MAX_ATTRIBUTES: usize = 512;
const MAX_RETAINED: usize = 128 * 1024;
type TestResult<T> = Result<T, Box<dyn std::error::Error>>;

enum ExpectedEvent {
    Name(String),
    EndOpen {
        slash: bool,
        attributes: Vec<(String, String)>,
    },
    End(String),
    Text(String),
    Comment,
    Directive,
    Eof,
}

enum ExpectedOutput {
    Text(String, String),
    MarkerError,
}

struct Case<'a> {
    label: &'a str,
    source: String,
    events: Vec<ExpectedEvent>,
    output: Option<ExpectedOutput>,
}

// decode one canonical lowercase hexadecimal digit
fn nibble(byte: u8) -> Result<u8, &'static str> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err("invalid hexadecimal digit"),
    }
}

// preserve exact valid UTF-8 bytes from one canonical fixture field
fn string(field: &str) -> TestResult<String> {
    // reject an incomplete final byte instead of accepting its prefix
    if !field.len().is_multiple_of(2) {
        return Err("invalid hexadecimal field length".into());
    }
    let bytes = field
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect::<Result<Vec<u8>, &'static str>>()?;
    Ok(String::from_utf8(bytes)?)
}

// decode complete ordered effective attribute pairs only
fn attributes(fields: &[&str]) -> TestResult<Vec<(String, String)>> {
    // each pair contributes two fields under the independent attribute cap
    if !fields.len().is_multiple_of(2) || fields.len() / 2 > MAX_ATTRIBUTES {
        return Err("invalid effective attribute list".into());
    }
    fields
        .chunks_exact(2)
        .map(|pair| Ok((string(pair[0])?, string(pair[1])?)))
        .collect()
}

// admit only the normalized lexical vocabulary exposed by the raw witness
fn expected_event(fields: &[&str]) -> TestResult<ExpectedEvent> {
    Ok(match fields {
        ["N", name] => ExpectedEvent::Name(string(name)?),
        ["S", slash, attrs @ ..] => ExpectedEvent::EndOpen {
            slash: match *slash {
                "0" => false,
                "1" => true,
                _ => return Err("invalid slash flag".into()),
            },
            attributes: attributes(attrs)?,
        },
        ["E", name] => ExpectedEvent::End(string(name)?),
        ["T", text] => ExpectedEvent::Text(string(text)?),
        ["B", "c"] => ExpectedEvent::Comment,
        ["B", "d"] => ExpectedEvent::Directive,
        ["Z"] => ExpectedEvent::Eof,
        _ => return Err("unrecognized lexical record".into()),
    })
}

// compare one actual lexical event without exposing source or decoded bytes
fn same_event(
    expected: &ExpectedEvent,
    actual: &LexicalEvent<'_>,
    actual_attributes: &[lexer::Attribute<'_>],
) -> bool {
    match (expected, actual) {
        (ExpectedEvent::Name(expected), LexicalEvent::Name(actual))
        | (ExpectedEvent::End(expected), LexicalEvent::End(actual))
        | (ExpectedEvent::Text(expected), LexicalEvent::Text(actual)) => {
            expected == actual.as_ref()
        }
        (
            ExpectedEvent::EndOpen {
                slash: expected_slash,
                attributes: expected_attributes,
            },
            LexicalEvent::EndOpen {
                slash,
                attributes: range,
            },
        ) => {
            // reject ranges outside the candidate's flat attribute arena
            let Some(actual) = actual_attributes.get(range.clone()) else {
                return false;
            };
            expected_slash == slash
                && expected_attributes.len() == actual.len()
                && expected_attributes.iter().zip(actual).all(
                    |((expected_name, expected_value), actual)| {
                        expected_name == actual.name.as_ref()
                            && expected_value == actual.value.as_ref()
                    },
                )
        }
        (ExpectedEvent::Comment, LexicalEvent::Comment)
        | (ExpectedEvent::Directive, LexicalEvent::Directive)
        | (ExpectedEvent::Eof, LexicalEvent::Eof) => true,
        _ => false,
    }
}

// keep all stage limits explicit and larger than the bounded witness case
fn limits(source_bytes: usize) -> Limits {
    Limits {
        lexer: lexer::Limits {
            input_bytes: source_bytes,
            events: MAX_EVENTS,
            attributes: MAX_ATTRIBUTES,
            retained_bytes: MAX_RETAINED,
        },
        postlexical: html_formatter_postlexical::Limits {
            stack: stack::Limits {
                tokens: MAX_EVENTS,
                input_bytes: MAX_RETAINED,
                callbacks: MAX_EVENTS * 2,
                open_tags: MAX_EVENTS,
                foreign_contexts: MAX_EVENTS,
            },
            tree: html_formatter_home_tree::Limits {
                events: MAX_EVENTS * 2,
                nodes: MAX_EVENTS,
                bytes: MAX_RETAINED,
                attributes: MAX_ATTRIBUTES,
                depth: MAX_EVENTS,
            },
        },
        document: document::Limits {
            visits: MAX_EVENTS * 2,
            depth: MAX_EVENTS,
            layout: layout::Limits {
                events: MAX_EVENTS * 4,
                input_bytes: MAX_RETAINED,
                output_bytes: MAX_RETAINED,
                depth: MAX_EVENTS,
            },
        },
    }
}

// compare independent lexical observations before either formatted output
fn compare(case: Case<'_>) -> TestResult<(usize, bool)> {
    let limits = limits(case.source.len());
    let lexed = lexer::tokenize(&case.source, limits.lexer)
        .map_err(|error| format!("{}: lexical error {error:?}", case.label))?;
    let actual_events = lexed.events();
    // equal output cannot excuse a missing or extra lexical event
    if actual_events.len() != case.events.len() {
        return Err(format!("{}: lexical event count differs", case.label).into());
    }
    let mut attribute_cursor = 0;
    for (index, (expected, actual)) in case.events.iter().zip(actual_events).enumerate() {
        // flat attribute ranges must be complete, ordered, and owned by one open
        if let LexicalEvent::EndOpen {
            attributes: range, ..
        } = actual
        {
            // reject overlaps, gaps, reversed ranges, and arena escapes
            if range.start != attribute_cursor || range.end < range.start {
                return Err(format!("{}: lexical attributes differ at {index}", case.label).into());
            }
            attribute_cursor = range.end;
        }
        // report only the inert label and bounded event position
        if !same_event(expected, actual, lexed.attributes()) {
            return Err(format!("{}: lexical event differs at {index}", case.label).into());
        }
    }
    // unreferenced attributes are observable lexical state, not formatter input
    if attribute_cursor != lexed.attributes().len() {
        return Err(format!("{}: lexical attribute count differs", case.label).into());
    }
    let output = case.output.ok_or("missing output record")?;
    let collapse = format_lexed(&lexed, Mode::Collapse, limits);
    let snapshot = format_lexed(&lexed, Mode::Snapshot, limits);
    let rejected = match output {
        ExpectedOutput::Text(expected_collapse, expected_snapshot) => {
            let collapse = collapse
                .map_err(|error| format!("{}: compact format error {error:?}", case.label))?;
            // compact output remains byte exact
            if collapse != expected_collapse {
                return Err(format!("{}: compact output differs", case.label).into());
            }
            let snapshot = snapshot
                .map_err(|error| format!("{}: snapshot format error {error:?}", case.label))?;
            // snapshot output remains byte exact
            if snapshot != expected_snapshot {
                return Err(format!("{}: snapshot output differs", case.label).into());
            }
            false
        }
        ExpectedOutput::MarkerError => {
            // require the exact document marker boundary in both modes
            let marker = |result: Result<String, FormatError>| {
                matches!(
                    result,
                    Err(FormatError::Document(DocumentError::InvalidListMarker))
                )
            };
            if !marker(collapse) || !marker(snapshot) {
                return Err(format!("{}: marker rejection differs", case.label).into());
            }
            true
        }
    };
    Ok((actual_events.len(), rejected))
}

// parse one bounded raw-source, lexical-event, and output witness
fn witness(input: &str) -> TestResult<(usize, usize, usize)> {
    let body = input.strip_suffix('\n').ok_or("missing final terminator")?;
    let mut active = None::<Case<'_>>;
    let mut labels = HashSet::new();
    let (mut cases, mut events, mut rejected) = (0, 0, 0);
    // process every record including malformed empty records
    for record in body.split('\n') {
        let fields: Vec<_> = record.split('\t').collect();
        match fields.as_slice() {
            ["CASE", label, source] if active.is_none() => {
                // labels are inert bounded diagnostics and case identities are unique
                if label.is_empty()
                    || label.len() > 64
                    || !label.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'
                    })
                    || !labels.insert(*label)
                {
                    return Err("invalid or duplicate witness label".into());
                }
                let source = string(source)?;
                // per-case source bounds are independent of the framing cap
                if source.len() > MAX_SOURCE {
                    return Err("raw source exceeds case cap".into());
                }
                active = Some(Case {
                    label,
                    source,
                    events: Vec::new(),
                    output: None,
                });
            }
            ["OUT", ..] | ["ERR", ..] => {
                let case = active.as_mut().ok_or("output outside case")?;
                // exactly one output record ends the lexical section
                if case.output.is_some() {
                    return Err("duplicate output record".into());
                }
                // output is legal only after the one terminal eof record
                if !matches!(case.events.last(), Some(ExpectedEvent::Eof)) {
                    return Err("output before lexical eof".into());
                }
                case.output = Some(match fields.as_slice() {
                    ["OUT", collapse, snapshot] => {
                        ExpectedOutput::Text(string(collapse)?, string(snapshot)?)
                    }
                    ["ERR", "roman-typeerror"] => ExpectedOutput::MarkerError,
                    _ => return Err("invalid output record".into()),
                });
            }
            ["END"] => {
                let (event_count, was_rejected) =
                    compare(active.take().ok_or("end outside case")?)?;
                cases += 1;
                events += event_count;
                rejected += usize::from(was_rejected);
            }
            _ => {
                let case = active.as_mut().ok_or("record outside case")?;
                // neither callbacks after output nor oversized lexical traces are admitted
                if case.output.is_some() || case.events.len() == MAX_EVENTS {
                    return Err("invalid or excessive lexical record".into());
                }
                // eof is terminal even when a malformed corpus adds another callback
                if matches!(case.events.last(), Some(ExpectedEvent::Eof)) {
                    return Err("lexical record after eof".into());
                }
                case.events.push(expected_event(&fields)?);
            }
        }
    }
    // never publish counts from an empty or truncated corpus
    if active.is_some() || cases == 0 {
        return Err("incomplete raw lexer witness".into());
    }
    Ok((cases, events, rejected))
}

// read only capped stdin and report stable aggregate counts
fn main() -> TestResult<()> {
    let mut input = Vec::new();
    io::stdin()
        .take((MAX_WITNESS + 1) as u64)
        .read_to_end(&mut input)?;
    // the overflow byte distinguishes the complete witness from a capped prefix
    if input.len() > MAX_WITNESS {
        return Err("witness exceeds input cap".into());
    }
    let (cases, events, rejected) = witness(std::str::from_utf8(&input)?)?;
    println!(
        "matched {cases} raw html documents, {events} lexical events and {rejected} marker errors"
    );
    Ok(())
}
