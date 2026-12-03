//! Exercise the directional alerts and subscribe loader without live effects.

#![allow(dead_code)]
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
mod snapshot_camera_route_sources;
mod snapshot_directional_alert_documents;
mod snapshot_directional_alert_loader;
mod snapshot_directional_schedule_document;
mod snapshot_directional_schedule_loader;
mod snapshot_directional_schedule_sources;
mod snapshot_generation;
mod snapshot_home;
mod snapshot_identity;
mod snapshot_json;
mod snapshot_notice_reads;
mod snapshot_scalars;
mod snapshot_schedule_projection;
mod snapshot_terminal_projection;
mod snapshot_today;
mod snapshot_today_document;
mod supervisor;

#[cfg(test)]
use admission::IsolatedRenderer;
#[cfg(test)]
use canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity};
use document_admission::PublicDocumentPlan;
use document_cache::HostProfile;
#[cfg(test)]
use document_render::render_selected_document;
use document_render::{DocumentLoad, SnapshotLoad, SnapshotLoadFailure};
#[cfg(test)]
use render_request::{PreparedRenderTemplate, RenderEnvironment, RenderOrigin};
use route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route};
use snapshot_directional_alert_loader::*;
use snapshot_directional_schedule_loader::{
    DirectionalScheduleSelectionRequest, DirectionalScheduleSelectionView,
    DirectionalScheduleTerminalRead, DirectionalScheduleTerminalReadFailure,
};
use snapshot_home::{HomeAnnouncement, HomeNotices};
use snapshot_terminal_projection::{
    DeferredTerminalProjectionInput, GuardedString, HtmlToPlainTextOptions, TerminalIdentity,
    TerminalInfoEntry, TerminalInfoKey, TerminalLocationInput, TerminalProjectionInput,
    TerminalProjectionSource, TerminalRouteEntry, TerminalRouteInput,
};
use std::{
    cell::{Cell, RefCell},
    io::{self, BufRead},
    rc::Rc,
};
#[cfg(test)]
use supervisor::{RenderReply, SupervisorError};

const RENDERED_AT_MILLIS: u64 = 1_775_000_000_000;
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
const SEATTLE: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "SEA",
    id: "7",
    name: "Seattle",
};
const BAINBRIDGE: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "BBG",
    id: "3",
    name: "Bainbridge Island",
};
const BREMERTON: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "BMT",
    id: "4",
    name: "Bremerton",
};
const STORE_NEW_MATE: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "NEW",
    id: "store_new_mate",
    name: "Store New Mate",
};
const CLINTON_MATES: &[TerminalIdentity<'static>] = &[MUKILTEO];
const CLINTON_OFF_CATALOG_MATES: &[TerminalIdentity<'static>] = &[STORE_NEW_MATE];
const CLINTON_STALE_MANY_MATES: &[TerminalIdentity<'static>] = &[MUKILTEO, BAINBRIDGE];
const MUKILTEO_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const SEATTLE_MATES: &[TerminalIdentity<'static>] = &[BREMERTON, BAINBRIDGE];
const SEATTLE_STALE_ONE_MATE: &[TerminalIdentity<'static>] = &[BAINBRIDGE];
const BAINBRIDGE_MATES: &[TerminalIdentity<'static>] = &[SEATTLE];
const BREMERTON_MATES: &[TerminalIdentity<'static>] = &[SEATTLE];
const STORE_NEW_MATE_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const INFO: &[TerminalInfoEntry<'static>] = &[TerminalInfoEntry {
    key: TerminalInfoKey::Ada,
    value: GuardedString::String("<p>Accessible</p>"),
}];
const DUPLICATE_INFO: &[TerminalInfoEntry<'static>] = &[
    TerminalInfoEntry {
        key: TerminalInfoKey::Ada,
        value: GuardedString::String("<p>Accessible</p>"),
    },
    TerminalInfoEntry {
        key: TerminalInfoKey::Ada,
        value: GuardedString::String("<p>Duplicate</p>"),
    },
];
const CLINTON_ROUTE_IDS: &[&str] = &["5", "14"];
const CLINTON_ROUTES: &[TerminalRouteEntry<'static>] = &[TerminalRouteEntry {
    key: "5-14",
    route: TerminalRouteInput {
        abbreviation: "Muk/Clin",
        average_vehicle_capacity: None,
        crossing_time: 20.0,
        date: "source-date-is-replaced",
        description: "Clinton to Mukilteo",
        galley_hours: None,
        id: "5-14",
        normal_vehicle_capacity: None,
        normal_vehicle_max_capacity: None,
        terminal_ids: CLINTON_ROUTE_IDS,
    },
}];
const SEATTLE_ROUTE_IDS: &[&str] = &["7", "3"];
const SEATTLE_ROUTES: &[TerminalRouteEntry<'static>] = &[TerminalRouteEntry {
    key: "7-3",
    route: TerminalRouteInput {
        abbreviation: "Sea/BI",
        average_vehicle_capacity: None,
        crossing_time: 35.0,
        date: "source-date-is-replaced",
        description: "Seattle to Bainbridge Island",
        galley_hours: None,
        id: "7-3",
        normal_vehicle_capacity: None,
        normal_vehicle_max_capacity: None,
        terminal_ids: SEATTLE_ROUTE_IDS,
    },
}];
const ANNOUNCEMENTS: &[HomeAnnouncement<'static>] = &[HomeAnnouncement {
    body: "Alert notice",
    id: "alert-notice",
    title: "Service",
}];

/// Construct one normalized route plan while retaining ignored raw-query coverage.
fn plan(path: &str, raw_search: &str) -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search,
        },
        Some(StaticTerminalResolver),
    )
    .expect("public route");
    PublicDocumentPlan {
        ad_placement_binding: None,
        host: HostProfile::FerryFyi,
        matched,
    }
}

