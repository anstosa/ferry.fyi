//! Exercise the unmounted camera loader through actual snapshot and renderer admission.

// the standalone root mounts full production modules to compile the real loader boundary
#![allow(dead_code)]
// snapshot admission owns a private scalar module while source writers use its public sibling
#![allow(clippy::duplicate_mod)]
#![forbid(unsafe_code)]

mod admission;
mod canonical_resolver;
#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;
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
mod snapshot_directional_schedule_document;
mod snapshot_directional_schedule_loader;
mod snapshot_directional_schedule_sources;
mod snapshot_generation;
mod snapshot_home;
mod snapshot_identity;
mod snapshot_json;
mod snapshot_scalars;
mod snapshot_schedule_projection;
mod snapshot_terminal_projection;
mod snapshot_today;
mod snapshot_today_document;
mod supervisor;

use admission::IsolatedRenderer;
use canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity};
use contract::{CameraFrameStatus, CameraFrameStatusEnvelope};
use document_admission::PublicDocumentPlan;
use document_cache::HostProfile;
use document_cache_fill::EffectiveAdServingBinding;
use document_render::{
    DocumentLoad, DocumentRenderError, ExpectedPublicAd, SnapshotLoad, SnapshotLoadFailure,
    render_selected_document,
};
use render_request::{PreparedRenderTemplate, RenderEnvironment, RenderOrigin};
use route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route};
use snapshot_camera_route_loader::{
    CameraFramesReadRequest, CameraRouteGroupRead, CameraRouteGroupView, CameraRoutePendingReads,
    CameraRouteSettlement, CameraRouteSnapshotServices, CameraRouteSourceUnavailable,
    load_camera_route_snapshot,
};
use snapshot_directional_schedule_loader::{
    DirectionalScheduleSelectionRequest, DirectionalScheduleSelectionView,
    DirectionalScheduleTerminalRead, DirectionalScheduleTerminalReadFailure,
};
use snapshot_home::{HomeAnnouncement, HomeNotices};
use snapshot_json::AdCampaignCreative;
use snapshot_terminal_projection::{
    DeferredTerminalProjectionInput, GuardedString, HtmlToPlainTextOptions, NullableNumber,
    TerminalCamera, TerminalCameraImage, TerminalCameraPoint, TerminalIdentity, TerminalInfoEntry,
    TerminalInfoKey, TerminalLocationInput, TerminalProjectionInput, TerminalProjectionSource,
};
use std::{cell::RefCell, collections::BTreeMap};
use supervisor::{RenderReply, SupervisorError};

const OBSERVED_MILLIS: u64 = 1_775_000_000_000;
const CLINTON: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "CLI",
    id: "5",
    name: "Clinton",
};
const MUKILTEO: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "MUK",
    id: "14",
    name: "Mukilteo",
};
const STORE_NEW_MATE: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "NEW",
    id: "store_new_mate",
    name: "Store New Mate",
};
const CLINTON_MATES: &[TerminalIdentity<'static>] = &[MUKILTEO];
const CLINTON_OFF_CATALOG_MATES: &[TerminalIdentity<'static>] = &[STORE_NEW_MATE];
const MUKILTEO_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const STORE_NEW_MATE_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const CAMERAS: &[TerminalCamera<'static>] = &[
    TerminalCamera {
        car_capacity: NullableNumber::Null,
        cars_to_boat: NullableNumber::Null,
        id: "camera-b",
        image: TerminalCameraImage {
            height: 480.0,
            url: "https://ferry.fyi/camera-b.jpg",
            width: 640.0,
        },
        is_active: true,
        location: TerminalCameraPoint {
            latitude: 47.98,
            longitude: -122.35,
        },
        order_from_terminal: 1.0,
        owner: None,
        terminal_id: "5",
        title: "Holding lanes",
    },
    TerminalCamera {
        car_capacity: NullableNumber::Null,
        cars_to_boat: NullableNumber::Null,
        id: "camera-a",
        image: TerminalCameraImage {
            height: 480.0,
            url: "https://ferry.fyi/camera-a.jpg",
            width: 640.0,
        },
        is_active: true,
        location: TerminalCameraPoint {
            latitude: 47.97,
            longitude: -122.34,
        },
        order_from_terminal: 2.0,
        owner: None,
        terminal_id: "5",
        title: "Tollbooths",
    },
];
const ANNOUNCEMENTS: &[HomeAnnouncement<'static>] = &[HomeAnnouncement {
    body: "Camera maintenance window",
    id: "camera-notice",
    title: "Cameras",
}];

/// Construct the exact canonical camera plan selected before the loader runs.
fn camera_plan() -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: "/clinton/cameras",
            raw_search: "",
        },
        Some(StaticTerminalResolver),
    )
    .expect("camera route");
    PublicDocumentPlan {
        ad_placement_binding: Some(CanonicalAdPlacementBinding {
            placement_key: "cameras--5--14".to_owned(),
            route_identity: CanonicalAdRouteIdentity {
                arrival_terminal_id: Some("14".to_owned()),
                canonical_path: matched.canonical_path.clone(),
                departure_terminal_id: Some("5".to_owned()),
                route_id: matched.route.id,
            },
        }),
        host: HostProfile::FerryFyi,
        matched,
    }
}

