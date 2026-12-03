//! Exercise the integrated pending Rust owner selector without mounting it.

#![allow(dead_code)]
#![allow(clippy::duplicate_mod)]
#![forbid(unsafe_code)]

#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;

mod admission;
mod canonical_resolver;
mod document_admission;
mod document_cache;
mod document_cache_fill;
mod document_render;
mod pacific_projection;
mod protocol;
mod query_policy;
mod render_request;
mod route_match;
mod snapshot_camera_frames_projection;
mod snapshot_camera_frames_source;
mod snapshot_camera_route;
mod snapshot_camera_route_loader;
mod snapshot_camera_route_sources;
mod snapshot_directional_alert_documents;
mod snapshot_directional_alert_loader;
mod snapshot_directional_fare_document;
mod snapshot_directional_fare_loader;
mod snapshot_directional_fare_source;
mod snapshot_directional_schedule_document;
mod snapshot_directional_schedule_loader;
mod snapshot_directional_schedule_sources;
mod snapshot_fixed_loader;
mod snapshot_fixed_routes;
mod snapshot_generation;
mod snapshot_home;
mod snapshot_home_loader;
mod snapshot_identity;
mod snapshot_json;
mod snapshot_leaderboard_document;
mod snapshot_leaderboard_loader;
mod snapshot_leaderboard_sources;
mod snapshot_notice_reads;
mod snapshot_pending_public_dispatch;
mod snapshot_route_map_document;
mod snapshot_route_map_loader;
mod snapshot_route_map_vessels;
mod snapshot_scalars;
mod snapshot_schedule_projection;
mod snapshot_terminal_details_document;
mod snapshot_terminal_details_loader;
mod snapshot_terminal_projection;
mod snapshot_today;
mod snapshot_today_document;
mod snapshot_today_loader;
mod supervisor;

use std::cell::{Cell, RefCell};
#[allow(unused_imports)]
use {
    canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity},
    document_admission::{NotFoundDocumentPlan, PublicDocumentPlan},
    document_cache::HostProfile,
    document_cache_fill::EffectiveAdServingBinding,
    document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
    route_match::{
        CanonicalResolution, ParsedPublicUrl, PublicRouteMatch, ROUTES, RouteDefinition,
        StaticTerminalResolver, classify_public_route_pure, match_public_ssr_route,
    },
    snapshot_fixed_routes::FixedEditorial,
    snapshot_identity::RouteKind,
    snapshot_json::AdCampaignCreative,
    snapshot_pending_public_dispatch::*,
};

const CLOCK: u64 = 1_775_000_000_000;
const EDITORIAL: FixedEditorial<'static> = FixedEditorial {
    content_revision: "fixture-revision",
    published_at: None,
    version: "fixture-release",
};

/// Resolve one exact generated route match across public, private, and redirect classes.
fn matched(path: &str) -> PublicRouteMatch {
    match classify_public_route_pure(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search: "",
        },
        Some(StaticTerminalResolver),
    ) {
        CanonicalResolution::Eligible(matched)
        | CanonicalResolution::Private(matched)
        | CanonicalResolution::Redirect { matched, .. } => matched,
        CanonicalResolution::Unknown => panic!("known generated route"),
    }
}

/// Construct one public plan without inferred runtime ad state.
fn plan(path: &str) -> PublicDocumentPlan {
    PublicDocumentPlan {
        ad_placement_binding: None,
        host: HostProfile::FerryFyi,
        matched: matched(path),
    }
}

