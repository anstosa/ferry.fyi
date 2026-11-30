//! Exercise the typed directional schedule loader and its calendar oracle.

// the standalone root mounts complete production loader and validation modules
#![allow(dead_code)]
// snapshot validation owns a private scalar module beside the public writer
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
mod snapshot_scalars;
mod snapshot_schedule_projection;
mod snapshot_terminal_projection;
mod snapshot_today;
mod snapshot_today_document;
mod supervisor;

#[cfg(test)]
use admission::IsolatedRenderer;
use canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity};
use document_admission::PublicDocumentPlan;
use document_cache::HostProfile;
#[cfg(test)]
use document_cache_fill::EffectiveAdServingBinding;
#[cfg(test)]
use document_render::{
    DocumentLoad, ExpectedPublicAd, SnapshotLoad, SnapshotLoadFailure, render_selected_document,
};
#[cfg(test)]
use render_request::{PreparedRenderTemplate, RenderEnvironment, RenderOrigin};
use route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route};
use snapshot_directional_schedule_loader::*;
use snapshot_home::{HomeAnnouncement, HomeNotices};
use snapshot_json::AdCampaignCreative;
use snapshot_schedule_projection::{
    OptionalNumber, PublicScheduleProjectionInput, ScheduleResponseProjectionInput,
};
use snapshot_terminal_projection::{
    DeferredTerminalProjectionInput, GuardedString, HtmlToPlainTextOptions, TerminalIdentity,
    TerminalInfoEntry, TerminalInfoKey, TerminalLocationInput, TerminalProjectionInput,
    TerminalProjectionSource, TerminalRouteEntry, TerminalRouteInput, TerminalWaitTimeInput,
};
use snapshot_today::TodayWsfStatus;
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
const STORE_NEW_MATE: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "NEW",
    id: "store_new_mate",
    name: "Store New Mate",
};
const SEATTLE: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "SEA",
    id: "7",
    name: "Seattle",
};
const BAINBRIDGE: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "BBG",
    id: "3",
    name: "Bainbridge",
};
const CLINTON_MATES: &[TerminalIdentity<'static>] = &[MUKILTEO];
const MUKILTEO_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const STORE_NEW_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const CHANGED_SINGLE_MATES: &[TerminalIdentity<'static>] = &[STORE_NEW_MATE];
const CHANGED_MULTIPLE_MATES: &[TerminalIdentity<'static>] = &[MUKILTEO, STORE_NEW_MATE];
const CHANGED_EXPLICIT_SINGLE_MATES: &[TerminalIdentity<'static>] = &[BAINBRIDGE];
const BAINBRIDGE_MATES: &[TerminalIdentity<'static>] = &[SEATTLE];
const INFO: &[TerminalInfoEntry<'static>] = &[TerminalInfoEntry {
    key: TerminalInfoKey::Ada,
    value: GuardedString::String("<p>Accessible</p>"),
}];
const ROUTE_IDS: &[&str] = &["5", "14"];
const ROUTES: &[TerminalRouteEntry<'static>] = &[TerminalRouteEntry {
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
        terminal_ids: ROUTE_IDS,
    },
}];
const ANNOUNCEMENTS: &[HomeAnnouncement<'static>] = &[HomeAnnouncement {
    body: "Schedule notice",
    id: "schedule-notice",
    title: "Sailings",
}];

/// Construct the selected schedule plan, including raw query rejection metadata.
fn schedule_plan(raw_search: &str) -> PublicDocumentPlan {
    schedule_plan_for("/clinton", raw_search, "5", "14")
}

/// Construct either canonical schedule route family with its exact selected IDs.
fn schedule_plan_for(
    pathname: &str,
    raw_search: &str,
    departure_id: &str,
    arrival_id: &str,
) -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname,
            raw_search,
        },
        Some(StaticTerminalResolver),
    )
    .expect("schedule route");
    PublicDocumentPlan {
        ad_placement_binding: Some(CanonicalAdPlacementBinding {
            placement_key: format!("schedule--{departure_id}--{arrival_id}"),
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

/// Construct the authoritative creative already selected outside the loader.
fn creative() -> AdCampaignCreative {
    AdCampaignCreative {
        advertiser_name: "Ferry FYI".to_owned(),
        body: "Plan your crossing".to_owned(),
        campaign_id: "schedule-loader".to_owned(),
        headline: "Sail today".to_owned(),
        placement_key: "schedule--5--14".to_owned(),
        target_url: "https://ferry.fyi/about".to_owned(),
    }
}

/// Construct one complete raw terminal record retained by the directory.
fn terminal_input(
    identity: TerminalIdentity<'static>,
    mates: &'static [TerminalIdentity<'static>],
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
        routes: Some(ROUTES),
        terminal_url: None,
        vessel_watch_url: None,
        wait_times: &[],
    }
}

/// Construct one exact available response with no slot noise.
fn available(
    date: &'static str,
    terminal_id: &'static str,
    mate_id: &'static str,
) -> ScheduleResponseProjectionInput<'static> {
    ScheduleResponseProjectionInput {
        schedule: PublicScheduleProjectionInput {
            date,
            key: "fixture-key",
            mate_id,
            slots: &[],
            source_updated_at: OptionalNumber::Number(1_774_999_999.0),
            terminal_id,
            valid_range: None,
        },
        timestamp: 1_775_000_000.0,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fault {
    None,
    MissingSelection,
    TerminalSourceUnavailable,
    TerminalIntegrity,
    WrongDirection,
    GroupUnavailable,
    WrongCurrentDate,
    WrongNextPair,
    ConverterUnavailable,
    ChangedSingle,
    ChangedSingleConverterUnavailable,
    ChangedMultiple,
    ChangedMultipleConverterUnavailable,
    ChangedExplicitSingle,
    ChangedExplicitSingleConverterUnavailable,
    OffCatalog,
    OffCatalogMalformedAvailable,
    OffCatalogGroupUnavailable,
    MalformedAvailable,
    NotFoundRefreshing,
    WarmingNotFound,
}

struct TerminalDirectory {
    fault: Fault,
    trace: Rc<RefCell<Vec<String>>>,
}

impl DirectionalScheduleTerminalRead for TerminalDirectory {
    /// Resolve the fixture's exact canonical pair and retain selection trace order.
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
        // a missing directory result is distinct from a detached returned pair
        if self.fault == Fault::MissingSelection {
            return Ok(None);
        }
        // store races change only the loader directory after canonical admission
        let (terminal, mate) = match self.fault {
            Fault::WrongDirection => (
                terminal_input(MUKILTEO, MUKILTEO_MATES),
                terminal_input(CLINTON, CLINTON_MATES),
            ),
            Fault::ChangedSingle
            | Fault::ChangedSingleConverterUnavailable
            | Fault::OffCatalog
            | Fault::OffCatalogMalformedAvailable
            | Fault::OffCatalogGroupUnavailable => (
                terminal_input(CLINTON, CHANGED_SINGLE_MATES),
                terminal_input(STORE_NEW_MATE, STORE_NEW_MATES),
            ),
            Fault::ChangedMultiple | Fault::ChangedMultipleConverterUnavailable => (
                terminal_input(CLINTON, CHANGED_MULTIPLE_MATES),
                terminal_input(MUKILTEO, MUKILTEO_MATES),
            ),
            Fault::ChangedExplicitSingle | Fault::ChangedExplicitSingleConverterUnavailable => (
                terminal_input(SEATTLE, CHANGED_EXPLICIT_SINGLE_MATES),
                terminal_input(BAINBRIDGE, BAINBRIDGE_MATES),
            ),
            _ => (
                terminal_input(CLINTON, CLINTON_MATES),
                terminal_input(MUKILTEO, MUKILTEO_MATES),
            ),
        };
        Ok(Some(use_values(DirectionalScheduleSelectionView {
            mate: TerminalProjectionSource::Complete(mate),
            terminal: TerminalProjectionSource::Complete(terminal),
        })))
    }
}

struct ScheduleHandle {
    request: (String, String, String),
}

struct WsfHandle;
struct NoticesHandle;
struct FailedDrain;

struct ScheduleGroup {
    current: DirectionalScheduleRead<'static>,
    next: DirectionalScheduleRead<'static>,
}

impl DirectionalScheduleGroupRead for ScheduleGroup {
    /// Borrow the settled statuses and public values without fabricated defaults.
    fn with_values<T>(&self, use_values: impl FnOnce(DirectionalScheduleGroupView<'_>) -> T) -> T {
        use_values(DirectionalScheduleGroupView {
            current: self.current,
            next: self.next,
            notices: HomeNotices {
                announcements: ANNOUNCEMENTS,
                maintenance_enabled: false,
                maintenance_message: "",
            },
            wsf: TodayWsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: Some(false),
            },
        })
    }
}

struct Services {
    fault: Fault,
    starts: Cell<usize>,
    trace: Rc<RefCell<Vec<String>>>,
}

impl Services {
    /// Construct one isolated source adapter with shared trace custody.
    fn new(fault: Fault) -> Self {
        Self {
            fault,
            starts: Cell::new(0),
            trace: Rc::new(RefCell::new(Vec::new())),
        }
    }

    /// Copy the complete trace after one loader attempt.
    fn trace(&self) -> Vec<String> {
        self.trace.borrow().clone()
    }
}

impl DirectionalScheduleSnapshotServices for Services {
    type Terminals = TerminalDirectory;
    type Group = ScheduleGroup;
    type ScheduleRead = ScheduleHandle;
    type WsfRead = WsfHandle;
    type NoticesRead = NoticesHandle;
    type FailedDrain = FailedDrain;

    /// Read the terminal directory once before pair selection.
    fn read_terminals(&self) -> Result<Self::Terminals, DirectionalScheduleSourceUnavailable> {
        self.trace.borrow_mut().push("terminals".to_owned());
        Ok(TerminalDirectory {
            fault: self.fault,
            trace: Rc::clone(&self.trace),
        })
    }

    /// Retain the exact schedule request in its unjoined handler.
    fn start_schedule(&self, request: DirectionalScheduleRequest<'_>) -> Self::ScheduleRead {
        let index = self.starts.replace(self.starts.get() + 1);
        // the first and second handles retain their source invocation identities
        self.trace.borrow_mut().push(format!(
            "start-{}:{}:{}:{}",
            if index == 0 { "current" } else { "next" },
            request.departing_id,
            request.arriving_id,
            request.date
        ));
        ScheduleHandle {
            request: (
                request.departing_id.to_owned(),
                request.arriving_id.to_owned(),
                request.date.to_owned(),
            ),
        }
    }

    /// Start WSF only after both schedule handlers exist.
    fn start_wsf(&self) -> Self::WsfRead {
        self.trace.borrow_mut().push("start-wsf".to_owned());
        WsfHandle
    }

    /// Start notices before any handler may settle.
    fn start_notices(&self) -> Self::NoticesRead {
        self.trace.borrow_mut().push("start-notices".to_owned());
        NoticesHandle
    }

    /// Publish success or the first failure while returning survivor custody.
    fn publish_schedule_group(
        &self,
        pending: DirectionalSchedulePendingReads<
            Self::ScheduleRead,
            Self::WsfRead,
            Self::NoticesRead,
        >,
    ) -> DirectionalScheduleSettlement<Self::Group, Self::FailedDrain> {
        self.trace.borrow_mut().push("publish:4".to_owned());
        // every handler reaches the publication boundary before any failure escapes
        let _custody = (pending.wsf, pending.notices);
        if matches!(
            self.fault,
            Fault::GroupUnavailable | Fault::OffCatalogGroupUnavailable
        ) {
            return DirectionalScheduleSettlement::Failed(FailedDrain);
        }
        // the held response echoes the exact off-catalog request when selected
        let expected_mate = if matches!(
            self.fault,
            Fault::OffCatalog | Fault::OffCatalogMalformedAvailable
        ) {
            "store_new_mate"
        } else {
            "14"
        };
        let mut current = available("2000-02-29", "5", expected_mate);
        let mut next = available("2000-03-01", "5", expected_mate);
        // detached adapter responses remain typed integrity failures
        if self.fault == Fault::WrongCurrentDate {
            current.schedule.date = "2000-02-28";
        }
        if self.fault == Fault::WrongNextPair {
            next.schedule.mate_id = "different";
        }
        assert_eq!(
            pending.current.request,
            (
                "5".to_owned(),
                expected_mate.to_owned(),
                "2000-02-29".to_owned()
            )
        );
        assert_eq!(
            pending.next.request,
            (
                "5".to_owned(),
                expected_mate.to_owned(),
                "2000-03-01".to_owned()
            )
        );
        // status-only responses retain the canonical absence classes without payloads
        if self.fault == Fault::NotFoundRefreshing {
            return DirectionalScheduleSettlement::Complete(ScheduleGroup {
                current: DirectionalScheduleRead::NotFound,
                next: DirectionalScheduleRead::Refreshing,
            });
        }
        if self.fault == Fault::WarmingNotFound {
            return DirectionalScheduleSettlement::Complete(ScheduleGroup {
                current: DirectionalScheduleRead::Warming,
                next: DirectionalScheduleRead::NotFound,
            });
        }
        // malformed available data remains a typed late integrity marker
        if matches!(
            self.fault,
            Fault::MalformedAvailable | Fault::OffCatalogMalformedAvailable
        ) {
            return DirectionalScheduleSettlement::Complete(ScheduleGroup {
                current: DirectionalScheduleRead::Available(Err(
                    DirectionalScheduleMalformedAvailable {
                        field: DirectionalScheduleMalformedField::CrossingHasDriveUp,
                        slot_index: 0,
                        state: DirectionalScheduleMalformedState::Missing,
                    },
                )),
                next: DirectionalScheduleRead::Available(Ok(next)),
            });
        }
        DirectionalScheduleSettlement::Complete(ScheduleGroup {
            current: DirectionalScheduleRead::Available(Ok(current)),
            next: DirectionalScheduleRead::Available(Ok(next)),
        })
    }

    /// Retain the failed group's survivors without synchronously draining them.
    fn retain_failed_schedule_group(&self, _: Self::FailedDrain) {
        self.trace.borrow_mut().push("retain-drain".to_owned());
    }

    /// No fixture timestamp reaches a Date clip edge.
    fn schedule_source_offset_minutes(
        &self,
        _: i64,
    ) -> Result<i32, DirectionalScheduleSourceUnavailable> {
        Ok(0)
    }

    /// Record route-seed projection before source operations start.
    fn html_to_plain_text(
        &self,
        html: &str,
        _: HtmlToPlainTextOptions,
    ) -> Result<String, DirectionalScheduleSourceUnavailable> {
        self.trace.borrow_mut().push("project-terminal".to_owned());
        // converter loss remains a source outage rather than partial projection
        if matches!(
            self.fault,
            Fault::ConverterUnavailable
                | Fault::ChangedSingleConverterUnavailable
                | Fault::ChangedMultipleConverterUnavailable
                | Fault::ChangedExplicitSingleConverterUnavailable
        ) {
            return Err(DirectionalScheduleSourceUnavailable);
        }
        Ok(html.replace("<p>", "").replace("</p>", ""))
    }
}

#[cfg(test)]
#[derive(Default)]
struct CapturingRenderer {
    snapshot: Option<Vec<u8>>,
}

#[cfg(test)]
impl IsolatedRenderer for CapturingRenderer {
    /// Capture the already-validated snapshot from the real render envelope.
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

/// Render one explicit historic request while route projection uses today's day.
#[test]
fn loads_exact_pair_sources_and_distinct_dates_in_order() {
    let plan = schedule_plan("?date=2000-02-29");
    let creative = creative();
    let canonical = plan.ad_placement_binding.as_ref().unwrap();
    let selected_ad = EffectiveAdServingBinding {
        canonical,
        creative: Some(&creative),
        fingerprint: "schedule-fingerprint",
    };
    let services = Services::new(Fault::None);
    let template = PreparedRenderTemplate::prepare("<main>schedule</main>").unwrap();
    let mut renderer = CapturingRenderer::default();
    render_selected_document(
        DocumentLoad::Public(&plan),
        RenderEnvironment {
            origin: RenderOrigin::from_normalized("https://ferry.fyi").unwrap(),
            rendered_at_ms: RENDERED_AT_MILLIS,
            template: &template,
        },
        Some(ExpectedPublicAd {
            placement_key: &canonical.placement_key,
            creative: Some(&creative),
        }),
        "schedule-loader",
        |request| load_directional_schedule_snapshot(request, Some(selected_ad), &services),
        &mut renderer,
    )
    .expect("schedule render");
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "select:clinton:-",
            "project-terminal",
            "project-terminal",
            "start-current:5:14:2000-02-29",
            "start-next:5:14:2000-03-01",
            "start-wsf",
            "start-notices",
            "publish:4",
        ]
    );
    let snapshot = String::from_utf8(renderer.snapshot.unwrap()).unwrap();
    assert!(
        snapshot.contains(r#""normalizedUrl":{"path":"/clinton","query":{"date":"2000-02-29"}}"#)
    );
    assert!(snapshot.contains(r#""date":"2026-03-31","description":"Clinton to Mukilteo""#));
    assert!(snapshot.contains(r#""schedule":{"date":"2000-02-29""#));
    assert!(snapshot.contains(r#""schedule":{"date":"2000-03-01""#));
}

/// Raw invalid or repeated query metadata is scrubbed by canonical URL replay.
#[test]
fn replays_only_normalized_canonical_query_identity() {
    // both raw forms normalize to the same undated canonical load URL
    for raw in ["?date=not-a-date", "?date=2000-02-29&date=2000-03-01"] {
        let plan = schedule_plan(raw);
        let services = Services::new(Fault::GroupUnavailable);
        let result = load_directional_schedule_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: "https://ferry.fyi/clinton",
                rendered_at_ms: RENDERED_AT_MILLIS,
            },
            Some(EffectiveAdServingBinding {
                canonical: plan.ad_placement_binding.as_ref().unwrap(),
                creative: None,
                fingerprint: "normalized",
            }),
            &services,
        );
        assert_eq!(result, Err(SnapshotLoadFailure::Unavailable));
        assert_eq!(
            services.trace(),
            [
                "terminals",
                "select:clinton:-",
                "project-terminal",
                "project-terminal",
                "start-current:5:14:2026-03-31",
                "start-next:5:14:2026-04-01",
                "start-wsf",
                "start-notices",
                "publish:4",
                "retain-drain",
            ]
        );
    }
}

/// Lawful normalized HTTP aliases and ports preserve the selected host profile.
#[test]
fn accepts_supported_effective_origins() {
    // all origins are admitted by the existing RenderOrigin host policy
    for origin in [
        "http://ferry.fyi:4040",
        "https://ferry.fyi:8443",
        "https://dev.ferry.fyi",
        "http://localhost:4040",
        "https://ferry.fyi.",
    ] {
        let plan = schedule_plan("?date=2000-02-29");
        let services = Services::new(Fault::GroupUnavailable);
        let url = format!("{origin}/clinton?date=2000-02-29");
        let result = load_directional_schedule_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: &url,
                rendered_at_ms: RENDERED_AT_MILLIS,
            },
            Some(EffectiveAdServingBinding {
                canonical: plan.ad_placement_binding.as_ref().unwrap(),
                creative: None,
                fingerprint: "origin",
            }),
            &services,
        );
        assert_eq!(result, Err(SnapshotLoadFailure::Unavailable), "{origin}");
        assert_eq!(
            services.trace().first().map(String::as_str),
            Some("terminals")
        );
    }
}

/// Origin, canonical suffix and authoritative ad detachments fail before reads.
#[test]
fn rejects_pre_read_authority_detachments() {
    let plan = schedule_plan("?date=2000-02-29");
    let canonical = plan.ad_placement_binding.as_ref().unwrap();
    // malformed query, path, and origin suffixes must all stop before directory effects
    for url in [
        "https://ferry.fyi/clinton?date=wrong",
        "https://ferry.fyi/mukilteo?date=2000-02-29",
        "https://evilferry.fyi/clinton?date=2000-02-29",
        "https://ferry.fyi.evil/clinton?date=2000-02-29",
    ] {
        let services = Services::new(Fault::None);
        let result = load_directional_schedule_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: url,
                rendered_at_ms: RENDERED_AT_MILLIS,
            },
            Some(EffectiveAdServingBinding {
                canonical,
                creative: None,
                fingerprint: "wrong-url",
            }),
            &services,
        );
        assert_eq!(result, Err(SnapshotLoadFailure::Integrity));
        assert!(services.trace().is_empty());
    }
    let services = Services::new(Fault::None);
    assert_eq!(
        load_directional_schedule_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: "https://ferry.fyi/clinton?date=2000-02-29",
                rendered_at_ms: RENDERED_AT_MILLIS,
            },
            None,
            &services,
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert!(services.trace().is_empty());
}

/// Missing or detached selected pairs stop before grouped source operations.
#[test]
fn rejects_selection_failures_before_source_group() {
    let plan = schedule_plan("?date=2000-02-29");
    // every pair failure occurs after the one authoritative directory read
    for (fault, expected, projection_count) in [
        (Fault::MissingSelection, SnapshotLoadFailure::Unavailable, 0),
        (
            Fault::TerminalSourceUnavailable,
            SnapshotLoadFailure::Unavailable,
            0,
        ),
        (Fault::TerminalIntegrity, SnapshotLoadFailure::Integrity, 0),
        (Fault::WrongDirection, SnapshotLoadFailure::Integrity, 0),
        (
            Fault::ConverterUnavailable,
            SnapshotLoadFailure::Unavailable,
            1,
        ),
    ] {
        let services = Services::new(fault);
        let result = load_directional_schedule_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: "https://ferry.fyi/clinton?date=2000-02-29",
                rendered_at_ms: RENDERED_AT_MILLIS,
            },
            Some(EffectiveAdServingBinding {
                canonical: plan.ad_placement_binding.as_ref().unwrap(),
                creative: None,
                fingerprint: "selection",
            }),
            &services,
        );
        assert_eq!(result, Err(expected));
        assert_eq!(
            services
                .trace()
                .iter()
                .filter(|entry| entry.as_str() == "project-terminal")
                .count(),
            projection_count
        );
        assert!(
            !services
                .trace()
                .iter()
                .any(|entry| entry.starts_with("start-"))
        );
    }
}