/// construct one stateful plan bound to a store-only implicit mate
fn off_catalog_camera_plan() -> PublicDocumentPlan {
    let mut plan = camera_plan();
    let binding = plan.ad_placement_binding.as_mut().unwrap();
    binding.placement_key = "cameras--5--store_new_mate".to_owned();
    binding.route_identity.arrival_terminal_id = Some("store_new_mate".to_owned());
    plan
}

/// Construct a non-camera admitted plan for zero-effect dispatch coverage.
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

/// Construct the anonymous creative already selected by the outer cache owner.
fn creative() -> AdCampaignCreative {
    AdCampaignCreative {
        advertiser_name: "Ferry FYI".to_owned(),
        body: "Plan a trip".to_owned(),
        campaign_id: "camera-loader".to_owned(),
        headline: "Sail today".to_owned(),
        placement_key: "cameras--5--14".to_owned(),
        target_url: "https://ferry.fyi/about".to_owned(),
    }
}

const MATE_INFO: &[TerminalInfoEntry<'static>] = &[TerminalInfoEntry {
    key: TerminalInfoKey::Ada,
    value: GuardedString::String("mate-info"),
}];
const TERMINAL_INFO: &[TerminalInfoEntry<'static>] = &[TerminalInfoEntry {
    key: TerminalInfoKey::Ada,
    value: GuardedString::String("terminal-info"),
}];
const CAMERA_IDS: &[&str] = &["camera-b", "camera-a"];

/// Construct one complete raw terminal retained by the actual selection callback.
fn terminal_input(
    identity: TerminalIdentity<'static>,
    mates: &'static [TerminalIdentity<'static>],
    cameras: &'static [TerminalCamera<'static>],
) -> TerminalProjectionInput<'static> {
    TerminalProjectionInput {
        identity,
        bulletins: &[],
        cameras,
        has_elevator: true,
        has_food: false,
        has_overhead_loading: false,
        has_restroom: true,
        has_waiting_room: true,
        info: if identity.id == "5" {
            TERMINAL_INFO
        } else {
            MATE_INFO
        },
        location: TerminalLocationInput {
            address: None,
            latitude: 47.9,
            link: None,
            longitude: -122.3,
        },
        mates: Some(mates),
        popularity: 1.0,
        routes: Some(&[]),
        terminal_url: None,
        vessel_watch_url: None,
        wait_times: &[],
    }
}

struct SelectionFixture<'a> {
    fault: FixtureFault,
    trace: &'a RefCell<Vec<String>>,
}