/// Construct one complete raw terminal retained by the detached directory handle.
fn terminal_input(
    identity: TerminalIdentity<'static>,
    mates: &'static [TerminalIdentity<'static>],
    routes: &'static [TerminalRouteEntry<'static>],
) -> TerminalProjectionInput<'static> {
    TerminalProjectionInput {
        identity,
        bulletins: &[],
        cameras: &[],
        has_elevator: true,
        has_food: false,
        has_overhead_loading: false,
        has_restroom: true,
        has_waiting_room: true,
        info: INFO,
        location: TerminalLocationInput {
            address: None,
            latitude: 47.6,
            link: None,
            longitude: -122.3,
        },
        mates: Some(mates),
        popularity: 1.0,
        routes: Some(routes),
        terminal_url: None,
        vessel_watch_url: None,
        wait_times: &[],
    }
}

/// Mark one complete fixture input for the shared deferred-capable selection view.
const fn complete(input: TerminalProjectionInput<'static>) -> TerminalProjectionSource<'static> {
    TerminalProjectionSource::Complete(input)
}

/// Retain only real fields that the source projects before final public-shape validation.
const fn deferred_shape(
    input: TerminalProjectionInput<'static>,
) -> TerminalProjectionSource<'static> {
    TerminalProjectionSource::DeferredIntegrity(DeferredTerminalProjectionInput {
        camera_ids: &[],
        identity: input.identity,
        info: input.info,
        mates: input.mates,
        routes: input.routes,
        wait_times: input.wait_times,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fault {
    None,
    MissingSelection,
    TerminalSourceUnavailable,
    TerminalIntegrity,
    WrongDirection,
    ImplicitRedirect,
    ExplicitRedirect,
    ImplicitRedirectConverterUnavailable,
    ExplicitRedirectConverterUnavailable,
    OffCatalogMate,
    OffCatalogMalformedTerminal,
    ConverterUnavailable,
    MalformedTerminal,
    DeferredTerminal,
    DeferredTerminalNoticesUnavailable,
    NoticesUnavailable,
}

struct TerminalDirectory {
    fault: Fault,
    trace: Rc<RefCell<Vec<String>>>,
}

impl DirectionalScheduleTerminalRead for TerminalDirectory {
    /// Select the fixture's exact direction from the detached directory handle.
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
        // typed terminal read failures stop before raw pair custody begins.
        if self.fault == Fault::TerminalSourceUnavailable {
            return Err(DirectionalScheduleTerminalReadFailure::SourceUnavailable);
        }
        // malformed held source remains distinct from an unavailable adapter effect.
        if self.fault == Fault::TerminalIntegrity {
            return Err(DirectionalScheduleTerminalReadFailure::Integrity);
        }
        // missing selected values stop before pair validation or projection
        if self.fault == Fault::MissingSelection {
            return Ok(None);
        }
        let selected = match (request.terminal_slug, request.mate_slug) {
            ("clinton", None) if self.fault == Fault::WrongDirection => {
                DirectionalScheduleSelectionView {
                    mate: complete(terminal_input(CLINTON, CLINTON_MATES, CLINTON_ROUTES)),
                    terminal: complete(terminal_input(MUKILTEO, MUKILTEO_MATES, CLINTON_ROUTES)),
                }
            }
            ("clinton", None) if self.fault == Fault::MalformedTerminal => {
                let mut terminal = terminal_input(CLINTON, CLINTON_MATES, CLINTON_ROUTES);
                terminal.info = DUPLICATE_INFO;
                DirectionalScheduleSelectionView {
                    mate: complete(terminal_input(MUKILTEO, MUKILTEO_MATES, CLINTON_ROUTES)),
                    terminal: complete(terminal),
                }
            }
            ("clinton", None)
                if matches!(
                    self.fault,
                    Fault::DeferredTerminal | Fault::DeferredTerminalNoticesUnavailable
                ) =>
            {
                DirectionalScheduleSelectionView {
                    mate: complete(terminal_input(MUKILTEO, MUKILTEO_MATES, CLINTON_ROUTES)),
                    terminal: deferred_shape(terminal_input(
                        CLINTON,
                        CLINTON_MATES,
                        CLINTON_ROUTES,
                    )),
                }
            }
            ("clinton", None)
                if matches!(
                    self.fault,
                    Fault::ImplicitRedirect | Fault::ImplicitRedirectConverterUnavailable
                ) =>
            {
                DirectionalScheduleSelectionView {
                    mate: complete(terminal_input(MUKILTEO, MUKILTEO_MATES, CLINTON_ROUTES)),
                    terminal: complete(terminal_input(
                        CLINTON,
                        CLINTON_STALE_MANY_MATES,
                        CLINTON_ROUTES,
                    )),
                }
            }
            ("clinton", None)
                if matches!(
                    self.fault,
                    Fault::OffCatalogMate | Fault::OffCatalogMalformedTerminal
                ) =>
            {
                let mut terminal =
                    terminal_input(CLINTON, CLINTON_OFF_CATALOG_MATES, CLINTON_ROUTES);
                // malformed terminal projection must win before final SEO assembly
                if self.fault == Fault::OffCatalogMalformedTerminal {
                    terminal.info = DUPLICATE_INFO;
                }
                DirectionalScheduleSelectionView {
                    mate: complete(terminal_input(
                        STORE_NEW_MATE,
                        STORE_NEW_MATE_MATES,
                        CLINTON_ROUTES,
                    )),
                    terminal: complete(terminal),
                }
            }
            ("clinton", None) => DirectionalScheduleSelectionView {
                mate: complete(terminal_input(MUKILTEO, MUKILTEO_MATES, CLINTON_ROUTES)),
                terminal: complete(terminal_input(CLINTON, CLINTON_MATES, CLINTON_ROUTES)),
            },
            ("seattle", Some("bainbridge"))
                if matches!(
                    self.fault,
                    Fault::ExplicitRedirect | Fault::ExplicitRedirectConverterUnavailable
                ) =>
            {
                DirectionalScheduleSelectionView {
                    mate: complete(terminal_input(BAINBRIDGE, BAINBRIDGE_MATES, SEATTLE_ROUTES)),
                    terminal: complete(terminal_input(
                        SEATTLE,
                        SEATTLE_STALE_ONE_MATE,
                        SEATTLE_ROUTES,
                    )),
                }
            }
            ("seattle", Some("bainbridge")) => DirectionalScheduleSelectionView {
                mate: complete(terminal_input(BAINBRIDGE, BAINBRIDGE_MATES, SEATTLE_ROUTES)),
                terminal: complete(terminal_input(SEATTLE, SEATTLE_MATES, SEATTLE_ROUTES)),
            },
            _ => return Ok(None),
        };
        Ok(Some(use_values(selected)))
    }
}

struct Services {
    fault: Fault,
    notice_calls: Cell<usize>,
    trace: Rc<RefCell<Vec<String>>>,
}

impl Services {
    /// Construct one isolated held-source adapter with shared trace custody.
    fn new(fault: Fault) -> Self {
        Self {
            fault,
            notice_calls: Cell::new(0),
            trace: Rc::new(RefCell::new(Vec::new())),
        }
    }

    /// Copy every observable source and projection effect.
    fn trace(&self) -> Vec<String> {
        self.trace.borrow().clone()
    }
}

impl DirectionalAlertSnapshotServices for Services {
    type Terminals = TerminalDirectory;
    type Notices = HomeNotices<'static>;

    /// Return the detached held directory before selecting its values.
    fn read_terminals(&self) -> Result<Self::Terminals, DirectionalAlertSourceUnavailable> {
        self.trace.borrow_mut().push("terminals".to_owned());
        Ok(TerminalDirectory {
            fault: self.fault,
            trace: Rc::clone(&self.trace),
        })
    }

    /// Read notices once only after successful terminal projection.
    fn read_notices(&self) -> Result<Self::Notices, DirectionalAlertSourceUnavailable> {
        self.notice_calls.set(self.notice_calls.get() + 1);
        self.trace.borrow_mut().push("notices".to_owned());
        // a failing held notice read remains a typed unavailable load
        if matches!(
            self.fault,
            Fault::NoticesUnavailable | Fault::DeferredTerminalNoticesUnavailable
        ) {
            return Err(DirectionalAlertSourceUnavailable);
        }
        Ok(HomeNotices {
            announcements: ANNOUNCEMENTS,
            maintenance_enabled: false,
            maintenance_message: "",
        })
    }

    /// Convert reviewed terminal HTML and preserve converter unavailability.
    fn html_to_plain_text(
        &self,
        html: &str,
        _: HtmlToPlainTextOptions,
    ) -> Result<String, DirectionalAlertSourceUnavailable> {
        self.trace.borrow_mut().push("project-terminal".to_owned());
        // converter loss stops before the sole notice read
        if self.fault == Fault::ConverterUnavailable {
            return Err(DirectionalAlertSourceUnavailable);
        }
        let conversion_count = self
            .trace
            .borrow()
            .iter()
            .filter(|entry| entry.as_str() == "project-terminal")
            .count();
        // stale cardinality remains secondary to converter loss on terminal projection
        if matches!(
            self.fault,
            Fault::ImplicitRedirectConverterUnavailable
                | Fault::ExplicitRedirectConverterUnavailable
        ) && conversion_count == 2
        {
            return Err(DirectionalAlertSourceUnavailable);
        }
        Ok(html.replace("<p>", "").replace("</p>", ""))
    }
}

/// Load one direct request so failure tests can observe exact effect boundaries.
fn load(
    plan: &PublicDocumentPlan,
    canonical_url: &str,
    services: &Services,
) -> Result<document_render::LoadedPublicSnapshot, SnapshotLoadFailure> {
    load_directional_alert_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(plan),
            canonical_url,
            rendered_at_ms: RENDERED_AT_MILLIS,
        },
        services,
    )
}

