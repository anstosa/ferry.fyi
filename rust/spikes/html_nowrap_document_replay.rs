//! Compare retained formatter trees with the installed converter's exact no-wrap bytes.

use html_formatter_home_tree::{Attribute, Event, Limits as TreeLimits, build};
use html_nowrap_document::{Error, Limits, format};
use html_nowrap_layout::{Limits as LayoutLimits, Mode};
use std::collections::HashSet;
use std::io::{self, Read};

const MAX_WITNESS: usize = 128 * 1024;
const MAX_PER_CASE: usize = 256;
type TestResult<T> = Result<T, Box<dyn std::error::Error>>;

enum OwnedEvent {
    Open(String, Vec<(String, String)>),
    Text(String),
    Other(Event<'static>),
}

struct Case<'a> {
    label: &'a str,
    events: Vec<OwnedEvent>,
    output: Option<Expected>,
}

enum Expected {
    Text(String, String),
    MarkerError,
}

// decode one canonical lowercase hexadecimal digit
fn nibble(byte: u8) -> Result<u8, &'static str> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err("invalid hexadecimal digit"),
    }
}

// preserve exact utf-8 bytes from one canonical fixture field
fn string(field: &str) -> TestResult<String> {
    // reject an incomplete byte without interpreting a prefix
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

// decode complete ordered attribute pairs only
fn attributes(fields: &[&str]) -> TestResult<Vec<(String, String)>> {
    // cap attribute fields separately from all case records
    if !fields.len().is_multiple_of(2) || fields.len() > MAX_PER_CASE {
        return Err("invalid effective attribute list".into());
    }
    fields
        .chunks_exact(2)
        .map(|pair| Ok((string(pair[0])?, string(pair[1])?)))
        .collect()
}

// admit only the actual handler callback vocabulary
fn event(fields: &[&str]) -> TestResult<OwnedEvent> {
    Ok(match fields {
        ["O", name, attrs @ ..] => OwnedEvent::Open(string(name)?, attributes(attrs)?),
        ["T", data] => OwnedEvent::Text(string(data)?),
        ["C"] => OwnedEvent::Other(Event::Close),
        ["B", "c"] => OwnedEvent::Other(Event::Comment),
        ["B", "d"] => OwnedEvent::Other(Event::Directive),
        ["Z"] => OwnedEvent::Other(Event::Eof),
        _ => return Err("unrecognized handler event".into()),
    })
}

// build one private tree and compare both application output modes
fn compare(case: Case<'_>) -> TestResult<()> {
    let views: Vec<_> = case
        .events
        .iter()
        .map(|event| {
            // borrow effective names and values only for their corresponding open
            match event {
                OwnedEvent::Open(_, attrs) => attrs
                    .iter()
                    .map(|(name, value)| Attribute { name, value })
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            }
        })
        .collect();
    let events: Vec<_> = case
        .events
        .iter()
        .zip(&views)
        .map(|(event, attributes)| match event {
            OwnedEvent::Open(name, _) => Event::Open { name, attributes },
            OwnedEvent::Text(data) => Event::Text(data),
            OwnedEvent::Other(event) => *event,
        })
        .collect();
    let tree = build(
        &events,
        TreeLimits {
            events: MAX_PER_CASE,
            nodes: MAX_PER_CASE,
            bytes: MAX_WITNESS,
            attributes: MAX_PER_CASE,
            depth: MAX_PER_CASE,
        },
    )
    .map_err(|error| format!("{}: tree build error {error:?}", case.label))?;
    let expected = case.output.ok_or("missing output record")?;
    let limits = Limits {
        visits: MAX_PER_CASE,
        depth: MAX_PER_CASE,
        layout: LayoutLimits {
            events: MAX_PER_CASE,
            input_bytes: MAX_WITNESS,
            output_bytes: MAX_WITNESS,
            depth: MAX_PER_CASE,
        },
    };
    let collapse = format(&tree, Mode::Collapse, limits);
    let snapshot = format(&tree, Mode::Snapshot, limits);
    match expected {
        Expected::Text(expected_collapse, expected_snapshot) => {
            let collapse = collapse
                .map_err(|error| format!("{}: compact format error {error:?}", case.label))?;
            // do not expose reference or candidate bytes in a mismatch diagnostic
            if collapse != expected_collapse {
                return Err(format!("{}: compact output differs", case.label).into());
            }
            let snapshot = snapshot
                .map_err(|error| format!("{}: snapshot format error {error:?}", case.label))?;
            // compare after the formatter's mode-specific final trim
            if snapshot != expected_snapshot {
                return Err(format!("{}: snapshot output differs", case.label).into());
            }
        }
        Expected::MarkerError => {
            // require the reference's formatter failure, not any unrelated bound
            if collapse != Err(Error::InvalidListMarker)
                || snapshot != Err(Error::InvalidListMarker)
            {
                return Err(format!("{}: marker rejection differs", case.label).into());
            }
        }
    }
    Ok(())
}

// parse one bounded callback corpus with exactly one output per case
fn witness(input: &str) -> TestResult<usize> {
    let body = input.strip_suffix('\n').ok_or("missing final terminator")?;
    let mut active = None::<Case<'_>>;
    let mut labels = HashSet::new();
    let mut cases = 0;
    // process every record including malformed empty records
    for record in body.split('\n') {
        let fields: Vec<_> = record.split('\t').collect();
        match fields.as_slice() {
            ["CASE", label] if active.is_none() => {
                // keep labels unique, inert and bounded for diagnostics
                if label.is_empty()
                    || label.len() > 64
                    || !label.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'
                    })
                    || !labels.insert(*label)
                {
                    return Err("invalid or duplicate witness label".into());
                }
                active = Some(Case {
                    label,
                    events: Vec::new(),
                    output: None,
                });
            }
            ["OUT", ..] | ["ERR", ..] => {
                let case = active.as_mut().ok_or("output outside case")?;
                // one output terminates the callback section
                if case.output.is_some() {
                    return Err("duplicate output record".into());
                }
                case.output = Some(match fields.as_slice() {
                    ["OUT", collapse, snapshot] => {
                        Expected::Text(string(collapse)?, string(snapshot)?)
                    }
                    ["ERR", "roman-typeerror"] => Expected::MarkerError,
                    _ => return Err("invalid output record".into()),
                });
            }
            ["END"] => {
                compare(active.take().ok_or("end outside case")?)?;
                cases += 1;
            }
            _ => {
                let case = active.as_mut().ok_or("record outside case")?;
                // callbacks may not follow the terminal output record
                if case.output.is_some() || case.events.len() == MAX_PER_CASE {
                    return Err("invalid or excessive callback record".into());
                }
                case.events.push(event(&fields)?);
            }
        }
    }
    // never report a prefix from an empty or truncated corpus
    if active.is_some() || cases == 0 {
        return Err("incomplete document witness".into());
    }
    Ok(cases)
}

// read only capped stdin and print one stable aggregate result
fn main() -> TestResult<()> {
    let mut input = Vec::new();
    io::stdin()
        .take((MAX_WITNESS + 1) as u64)
        .read_to_end(&mut input)?;
    // the overflow byte distinguishes a full witness from a capped prefix
    if input.len() > MAX_WITNESS {
        return Err("witness exceeds input cap".into());
    }
    let cases = witness(std::str::from_utf8(&input)?)?;
    println!("matched {cases} no-wrap documents in both application modes");
    Ok(())
}