impl DirectionalScheduleTerminalRead for SelectionFixture<'_> {
    /// Select the original raw terminal pair without cloning the projected fields.
    fn with_selected<T>(
        &self,
        request: DirectionalScheduleSelectionRequest<'_>,
        use_values: impl FnOnce(DirectionalScheduleSelectionView<'_>) -> T,
    ) -> Result<Option<T>, DirectionalScheduleTerminalReadFailure> {
        self.trace.borrow_mut().push(format!(
            "select:{}:{}",
            request.terminal_slug,
            request.mate_slug.unwrap_or("-")
        ));
        // missing raw directory selection remains unavailable
        if self.fault == FixtureFault::MissingSelection {
            return Ok(None);
        }
        // preserve the store-only mate through final metadata
        let (mate, terminal) = if matches!(
            self.fault,
            FixtureFault::OffCatalogMate | FixtureFault::OffCatalogMalformedFrames
        ) {
            (
                terminal_input(STORE_NEW_MATE, STORE_NEW_MATE_MATES, &[]),
                terminal_input(CLINTON, CLINTON_OFF_CATALOG_MATES, CAMERAS),
            )
        } else {
            (
                terminal_input(MUKILTEO, MUKILTEO_MATES, &[]),
                terminal_input(CLINTON, CLINTON_MATES, CAMERAS),
            )
        };
        // a forged selected direction fails before either converter or source read
        if self.fault == FixtureFault::WrongDirection {
            return Ok(Some(use_values(DirectionalScheduleSelectionView {
                mate: TerminalProjectionSource::Complete(terminal),
                terminal: TerminalProjectionSource::Complete(mate),
            })));
        }
        // retain actual raw camera identifiers even when the terminal shape is malformed
        let terminal = if matches!(
            self.fault,
            FixtureFault::DeferredTerminal
                | FixtureFault::DeferredTerminalGroupFailure
                | FixtureFault::DeferredTerminalConverterFailure
        ) {
            TerminalProjectionSource::DeferredIntegrity(DeferredTerminalProjectionInput {
                camera_ids: CAMERA_IDS,
                identity: terminal.identity,
                info: terminal.info,
                mates: terminal.mates,
                routes: terminal.routes,
                wait_times: terminal.wait_times,
            })
        } else {
            TerminalProjectionSource::Complete(terminal)
        };
        Ok(Some(use_values(DirectionalScheduleSelectionView {
            mate: TerminalProjectionSource::Complete(mate),
            terminal,
        })))
    }
}

struct FramesReadFixture {
    failed: bool,
    requested: Vec<String>,
}

struct NoticesReadFixture {
    notices: HomeNotices<'static>,
}

struct GroupFixture {
    frame_order: Vec<String>,
    frames: CameraFrameStatusEnvelope,
    notices: HomeNotices<'static>,
}