/// All four route families project both terminals before exactly one notice read.
#[test]
fn loads_all_four_route_families_in_exact_order() {
    // ignored valid and invalid date text cannot alter the fixed route day or public query
    for (path, search, canonical, selected) in [
        (
            "/clinton/alerts",
            "?date=2026-04-01",
            "https://ferry.fyi/clinton/alerts",
            "select:clinton:-",
        ),
        (
            "/seattle/bainbridge/alerts",
            "?date=invalid",
            "https://ferry.fyi/seattle/bainbridge/alerts",
            "select:seattle:bainbridge",
        ),
        (
            "/clinton/subscribe",
            "?date=2026-04-01",
            "https://ferry.fyi/clinton/subscribe",
            "select:clinton:-",
        ),
        (
            "/seattle/bainbridge/subscribe",
            "?date=invalid",
            "https://ferry.fyi/seattle/bainbridge/subscribe",
            "select:seattle:bainbridge",
        ),
    ] {
        let plan = plan(path, search);
        assert!(plan.matched.query.query_key().0.is_empty());
        let services = Services::new(Fault::None);
        load(&plan, canonical, &services).expect("validated directional alert");
        assert_eq!(services.notice_calls.get(), 1);
        assert_eq!(
            services.trace(),
            [
                "terminals",
                selected,
                "project-terminal",
                "project-terminal",
                "notices",
            ]
        );
    }
}

