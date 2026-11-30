//! Replay the installed converter's bounded synthetic event witness.

use html_nowrap_layout::{Event, Limits, Mode, render};
use std::io::{self, Read};

const MAX_WITNESS: usize = 64 * 1024;
const MAX_EVENTS: usize = 128;

enum OwnedEvent {
    Inline(String),
    Literal(String),
    Layout(Event<'static>),
}

impl OwnedEvent {
    // keep owned fixture text alive but borrow it for the layout call
    fn borrowed(&self) -> Event<'_> {
        match self {
            Self::Inline(value) => Event::Inline(value),
            Self::Literal(value) => Event::Literal(value),
            Self::Layout(event) => *event,
        }
    }
}

type TestResult<T> = Result<T, Box<dyn std::error::Error>>;

struct Case<'a> {
    label: &'a str,
    mode: Mode,
    output: String,
    events: Vec<OwnedEvent>,
}

// decode exactly one lowercase hexadecimal digit
fn nibble(byte: u8) -> Result<u8, &'static str> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err("noncanonical hexadecimal"),
    }
}

// preserve all input text bytes after canonical fixture validation
fn decode(field: &str) -> TestResult<String> {
    // reject incomplete bytes without silently truncating
    if !field.len().is_multiple_of(2) {
        return Err("incomplete hexadecimal byte".into());
    }
    let bytes = field
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect::<Result<Vec<u8>, &'static str>>()?;
    Ok(String::from_utf8(bytes)?)
}

// bound fixture line counts before they become layout events
fn gap(field: &str) -> TestResult<usize> {
    let value = field.parse::<usize>()?;
    // reject alternate spellings instead of silently accepting evidence drift
    if value > 64 || field != value.to_string() {
        return Err("invalid line break count".into());
    }
    Ok(value)
}

// admit only a small known witness grammar
fn event(fields: &[&str]) -> TestResult<OwnedEvent> {
    let command = match fields {
        ["I", text] => OwnedEvent::Inline(decode(text)?),
        ["L", text] => OwnedEvent::Literal(decode(text)?),
        ["B"] => OwnedEvent::Layout(Event::Break),
        ["O", leading, pre] => OwnedEvent::Layout(Event::Open {
            leading: gap(leading)?,
            pre: match *pre {
                "0" => false,
                "1" => true,
                _ => return Err("invalid pre flag".into()),
            },
        }),
        ["C", trailing] => OwnedEvent::Layout(Event::Close {
            trailing: gap(trailing)?,
        }),
        _ => return Err("unrecognized event record".into()),
    };
    Ok(command)
}

// compare a single output byte-for-byte with a fixed local budget
fn compare(case: Case<'_>) -> TestResult<()> {
    let events: Vec<_> = case.events.iter().map(OwnedEvent::borrowed).collect();
    let actual = render(
        &events,
        case.mode,
        Limits {
            events: MAX_EVENTS,
            input_bytes: MAX_WITNESS,
            output_bytes: MAX_WITNESS,
            depth: 16,
        },
    )
    .map_err(|error| format!("{}: layout error {error:?}", case.label))?;
    // report only the inert case label rather than source or rendered text
    if actual != case.output {
        return Err(format!("{}: reference output differs", case.label).into());
    }
    Ok(())
}

// require balanced complete cases and reject any unrecognized framing
fn replay(input: &str) -> TestResult<usize> {
    let records = input.strip_suffix('\n').ok_or("missing final terminator")?;
    let mut active = None::<Case<'_>>;
    let mut count = 0;
    // process every line including malformed empty records
    for line in records.split('\n') {
        let fields: Vec<_> = line.split('\t').collect();
        match fields.as_slice() {
            ["CASE", label, mode, expected] if active.is_none() => {
                // labels are bounded inert diagnostics
                if label.is_empty()
                    || label.len() > 64
                    || !label
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                {
                    return Err("invalid case label".into());
                }
                let mode = match *mode {
                    "collapse" => Mode::Collapse,
                    "snapshot" => Mode::Snapshot,
                    _ => return Err("invalid layout mode".into()),
                };
                active = Some(Case {
                    label,
                    mode,
                    output: decode(expected)?,
                    events: Vec::new(),
                });
            }
            ["END"] => {
                compare(active.take().ok_or("end without case")?)?;
                count += 1;
            }
            _ => {
                let case = active.as_mut().ok_or("event outside case")?;
                // keep decoded event storage bounded independently of wire size
                if case.events.len() == MAX_EVENTS {
                    return Err("too many fixture events".into());
                }
                case.events.push(event(&fields)?);
            }
        }
    }
    // never report success after an incomplete case or empty witness
    if active.is_some() || count == 0 {
        return Err("incomplete fixture witness".into());
    }
    Ok(count)
}

// read only the isolated fixture stdin and report the number of matched cases
fn main() -> TestResult<()> {
    let mut input = Vec::new();
    io::stdin()
        .take((MAX_WITNESS + 1) as u64)
        .read_to_end(&mut input)?;
    // the overflow byte distinguishes a full witness from truncation
    if input.len() > MAX_WITNESS {
        return Err("witness input exceeds limit".into());
    }
    let count = replay(std::str::from_utf8(&input)?)?;
    println!("matched {count} no-wrap layout cases");
    Ok(())
}