/// Loader-store converter loss wins before stale-ad or late-redirect integrity.
#[test]
fn changed_store_first_converter_failure_wins_before_late_checks() {
    // stale-ad and both cardinality races stop on the first mate projection
    for (path, departure, arrival, fault) in [
        (
            "/clinton",
            "5",
            "14",
            Fault::ChangedSingleConverterUnavailable,
        ),
        (
            "/clinton",
            "5",
            "14",
            Fault::ChangedMultipleConverterUnavailable,
        ),
        (
            "/seattle/bainbridge",
            "7",
            "3",
            Fault::ChangedExplicitSingleConverterUnavailable,
        ),
    ] {
        let plan = schedule_plan_for(path, "?date=2000-02-29", departure, arrival);
        let services = Services::new(fault);
        let url = format!("https://ferry.fyi{path}?date=2000-02-29");
        let result = load_directional_schedule_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: &url,
                rendered_at_ms: RENDERED_AT_MILLIS,
            },
            Some(EffectiveAdServingBinding {
                canonical: plan.ad_placement_binding.as_ref().unwrap(),
                creative: None,
                fingerprint: "store-race-converter",
            }),
            &services,
        );
        assert_eq!(result, Err(SnapshotLoadFailure::Unavailable));
        let selection = format!(
            "select:{}:{}",
            plan.matched.params.terminal_slug.as_deref().unwrap(),
            plan.matched.params.mate_slug.as_deref().unwrap_or("-")
        );
        assert_eq!(
            services.trace(),
            ["terminals", selection.as_str(), "project-terminal"]
        );
        assert_eq!(services.starts.get(), 0);
    }
}

