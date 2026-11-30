//! Exercise the public document fill coordinator through inert typed effects.

#![forbid(unsafe_code)]
#![allow(dead_code)]

// use the same canonical routing module as the unified source graph
#[path = "../contract/ssr_routing_source.rs"]
pub mod contract;

mod canonical_resolver;
mod document_admission;
mod document_cache;
mod document_cache_fill;
mod query_policy;
mod route_match;
mod snapshot_generation;
mod snapshot_identity;

use canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity};
use document_admission::PublicDocumentPlan;
use document_cache::{CacheOutcome, DocumentCache, HostProfile};
use document_cache_fill::{
    AdServingCreative, AdServingReadError, AdServingState, AdValidationOutcome,
    DocumentFillEffectError, DocumentFillErrorClass, FilledPublicDocument,
    PublicDocumentFillAttempt, PublicDocumentFillEffects, PublicDocumentFillResult, RefreshWindow,
    RefreshWindowClass, RefreshWindowReadError, coordinate_public_document_fill,
};
use route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route};
use std::collections::VecDeque;
use std::io::{self, BufRead, BufWriter, Write};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

type FillResult = Result<FilledPublicDocument<String>, DocumentFillEffectError>;
type ServingResult = Result<AdServingState<String>, AdServingReadError>;

struct Effects {
    ad_available: bool,
    clock: Mutex<VecDeque<i64>>,
    fill_calls: AtomicUsize,
    fill_results: Mutex<VecDeque<FillResult>>,
    render_calls: AtomicUsize,
    serving_calls: AtomicUsize,
    serving_results: Mutex<VecDeque<ServingResult>>,
}

impl Effects {
    /// build one inert effect port from ordered fixture results
    fn new(clocks: Vec<i64>, serving: Vec<ServingResult>, fills: Vec<FillResult>) -> Self {
        Self {
            ad_available: true,
            clock: Mutex::new(clocks.into()),
            fill_calls: AtomicUsize::new(0),
            fill_results: Mutex::new(fills.into()),
            render_calls: AtomicUsize::new(0),
            serving_calls: AtomicUsize::new(0),
            serving_results: Mutex::new(serving.into()),
        }
    }
}

impl PublicDocumentFillEffects<String> for Effects {
    type Creative = String;

    /// expose whether the inert serving-state port is installed
    fn ad_serving_available(&self) -> bool {
        self.ad_available
    }

    /// pop one deterministic content-clock sample
    fn clock_millis(&self) -> i64 {
        self.clock
            .lock()
            .expect("clock lock")
            .pop_front()
            .expect("clock fixture")
    }

    /// keep all serving decisions at one irrelevant fixture instant
    fn serving_clock_millis(&self) -> i64 {
        500
    }

    /// project the two fixture instants into exact owner window identities
    fn refresh_window_at(
        &self,
        epoch_millis: i64,
    ) -> Result<RefreshWindow, RefreshWindowReadError> {
        // the boundary instant selects the afternoon window
        Ok(if epoch_millis < 100 {
            RefreshWindow {
                classification: RefreshWindowClass::Morning0300,
                id: "2026-07-28T03:00".to_owned(),
            }
        } else {
            RefreshWindow {
                classification: RefreshWindowClass::Afternoon1500,
                id: "2026-07-28T15:00".to_owned(),
            }
        })
    }

    /// pop one authoritative serving-state fixture
    fn resolve_ad_serving_state(
        &self,
        _placement_key: &str,
        _now_millis: i64,
    ) -> Result<AdServingState<Self::Creative>, AdServingReadError> {
        self.serving_calls.fetch_add(1, Ordering::SeqCst);
        self.serving_results
            .lock()
            .expect("serving lock")
            .pop_front()
            .expect("serving fixture")
    }

    /// pop one combined load-and-render fixture
    fn fill(
        &self,
        _attempt: PublicDocumentFillAttempt<'_, Self::Creative>,
    ) -> Result<FilledPublicDocument<String>, DocumentFillEffectError> {
        self.fill_calls.fetch_add(1, Ordering::SeqCst);
        let result = self
            .fill_results
            .lock()
            .expect("fill lock")
            .pop_front()
            .expect("fill fixture");
        // successful and render-stage failures both begin renderer work
        if result.is_ok() || result == Err(DocumentFillEffectError::Render) {
            self.render_calls.fetch_add(1, Ordering::SeqCst);
        }
        result
    }
}

