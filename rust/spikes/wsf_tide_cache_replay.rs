//! Replay a bounded Node operation tape against the tidal-cancellation cache.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::process::ExitCode;
use std::sync::Arc;
use wsf_tide_cache::{Cache, Failure, FetchId, Request, Step};

const MAX_WITNESS_BYTES: usize = 1024 * 1024;
const MAX_WITNESS_RECORDS: usize = 32_768;
const MAX_CASES: usize = 256;
const MAX_REQUESTS_PER_CASE: usize = 8_192;
const MAX_LOADS_PER_CASE: usize = 4_096;
const MAX_LABEL_BYTES: usize = 96;
type ReplayResult<T> = Result<T, String>;
type Value = Option<u64>;
type LoadOutcome = Result<Arc<Value>, Failure>;

#[derive(Default, Debug, Eq, PartialEq)]
struct Counts {
    cases: usize,
    records: usize,
    requests: usize,
    starts: u64,
    body_reads: u64,
    assertions: usize,
    resets: usize,
}

enum RequestState {
    Hit(Arc<Value>),
    Wait(FetchId),
}

enum LoadState {
    Headers,
    Body,
    Terminal(LoadOutcome),
}

#[derive(Clone, Copy)]
enum Expected {
    Value(Value),
    Failure(Failure),
}

impl Expected {
    // compare one awaited promise outcome without consuming shared load state
    fn matches(self, actual: &LoadOutcome) -> bool {
        // preserve every success and failure category in the tape vocabulary
        match (self, actual) {
            (Self::Value(expected), Ok(actual)) => expected == **actual,
            (Self::Failure(expected), Err(actual)) => expected == *actual,
            _ => false,
        }
    }
}

struct CaseTrace {
    cache: Cache<Value>,
    requests: HashMap<u64, RequestState>,
    seen_requests: HashSet<u64>,
    loads: HashMap<FetchId, LoadState>,
    load_ids: HashMap<u64, FetchId>,
    issued_requests: usize,
    starts: u64,
    body_reads: u64,
    assertions: usize,
    resets: usize,
}

impl CaseTrace {
    // start one independent cache instance and bounded replay namespace
    fn new() -> Self {
        Self {
            cache: Cache::new(MAX_LOADS_PER_CASE),
            requests: HashMap::new(),
            seen_requests: HashSet::new(),
            loads: HashMap::new(),
            load_ids: HashMap::new(),
            issued_requests: 0,
            starts: 0,
            body_reads: 0,
            assertions: 0,
            resets: 0,
        }
    }

    // resolve an oracle load number to the exact opaque Rust fetch identity
    fn load_id(&self, number: u64) -> ReplayResult<FetchId> {
        self.load_ids
            .get(&number)
            .copied()
            .ok_or_else(|| "unknown load identity".to_owned())
    }

    // admit one request and retain either its immediate value or exact waiter identity
    fn request(&mut self, request_id: u64, now_ms: i64, expected_starts: u64) -> ReplayResult<()> {
        // duplicate or excessive request identities cannot alias promise assertions
        if self.issued_requests == MAX_REQUESTS_PER_CASE || !self.seen_requests.insert(request_id) {
            return Err("duplicate or excessive request identity".to_owned());
        }
        let decision = self
            .cache
            .request(now_ms)
            .map_err(|_| "cache rejected request".to_owned())?;
        // retain the exact fetch id returned by the cache rather than reconstructing it
        let state = match decision {
            Request::Hit(value) => RequestState::Hit(value),
            Request::Join(id) => {
                // a join must name an existing nonterminal load
                if !matches!(
                    self.loads.get(&id),
                    Some(LoadState::Headers | LoadState::Body)
                ) {
                    return Err("join did not name an active load".to_owned());
                }
                RequestState::Wait(id)
            }
            Request::Start(id) => {
                // retain bounded load history for later exact-id operations and assertions
                if self.loads.len() == MAX_LOADS_PER_CASE {
                    return Err("excessive load identities".to_owned());
                }
                self.starts = self
                    .starts
                    .checked_add(1)
                    .ok_or_else(|| "transport start count overflow".to_owned())?;
                // fetch generations and their exposed numeric identities must stay one-to-one
                if self.loads.insert(id, LoadState::Headers).is_some()
                    || self.load_ids.insert(id.get(), id).is_some()
                {
                    return Err("duplicate load identity".to_owned());
                }
                RequestState::Wait(id)
            }
        };
        self.issued_requests += 1;
        self.requests.insert(request_id, state);
        // compare cumulative starts at the operation that can initiate transport
        if self.starts != expected_starts {
            return Err("transport start count mismatch".to_owned());
        }
        Ok(())
    }