/// Store races project mate then terminal before stale-ad or redirect rejection.
#[test]
fn changed_store_projects_both_before_integrity_without_secondary_ports() {
    // a changed mate is stale ad while both cardinality transitions redirect late
    for (path, departure, arrival, fault) in [
        ("/clinton", "5", "14", Fault::ChangedSingle),
        ("/clinton", "5", "14", Fault::ChangedMultiple),
        (
            "/seattle/bainbridge",
            "7",
            "3",
            Fault::ChangedExplicitSingle,
        ),
    ] {
        let plan = schedule_plan_for(path, "?date=2000-02-29", departure, arrival);
        let services = Services::new(fault);
        let url = format!("https://ferry.fyi{path}?date=2000-02-29");
        let result = load_directional_schedule_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: &url,
                rendered_at_ms: RENDERED_AT_MILLIS,
            },
            Some(EffectiveAdServingBinding {
                canonical: plan.ad_placement_binding.as_ref().unwrap(),
                creative: None,
                fingerprint: "store-race-integrity",
            }),
            &services,
        );
        assert_eq!(result, Err(SnapshotLoadFailure::Integrity));
        let selection = format!(
            "select:{}:{}",
            plan.matched.params.terminal_slug.as_deref().unwrap(),
            plan.matched.params.mate_slug.as_deref().unwrap_or("-")
        );
        assert_eq!(
            services.trace(),
            [
                "terminals",
                selection.as_str(),
                "project-terminal",
                "project-terminal",
            ]
        );
        assert_eq!(services.starts.get(), 0);
    }
}

