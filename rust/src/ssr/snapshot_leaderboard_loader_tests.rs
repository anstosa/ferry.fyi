//! Exercise the unmounted leaderboard loader through exact fake read ports.

// the standalone root compiles the complete production loader boundary
#![allow(dead_code)]
// snapshot admission owns a private scalar module beside the public writer module
#![allow(clippy::duplicate_mod)]
#![forbid(unsafe_code)]

mod admission;
mod canonical_resolver;
// generated contract re-exports are public in the production crate root
#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;
mod document_admission;
mod document_cache;
mod document_render;
mod protocol;
mod query_policy;
mod render_request;
mod route_match;
mod snapshot_home;
mod snapshot_identity;
mod snapshot_json;
mod snapshot_leaderboard_document;
mod snapshot_leaderboard_loader;
mod snapshot_leaderboard_sources;
mod snapshot_scalars;
mod supervisor;

use contract::{Leaderboard, LeaderboardPeriod};
use document_admission::PublicDocumentPlan;
use document_cache::HostProfile;
use document_render::{DocumentLoad, SnapshotLoad, SnapshotLoadFailure};
use route_match::{ParsedPublicUrl, match_public_ssr_route};
use snapshot_home::HomeNotices;
use snapshot_leaderboard_loader::{
    LeaderboardContentRead, LeaderboardReadRequest, LeaderboardResultRead,
    LeaderboardSnapshotServices, LeaderboardSourceUnavailable, LeaderboardTerminalsRead,
    LeaderboardVesselsRead, load_leaderboard_snapshot,
};
use snapshot_leaderboard_sources::{
    LeaderboardPublicContent, LeaderboardTerminalSummary, LeaderboardVesselSummary,
};
use std::{
    cell::RefCell,
    io::{self, BufRead},
};

const RENDERED_AT_MILLIS: u64 = 1_775_000_000_000;
const EMPTY_NOTICES: HomeNotices<'static> = HomeNotices {
    announcements: &[],
    maintenance_enabled: false,
    maintenance_message: "",
};

/// Construct one canonical public plan without ad state.
fn leaderboard_plan(path: &str) -> PublicDocumentPlan {
    PublicDocumentPlan {
        ad_placement_binding: None,
        host: HostProfile::FerryFyi,
        matched: match_public_ssr_route(
            ParsedPublicUrl {
                hostname: "ferry.fyi",
                pathname: path,
                raw_search: "",
            },
            None,
        )
        .expect("leaderboard route"),
    }
}

/// Construct one adjacent public plan for dispatch rejection.
fn today_plan() -> PublicDocumentPlan {
    PublicDocumentPlan {
        ad_placement_binding: None,
        host: HostProfile::FerryFyi,
        matched: match_public_ssr_route(
            ParsedPublicUrl {
                hostname: "ferry.fyi",
                pathname: "/today",
                raw_search: "",
            },
            None,
        )
        .expect("today route"),
    }
}

/// Build one exact load URL from an admitted canonical path.
fn request<'a>(plan: &'a PublicDocumentPlan, url: &'a str) -> SnapshotLoad<'a> {
    SnapshotLoad {
        selected: DocumentLoad::Public(plan),
        canonical_url: url,
        rendered_at_ms: RENDERED_AT_MILLIS,
    }
}

#[derive(Clone, Copy)]
struct ContentFixture {
    indexing: bool,
}

