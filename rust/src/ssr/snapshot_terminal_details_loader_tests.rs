//! Exercise the typed terminal-details loader and its Pacific calendar seam.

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
mod snapshot_terminal_details_document;
mod snapshot_terminal_details_loader;
mod snapshot_terminal_projection;
mod snapshot_today;
mod snapshot_today_document;
mod supervisor;

use canonical_resolver::{
    CanonicalAdPlacementBinding, CanonicalAdRouteIdentity, catalog_id_for_slug,
};
#[cfg(test)]
use document_admission::NotFoundDocumentPlan;
use document_admission::PublicDocumentPlan;
use document_cache::HostProfile;
use document_cache_fill::EffectiveAdServingBinding;
use document_render::{DocumentLoad, SnapshotLoad, SnapshotLoadFailure};
#[cfg(test)]
use route_match::RouteDefinition;
use route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route};
use snapshot_directional_schedule_loader::{
    DirectionalScheduleSelectionRequest, DirectionalScheduleSelectionView,
    DirectionalScheduleTerminalRead, DirectionalScheduleTerminalReadFailure,
    plan_directional_schedule_dates,
};
use snapshot_home::{HomeAnnouncement, HomeNotices};
use snapshot_json::AdCampaignCreative;
use snapshot_terminal_details_loader::*;
use snapshot_terminal_projection::{
    DeferredTerminalProjectionInput, GuardedString, HtmlToPlainTextOptions, TerminalIdentity,
    TerminalInfoEntry, TerminalInfoKey, TerminalLocationInput, TerminalProjectionInput,
    TerminalProjectionSource,
};
use std::{
    cell::RefCell,
    io::{self, BufRead},
    rc::Rc,
};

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
const STORE_NEW_MATE: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "NEW",
    id: "store_new_mate",
    name: "Store New Mate",
};
const FORGED: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "BAD",
    id: "forged",
    name: "Forged",
};
const CLINTON_MATES: &[TerminalIdentity<'static>] = &[MUKILTEO];
const MUKILTEO_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const MULTI_MATES: &[TerminalIdentity<'static>] = &[STORE_NEW_MATE, MUKILTEO];
const STORE_NEW_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const SELF_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const FORGED_MATES: &[TerminalIdentity<'static>] = &[FORGED];
const TERMINAL_INFO: &[TerminalInfoEntry<'static>] = &[TerminalInfoEntry {
    key: TerminalInfoKey::Ada,
    value: GuardedString::String("<p>terminal</p>"),
}];
const MATE_INFO: &[TerminalInfoEntry<'static>] = &[TerminalInfoEntry {
    key: TerminalInfoKey::Ada,
    value: GuardedString::String("<p>mate</p>"),
}];
const DUPLICATE_INFO: &[TerminalInfoEntry<'static>] = &[
    TerminalInfoEntry {
        key: TerminalInfoKey::Ada,
        value: GuardedString::String("<p>terminal</p>"),
    },
    TerminalInfoEntry {
        key: TerminalInfoKey::Ada,
        value: GuardedString::String("<p>duplicate</p>"),
    },
];
const ANNOUNCEMENTS: &[HomeAnnouncement<'static>] = &[HomeAnnouncement {
    body: "Terminal notice",
    id: "terminal-notice",
    title: "Dock",
}];

/// Construct one matched plan and held terminal placement.
fn plan(path: &str, raw_search: &str, departure_id: &str, arrival_id: &str) -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search,
        },
        Some(StaticTerminalResolver),
    )
    .expect("terminal route");
    PublicDocumentPlan {
        ad_placement_binding: Some(CanonicalAdPlacementBinding {
            placement_key: format!("terminal--{departure_id}--{arrival_id}"),
            route_identity: CanonicalAdRouteIdentity {
                arrival_terminal_id: Some(arrival_id.to_owned()),
                canonical_path: matched.canonical_path.clone(),
                departure_terminal_id: Some(departure_id.to_owned()),
                route_id: matched.route.id,
            },
        }),
        host: HostProfile::FerryFyi,
        matched,
    }
}