/// An off-catalog held mate reaches every schedule effect before final SEO fails.
#[test]
fn off_catalog_implicit_mate_fails_only_after_complete_schedule_effects() {
    let plan = schedule_plan_for("/clinton", "?date=2000-02-29", "5", "store_new_mate");
    let services = Services::new(Fault::OffCatalog);
    let result = load_directional_schedule_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(&plan),
            canonical_url: "https://ferry.fyi/clinton?date=2000-02-29",
            rendered_at_ms: RENDERED_AT_MILLIS,
        },
        Some(EffectiveAdServingBinding {
            canonical: plan.ad_placement_binding.as_ref().unwrap(),
            creative: None,
            fingerprint: "off-catalog-final-seo",
        }),
        &services,
    );
    assert_eq!(result, Err(SnapshotLoadFailure::Unavailable));
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "select:clinton:-",
            "project-terminal",
            "project-terminal",
            "start-current:5:store_new_mate:2000-02-29",
            "start-next:5:store_new_mate:2000-03-01",
            "start-wsf",
            "start-notices",
            "publish:4",
        ]
    );
}

/// A valid-route malformed available schedule fails only after every grouped source settles.
#[test]
fn malformed_available_schedule_is_late_integrity() {
    let plan = schedule_plan("?date=2000-02-29");
    let services = Services::new(Fault::MalformedAvailable);
    let result = load_directional_schedule_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(&plan),
            canonical_url: "https://ferry.fyi/clinton?date=2000-02-29",
            rendered_at_ms: RENDERED_AT_MILLIS,
        },
        Some(EffectiveAdServingBinding {
            canonical: plan.ad_placement_binding.as_ref().unwrap(),
            creative: None,
            fingerprint: "malformed-available",
        }),
        &services,
    );
    assert_eq!(result, Err(SnapshotLoadFailure::Integrity));
    assert_eq!(
        &services.trace()[4..],
        [
            "start-current:5:14:2000-02-29",
            "start-next:5:14:2000-03-01",
            "start-wsf",
            "start-notices",
            "publish:4",
        ]
    );
}

