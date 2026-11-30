//! Compare the live sitemap computation without its production stores.

#![forbid(unsafe_code)]

pub mod api_policy;
pub mod buffered_response;
pub mod cache;
#[path = "../discovery/mod.rs"]
pub mod discovery;
pub mod http {
    pub use crate::cache;
}
pub mod freshness;
pub mod http_entity_digest;
pub mod js_safe_integer;
pub mod rate_limit;
pub mod static_discovery_endpoints;
pub mod static_llms_policy;
pub mod static_policy_documents;
pub mod static_policy_router;
pub mod static_sitemap_policy;

use static_discovery_endpoints::{StaticDiscoveryEffects, StoredCrawlerPolicy};
use static_llms_policy::{LlmsLocation, StaticLlmsEffects};
use static_policy_documents::{PublishedPolicyFile, StaticPolicyFiles, StaticPolicyQuota};
use static_policy_router::{StaticPolicyEffects, serve_static_policy};
use static_sitemap_policy::{
    SeoPlace, SitemapError, SitemapTerminal, SitemapVessel, StaticSitemapEffects, generate_sitemap,
};
use std::{
    cell::RefCell,
    fmt::Write as _,
    future::{Future, ready},
    io::{self, BufRead, BufWriter, Write},
    pin::pin,
    task::{Context, Poll, Waker},
};

struct Fixture<'a> {
    terminals: Vec<SitemapTerminal>,
    vessels: Vec<SitemapVessel>,
    feature: bool,
    indexing: bool,
    failure: &'a str,
    trace: RefCell<Vec<&'static str>>,
}

impl Fixture<'_> {
    /// Record each effect before returning its result.
    fn attempt(&self, name: &'static str) -> Result<(), &'static str> {
        self.trace.borrow_mut().push(name);
        if self.failure == name {
            Err(name)
        } else {
            Ok(())
        }
    }
}

impl StaticPolicyEffects<&'static str> for Fixture<'_> {
    /// Supply an inert outer policy slot for direct route checks.
    fn take_policy_slot(&mut self) -> StaticPolicyQuota {
        self.trace.borrow_mut().push("quota");
        StaticPolicyQuota {
            blocked: self.failure == "quota",
            ..Default::default()
        }
    }
}

impl StaticSitemapEffects for Fixture<'_> {
    type Error = &'static str;

    /// Reproduce the already ordered typed cache values, or inject a read failure.
    fn read_terminals(
        &self,
    ) -> impl Future<Output = Result<Vec<SitemapTerminal>, Self::Error>> + Send {
        ready(self.attempt("terminal").map(|()| self.terminals.clone()))
    }

    /// Return ordered vessel fixtures independently of the terminal map.
    fn read_vessels(&self) -> Result<Vec<SitemapVessel>, Self::Error> {
        self.attempt("vessel").map(|()| self.vessels.clone())
    }

    /// Observe exactly when nonempty generation is admitted.
    fn note_generation(&self) {
        self.trace.borrow_mut().push("log");
    }

    /// Keep feature admission visible even when it will be rejected.
    fn read_leaderboard_feature(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(self.attempt("feature").map(|()| self.feature))
    }

    /// Keep the logically independent live content read observable.
    fn read_leaderboard_indexing(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(self.attempt("content").map(|()| self.indexing))
    }
}

// sitemap cases never permit effects from the other policy routes
impl StaticPolicyFiles for Fixture<'_> {
    type Error = &'static str;

    /// Guard a store outside these cases.
    fn exists(&mut self, _: PublishedPolicyFile) -> bool {
        panic!("unexpected public file probe")
    }

    /// Guard a store outside these cases.
    fn read(&mut self, _: PublishedPolicyFile) -> Result<Vec<u8>, Self::Error> {
        panic!("unexpected public file read")
    }
}

impl StaticDiscoveryEffects for Fixture<'_> {
    type Error = &'static str;

    /// Catch accidental dispatch into robots.
    fn read_crawler_policy(
        &self,
    ) -> impl Future<Output = Result<StoredCrawlerPolicy, Self::Error>> + Send {
        std::future::poll_fn(|_| panic!("unexpected crawler settings read"))
    }

    /// Catch accidental dispatch into robots.
    fn read_public_announcements(&self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        std::future::poll_fn(|_| panic!("unexpected announcement read"))
    }
}

impl StaticLlmsEffects for Fixture<'_> {
    type Error = &'static str;

    /// Catch accidental dispatch into llms.
    fn read_llms(&mut self, _: LlmsLocation<'_>) -> Result<Vec<u8>, Self::Error> {
        panic!("unexpected llms file read")
    }

    /// The sitemap has its own concurrent content effect.
    fn read_leaderboard_indexing(
        &mut self,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        std::future::poll_fn(|_| panic!("unexpected sequential llms content read"))
    }

    /// The sitemap has its own concurrent feature effect.
    fn read_leaderboard_feature(
        &mut self,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        std::future::poll_fn(|_| panic!("unexpected sequential llms feature read"))
    }
}

/// Decode only the inert UTF-8 fixture transport.
fn decode(text: &str) -> String {
    assert!(text.is_ascii() && text.len().is_multiple_of(2));
    String::from_utf8(
        (0..text.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
            .collect(),
    )
    .unwrap()
}

/// Safely format XML or error text as a single record.
fn hex(text: &str) -> String {
    let mut output = String::with_capacity(text.len() * 2);
    for byte in text.bytes() {
        write!(output, "{byte:02x}").unwrap();
    }
    output
}

/// Project the three possibly Unicode terminal fields from one fixture row.
fn place(row: &str) -> SeoPlace {
    let values: Vec<_> = row.split(',').collect();
    let &[id, slug, name] = values.as_slice() else {
        panic!("unexpected fixture place")
    };
    SeoPlace {
        id: decode(id),
        name: decode(name),
        slug: decode(slug),
    }
}

struct Wire<'a> {
    method: &'a str,
    pathname: &'a str,
    if_none_match: Option<&'a str>,
}