/// Construct one raw stored terminal row with controlled mates and info.
fn terminal_input(
    identity: TerminalIdentity<'static>,
    mates: &'static [TerminalIdentity<'static>],
    info: &'static [TerminalInfoEntry<'static>],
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
        info,
        location: TerminalLocationInput {
            address: None,
            latitude: 47.6,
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

/// Construct one serving creative already selected outside the loader.
fn creative(placement_key: &str) -> AdCampaignCreative {
    AdCampaignCreative {
        advertiser_name: "Ferry FYI".to_owned(),
        body: "Terminal planning".to_owned(),
        campaign_id: "terminal-loader".to_owned(),
        headline: "Plan the dock".to_owned(),
        placement_key: placement_key.to_owned(),
        target_url: "https://ferry.fyi/about".to_owned(),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fault {
    None,
    DirectoryUnavailable,
    SelectionUnavailable,
    SelectionIntegrity,
    DeferredTerminal,
    DeferredTerminalNoticeUnavailable,
    DeferredTerminalConverterUnavailable,
    MissingTerminal,
    NoMates,
    MissingFirstMate,
    TerminalIdentityDrift,
    MateIdentityDrift,
    ConverterUnavailable,
    DuplicateInfo,
    NoticeUnavailable,
    StoreNewFirst,
    StoreNewFirstConverterUnavailable,
    SelfFirst,
}

struct TerminalDirectory {
    fault: Fault,
    trace: Rc<RefCell<Vec<String>>>,
}

impl TerminalDirectory {
    /// Return only the exact keyed row while exposing lookup order to tests.
    fn by_id(&self, terminal_id: &str) -> Option<TerminalProjectionInput<'_>> {
        self.trace
            .borrow_mut()
            .push(format!("lookup:{terminal_id}"));
        // missing departure and missing first-mate rows remain typed absence
        if self.fault == Fault::MissingTerminal && terminal_id == "5"
            || self.fault == Fault::MissingFirstMate && terminal_id == "store_new_mate"
        {
            return None;
        }
        if terminal_id == "5" {
            let identity = if self.fault == Fault::TerminalIdentityDrift {
                FORGED
            } else {
                CLINTON
            };
            let mates = match self.fault {
                Fault::NoMates => &[],
                Fault::MissingFirstMate
                | Fault::StoreNewFirst
                | Fault::StoreNewFirstConverterUnavailable => MULTI_MATES,
                Fault::SelfFirst => SELF_MATES,
                _ => CLINTON_MATES,
            };
            let info = if self.fault == Fault::DuplicateInfo {
                DUPLICATE_INFO
            } else {
                TERMINAL_INFO
            };
            return Some(terminal_input(identity, mates, info));
        }
        if terminal_id == "14" {
            let identity = if self.fault == Fault::MateIdentityDrift {
                FORGED
            } else {
                MUKILTEO
            };
            return Some(terminal_input(identity, MUKILTEO_MATES, MATE_INFO));
        }
        if terminal_id == "store_new_mate"
            && matches!(
                self.fault,
                Fault::StoreNewFirst | Fault::StoreNewFirstConverterUnavailable
            )
        {
            return Some(terminal_input(STORE_NEW_MATE, STORE_NEW_MATES, MATE_INFO));
        }
        None
    }
}

impl DirectionalScheduleTerminalRead for TerminalDirectory {
    /// Retain the exact first pair and expose only real deferred fields.
    fn with_selected<T>(
        &self,
        request: DirectionalScheduleSelectionRequest<'_>,
        use_values: impl FnOnce(DirectionalScheduleSelectionView<'_>) -> T,
    ) -> Result<Option<T>, DirectionalScheduleTerminalReadFailure> {
        // typed source failures are not interchangeable
        match self.fault {
            Fault::SelectionUnavailable => {
                return Err(DirectionalScheduleTerminalReadFailure::SourceUnavailable);
            }
            Fault::SelectionIntegrity => {
                return Err(DirectionalScheduleTerminalReadFailure::Integrity);
            }
            _ => {}
        }
        assert!(request.mate_slug.is_none());
        // look up the requested terminal and its exact first mate
        let Some(terminal) =
            catalog_id_for_slug(request.terminal_slug).and_then(|id| self.by_id(id))
        else {
            return Ok(None);
        };
        let Some(mate) = terminal
            .mates
            .and_then(|mates| mates.first())
            .and_then(|mate| self.by_id(mate.id))
        else {
            return Ok(None);
        };
        // malformed terminal shape retains real fields needed before final validation
        let terminal = if matches!(
            self.fault,
            Fault::DeferredTerminal
                | Fault::DeferredTerminalNoticeUnavailable
                | Fault::DeferredTerminalConverterUnavailable
        ) {
            TerminalProjectionSource::DeferredIntegrity(DeferredTerminalProjectionInput {
                camera_ids: &[],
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
            terminal,
            mate: TerminalProjectionSource::Complete(mate),
        })))
    }
}

struct Services {
    fault: Fault,
    trace: Rc<RefCell<Vec<String>>>,
}

impl Services {
    /// Construct one isolated adapter and shared operation trace.
    fn new(fault: Fault) -> Self {
        Self {
            fault,
            trace: Rc::new(RefCell::new(Vec::new())),
        }
    }

    /// Copy the complete trace after one loader attempt.
    fn trace(&self) -> Vec<String> {
        self.trace.borrow().clone()
    }
}

impl TerminalDetailsSnapshotServices for Services {
    type Terminals = TerminalDirectory;
    type Notices = HomeNotices<'static>;

    /// Read exactly one detached raw directory.
    fn read_terminals(&self) -> Result<Self::Terminals, TerminalDetailsSourceUnavailable> {
        self.trace.borrow_mut().push("terminals".to_owned());
        // true directory read loss never becomes public absence
        if self.fault == Fault::DirectoryUnavailable {
            return Err(TerminalDetailsSourceUnavailable);
        }
        Ok(TerminalDirectory {
            fault: self.fault,
            trace: Rc::clone(&self.trace),
        })
    }

    /// Read notices only after both projections settle.
    fn read_notices(&self) -> Result<Self::Notices, TerminalDetailsSourceUnavailable> {
        self.trace.borrow_mut().push("notices".to_owned());
        // notice loss aborts rather than publishing a partial document
        if matches!(
            self.fault,
            Fault::NoticeUnavailable | Fault::DeferredTerminalNoticeUnavailable
        ) {
            return Err(TerminalDetailsSourceUnavailable);
        }
        Ok(HomeNotices {
            announcements: ANNOUNCEMENTS,
            maintenance_enabled: false,
            maintenance_message: "",
        })
    }

    /// Record exact mate-then-terminal converter order.
    fn html_to_plain_text(
        &self,
        html: &str,
        _: HtmlToPlainTextOptions,
    ) -> Result<String, TerminalDetailsSourceUnavailable> {
        self.trace.borrow_mut().push(format!("convert:{html}"));
        // external converter loss remains source unavailability
        if matches!(
            self.fault,
            Fault::ConverterUnavailable
                | Fault::StoreNewFirstConverterUnavailable
                | Fault::DeferredTerminalConverterUnavailable
        ) {
            return Err(TerminalDetailsSourceUnavailable);
        }
        Ok(html.replace("<p>", "").replace("</p>", ""))
    }
}

/// Invoke one load with the exact already-selected serving binding.
fn load(
    plan: &PublicDocumentPlan,
    creative: Option<&AdCampaignCreative>,
    canonical_url: &str,
    services: &Services,
) -> Result<document_render::LoadedPublicSnapshot, SnapshotLoadFailure> {
    let canonical = plan
        .ad_placement_binding
        .as_ref()
        .expect("terminal placement");
    load_terminal_details_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(plan),
            canonical_url,
            rendered_at_ms: RENDERED_AT_MILLIS,
        },
        Some(EffectiveAdServingBinding {
            canonical,
            creative,
            fingerprint: "terminal-loader",
        }),
        services,
    )
}

