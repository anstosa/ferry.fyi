//! Replay the native fetch and response-json wire observations through the Rust adapter.

use sports_provider_wire::{
    BodyError, DecodeLimits, Error, HttpResponse, Outcome, ParseError, response,
};
use std::cell::RefCell;
use std::collections::HashSet;
use std::io::{self, Read};
use std::process::ExitCode;

const URL: &str = "https://statsapi.mlb.com/api/v1/schedule?endDate=2026-06-30&sportId=1&startDate=2026-05-30&teamId=136";
const MAX_WITNESS_BYTES: usize = 1024 * 1024;
const MAX_WITNESS_LINES: usize = 16 * 1024;
const MAX_CASES: usize = 128;
const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_TEXT_BYTES: usize = MAX_BODY_BYTES * 3;
const LIMITS: DecodeLimits = DecodeLimits {
    received_bytes: MAX_BODY_BYTES,
    text_bytes: MAX_TEXT_BYTES,
};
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

enum Body {
    Bytes(Vec<u8>),
    Failure(String),
}

enum Fetch {
    Reject(String),
    Response { status: u16, body: Body },
}

enum Parse {
    None,
    Ok { text: String },
    Reject { text: String, error: String },
}

#[derive(Eq, PartialEq)]
enum ResultValue {
    Ok,
    Fail(String),
}

struct Case {
    fetch: Fetch,
    body_reads: usize,
    parse: Parse,
    result: ResultValue,
}

#[derive(Eq, PartialEq)]
enum Observation {
    Body { limit: usize },
    Parse { text: String },
}

#[derive(Default)]
struct Counts {
    cases: usize,
    body_reads: usize,
    parses: usize,
    failures: usize,
}

// decode one canonical lowercase hexadecimal digit
fn nibble(byte: u8) -> ReplayResult<u8> {
    // accept only the lowercase encoding emitted by the oracle
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err("invalid hexadecimal encoding".into()),
    }
}

// decode one bounded canonical byte field
fn bytes(field: &str, limit: usize) -> ReplayResult<Vec<u8>> {
    // reject oversized or incomplete octets before allocating output
    if field.len() > limit.saturating_mul(2) || !field.len().is_multiple_of(2) {
        return Err("invalid or excessive hexadecimal encoding".into());
    }
    field
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect()
}

// decode one bounded canonical utf-8 string field
fn text(field: &str) -> ReplayResult<String> {
    let decoded = bytes(field, MAX_TEXT_BYTES)?;
    Ok(String::from_utf8(decoded).map_err(|_| "invalid utf-8 string field")?)
}

// validate one bounded inert case label
fn label(field: &str) -> bool {
    !field.is_empty()
        && field.len() <= 64
        && field
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase())
        && field
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

// parse one canonical native response status
fn status(field: &str) -> ReplayResult<u16> {
    let parsed = field
        .parse::<u16>()
        .map_err(|_| "invalid response status")?;
    // reject decimal aliases and statuses unavailable to native Response
    if field != parsed.to_string() || !(200..=599).contains(&parsed) {
        return Err("invalid response status".into());
    }
    Ok(parsed)
}

// parse one body-read count without accepting numerical aliases
fn body_reads(field: &str) -> ReplayResult<usize> {
    // admit only the two observations possible from the one-shot body callback
    match field {
        "0" => Ok(0),
        "1" => Ok(1),
        _ => Err("invalid body-read count".into()),
    }
}