impl CameraRouteGroupRead for GroupFixture {
    /// Borrow the adapter-owned joined group exactly once for projection.
    fn with_public_values<T>(&self, use_values: impl FnOnce(CameraRouteGroupView<'_>) -> T) -> T {
        use_values(CameraRouteGroupView {
            frame_order: &self.frame_order,
            frames: &self.frames,
            notices: self.notices,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FixtureFault {
    None,
    GroupUnavailable,
    DeferredTerminal,
    DeferredTerminalGroupFailure,
    DeferredTerminalConverterFailure,
    MissingSelection,
    OffCatalogMate,
    OffCatalogMalformedFrames,
    WrongDirection,
}

#[derive(Clone, Copy, Debug)]
enum MatchForgery {
    CanonicalPath,
    MateCardinality,
    ParamsJson,
    RoutePath,
    TerminalSlug,
}

struct ServicesFixture<'a> {
    fault: FixtureFault,
    trace: &'a RefCell<Vec<String>>,
}

impl<'a> CameraRouteSnapshotServices for ServicesFixture<'a> {
    type Terminals = SelectionFixture<'a>;
    type FramesRead = FramesReadFixture;
    type NoticesRead = NoticesReadFixture;
    type Group = GroupFixture;
    type FailedDrain = NoticesReadFixture;

    /// Retain the exact directory without beginning any frame or notice read.
    fn read_terminals(&self) -> Result<Self::Terminals, CameraRouteSourceUnavailable> {
        Ok(SelectionFixture {
            fault: self.fault,
            trace: self.trace,
        })
    }

    /// Record every actual public HTML conversion before group effects.
    fn html_to_plain_text(
        &self,
        html: &str,
        _: HtmlToPlainTextOptions,
    ) -> Result<String, CameraRouteSourceUnavailable> {
        self.trace.borrow_mut().push(format!("convert:{html}"));
        // converter loss precedes all downstream frame and notice work
        if self.fault == FixtureFault::DeferredTerminalConverterFailure {
            return Err(CameraRouteSourceUnavailable);
        }
        Ok(html.to_owned())
    }

    /// Capture the exact terminal camera order without settling the command.
    fn start_camera_frames(&self, request: CameraFramesReadRequest<'_>) -> Self::FramesRead {
        let requested: Vec<String> = request
            .camera_ids
            .iter()
            .map(|id| (*id).to_owned())
            .collect();
        self.trace
            .borrow_mut()
            .push(format!("start-frames:{}", requested.join(",")));
        FramesReadFixture {
            failed: matches!(
                self.fault,
                FixtureFault::GroupUnavailable | FixtureFault::DeferredTerminalGroupFailure
            ),
            requested,
        }
    }

    /// Start notices independently even when the frame handle already retains failure.
    fn start_notices(&self) -> Self::NoticesRead {
        self.trace.borrow_mut().push("start-notices".to_owned());
        NoticesReadFixture {
            notices: HomeNotices {
                announcements: ANNOUNCEMENTS,
                maintenance_enabled: false,
                maintenance_message: "",
            },
        }
    }

    /// Join both handles after both starts and expose no independent provider access.
    fn settle_camera_group(
        &self,
        pending: CameraRoutePendingReads<Self::FramesRead, Self::NoticesRead>,
    ) -> CameraRouteSettlement<Self::Group, Self::FailedDrain> {
        self.trace.borrow_mut().push("settle".to_owned());
        // an already failed frame command still reaches this shared join after notice startup
        if pending.frames.failed {
            return CameraRouteSettlement::Failed(pending.notices);
        }
        let mut frames = BTreeMap::new();
        // retain one canonical row for every exact requested camera key
        for id in &pending.frames.requested {
            frames.insert(
                id.clone(),
                CameraFrameStatus {
                    camera_id: id.clone(),
                    checked_at: 1_775_000_000.0,
                    error: None,
                    frame_token: Some(format!("token-{id}")),
                    frame_updated_at: Some(1_774_999_999.0),
                    image_url: format!("https://ferry.fyi/{id}.jpg"),
                    is_stale: false,
                },
            );
        }
        CameraRouteSettlement::Complete(GroupFixture {
            frame_order: pending.frames.requested,
            frames: CameraFrameStatusEnvelope {
                frames,
                source_updated_at: Some(
                    // malformed frame projection must win before final SEO assembly
                    if self.fault == FixtureFault::OffCatalogMalformedFrames {
                        f64::NAN
                    } else {
                        1_774_999_999.0
                    },
                ),
            },
            notices: pending.notices.notices,
        })
    }
    /// Keep the surviving notice operation in the owning failed-group custody.
    fn retain_failed_camera_group(&self, drain: Self::FailedDrain) {
        assert_eq!(drain.notices.announcements, ANNOUNCEMENTS);
        self.trace.borrow_mut().push("retain-notices".to_owned());
    }
}

#[derive(Default)]
struct CapturingRenderer {
    snapshot: Option<Vec<u8>>,
}

impl IsolatedRenderer for CapturingRenderer {
    /// Capture the actual validated snapshot entering the existing renderer envelope.
    fn render_isolated(&mut self, _: &str, input: &[u8]) -> Result<RenderReply, SupervisorError> {
        let start = br#","snapshot":"#;
        let end = br#","template":"#;
        let start = input
            .windows(start.len())
            .position(|field| field == start)
            .expect("snapshot field")
            + start.len();
        let end = input
            .windows(end.len())
            .rposition(|field| field == end)
            .expect("template field");
        self.snapshot = Some(input[start..end].to_vec());
        Ok(RenderReply::ResultJson(
            br#"{"html":"fixture","mode":"snapshot"}"#.to_vec(),
        ))
    }
}

/// Prove exact held-source ordering, fixed-clock reuse and validated renderer handoff.
#[test]
fn loads_camera_snapshot_from_one_selected_and_joined_group() {
    let plan = camera_plan();
    let creative = creative();
    let canonical = plan.ad_placement_binding.as_ref().unwrap();
    let selected_ad = EffectiveAdServingBinding {
        canonical,
        creative: Some(&creative),
        fingerprint: "camera-fingerprint",
    };
    let trace = RefCell::new(Vec::new());
    let services = ServicesFixture {
        fault: FixtureFault::None,
        trace: &trace,
    };
    let template = PreparedRenderTemplate::prepare("<main>camera</main>").unwrap();
    let mut renderer = CapturingRenderer::default();
    let selected = DocumentLoad::Public(&plan);
    let result = render_selected_document(
        selected,
        RenderEnvironment {
            origin: RenderOrigin::from_normalized("https://ferry.fyi").unwrap(),
            rendered_at_ms: OBSERVED_MILLIS,
            template: &template,
        },
        Some(ExpectedPublicAd {
            placement_key: &canonical.placement_key,
            creative: Some(&creative),
        }),
        "camera-loader",
        |request| load_camera_route_snapshot(request, Some(selected_ad), &services),
        &mut renderer,
    )
    .expect("camera render");
    assert!(result.is_cacheable());
    assert_eq!(
        trace.into_inner(),
        [
            "select:clinton:-",
            "convert:mate-info",
            "convert:terminal-info",
            "start-frames:camera-b,camera-a",
            "start-notices",
            "settle",
        ]
    );
    let snapshot = String::from_utf8(renderer.snapshot.unwrap()).unwrap();
    assert!(snapshot.contains(r#""renderedAt":"2026-03-31T23:33:20.000Z""#));
    assert!(snapshot.contains(r#""placementKey":"cameras--5--14""#));
    assert!(snapshot.contains(r#""frames":{"camera-b""#));
    assert!(snapshot.find(r#""camera-b""#) < snapshot.find(r#""camera-a""#));
    assert!(snapshot.contains("camera-notice"));
}

/// Reject unsupported route and missing or mismatched ad state without source reads.
#[test]
fn rejects_pre_read_admission_failures() {
    let plan = camera_plan();
    let trace = RefCell::new(Vec::new());
    let services = ServicesFixture {
        fault: FixtureFault::None,
        trace: &trace,
    };
    let request = SnapshotLoad {
        selected: DocumentLoad::Public(&plan),
        canonical_url: "https://ferry.fyi/clinton/cameras",
        rendered_at_ms: OBSERVED_MILLIS,
    };
    assert_eq!(
        load_camera_route_snapshot(request, None, &services),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert!(trace.borrow().is_empty());

    let wrong_plan = today_plan();
    let request = SnapshotLoad {
        selected: DocumentLoad::Public(&wrong_plan),
        canonical_url: "https://ferry.fyi/today",
        rendered_at_ms: OBSERVED_MILLIS,
    };
    assert_eq!(
        load_camera_route_snapshot(request, None, &services),
        Err(SnapshotLoadFailure::Unavailable)
    );
    assert!(trace.borrow().is_empty());

    let creative = creative();
    let wrong_canonical = CanonicalAdPlacementBinding {
        placement_key: "cameras--14--5".to_owned(),
        route_identity: CanonicalAdRouteIdentity {
            arrival_terminal_id: Some("5".to_owned()),
            canonical_path: "/clinton/cameras".to_owned(),
            departure_terminal_id: Some("14".to_owned()),
            route_id: "terminal-cameras",
        },
    };
    let request = SnapshotLoad {
        selected: DocumentLoad::Public(&plan),
        canonical_url: "https://ferry.fyi/clinton/cameras",
        rendered_at_ms: OBSERVED_MILLIS,
    };
    assert_eq!(
        load_camera_route_snapshot(
            request,
            Some(EffectiveAdServingBinding {
                canonical: &wrong_canonical,
                creative: Some(&creative),
                fingerprint: "wrong",
            }),
            &services,
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert!(trace.borrow().is_empty());
}

/// Reject every detached public match identity before selecting a terminal seed.
#[test]
fn rejects_forged_match_fields_before_effects() {
    // mutate each public field independently while retaining the same admitted route pointer
    for forgery in [
        MatchForgery::MateCardinality,
        MatchForgery::TerminalSlug,
        MatchForgery::ParamsJson,
        MatchForgery::RoutePath,
        MatchForgery::CanonicalPath,
    ] {
        let mut plan = camera_plan();
        // isolate one detached field so each assertion proves the pre-read coherence gate
        match forgery {
            MatchForgery::MateCardinality => {
                plan.matched.params.mate_slug = Some("mukilteo".to_owned());
            }
            MatchForgery::TerminalSlug => {
                plan.matched.params.terminal_slug = Some("mukilteo".to_owned());
            }
            MatchForgery::ParamsJson => plan.matched.params_json = "{}".to_owned(),
            MatchForgery::RoutePath => {
                plan.matched.route_path = "/mukilteo/cameras".to_owned();
            }
            MatchForgery::CanonicalPath => {
                plan.matched.canonical_path = "/mukilteo/cameras".to_owned();
            }
        }
        let creative = creative();
        let trace = RefCell::new(Vec::new());
        let services = ServicesFixture {
            fault: FixtureFault::None,
            trace: &trace,
        };
        let canonical_url = format!("https://ferry.fyi{}", plan.matched.canonical_path);
        let result = load_camera_route_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: &canonical_url,
                rendered_at_ms: OBSERVED_MILLIS,
            },
            Some(EffectiveAdServingBinding {
                canonical: plan.ad_placement_binding.as_ref().unwrap(),
                creative: Some(&creative),
                fingerprint: "camera-fingerprint",
            }),
            &services,
        );
        assert_eq!(result, Err(SnapshotLoadFailure::Integrity), "{forgery:?}");
        assert!(trace.into_inner().is_empty(), "{forgery:?}");
    }
}

/// Reject detached route, placement and host authority before terminal selection.
#[test]
fn rejects_detached_ad_and_eligibility_before_effects() {
    // a coherent different route cannot retain the original admitted ad authority
    let mut swapped = camera_plan();
    swapped.matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: "/mukilteo/cameras",
            raw_search: "",
        },
        Some(StaticTerminalResolver),
    )
    .expect("swapped camera route");
    let trace = RefCell::new(Vec::new());
    let services = ServicesFixture {
        fault: FixtureFault::None,
        trace: &trace,
    };
    let result = load_camera_route_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(&swapped),
            canonical_url: "https://ferry.fyi/mukilteo/cameras",
            rendered_at_ms: OBSERVED_MILLIS,
        },
        Some(EffectiveAdServingBinding {
            canonical: swapped.ad_placement_binding.as_ref().unwrap(),
            creative: None,
            fingerprint: "swapped",
        }),
        &services,
    );
    assert_eq!(result, Err(SnapshotLoadFailure::Integrity));
    assert!(trace.into_inner().is_empty());

    // a self-consistent selected binding still cannot invent its placement key
    let mut forged_key = camera_plan();
    forged_key
        .ad_placement_binding
        .as_mut()
        .unwrap()
        .placement_key = "camera-forged".to_owned();
    let trace = RefCell::new(Vec::new());
    let services = ServicesFixture {
        fault: FixtureFault::None,
        trace: &trace,
    };
    let result = load_camera_route_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(&forged_key),
            canonical_url: "https://ferry.fyi/clinton/cameras",
            rendered_at_ms: OBSERVED_MILLIS,
        },
        Some(EffectiveAdServingBinding {
            canonical: forged_key.ad_placement_binding.as_ref().unwrap(),
            creative: None,
            fingerprint: "forged-key",
        }),
        &services,
    );
    assert_eq!(result, Err(SnapshotLoadFailure::Integrity));
    assert!(trace.into_inner().is_empty());

    // the status host matcher result is a redirect and never eligible loader work
    let status_match = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "howmanyboats.today",
            pathname: "/clinton/cameras",
            raw_search: "",
        },
        Some(StaticTerminalResolver),
    )
    .expect("status-host camera match");
    let status = PublicDocumentPlan {
        ad_placement_binding: Some(CanonicalAdPlacementBinding {
            placement_key: "cameras--5--14".to_owned(),
            route_identity: CanonicalAdRouteIdentity {
                arrival_terminal_id: Some("14".to_owned()),
                canonical_path: status_match.canonical_path.clone(),
                departure_terminal_id: Some("5".to_owned()),
                route_id: status_match.route.id,
            },
        }),
        host: HostProfile::HowManyBoatsToday,
        matched: status_match,
    };
    let trace = RefCell::new(Vec::new());
    let services = ServicesFixture {
        fault: FixtureFault::None,
        trace: &trace,
    };
    let result = load_camera_route_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(&status),
            canonical_url: "https://howmanyboats.today/clinton/cameras",
            rendered_at_ms: OBSERVED_MILLIS,
        },
        Some(EffectiveAdServingBinding {
            canonical: status.ad_placement_binding.as_ref().unwrap(),
            creative: None,
            fingerprint: "status",
        }),
        &services,
    );
    assert_eq!(result, Err(SnapshotLoadFailure::Integrity));
    assert!(trace.into_inner().is_empty());
}

/// Fence wrong selected direction before group reads and map a missing seed to unavailable.
#[test]
fn rejects_selection_failures_before_parallel_reads() {
    let plan = camera_plan();
    let creative = creative();
    let selected_ad = EffectiveAdServingBinding {
        canonical: plan.ad_placement_binding.as_ref().unwrap(),
        creative: Some(&creative),
        fingerprint: "camera-fingerprint",
    };
    // exercise both held selection failures through the same admitted request
    for (fault, expected) in [
        (FixtureFault::WrongDirection, SnapshotLoadFailure::Integrity),
        (
            FixtureFault::MissingSelection,
            SnapshotLoadFailure::Unavailable,
        ),
    ] {
        let trace = RefCell::new(Vec::new());
        let services = ServicesFixture {
            fault,
            trace: &trace,
        };
        let result = load_camera_route_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: "https://ferry.fyi/clinton/cameras",
                rendered_at_ms: OBSERVED_MILLIS,
            },
            Some(selected_ad.clone()),
            &services,
        );
        assert_eq!(result, Err(expected));
        assert_eq!(trace.into_inner(), ["select:clinton:-"]);
    }
}

/// Start notices after a retained frame startup failure and fail only at the shared join.
#[test]
fn starts_both_group_reads_before_unavailable_settlement() {
    let plan = camera_plan();
    let creative = creative();
    let trace = RefCell::new(Vec::new());
    let services = ServicesFixture {
        fault: FixtureFault::GroupUnavailable,
        trace: &trace,
    };
    let result = load_camera_route_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(&plan),
            canonical_url: "https://ferry.fyi/clinton/cameras",
            rendered_at_ms: OBSERVED_MILLIS,
        },
        Some(EffectiveAdServingBinding {
            canonical: plan.ad_placement_binding.as_ref().unwrap(),
            creative: Some(&creative),
            fingerprint: "camera-fingerprint",
        }),
        &services,
    );
    assert_eq!(result, Err(SnapshotLoadFailure::Unavailable));
    assert_eq!(
        trace.into_inner(),
        [
            "select:clinton:-",
            "convert:mate-info",
            "convert:terminal-info",
            "start-frames:camera-b,camera-a",
            "start-notices",
            "settle",
            "retain-notices",
        ]
    );
}

