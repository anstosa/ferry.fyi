//! Replay independently observed Sequelize demand-event writes against the Rust writer.

use demand_event_persist::{
    Action, Error, Event, EventType, Fields, Phase, Reply, Stored, Timestamps, Title, Writer,
};
use std::collections::HashSet;
use std::io::{self, Read};
use std::process::ExitCode;

const MAX_WITNESS_BYTES: usize = 1024 * 1024;
const MAX_WITNESS_LINES: usize = 4_096;
const MAX_CASES: usize = 128;
const MAX_EVENTS: usize = 2_048;
const MAX_TEXT_BYTES: usize = 16 * 1024;
type ReplayResult<T> = Result<T, Box<dyn std::error::Error>>;

struct Cursor<'a> {
    records: Vec<&'a str>,
    next: usize,
}

impl<'a> Cursor<'a> {
    // inspect the next record tag without consuming its fields
    fn tag(&self) -> ReplayResult<&'a str> {
        self.records
            .get(self.next)
            .and_then(|record| record.split('\t').next())
            .ok_or_else(|| "truncated witness".into())
    }

    // consume one complete record without exposing its payload in an error
    fn fields(&mut self) -> ReplayResult<Vec<&'a str>> {
        let record = self.records.get(self.next).ok_or("truncated witness")?;
        self.next += 1;
        Ok(record.split('\t').collect())
    }

    // report whether every framed record was consumed
    fn exhausted(&self) -> bool {
        self.next == self.records.len()
    }
}

struct OwnedEvent {
    ends_at: f64,
    event_type: EventType,
    location: String,
    pressure: f64,
    source: String,
    source_id: String,
    starts_at: f64,
    title: String,
}

impl OwnedEvent {
    // lend one event to the writer without duplicating fixture strings
    fn event(&self) -> Event<'_> {
        Fields {
            ends_at: self.ends_at,
            event_type: self.event_type,
            location: &self.location,
            pressure: self.pressure,
            source: &self.source,
            source_id: &self.source_id,
            starts_at: self.starts_at,
            title: Title::Text(&self.title),
        }
    }
}

struct OwnedStored {
    id: i32,
    ends_at: i32,
    event_type: String,
    location: String,
    pressure: f64,
    source: String,
    source_id: String,
    starts_at: i32,
    title: String,
}

impl OwnedStored {
    // lend one selected row only for the synchronous writer reply
    fn stored(&self) -> Stored<'_> {
        Stored {
            id: self.id,
            fields: Fields {
                ends_at: self.ends_at,
                event_type: &self.event_type,
                location: &self.location,
                pressure: self.pressure,
                source: &self.source,
                source_id: &self.source_id,
                starts_at: self.starts_at,
                title: &self.title,
            },
        }
    }
}

#[derive(Debug, Default)]
struct Counts {
    cases: usize,
    events: usize,
    selects: usize,
    inserts: usize,
    updates: usize,
    failures: usize,
}

// parse a canonical signed integer spelling
fn signed<T>(field: &str, description: &'static str) -> ReplayResult<T>
where
    T: std::str::FromStr + ToString,
{
    let value = field.parse::<T>().map_err(|_| description)?;
    // reject aliases such as leading zeroes and explicit plus signs
    if field != value.to_string() {
        return Err(description.into());
    }
    Ok(value)
}

// parse the fixture's canonical finite or nonfinite number spelling
fn number(field: &str) -> ReplayResult<f64> {
    let value = match field {
        "nan" => f64::NAN,
        "inf" => f64::INFINITY,
        "-inf" => f64::NEG_INFINITY,
        _ => {
            let parsed = field.parse::<f64>().map_err(|_| "invalid number")?;
            // nonfinite aliases are represented by the explicit spellings above
            if !parsed.is_finite() || field != parsed.to_string() {
                return Err("noncanonical number".into());
            }
            parsed
        }
    };
    Ok(value)
}

// compare transmitted numbers without erasing a preserved signed zero
fn same_number(left: f64, right: f64) -> bool {
    left.to_bits() == right.to_bits() || (left.is_nan() && right.is_nan())
}

// decode one lowercase hexadecimal digit
fn nibble(byte: u8) -> ReplayResult<u8> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err("invalid text encoding".into()),
    }
}

