//! Replay independently scripted sports-provider completions against the Rust coordinator.

use demand_event_persist::{Event, Title};
use sports_schedule::{
    Action, EspnGame, Job, Key, MlbGame, OwnedTitle, Phase, Reply, Start, Team, Window,
};
use std::collections::HashSet;
use std::io::{self, Read};
use std::process::ExitCode;

const MAX_WITNESS_BYTES: usize = 1024 * 1024;
const MAX_WITNESS_LINES: usize = 8_192;
const MAX_CASES: usize = 128;
const MAX_RECORDS: usize = 4_096;
const MAX_TEXT_BYTES: usize = 16 * 1024;
type ReplayResult<T> = Result<T, Box<dyn std::error::Error>>;

struct Cursor<'a> {
    records: Vec<&'a str>,
    next: usize,
}

impl<'a> Cursor<'a> {
    // consume one complete record without reflecting its content in errors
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

#[derive(Debug, Default)]
struct Counts {
    cases: usize,
    requests: usize,
    settlements: usize,
    warnings: usize,
    events: usize,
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

// parse the fixture's canonical finite or nan spelling
fn number(field: &str) -> ReplayResult<f64> {
    // retain invalid Luxon projections as nan
    if field == "nan" {
        return Ok(f64::NAN);
    }
    let value = field.parse::<f64>().map_err(|_| "invalid number")?;
    // require one stable finite spelling for comparisons
    if !value.is_finite() || field != value.to_string() {
        return Err("noncanonical number".into());
    }
    Ok(value)
}

// compare numbers while treating all nan payloads as one fixture value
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

// validate one strict fixture case label
fn label(field: &str) -> ReplayResult<&str> {
    // labels are ASCII identifiers rather than unbounded diagnostic data
    if field.is_empty()
        || !field.bytes().enumerate().all(|(index, byte)| {
            byte.is_ascii_lowercase() || (index > 0 && (byte == b'_' || byte.is_ascii_digit()))
        })
    {
        return Err("invalid label".into());
    }
    Ok(field)
}

// validate the fixture's calendar-only date spelling
fn date(field: &str) -> ReplayResult<&str> {
    let bytes = field.as_bytes();
    // require an exact four-two-two decimal form
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
    {
        return Err("invalid date".into());
    }
    let year = signed::<i32>(&field[..4], "invalid date")?;
    let month = field[5..7].parse::<u8>().map_err(|_| "invalid date")?;
    let day = field[8..10].parse::<u8>().map_err(|_| "invalid date")?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + u8::from(leap),
        _ => return Err("invalid date".into()),
    };
    // reject rollover dates rather than normalizing them
    if !(1..=last).contains(&day) {
        return Err("invalid date".into());
    }
    Ok(field)
}

// parse a provider request key and retain its exact spelling
fn request_key(field: &str) -> ReplayResult<&str> {
    // mlb is the only unqualified key
    if field == "mlb" {
        return Ok(field);
    }
    let Some((team, year)) = field.split_once(':') else {
        return Err("invalid request key".into());
    };
    // team keys are a fixed closed set and years are canonical
    if !matches!(team, "nfl" | "nhl" | "mls" | "wnba")
        || signed::<i32>(year, "invalid request year").is_err()
    {
        return Err("invalid request key".into());
    }
    Ok(field)
}

// convert one provider key to the transcript spelling
fn key_text(key: Key) -> String {
    match key {
        Key::Mlb => "mlb".to_owned(),
        Key::Espn { team, year } => format!("{}:{year}", team.code()),
    }
}

// decode a required provider time without interpreting timezone rules
fn start(field: &str) -> ReplayResult<Start> {
    match field {
        "invalid" => Ok(Start::Invalid),
        value => Ok(Start::Millis(signed(value, "invalid event time")?)),
    }
}

// decode an optional provider field that uses dash solely for absence
fn optional_text(field: &str) -> ReplayResult<Option<String>> {
    // preserve empty present strings as distinct from missing values
    if field == "-" {
        Ok(None)
    } else {
        Ok(Some(text(field)?))
    }
}

// decode an optional ESPN time with distinct missing and invalid states
fn optional_start(field: &str) -> ReplayResult<Option<Start>> {
    // dash represents a missing date rather than an invalid supplied date
    if field == "-" {
        Ok(None)
    } else {
        Ok(Some(start(field)?))
    }
}

// parse one complete MLB reply through its explicit terminator
fn mlb_reply(cursor: &mut Cursor<'_>) -> ReplayResult<Reply> {
    let mut games = Vec::new();
    // retain every declared game in its provider order
    loop {
        let fields = cursor.fields()?;
        match fields.as_slice() {
            ["end-reply"] => break,
            ["mlbgame", home_id, game_pk, starts_at, away_name] => {
                // cap reply records before retaining another owned row
                if games.len() == MAX_RECORDS {
                    return Err("excessive MLB reply".into());
                }
                games.push(MlbGame {
                    home_id: signed(home_id, "invalid MLB home id")?,
                    // the original coordinator fixture supplies raw unsigned numeric ids
                    game_pk: signed::<u64>(game_pk, "invalid MLB game id")?.to_string(),
                    start: start(starts_at)?,
                    away_name: text(away_name)?,
                });
            }
            _ => return Err("invalid MLB reply".into()),
        }
    }
    Ok(Reply::Mlb(games))
}

// parse one complete ESPN reply and its optional decoder tail error
fn espn_reply(cursor: &mut Cursor<'_>) -> ReplayResult<Reply> {
    let mut games = Vec::new();
    let mut partial_failure = None;
    // retain decoded games before a possible payload failure
    loop {
        let fields = cursor.fields()?;
        match fields.as_slice() {
            ["end-reply"] => break,
            ["espngame", id, starts_at, home, name] if partial_failure.is_none() => {
                // cap reply records before retaining another owned row
                if games.len() == MAX_RECORDS {
                    return Err("excessive ESPN reply".into());
                }
                let home = match *home {
                    "0" => false,
                    "1" => true,
                    _ => return Err("invalid ESPN home flag".into()),
                };
                games.push(EspnGame {
                    // this fixture carries the raw string before the source truthiness guard
                    id: optional_text(id)?.filter(|id| !id.is_empty()),
                    start: optional_start(starts_at)?,
                    home,
                    name: optional_text(name)?.map(OwnedTitle::Text),
                });
            }
            ["partial-failure", cause] if partial_failure.is_none() => {
                partial_failure = Some(text(cause)?);
            }
            _ => return Err("invalid ESPN reply".into()),
        }
    }
    Ok(Reply::Espn {
        games,
        partial_failure,
    })
}

// parse one complete failed transport reply
fn failed_reply(cursor: &mut Cursor<'_>) -> ReplayResult<Reply> {
    let cause = cursor.fields()?;
    let ["cause", cause] = cause.as_slice() else {
        return Err("invalid failed reply".into());
    };
    let end = cursor.fields()?;
    // failures still require an explicit reply boundary
    if end.as_slice() != ["end-reply"] {
        return Err("invalid failed reply terminator".into());
    }
    Ok(Reply::Failed(text(cause)?))
}

// require one exact request effect and remember it as unsettled
fn request(
    fields: &[&str],
    job: &mut Job<'_>,
    outstanding: &mut HashSet<String>,
) -> ReplayResult<()> {
    let ["request", expected_key, expected_url, "application/json"] = fields else {
        return Err("invalid request record".into());
    };
    request_key(expected_key)?;
    // request URLs are bounded visible ASCII because they are not hex framed
    if expected_url.len() > 2_048
        || !expected_url.starts_with("https://")
        || !expected_url.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err("invalid request URL".into());
    }
    let Action::Request { key, url, accept } = job.poll() else {
        return Err("request action mismatch".into());
    };
    let actual_key = key_text(key);
    // compare all request fields before marking the operation active
    if actual_key != *expected_key || url != *expected_url || accept != "application/json" {
        return Err("request mismatch".into());
    }
    // one key cannot have two simultaneous provider operations
    if !outstanding.insert(actual_key) {
        return Err("duplicate outstanding request".into());
    }
    Ok(())
}