/// Final SEO absence wins over an already settled malformed available schedule.
#[test]
fn off_catalog_final_seo_wins_over_malformed_available_schedule() {
    let plan = schedule_plan_for("/clinton", "?date=2000-02-29", "5", "store_new_mate");
    let services = Services::new(Fault::OffCatalogMalformedAvailable);
    let result = load_directional_schedule_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(&plan),
            canonical_url: "https://ferry.fyi/clinton?date=2000-02-29",
            rendered_at_ms: RENDERED_AT_MILLIS,
        },
        Some(EffectiveAdServingBinding {
            canonical: plan.ad_placement_binding.as_ref().unwrap(),
            creative: None,
            fingerprint: "off-catalog-malformed-available",
        }),
        &services,
    );
    assert_eq!(result, Err(SnapshotLoadFailure::Unavailable));
    assert_eq!(
        services.trace().last().map(String::as_str),
        Some("publish:4")
    );
}

/// An earlier group failure keeps survivor custody and wins before final SEO.
#[test]
fn off_catalog_schedule_group_failure_short_circuits_final_seo() {
    let plan = schedule_plan_for("/clinton", "?date=2000-02-29", "5", "store_new_mate");
    let services = Services::new(Fault::OffCatalogGroupUnavailable);
    let result = load_directional_schedule_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(&plan),
            canonical_url: "https://ferry.fyi/clinton?date=2000-02-29",
            rendered_at_ms: RENDERED_AT_MILLIS,
        },
        Some(EffectiveAdServingBinding {
            canonical: plan.ad_placement_binding.as_ref().unwrap(),
            creative: None,
            fingerprint: "off-catalog-source-failure",
        }),
        &services,
    );
    assert_eq!(result, Err(SnapshotLoadFailure::Unavailable));
    assert_eq!(
        &services.trace()[4..],
        [
            "start-current:5:store_new_mate:2000-02-29",
            "start-next:5:store_new_mate:2000-03-01",
            "start-wsf",
            "start-notices",
            "publish:4",
            "retain-drain",
        ]
    );
}