// decode one bounded canonical utf-8 fixture string
fn text(field: &str) -> ReplayResult<String> {
    // reject odd, excessive or noncanonical hexadecimal before allocation
    if field.len() > MAX_TEXT_BYTES * 2 || !field.len().is_multiple_of(2) {
        return Err("invalid or excessive text encoding".into());
    }
    let bytes = field
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect::<ReplayResult<Vec<_>>>()?;
    Ok(String::from_utf8(bytes).map_err(|_| "invalid text utf-8")?)
}

// parse one exact demand-event discriminator
fn event_type(field: &str) -> ReplayResult<EventType> {
    match field {
        "school-break" => Ok(EventType::SchoolBreak),
        "sports" => Ok(EventType::Sports),
        "summer-weekend" => Ok(EventType::SummerWeekend),
        _ => Err("invalid event type".into()),
    }
}

// parse one input event record in canonical model-field order
fn input_event(fields: &[&str]) -> ReplayResult<OwnedEvent> {
    let [
        "event",
        ends_at,
        kind,
        location,
        pressure,
        source,
        source_id,
        starts_at,
        title,
    ] = fields
    else {
        return Err("invalid event record".into());
    };
    Ok(OwnedEvent {
        ends_at: number(ends_at)?,
        event_type: event_type(kind)?,
        location: text(location)?,
        pressure: number(pressure)?,
        source: text(source)?,
        source_id: text(source_id)?,
        starts_at: number(starts_at)?,
        title: text(title)?,
    })
}

// compare all event values at an insert boundary
fn inserted(actual: &Event<'_>, fields: &[&str]) -> ReplayResult<()> {
    let [
        ends_at,
        kind,
        location,
        pressure,
        source,
        source_id,
        starts_at,
        title,
    ] = fields
    else {
        return Err("invalid inserted event".into());
    };
    // every insert exposes the full eight-field model payload
    if !same_number(actual.ends_at, number(ends_at)?)
        || actual.event_type.as_str() != *kind
        || actual.location != text(location)?
        || !same_number(actual.pressure, number(pressure)?)
        || actual.source != text(source)?
        || actual.source_id != text(source_id)?
        || !same_number(actual.starts_at, number(starts_at)?)
        || actual.title != Title::Text(&text(title)?)
    {
        return Err("inserted event mismatch".into());
    }
    Ok(())
}

// compare one changed event field and require placeholders for every omission
fn updated(actual: &Event<'_>, bits: u8, fields: &[&str]) -> ReplayResult<()> {
    let [
        ends_at,
        kind,
        location,
        pressure,
        source,
        source_id,
        starts_at,
        title,
    ] = fields
    else {
        return Err("invalid updated event".into());
    };
    let spellings = [
        *ends_at, *kind, *location, *pressure, *source, *source_id, *starts_at, *title,
    ];
    // the witness must omit exactly the fields absent from the changed mask
    for (bit, spelling) in spellings.iter().enumerate() {
        if (bits & (1 << bit) == 0) != (*spelling == "_") {
            return Err("update mask mismatch".into());
        }
    }
    // compare only the values that Sequelize emitted to its update query
    if (bits & 1 != 0 && !same_number(actual.ends_at, number(ends_at)?))
        || (bits & 2 != 0 && actual.event_type.as_str() != *kind)
        || (bits & 4 != 0 && actual.location != text(location)?)
        || (bits & 8 != 0 && !same_number(actual.pressure, number(pressure)?))
        || (bits & 16 != 0 && actual.source != text(source)?)
        || (bits & 32 != 0 && actual.source_id != text(source_id)?)
        || (bits & 64 != 0 && !same_number(actual.starts_at, number(starts_at)?))
        || (bits & 128 != 0 && actual.title != Title::Text(&text(title)?))
    {
        return Err("updated event mismatch".into());
    }
    Ok(())
}