/// Attach the exact canonical placement shape required by one reviewed owner.
fn attach_ad(plan: &mut PublicDocumentPlan) {
    let (placement_key, departure, arrival) = match plan.matched.route.id {
        "home" => ("home".to_owned(), None, None),
        _ => {
            let slot = match plan.matched.route.id {
                "terminal-cameras" | "mate-cameras" => "cameras",
                "terminal-schedule" | "mate-schedule" => "schedule",
                "terminal-fares" | "mate-fares" => "fare",
                "terminal-details" => "terminal",
                _ => panic!("route does not own an ad"),
            };
            // route fixtures use one exact generated catalog pair per canonical shape
            let (departure, arrival) = if plan.matched.canonical_path.starts_with("/seattle/") {
                ("7", "3")
            } else {
                ("5", "14")
            };
            (
                format!("{slot}--{departure}--{arrival}"),
                Some(departure.to_owned()),
                Some(arrival.to_owned()),
            )
        }
    };
    plan.ad_placement_binding = Some(CanonicalAdPlacementBinding {
        placement_key,
        route_identity: CanonicalAdRouteIdentity {
            arrival_terminal_id: arrival,
            canonical_path: plan.matched.canonical_path.clone(),
            departure_terminal_id: departure,
            route_id: plan.matched.route.id,
        },
    });
}

/// Construct one request URL directly from already-normalized match identity.
fn request<'a>(plan: &'a PublicDocumentPlan, url: &'a str) -> SnapshotLoad<'a> {
    SnapshotLoad {
        selected: DocumentLoad::Public(plan),
        canonical_url: url,
        rendered_at_ms: CLOCK,
    }
}

struct RecordingLoaders {
    calls: RefCell<Vec<PendingPublicSnapshotOwner>>,
    failure: Cell<SnapshotLoadFailure>,
    fixed_editorial_present: Cell<Option<bool>>,
}

impl RecordingLoaders {
    /// Construct one adapter that records the sole selected callback.
    fn new(failure: SnapshotLoadFailure) -> Self {
        Self {
            calls: RefCell::new(Vec::new()),
            failure: Cell::new(failure),
            fixed_editorial_present: Cell::new(None),
        }
    }

    /// Record one owner and return the configured typed owner failure.
    fn record(
        &self,
        owner: PendingPublicSnapshotOwner,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.calls.borrow_mut().push(owner);
        Err(self.failure.get())
    }

    /// Prove the exact retained canonical ad binding reaches the selected adapter.
    fn record_ad(
        &self,
        owner: PendingPublicSnapshotOwner,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        let DocumentLoad::Public(plan) = request.selected else {
            panic!("ad owner requires public plan")
        };
        let canonical = plan.ad_placement_binding.as_ref().expect("canonical ad");
        let selected = selected_ad.expect("selected ad");
        assert!(std::ptr::eq(selected.canonical, canonical));
        self.record(owner)
    }
}

impl PendingPublicSnapshotLoaders for RecordingLoaders {
    /// Record fixed ownership and whether neutral custody omitted editorial state.
    fn load_fixed(
        &self,
        _: SnapshotLoad<'_>,
        editorial: Option<FixedEditorial<'_>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.fixed_editorial_present.set(Some(editorial.is_some()));
        self.record(PendingPublicSnapshotOwner::Fixed)
    }

    /// Record home ownership and exact ad propagation.
    fn load_home(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.record_ad(PendingPublicSnapshotOwner::Home, request, selected_ad)
    }

    /// Record Today ownership.
    fn load_today(&self, _: SnapshotLoad<'_>) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.record(PendingPublicSnapshotOwner::Today)
    }

    /// Record leaderboard ownership.
    fn load_leaderboard(
        &self,
        _: SnapshotLoad<'_>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.record(PendingPublicSnapshotOwner::Leaderboard)
    }

    /// Record camera ownership and exact ad propagation.
    fn load_camera(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.record_ad(PendingPublicSnapshotOwner::Camera, request, selected_ad)
    }

    /// Record schedule ownership and exact ad propagation.
    fn load_schedule(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.record_ad(PendingPublicSnapshotOwner::Schedule, request, selected_ad)
    }

    /// Record map ownership.
    fn load_map(&self, _: SnapshotLoad<'_>) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.record(PendingPublicSnapshotOwner::Map)
    }

    /// Record fare ownership and exact ad propagation.
    fn load_fare(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.record_ad(PendingPublicSnapshotOwner::Fare, request, selected_ad)
    }

    /// Record alerts and subscribe ownership.
    fn load_alert(&self, _: SnapshotLoad<'_>) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.record(PendingPublicSnapshotOwner::Alert)
    }