/// Canonical admission rejects foreign origins, ads, and adjacent routes before reads.
#[test]
fn rejects_pre_read_admission_drift_without_effects() {
    let origin_plan = plan("/clinton/alerts", "");
    let services = Services::new(Fault::None);
    assert_eq!(
        load(
            &origin_plan,
            "https://wrong.example/clinton/alerts",
            &services,
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert!(services.trace().is_empty());

    let mut ad_plan = plan("/clinton/subscribe", "");
    ad_plan.ad_placement_binding = Some(CanonicalAdPlacementBinding {
        placement_key: "forged".to_owned(),
        route_identity: CanonicalAdRouteIdentity {
            arrival_terminal_id: Some("14".to_owned()),
            canonical_path: ad_plan.matched.canonical_path.clone(),
            departure_terminal_id: Some("5".to_owned()),
            route_id: ad_plan.matched.route.id,
        },
    });
    let services = Services::new(Fault::None);
    assert_eq!(
        load(&ad_plan, "https://ferry.fyi/clinton/subscribe", &services),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert!(services.trace().is_empty());

    let adjacent = plan("/clinton/map", "");
    let services = Services::new(Fault::None);
    assert_eq!(
        load(&adjacent, "https://ferry.fyi/clinton/map", &services),
        Err(SnapshotLoadFailure::Unavailable)
    );
    assert!(services.trace().is_empty());
}

/// Missing or detached directory selections stop before terminal projection and notices.
#[test]
fn rejects_missing_and_detached_pairs_before_projection() {
    // both directory failures stop at the selected-pair boundary
    for (fault, expected) in [
        (Fault::MissingSelection, SnapshotLoadFailure::Unavailable),
        (
            Fault::TerminalSourceUnavailable,
            SnapshotLoadFailure::Unavailable,
        ),
        (Fault::TerminalIntegrity, SnapshotLoadFailure::Integrity),
        (Fault::WrongDirection, SnapshotLoadFailure::Integrity),
    ] {
        let plan = plan("/clinton/alerts", "");
        let services = Services::new(fault);
        assert_eq!(
            load(&plan, "https://ferry.fyi/clinton/alerts", &services),
            Err(expected)
        );
        assert_eq!(services.trace(), ["terminals", "select:clinton:-"]);
        assert_eq!(services.notice_calls.get(), 0);
    }
}

/// stale cardinality settles after projections while converter loss remains unavailable.
#[test]
fn preserves_implicit_and_explicit_redirect_boundaries() {
    let cases = [
        (
            Fault::ImplicitRedirect,
            SnapshotLoadFailure::Integrity,
            "/clinton/alerts",
            "https://ferry.fyi/clinton/alerts",
            "select:clinton:-",
        ),
        (
            Fault::ExplicitRedirect,
            SnapshotLoadFailure::Integrity,
            "/seattle/bainbridge/alerts",
            "https://ferry.fyi/seattle/bainbridge/alerts",
            "select:seattle:bainbridge",
        ),
        (
            Fault::ImplicitRedirectConverterUnavailable,
            SnapshotLoadFailure::Unavailable,
            "/clinton/subscribe",
            "https://ferry.fyi/clinton/subscribe",
            "select:clinton:-",
        ),
        (
            Fault::ExplicitRedirectConverterUnavailable,
            SnapshotLoadFailure::Unavailable,
            "/seattle/bainbridge/subscribe",
            "https://ferry.fyi/seattle/bainbridge/subscribe",
            "select:seattle:bainbridge",
        ),
    ];
    // both stale directions project mate then terminal before any notice source
    for (fault, expected, path, canonical, selected) in cases {
        let plan = plan(path, "");
        let services = Services::new(fault);
        assert_eq!(load(&plan, canonical, &services), Err(expected));
        assert_eq!(
            services.trace(),
            [
                "terminals",
                selected,
                "project-terminal",
                "project-terminal"
            ]
        );
        assert_eq!(services.notice_calls.get(), 0);
    }
}

/// off-catalog implicit SEO fails only after route and notices settle
#[test]
fn preserves_off_catalog_implicit_final_seo_ordering() {
    let plan = plan("/clinton/alerts", "");
    let services = Services::new(Fault::OffCatalogMate);
    assert_eq!(
        load(&plan, "https://ferry.fyi/clinton/alerts", &services),
        Err(SnapshotLoadFailure::Unavailable)
    );
    assert_eq!(services.notice_calls.get(), 1);
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "select:clinton:-",
            "project-terminal",
            "project-terminal",
            "notices",
        ]
    );

    let services = Services::new(Fault::OffCatalogMalformedTerminal);
    assert_eq!(
        load(&plan, "https://ferry.fyi/clinton/alerts", &services),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert_eq!(services.notice_calls.get(), 0);
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "select:clinton:-",
            "project-terminal",
            "project-terminal",
        ]
    );
}