    // consume one headers outcome and retire failures at the outer-finally boundary
    fn headers(
        &mut self,
        load_number: u64,
        status: Result<u16, ()>,
        expected_body_reads: u64,
    ) -> ReplayResult<()> {
        let id = self.load_id(load_number)?;
        // headers may complete only the initial phase of this exact load
        if !matches!(self.loads.get(&id), Some(LoadState::Headers)) {
            return Err("headers completed outside headers phase".to_owned());
        }
        let step = self
            .cache
            .headers(id, status)
            .map_err(|_| "cache rejected headers outcome".to_owned())?;
        // successful response status is the only path that reads the body
        match status {
            Ok(200..=299) => {
                // the state machine and operation counter must agree on the body admission
                if step != Step::ReadBody {
                    return Err("successful headers did not admit body".to_owned());
                }
                self.body_reads = self
                    .body_reads
                    .checked_add(1)
                    .ok_or_else(|| "body read count overflow".to_owned())?;
                *self.loads.get_mut(&id).expect("proven load") = LoadState::Body;
            }
            Ok(_) | Err(()) => {
                // transport and non-ok status outcomes are ready without a body read
                if step != Step::Ready {
                    return Err("failed headers did not become ready".to_owned());
                }
                self.retire(id)?;
            }
        }
        // compare cumulative body reads at the exact response decision point
        if self.body_reads != expected_body_reads {
            return Err("body read count mismatch".to_owned());
        }
        Ok(())
    }

    // complete one body-and-parse operation and immediately run its outer retirement
    fn body(&mut self, load_number: u64, result: &str) -> ReplayResult<()> {
        let id = self.load_id(load_number)?;
        // body events may target only a response admitted by successful headers
        if !matches!(self.loads.get(&id), Some(LoadState::Body)) {
            return Err("body completed outside body phase".to_owned());
        }
        // preserve the four distinct downstream result paths
        match result {
            "body-fail" => {
                let step = self
                    .cache
                    .body(id, Err(()))
                    .map_err(|_| "cache rejected body failure".to_owned())?;
                // a failed body is immediately ready for outer retirement
                if step != Step::Ready {
                    return Err("body failure did not become ready".to_owned());
                }
            }
            "parse-fail" => {
                self.admit_parse(id)?;
                self.cache
                    .parse(id, Err(()))
                    .map_err(|_| "cache rejected parse failure".to_owned())?;
            }
            "empty" => self.publish(id, None)?,
            value => self.publish(id, Some(unsigned(value, "invalid body value")?))?,
        }
        self.retire(id)
    }

    // publish within the inner promise, probe before its outer finally, then retire
    fn window(
        &mut self,
        load_number: u64,
        value: u64,
        probe_request: u64,
        now_ms: i64,
        expected_starts: u64,
    ) -> ReplayResult<()> {
        let id = self.load_id(load_number)?;
        // the publication window begins only from an admitted response body
        if !matches!(self.loads.get(&id), Some(LoadState::Body)) {
            return Err("window completed outside body phase".to_owned());
        }
        self.publish(id, Some(value))?;
        self.request(probe_request, now_ms, expected_starts)?;
        self.retire(id)
    }

    // consume a successful body and require parser admission
    fn admit_parse(&mut self, id: FetchId) -> ReplayResult<()> {
        let step = self
            .cache
            .body(id, Ok(()))
            .map_err(|_| "cache rejected successful body".to_owned())?;
        // body success must not publish before parsing succeeds
        if step != Step::Parse {
            return Err("successful body did not admit parse".to_owned());
        }
        Ok(())
    }

    // publish one parsed value while retaining empty as a successful cached result
    fn publish(&mut self, id: FetchId, value: Value) -> ReplayResult<()> {
        self.admit_parse(id)?;
        self.cache
            .parse(id, Ok(Arc::new(value)))
            .map_err(|_| "cache rejected parsed value".to_owned())
    }

