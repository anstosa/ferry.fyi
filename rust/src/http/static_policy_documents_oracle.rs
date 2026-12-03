//! Compare the Rust policy routes using only inert Node fixture inputs.

#![forbid(unsafe_code)]

pub mod api_policy;
pub mod buffered_response;
pub mod cache;
#[path = "../discovery/mod.rs"]
pub mod discovery;
pub mod http {
    pub use crate::cache;
}
#[path = "static_dispatch_fixtures.rs"]
mod dispatch_fixtures;
pub mod freshness;
pub mod http_entity_digest;
pub mod js_safe_integer;
pub mod rate_limit;
pub mod response_location;
pub mod static_asset;
pub mod static_asset_lookup;
pub mod static_compression_policy;
pub mod static_discovery_endpoints;
pub mod static_dispatch;
pub mod static_file_response;
pub mod static_index_redirect;
pub mod static_llms_policy;
pub mod static_policy_documents;
pub mod static_policy_router;
pub mod static_range;
pub mod static_sitemap_policy;

use cache::CacheHeaders;
use freshness::Freshness;
use rate_limit::LimitHit;
use static_discovery_endpoints::{StaticDiscoveryEffects, StoredCrawlerPolicy};
use static_llms_policy::{LlmsLocation, StaticLlmsEffects};
use static_policy_documents::{
    PublishedPolicyFile, STATIC_POLICY, StaticOptions, StaticPolicyFailure, StaticPolicyFiles,
    StaticPolicyOutcome, StaticPolicyQuota,
};
use static_policy_router::{StaticPolicyEffects, serve_static_policy};
use static_sitemap_policy::{SitemapTerminal, SitemapVessel, StaticSitemapEffects};
use std::{
    cell::RefCell,
    fmt::Write as _,
    future::{Future, ready},
    io::{self, BufRead, BufWriter, Write},
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

struct Fixture {
    primary: Option<Vec<u8>>,
    fallback: Option<Vec<u8>>,
    read_failure: bool,
    hits: u64,
    trace: Rc<RefCell<Vec<String>>>,
    indexing: bool,
    feature: bool,
    failure_stage: &'static str,
    crawler_policy: StoredCrawlerPolicy,
}

impl Fixture {
    /// Select the bytes of a known candidate without touching the filesystem.
    fn location(&mut self, file: PublishedPolicyFile) -> &mut Option<Vec<u8>> {
        match file {
            PublishedPolicyFile::OpenApiRoot | PublishedPolicyFile::SecurityWellKnown => {
                &mut self.primary
            }
            PublishedPolicyFile::OpenApiStatic | PublishedPolicyFile::SecurityStatic => {
                &mut self.fallback
            }
        }
    }
}

impl StaticPolicyEffects<&'static str> for Fixture {
    /// Use actual draft-8 Rust composition for the same frozen quota inputs.
    fn take_policy_slot(&mut self) -> StaticPolicyQuota {
        self.trace.borrow_mut().push("quota".to_owned());
        let used = self.hits;
        self.hits = self.hits.saturating_add(1);
        const NOW: u64 = 1_750_000_000_000;
        StaticPolicyQuota::from_hit(
            LimitHit {
                limit: STATIC_POLICY.default_limit,
                used,
                reset_at_ms: NOW + STATIC_POLICY.window_ms,
            },
            NOW,
            // sha256 prefix for the single reserved documentation address 192.0.2.7
            [0x37, 0xda, 0xd6, 0x77, 0xcf, 0x0b],
        )
    }
}

impl StaticPolicyFiles for Fixture {
    type Error = &'static str;

    /// Prove which identities were consulted before opening a fake file.
    fn exists(&mut self, location: PublishedPolicyFile) -> bool {
        self.trace
            .borrow_mut()
            .push(format!("exists:{}", location.relative_path()));
        self.location(location).is_some()
    }

    /// Simulate one selected read and keep the failure observable in the trace.
    fn read(&mut self, location: PublishedPolicyFile) -> Result<Vec<u8>, Self::Error> {
        self.trace
            .borrow_mut()
            .push(format!("read:{}", location.relative_path()));
        if self.read_failure {
            return Err("read");
        }
        self.location(location).take().ok_or("read")
    }
}

impl StaticDiscoveryEffects for Fixture {
    type Error = &'static str;

    /// Emulate the current singleton read in trace order.
    fn read_crawler_policy(
        &self,
    ) -> impl Future<Output = Result<StoredCrawlerPolicy, Self::Error>> + Send {
        self.trace.borrow_mut().push("policy".to_owned());
        ready(if self.failure_stage == "policy" {
            Err("policy")
        } else {
            Ok(self.crawler_policy.clone())
        })
    }

