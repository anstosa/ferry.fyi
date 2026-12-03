//! exercise the unmounted pending snapshot to renderer handoff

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
mod snapshot_pending_public_render;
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
use admission::{AdmissionError, IsolatedRenderer};
use canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity};
use document_admission::PublicDocumentPlan;
use document_cache::HostProfile;
use document_cache_fill::EffectiveAdServingBinding;
#[allow(unused_imports)]
use document_render::{
    DocumentLoad, DocumentRenderError, LoadedPublicSnapshot, SelectedDocumentRender, SnapshotLoad,
    SnapshotLoadFailure,
};
use render_request::{PreparedRenderTemplate, RenderEnvironment, RenderOrigin};
#[allow(unused_imports)]
use route_match::{
    CanonicalResolution, ParsedPublicUrl, PublicRouteMatch, ROUTES, RouteDefinition,
    StaticTerminalResolver, classify_public_route_pure,
};
use snapshot_fixed_loader::load_fixed_route_snapshot;
use snapshot_fixed_routes::FixedEditorial;
use snapshot_home::{HomeNotices, HomeSelectedAd, HomeSnapshotInput, produce_home_snapshot};
#[allow(unused_imports)]
use snapshot_identity::{RouteKind, SnapshotIdentityError};
use snapshot_json::AdCampaignCreative;
#[allow(unused_imports)]
use snapshot_pending_public_dispatch::{
    PendingPublicSnapshotDispatchError, PendingPublicSnapshotLoaders, PendingPublicSnapshotOwner,
    PendingPublicSnapshotUnsupported,
};
#[allow(unused_imports)]
use snapshot_pending_public_render::{
    PendingPublicSnapshotRenderError, render_pending_public_snapshot,
};
use supervisor::{RenderReply, SupervisorError};

const CLOCK: u64 = 1_775_000_000_000;
const EDITORIAL: FixedEditorial<'static> = FixedEditorial {
    content_revision: "fixture-revision",
    published_at: None,
    version: "fixture-release",
};
const EMPTY_NOTICES: HomeNotices<'static> = HomeNotices {
    announcements: &[],
    maintenance_enabled: false,
    maintenance_message: "",
};

/// resolve one generated route match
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

/// construct one public plan without inferred serving state
fn plan(path: &str) -> PublicDocumentPlan {
    PublicDocumentPlan {
        ad_placement_binding: None,
        host: HostProfile::FerryFyi,
        matched: matched(path),
    }
}

/// attach the exact home placement
fn attach_home_ad(plan: &mut PublicDocumentPlan) {
    plan.ad_placement_binding = Some(CanonicalAdPlacementBinding {
        placement_key: "home".to_owned(),
        route_identity: CanonicalAdRouteIdentity {
            arrival_terminal_id: None,
            canonical_path: "/".to_owned(),
            departure_terminal_id: None,
            route_id: "home",
        },
    });
}

/// construct one exact home creative
fn creative() -> AdCampaignCreative {
    AdCampaignCreative {
        advertiser_name: "Island Coffee".to_owned(),
        body: "Fresh coffee".to_owned(),
        campaign_id: "campaign".to_owned(),
        headline: "Sail awake".to_owned(),
        placement_key: "home".to_owned(),
        target_url: "https://example.com/coffee".to_owned(),
    }
}

#[derive(Clone, Copy)]
enum LoaderMode {
    Valid,
    MissingHomeCreative,
    WrongLoadedRoute,
    Failure(SnapshotLoadFailure),
}

struct TestLoaders {
    calls: RefCell<Vec<PendingPublicSnapshotOwner>>,
    exact_ad_reference: Cell<bool>,
    mode: LoaderMode,
}

impl TestLoaders {
    /// construct one isolated loader set
    fn new(mode: LoaderMode) -> Self {
        Self {
            calls: RefCell::new(Vec::new()),
            exact_ad_reference: Cell::new(false),
            mode,
        }
    }