/// off-catalog implicit SEO fails only after frames and notices settle
#[test]
fn preserves_off_catalog_implicit_final_seo_ordering() {
    let plan = off_catalog_camera_plan();
    let mut creative = creative();
    creative.placement_key = "cameras--5--store_new_mate".to_owned();
    let trace = RefCell::new(Vec::new());
    let services = ServicesFixture {
        fault: FixtureFault::OffCatalogMate,
        trace: &trace,
    };
    let result = load_camera_route_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(&plan),
            canonical_url: "https://ferry.fyi/clinton/cameras",
            rendered_at_ms: OBSERVED_MILLIS,
        },
        Some(EffectiveAdServingBinding {
            canonical: plan.ad_placement_binding.as_ref().unwrap(),
            creative: Some(&creative),
            fingerprint: "off-catalog-camera",
        }),
        &services,
    );
    assert_eq!(result, Err(SnapshotLoadFailure::Unavailable));
    assert_eq!(
        trace.into_inner(),
        [
            "select:clinton:-",
            "convert:mate-info",
            "convert:terminal-info",
            "start-frames:camera-b,camera-a",
            "start-notices",
            "settle",
        ]
    );

    let trace = RefCell::new(Vec::new());
    let services = ServicesFixture {
        fault: FixtureFault::OffCatalogMalformedFrames,
        trace: &trace,
    };
    let result = load_camera_route_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(&plan),
            canonical_url: "https://ferry.fyi/clinton/cameras",
            rendered_at_ms: OBSERVED_MILLIS,
        },
        Some(EffectiveAdServingBinding {
            canonical: plan.ad_placement_binding.as_ref().unwrap(),
            creative: Some(&creative),
            fingerprint: "off-catalog-camera",
        }),
        &services,
    );
    assert_eq!(result, Err(SnapshotLoadFailure::Integrity));
    assert_eq!(
        trace.into_inner(),
        [
            "select:clinton:-",
            "convert:mate-info",
            "convert:terminal-info",
            "start-frames:camera-b,camera-a",
            "start-notices",
            "settle",
        ]
    );
}