    // run the owning outer finally exactly once and retain its shared outcome
    fn retire(&mut self, id: FetchId) -> ReplayResult<()> {
        let outcome = self
            .cache
            .retire(id)
            .map_err(|_| "cache rejected load retirement".to_owned())?;
        let state = self
            .loads
            .get_mut(&id)
            .ok_or_else(|| "retired untracked load".to_owned())?;
        // no terminal load may be silently overwritten or retired twice
        if matches!(state, LoadState::Terminal(_)) {
            return Err("load retired twice".to_owned());
        }
        *state = LoadState::Terminal(outcome);
        Ok(())
    }

    // compare and consume exactly one caller-observed promise outcome
    fn answer(&mut self, request_id: u64, expected: Expected) -> ReplayResult<()> {
        let state = self
            .requests
            .remove(&request_id)
            .ok_or_else(|| "unknown or already awaited request".to_owned())?;
        // immediate hits and shared load waiters must expose the same value vocabulary
        let matched = match state {
            RequestState::Hit(value) => expected.matches(&Ok(value)),
            RequestState::Wait(id) => {
                let load = self
                    .loads
                    .get(&id)
                    .ok_or_else(|| "request references unknown load".to_owned())?;
                // an assertion cannot synthesize settlement before the operation tape does
                let LoadState::Terminal(outcome) = load else {
                    return Err("request awaited before load settlement".to_owned());
                };
                expected.matches(outcome)
            }
        };
        // mismatches fail without accepting an alternate result category
        if !matched {
            return Err("request outcome mismatch".to_owned());
        }
        self.assertions += 1;
        Ok(())
    }

    // mirror the production reset without canceling retained attempt identities
    fn reset(&mut self) {
        self.cache.reset();
        self.resets += 1;
    }

    // require every request assertion and every load phase before closing a case
    fn drain(self, counts: &mut Counts) -> ReplayResult<()> {
        // unawaited requests or incomplete loads make the case observation partial
        if !self.requests.is_empty()
            || self
                .loads
                .values()
                .any(|state| !matches!(state, LoadState::Terminal(_)))
        {
            return Err("case ended with pending work".to_owned());
        }
        counts.cases += 1;
        counts.requests += self.issued_requests;
        counts.starts += self.starts;
        counts.body_reads += self.body_reads;
        counts.assertions += self.assertions;
        counts.resets += self.resets;
        Ok(())
    }
}