/// Every handler starts before failure publication and drain custody transfer.
#[test]
fn retains_all_handler_custody_on_first_published_failure() {
    let plan = schedule_plan("?date=2000-02-29");
    let services = Services::new(Fault::GroupUnavailable);
    let result = load_directional_schedule_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(&plan),
            canonical_url: "https://ferry.fyi/clinton?date=2000-02-29",
            rendered_at_ms: RENDERED_AT_MILLIS,
        },
        Some(EffectiveAdServingBinding {
            canonical: plan.ad_placement_binding.as_ref().unwrap(),
            creative: None,
            fingerprint: "group-failure",
        }),
        &services,
    );
    assert_eq!(result, Err(SnapshotLoadFailure::Unavailable));
    assert_eq!(
        &services.trace()[4..],
        [
            "start-current:5:14:2000-02-29",
            "start-next:5:14:2000-03-01",
            "start-wsf",
            "start-notices",
            "publish:4",
            "retain-drain",
        ]
    );
}

/// Available rows must echo both exact requests rather than merely parse.
#[test]
fn rejects_detached_available_response_identity() {
    let plan = schedule_plan("?date=2000-02-29");
    // wrong date and wrong pair are independently detected after group success
    for fault in [Fault::WrongCurrentDate, Fault::WrongNextPair] {
        let services = Services::new(fault);
        let result = load_directional_schedule_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: "https://ferry.fyi/clinton?date=2000-02-29",
                rendered_at_ms: RENDERED_AT_MILLIS,
            },
            Some(EffectiveAdServingBinding {
                canonical: plan.ad_placement_binding.as_ref().unwrap(),
                creative: None,
                fingerprint: "response",
            }),
            &services,
        );
        assert_eq!(result, Err(SnapshotLoadFailure::Integrity));
        assert_eq!(
            services.trace().last().map(String::as_str),
            Some("publish:4")
        );
    }
}

/// Every reviewed schedule status reaches composition without a fake payload.
#[test]
fn preserves_all_typed_schedule_statuses() {
    let plan = schedule_plan("?date=2000-02-29");
    // the two groups cover available separately plus all three absence statuses
    for fault in [Fault::NotFoundRefreshing, Fault::WarmingNotFound] {
        let services = Services::new(fault);
        let result = load_directional_schedule_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: "https://ferry.fyi/clinton?date=2000-02-29",
                rendered_at_ms: RENDERED_AT_MILLIS,
            },
            Some(EffectiveAdServingBinding {
                canonical: plan.ad_placement_binding.as_ref().unwrap(),
                creative: None,
                fingerprint: "statuses",
            }),
            &services,
        );
        assert!(result.is_ok(), "{fault:?}");
        assert_eq!(
            services.trace().last().map(String::as_str),
            Some("publish:4")
        );
    }
}

