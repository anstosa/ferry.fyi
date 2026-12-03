//! Replay independently framed OSPI school-job effects against the Rust state machine.

use ospi_school_breaks::{self as school_breaks, Date};
use ospi_school_job::{
    Action, Answer, DayBounds, Effect, Error, Job, Limits, PacificCalendar, Window,
};
use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read};
use std::process::ExitCode;

const MAX_WITNESS_BYTES: usize = 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 4 * 1024;
const MAX_DECODED_BYTES: usize = MAX_RESPONSE_BYTES * 3;
const MAX_DAYS: usize = 7_000;
const MAX_CASES: usize = 128;
const MAX_YEARS: usize = 512;
const MAX_RANGES: usize = MAX_YEARS * 3;
const MAX_EVENT_ROWS: usize = MAX_RANGES;
const MAX_FORMAT_EVENTS: usize = 16 * 1024;
const MAX_ATTRIBUTES: usize = 8 * 1024;
const MAX_FORMAT_BYTES: usize = 256 * 1024;
type ReplayResult<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Default)]
struct Calendar {
    days: BTreeMap<Date, DayBounds>,
}

impl PacificCalendar for Calendar {
    // resolve only instants supplied by the independent timezone witness
    fn day(&self, date: Date) -> Option<DayBounds> {
        self.days.get(&date).copied()
    }
}

struct Cursor<'a> {
    records: Vec<&'a str>,
    next: usize,
}

impl<'a> Cursor<'a> {
    // consume one record without exposing its payload in an error
    fn fields(&mut self) -> ReplayResult<Vec<&'a str>> {
        let record = self.records.get(self.next).ok_or("truncated witness")?;
        self.next += 1;
        Ok(record.split('\t').collect())
    }

    // reject unconsumed trailing records after the final case
    fn exhausted(&self) -> bool {
        self.next == self.records.len()
    }
}

#[derive(Default)]
struct Counts {
    cases: usize,
    effects: usize,
    events: usize,
}

// parse a signed decimal only when its spelling is canonical
fn signed<T>(field: &str, description: &'static str) -> ReplayResult<T>
where
    T: std::str::FromStr + ToString,
{
    let value = field.parse::<T>().map_err(|_| description)?;
    // signs and leading zeroes would make independent rows ambiguous
    if field != value.to_string() {
        return Err(description.into());
    }
    Ok(value)
}

// parse an unsigned decimal only when its spelling is canonical
fn unsigned<T>(field: &str, description: &'static str) -> ReplayResult<T>
where
    T: std::str::FromStr + ToString,
{
    signed(field, description)
}

// validate one proleptic gregorian date independently of the candidate
fn date(year: i32, month: u8, day: u8) -> ReplayResult<Date> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + u8::from(leap),
        _ => return Err("invalid calendar date".into()),
    };
    // reject rollover spellings rather than normalizing them
    if !(1..=last).contains(&day) {
        return Err("invalid calendar date".into());
    }
    Ok(Date { year, month, day })
}

// decode one canonical lowercase hexadecimal digit
fn nibble(byte: u8) -> ReplayResult<u8> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err("invalid response encoding".into()),
    }
}

// decode one complete response body within the candidate ingress cap
fn response_body(field: &str) -> ReplayResult<Vec<u8>> {
    // reject an oversized or partial encoding before decoded allocation
    if field.len() > MAX_RESPONSE_BYTES * 2 || !field.len().is_multiple_of(2) {
        return Err("invalid or excessive response body".into());
    }
    field
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect()
}