// compare timestamps derived at the same write boundary as Sequelize's clock sample
fn timestamps(actual: Option<Timestamps>, now_ms: i64, insert: bool) -> ReplayResult<()> {
    let actual = actual.ok_or("missing write timestamps")?;
    let expected_created = insert.then_some(now_ms);
    // inserts set both timestamps while updates retain the stored creation time
    if actual.created_at != expected_created || actual.updated_at != now_ms {
        return Err("write timestamp mismatch".into());
    }
    Ok(())
}

// parse one selected database row without applying candidate normalization
fn selected(fields: &[&str]) -> ReplayResult<OwnedStored> {
    let [
        "found",
        id,
        ends_at,
        kind,
        location,
        pressure,
        source,
        source_id,
        starts_at,
        title,
    ] = fields
    else {
        return Err("invalid selected row".into());
    };
    Ok(OwnedStored {
        id: signed(id, "invalid stored id")?,
        ends_at: signed(ends_at, "invalid stored end")?,
        event_type: (*kind).to_owned(),
        location: text(location)?,
        pressure: number(pressure)?,
        source: text(source)?,
        source_id: text(source_id)?,
        starts_at: signed(starts_at, "invalid stored start")?,
        title: text(title)?,
    })
}

// map one stable phase spelling to its candidate enum
fn phase(field: &str) -> ReplayResult<Phase> {
    match field {
        "select" => Ok(Phase::Select),
        "insert" => Ok(Phase::Insert),
        "update" => Ok(Phase::Update),
        _ => Err("invalid failure phase".into()),
    }
}

// require the exact terminal error exposed by a failed database reply
fn terminal_error(
    cursor: &mut Cursor<'_>,
    actual: Error<&str>,
    writer: &mut Writer<'_>,
) -> ReplayResult<()> {
    let fields = cursor.fields()?;
    let ["error", expected_phase, expected_cause] = fields.as_slice() else {
        return Err("missing terminal error".into());
    };
    // external failures retain their operation phase and opaque database code
    match actual {
        Error::External { phase, cause }
            if phase == self::phase(expected_phase)? && cause == *expected_cause => {}
        Error::External { .. } => return Err("external failure mismatch".into()),
        _ => return Err("unexpected writer protocol error".into()),
    }
    // a failed reply stops the writer and cannot admit another database effect
    if !matches!(writer.action(), Action::Stopped) {
        return Err("writer continued after failure".into());
    }
    Ok(())
}

// apply one success or failure reply after an insert or update effect
fn write_reply<'a>(
    cursor: &mut Cursor<'a>,
    writer: &mut Writer<'_>,
    phase: Phase,
) -> ReplayResult<bool> {
    let fields = cursor.fields()?;
    match fields.as_slice() {
        ["ok", affected] => {
            let affected = signed::<u32>(affected, "invalid affected count")?;
            // Sequelize ignores update row counts, but this fixture admits only one targeted row
            if affected > 1 || (phase == Phase::Insert && affected != 1) {
                return Err("invalid affected count".into());
            }
            writer
                .reply(Reply::<&str>::Written)
                .map_err(|_| "writer rejected a successful write")?;
            Ok(false)
        }
        ["fail", cause] => {
            let error = writer
                .reply(Reply::Failed(*cause))
                .expect_err("failed reply must stop the writer");
            terminal_error(cursor, error, writer)?;
            Ok(true)
        }
        _ => Err("invalid write reply".into()),
    }
}

