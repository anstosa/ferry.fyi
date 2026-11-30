//! Drive the offline two-cache comparison. No transport or token decoding.

#[path = "auth0_cache_layers.rs"]
mod auth0_cache_layers;
#[path = "jwks_cache.rs"]
mod jwks_cache;

use auth0_cache_layers::{Auth0Caches, DiscoveryRejection, WallTime};
use jwks_cache::{Admission, Inspection, Lookup, NoMatch, Reload, RemoteCache, WallMillis};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::rc::Rc;

const BASE_MS: i64 = 1_700_000_000_000;
type Label = &'static str;
type MetadataHandle = Rc<RefCell<Metadata>>;
type ResolverHandle = Rc<RefCell<RemoteCache<u32>>>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Mode {
    Required,
    Optional,
}

impl Mode {
    // isolate the two caller-owned middleware instances
    fn parse(value: &str) -> Self {
        match value {
            "r" => Self::Required,
            "o" => Self::Optional,
            _ => panic!("unknown middleware"),
        }
    }

    // retain the matrix's middleware label for the trace
    fn name(self) -> char {
        match self {
            Self::Required => 'r',
            Self::Optional => 'o',
        }
    }
}

#[derive(Clone, Copy)]
struct Request {
    mode: Mode,
    id: u32,
    version: Option<u32>,
}

enum Metadata {
    Waiting(Vec<Request>),
    Uri(Label),
}

struct Fetch {
    resolver: ResolverHandle,
    waiters: Vec<(Request, Reload)>,
}

#[derive(Default)]
struct Events {
    discovery: Vec<String>,
    keys: Vec<String>,
    outcomes: BTreeMap<u32, String>,
}

struct Trace {
    scopes: [Auth0Caches<MetadataHandle, ResolverHandle>; 2],
    discoveries: BTreeMap<(Mode, Label), MetadataHandle>,
    fetches: BTreeMap<u32, Fetch>,
    requests: BTreeSet<u32>,
    events: Events,
    ms: i64,
    issued: u32,
    op: u32,
}

enum Decision {
    Answer(String),
    Await(Reload),
}

enum Selection {
    Hit(u32),
    Miss(NoMatch),
}

impl Selection {
    // decide whether this comparison completes or starts a reload
    fn next(self, cache: &mut RemoteCache<u32>, now: WallMillis) -> Decision {
        match self {
            Self::Hit(version) => Decision::Answer(format!("hit{version}")),
            Self::Miss(miss) => cache
                .no_matching_key(miss, now)
                .map_or_else(|| Decision::Answer("miss".to_owned()), Decision::Await),
        }
    }
}

impl Trace {
    // keep each scenario's pending work and clock independent
    fn new() -> Self {
        Self {
            scopes: [Auth0Caches::new(), Auth0Caches::new()],
            discoveries: BTreeMap::new(),
            fetches: BTreeMap::new(),
            requests: BTreeSet::new(),
            events: Events::default(),
            ms: BASE_MS,
            issued: 0,
            op: 0,
        }
    }

    // read valid fake wall samples for the outer and inner domains
    fn time(&self) -> (WallTime, WallMillis) {
        (
            WallTime::new(self.ms).unwrap(),
            WallMillis::new(self.ms).unwrap(),
        )
    }

    // get or start discovery for one middleware and trusted issuer label
    fn lookup(&mut self, request: Request, issuer: Label) {
        assert!(self.requests.insert(request.id));
        let (now, _) = self.time();
        let mode = request.mode;
        let handle = self.scopes[mode as usize].discovery(issuer, now, || {
            self.events
                .discovery
                .push(format!("{}:{issuer}", mode.name()));
            let handle = Rc::new(RefCell::new(Metadata::Waiting(Vec::new())));
            assert!(
                self.discoveries
                    .insert((mode, issuer), Rc::clone(&handle))
                    .is_none()
            );
            (now, handle)
        });
        let uri = match &mut *handle.borrow_mut() {
            Metadata::Waiting(waiters) => {
                waiters.push(request);
                return;
            }
            Metadata::Uri(uri) => *uri,
        };
        self.select_key(request, uri);
    }

    // publish or fail a discovery promise and wake its ordinary waiters
    fn finish_discovery(&mut self, mode: Mode, issuer: Label, result: Option<Label>) {
        let handle = self
            .discoveries
            .remove(&(mode, issuer))
            .expect("active discovery");
        let mut metadata = handle.borrow_mut();
        let Metadata::Waiting(waiters) = &mut *metadata else {
            panic!("already completed discovery");
        };
        let waiters = std::mem::take(waiters);
        // only the bounded ordinary rejection branch is comparable
        if let Some(uri) = result {
            *metadata = Metadata::Uri(uri);
            // resume every waiter with the same discovered URI
            for waiter in waiters {
                self.select_key(waiter, uri);
            }
        } else {
            assert_eq!(
                self.scopes[mode as usize]
                    .discard_failed_discovery(issuer, |value| Rc::ptr_eq(value, &handle)),
                DiscoveryRejection::Evicted
            );
            // an ordinary discovery failure never invokes the resolver
            for waiter in waiters {
                self.answer(waiter.id, "meta-fail".to_owned());
            }
        }
    }

    // use the current URI resolver but keep its generation alive for waiters
    fn select_key(&mut self, request: Request, uri: Label) {
        let (outer, inner) = self.time();
        let handle = Rc::clone(self.scopes[request.mode as usize].resolver(uri, outer, || {
            (outer, Rc::new(RefCell::new(RemoteCache::new())))
        }));
        let mut cache = handle.borrow_mut();
        let decision = match cache.lookup(inner) {
            Lookup::Reload(reload) => Decision::Await(reload),
            Lookup::Inspect(inspection) => {
                inspect(inspection, request.version).next(&mut cache, inner)
            }
        };
        drop(cache);
        self.apply(request, uri, &handle, decision);
    }