/// One directory read selects the first row and projects mate before terminal.
#[test]
fn loads_one_exact_first_pair_then_notices() {
    let plan = plan("/clinton/terminal", "", "5", "14");
    let creative = creative("terminal--5--14");
    let services = Services::new(Fault::None);
    assert!(
        load(
            &plan,
            Some(&creative),
            "https://ferry.fyi/clinton/terminal",
            &services,
        )
        .is_ok()
    );
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "lookup:5",
            "lookup:14",
            "convert:<p>mate</p>",
            "convert:<p>terminal</p>",
            "notices",
        ]
    );
}

/// An uncatalogued first row wins over later known mates without fallback.
#[test]
fn loads_the_store_only_first_mate_and_never_looks_up_later_rows() {
    let plan = plan("/clinton/terminal", "", "5", "store_new_mate");
    let services = Services::new(Fault::StoreNewFirst);
    assert!(load(&plan, None, "https://ferry.fyi/clinton/terminal", &services,).is_ok());
    assert_eq!(
        services.trace()[..3],
        ["terminals", "lookup:5", "lookup:store_new_mate"]
    );
    assert!(!services.trace().iter().any(|event| event == "lookup:14"));
}

/// A changed first mate's converter failure precedes stale held-ad integrity.
#[test]
fn changed_first_mate_converter_failure_wins_before_pair_comparison() {
    let stale_pair = plan("/clinton/terminal", "", "5", "14");
    let services = Services::new(Fault::StoreNewFirstConverterUnavailable);
    assert_eq!(
        load(
            &stale_pair,
            None,
            "https://ferry.fyi/clinton/terminal",
            &services,
        ),
        Err(SnapshotLoadFailure::Unavailable)
    );
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "lookup:5",
            "lookup:store_new_mate",
            "convert:<p>mate</p>",
        ]
    );
}