// parse a canonical unsigned decimal spelling without numeric aliases
fn unsigned<T>(field: &str, description: &'static str) -> ReplayResult<T>
where
    T: std::str::FromStr + ToString,
{
    let value = field.parse::<T>().map_err(|_| description.to_owned())?;
    // reject leading zeroes, signs, and alternate decimal spellings
    if field != value.to_string() {
        return Err(description.to_owned());
    }
    Ok(value)
}

// parse a canonical signed wall-clock sample
fn milliseconds(field: &str) -> ReplayResult<i64> {
    let value = field
        .parse::<i64>()
        .map_err(|_| "invalid wall-clock sample".to_owned())?;
    // signed samples still reject explicit plus and negative-zero aliases
    if field != value.to_string() {
        return Err("invalid wall-clock sample".to_owned());
    }
    Ok(value)
}

// require positive request and load identities
fn identity(field: &str) -> ReplayResult<u64> {
    let value = unsigned(field, "invalid identity")?;
    // zero is not an emitted request or load identity
    if value == 0 {
        return Err("invalid identity".to_owned());
    }
    Ok(value)
}

// admit one bounded inert case label
fn valid_label(field: &str) -> bool {
    !field.is_empty()
        && field.len() <= MAX_LABEL_BYTES
        && field
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase())
        && field
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

// decode one expected caller outcome without conflating empty and failure
fn expected(field: &str) -> ReplayResult<Expected> {
    // fixed result names precede numeric value parsing
    match field {
        "empty" => Ok(Expected::Value(None)),
        "transport" => Ok(Expected::Failure(Failure::Transport)),
        "body" => Ok(Expected::Failure(Failure::Body)),
        "parse" => Ok(Expected::Failure(Failure::Parse)),
        _ => {
            // status failures retain their exact u16 code
            if let Some(status) = field.strip_prefix("http:") {
                return Ok(Expected::Failure(Failure::Http(unsigned(
                    status,
                    "invalid expected status",
                )?)));
            }
            Ok(Expected::Value(Some(unsigned(
                field,
                "invalid expected value",
            )?)))
        }
    }
}

// replay one complete bounded operation tape
fn replay(input: &str) -> ReplayResult<Counts> {
    // require canonical complete unix framing before splitting records
    if input.is_empty()
        || input.len() > MAX_WITNESS_BYTES
        || !input.ends_with('\n')
        || input.contains('\r')
    {
        return Err("invalid or excessive witness stream".to_owned());
    }
    let records: Vec<_> = input
        .strip_suffix('\n')
        .expect("proven suffix")
        .split('\n')
        .collect();
    // empty or excessive records cannot be ignored as whitespace
    if records.len() > MAX_WITNESS_RECORDS || records.iter().any(|record| record.is_empty()) {
        return Err("invalid or excessive witness records".to_owned());
    }
    let mut counts = Counts::default();
    let mut names = HashSet::new();
    let mut active: Option<CaseTrace> = None;
    // execute every record exactly once with strict tab arity
    for record in records {
        counts.records += 1;
        let fields: Vec<_> = record.split('\t').collect();
        // dispatch only the agreed operation vocabulary
        match fields.as_slice() {
            ["C", name] => {
                // cases cannot nest, alias a name, or exceed retained bounds
                if active.is_some()
                    || counts.cases == MAX_CASES
                    || !valid_label(name)
                    || !names.insert(*name)
                {
                    return Err("invalid case declaration".to_owned());
                }
                active = Some(CaseTrace::new());
            }
            ["S", request, now, starts] => active
                .as_mut()
                .ok_or_else(|| "request outside case".to_owned())?
                .request(
                    identity(request)?,
                    milliseconds(now)?,
                    unsigned(starts, "invalid expected start count")?,
                )?,
            ["H", load, status, body_reads] => {
                // transport failure is the only nonnumeric status spelling
                let status = if *status == "fail" {
                    Err(())
                } else {
                    Ok(unsigned(status, "invalid response status")?)
                };
                active
                    .as_mut()
                    .ok_or_else(|| "headers outside case".to_owned())?
                    .headers(
                        identity(load)?,
                        status,
                        unsigned(body_reads, "invalid expected body count")?,
                    )?;
            }
            ["B", load, result] => active
                .as_mut()
                .ok_or_else(|| "body outside case".to_owned())?
                .body(identity(load)?, result)?,
            ["W", load, value, request, now, starts] => active
                .as_mut()
                .ok_or_else(|| "window outside case".to_owned())?
                .window(
                    identity(load)?,
                    unsigned(value, "invalid window value")?,
                    identity(request)?,
                    milliseconds(now)?,
                    unsigned(starts, "invalid expected start count")?,
                )?,
            ["X"] => active
                .as_mut()
                .ok_or_else(|| "reset outside case".to_owned())?
                .reset(),
            ["A", request, outcome] => active
                .as_mut()
                .ok_or_else(|| "assertion outside case".to_owned())?
                .answer(identity(request)?, expected(outcome)?)?,
            ["Z"] => active
                .take()
                .ok_or_else(|| "terminator outside case".to_owned())?
                .drain(&mut counts)?,
            _ => return Err("unknown or malformed operation".to_owned()),
        }
    }
    // the corpus must contain at least one fully terminated case
    if active.is_some() || counts.cases == 0 {
        return Err("unterminated or empty witness".to_owned());
    }
    Ok(counts)
}

// read one bounded utf8 tape before mutating replay state
fn input() -> ReplayResult<String> {
    let mut bytes = Vec::new();
    io::stdin()
        .take((MAX_WITNESS_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "witness read failed".to_owned())?;
    // distinguish a complete maximum-sized tape from a truncated overflow
    if bytes.len() > MAX_WITNESS_BYTES {
        return Err("witness exceeds input cap".to_owned());
    }
    String::from_utf8(bytes).map_err(|_| "witness is not utf8".to_owned())
}

// report only aggregate coverage after every exact assertion succeeds
fn main() -> ExitCode {
    // keep malformed oracle details out of process diagnostics
    match input().and_then(|input| replay(&input)) {
        Ok(counts) => {
            println!(
                "matched {} WSF tide cache cases, {} requests, {} transport starts, {} body reads and {} assertions",
                counts.cases, counts.requests, counts.starts, counts.body_reads, counts.assertions
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("WSF tide cache replay failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // replay hits, joins, empty publication, and every failure category
    #[test]
    fn replays_complete_operation_tape() {
        let tape = "C\tcomplete\n\
S\t1\t0\t1\nS\t2\t1\t1\nH\t1\t200\t1\nB\t1\tempty\nA\t1\tempty\nA\t2\tempty\n\
S\t3\t2\t1\nA\t3\tempty\nS\t4\t3600000\t2\nH\t2\tfail\t1\nA\t4\ttransport\n\
S\t5\t3600000\t3\nH\t3\t503\t1\nA\t5\thttp:503\n\
S\t6\t3600000\t4\nH\t4\t200\t2\nB\t4\tbody-fail\nA\t6\tbody\n\
S\t7\t3600000\t5\nH\t5\t200\t3\nB\t5\tparse-fail\nA\t7\tparse\nZ\n";
        let counts = replay(tape).unwrap();
        assert_eq!(counts.cases, 1);
        assert_eq!(counts.requests, 7);
        assert_eq!(counts.starts, 5);
        assert_eq!(counts.body_reads, 3);
        assert_eq!(counts.assertions, 7);
    }

    // preserve the inner-publication window for both fresh hits and stale joins
    #[test]
    fn probes_before_outer_retirement() {
        let tape = "C\twindows\n\
S\t1\t0\t1\nH\t1\t200\t1\nW\t1\t7\t2\t3599999\t1\nA\t1\t7\nA\t2\t7\n\
S\t3\t3600000\t2\nH\t2\t200\t2\nW\t2\t8\t4\t7200000\t2\nA\t3\t8\nA\t4\t8\nZ\n";
        let counts = replay(tape).unwrap();
        assert_eq!(counts.requests, 4);
        assert_eq!(counts.starts, 2);
    }

    // retain reset-detached loads and prevent their finally from clearing successors
    #[test]
    fn replays_reset_with_overlapping_loads() {
        let tape = "C\treset_overlap\n\
S\t1\t0\t1\nX\nS\t2\t1\t2\nH\t2\t200\t1\nB\t2\t2\nA\t2\t2\n\
H\t1\t200\t2\nB\t1\t1\nA\t1\t1\nZ\n";
        let counts = replay(tape).unwrap();
        assert_eq!(counts.resets, 1);
        assert_eq!(counts.starts, 2);
    }

    // reject pending work, counter drift, duplicates, and out-of-order effects
    #[test]
    fn rejects_adversarial_operations() {
        assert_eq!(
            replay("C\tpending\nS\t1\t0\t1\nZ\n").unwrap_err(),
            "case ended with pending work"
        );
        assert_eq!(
            replay("C\tearly\nS\t1\t0\t1\nA\t1\ttransport\n").unwrap_err(),
            "request awaited before load settlement"
        );
        assert_eq!(
            replay("C\tcount\nS\t1\t0\t0\n").unwrap_err(),
            "transport start count mismatch"
        );
        assert_eq!(
            replay("C\tduplicate\nS\t1\t0\t1\nS\t1\t0\t1\n").unwrap_err(),
            "duplicate or excessive request identity"
        );
        assert_eq!(
            replay("C\treused\nS\t1\t0\t1\nH\t1\tfail\t0\nA\t1\ttransport\nS\t1\t1\t2\n")
                .unwrap_err(),
            "duplicate or excessive request identity"
        );
        assert_eq!(
            replay("C\torder\nB\t1\t7\n").unwrap_err(),
            "unknown load identity"
        );
    }

    // reject noncanonical framing, values, and excessive case sections
    #[test]
    fn rejects_noncanonical_or_excessive_input() {
        assert_eq!(
            replay("C\tmissing_terminator").unwrap_err(),
            "invalid or excessive witness stream"
        );
        assert_eq!(
            replay("C\talias\nS\t01\t0\t1\n").unwrap_err(),
            "invalid identity"
        );
        let mut tape = String::new();
        // construct one more unique case than the retained-case ceiling
        for index in 0..=MAX_CASES {
            tape.push_str(&format!("C\tc{index}\nZ\n"));
        }
        assert_eq!(replay(&tape).unwrap_err(), "invalid case declaration");
    }
}