    /// return one configured owner failure
    fn fail(
        &self,
        owner: PendingPublicSnapshotOwner,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.calls.borrow_mut().push(owner);
        let failure = match self.mode {
            LoaderMode::Failure(failure) => failure,
            LoaderMode::Valid | LoaderMode::MissingHomeCreative | LoaderMode::WrongLoadedRoute => {
                SnapshotLoadFailure::Integrity
            }
        };
        Err(failure)
    }
}

impl PendingPublicSnapshotLoaders for TestLoaders {
    /// load one real fixed document
    fn load_fixed(
        &self,
        request: SnapshotLoad<'_>,
        editorial: Option<FixedEditorial<'_>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.calls
            .borrow_mut()
            .push(PendingPublicSnapshotOwner::Fixed);
        load_fixed_route_snapshot(request, editorial)
    }

    /// build one validated home snapshot from the retained ad
    fn load_home(
        &self,
        request: SnapshotLoad<'_>,
        selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.calls
            .borrow_mut()
            .push(PendingPublicSnapshotOwner::Home);
        // configured owner failures stop before snapshot construction
        if let LoaderMode::Failure(failure) = self.mode {
            return Err(failure);
        }
        let DocumentLoad::Public(plan) = request.selected else {
            return Err(SnapshotLoadFailure::Integrity);
        };
        let selected = selected_ad.ok_or(SnapshotLoadFailure::Integrity)?;
        let canonical = plan
            .ad_placement_binding
            .as_ref()
            .ok_or(SnapshotLoadFailure::Integrity)?;
        self.exact_ad_reference
            .set(std::ptr::eq(selected.canonical, canonical));
        let retained_creative = match self.mode {
            LoaderMode::MissingHomeCreative => None,
            LoaderMode::Valid | LoaderMode::WrongLoadedRoute => selected.creative,
            LoaderMode::Failure(_) => unreachable!("handled owner failure"),
        };
        let snapshot = produce_home_snapshot(
            plan.matched.route,
            plan.host,
            request.rendered_at_ms as i64,
            HomeSnapshotInput {
                ad: HomeSelectedAd {
                    creative: retained_creative,
                    placement_key: canonical.placement_key.as_str(),
                },
                leaderboards_enabled: false,
                notices: EMPTY_NOTICES,
                terminals: &[],
            },
        )
        .map_err(|_| SnapshotLoadFailure::Integrity)?;
        let loaded_match = match self.mode {
            LoaderMode::WrongLoadedRoute => matched("/about"),
            LoaderMode::Valid | LoaderMode::MissingHomeCreative => plan.matched.clone(),
            LoaderMode::Failure(_) => unreachable!("handled owner failure"),
        };
        Ok(LoadedPublicSnapshot::from_validated(
            loaded_match,
            snapshot.into_validated_snapshot(),
        ))
    }

    /// return the configured Today failure
    fn load_today(&self, _: SnapshotLoad<'_>) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.fail(PendingPublicSnapshotOwner::Today)
    }

    /// return the configured leaderboard failure
    fn load_leaderboard(
        &self,
        _: SnapshotLoad<'_>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.fail(PendingPublicSnapshotOwner::Leaderboard)
    }

    /// return the configured camera failure
    fn load_camera(
        &self,
        _: SnapshotLoad<'_>,
        _: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.fail(PendingPublicSnapshotOwner::Camera)
    }

    /// return the configured schedule failure
    fn load_schedule(
        &self,
        _: SnapshotLoad<'_>,
        _: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.fail(PendingPublicSnapshotOwner::Schedule)
    }

    /// return the configured map failure
    fn load_map(&self, _: SnapshotLoad<'_>) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.fail(PendingPublicSnapshotOwner::Map)
    }

    /// return the configured fare failure
    fn load_fare(
        &self,
        _: SnapshotLoad<'_>,
        _: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.fail(PendingPublicSnapshotOwner::Fare)
    }