/// Keep source order and nonrecursive mate IDs exactly as provided.
fn load_fixture(line: &str) -> (&str, Fixture<'_>, Option<Wire<'_>>) {
    let fields: Vec<_> = line.split('\t').collect();
    let &[
        name,
        feature,
        indexing,
        failure,
        terminals,
        vessels,
        method,
        pathname,
        none,
    ] = fields.as_slice()
    else {
        panic!("unexpected sitemap fixture row");
    };
    let terminals = terminals
        .split(';')
        .filter(|row| !row.is_empty())
        .map(|row| {
            let mut members = row.split('@');
            let place_value = place(members.next().unwrap());
            SitemapTerminal {
                place: place_value,
                mates: members.map(place).collect(),
            }
        })
        .collect();
    let vessels = vessels
        .split(';')
        .filter(|row| !row.is_empty())
        .map(|row| {
            let (id, name) = row.split_once(',').unwrap();
            SitemapVessel {
                id: decode(id),
                name: decode(name),
            }
        })
        .collect();
    (
        name,
        Fixture {
            terminals,
            vessels,
            feature: feature == "1",
            indexing: indexing == "1",
            failure,
            trace: RefCell::new(Vec::new()),
        },
        (method != "-").then_some(Wire {
            method,
            pathname,
            if_none_match: (none != "-").then_some(none),
        }),
    )
}

/// Execute futures in private without an application event loop or network.
fn settle<T>(effect: impl Future<Output = T>) -> T {
    let mut effect = pin!(effect);
    match effect
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected fixture wait"),
    }
}

/// Compare actual computed XML and private failure text, without exposing errors on HTTP.
fn observe(input: &str) -> String {
    let (name, mut fixture, wire) = load_fixture(input);
    // preserve exact method and path while using the single route admission gate
    if let Some(wire) = wire {
        return wire_observation(name, &wire, &mut fixture);
    }
    let (label, value) = match settle(generate_sitemap(&fixture)) {
        Ok(value) => ("xml", value),
        Err(error) => (
            "error",
            match error {
                SitemapError::Effect(stage) => format!("effect:{stage}"),
                SitemapError::NoTerminals => String::new(),
                SitemapError::DescriptionAudit(reason) => reason,
                SitemapError::UnclassifiedPath => "unclassified canonical path".into(),
            },
        ),
    };
    format!(
        "{name}\t{label}\t{}\t{}",
        hex(&value),
        fixture.trace.borrow().join(",")
    )
}

/// Compare the uncompressed HTTP headers and actual body against the source route.
fn wire_observation(name: &str, wire: &Wire<'_>, fixture: &mut Fixture<'_>) -> String {
    use freshness::Freshness;
    use static_policy_documents::StaticPolicyOutcome;
    let result = settle(serve_static_policy(
        wire.method,
        wire.pathname,
        None,
        Freshness {
            if_none_match: wire.if_none_match,
            ..Default::default()
        },
        fixture,
    ));
    match result {
        StaticPolicyOutcome::Continue => format!("{name}\tcontinue"),
        StaticPolicyOutcome::Options(_) => panic!("preflight is covered by the policy oracle"),
        StaticPolicyOutcome::Send {
            status,
            cache,
            etag,
            content_type,
            content_length,
            body,
            ..
        } => [
            name.to_owned(),
            "wire".to_owned(),
            status.to_string(),
            cache.cache_control.unwrap_or("-").to_owned(),
            cache.cdn_cache_control.unwrap_or("-").to_owned(),
            cache.surrogate_control.unwrap_or("-").to_owned(),
            etag.unwrap_or_else(|| "-".into()),
            content_type.unwrap_or("-").to_owned(),
            content_length.map_or_else(|| "-".into(), |value| value.to_string()),
            body.map_or_else(
                || "-".into(),
                |bytes| hex(&String::from_utf8(bytes).unwrap()),
            ),
            fixture.trace.borrow().join(","),
        ]
        .join("\t"),
        StaticPolicyOutcome::Forward { .. } => panic!("unexpected wire fixture error"),
    }
}

/// Emit one exact comparison record per inert case.
fn main() -> io::Result<()> {
    let mut output = BufWriter::new(io::stdout().lock());
    for input in io::stdin().lock().lines() {
        writeln!(output, "{}", observe(&input?))?;
    }
    output.flush()
}

/// Reject quota before all reads and reuse buffered HEAD and ETag negotiation.
#[cfg(test)]
#[test]
fn quota_precedes_all_live_reads() {
    use freshness::Freshness;
    use static_policy_documents::StaticPolicyOutcome;
    let (_, mut fixture, _) = load_fixture("case\t0\t0\tquota\t\t\t-\t-\t-");
    let outcome = settle(serve_static_policy(
        "HEAD",
        "/sitemap.xml",
        None,
        Freshness::default(),
        &mut fixture,
    ));
    assert!(matches!(
        outcome,
        StaticPolicyOutcome::Send {
            status: 429,
            body: None,
            ..
        }
    ));
    assert_eq!(*fixture.trace.borrow(), ["quota"]);
    fixture.failure = "-";
    let outcome = settle(serve_static_policy(
        "GET",
        "/sitemap.xml",
        None,
        Freshness::default(),
        &mut fixture,
    ));
    assert!(matches!(outcome, StaticPolicyOutcome::Forward { .. }));
    assert_eq!(
        *fixture.trace.borrow(),
        ["quota", "quota", "terminal", "vessel"]
    );
}