// settle one active provider operation only while no effect is queued
fn settle(
    fields: &[&str],
    cursor: &mut Cursor<'_>,
    job: &mut Job<'_>,
    outstanding: &mut HashSet<String>,
) -> ReplayResult<()> {
    let ["settle", key, kind] = fields else {
        return Err("invalid settlement record".into());
    };
    request_key(key)?;
    // the transcript cannot conceal an effect before an external completion
    if !matches!(job.poll(), Action::Pending) {
        return Err("unreported action before settlement".into());
    }
    if !outstanding.remove(*key) {
        return Err("settled request was not outstanding".into());
    }
    let reply = match *kind {
        "mlb" if *key == "mlb" => mlb_reply(cursor)?,
        "espn" if *key != "mlb" => espn_reply(cursor)?,
        "failed" => failed_reply(cursor)?,
        _ => return Err("settlement kind mismatch".into()),
    };
    let candidate_key = match *key {
        "mlb" => Key::Mlb,
        value => {
            let (team, year) = value.split_once(':').ok_or("invalid ESPN key")?;
            let team = match team {
                "nfl" => Team::Nfl,
                "nhl" => Team::Nhl,
                "mls" => Team::Mls,
                "wnba" => Team::Wnba,
                _ => return Err("invalid ESPN team".into()),
            };
            Key::Espn {
                team,
                year: signed(year, "invalid ESPN year")?,
            }
        }
    };
    job.settle(candidate_key, reply)
        .map_err(|_| "candidate rejected settlement".into())
}