    /// return the configured alert failure
    fn load_alert(&self, _: SnapshotLoad<'_>) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.fail(PendingPublicSnapshotOwner::Alert)
    }

    /// return the configured terminal-details failure
    fn load_terminal_details(
        &self,
        _: SnapshotLoad<'_>,
        _: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.fail(PendingPublicSnapshotOwner::TerminalDetails)
    }
}

#[derive(Default)]
struct RecordingRenderer {
    calls: Vec<(String, Vec<u8>)>,
    failure: bool,
}

impl IsolatedRenderer for RecordingRenderer {
    /// record one validated framed request
    fn render_isolated(
        &mut self,
        correlation_id: &str,
        input: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        self.calls.push((correlation_id.to_owned(), input.to_vec()));
        // configured renderer loss happens only after recording the validated frame
        if self.failure {
            return Err(SupervisorError::ChildExited);
        }
        Ok(RenderReply::ResultJson(
            br#"{"html":"fixture","mode":"snapshot"}"#.to_vec(),
        ))
    }
}

/// prepare one immutable render environment
fn environment<'a>(template: &'a PreparedRenderTemplate) -> RenderEnvironment<'a> {
    RenderEnvironment {
        origin: RenderOrigin::from_normalized("https://ferry.fyi").unwrap(),
        rendered_at_ms: CLOCK,
        template,
    }
}