/// construct one admitted canonical public plan
fn plan(pathname: &str, with_ad_binding: bool) -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname,
            raw_search: "",
        },
        Some(StaticTerminalResolver),
    )
    .expect("public route match");
    let ad_placement_binding = with_ad_binding.then(|| CanonicalAdPlacementBinding {
        placement_key: "home".to_owned(),
        route_identity: CanonicalAdRouteIdentity {
            arrival_terminal_id: None,
            canonical_path: matched.canonical_path.clone(),
            departure_terminal_id: None,
            route_id: matched.route.id,
        },
    });
    PublicDocumentPlan {
        ad_placement_binding,
        host: HostProfile::FerryFyi,
        matched,
    }
}

/// construct one valid lowercase fingerprint
fn fingerprint(value: char) -> String {
    std::iter::repeat_n(value, 64).collect()
}

/// construct one valid authoritative home serving result
fn serving(value: char) -> ServingResult {
    Ok(AdServingState {
        creative: Some(AdServingCreative {
            placement_key: "home".to_owned(),
            value: format!("creative-{value}"),
        }),
        fingerprint: fingerprint(value),
        placement_key: "home".to_owned(),
    })
}

/// construct one opaque successful document fill
fn filled(value: &str, cacheable: bool) -> FillResult {
    Ok(FilledPublicDocument {
        cacheable,
        completed_at_millis: 20,
        document: value.to_owned(),
        rendered_at_millis: 10,
    })
}

/// return the external refresh-window class spelling
const fn refresh_class(classification: RefreshWindowClass) -> &'static str {
    match classification {
        RefreshWindowClass::Morning0300 => "03:00",
        RefreshWindowClass::Afternoon1500 => "15:00",
    }
}

/// return the external cache-outcome spelling
const fn cache_outcome(outcome: CacheOutcome) -> &'static str {
    match outcome {
        CacheOutcome::CacheBypassed => "cache_bypassed",
        CacheOutcome::Coalesced => "coalesced",
        CacheOutcome::Failed => "failed",
        CacheOutcome::Hit => "hit",
        CacheOutcome::Miss => "miss",
    }
}

/// return the external safe error-class spelling
const fn error_class(error: DocumentFillErrorClass) -> &'static str {
    match error {
        DocumentFillErrorClass::Capacity => "capacity",
        DocumentFillErrorClass::Integrity => "integrity",
        DocumentFillErrorClass::Loader => "loader",
        DocumentFillErrorClass::Render => "render",
        DocumentFillErrorClass::Unknown => "unknown",
    }
}

/// return the external ad-validation spelling
const fn ad_outcome(outcome: AdValidationOutcome) -> &'static str {
    match outcome {
        AdValidationOutcome::Changed => "changed",
        AdValidationOutcome::Error => "error",
        AdValidationOutcome::NotApplicable => "not-applicable",
        AdValidationOutcome::Stable => "stable",
    }
}

/// serialize one coordinator result in the runtime telemetry field order
fn observation(result: &PublicDocumentFillResult<String>) -> String {
    let (status, metadata) = match result {
        PublicDocumentFillResult::Served { metadata, .. } => (200, metadata),
        PublicDocumentFillResult::Failed { metadata } => (503, metadata),
    };
    let refresh_id = metadata
        .refresh_window
        .as_ref()
        .map_or("-", |window| window.id.as_str());
    let refresh_class = metadata
        .refresh_window
        .as_ref()
        .map_or("-", |window| refresh_class(window.classification));
    format!(
        "{status}:{}:{}:{}:{}:{}:{refresh_id}:{refresh_class}:{}:{}",
        cache_outcome(metadata.cache_outcome),
        metadata.error_class.map_or("-", error_class),
        metadata.ad_resolution_count,
        metadata.ad_retry_count,
        ad_outcome(metadata.ad_validation_outcome),
        metadata.render_count,
        metadata.snapshot_load_count,
    )
}