    // compare the opaque lookup outcome or enqueue a waiter for one fetch
    fn apply(&mut self, request: Request, uri: Label, handle: &ResolverHandle, decision: Decision) {
        match decision {
            Decision::Answer(outcome) => self.answer(request.id, outcome),
            Decision::Await(reload) => match reload.admission {
                Admission::Start => {
                    self.issued += 1;
                    self.events
                        .keys
                        .push(format!("{}:{}:{uri}", self.issued, request.mode.name()));
                    self.fetches.insert(
                        self.issued,
                        Fetch {
                            resolver: Rc::clone(handle),
                            waiters: vec![(request, reload)],
                        },
                    );
                }
                Admission::Join => {
                    let fetch = self
                        .fetches
                        .values_mut()
                        .find(|fetch| Rc::ptr_eq(&fetch.resolver, handle))
                        .expect("active resolver reload");
                    assert_eq!(fetch.waiters[0].1.flight, reload.flight);
                    fetch.waiters.push((request, reload));
                }
            },
        }
    }

    // settle a fetch on the generation that requested it, not the current LRU entry
    fn finish_keys(&mut self, id: u32, result: Option<u32>) {
        let fetch = self.fetches.remove(&id).expect("active fetch");
        let (_, inner) = self.time();
        let mut cache = fetch.resolver.borrow_mut();
        let done = cache
            .complete(fetch.waiters[0].1.flight, result, inner)
            .unwrap();
        // every synthetic waiter consumes the same promise outcome
        for (request, reload) in fetch.waiters {
            let inspection = cache.resume(reload, done);
            let outcome = match inspection {
                Some(selection) => {
                    match inspect(selection, request.version).next(&mut cache, inner) {
                        Decision::Answer(outcome) => outcome,
                        Decision::Await(_) => panic!("a just-published set is in cooldown"),
                    }
                }
                None => {
                    assert!(result.is_none());
                    "key-fail".to_owned()
                }
            };
            self.answer(request.id, outcome);
        }
    }

    // record exactly one response for each completed request
    fn answer(&mut self, id: u32, outcome: String) {
        assert!(self.events.outcomes.insert(id, outcome).is_none());
    }

    // consume one bounded matrix operation; output only newly observable events
    fn run(&mut self, case: &str, fields: &[Label], out: &mut String) {
        match fields {
            ["at", offset] => self.ms = BASE_MS.checked_add(offset.parse().unwrap()).unwrap(),
            ["lookup", mode, id, issuer, version] => self.lookup(
                Request {
                    mode: Mode::parse(mode),
                    id: positive(id),
                    version: (*version != "*").then(|| positive(version)),
                },
                issuer,
            ),
            ["meta", mode, issuer, uri] => {
                self.finish_discovery(Mode::parse(mode), issuer, Some(uri))
            }
            ["meta-fail", mode, issuer] => self.finish_discovery(Mode::parse(mode), issuer, None),
            ["keys", load, version] => self.finish_keys(positive(load), Some(positive(version))),
            ["keys-fail", load] => self.finish_keys(positive(load), None),
            _ => panic!("invalid matrix operation: {fields:?}"),
        }
        self.op += 1;
        let events = std::mem::take(&mut self.events);
        let outcomes: Vec<_> = events
            .outcomes
            .into_iter()
            .map(|(id, value)| format!("{id}={value}"))
            .collect();
        writeln!(
            out,
            "{case}\t{}\t{}\t{}\t{}",
            self.op,
            field(&events.discovery),
            field(&events.keys),
            field(&outcomes)
        )
        .unwrap();
    }

    // disallow carrying any synthetic operation across scenario boundaries
    fn assert_drained(&self) {
        assert!(self.discoveries.is_empty());
        assert!(self.fetches.is_empty());
    }
}

// turn a borrow of the selected set into an owned follow-up decision
fn inspect(inspection: Inspection<'_, u32>, version: Option<u32>) -> Selection {
    let found = *inspection.keys;
    // distinguish an opaque matching key from a compatible-cache miss
    if version.is_none_or(|wanted| wanted == found) {
        Selection::Hit(found)
    } else {
        Selection::Miss(inspection.no_match)
    }
}

// only positive request, load and version values occur in the fixture
fn positive(text: &str) -> u32 {
    let value = text.parse().unwrap();
    assert_ne!(value, 0);
    value
}

// keep trace columns stable even when an operation does not emit events
fn field(events: &[String]) -> String {
    // render the agreed missing-column marker
    if events.is_empty() {
        "-".to_owned()
    } else {
        events.join(",")
    }
}

// replay independently of the Node oracle and emit the same trace schema
fn main() {
    let mut trace = Trace::new();
    let mut names = BTreeSet::new();
    let mut case = None;
    let mut out = String::new();
    // execute the matrix one deterministic clock step at a time
    for line in include_str!("jwks_outer_cases.txt").lines().map(str::trim) {
        // skip only whitespace and comments
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        // each declaration starts a fully independent case
        if let ["case", name] = fields.as_slice() {
            trace.assert_drained();
            assert!(names.insert(*name));
            case = Some(*name);
            trace = Trace::new();
        } else {
            trace.run(case.expect("case name"), &fields, &mut out);
        }
    }
    assert!(!names.is_empty());
    trace.assert_drained();
    print!("{out}");
}