/// A held self-first row remains legal and uses the same keyed row twice.
#[test]
fn loads_a_self_first_pair_without_inventing_distinctness() {
    let plan = plan("/clinton/terminal", "", "5", "5");
    let services = Services::new(Fault::SelfFirst);
    assert!(load(&plan, None, "https://ferry.fyi/clinton/terminal", &services,).is_ok());
    assert_eq!(services.trace()[..3], ["terminals", "lookup:5", "lookup:5"]);
}

/// Missing directory, departure, mate list, or exact first row is unavailable.
#[test]
fn preserves_all_typed_directory_absence_as_unavailable() {
    // each absence class aborts before notice access
    for (fault, arrival_id) in [
        (Fault::DirectoryUnavailable, "14"),
        (Fault::SelectionUnavailable, "14"),
        (Fault::MissingTerminal, "14"),
        (Fault::NoMates, "14"),
        (Fault::MissingFirstMate, "store_new_mate"),
    ] {
        let plan = plan("/clinton/terminal", "", "5", arrival_id);
        let services = Services::new(fault);
        assert_eq!(
            load(&plan, None, "https://ferry.fyi/clinton/terminal", &services,),
            Err(SnapshotLoadFailure::Unavailable)
        );
        assert!(!services.trace().iter().any(|event| event == "notices"));
    }
}