// retain the same bounded school selector configuration as its direct replay
fn school_limits() -> school_breaks::Limits {
    school_breaks::Limits {
        ingress: html_ingress_utf8::DecodeLimits {
            received_bytes: MAX_RESPONSE_BYTES,
            text_bytes: MAX_DECODED_BYTES,
        },
        formatter: html_native_formatter::Limits {
            lexer: html_native_lexer::Limits {
                input_bytes: MAX_DECODED_BYTES,
                events: MAX_FORMAT_EVENTS,
                attributes: MAX_ATTRIBUTES,
                retained_bytes: MAX_FORMAT_BYTES,
            },
            postlexical: html_formatter_postlexical::Limits {
                stack: html_text_stack::Limits {
                    tokens: MAX_FORMAT_EVENTS,
                    input_bytes: MAX_FORMAT_BYTES,
                    callbacks: MAX_FORMAT_EVENTS * 2,
                    open_tags: MAX_FORMAT_EVENTS,
                    foreign_contexts: MAX_FORMAT_EVENTS,
                },
                tree: html_formatter_home_tree::Limits {
                    events: MAX_FORMAT_EVENTS * 2,
                    nodes: MAX_FORMAT_EVENTS,
                    bytes: MAX_FORMAT_BYTES,
                    attributes: MAX_ATTRIBUTES,
                    depth: MAX_FORMAT_EVENTS,
                },
            },
            document: html_nowrap_document::Limits {
                visits: MAX_FORMAT_EVENTS * 2,
                depth: MAX_FORMAT_EVENTS,
                layout: html_nowrap_layout::Limits {
                    events: MAX_FORMAT_EVENTS * 4,
                    input_bytes: MAX_FORMAT_BYTES,
                    output_bytes: MAX_FORMAT_BYTES,
                    depth: MAX_FORMAT_EVENTS,
                },
            },
        },
        matches: MAX_FORMAT_EVENTS,
        unique_ranges: MAX_FORMAT_EVENTS,
    }
}

// keep every state-machine collection bounded above the complete oracle corpus
fn limits() -> Limits {
    Limits {
        years: MAX_YEARS,
        ranges: MAX_RANGES,
        school: school_limits(),
    }
}

// parse a unique ordered list of school-year starts
fn years(field: &str) -> ReplayResult<Vec<i32>> {
    // the dash is the sole spelling for an empty selection
    if field == "-" {
        return Ok(Vec::new());
    }
    let mut years = Vec::new();
    // each component remains observable for order and duplicate checks
    for component in field.split(',') {
        let year = signed::<i32>(component, "invalid school-year list")?;
        // the TypeScript source supplies a sorted set of school-year starts
        if years.last().is_some_and(|prior| *prior >= year) || years.len() == MAX_YEARS {
            return Err("invalid or excessive school-year list".into());
        }
        years.push(year);
    }
    Ok(years)
}

// parse and insert every independently computed Pacific day bound
fn calendar(cursor: &mut Cursor<'_>) -> ReplayResult<Calendar> {
    let mut calendar = Calendar::default();
    // day rows form one header section terminated by the cases marker
    loop {
        let fields = cursor.fields()?;
        match fields.as_slice() {
            ["CASES"] => break,
            ["DAY", year, month, day, start, end] => {
                // cap retained timezone rows before inserting another bound
                if calendar.days.len() == MAX_DAYS {
                    return Err("excessive calendar rows".into());
                }
                let key = date(
                    signed(year, "invalid calendar year")?,
                    unsigned(month, "invalid calendar month")?,
                    unsigned(day, "invalid calendar day")?,
                )?;
                let bounds = DayBounds {
                    start_ms: signed(start, "invalid day start")?,
                    end_ms: signed(end, "invalid day end")?,
                };
                // every day must describe one second-aligned inclusive interval exactly once
                if bounds.start_ms >= bounds.end_ms
                    || bounds.start_ms.rem_euclid(1000) != 0
                    || bounds.end_ms.rem_euclid(1000) != 999
                    || calendar.days.insert(key, bounds).is_some()
                {
                    return Err("invalid or duplicate calendar row".into());
                }
            }
            _ => return Err("invalid calendar framing".into()),
        }
    }
    // a timezone witness without any resolved day cannot validate event instants
    if calendar.days.is_empty() {
        return Err("empty calendar witness".into());
    }
    Ok(calendar)
}

// compare a stable event projection without retaining or printing witness fields
fn event(actual: &ospi_school_job::Event, fields: &[&str]) -> ReplayResult<()> {
    let [
        "EVENT",
        starts_at,
        ends_at,
        event_type,
        location,
        pressure,
        source,
        source_id,
        title,
    ] = fields
    else {
        return Err("invalid event record".into());
    };
    let expected_pressure = pressure
        .parse::<f64>()
        .map_err(|_| "invalid event pressure")?;
    // alternate floating spellings and nonfinite values are not oracle projections
    if !expected_pressure.is_finite() || *pressure != expected_pressure.to_string() {
        return Err("noncanonical event pressure".into());
    }
    // compare the exact persistence input contract in its declared field order
    if actual.starts_at != signed(starts_at, "invalid event start")?
        || actual.ends_at != signed(ends_at, "invalid event end")?
        || actual.event_type != *event_type
        || actual.location != *location
        || actual.pressure.to_bits() != expected_pressure.to_bits()
        || actual.source.as_str() != *source
        || actual.source_id != *source_id
        || actual.title != *title
    {
        return Err("event projection differs".into());
    }
    Ok(())
}