// require one warning emitted by the coordinator
fn warning(fields: &[&str], job: &mut Job<'_>) -> ReplayResult<()> {
    let ["warn", expected_team, expected_message] = fields else {
        return Err("invalid warning record".into());
    };
    let Action::Warn { team, message } = job.poll() else {
        return Err("warning action mismatch".into());
    };
    // compare the actual logger payload rather than reconstructing it
    if team.code() != *expected_team || message != text(expected_message)? {
        return Err("warning mismatch".into());
    }
    Ok(())
}

// compare one complete persisted event row
fn row(actual: &Event<'_>, fields: &[&str]) -> ReplayResult<()> {
    let [
        "row",
        source,
        source_id,
        starts_at,
        ends_at,
        title,
        event_type,
        location,
        pressure,
    ] = fields
    else {
        return Err("invalid persisted row".into());
    };
    // all eight canonical demand-event fields must match in order
    if actual.source != text(source)? {
        return Err("persisted source mismatch".into());
    }
    if actual.source_id != text(source_id)? {
        return Err("persisted source id mismatch".into());
    }
    if !same_number(actual.starts_at, number(starts_at)?) {
        return Err("persisted start mismatch".into());
    }
    if !same_number(actual.ends_at, number(ends_at)?) {
        return Err("persisted end mismatch".into());
    }
    if actual.title != Title::Text(&text(title)?) {
        return Err("persisted title mismatch".into());
    }
    if actual.event_type.as_str() != *event_type {
        return Err("persisted event type mismatch".into());
    }
    if actual.location != text(location)? {
        return Err("persisted location mismatch".into());
    }
    if !same_number(actual.pressure, number(pressure)?) {
        return Err("persisted pressure mismatch".into());
    }
    Ok(())
}

// compare the entire published batch before supplying its boundary reply
fn persistence(
    fields: &[&str],
    cursor: &mut Cursor<'_>,
    job: &mut Job<'_>,
    counts: &mut Counts,
) -> ReplayResult<()> {
    let ["persist", expected_count] = fields else {
        return Err("invalid persistence record".into());
    };
    let expected_count = signed::<usize>(expected_count, "invalid persistence count")?;
    let Action::Persist(rows) = job.poll() else {
        return Err("persistence action mismatch".into());
    };
    // prevent the transcript from hiding or appending event rows
    if rows.len() != expected_count || expected_count > MAX_RECORDS {
        return Err("persistence count mismatch".into());
    }
    // compare rows in the exact MLB-then-team-group output order
    for actual in rows {
        row(&actual.event(), &cursor.fields()?)?;
    }
    counts.events += rows.len();
    let reply = cursor.fields()?;
    match reply.as_slice() {
        ["persist-ok"] => job
            .persisted(Ok(()))
            .map_err(|_| "candidate rejected persistence success".into()),
        ["persist-fail", cause] => job
            .persisted(Err(text(cause)?))
            .map_err(|_| "candidate rejected persistence failure".into()),
        _ => Err("invalid persistence reply".into()),
    }
}