    /// Record terminal-details ownership and exact ad propagation.
    fn load_terminal_details(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.record_ad(
            PendingPublicSnapshotOwner::TerminalDetails,
            request,
            selected_ad,
        )
    }
}

/// Every reviewed dynamic manifest definition selects one owner callback exactly once.
#[test]
fn dispatches_all_eighteen_reviewed_dynamic_definitions_once() {
    let cases = [
        ("/", PendingPublicSnapshotOwner::Home, true),
        ("/today", PendingPublicSnapshotOwner::Today, false),
        (
            "/leaderboards",
            PendingPublicSnapshotOwner::Leaderboard,
            false,
        ),
        (
            "/leaderboards/terminals/5",
            PendingPublicSnapshotOwner::Leaderboard,
            false,
        ),
        (
            "/leaderboards/vessels/v1",
            PendingPublicSnapshotOwner::Leaderboard,
            false,
        ),
        ("/clinton/cameras", PendingPublicSnapshotOwner::Camera, true),
        (
            "/seattle/bainbridge/cameras",
            PendingPublicSnapshotOwner::Camera,
            true,
        ),
        ("/clinton", PendingPublicSnapshotOwner::Schedule, true),
        (
            "/seattle/bainbridge",
            PendingPublicSnapshotOwner::Schedule,
            true,
        ),
        ("/clinton/map", PendingPublicSnapshotOwner::Map, false),
        (
            "/seattle/bainbridge/map",
            PendingPublicSnapshotOwner::Map,
            false,
        ),
        ("/clinton/fare", PendingPublicSnapshotOwner::Fare, true),
        (
            "/seattle/bainbridge/fare",
            PendingPublicSnapshotOwner::Fare,
            true,
        ),
        ("/clinton/alerts", PendingPublicSnapshotOwner::Alert, false),
        (
            "/seattle/bainbridge/alerts",
            PendingPublicSnapshotOwner::Alert,
            false,
        ),
        (
            "/clinton/subscribe",
            PendingPublicSnapshotOwner::Alert,
            false,
        ),
        (
            "/seattle/bainbridge/subscribe",
            PendingPublicSnapshotOwner::Alert,
            false,
        ),
        (
            "/clinton/terminal",
            PendingPublicSnapshotOwner::TerminalDetails,
            true,
        ),
    ];
    assert_eq!(cases.len(), 18);
    // each declared family returns the same typed owner failure without retrying elsewhere
    for (path, owner, requires_ad) in cases {
        let mut plan = plan(path);
        if requires_ad {
            attach_ad(&mut plan);
        }
        let url = format!("https://ferry.fyi{}", plan.matched.canonical_path);
        let selected_ad =
            plan.ad_placement_binding
                .as_ref()
                .map(|canonical| EffectiveAdServingBinding {
                    canonical,
                    creative: None,
                    fingerprint: "fixture",
                });
        let loaders = RecordingLoaders::new(SnapshotLoadFailure::Unavailable);
        let result =
            load_pending_public_snapshot(request(&plan, &url), selected_ad, EDITORIAL, &loaders);
        assert_eq!(
            result,
            Err(PendingPublicSnapshotDispatchError::Owner {
                owner,
                failure: SnapshotLoadFailure::Unavailable,
            })
        );
        assert_eq!(*loaders.calls.borrow(), [owner]);
    }
}

/// Every generated static definition selects fixed ownership with editorial custody.
#[test]
fn dispatches_all_nine_static_definitions_once() {
    let static_routes: Vec<&RouteDefinition> = ROUTES
        .iter()
        .filter(|route| route.kind == RouteKind::Static)
        .collect();
    assert_eq!(static_routes.len(), 9);
    // each static manifest definition reaches only the fixed loader
    for route in static_routes {
        let plan = plan(route.path);
        let url = format!("https://ferry.fyi{}", route.path);
        let loaders = RecordingLoaders::new(SnapshotLoadFailure::Integrity);
        let result = load_pending_public_snapshot(request(&plan, &url), None, EDITORIAL, &loaders);
        assert_eq!(
            result,
            Err(PendingPublicSnapshotDispatchError::Owner {
                owner: PendingPublicSnapshotOwner::Fixed,
                failure: SnapshotLoadFailure::Integrity,
            })
        );
        assert_eq!(*loaders.calls.borrow(), [PendingPublicSnapshotOwner::Fixed]);
        assert_eq!(loaders.fixed_editorial_present.get(), Some(true));
    }
}