// map only the explicitly witnessed external and exact marker failures
fn error_class(error: &Error) -> Option<&'static str> {
    match error {
        Error::External(Effect::Fetch) => Some("fetch"),
        Error::External(Effect::Cleanup) => Some("cleanup"),
        Error::External(Effect::Persist) => Some("persist"),
        Error::Selection(school_breaks::Error::Formatter(
            html_native_formatter::Error::Document(html_nowrap_document::Error::InvalidListMarker),
        )) => Some("formatter"),
        _ => None,
    }
}

// consume one exact failed terminal and its case delimiter
fn failed(cursor: &mut Cursor<'_>, error: &Error) -> ReplayResult<()> {
    let fields = cursor.fields()?;
    let ["FINAL", "err", expected] = fields.as_slice() else {
        return Err("missing failed terminal".into());
    };
    // unrelated selection and internal failures must never satisfy a broad class
    if error_class(error) != Some(*expected) {
        return Err("job failure class differs".into());
    }
    end(cursor)
}

// consume the sole legal per-case delimiter
fn end(cursor: &mut Cursor<'_>) -> ReplayResult<()> {
    let fields = cursor.fields()?;
    // reject terminal alternatives or payload after the final record
    if fields.as_slice() != ["END"] {
        return Err("missing case terminator".into());
    }
    Ok(())
}