// drive one complete case from independent inputs and database replies
fn replay_case(cursor: &mut Cursor<'_>, counts: &mut Counts) -> ReplayResult<()> {
    let fields = cursor.fields()?;
    let ["case", name] = fields.as_slice() else {
        return Err("invalid case header".into());
    };
    // case names are diagnostic labels, not unrestricted witness payloads
    if name.is_empty()
        || !name.bytes().enumerate().all(|(index, byte)| {
            byte.is_ascii_lowercase() || (index > 0 && (byte == b'_' || byte.is_ascii_digit()))
        })
    {
        return Err("invalid case name".into());
    }
    let mut owned = Vec::new();
    // input rows precede database effects so the writer never learns expected actions
    while cursor.tag()? == "event" {
        if owned.len() == MAX_EVENTS {
            return Err("excessive event rows".into());
        }
        owned.push(input_event(&cursor.fields()?)?);
    }
    let events: Vec<_> = owned.iter().map(OwnedEvent::event).collect();
    counts.events += events.len();
    let mut writer = Writer::new(&events);
    // consume effects until the writer completes or a typed failure stops it
    loop {
        match writer.action() {
            Action::Select { source, source_id } => {
                counts.selects += 1;
                let effect = cursor.fields()?;
                let ["select", expected_source, expected_source_id] = effect.as_slice() else {
                    return Err("invalid select effect".into());
                };
                // the query identity is exactly the current event's source pair
                if source != text(expected_source)? || source_id != text(expected_source_id)? {
                    return Err("select identity mismatch".into());
                }
                let reply = cursor.fields()?;
                match reply.as_slice() {
                    ["none"] => writer
                        .reply(Reply::<&str>::Selected(None))
                        .map_err(|_| "writer rejected an empty selection")?,
                    ["fail", cause] => {
                        counts.failures += 1;
                        let error = writer
                            .reply(Reply::Failed(*cause))
                            .expect_err("failed selection must stop the writer");
                        terminal_error(cursor, error, &mut writer)?;
                        return Ok(());
                    }
                    _ if reply.first() == Some(&"found") => {
                        let row = selected(&reply)?;
                        // keep decoded row strings alive through the synchronous reply
                        writer
                            .reply(Reply::<&str>::Selected(Some(row.stored())))
                            .map_err(|_| "writer rejected a selected row")?;
                    }
                    _ => return Err("invalid select reply".into()),
                }
            }
            Action::Insert(event) => {
                counts.inserts += 1;
                let effect = cursor.fields()?;
                let ["insert", now_ms, event_fields @ ..] = effect.as_slice() else {
                    return Err("invalid insert effect".into());
                };
                let now_ms = signed(now_ms, "invalid insert time")?;
                inserted(event, event_fields)?;
                timestamps(Action::Insert(event).timestamps(now_ms), now_ms, true)?;
                // terminal write failures consume their own final record
                if write_reply(cursor, &mut writer, Phase::Insert)? {
                    counts.failures += 1;
                    return Ok(());
                }
            }
            Action::Update { id, changed, event } => {
                counts.updates += 1;
                let effect = cursor.fields()?;
                let [
                    "update",
                    expected_id,
                    now_ms,
                    expected_bits,
                    event_fields @ ..,
                ] = effect.as_slice()
                else {
                    return Err("invalid update effect".into());
                };
                let now_ms = signed(now_ms, "invalid update time")?;
                let expected_bits = signed::<u8>(expected_bits, "invalid update mask")?;
                // the primary key, changed subset and changed values must all match
                if id != signed(expected_id, "invalid update id")?
                    || changed.bits() != expected_bits
                {
                    return Err("update target mismatch".into());
                }
                updated(event, expected_bits, event_fields)?;
                timestamps(
                    Action::Update { id, changed, event }.timestamps(now_ms),
                    now_ms,
                    false,
                )?;
                // terminal write failures consume their own final record
                if write_reply(cursor, &mut writer, Phase::Update)? {
                    counts.failures += 1;
                    return Ok(());
                }
            }
            Action::Done => {
                let terminal = cursor.fields()?;
                // successful cases terminate with no unreported effect
                if terminal.as_slice() != ["done"] {
                    return Err("missing successful terminal".into());
                }
                return Ok(());
            }
            Action::Stopped => return Err("writer stopped without a reported failure".into()),
        }
    }
}