/// Key/identity and canonical ad pair drift are structural integrity failures.
#[test]
fn rejects_forged_stored_identity_and_held_pair() {
    // stored row identity cannot detach from either exact directory key
    for fault in [
        Fault::TerminalIdentityDrift,
        Fault::MateIdentityDrift,
        Fault::SelectionIntegrity,
    ] {
        let plan = plan("/clinton/terminal", "", "5", "14");
        let services = Services::new(fault);
        assert_eq!(
            load(&plan, None, "https://ferry.fyi/clinton/terminal", &services,),
            Err(SnapshotLoadFailure::Integrity)
        );
        assert!(!services.trace().iter().any(|event| event == "notices"));
    }
    let wrong_pair = plan("/clinton/terminal", "", "5", "14");
    let services = Services::new(Fault::StoreNewFirst);
    assert_eq!(
        load(
            &wrong_pair,
            None,
            "https://ferry.fyi/clinton/terminal",
            &services,
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "lookup:5",
            "lookup:store_new_mate",
            "convert:<p>mate</p>",
            "convert:<p>terminal</p>",
        ]
    );
}

/// Converter and notice loss stay unavailable while malformed structure is integrity.
#[test]
fn preserves_projection_and_notice_failure_classes() {
    let plan = plan("/clinton/terminal", "", "5", "14");
    // both external ports fail without fabricated output
    for fault in [Fault::ConverterUnavailable, Fault::NoticeUnavailable] {
        let services = Services::new(fault);
        assert_eq!(
            load(&plan, None, "https://ferry.fyi/clinton/terminal", &services,),
            Err(SnapshotLoadFailure::Unavailable)
        );
    }
    let malformed = Services::new(Fault::DuplicateInfo);
    assert_eq!(
        load(
            &plan,
            None,
            "https://ferry.fyi/clinton/terminal",
            &malformed,
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert!(!malformed.trace().iter().any(|event| event == "notices"));
}

/// Deferred terminal shape must not hide a converter or notice source failure.
#[test]
fn deferred_terminal_shape_preserves_source_precedence() {
    let plan = plan("/clinton/terminal", "", "5", "14");
    let full_trace = [
        "terminals",
        "lookup:5",
        "lookup:14",
        "convert:<p>mate</p>",
        "convert:<p>terminal</p>",
        "notices",
    ];
    // each outcome retains the same effects up to its first actual failure
    for (fault, expected, events) in [
        (Fault::DeferredTerminal, SnapshotLoadFailure::Integrity, 6),
        (
            Fault::DeferredTerminalNoticeUnavailable,
            SnapshotLoadFailure::Unavailable,
            6,
        ),
        (
            Fault::DeferredTerminalConverterUnavailable,
            SnapshotLoadFailure::Unavailable,
            4,
        ),
    ] {
        let services = Services::new(fault);
        assert_eq!(
            load(&plan, None, "https://ferry.fyi/clinton/terminal", &services),
            Err(expected)
        );
        assert_eq!(services.trace(), full_trace[..events]);
    }
}

/// Wrong status, route, host, URL, query, or ad state stops before directory I/O.
#[test]
fn rejects_invalid_admission_before_services() {
    let terminal = plan("/clinton/terminal", "", "5", "14");
    let services = Services::new(Fault::None);
    let not_found_match = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: "/missing-page",
            raw_search: "",
        },
        Some(StaticTerminalResolver),
    )
    .expect("not found route");
    let not_found = NotFoundDocumentPlan {
        host: HostProfile::FerryFyi,
        matched: not_found_match,
    };
    assert_eq!(
        load_terminal_details_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::NotFound(&not_found),
                canonical_url: "https://ferry.fyi/404",
                rendered_at_ms: RENDERED_AT_MILLIS,
            },
            None,
            &services,
        ),
        Err(SnapshotLoadFailure::Unavailable)
    );
    let explicit = plan("/seattle/bainbridge/terminal", "", "7", "3");
    assert_eq!(
        load(
            &explicit,
            None,
            "https://ferry.fyi/seattle/bainbridge/terminal",
            &services,
        ),
        Err(SnapshotLoadFailure::Unavailable)
    );
    let wrong_route = plan("/clinton/fare", "", "5", "14");
    assert_eq!(
        load(
            &wrong_route,
            None,
            "https://ferry.fyi/clinton/fare",
            &services,
        ),
        Err(SnapshotLoadFailure::Unavailable)
    );
    let mut wrong_host = plan("/clinton/terminal", "", "5", "14");
    wrong_host.host = HostProfile::HowManyBoatsToday;
    assert_eq!(
        load(
            &wrong_host,
            None,
            "https://ferry.fyi/clinton/terminal",
            &services,
        ),
        Err(SnapshotLoadFailure::Unavailable)
    );
    assert_eq!(
        load(
            &terminal,
            None,
            "https://evilferry.fyi/clinton/terminal",
            &services,
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert_eq!(
        load(
            &terminal,
            None,
            "https://ferry.fyi/clinton/terminal?date=2026-04-01",
            &services,
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert!(services.trace().is_empty());
}

/// Missing or detached held serving state is rejected before terminal reads.
#[test]
fn rejects_incoherent_held_ad_before_services() {
    let canonical_plan = plan("/clinton/terminal", "", "5", "14");
    let services = Services::new(Fault::None);
    assert_eq!(
        load_terminal_details_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&canonical_plan),
                canonical_url: "https://ferry.fyi/clinton/terminal",
                rendered_at_ms: RENDERED_AT_MILLIS,
            },
            None,
            &services,
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    let wrong_creative = creative("terminal--14--5");
    assert_eq!(
        load(
            &canonical_plan,
            Some(&wrong_creative),
            "https://ferry.fyi/clinton/terminal",
            &services,
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    let mut forged = plan("/clinton/terminal", "", "5", "14");
    forged
        .ad_placement_binding
        .as_mut()
        .expect("placement")
        .placement_key = "terminal--14--5".to_owned();
    assert_eq!(
        load(
            &forged,
            None,
            "https://ferry.fyi/clinton/terminal",
            &services,
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    let mut wrong_departure = plan("/clinton/terminal", "", "5", "14");
    let binding = wrong_departure
        .ad_placement_binding
        .as_mut()
        .expect("placement");
    binding.placement_key = "terminal--14--5".to_owned();
    binding.route_identity.departure_terminal_id = Some("14".to_owned());
    binding.route_identity.arrival_terminal_id = Some("5".to_owned());
    assert_eq!(
        load(
            &wrong_departure,
            None,
            "https://ferry.fyi/clinton/terminal",
            &services,
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert!(services.trace().is_empty());
}

/// Full replay rejects altered generated manifest fields before terminal reads.
#[test]
fn rejects_altered_manifest_before_services() {
    let mut plan = plan("/clinton/terminal", "", "5", "14");
    let altered = Box::leak(Box::new(RouteDefinition {
        required_sources: &[],
        ..*plan.matched.route
    }));
    plan.matched.route = altered;
    let services = Services::new(Fault::None);
    assert_eq!(
        load(&plan, None, "https://ferry.fyi/clinton/terminal", &services,),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert!(services.trace().is_empty());
}

/// Ignored raw selectors normalize to the sole public terminal URL.
#[test]
fn accepts_ignored_raw_query_after_normalization() {
    let plan = plan(
        "/clinton/terminal",
        "?date=2026-04-01&fareMode=vehicle",
        "5",
        "14",
    );
    let services = Services::new(Fault::None);
    assert!(load(&plan, None, "https://ferry.fyi/clinton/terminal", &services,).is_ok());
}

/// Emit Pacific 03:00 calendar cases for the actual TypeScript differential.
fn main() {
    // preserve checker case order exactly
    for line in io::stdin().lock().lines() {
        let name = line.expect("case line");
        let clock = match name.as_str() {
            "spring-before" => 1_772_963_999_999,
            "spring-after" => 1_772_964_000_000,
            "spring-next" => 1_773_050_400_000,
            "fall-before" => 1_793_523_599_999,
            "fall-after" => 1_793_523_600_000,
            "fall-next" => 1_793_610_000_000,
            _ => panic!("unknown calendar case"),
        };
        let dates = plan_directional_schedule_dates(clock, None).expect("calendar");
        println!("{}", dates.route);
    }
}