// replay one state machine through all oracle-supplied effect answers
fn case(
    cursor: &mut Cursor<'_>,
    calendar: &Calendar,
    fields: &[&str],
    counts: &mut Counts,
) -> ReplayResult<()> {
    let ["CASE", _label, from, to, selected_years] = fields else {
        return Err("invalid case record".into());
    };
    let selected_years = years(selected_years)?;
    let window = Window {
        from_ms: signed(from, "invalid window start")?,
        to_ms: signed(to, "invalid window end")?,
    };
    let mut job = Job::new(&selected_years, window, calendar, limits())
        .map_err(|_| "job initialization failed")?;
    // every iteration consumes one effect record or one terminal
    loop {
        match job.action() {
            Action::Fetch { year, url, accept } => {
                let expected = cursor.fields()?;
                counts.effects += 1;
                match expected.as_slice() {
                    [
                        "FETCH",
                        expected_year,
                        expected_url,
                        expected_accept,
                        status,
                        body,
                    ] => {
                        // request metadata is part of the no-I/O job contract
                        if year != signed(expected_year, "invalid fetch year")?
                            || url != *expected_url
                            || accept != *expected_accept
                        {
                            return Err("fetch action differs".into());
                        }
                        let body = response_body(body)?;
                        let result = job.accept(Answer::Response {
                            status: unsigned(status, "invalid fetch status")?,
                            body: &body,
                        });
                        // a candidate error must be followed by its exact terminal
                        if let Err(error) = result {
                            failed(cursor, &error)?;
                            return Ok(());
                        }
                    }
                    ["FETCH_ERR", expected_year, expected_url, expected_accept] => {
                        // failed transport still has to target the expected request
                        if year != signed(expected_year, "invalid fetch year")?
                            || url != *expected_url
                            || accept != *expected_accept
                        {
                            return Err("fetch action differs".into());
                        }
                        let error = match job.accept(Answer::Failed(Effect::Fetch)) {
                            Err(error) => error,
                            Ok(()) => return Err("failed fetch answer did not stop the job".into()),
                        };
                        failed(cursor, &error)?;
                        return Ok(());
                    }
                    _ => return Err("invalid fetch framing".into()),
                }
            }
            Action::Cleanup(actual) => {
                let expected = cursor.fields()?;
                counts.effects += 1;
                let [
                    "CLEAN",
                    year,
                    starts_at,
                    ends_before,
                    event_type,
                    source0,
                    source1,
                    result,
                ] = expected.as_slice()
                else {
                    return Err("invalid cleanup record".into());
                };
                // compare the complete deletion predicate before acknowledging it
                if actual.year != signed(year, "invalid cleanup year")?
                    || actual.starts_at != signed(starts_at, "invalid cleanup start")?
                    || actual.ends_before != signed(ends_before, "invalid cleanup end")?
                    || actual.event_type != *event_type
                    || actual.sources != [*source0, *source1]
                {
                    return Err("cleanup action differs".into());
                }
                let answer = match *result {
                    "ok" => Answer::Cleaned,
                    "err" => Answer::Failed(Effect::Cleanup),
                    _ => return Err("invalid cleanup result".into()),
                };
                let accepted = job.accept(answer);
                // a candidate error must be followed by its exact terminal
                if let Err(error) = accepted {
                    failed(cursor, &error)?;
                    return Ok(());
                }
            }
            Action::Persist(actual) => {
                let expected = cursor.fields()?;
                counts.effects += 1;
                let ["PERSIST", row_count, result] = expected.as_slice() else {
                    return Err("invalid persist record".into());
                };
                let row_count = unsigned::<usize>(row_count, "invalid event row count")?;
                // candidate and oracle cardinalities must agree before row comparison
                if row_count != actual.len() || row_count > MAX_EVENT_ROWS {
                    return Err("event row count differs or exceeds cap".into());
                }
                // compare every ordered persistence row before acknowledging the batch
                for actual in actual {
                    let fields = cursor.fields()?;
                    event(actual, &fields)?;
                }
                counts.events += row_count;
                let answer = match *result {
                    "ok" => Answer::Persisted,
                    "err" => Answer::Failed(Effect::Persist),
                    _ => return Err("invalid persist result".into()),
                };
                let accepted = job.accept(answer);
                // a candidate error must be followed by its exact terminal
                if let Err(error) = accepted {
                    failed(cursor, &error)?;
                    return Ok(());
                }
            }
            Action::Complete(actual) => {
                let expected = cursor.fields()?;
                let ["FINAL", "ok", events_written, official_events] = expected.as_slice() else {
                    return Err("invalid successful terminal".into());
                };
                // summaries describe only effects already compared above
                if actual.events_written != unsigned(events_written, "invalid written count")?
                    || actual.official_events
                        != unsigned(official_events, "invalid official count")?
                {
                    return Err("job summary differs".into());
                }
                end(cursor)?;
                return Ok(());
            }
            Action::Stopped => return Err("job stopped without a witnessed terminal".into()),
        }
    }
}

// parse and replay one strictly framed calendar plus multi-case witness
fn replay(input: &str) -> ReplayResult<Counts> {
    let body = input.strip_suffix('\n').ok_or("missing final terminator")?;
    // an extra newline would create an illegal empty trailing record
    if body.ends_with('\n') {
        return Err("empty trailing record".into());
    }
    let mut cursor = Cursor {
        records: body.split('\n').collect(),
        next: 0,
    };
    let calendar = calendar(&mut cursor)?;
    let mut labels = HashSet::new();
    let mut counts = Counts::default();
    // every remaining top-level record must open exactly one case
    while !cursor.exhausted() {
        let fields = cursor.fields()?;
        let ["CASE", label, ..] = fields.as_slice() else {
            return Err("record outside case".into());
        };
        // labels are bounded inert identities and cannot alias another case
        if counts.cases == MAX_CASES
            || label.is_empty()
            || label.len() > 64
            || !label
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_lowercase())
            || !label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
            || !labels.insert(*label)
        {
            return Err("invalid, duplicate, or excessive case label".into());
        }
        case(&mut cursor, &calendar, &fields, &mut counts)?;
        counts.cases += 1;
    }
    // aggregate success from an empty corpus would prove no candidate behavior
    if counts.cases == 0 {
        return Err("empty job witness".into());
    }
    Ok(counts)
}

// read capped UTF-8 framing and return aggregate comparison counts only
fn run() -> ReplayResult<Counts> {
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
    // no failure path prints response bodies, dates, URLs, labels, or event fields
    match run() {
        Ok(counts) => {
            println!(
                "matched {} OSPI school jobs, {} effects and {} event rows",
                counts.cases, counts.effects, counts.events
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