/// Reject a detached origin before selecting the directional route seed.
#[test]
fn rejects_detached_origin_before_effects() {
    let plan = camera_plan();
    let creative = creative();
    let trace = RefCell::new(Vec::new());
    let services = ServicesFixture {
        fault: FixtureFault::None,
        trace: &trace,
    };
    let result = load_camera_route_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(&plan),
            canonical_url: "https://wrong.invalid/clinton/cameras",
            rendered_at_ms: OBSERVED_MILLIS,
        },
        Some(EffectiveAdServingBinding {
            canonical: plan.ad_placement_binding.as_ref().unwrap(),
            creative: Some(&creative),
            fingerprint: "camera-fingerprint",
        }),
        &services,
    );
    assert_eq!(result, Err(SnapshotLoadFailure::Integrity));
    assert!(trace.into_inner().is_empty());
}

/// Preserve the actual render boundary's sanitized unavailable classification.
#[test]
fn unavailable_group_never_reaches_renderer() {
    let plan = camera_plan();
    let creative = creative();
    let trace = RefCell::new(Vec::new());
    let services = ServicesFixture {
        fault: FixtureFault::GroupUnavailable,
        trace: &trace,
    };
    let template = PreparedRenderTemplate::prepare("<main>camera</main>").unwrap();
    let mut renderer = CapturingRenderer::default();
    let canonical = plan.ad_placement_binding.as_ref().unwrap();
    let selected_ad = EffectiveAdServingBinding {
        canonical,
        creative: Some(&creative),
        fingerprint: "camera-fingerprint",
    };
    let result = render_selected_document(
        DocumentLoad::Public(&plan),
        RenderEnvironment {
            origin: RenderOrigin::from_normalized("https://ferry.fyi").unwrap(),
            rendered_at_ms: OBSERVED_MILLIS,
            template: &template,
        },
        Some(ExpectedPublicAd {
            placement_key: &canonical.placement_key,
            creative: Some(&creative),
        }),
        "camera-loader",
        |request| load_camera_route_snapshot(request, Some(selected_ad), &services),
        &mut renderer,
    );
    assert_eq!(
        result,
        Err(DocumentRenderError::SnapshotLoad(
            SnapshotLoadFailure::Unavailable
        ))
    );
    assert!(renderer.snapshot.is_none());
}