impl LeaderboardContentRead for ContentFixture {
    /// Borrow the exact notice and crawler consent fields.
    fn with_public_value<T>(&self, use_value: impl FnOnce(LeaderboardPublicContent<'_>) -> T) -> T {
        use_value(LeaderboardPublicContent {
            leaderboard_indexing_enabled: self.indexing,
            notices: EMPTY_NOTICES,
        })
    }
}

#[derive(Clone)]
struct TerminalsFixture(Vec<LeaderboardTerminalSummary<'static>>);

impl LeaderboardTerminalsRead for TerminalsFixture {
    /// Borrow the adapter-owned terminal object projection.
    fn with_public_values<T>(
        &self,
        use_values: impl FnOnce(&[LeaderboardTerminalSummary<'_>]) -> T,
    ) -> T {
        use_values(&self.0)
    }
}

#[derive(Clone)]
struct VesselsFixture(Vec<LeaderboardVesselSummary<'static>>);

impl LeaderboardVesselsRead for VesselsFixture {
    /// Borrow the adapter-owned vessel object projection.
    fn with_public_values<T>(
        &self,
        use_values: impl FnOnce(&[LeaderboardVesselSummary<'_>]) -> T,
    ) -> T {
        use_values(&self.0)
    }
}

#[derive(Clone)]
struct LeaderboardFixture(Leaderboard);

impl LeaderboardResultRead for LeaderboardFixture {
    /// Borrow the privacy-filtered result without copying ranks.
    fn with_public_value<T>(&self, use_value: impl FnOnce(&Leaderboard) -> T) -> T {
        use_value(&self.0)
    }
}

struct Services {
    content_indexing: bool,
    enabled: bool,
    fail_at: Option<&'static str>,
    leaderboard: Leaderboard,
    terminals: Vec<LeaderboardTerminalSummary<'static>>,
    trace: RefCell<Vec<String>>,
    vessels: Vec<LeaderboardVesselSummary<'static>>,
}

impl Services {
    /// Construct complete canonical fake public data.
    fn complete() -> Self {
        Self {
            content_indexing: true,
            enabled: true,
            fail_at: None,
            leaderboard: Leaderboard {
                entity_id: "5".to_owned(),
                period: LeaderboardPeriod::All,
                ranks: Vec::new(),
            },
            terminals: vec![LeaderboardTerminalSummary {
                id: "5",
                name: "Clinton",
                source_key: "5",
            }],
            trace: RefCell::new(Vec::new()),
            vessels: vec![LeaderboardVesselSummary {
                id: "v1",
                name: "Walla Walla",
                source_key: "v1",
            }],
        }
    }

    /// Record one attempted source before returning its configured state.
    fn source(&self, name: &str) -> Result<(), LeaderboardSourceUnavailable> {
        self.trace.borrow_mut().push(name.to_owned());
        // failures stay transient and never manufacture a successful value
        if self.fail_at == Some(name) {
            return Err(LeaderboardSourceUnavailable);
        }
        Ok(())
    }

    /// Return the exact observed source invocation order.
    fn trace(&self) -> Vec<String> {
        self.trace.borrow().clone()
    }
}

impl LeaderboardSnapshotServices for Services {
    type Content = ContentFixture;
    type Leaderboard = LeaderboardFixture;
    type Terminals = TerminalsFixture;
    type Vessels = VesselsFixture;

    /// Read feature consent first.
    fn read_leaderboards_enabled(&self) -> Result<bool, LeaderboardSourceUnavailable> {
        self.source("features")?;
        Ok(self.enabled)
    }

    /// Read public content only after the feature is enabled.
    fn read_content(&self) -> Result<Self::Content, LeaderboardSourceUnavailable> {
        self.source("content")?;
        Ok(ContentFixture {
            indexing: self.content_indexing,
        })
    }

    /// Return the held terminal object after recording its read.
    fn read_terminals(&self) -> Result<Self::Terminals, LeaderboardSourceUnavailable> {
        self.source("terminals")?;
        Ok(TerminalsFixture(self.terminals.clone()))
    }

    /// Return the held vessel object after recording its read.
    fn read_vessels(&self) -> Result<Self::Vessels, LeaderboardSourceUnavailable> {
        self.source("vessels")?;
        Ok(VesselsFixture(self.vessels.clone()))
    }

    /// Record the exact detail kind, id and period issued by the loader.
    fn read_leaderboard(
        &self,
        request: LeaderboardReadRequest<'_>,
    ) -> Result<Self::Leaderboard, LeaderboardSourceUnavailable> {
        self.source("leaderboard")?;
        self.trace.borrow_mut().push(format!(
            "query:{}:{}:{}",
            request.kind.as_str(),
            request.entity_id,
            request.period.as_str()
        ));
        Ok(LeaderboardFixture(self.leaderboard.clone()))
    }
}

#[derive(Default)]
struct Renderer {
    calls: usize,
}

impl admission::IsolatedRenderer for Renderer {
    /// Count one request that passed the retained snapshot and route validators.
    fn render_isolated(
        &mut self,
        _: &str,
        _: &[u8],
    ) -> Result<supervisor::RenderReply, supervisor::SupervisorError> {
        self.calls += 1;
        Ok(supervisor::RenderReply::ResultJson(
            br#"{"html":"fixture","mode":"snapshot"}"#.to_vec(),
        ))
    }
}

/// Run one exact source-order case for the extracted TypeScript oracle.
fn oracle_case(name: &str) -> (&'static str, Vec<String>) {
    enum Mutation {
        ContentFailure,
        Disabled,
        FeatureFailure,
        None,
        TerminalMissing,
        Vessel,
    }
    // bind route and mutation in one closed case classification
    let (path, url, mutation) = match name {
        "index-disabled" => (
            "/leaderboards",
            "https://ferry.fyi/leaderboards",
            Mutation::Disabled,
        ),
        "index-enabled" => (
            "/leaderboards",
            "https://ferry.fyi/leaderboards",
            Mutation::None,
        ),
        "features-failure" => (
            "/leaderboards",
            "https://ferry.fyi/leaderboards",
            Mutation::FeatureFailure,
        ),
        "terminal-enabled" => (
            "/leaderboards/terminals/5",
            "https://ferry.fyi/leaderboards/terminals/5",
            Mutation::None,
        ),
        "terminal-missing" => (
            "/leaderboards/terminals/5",
            "https://ferry.fyi/leaderboards/terminals/5",
            Mutation::TerminalMissing,
        ),
        "content-failure" => (
            "/leaderboards/terminals/5",
            "https://ferry.fyi/leaderboards/terminals/5",
            Mutation::ContentFailure,
        ),
        "vessel-enabled" => (
            "/leaderboards/vessels/v1",
            "https://ferry.fyi/leaderboards/vessels/v1",
            Mutation::Vessel,
        ),
        _ => panic!("unknown closed leaderboard loader case"),
    };
    let plan = leaderboard_plan(path);
    let mut services = Services::complete();
    // each named mutation corresponds to one actual source branch
    match mutation {
        Mutation::ContentFailure => services.fail_at = Some("content"),
        Mutation::Disabled => services.enabled = false,
        Mutation::FeatureFailure => services.fail_at = Some("features"),
        Mutation::None => {}
        Mutation::TerminalMissing => services.terminals.clear(),
        Mutation::Vessel => services.leaderboard.entity_id = "v1".to_owned(),
    }
    let result = load_leaderboard_snapshot(request(&plan, url), &services);
    // collapse only the public loader outcome class for cross-runtime comparison
    let outcome = match result {
        Ok(_) => "ok",
        Err(SnapshotLoadFailure::Unavailable) => "unavailable",
        Err(SnapshotLoadFailure::Integrity) => "integrity",
    };
    (outcome, services.trace())
}

/// Emit closed outcome and source-order cases for the no-network checker.
fn main() {
    let stdin = io::stdin();
    // preserve the checker-provided case order exactly
    for line in stdin.lock().lines() {
        let name = line.expect("case line");
        let (outcome, trace) = oracle_case(&name);
        println!("{name}|{outcome}|{}", trace.join(","));
    }
}

/// Disabled feature consent stops after one read for every route family.
#[test]
fn disabled_routes_emit_empty_snapshots_without_other_reads() {
    // exercise index and both detail branches through the same feature fence
    for path in [
        "/leaderboards",
        "/leaderboards/terminals/5",
        "/leaderboards/vessels/v1",
    ] {
        let plan = leaderboard_plan(path);
        let url = format!("https://ferry.fyi{path}");
        let mut services = Services::complete();
        services.enabled = false;
        assert!(load_leaderboard_snapshot(request(&plan, &url), &services).is_ok());
        assert_eq!(services.trace(), ["features"]);
    }
}

/// Enabled index reads content, terminal directory and vessel directory in order.
#[test]
fn enabled_index_preserves_source_order() {
    let plan = leaderboard_plan("/leaderboards");
    let services = Services::complete();
    assert!(
        load_leaderboard_snapshot(request(&plan, "https://ferry.fyi/leaderboards"), &services)
            .is_ok()
    );
    assert_eq!(
        services.trace(),
        ["features", "content", "terminals", "vessels"]
    );
}

/// The accepted validated document reaches the existing renderer boundary once.
#[test]
fn retained_snapshot_validation_accepts_loaded_index() {
    let plan = leaderboard_plan("/leaderboards");
    let services = Services::complete();
    let template = render_request::PreparedRenderTemplate::prepare("<main>ranking</main>").unwrap();
    let mut renderer = Renderer::default();
    let result = document_render::render_selected_document(
        DocumentLoad::Public(&plan),
        render_request::RenderEnvironment {
            origin: render_request::RenderOrigin::from_normalized("https://ferry.fyi").unwrap(),
            rendered_at_ms: RENDERED_AT_MILLIS,
            template: &template,
        },
        None,
        "leaderboard-loader",
        |request| load_leaderboard_snapshot(request, &services),
        &mut renderer,
    )
    .expect("leaderboard render");
    assert!(result.is_cacheable());
    assert_eq!(renderer.calls, 1);
    assert_eq!(
        services.trace(),
        ["features", "content", "terminals", "vessels"]
    );
}

/// Each detail route reads only its own directory before the exact all-time query.
#[test]
fn detail_routes_select_entity_before_query() {
    let terminal_plan = leaderboard_plan("/leaderboards/terminals/5");
    let terminal_services = Services::complete();
    assert!(
        load_leaderboard_snapshot(
            request(&terminal_plan, "https://ferry.fyi/leaderboards/terminals/5"),
            &terminal_services
        )
        .is_ok()
    );
    assert_eq!(
        terminal_services.trace(),
        [
            "features",
            "content",
            "terminals",
            "leaderboard",
            "query:terminal:5:all"
        ]
    );

    let vessel_plan = leaderboard_plan("/leaderboards/vessels/v1");
    let mut vessel_services = Services::complete();
    vessel_services.leaderboard.entity_id = "v1".to_owned();
    assert!(
        load_leaderboard_snapshot(
            request(&vessel_plan, "https://ferry.fyi/leaderboards/vessels/v1"),
            &vessel_services
        )
        .is_ok()
    );
    assert_eq!(
        vessel_services.trace(),
        [
            "features",
            "content",
            "vessels",
            "leaderboard",
            "query:vessel:v1:all"
        ]
    );
}

/// Missing entity records remain transient and never trigger a fabricated detail query.
#[test]
fn missing_detail_entity_stops_before_query() {
    let plan = leaderboard_plan("/leaderboards/terminals/5");
    let mut services = Services::complete();
    services.terminals.clear();
    assert_eq!(
        load_leaderboard_snapshot(
            request(&plan, "https://ferry.fyi/leaderboards/terminals/5"),
            &services
        ),
        Err(SnapshotLoadFailure::Unavailable)
    );
    assert_eq!(services.trace(), ["features", "content", "terminals"]);
}

/// Source outages remain transient while detached returned data is integrity failure.
#[test]
fn distinguishes_transient_reads_from_integrity_failures() {
    let plan = leaderboard_plan("/leaderboards/terminals/5");
    let mut unavailable = Services::complete();
    unavailable.fail_at = Some("content");
    assert_eq!(
        load_leaderboard_snapshot(
            request(&plan, "https://ferry.fyi/leaderboards/terminals/5"),
            &unavailable
        ),
        Err(SnapshotLoadFailure::Unavailable)
    );
    assert_eq!(unavailable.trace(), ["features", "content"]);

    let mut detached = Services::complete();
    detached.leaderboard.entity_id = "different".to_owned();
    assert_eq!(
        load_leaderboard_snapshot(
            request(&plan, "https://ferry.fyi/leaderboards/terminals/5"),
            &detached
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert_eq!(
        detached.trace(),
        [
            "features",
            "content",
            "terminals",
            "leaderboard",
            "query:terminal:5:all"
        ]
    );
}

/// Route, status-host, ad, origin and clock detachments fail before every read.
#[test]
fn rejects_detached_admission_with_zero_effects() {
    let services = Services::complete();
    let adjacent = today_plan();
    assert_eq!(
        load_leaderboard_snapshot(request(&adjacent, "https://ferry.fyi/today"), &services),
        Err(SnapshotLoadFailure::Unavailable)
    );

    let mut status = leaderboard_plan("/leaderboards");
    status.host = HostProfile::HowManyBoatsToday;
    assert_eq!(
        load_leaderboard_snapshot(
            request(&status, "https://howmanyboats.today/leaderboards"),
            &services
        ),
        Err(SnapshotLoadFailure::Integrity)
    );

    let mut ad = leaderboard_plan("/leaderboards");
    ad.ad_placement_binding = Some(canonical_resolver::CanonicalAdPlacementBinding {
        placement_key: "home".to_owned(),
        route_identity: canonical_resolver::CanonicalAdRouteIdentity {
            arrival_terminal_id: None,
            canonical_path: "/leaderboards".to_owned(),
            departure_terminal_id: None,
            route_id: "leaderboards",
        },
    });
    assert_eq!(
        load_leaderboard_snapshot(request(&ad, "https://ferry.fyi/leaderboards"), &services),
        Err(SnapshotLoadFailure::Integrity)
    );

    let origin = leaderboard_plan("/leaderboards");
    assert_eq!(
        load_leaderboard_snapshot(
            request(&origin, "https://howmanyboats.today/leaderboards"),
            &services
        ),
        Err(SnapshotLoadFailure::Integrity)
    );

    let clock = leaderboard_plan("/leaderboards");
    assert_eq!(
        load_leaderboard_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&clock),
                canonical_url: "https://ferry.fyi/leaderboards",
                rendered_at_ms: snapshot_scalars::MAX_JAVASCRIPT_DATE_MILLIS as u64 + 1,
            },
            &services
        ),
        Err(SnapshotLoadFailure::Integrity)
    );

    let mut detached = leaderboard_plan("/leaderboards/terminals/5");
    detached.matched.params_json = "{}".to_owned();
    assert_eq!(
        load_leaderboard_snapshot(
            request(&detached, "https://ferry.fyi/leaderboards/terminals/5"),
            &services
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert!(services.trace().is_empty());
}

/// Ambiguous directory keys are impossible object state and stop before the query.
#[test]
fn rejects_duplicate_detail_keys_as_integrity_failure() {
    let plan = leaderboard_plan("/leaderboards/terminals/5");
    let mut services = Services::complete();
    services.terminals.push(services.terminals[0]);
    assert_eq!(
        load_leaderboard_snapshot(
            request(&plan, "https://ferry.fyi/leaderboards/terminals/5"),
            &services
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert_eq!(services.trace(), ["features", "content", "terminals"]);
}

/// The fixture request kind remains closed over canonical terminal and vessel values.
#[test]
fn detail_kind_contract_stays_closed() {
    assert_eq!(
        snapshot_leaderboard_sources::LeaderboardEntityKind::Terminal.as_str(),
        "terminal"
    );
    assert_eq!(
        snapshot_leaderboard_sources::LeaderboardEntityKind::Vessel.as_str(),
        "vessel"
    );
}