const MATE_DEFERRED_INFO: &[TerminalInfoEntry<'static>] = &[TerminalInfoEntry {
    key: TerminalInfoKey::Ada,
    value: GuardedString::String("mate-info"),
}];
const TERMINAL_DEFERRED_INFO: &[TerminalInfoEntry<'static>] = &[TerminalInfoEntry {
    key: TerminalInfoKey::Ada,
    value: GuardedString::String("terminal-info"),
}];
const MATE_DEFERRED_WAITS: &[TerminalWaitTimeInput<'static>] = &[TerminalWaitTimeInput {
    description: GuardedString::String("mate-wait"),
    time: 1.0,
    title: GuardedString::Missing,
}];
const TERMINAL_DEFERRED_WAITS: &[TerminalWaitTimeInput<'static>] = &[TerminalWaitTimeInput {
    description: GuardedString::String("terminal-wait"),
    time: 1.0,
    title: GuardedString::Missing,
}];

#[derive(Clone, Copy)]
struct DeferredPrecedenceCase {
    converter_failure: Option<&'static str>,
    expected_failure: &'static str,
    name: &'static str,
    source_failure: Option<&'static str>,
}

struct DeferredTerminalDirectory;

impl DirectionalScheduleTerminalRead for DeferredTerminalDirectory {
    /// Borrow a complete mate and one terminal whose public shape remains deferred.
    fn with_selected<T>(
        &self,
        request: DirectionalScheduleSelectionRequest<'_>,
        use_values: impl FnOnce(DirectionalScheduleSelectionView<'_>) -> T,
    ) -> Result<Option<T>, DirectionalScheduleTerminalReadFailure> {
        assert_eq!(request.terminal_slug, "clinton");
        assert_eq!(request.mate_slug, None);
        let mut mate = terminal_input(MUKILTEO, MUKILTEO_MATES);
        mate.info = MATE_DEFERRED_INFO;
        mate.wait_times = MATE_DEFERRED_WAITS;
        let terminal =
            TerminalProjectionSource::DeferredIntegrity(DeferredTerminalProjectionInput {
                camera_ids: &[],
                identity: CLINTON,
                info: TERMINAL_DEFERRED_INFO,
                mates: Some(CLINTON_MATES),
                routes: Some(ROUTES),
                wait_times: TERMINAL_DEFERRED_WAITS,
            });
        Ok(Some(use_values(DirectionalScheduleSelectionView {
            mate: TerminalProjectionSource::Complete(mate),
            terminal,
        })))
    }
}

struct DeferredPrecedenceServices {
    case: DeferredPrecedenceCase,
    retained_failure: Cell<Option<&'static str>>,
    schedule_index: Cell<usize>,
    trace: RefCell<Vec<String>>,
}

/// Retain the exact failing source through the loader's failed-handler custody callback.
struct DeferredFailedDrain(&'static str);

impl DeferredPrecedenceServices {
    /// Construct one exact trace with canonical admission already settled.
    fn new(case: DeferredPrecedenceCase) -> Self {
        Self {
            case,
            retained_failure: Cell::new(None),
            schedule_index: Cell::new(0),
            trace: RefCell::new(vec!["canonical-directory".to_owned()]),
        }
    }

    /// Copy the complete exact precedence trace after one attempt.
    fn trace(&self) -> Vec<String> {
        self.trace.borrow().clone()
    }

    /// Return the exact first failed source retained from the joined handler group.
    fn retained_failure(&self) -> Option<&'static str> {
        self.retained_failure.get()
    }
}

impl DirectionalScheduleSnapshotServices for DeferredPrecedenceServices {
    type Terminals = DeferredTerminalDirectory;
    type Group = ScheduleGroup;
    type ScheduleRead = ScheduleHandle;
    type WsfRead = WsfHandle;
    type NoticesRead = NoticesHandle;
    type FailedDrain = DeferredFailedDrain;

    /// Observe the actual loader's second terminal-directory read.
    fn read_terminals(&self) -> Result<Self::Terminals, DirectionalScheduleSourceUnavailable> {
        self.trace
            .borrow_mut()
            .push("snapshot-directory".to_owned());
        Ok(DeferredTerminalDirectory)
    }

    /// Start both schedule handlers before any selected failure settles.
    fn start_schedule(&self, request: DirectionalScheduleRequest<'_>) -> Self::ScheduleRead {
        let index = self.schedule_index.replace(self.schedule_index.get() + 1);
        let name = if index == 0 {
            "schedule-current"
        } else {
            "schedule-next"
        };
        self.trace.borrow_mut().push(name.to_owned());
        ScheduleHandle {
            request: (
                request.departing_id.to_owned(),
                request.arriving_id.to_owned(),
                request.date.to_owned(),
            ),
        }
    }

    /// Start WSF after both schedule handlers exist.
    fn start_wsf(&self) -> Self::WsfRead {
        self.trace.borrow_mut().push("wsf".to_owned());
        WsfHandle
    }

    /// Start notices before the joined source failure may settle.
    fn start_notices(&self) -> Self::NoticesRead {
        self.trace.borrow_mut().push("notices".to_owned());
        NoticesHandle
    }

    /// Settle either the injected source failure or two public absence statuses.
    fn publish_schedule_group(
        &self,
        pending: DirectionalSchedulePendingReads<
            Self::ScheduleRead,
            Self::WsfRead,
            Self::NoticesRead,
        >,
    ) -> DirectionalScheduleSettlement<Self::Group, Self::FailedDrain> {
        let _custody = pending;
        // every injected downstream failure settles only after all four starts.
        if let Some(source) = self.case.source_failure {
            return DirectionalScheduleSettlement::Failed(DeferredFailedDrain(source));
        }
        DirectionalScheduleSettlement::Complete(ScheduleGroup {
            current: DirectionalScheduleRead::NotFound,
            next: DirectionalScheduleRead::NotFound,
        })
    }