/// Converter loss and malformed held records retain distinct failure classes.
#[test]
fn separates_converter_unavailability_from_structural_integrity() {
    let cases = [
        (
            Fault::ConverterUnavailable,
            SnapshotLoadFailure::Unavailable,
            vec!["terminals", "select:clinton:-", "project-terminal"],
        ),
        (
            Fault::MalformedTerminal,
            SnapshotLoadFailure::Integrity,
            vec![
                "terminals",
                "select:clinton:-",
                "project-terminal",
                "project-terminal",
            ],
        ),
    ];
    // neither projection failure authorizes the notice source
    for (fault, expected, trace) in cases {
        let plan = plan("/clinton/subscribe", "");
        let services = Services::new(fault);
        assert_eq!(
            load(&plan, "https://ferry.fyi/clinton/subscribe", &services),
            Err(expected)
        );
        assert_eq!(services.trace(), trace);
        assert_eq!(services.notice_calls.get(), 0);
    }
}

/// Notice loss happens once and only after both terminal projections succeed.
#[test]
fn reads_failing_notices_once_after_successful_projection() {
    let plan = plan("/clinton/alerts", "");
    let services = Services::new(Fault::NoticesUnavailable);
    assert_eq!(
        load(&plan, "https://ferry.fyi/clinton/alerts", &services),
        Err(SnapshotLoadFailure::Unavailable)
    );
    assert_eq!(services.notice_calls.get(), 1);
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "select:clinton:-",
            "project-terminal",
            "project-terminal",
            "notices",
        ]
    );
}