// require the exact successful or failed terminal state
fn terminal(
    fields: &[&str],
    job: &mut Job<'_>,
    outstanding: &HashSet<String>,
    counts: &mut Counts,
) -> ReplayResult<bool> {
    match fields {
        ["done", expected_count] => {
            let expected_count = signed(expected_count, "invalid completion count")?;
            let Action::Done { events_written } = job.poll() else {
                return Err("completion action mismatch".into());
            };
            // completion cannot abandon a provider operation
            if events_written != expected_count || !outstanding.is_empty() {
                return Err("completion mismatch".into());
            }
            Ok(true)
        }
        ["failed", expected_phase_text, expected_cause] => {
            let Action::Failed { phase, cause } = job.poll() else {
                return Err("failure action mismatch".into());
            };
            let expected_phase = match *expected_phase_text {
                "mlb" => Phase::Mlb,
                "persist" => Phase::Persist,
                _ => return Err("invalid terminal failure phase".into()),
            };
            // terminal failure retains the originating cause and abandons no request
            if phase != expected_phase
                || phase.as_str() != *expected_phase_text
                || cause != text(expected_cause)?
                || !outstanding.is_empty()
            {
                return Err("terminal failure mismatch".into());
            }
            counts.failures += 1;
            Ok(true)
        }
        _ => Ok(false),
    }
}

// drive one complete case from external completions and observed effects
fn replay_case(cursor: &mut Cursor<'_>, counts: &mut Counts) -> ReplayResult<()> {
    let fields = cursor.fields()?;
    let [
        "case",
        name,
        from_date,
        to_date,
        from_year,
        to_year,
        from_ms,
        to_ms,
    ] = fields.as_slice()
    else {
        return Err("invalid case header".into());
    };
    label(name)?;
    let from_date = date(from_date)?;
    let to_date = date(to_date)?;
    let from_year = signed(from_year, "invalid from year")?;
    let to_year = signed(to_year, "invalid to year")?;
    // date and redundant year fields must describe the same input values
    if signed::<i32>(&from_date[..4], "invalid from date year")? != from_year
        || signed::<i32>(&to_date[..4], "invalid to date year")? != to_year
    {
        return Err("window year mismatch".into());
    }
    let window = Window {
        from_date,
        to_date,
        from_year,
        to_year,
        from_ms: signed(from_ms, "invalid from instant")?,
        to_ms: signed(to_ms, "invalid to instant")?,
    };
    let mut job = Job::new(window, MAX_RECORDS);
    let mut outstanding = HashSet::new();
    // consume every declared effect or external completion until a terminal record
    loop {
        let fields = cursor.fields()?;
        let terminal = match fields.first().copied() {
            Some("request") => {
                request(&fields, &mut job, &mut outstanding)?;
                counts.requests += 1;
                false
            }
            Some("settle") => {
                settle(&fields, cursor, &mut job, &mut outstanding)?;
                counts.settlements += 1;
                false
            }
            Some("warn") => {
                warning(&fields, &mut job)?;
                counts.warnings += 1;
                false
            }
            Some("persist") => {
                persistence(&fields, cursor, &mut job, counts)?;
                false
            }
            Some("done" | "failed") => terminal(&fields, &mut job, &outstanding, counts)?,
            _ => return Err("invalid case record".into()),
        };
        // a terminal state closes the case immediately
        if terminal {
            return Ok(());
        }
    }
}

// replay every strictly framed named case
fn replay(input: &str) -> ReplayResult<Counts> {
    let mut cursor = cursor(input)?;
    let mut counts = Counts::default();
    let mut names = HashSet::new();
    // every remaining record must begin one unique case
    while !cursor.exhausted() {
        if counts.cases == MAX_CASES {
            return Err("excessive cases".into());
        }
        let header = *cursor.records.get(cursor.next).ok_or("truncated witness")?;
        let mut fields = header.split('\t');
        // duplicate case names would make coverage accounting ambiguous
        if fields.next() != Some("case")
            || !names.insert(fields.next().ok_or("missing case name")?.to_owned())
        {
            return Err("invalid case framing".into());
        }
        replay_case(&mut cursor, &mut counts)?;
        counts.cases += 1;
    }
    // an empty stream cannot prove provider behavior
    if counts.cases == 0 {
        return Err("empty witness".into());
    }
    Ok(counts)
}