    /// Retain failed handler custody without adding a source invocation.
    fn retain_failed_schedule_group(&self, drain: Self::FailedDrain) {
        self.retained_failure.set(Some(drain.0));
    }

    /// No deferred fixture timestamp reaches a source timezone edge.
    fn schedule_source_offset_minutes(
        &self,
        _: i64,
    ) -> Result<i32, DirectionalScheduleSourceUnavailable> {
        Ok(0)
    }

    /// Record exact mate-first conversion and inject only the selected failure.
    fn html_to_plain_text(
        &self,
        html: &str,
        _: HtmlToPlainTextOptions,
    ) -> Result<String, DirectionalScheduleSourceUnavailable> {
        self.trace.borrow_mut().push(format!("convert:{html}"));
        // converter failure prevents terminal completion and every later source start.
        if self.case.converter_failure == Some(html) {
            return Err(DirectionalScheduleSourceUnavailable);
        }
        Ok(html.to_owned())
    }
}

/// Malformed terminal shape retains all seven exact actual TypeScript precedence traces.
#[test]
fn defers_malformed_terminal_integrity_until_after_actual_precedence() {
    let cases = [
        DeferredPrecedenceCase {
            name: "coordinate-final",
            expected_failure: "final-integrity",
            converter_failure: None,
            source_failure: None,
        },
        DeferredPrecedenceCase {
            name: "static-final",
            expected_failure: "final-integrity",
            converter_failure: None,
            source_failure: None,
        },
        DeferredPrecedenceCase {
            name: "camera-final",
            expected_failure: "final-integrity",
            converter_failure: None,
            source_failure: None,
        },
        DeferredPrecedenceCase {
            name: "coordinate-mate-converter",
            expected_failure: "route",
            converter_failure: Some("mate-info"),
            source_failure: None,
        },
        DeferredPrecedenceCase {
            name: "camera-terminal-converter",
            expected_failure: "route",
            converter_failure: Some("terminal-info"),
            source_failure: None,
        },
        DeferredPrecedenceCase {
            name: "static-notices-failure",
            expected_failure: "notices",
            converter_failure: None,
            source_failure: Some("notices"),
        },
        DeferredPrecedenceCase {
            name: "camera-schedule-failure",
            expected_failure: "schedule",
            converter_failure: None,
            source_failure: Some("schedule"),
        },
    ];
    let plan = schedule_plan("?date=2000-02-29");
    // preserve actual oracle case order for exact protocol comparison.
    for case in cases {
        let services = DeferredPrecedenceServices::new(case);
        let result = load_directional_schedule_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: "https://ferry.fyi/clinton?date=2000-02-29",
                rendered_at_ms: RENDERED_AT_MILLIS,
            },
            Some(EffectiveAdServingBinding {
                canonical: plan.ad_placement_binding.as_ref().unwrap(),
                creative: None,
                fingerprint: "deferred-terminal",
            }),
            &services,
        );
        let (expected, observed_failure) = match &result {
            Err(SnapshotLoadFailure::Integrity) => {
                (SnapshotLoadFailure::Integrity, "final-integrity")
            }
            Err(SnapshotLoadFailure::Unavailable) => (
                SnapshotLoadFailure::Unavailable,
                services.retained_failure().unwrap_or("route"),
            ),
            Ok(_) => panic!("malformed route source must not publish"),
        };
        assert_eq!(observed_failure, case.expected_failure);
        assert_eq!(result, Err(expected));
        println!(
            "DEFERRED_TERMINAL_CASE {}\t{}\t{}",
            case.name,
            observed_failure,
            services.trace().join(",")
        );
    }
}

/// Calendar planning matches Pacific DST transitions and Gregorian extremes.
#[test]
fn plans_exact_route_and_request_dates() {
    let cases = [
        (1_772_963_999_999, None, "2026-03-07", "2026-03-08"),
        (1_772_964_000_000, None, "2026-03-08", "2026-03-09"),
        (1_793_523_599_999, None, "2026-10-31", "2026-11-01"),
        (1_793_523_600_000, None, "2026-10-31", "2026-11-01"),
        (
            1_780_315_200_000,
            Some("0000-02-29"),
            "0000-02-29",
            "0000-03-01",
        ),
        (
            1_780_315_200_000,
            Some("9999-12-31"),
            "9999-12-31",
            "10000-01-01",
        ),
    ];
    // every explicit case also retains an independent current Pacific route date
    for (clock, explicit, current, next) in cases {
        let dates = plan_directional_schedule_dates(clock, explicit).unwrap();
        assert_eq!(dates.current, current);
        assert_eq!(dates.next, next);
        // an explicit request date must never replace the route projection date
        if explicit.is_some() {
            assert_eq!(dates.route, "2026-06-01");
        }
    }
}

/// Emit calendar cases for the actual TypeScript and Luxon differential.
fn main() {
    let stdin = io::stdin();
    // preserve checker case order exactly
    for line in stdin.lock().lines() {
        let name = line.expect("case line");
        let (clock, explicit) = match name.as_str() {
            "spring-before" => (1_772_963_999_999, None),
            "spring-after" => (1_772_964_000_000, None),
            "fall-before" => (1_793_523_599_999, None),
            "fall-after" => (1_793_523_600_000, None),
            "year-zero" => (1_780_315_200_000, Some("0000-02-29")),
            "year-max" => (1_780_315_200_000, Some("9999-12-31")),
            _ => panic!("unknown calendar case"),
        };
        let dates = plan_directional_schedule_dates(clock, explicit).unwrap();
        println!("{}|{}|{}", dates.route, dates.current, dates.next);
    }
}