/// The one neutral 404 selects fixed ownership without public editorial state.
#[test]
fn dispatches_neutral_not_found_without_editorial() {
    let base = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: "/about",
            raw_search: "",
        },
        None,
    )
    .unwrap();
    let route = ROUTES
        .iter()
        .find(|route| route.id == "unknown-public-path")
        .unwrap();
    let matched = PublicRouteMatch {
        canonical_path: "/404".to_owned(),
        route_path: "/404".to_owned(),
        route,
        ..base
    };
    let neutral = NotFoundDocumentPlan {
        host: HostProfile::FerryFyi,
        matched,
    };
    let loaders = RecordingLoaders::new(SnapshotLoadFailure::Unavailable);
    let result = load_pending_public_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::NotFound(&neutral),
            canonical_url: "https://ferry.fyi/404",
            rendered_at_ms: CLOCK,
        },
        None,
        EDITORIAL,
        &loaders,
    );
    assert_eq!(
        result,
        Err(PendingPublicSnapshotDispatchError::Owner {
            owner: PendingPublicSnapshotOwner::Fixed,
            failure: SnapshotLoadFailure::Unavailable,
        })
    );
    assert_eq!(loaders.fixed_editorial_present.get(), Some(false));
}

/// Mate-details remains redirect-only across both alias and canonical hops.
#[test]
fn keeps_explicit_mate_details_redirect_only_without_fallback() {
    // alias normalization and mate removal are separate zero-callback hops
    for path in ["/sea/bi/terminal", "/seattle/bainbridge/terminal"] {
        let plan = plan(path);
        let url = format!("https://ferry.fyi{}", plan.matched.canonical_path);
        let loaders = RecordingLoaders::new(SnapshotLoadFailure::Unavailable);
        let result = load_pending_public_snapshot(request(&plan, &url), None, EDITORIAL, &loaders);
        assert_eq!(
            result,
            Err(PendingPublicSnapshotDispatchError::Unsupported(
                PendingPublicSnapshotUnsupported::MateDetailsRedirect
            ))
        );
        assert!(loaders.calls.borrow().is_empty());
    }
}

/// Every generated private and redirect definition is unsupported without a callback.
#[test]
fn rejects_all_private_and_redirect_definitions_without_fallback() {
    let unsupported: Vec<&RouteDefinition> = ROUTES
        .iter()
        .filter(|route| matches!(route.kind, RouteKind::Private | RouteKind::Redirect))
        .collect();
    assert_eq!(unsupported.len(), 12);
    // route kind alone is sufficient to reject these already generated definitions
    for route in unsupported {
        let mut plan = plan("/about");
        plan.matched.route = route;
        plan.matched.canonical_path = route.path.to_owned();
        plan.matched.route_path = route.path.to_owned();
        let expected = if route.kind == RouteKind::Private {
            PendingPublicSnapshotUnsupported::Private
        } else {
            PendingPublicSnapshotUnsupported::Redirect
        };
        let loaders = RecordingLoaders::new(SnapshotLoadFailure::Unavailable);
        let result =
            load_pending_public_snapshot(request(&plan, route.path), None, EDITORIAL, &loaders);
        assert_eq!(
            result,
            Err(PendingPublicSnapshotDispatchError::Unsupported(expected))
        );
        assert!(loaders.calls.borrow().is_empty());
    }
}

