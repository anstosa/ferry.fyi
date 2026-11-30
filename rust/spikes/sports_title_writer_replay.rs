//! Replay the observed Sequelize and pg boundary for legacy sports title kinds.

use demand_event_persist::{
    Action, Error, Event, EventType, Field, Fields, Phase, Reply, Stored, TITLE_VALIDATION_MESSAGE,
    Title, Writer,
};
use std::collections::HashSet;
use std::io::{self, Read};
use std::process::ExitCode;

const MAX_BYTES: usize = 256 * 1024;
const MAX_CASES: usize = 128;
const MAX_EVENTS: usize = 512;
const SOURCE: &str = "fixture-source";
type ReplayResult<T> = Result<T, Box<dyn std::error::Error>>;

enum InputTitle<'a> {
    Text(String),
    Other(Title<'a>),
}

impl InputTitle<'_> {
    // borrow already parsed fixture values for the writer
    fn title(&self) -> Title<'_> {
        match self {
            Self::Text(value) => Title::Text(value),
            Self::Other(value) => *value,
        }
    }
}

#[derive(Debug, Default)]
struct Counts {
    cases: usize,
    selects: usize,
    inserts: usize,
    updates: usize,
    validation_errors: usize,
    query_errors: usize,
}

struct Cursor<'a>(std::iter::Peekable<std::str::SplitTerminator<'a, char>>);

impl<'a> Cursor<'a> {
    // consume one bounded transcript record
    fn fields(&mut self) -> ReplayResult<Vec<&'a str>> {
        let line = self.0.next().ok_or("truncated title witness")?;
        Ok(line.split('\t').collect())
    }
}

// decode an exact lowercase hex field without reflecting it in errors
fn hex(input: &str) -> ReplayResult<String> {
    // avoid truncated or overly large allocations
    if !input.len().is_multiple_of(2) || input.len() > 8_192 {
        return Err("invalid title witness hex size".into());
    }
    // convert a canonical hex nibble
    fn nibble(byte: u8) -> Result<u8, &'static str> {
        match byte {
            b'0'..=b'9' => Ok(byte - b'0'),
            b'a'..=b'f' => Ok(byte - b'a' + 10),
            _ => Err("invalid title witness hex"),
        }
    }
    let raw = input
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect::<Result<Vec<_>, &'static str>>()?;
    Ok(String::from_utf8(raw)?)
}

// admit bounded ascii case and identity tokens
fn token(input: &str) -> bool {
    (1..=96).contains(&input.len())
        && input
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

// parse one inert provider input independently of the effects it caused
fn title<'a>(kind: &str, input: &'a str) -> ReplayResult<InputTitle<'a>> {
    match (kind, input) {
        ("text", value) => Ok(InputTitle::Text(hex(value)?)),
        ("bool", "0") => Ok(InputTitle::Other(Title::Bool(false))),
        ("bool", "1") => Ok(InputTitle::Other(Title::Bool(true))),
        ("array", "-") => Ok(InputTitle::Other(Title::Array)),
        ("object", "-") => Ok(InputTitle::Other(Title::Object)),
        ("number", value) => {
            // read exact js prepared number text instead of canonicalizing it again
            if value.len() > 32 || value.parse::<f64>().is_err() {
                return Err("invalid projected number".into());
            }
            Ok(InputTitle::Other(Title::Number(value)))
        }
        _ => Err("invalid title input".into()),
    }
}

// expose the exact app model fields used by this dedicated title fixture
fn event<'a>(id: &'a str, title: Title<'a>) -> Event<'a> {
    Fields {
        ends_at: 1_700_010_800.0,
        event_type: EventType::Sports,
        location: "seattle-stadium",
        pressure: 0.1,
        source: SOURCE,
        source_id: id,
        starts_at: 1_699_996_400.0,
        title,
    }
}