/// A malformed terminal retains its actual raw camera IDs through group failure and final validation.
#[test]
fn deferred_terminal_keeps_raw_camera_requests_and_source_precedence() {
    let plan = camera_plan();
    for (name, fault, expected, events) in [
        (
            "final",
            FixtureFault::DeferredTerminal,
            SnapshotLoadFailure::Integrity,
            6,
        ),
        (
            "group",
            FixtureFault::DeferredTerminalGroupFailure,
            SnapshotLoadFailure::Unavailable,
            7,
        ),
        (
            "converter",
            FixtureFault::DeferredTerminalConverterFailure,
            SnapshotLoadFailure::Unavailable,
            2,
        ),
    ] {
        let trace = RefCell::new(Vec::new());
        let services = ServicesFixture {
            fault,
            trace: &trace,
        };
        let result = load_camera_route_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: "https://ferry.fyi/clinton/cameras",
                rendered_at_ms: OBSERVED_MILLIS,
            },
            Some(EffectiveAdServingBinding {
                canonical: plan.ad_placement_binding.as_ref().unwrap(),
                creative: None,
                fingerprint: "deferred",
            }),
            &services,
        );
        assert_eq!(result, Err(expected));
        let full = [
            "select:clinton:-",
            "convert:mate-info",
            "convert:terminal-info",
            "start-frames:camera-b,camera-a",
            "start-notices",
            "settle",
            "retain-notices",
        ];
        let trace = trace.into_inner();
        assert_eq!(trace, full[..events]);
        let failure = match expected {
            SnapshotLoadFailure::Integrity => "integrity",
            SnapshotLoadFailure::Unavailable => "unavailable",
        };
        // retain exact actual source calls separately from Rust-only join custody
        println!(
            "DEFERRED_CAMERA_CASE {name}\t{failure}\t{}",
            trace[..events.min(5)].join(",")
        );
    }
}