/// build one exact scenario's port inputs and request count
fn scenario(
    name: &str,
) -> (
    &'static str,
    bool,
    bool,
    Vec<i64>,
    Vec<ServingResult>,
    Vec<FillResult>,
    usize,
) {
    match name {
        "static-miss-hit" => (
            "/about",
            false,
            true,
            vec![0, 0],
            vec![],
            vec![filled("about", true)],
            2,
        ),
        "home-miss-hit" => (
            "/",
            true,
            true,
            vec![0, 0, 0],
            vec![serving('a'), serving('a'), serving('a')],
            vec![filled("home", true)],
            2,
        ),
        "home-churn" => (
            "/",
            true,
            true,
            vec![0, 0, 0, 0, 0, 0],
            vec![
                serving('a'),
                serving('b'),
                serving('a'),
                serving('b'),
                serving('a'),
                serving('b'),
            ],
            vec![filled("a", true), filled("b", true), filled("c", true)],
            1,
        ),
        "home-pre-error" => (
            "/",
            true,
            true,
            vec![0],
            vec![Err(AdServingReadError::Loader)],
            vec![],
            1,
        ),
        "home-final-error" => (
            "/",
            true,
            true,
            vec![0],
            vec![serving('a'), Err(AdServingReadError::Loader)],
            vec![filled("rejected", true)],
            1,
        ),
        "home-cache-disabled" => (
            "/",
            true,
            false,
            vec![0, 0],
            vec![serving('a'), serving('a')],
            vec![filled("temporary", true)],
            1,
        ),
        "home-warm-then-error" => (
            "/",
            true,
            true,
            vec![0, 0, 0],
            vec![serving('a'), serving('a'), Err(AdServingReadError::Loader)],
            vec![filled("warm", true)],
            2,
        ),
        "home-invalid-state" => (
            "/",
            true,
            true,
            vec![0],
            vec![Ok(AdServingState {
                creative: Some(AdServingCreative {
                    placement_key: "home".to_owned(),
                    value: "creative-a".to_owned(),
                }),
                fingerprint: "bad".to_owned(),
                placement_key: "home".to_owned(),
            })],
            vec![],
            1,
        ),
        "today-cross-window" => (
            "/today",
            false,
            true,
            vec![0, 100, 100, 100, 100],
            vec![],
            vec![filled("old", true), filled("new", true)],
            3,
        ),
        "today-uncacheable" => (
            "/today",
            false,
            true,
            vec![0, 0, 0, 0, 0],
            vec![],
            vec![filled("warming", false), filled("settled", true)],
            3,
        ),
        "fill-loader" => (
            "/about",
            false,
            true,
            vec![0],
            vec![],
            vec![Err(DocumentFillEffectError::Loader)],
            1,
        ),
        "fill-integrity" => (
            "/about",
            false,
            true,
            vec![0],
            vec![],
            vec![Err(DocumentFillEffectError::Integrity)],
            1,
        ),
        "fill-render" => (
            "/about",
            false,
            true,
            vec![0],
            vec![],
            vec![Err(DocumentFillEffectError::Render)],
            1,
        ),
        _ => panic!("unknown scenario: {name}"),
    }
}

/// execute and serialize one named scenario
fn run_scenario(name: &str) -> String {
    let (pathname, with_ad, cache_enabled, clocks, serving, fills, request_count) = scenario(name);
    let cache = DocumentCache::default();
    let effects = Effects::new(clocks, serving, fills);
    let plan = plan(pathname, with_ad);
    let mut observations = Vec::new();
    // preserve sequential request and cache effects within the scenario
    for _ in 0..request_count {
        let result = coordinate_public_document_fill(&plan, cache_enabled, &cache, &effects);
        observations.push(observation(&result));
    }
    let sizes = cache.sizes();
    [
        name.to_owned(),
        observations.join(";"),
        sizes.dynamic.to_string(),
        sizes.static_entries.to_string(),
        effects.serving_calls.load(Ordering::SeqCst).to_string(),
        effects.fill_calls.load(Ordering::SeqCst).to_string(),
        effects.render_calls.load(Ordering::SeqCst).to_string(),
    ]
    .join("\t")
}

/// emit one observation for every named input scenario
fn main() -> io::Result<()> {
    let mut output = BufWriter::new(io::stdout().lock());
    // process fixture scenarios in deterministic input order
    for line in io::stdin().lock().lines() {
        writeln!(output, "{}", run_scenario(&line?))?;
    }
    output.flush()
}