// parse one complete strictly ordered oracle case
fn case(cursor: &mut Cursor<'_>) -> ReplayResult<(String, Case)> {
    let header = cursor.fields()?;
    // require the exact case header shape
    let ["case", name] = header.as_slice() else {
        return Err("invalid case header".into());
    };
    // prevent labels from becoming an unbounded or active data channel
    if !label(name) {
        return Err("invalid case label".into());
    }

    let fetch_fields = cursor.fields()?;
    // retain raw bytes separately from the oracle's later decoded text
    let fetch = match fetch_fields.as_slice() {
        ["reject", cause] => Fetch::Reject(text(cause)?),
        ["response", code, "bytes", body] => Fetch::Response {
            status: status(code)?,
            body: Body::Bytes(bytes(body, MAX_BODY_BYTES)?),
        },
        ["response", code, "failure", cause] => Fetch::Response {
            status: status(code)?,
            body: Body::Failure(text(cause)?),
        },
        _ => return Err("invalid fetch observation".into()),
    };

    let body_fields = cursor.fields()?;
    // require one explicit expected callback count
    let ["body-reads", reads] = body_fields.as_slice() else {
        return Err("invalid body-read observation".into());
    };
    let body_reads = body_reads(reads)?;

    let parse_fields = cursor.fields()?;
    // preserve the observed decoder input independently of response bytes
    let parse = match parse_fields.as_slice() {
        ["parse-none"] => Parse::None,
        ["parse-ok", observed] => Parse::Ok {
            text: text(observed)?,
        },
        ["parse-reject", observed, error] => Parse::Reject {
            text: text(observed)?,
            error: text(error)?,
        },
        _ => return Err("invalid parse observation".into()),
    };

    let result_fields = cursor.fields()?;
    // retain the exact javascript String(error) text for comparison
    let result = match result_fields.as_slice() {
        ["result", "ok"] => ResultValue::Ok,
        ["result", "fail", error] => ResultValue::Fail(text(error)?),
        _ => return Err("invalid result observation".into()),
    };

    // close each case explicitly so later records cannot be reinterpreted
    if cursor.fields()?.as_slice() != ["end"] {
        return Err("invalid case terminator".into());
    }
    Ok((
        (*name).to_owned(),
        Case {
            fetch,
            body_reads,
            parse,
            result,
        },
    ))
}

// convert the adapter's two failure channels to the oracle's final promise result
fn result_value(result: Result<Outcome<()>, Error>) -> ReplayResult<ResultValue> {
    // compare only the externally observable fulfillment or String(error)
    match result {
        Ok(Outcome::Value(())) => Ok(ResultValue::Ok),
        Ok(Outcome::Failure(error)) => Ok(ResultValue::Fail(error)),
        // replay bounds make local decoder and adapter failures non-comparable
        Err(_) => Err("unexpected local adapter failure".into()),
    }
}

// drive one case through one-shot body and parser callbacks
fn replay_case(case: Case) -> ReplayResult<(usize, usize, bool)> {
    let observations = RefCell::new(Vec::new());
    let expected_observations = RefCell::new(Vec::new());

    // derive only callback observations while leaving parser success independent
    if case.body_reads == 1 {
        expected_observations.borrow_mut().push(Observation::Body {
            limit: LIMITS.received_bytes,
        });
    }
    // preserve the oracle's expected parser input and order
    match &case.parse {
        Parse::None => {}
        Parse::Ok { text } | Parse::Reject { text, .. } => expected_observations
            .borrow_mut()
            .push(Observation::Parse { text: text.clone() }),
    }

    let (fetch_error, status, body) = match case.fetch {
        Fetch::Reject(error) => (Some(error), 200, Body::Bytes(Vec::new())),
        Fetch::Response { status, body } => (None, status, body),
    };

    // expose one async-free bounded transport body port
    let read = |limit: usize| {
        observations.borrow_mut().push(Observation::Body { limit });
        // return the independent raw transport observation
        match body {
            Body::Bytes(body) if body.len() <= limit => Ok(body),
            Body::Bytes(_) => Err(BodyError::Limit),
            Body::Failure(error) => Err(BodyError::Read(error)),
        }
    };
    let fetched = fetch_error.map_or_else(
        || Ok(HttpResponse { status, read }),
        Err::<HttpResponse<_>, _>,
    );

    // inject the oracle's eventual real decoder result without parsing json here
    let parsed = response(URL, fetched, LIMITS, |input| {
        observations.borrow_mut().push(Observation::Parse {
            text: input.to_owned(),
        });
        // make parse success or failure an explicit external port input
        match &case.parse {
            Parse::Ok { .. } => Ok(()),
            Parse::Reject { error, .. } => Err(ParseError::Syntax(error.clone())),
            Parse::None => Err(ParseError::Syntax(
                "unexpected parser invocation".to_owned(),
            )),
        }
    });

    let observations = observations.into_inner();
    let expected_observations = expected_observations.into_inner();
    // reject call-count, passed-limit, parser-text, and callback-order drift together
    if observations != expected_observations {
        return Err("callback observation mismatch".into());
    }
    let actual = result_value(parsed)?;
    // reject any final promise result drift after callback comparison
    if actual != case.result {
        return Err("final result mismatch".into());
    }
    let parses = usize::from(!matches!(case.parse, Parse::None));
    Ok((
        case.body_reads,
        parses,
        matches!(actual, ResultValue::Fail(_)),
    ))
}