/// Missing, extra, or detached ad state is rejected before the selected owner callback.
#[test]
fn validates_exact_ad_presence_and_binding_before_dispatch() {
    let mut home = plan("/");
    attach_ad(&mut home);
    let loaders = RecordingLoaders::new(SnapshotLoadFailure::Unavailable);
    assert_eq!(
        load_pending_public_snapshot(
            request(&home, "https://ferry.fyi/"),
            None,
            EDITORIAL,
            &loaders,
        ),
        Err(PendingPublicSnapshotDispatchError::AdBinding)
    );
    assert!(loaders.calls.borrow().is_empty());

    let mut forged_home = plan("/");
    attach_ad(&mut forged_home);
    let binding = forged_home.ad_placement_binding.as_mut().unwrap();
    binding.placement_key = "forged".to_owned();
    let selected = EffectiveAdServingBinding {
        canonical: forged_home.ad_placement_binding.as_ref().unwrap(),
        creative: None,
        fingerprint: "coherent-forgery",
    };
    let loaders = RecordingLoaders::new(SnapshotLoadFailure::Unavailable);
    assert_eq!(
        load_pending_public_snapshot(
            request(&forged_home, "https://ferry.fyi/"),
            Some(selected),
            EDITORIAL,
            &loaders,
        ),
        Err(PendingPublicSnapshotDispatchError::AdBinding)
    );
    assert!(loaders.calls.borrow().is_empty());

    let mut creative_mismatch = plan("/");
    attach_ad(&mut creative_mismatch);
    let creative = AdCampaignCreative {
        advertiser_name: "Island Coffee".to_owned(),
        body: "Fresh coffee".to_owned(),
        campaign_id: "campaign".to_owned(),
        headline: "Sail awake".to_owned(),
        placement_key: "wrong-placement".to_owned(),
        target_url: "https://example.com/coffee".to_owned(),
    };
    let selected = EffectiveAdServingBinding {
        canonical: creative_mismatch.ad_placement_binding.as_ref().unwrap(),
        creative: Some(&creative),
        fingerprint: "wrong-creative-placement",
    };
    let loaders = RecordingLoaders::new(SnapshotLoadFailure::Unavailable);
    assert_eq!(
        load_pending_public_snapshot(
            request(&creative_mismatch, "https://ferry.fyi/"),
            Some(selected),
            EDITORIAL,
            &loaders,
        ),
        Err(PendingPublicSnapshotDispatchError::AdBinding)
    );
    assert!(loaders.calls.borrow().is_empty());

    let today = plan("/today");
    let canonical = home.ad_placement_binding.as_ref().unwrap();
    let detached = EffectiveAdServingBinding {
        canonical,
        creative: None,
        fingerprint: "detached",
    };
    let loaders = RecordingLoaders::new(SnapshotLoadFailure::Unavailable);
    assert_eq!(
        load_pending_public_snapshot(
            request(&today, "https://ferry.fyi/today"),
            Some(detached),
            EDITORIAL,
            &loaders,
        ),
        Err(PendingPublicSnapshotDispatchError::AdBinding)
    );
    assert!(loaders.calls.borrow().is_empty());
}

/// Altered definitions and mismatched document classes cannot choose an owner.
#[test]
fn rejects_malformed_admission_before_dispatch() {
    let mut malformed = plan("/");
    let route = *malformed.matched.route;
    let altered = Box::leak(Box::new(RouteDefinition {
        required_sources: &[],
        ..route
    }));
    malformed.matched.route = altered;
    let loaders = RecordingLoaders::new(SnapshotLoadFailure::Unavailable);
    assert_eq!(
        load_pending_public_snapshot(
            request(&malformed, "https://ferry.fyi/"),
            None,
            EDITORIAL,
            &loaders,
        ),
        Err(PendingPublicSnapshotDispatchError::MalformedAdmission)
    );
    assert!(loaders.calls.borrow().is_empty());

    let public_not_found_route = ROUTES
        .iter()
        .find(|route| route.id == "unknown-public-path")
        .unwrap();
    let mut public_not_found = plan("/about");
    public_not_found.matched.route = public_not_found_route;
    let loaders = RecordingLoaders::new(SnapshotLoadFailure::Unavailable);
    assert_eq!(
        load_pending_public_snapshot(
            request(&public_not_found, "https://ferry.fyi/404"),
            None,
            EDITORIAL,
            &loaders,
        ),
        Err(PendingPublicSnapshotDispatchError::MalformedAdmission)
    );
    assert!(loaders.calls.borrow().is_empty());
}

/// Keep the standalone ordinary compile root separate from the Rust test harness.
fn main() {}