// supply a previously selected varchar title without overwriting its kind
fn stored<'a>(id: &'a str, pk: i32, title: &'a str) -> Stored<'a> {
    let common = event(id, Title::Text(title));
    Stored {
        id: pk,
        fields: Fields {
            ends_at: 1_700_010_800,
            event_type: common.event_type.as_str(),
            location: common.location,
            pressure: common.pressure,
            source: common.source,
            source_id: common.source_id,
            starts_at: 1_699_996_400,
            title,
        },
    }
}

// compare the raw input kind and exact pg prepared representation separately
fn bind(title: Title<'_>, kind: &str, prepared: &str) -> ReplayResult<()> {
    let actual = match title {
        Title::Text(_) => "text",
        Title::Number(_) => "number",
        Title::Bool(_) => "bool",
        Title::Array | Title::Object => return Err("composite reached sql".into()),
    };
    // preserve the legacy change decision even if text conversion matches an existing row
    if actual != kind || title.postgres_text() != Some(hex(prepared)?.as_str()) {
        return Err("title bind mismatch".into());
    }
    Ok(())
}

// distinguish pre-sql model validation from an acknowledged database failure
fn terminal_error(
    result: Error<&str>,
    cursor: &mut Cursor<'_>,
    counts: &mut Counts,
) -> ReplayResult<()> {
    let fields = cursor.fields()?;
    match (result, fields.as_slice()) {
        (Error::InvalidTitle { phase }, ["invalid", expected, detail]) => {
            let phase = match phase {
                Phase::Insert => "insert",
                Phase::Update => "update",
                Phase::Select => return Err("validation before a write".into()),
            };
            // require the phase inferred from the actual preceding query sequence
            if phase != *expected || hex(detail)? != TITLE_VALIDATION_MESSAGE {
                return Err("validation outcome mismatch".into());
            }
            counts.validation_errors += 1;
        }
        (
            Error::External {
                phase: Phase::Select,
                cause,
            },
            ["error", "select", expected],
        ) if cause == *expected => counts.query_errors += 1,
        _ => return Err("terminal title writer mismatch".into()),
    }
    Ok(())
}

// run a complete independently scripted title batch through the real rust writer
fn run_case(cursor: &mut Cursor<'_>, counts: &mut Counts) -> ReplayResult<()> {
    let mut inputs = Vec::new();
    // separate every input event from all subsequent observed effects
    while cursor.0.peek().is_some_and(|line| line.starts_with("in\t")) {
        let fields = cursor.fields()?;
        let ["in", id, kind, raw] = fields.as_slice() else {
            return Err("invalid title input record".into());
        };
        // bound each case before retaining another event
        if inputs.len() >= MAX_EVENTS || !token(id) {
            return Err("invalid title event identity or count".into());
        }
        inputs.push((*id, title(kind, raw)?));
    }
    let events: Vec<_> = inputs
        .iter()
        .map(|(id, input)| event(id, input.title()))
        .collect();
    let mut writer = Writer::new(&events);
    // check every external request, reply and terminal in sequence
    loop {
        match writer.action() {
            Action::Select { source, source_id } => {
                let expected = cursor.fields()?;
                // compare the exact identity before admitting the independently recorded reply
                if source != SOURCE || expected.as_slice() != ["select", source_id] {
                    return Err("select mismatch".into());
                }
                counts.selects += 1;
                let reply = cursor.fields()?;
                let result = match reply.as_slice() {
                    ["none"] => writer.reply::<&str>(Reply::Selected(None)),
                    ["fail", cause] if token(cause) => writer.reply(Reply::Failed(*cause)),
                    ["found", pk, value] => {
                        let pk = pk.parse()?;
                        writer.reply(Reply::Selected(Some(stored(source_id, pk, &hex(value)?))))
                    }
                    _ => return Err("invalid lookup reply".into()),
                };
                // a failed lookup or model validation must not issue a write or later read
                if let Err(error) = result {
                    if !matches!(writer.action(), Action::Stopped) {
                        return Err("title writer did not stop".into());
                    }
                    return terminal_error(error, cursor, counts);
                }
            }
            Action::Insert(event) => {
                let fields = cursor.fields()?;
                let ["insert", kind, prepared] = fields.as_slice() else {
                    return Err("insert mismatch".into());
                };
                bind(event.title, kind, prepared)?;
                counts.inserts += 1;
                ack(&mut writer, cursor)?;
            }
            Action::Update { id, changed, event } => {
                let fields = cursor.fields()?;
                let ["update", pk, kind, prepared] = fields.as_slice() else {
                    return Err("update mismatch".into());
                };
                // every update in this fixture changes only a legacy title
                if id != pk.parse::<i32>()?
                    || !changed.contains(Field::Title)
                    || changed.bits() != 128
                {
                    return Err("update target or changed fields mismatch".into());
                }
                bind(event.title, kind, prepared)?;
                counts.updates += 1;
                ack(&mut writer, cursor)?;
            }
            Action::Done => {
                // require no trailing effect for a completed write sequence
                if cursor.fields()?.as_slice() != ["done"] {
                    return Err("missing successful title terminal".into());
                }
                return Ok(());
            }
            Action::Stopped => return Err("missing failed title terminal".into()),
        }
    }
}