// read one bounded witness stream before replaying any case
fn input() -> ReplayResult<String> {
    let mut input = String::new();
    io::stdin()
        .take((MAX_WITNESS_BYTES + 1) as u64)
        .read_to_string(&mut input)?;
    // require a complete bounded utf-8 stream with canonical unix framing
    if input.is_empty()
        || input.len() > MAX_WITNESS_BYTES
        || !input.ends_with('\n')
        || input.contains('\r')
    {
        return Err("invalid or excessive witness stream".into());
    }
    Ok(input)
}

// construct a strict record cursor without admitting empty lines
fn cursor(input: &str) -> ReplayResult<Cursor<'_>> {
    let records: Vec<_> = input.strip_suffix('\n').unwrap().split('\n').collect();
    // empty records and excessive line counts make case framing ambiguous
    if records.len() > MAX_WITNESS_LINES || records.iter().any(|record| record.is_empty()) {
        return Err("invalid or excessive witness records".into());
    }
    Ok(Cursor { records, next: 0 })
}

// print only aggregate synthetic coverage after a successful comparison
fn report(result: ReplayResult<Counts>) -> ExitCode {
    match result {
        Ok(counts) => {
            println!(
                "matched {} sports cases, {} requests, {} settlements, {} warnings, {} events and {} failures",
                counts.cases,
                counts.requests,
                counts.settlements,
                counts.warnings,
                counts.events,
                counts.failures
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("sports replay failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    report(input().and_then(|input| replay(&input)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY: &str = concat!(
        "case\tempty\t2026-01-01\t2026-01-02\t2026\t2026\t0\t1\n",
        "request\tmlb\thttps://statsapi.mlb.com/api/v1/schedule?endDate=2026-01-02&sportId=1&startDate=2026-01-01&teamId=136\tapplication/json\n",
        "settle\tmlb\tmlb\n",
        "end-reply\n",
        "request\tnfl:2026\thttps://site.api.espn.com/apis/site/v2/sports/football/nfl/teams/sea/schedule?dates=2026\tapplication/json\n",
        "request\tnhl:2026\thttps://site.api.espn.com/apis/site/v2/sports/hockey/nhl/teams/sea/schedule?dates=2026\tapplication/json\n",
        "request\tmls:2026\thttps://site.api.espn.com/apis/site/v2/sports/soccer/usa.1/teams/9726/schedule?dates=2026\tapplication/json\n",
        "request\twnba:2026\thttps://site.api.espn.com/apis/site/v2/sports/basketball/wnba/teams/sea/schedule?dates=2026\tapplication/json\n",
        "settle\twnba:2026\tespn\n",
        "end-reply\n",
        "settle\tnfl:2026\tespn\n",
        "end-reply\n",
        "settle\tmls:2026\tespn\n",
        "end-reply\n",
        "settle\tnhl:2026\tespn\n",
        "end-reply\n",
        "persist\t0\n",
        "persist-ok\n",
        "done\t0\n",
    );

    #[test]
    // accept an empty provider corpus only after every lane settles
    fn replays_empty_success() {
        let counts = replay(EMPTY).unwrap();
        assert_eq!(counts.cases, 1);
        assert_eq!(counts.requests, 5);
        assert_eq!(counts.settlements, 5);
        assert_eq!(counts.events, 0);
    }

    #[test]
    // reject a reference request that differs from the candidate URL
    fn rejects_mutated_request() {
        let witness = EMPTY.replacen("teamId=136", "teamId=999", 1);
        assert_eq!(
            replay(&witness).unwrap_err().to_string(),
            "request mismatch"
        );
    }

    #[test]
    // reject a settlement that hides the candidate's queued request effects
    fn rejects_unreported_request_before_settlement() {
        let prefix = EMPTY
            .split("request\tnfl:2026")
            .next()
            .expect("fixture prefix");
        let witness = format!("{prefix}settle\tnfl:2026\tespn\nend-reply\n");
        assert_eq!(
            replay(&witness).unwrap_err().to_string(),
            "unreported action before settlement"
        );
    }

    #[test]
    // reject records carried after a case's terminal state
    fn rejects_tail_after_terminal() {
        let witness = format!("{EMPTY}done\t0\n");
        assert_eq!(
            replay(&witness).unwrap_err().to_string(),
            "invalid case framing"
        );
    }
}