    /// Leave the published announcements read observable even if its result is unused.
    fn read_public_announcements(&self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.borrow_mut().push("announcements".to_owned());
        ready(if self.failure_stage == "announcements" {
            Err("announcements")
        } else {
            Ok(())
        })
    }
}

impl StaticLlmsEffects for Fixture {
    type Error = &'static str;

    /// Prove only trusted config selects the override; never use the target URL.
    fn read_llms(&mut self, location: LlmsLocation<'_>) -> Result<Vec<u8>, Self::Error> {
        let label = match location {
            LlmsLocation::DistributionLlms => "read:llms.txt",
            LlmsLocation::ConfiguredOverride(path) => {
                assert_eq!(path, "/inert-policy-override/llms.txt");
                "read:configured"
            }
        };
        self.trace.borrow_mut().push(label.to_owned());
        if self.read_failure {
            return Err("read");
        }
        self.primary.take().ok_or("read")
    }

    /// Observe the persisted content read before the independent feature read.
    fn read_leaderboard_indexing(
        &mut self,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        self.trace.borrow_mut().push("content".to_owned());
        ready(if self.failure_stage == "content" {
            Err("content")
        } else {
            Ok(self.indexing)
        })
    }

    /// Keep the feature read observable even when persisted indexing is false.
    fn read_leaderboard_feature(
        &mut self,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        self.trace.borrow_mut().push("feature".to_owned());
        ready(if self.failure_stage == "feature" {
            Err("feature")
        } else {
            Ok(self.feature)
        })
    }
}

// non-sitemap cases fail immediately if the dispatcher leaks into another store
impl StaticSitemapEffects for Fixture {
    type Error = &'static str;

    /// Guard a store outside these cases.
    fn read_terminals(
        &self,
    ) -> impl Future<Output = Result<Vec<SitemapTerminal>, Self::Error>> + Send {
        std::future::poll_fn(|_| panic!("unexpected sitemap terminal read"))
    }

    /// Guard a store outside these cases.
    fn read_vessels(&self) -> Result<Vec<SitemapVessel>, Self::Error> {
        panic!("unexpected sitemap vessel read")
    }

    /// Detect accidental generation for a different document.
    fn note_generation(&self) {
        panic!("unexpected sitemap generation")
    }

    /// Guard the sitemap-only feature read.
    fn read_leaderboard_feature(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        std::future::poll_fn(|_| panic!("unexpected sitemap feature read"))
    }

    /// Guard the sitemap-only content read.
    fn read_leaderboard_indexing(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        std::future::poll_fn(|_| panic!("unexpected sitemap content read"))
    }
}

/// Poll only fixtures whose effects are immediately ready.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected fixture wait"),
    }
}

/// Keep missing files and empty regular files distinct.
fn unhex(value: &str) -> Option<Vec<u8>> {
    if value == "-" {
        return None;
    }
    assert!(value.len().is_multiple_of(2) && value.is_ascii());
    Some(
        (0..value.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&value[at..at + 2], 16).unwrap())
            .collect(),
    )
}

/// Preserve no body separately from a defined empty entity.
fn body_hex(value: Option<Vec<u8>>) -> String {
    let Some(bytes) = value else {
        return "-".into();
    };
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(hex, "{byte:02x}").unwrap();
    }
    hex
}

/// Format the compared fields without introducing unrelated transport headers.
fn fields(cache: CacheHeaders, quota: StaticPolicyQuota) -> String {
    [
        cache.cache_control.unwrap_or("-").to_owned(),
        cache.cdn_cache_control.unwrap_or("-").to_owned(),
        cache.surrogate_control.unwrap_or("-").to_owned(),
        quota.rate_limit.unwrap_or_else(|| "-".into()),
        quota.rate_limit_policy.unwrap_or_else(|| "-".into()),
        quota
            .retry_after_secs
            .map_or_else(|| "-".into(), |seconds| seconds.to_string()),
    ]
    .join("\t")
}

