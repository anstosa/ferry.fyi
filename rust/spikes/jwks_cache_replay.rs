//! Offline comparison adapter for the synthetic Node cache trace.

#[path = "jwks_cache.rs"]
mod jwks_cache;

use jwks_cache::{Admission, Inspection, Reload, RemoteCache, WallMillis};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

type Version = Option<u32>;

#[derive(Clone, Copy)]
enum Probe {
    Any,
    Exact(u32),
    OtherError,
}

impl Probe {
    // decode only the matrix's opaque selector names
    fn parse(value: &str) -> Self {
        match value {
            "*" => Self::Any,
            "!" => Self::OtherError,
            number => Self::Exact(version(number)),
        }
    }

    // match an opaque synthetic key without parsing a JWK
    fn accepts(self, found: u32) -> bool {
        match self {
            Self::Any => true,
            Self::Exact(wanted) => wanted == found,
            Self::OtherError => false,
        }
    }
}

struct Waiter {
    id: u32,
    probe: Probe,
    reload: Reload,
}

struct Trace {
    cache: RemoteCache<Version>,
    waiting: Vec<Waiter>,
    seen: BTreeSet<u32>,
    outcomes: BTreeMap<u32, String>,
    now: WallMillis,
    started: u32,
    op: u32,
}

impl Trace {
    // reset both the resolver and the harness for each independent case
    fn new() -> Self {
        Self {
            cache: RemoteCache::default(),
            waiting: Vec::new(),
            seen: BTreeSet::new(),
            outcomes: BTreeMap::new(),
            now: WallMillis::new(0).unwrap(),
            started: 0,
            op: 0,
        }
    }

    // count real fetch starts separately from joins
    fn wait(&mut self, id: u32, probe: Probe, reload: Reload) {
        // a join must reuse the exact currently pending flight
        if reload.admission == Admission::Start {
            assert!(self.waiting.is_empty());
            self.started += 1;
        } else {
            assert_eq!(self.waiting[0].reload.flight, reload.flight);
        }
        self.waiting.push(Waiter { id, probe, reload });
    }

    // resolve one transport event, with no fallback for the failed waiters
    fn finish(&mut self, result: Result<Version, &str>) {
        let waiters = std::mem::take(&mut self.waiting);
        let flight = waiters.first().expect("pending fetch").reload.flight;
        let done = self.cache.complete(flight, result.ok(), self.now).unwrap();
        // schedule all promise continuations for this synthetic completion
        for Waiter { id, probe, reload } in waiters {
            let mut retry = None;
            let outcome = match result {
                Ok(_) => {
                    let selected = self.cache.resume(reload, done).unwrap();
                    let (outcome, miss) = inspect(probe, selected);
                    // only a no-match result can start a second selection phase
                    retry = miss.and_then(|miss| self.cache.no_matching_key(miss, self.now));
                    outcome
                }
                Err(error) => {
                    assert!(self.cache.resume(reload, done).is_none());
                    error.to_owned()
                }
            };
            self.record(id, probe, retry, outcome);
        }
    }

    // collect completed outcomes or defer until the newly admitted reload
    fn record(&mut self, id: u32, probe: Probe, retry: Option<Reload>, outcome: String) {
        // don't expose an intermediate miss that will be retried
        if let Some(reload) = retry {
            self.wait(id, probe, reload);
        } else {
            assert!(self.outcomes.insert(id, outcome).is_none());
        }
    }

    // replay one command and write its observable transitions
    fn run(&mut self, name: &str, fields: &[&str], out: &mut String) {
        match fields {
            ["at", ms] => {
                self.now = WallMillis::new(ms.parse().unwrap()).expect("wall-clock domain");
            }
            ["get", id, selector] => {
                let id = id.parse().unwrap();
                assert!(self.seen.insert(id));
                let probe = Probe::parse(selector);
                match self.cache.lookup(self.now) {
                    jwks_cache::Lookup::Reload(reload) => self.wait(id, probe, reload),
                    jwks_cache::Lookup::Inspect(selected) => {
                        let (outcome, miss) = inspect(probe, selected);
                        let retry =
                            miss.and_then(|miss| self.cache.no_matching_key(miss, self.now));
                        self.record(id, probe, retry, outcome);
                    }
                }
            }
            ["ok", key] => self.finish(Ok(Some(version(key)))),
            ["empty"] => self.finish(Ok(None)),
            ["fail"] => self.finish(Err("fail")),
            ["invalid"] => self.finish(Err("invalid")),
            _ => panic!("unknown matrix command: {fields:?}"),
        }
        self.op += 1;
        let pending = u8::from(!self.waiting.is_empty());
        write!(out, "{name}\t{}\t{}\t{pending}\t", self.op, self.started).unwrap();
        // sort outcomes by id rather than relying on promise callback order
        if self.outcomes.is_empty() {
            out.push('-');
        }
        // print and clear only the outcomes completed during this operation
        for (offset, (id, outcome)) in std::mem::take(&mut self.outcomes).into_iter().enumerate() {
            // delimit the observable completions within an operation
            if offset != 0 {
                out.push(',');
            }
            write!(out, "{id}={outcome}").unwrap();
        }
        out.push('\n');
    }
}

// map the synthetic selector to outcomes without conflating errors and misses
fn inspect(
    probe: Probe,
    selected: Inspection<'_, Version>,
) -> (String, Option<jwks_cache::NoMatch>) {
    // other selector errors never trigger a reload
    if matches!(probe, Probe::OtherError) {
        return ("other".to_owned(), None);
    }
    // an empty successful set is still published, but has no candidate
    if let Some(found) = *selected.keys
        && probe.accepts(found)
    {
        return (format!("hit{found}"), None);
    }
    ("miss".to_owned(), Some(selected.no_match))
}

// distinguish a published opaque key from an empty set
fn version(input: &str) -> u32 {
    let value = input.parse().unwrap();
    assert_ne!(value, 0);
    value
}

// write one deterministic trace from the fixed, local comparison matrix
fn main() {
    let mut trace = Trace::new();
    let mut name = None;
    let mut names = BTreeSet::new();
    let mut out = String::new();
    // replay in the same order and flush points as the Node oracle
    for line in include_str!("jwks_cache_cases.txt").lines().map(str::trim) {
        // ignore annotations, not malformed commands
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        // require all shared promises to be settled at the end of each case
        if let ["case", next] = fields.as_slice() {
            assert!(trace.waiting.is_empty());
            assert!(names.insert(*next));
            name = Some(*next);
            trace = Trace::new();
        } else {
            trace.run(name.expect("case name"), &fields, &mut out);
        }
    }
    assert!(!names.is_empty());
    assert!(trace.waiting.is_empty());
    print!("{out}");
}