// frame one canonical line-oriented witness
fn cursor(input: &str) -> ReplayResult<Cursor<'_>> {
    // require terminal lf and reject alternate or empty record framing
    if !input.ends_with('\n') || input.contains('\r') {
        return Err("invalid witness framing".into());
    }
    let body = &input[..input.len() - 1];
    let records: Vec<_> = body.split('\n').collect();
    // bound line count and reject blank records before case parsing
    if body.is_empty()
        || records.len() > MAX_WITNESS_LINES
        || records.iter().any(|record| record.is_empty())
    {
        return Err("invalid or excessive witness records".into());
    }
    Ok(Cursor { records, next: 0 })
}

// replay every unique bounded case through the Rust response adapter
fn replay(input: &str) -> ReplayResult<Counts> {
    let mut cursor = cursor(input)?;
    let mut names = HashSet::new();
    let mut counts = Counts::default();
    // consume complete cases until no framed records remain
    while !cursor.exhausted() {
        // enforce the retained case cap before parsing another case
        if counts.cases == MAX_CASES {
            return Err("excessive case count".into());
        }
        let (name, case) = case(&mut cursor)?;
        // require stable unique identities for mutation diagnostics
        if !names.insert(name) {
            return Err("duplicate case label".into());
        }
        let (body_reads, parses, failed) = replay_case(case)?;
        counts.cases += 1;
        counts.body_reads += body_reads;
        counts.parses += parses;
        counts.failures += usize::from(failed);
    }
    Ok(counts)
}

// read one bounded utf-8 witness before replaying it
fn input() -> ReplayResult<String> {
    let mut bytes = Vec::new();
    io::stdin()
        .take((MAX_WITNESS_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "witness read failed")?;
    // distinguish a complete maximum-sized witness from truncated overflow
    if bytes.len() > MAX_WITNESS_BYTES {
        return Err("witness exceeds input cap".into());
    }
    Ok(String::from_utf8(bytes).map_err(|_| "witness is not utf-8")?)
}

// print only aggregate synthetic coverage after an exact comparison
fn report(result: ReplayResult<Counts>) -> ExitCode {
    // keep witness contents out of both success and failure diagnostics
    match result {
        Ok(counts) => {
            println!(
                "matched {} sports wire cases, {} body reads, {} parses and {} failures",
                counts.cases, counts.body_reads, counts.parses, counts.failures
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("sports wire replay failed: {error}");
            ExitCode::FAILURE
        }
    }
}

// run the bounded stdin comparison as a standalone checker
fn main() -> ExitCode {
    report(input().and_then(|input| replay(&input)))
}

#[cfg(test)]
mod tests {
    use super::*;

    // encode one utf-8 fixture field in the oracle's lowercase form
    fn hex(value: &str) -> String {
        value
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    // build one successful native response-json observation
    fn success(body: &str, observed: &str) -> String {
        format!(
            "case\tok\nresponse\t200\tbytes\t{}\nbody-reads\t1\nparse-ok\t{}\nresult\tok\nend\n",
            hex(body),
            hex(observed)
        )
    }

    #[test]
    // compare raw bom bytes independently from the text presented to the parser
    fn accepts_independent_body_and_parser_text() {
        let witness = success("\u{feff}{\"dates\":[]}", "{\"dates\":[]}");
        let counts = replay(&witness).unwrap();
        assert_eq!(counts.cases, 1);
        assert_eq!(counts.body_reads, 1);
        assert_eq!(counts.parses, 1);
    }

    #[test]
    // reject an oracle mutation that hides the adapter's body callback
    fn rejects_mutated_body_read_count() {
        let witness = success("{}", "{}").replace("body-reads\t1", "body-reads\t0");
        assert_eq!(
            replay(&witness).err().unwrap().to_string(),
            "callback observation mismatch"
        );
    }

    #[test]
    // reject an oracle mutation of the exact parser input
    fn rejects_mutated_parser_text() {
        let witness = success("{}", "[]");
        assert_eq!(
            replay(&witness).err().unwrap().to_string(),
            "callback observation mismatch"
        );
    }

    #[test]
    // reject a transport failure whose final javascript error string was mutated
    fn rejects_mutated_final_failure() {
        let witness = format!(
            "case\treject\nreject\t{}\nbody-reads\t0\nparse-none\nresult\tfail\t{}\nend\n",
            hex("network down"),
            hex("different")
        );
        assert_eq!(
            replay(&witness).err().unwrap().to_string(),
            "final result mismatch"
        );
    }
}