/// Run one row through the production-shaped Rust ports, never reference answers.
fn observe(line: &str) -> String {
    let requested: Vec<_> = line.split('\t').collect();
    let &[
        id,
        method,
        pathname,
        primary,
        fallback,
        failure,
        hits,
        none,
        cache,
        modified,
        mode,
        indexing,
        feature,
        failure_stage,
        override_path,
    ] = requested.as_slice()
    else {
        panic!("unexpected policy fixture shape");
    };
    let mut effects = Fixture {
        primary: unhex(primary),
        fallback: unhex(fallback),
        read_failure: failure == "1",
        hits: hits.parse().unwrap(),
        trace: Rc::default(),
        indexing: indexing == "1",
        feature: feature == "1",
        failure_stage: match failure_stage {
            "content" => "content",
            "feature" => "feature",
            "policy" => "policy",
            "announcements" => "announcements",
            _ => "-",
        },
        crawler_policy: StoredCrawlerPolicy {
            ai_crawlers: (mode == "robots").then(|| indexing.to_owned()),
            disallow_paths: (mode == "robots" && feature != "-").then(|| {
                feature
                    .split('|')
                    .filter(|entry| *entry != "~")
                    .map(|entry| (entry != "!").then(|| entry.to_owned()))
                    .collect()
            }),
        },
    };
    let request = Freshness {
        if_none_match: (none != "-").then_some(none),
        cache_control: (cache != "-").then_some(cache),
        if_modified_since_ms: modified.parse().ok(),
    };
    let outcome = settle(serve_static_policy(
        method,
        pathname,
        (override_path == "1").then_some("/inert-policy-override/llms.txt"),
        request,
        &mut effects,
    ));
    match outcome {
        StaticPolicyOutcome::Continue => format!("{id}\tcontinue"),
        StaticPolicyOutcome::Options(plan) => [
            id.to_owned(),
            "options".to_owned(),
            StaticOptions::STATUS.to_string(),
            fields(plan.cache, StaticPolicyQuota::default()),
            StaticOptions::ALLOW.into(),
            StaticOptions::CONTENT_TYPE.into(),
            StaticOptions::CONTENT_LENGTH.to_string(),
            StaticOptions::CONTENT_TYPE_OPTIONS.into(),
            body_hex(Some(StaticOptions::ALLOW.as_bytes().to_vec())),
            effects.trace.borrow().join(","),
        ]
        .join("\t"),
        StaticPolicyOutcome::Forward {
            failure,
            cache,
            quota,
        } => {
            let failure = match failure {
                StaticPolicyFailure::Missing(first) => format!("missing:{}", first.relative_path()),
                StaticPolicyFailure::Read(stage) => stage.into(),
                StaticPolicyFailure::Sitemap(_) => panic!("unexpected sitemap failure"),
            };
            format!(
                "{id}\tforward\t{failure}\t{}\t{}",
                fields(cache, quota),
                effects.trace.borrow().join(",")
            )
        }
        StaticPolicyOutcome::Send {
            status,
            cache,
            quota,
            content_type,
            etag,
            content_length,
            body,
        } => [
            id.to_owned(),
            "send".to_owned(),
            status.to_string(),
            fields(cache, quota),
            content_type.unwrap_or("-").to_owned(),
            etag.unwrap_or_else(|| "-".into()),
            content_length.map_or_else(|| "-".into(), |length| length.to_string()),
            body_hex(body),
            effects.trace.borrow().join(","),
        ]
        .join("\t"),
    }
}

/// Requests across different documents share quota but unrelated methods do not.
#[cfg(test)]
#[test]
fn policy_routes_share_one_counter() {
    let mut fixture = Fixture {
        primary: Some(b"{}".to_vec()),
        fallback: None,
        read_failure: false,
        hits: 599,
        trace: Rc::default(),
        indexing: false,
        feature: false,
        failure_stage: "-",
        crawler_policy: StoredCrawlerPolicy::default(),
    };
    let cases = [
        ("HEAD", "/.WELL-KNOWN/assetlinks.json/", Some(200)),
        ("GET", "/openapi.json", Some(200)),
        ("POST", "/sitemap.xml", None),
        ("GET", "/robots.txt//", None),
        ("GET", "/SiTeMaP.XmL/", Some(429)),
        ("GET", "/robots.txt", Some(429)),
    ];
    // observe all requests on the same fixture without reinitializing quota
    for (method, pathname, expected) in cases {
        let result = settle(serve_static_policy(
            method,
            pathname,
            None,
            Freshness::default(),
            &mut fixture,
        ));
        match result {
            StaticPolicyOutcome::Send { status, .. } => assert_eq!(Some(status), expected),
            StaticPolicyOutcome::Continue => assert_eq!(None, expected),
            StaticPolicyOutcome::Options(_) => panic!("unexpected preflight case"),
            StaticPolicyOutcome::Forward { .. } => panic!("unexpected failure in quota sequence"),
        }
    }
    assert_eq!(
        *fixture.trace.borrow(),
        [
            "quota",
            "quota",
            "exists:openapi.json",
            "read:openapi.json",
            "quota",
            "quota"
        ]
    );
}

/// Use only fixture inputs from stdin and emit one Rust result per row.
fn main() -> io::Result<()> {
    let mut output = BufWriter::new(io::stdout().lock());
    for input in io::stdin().lock().lines() {
        let line = input?;
        // the combined fixture exercises the same policy ports in the full route order
        let observation = if line.starts_with("dispatch-") {
            dispatch_fixtures::observe(&line)
        } else {
            observe(&line)
        };
        writeln!(output, "{observation}")?;
    }
    output.flush()
}