/// exact ad custody reaches one validated renderer frame
#[test]
fn renders_one_validated_home_frame_from_the_same_serving_binding() {
    let mut plan = plan("/");
    attach_home_ad(&mut plan);
    let creative = creative();
    let selected_ad = EffectiveAdServingBinding {
        canonical: plan.ad_placement_binding.as_ref().unwrap(),
        creative: Some(&creative),
        fingerprint: "home-fingerprint",
    };
    let template = PreparedRenderTemplate::prepare("<main>home</main>").unwrap();
    let loaders = TestLoaders::new(LoaderMode::Valid);
    let mut renderer = RecordingRenderer::default();
    let rendered = render_pending_public_snapshot(
        DocumentLoad::Public(&plan),
        environment(&template),
        Some(selected_ad),
        EDITORIAL,
        "pending-home",
        &loaders,
        &mut renderer,
    )
    .expect("validated home render");
    assert!(matches!(
        rendered.reply(),
        SelectedDocumentRender::Public(RenderReply::ResultJson(_))
    ));
    assert_eq!(*loaders.calls.borrow(), [PendingPublicSnapshotOwner::Home]);
    assert!(loaders.exact_ad_reference.get());
    assert_eq!(renderer.calls.len(), 1);
    assert_eq!(renderer.calls[0].0, "pending-home");
    let frame = std::str::from_utf8(&renderer.calls[0].1).unwrap();
    assert!(frame.contains(r#""placementKey":"home""#));
    assert!(frame.contains(r#""campaignId":"campaign""#));
}

/// owner failure classes survive without renderer invocation
#[test]
fn preserves_unavailable_and_integrity_owner_failures() {
    let plan = plan("/clinton/map");
    let template = PreparedRenderTemplate::prepare("<main>map</main>").unwrap();
    // both owner classes remain attached to the exact selected map owner
    for failure in [
        SnapshotLoadFailure::Unavailable,
        SnapshotLoadFailure::Integrity,
    ] {
        let loaders = TestLoaders::new(LoaderMode::Failure(failure));
        let mut renderer = RecordingRenderer::default();
        assert_eq!(
            render_pending_public_snapshot(
                DocumentLoad::Public(&plan),
                environment(&template),
                None,
                EDITORIAL,
                "pending-map",
                &loaders,
                &mut renderer,
            ),
            Err(PendingPublicSnapshotRenderError::Dispatch(
                PendingPublicSnapshotDispatchError::Owner {
                    owner: PendingPublicSnapshotOwner::Map,
                    failure,
                }
            ))
        );
        assert_eq!(*loaders.calls.borrow(), [PendingPublicSnapshotOwner::Map]);
        assert!(renderer.calls.is_empty());
    }
}

/// fabricated snapshot identity and ad output never reach the renderer
#[test]
fn rejects_fabricated_owner_output_before_renderer_invocation() {
    let mut plan = plan("/");
    attach_home_ad(&mut plan);
    let creative = creative();
    let template = PreparedRenderTemplate::prepare("<main>home</main>").unwrap();
    // each fabricated owner result completes dispatch but fails validated admission
    for mode in [
        LoaderMode::MissingHomeCreative,
        LoaderMode::WrongLoadedRoute,
    ] {
        let loaders = TestLoaders::new(mode);
        let mut renderer = RecordingRenderer::default();
        let selected_ad = EffectiveAdServingBinding {
            canonical: plan.ad_placement_binding.as_ref().unwrap(),
            creative: Some(&creative),
            fingerprint: "home-fingerprint",
        };
        let error = render_pending_public_snapshot(
            DocumentLoad::Public(&plan),
            environment(&template),
            Some(selected_ad),
            EDITORIAL,
            "fabricated-home",
            &loaders,
            &mut renderer,
        )
        .expect_err("fabricated owner output");
        assert!(matches!(
            error,
            PendingPublicSnapshotRenderError::Render(DocumentRenderError::Admission(
                AdmissionError::Identity(
                    SnapshotIdentityError::AdServingBinding | SnapshotIdentityError::LoaderRoute
                )
            ))
        ));
        assert_eq!(*loaders.calls.borrow(), [PendingPublicSnapshotOwner::Home]);
        assert!(renderer.calls.is_empty());
    }
}

/// detached ad authority fails inside dispatcher custody
#[test]
fn rejects_detached_serving_binding_without_owner_or_renderer_call() {
    let mut plan = plan("/");
    attach_home_ad(&mut plan);
    let creative = creative();
    let forged = CanonicalAdPlacementBinding {
        placement_key: "home".to_owned(),
        route_identity: CanonicalAdRouteIdentity {
            arrival_terminal_id: None,
            canonical_path: "/forged".to_owned(),
            departure_terminal_id: None,
            route_id: "home",
        },
    };
    let template = PreparedRenderTemplate::prepare("<main>home</main>").unwrap();
    let loaders = TestLoaders::new(LoaderMode::Valid);
    let mut renderer = RecordingRenderer::default();
    assert_eq!(
        render_pending_public_snapshot(
            DocumentLoad::Public(&plan),
            environment(&template),
            Some(EffectiveAdServingBinding {
                canonical: &forged,
                creative: Some(&creative),
                fingerprint: "forged",
            }),
            EDITORIAL,
            "detached-ad",
            &loaders,
            &mut renderer,
        ),
        Err(PendingPublicSnapshotRenderError::Dispatch(
            PendingPublicSnapshotDispatchError::AdBinding
        ))
    );
    assert!(loaders.calls.borrow().is_empty());
    assert!(renderer.calls.is_empty());
}

/// private and manifest redirects fail before dispatch or rendering
#[test]
fn rejects_disallowed_route_kinds_before_owner_or_renderer_call() {
    let template = PreparedRenderTemplate::prepare("<main>blocked</main>").unwrap();
    let blocked: Vec<&RouteDefinition> = [RouteKind::Private, RouteKind::Redirect]
        .into_iter()
        .map(|kind| {
            ROUTES
                .iter()
                .find(|route| route.kind == kind)
                .expect("generated blocked route")
        })
        .collect();
    // document admission rejects either disallowed route class before the closure
    for route in blocked {
        let mut plan = plan("/about");
        plan.matched.route = route;
        plan.matched.canonical_path = route.path.to_owned();
        plan.matched.route_path = route.path.to_owned();
        let loaders = TestLoaders::new(LoaderMode::Valid);
        let mut renderer = RecordingRenderer::default();
        assert!(matches!(
            render_pending_public_snapshot(
                DocumentLoad::Public(&plan),
                environment(&template),
                None,
                EDITORIAL,
                "blocked-route",
                &loaders,
                &mut renderer,
            ),
            Err(PendingPublicSnapshotRenderError::Render(
                DocumentRenderError::Admission(AdmissionError::Identity(
                    SnapshotIdentityError::LoaderRoute
                ))
            ))
        ));
        assert!(loaders.calls.borrow().is_empty());
        assert!(renderer.calls.is_empty());
    }
}

/// mate-details remains explicit redirect-only dispatcher work
#[test]
fn rejects_mate_details_without_owner_or_renderer_fallback() {
    let mut plan = plan("/seattle/bainbridge/terminal");
    plan.ad_placement_binding = Some(CanonicalAdPlacementBinding {
        placement_key: "terminal--7--3".to_owned(),
        route_identity: CanonicalAdRouteIdentity {
            arrival_terminal_id: Some("3".to_owned()),
            canonical_path: plan.matched.canonical_path.clone(),
            departure_terminal_id: Some("7".to_owned()),
            route_id: plan.matched.route.id,
        },
    });
    let selected_ad = EffectiveAdServingBinding {
        canonical: plan.ad_placement_binding.as_ref().unwrap(),
        creative: None,
        fingerprint: "redirect-only",
    };
    let template = PreparedRenderTemplate::prepare("<main>terminal</main>").unwrap();
    let loaders = TestLoaders::new(LoaderMode::Valid);
    let mut renderer = RecordingRenderer::default();
    assert_eq!(
        render_pending_public_snapshot(
            DocumentLoad::Public(&plan),
            environment(&template),
            Some(selected_ad),
            EDITORIAL,
            "mate-details",
            &loaders,
            &mut renderer,
        ),
        Err(PendingPublicSnapshotRenderError::Dispatch(
            PendingPublicSnapshotDispatchError::Unsupported(
                PendingPublicSnapshotUnsupported::MateDetailsRedirect
            )
        ))
    );
    assert!(loaders.calls.borrow().is_empty());
    assert!(renderer.calls.is_empty());
}

/// static output reaches the renderer exactly once without ad state
#[test]
fn renders_one_validated_static_frame_without_ad_state() {
    let plan = plan("/about");
    let template = PreparedRenderTemplate::prepare("<main>about</main>").unwrap();
    let loaders = TestLoaders::new(LoaderMode::Valid);
    let mut renderer = RecordingRenderer::default();
    render_pending_public_snapshot(
        DocumentLoad::Public(&plan),
        environment(&template),
        None,
        EDITORIAL,
        "pending-about",
        &loaders,
        &mut renderer,
    )
    .expect("validated fixed render");
    assert_eq!(*loaders.calls.borrow(), [PendingPublicSnapshotOwner::Fixed]);
    assert_eq!(renderer.calls.len(), 1);
}

/// renderer failure retains its render class after one validated frame
#[test]
fn preserves_renderer_failure_after_one_validated_call() {
    let plan = plan("/about");
    let template = PreparedRenderTemplate::prepare("<main>about</main>").unwrap();
    let loaders = TestLoaders::new(LoaderMode::Valid);
    let mut renderer = RecordingRenderer {
        calls: Vec::new(),
        failure: true,
    };
    assert_eq!(
        render_pending_public_snapshot(
            DocumentLoad::Public(&plan),
            environment(&template),
            None,
            EDITORIAL,
            "renderer-failure",
            &loaders,
            &mut renderer,
        ),
        Err(PendingPublicSnapshotRenderError::Render(
            DocumentRenderError::Admission(AdmissionError::Renderer(SupervisorError::ChildExited))
        ))
    );
    assert_eq!(*loaders.calls.borrow(), [PendingPublicSnapshotOwner::Fixed]);
    assert_eq!(renderer.calls.len(), 1);
}

/// keep the ordinary compile root separate
fn main() {}