// acknowledge exactly one completed write
fn ack(writer: &mut Writer<'_>, cursor: &mut Cursor<'_>) -> ReplayResult<()> {
    // the fixture only acknowledges observed sql writes
    if cursor.fields()?.as_slice() != ["ok"] {
        return Err("missing write acknowledgement".into());
    }
    writer
        .reply::<()>(Reply::Written)
        .map_err(|_| "unexpected write acknowledgement".into())
}

// enforce complete case framing and distinguish repeated labels
fn replay(input: &str) -> ReplayResult<Counts> {
    // never accept a truncated transcript or crlf aliases
    if input.len() > MAX_BYTES || !input.ends_with('\n') || input.contains('\r') {
        return Err("invalid title witness framing".into());
    }
    let mut cursor = Cursor(input.split_terminator('\n').peekable());
    let mut labels = HashSet::new();
    let mut counts = Counts::default();
    // compare one entire batch before moving to the next header
    while cursor.0.peek().is_some() {
        let fields = cursor.fields()?;
        let ["case", label] = fields.as_slice() else {
            return Err("missing title case header".into());
        };
        // prevent ambiguous diagnostics and unbounded case growth
        if counts.cases >= MAX_CASES || !token(label) || !labels.insert(*label) {
            return Err("invalid title case label".into());
        }
        run_case(&mut cursor, &mut counts)?;
        counts.cases += 1;
    }
    Ok(counts)
}

// read only the bounded synthetic transcript from standard input
fn run() -> ReplayResult<Counts> {
    let mut input = String::new();
    io::stdin()
        .take((MAX_BYTES + 1) as u64)
        .read_to_string(&mut input)?;
    replay(&input)
}

// print aggregate coverage rather than reflecting effect contents
fn main() -> ExitCode {
    match run() {
        Ok(counts) => {
            println!(
                "matched {} sports title cases, {} selects, {} inserts, {} updates, {} validation errors and {} query errors",
                counts.cases,
                counts.selects,
                counts.inserts,
                counts.updates,
                counts.validation_errors,
                counts.query_errors
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("sports title differential: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    // distinguish a correct wire text from a misclassified primitive
    fn rejects_mutated_bind_kind() {
        let fixture =
            "case\twrong_kind\nin\ta\tbool\t1\nselect\ta\nnone\ninsert\ttext\t74727565\nok\ndone\n";
        assert_eq!(
            replay(fixture).unwrap_err().to_string(),
            "title bind mismatch"
        );
    }

    #[test]
    // refuse a write after the read picked the validation failure phase
    fn rejects_sql_for_composite() {
        let fixture =
            "case\tnot_written\nin\ta\tarray\t-\nselect\ta\nnone\ninsert\ttext\t\nok\ndone\n";
        assert_eq!(
            replay(fixture).unwrap_err().to_string(),
            "terminal title writer mismatch"
        );
    }
}