/// Public-shape rejection remains behind notices while notice loss retains precedence.
#[test]
fn defers_public_shape_integrity_until_after_notices() {
    let plan = plan("/clinton/alerts", "");
    let cases = [
        (Fault::DeferredTerminal, SnapshotLoadFailure::Integrity),
        (
            Fault::DeferredTerminalNoticesUnavailable,
            SnapshotLoadFailure::Unavailable,
        ),
    ];
    // both cases must cross the same notice boundary before their final classification.
    for (fault, expected) in cases {
        let services = Services::new(fault);
        assert_eq!(
            load(&plan, "https://ferry.fyi/clinton/alerts", &services),
            Err(expected)
        );
        assert_eq!(services.notice_calls.get(), 1);
        assert_eq!(services.trace().last().map(String::as_str), Some("notices"));
    }
}

#[cfg(test)]
#[derive(Default)]
struct CapturingRenderer {
    snapshot: Option<Vec<u8>>,
}

#[cfg(test)]
impl IsolatedRenderer for CapturingRenderer {
    /// Capture validated snapshot bytes from the existing renderer envelope.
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

/// The loader transfers one validated document with the fixed Pacific route day.
#[test]
fn renders_validated_document_with_fixed_route_day() {
    let plan = plan("/clinton/subscribe", "?date=1999-01-01");
    let services = Services::new(Fault::None);
    let template = PreparedRenderTemplate::prepare("<main>alerts</main>").unwrap();
    let mut renderer = CapturingRenderer::default();
    render_selected_document(
        DocumentLoad::Public(&plan),
        RenderEnvironment {
            origin: RenderOrigin::from_normalized("https://ferry.fyi").unwrap(),
            rendered_at_ms: RENDERED_AT_MILLIS,
            template: &template,
        },
        None,
        "directional-alert-loader",
        |request| load_directional_alert_snapshot(request, &services),
        &mut renderer,
    )
    .expect("rendered directional alert document");
    let snapshot = String::from_utf8(renderer.snapshot.unwrap()).unwrap();
    assert!(snapshot.contains(r#""normalizedUrl":{"path":"/clinton/subscribe","query":{}}"#));
    assert!(snapshot.contains(r#""date":"2026-03-31","description":"Clinton to Mukilteo""#));
    assert!(snapshot.contains(r#""alertGuidance":{"outcome":"value""#));
    assert!(!snapshot.contains(r#""ad":"#));
}

/// Run one closed effect case for the extracted TypeScript differential.
fn protocol_case(name: &str) -> (&'static str, Vec<String>) {
    let (path, canonical, fault) = match name {
        "terminal-alerts" => (
            "/clinton/alerts",
            "https://ferry.fyi/clinton/alerts",
            Fault::None,
        ),
        "mate-alerts" => (
            "/seattle/bainbridge/alerts",
            "https://ferry.fyi/seattle/bainbridge/alerts",
            Fault::None,
        ),
        "terminal-subscribe" => (
            "/clinton/subscribe",
            "https://ferry.fyi/clinton/subscribe",
            Fault::None,
        ),
        "mate-subscribe" => (
            "/seattle/bainbridge/subscribe",
            "https://ferry.fyi/seattle/bainbridge/subscribe",
            Fault::None,
        ),
        "converter-failure" => (
            "/clinton/alerts",
            "https://ferry.fyi/clinton/alerts",
            Fault::ConverterUnavailable,
        ),
        "notices-failure" => (
            "/clinton/subscribe",
            "https://ferry.fyi/clinton/subscribe",
            Fault::NoticesUnavailable,
        ),
        _ => panic!("unknown protocol case"),
    };
    let plan = plan(path, "");
    let services = Services::new(fault);
    let result = load(&plan, canonical, &services);
    let outcome = if result.is_ok() { "ok" } else { "error" };
    (outcome, services.trace())
}

/// Serve deterministic effect traces to the exact extracted TypeScript checker.
fn main() {
    // preserve the input case order selected by the inert Node oracle
    for line in io::stdin().lock().lines() {
        let name = line.expect("case name");
        let (outcome, trace) = protocol_case(&name);
        println!("{name}\t{outcome}\t{}", trace.join(","));
    }
}