// replay one complete bounded witness string
fn replay(input: &str) -> ReplayResult<Counts> {
    // require a complete bounded utf-8 stream with canonical unix framing
    if input.is_empty()
        || input.len() > MAX_WITNESS_BYTES
        || !input.ends_with('\n')
        || input.contains('\r')
    {
        return Err("invalid or excessive witness stream".into());
    }
    let records: Vec<_> = input.strip_suffix('\n').unwrap().split('\n').collect();
    // empty records and excessive line counts make case boundaries ambiguous
    if records.len() > MAX_WITNESS_LINES || records.iter().any(|record| record.is_empty()) {
        return Err("invalid or excessive witness records".into());
    }
    let mut cursor = Cursor { records, next: 0 };
    let mut counts = Counts::default();
    let mut names = HashSet::new();
    // each remaining section must begin with a unique named case
    while !cursor.exhausted() {
        if counts.cases == MAX_CASES {
            return Err("excessive cases".into());
        }
        let header = cursor.records[cursor.next];
        let name = header
            .strip_prefix("case\t")
            .ok_or("invalid case framing")?;
        // duplicate case names could conceal an omitted or replayed scenario
        if !names.insert(name) {
            return Err("duplicate case".into());
        }
        replay_case(&mut cursor, &mut counts)?;
        counts.cases += 1;
    }
    // an empty oracle transcript cannot establish persistence behavior
    if counts.cases == 0 {
        return Err("empty witness".into());
    }
    Ok(counts)
}

// read one bounded witness stream before parsing any case
fn run() -> ReplayResult<Counts> {
    let mut input = String::new();
    io::stdin()
        .take((MAX_WITNESS_BYTES + 1) as u64)
        .read_to_string(&mut input)?;
    replay(&input)
}

// print only aggregate synthetic coverage after a successful comparison
fn main() -> ExitCode {
    match run() {
        Ok(counts) => {
            println!(
                "matched {} demand-event cases, {} events, {} selects, {} inserts, {} updates and {} failures",
                counts.cases,
                counts.events,
                counts.selects,
                counts.inserts,
                counts.updates,
                counts.failures
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("demand-event replay failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENT: &str = "event\t2\tsports\t63\t0.1\t61\t62\t1\t64\n";

    // reject a select identity not sourced from the current event
    #[test]
    fn rejects_mutated_identity() {
        let witness = format!("case\tidentity\n{EVENT}select\t61\t63\nnone\n");
        assert_eq!(
            replay(&witness).unwrap_err().to_string(),
            "select identity mismatch"
        );
    }

    // retain a negative-zero input and reject a positive-zero write projection
    #[test]
    fn preserves_signed_zero_at_effect_boundary() {
        let parsed = number("-0").unwrap();
        assert_eq!(parsed.to_bits(), (-0.0_f64).to_bits());
        assert!(!same_number(parsed, 0.0));
        let event = OwnedEvent {
            ends_at: parsed,
            event_type: EventType::Sports,
            location: "location".to_owned(),
            pressure: 0.0,
            source: "source".to_owned(),
            source_id: "id".to_owned(),
            starts_at: 0.0,
            title: "title".to_owned(),
        };
        assert_eq!(
            inserted(
                &event.event(),
                &[
                    "0",
                    "sports",
                    "6c6f636174696f6e",
                    "0",
                    "736f75726365",
                    "6964",
                    "0",
                    "7469746c65"
                ]
            )
            .unwrap_err()
            .to_string(),
            "inserted event mismatch"
        );
    }

    // reject an update mask not produced by the selected row comparison
    #[test]
    fn rejects_mutated_changed_set() {
        let witness = format!(
            "case\tchanged\n{EVENT}select\t61\t62\n\
             found\t7\t3\tsports\t63\t0.1\t61\t62\t1\t64\n\
             update\t7\t1700000000000\t2\t_\tsports\t_\t_\t_\t_\t_\t_\n"
        );
        assert_eq!(
            replay(&witness).unwrap_err().to_string(),
            "update target mismatch"
        );
    }

    // reject any unframed record carried after a terminal database failure
    #[test]
    fn rejects_tail_after_failure() {
        let witness =
            format!("case\ttail\n{EVENT}select\t61\t62\nfail\t08006\nerror\tselect\t08006\ndone\n");
        assert_eq!(
            replay(&witness).unwrap_err().to_string(),
            "invalid case framing"
        );
    }

    // reject more named cases than the replay's retained-case cap
    #[test]
    fn rejects_excessive_cases() {
        let mut witness = String::new();
        // construct one more unique case than the admitted maximum
        for index in 0..=MAX_CASES {
            witness.push_str(&format!("case\tc{index}\ndone\n"));
        }
        assert_eq!(replay(&witness).unwrap_err().to_string(), "excessive cases");
    }
}
