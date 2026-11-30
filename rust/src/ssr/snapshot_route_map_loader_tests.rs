//! Exercise the complete typed terminal-map and mate-map loader without live effects.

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
mod snapshot_route_map_document;
mod snapshot_route_map_loader;
mod snapshot_route_map_vessels;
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
use snapshot_directional_schedule_loader::{
    DirectionalScheduleRequest, DirectionalScheduleSelectionRequest,
    DirectionalScheduleSelectionView, DirectionalScheduleTerminalRead,
    DirectionalScheduleTerminalReadFailure,
};
use snapshot_home::{HomeAnnouncement, HomeNotices};
use snapshot_route_map_loader::*;
use snapshot_route_map_vessels::{
    RouteMapPoint, RouteMapVesselDirectoryEntry, RouteMapVesselInput, project_route_map_vessels,
};
use snapshot_terminal_projection::{
    DeferredTerminalProjectionInput, GuardedString, HtmlToPlainTextOptions, TerminalIdentity,
    TerminalInfoEntry, TerminalInfoKey, TerminalLocationInput, TerminalProjectionInput,
    TerminalProjectionSource, TerminalRouteEntry, TerminalRouteInput,
};
use std::{
    cell::{Cell, RefCell},
    convert::Infallible,
    io::{self, BufRead},
    rc::Rc,
};
#[cfg(test)]
use supervisor::{RenderReply, SupervisorError};

const RENDERED_AT_MILLIS: u64 = 1_775_000_000_000;
const CURRENT_DATE: &str = "2026-03-31";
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
    abbreviation: "BBI",
    id: "3",
    name: "Bainbridge Island",
};
const BREMERTON: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "BRE",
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
    body: "Map notice",
    id: "map-notice",
    title: "Locations",
}];

/// Construct one normalized map plan while preserving raw-query normalization behavior.
fn map_plan(path: &str, raw_search: &str) -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search,
        },
        Some(StaticTerminalResolver),
    )
    .expect("map route");
    PublicDocumentPlan {
        ad_placement_binding: None,
        host: HostProfile::FerryFyi,
        matched,
    }
}

/// Construct one complete terminal record for projection by the production helper.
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

const VALUE_IDS: &[&str] = &["v1"];
const EMPTY_IDS: &[&str] = &[];

/// Construct one lightweight available schedule header with selected assignments.
fn available<'a>(
    date: &'a str,
    terminal_id: &'a str,
    mate_id: &'a str,
    assigned_vessel_ids: &'a [&'a str],
) -> RouteMapScheduleHeader<'a> {
    RouteMapScheduleHeader {
        assigned_vessel_ids,
        date,
        mate_id,
        terminal_id,
    }
}

/// Construct one privacy-reduced vessel directory record.
fn vessel_entry(key: &'static str, id: &'static str) -> RouteMapVesselDirectoryEntry<'static> {
    RouteMapVesselDirectoryEntry {
        directory_key: key,
        vessel: RouteMapVesselInput {
            abbreviation: "TOK",
            heading: Some(0.0),
            id,
            in_maintenance: false,
            in_service: true,
            is_at_dock: Some(false),
            location: Some(RouteMapPoint {
                latitude: 47.602,
                longitude: -122.338,
            }),
            name: "M/V Tokitae",
            speed: 12.5,
        },
    }
}

static DIRECTORY: std::sync::LazyLock<[RouteMapVesselDirectoryEntry<'static>; 1]> =
    std::sync::LazyLock::new(|| [vessel_entry("private-key", "v1")]);
static DUPLICATE_DIRECTORY: std::sync::LazyLock<[RouteMapVesselDirectoryEntry<'static>; 2]> =
    std::sync::LazyLock::new(|| [vessel_entry("same", "v1"), vessel_entry("same", "v1")]);
static INVALID_VESSEL_DIRECTORY: std::sync::LazyLock<[RouteMapVesselDirectoryEntry<'static>; 1]> =
    std::sync::LazyLock::new(|| {
        let mut entry = vessel_entry("selected", "v1");
        entry.vessel.speed = f64::NAN;
        [entry]
    });

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fault {
    None,
    MissingSelection,
    TerminalDirectoryUnavailable,
    TerminalDirectoryInvalid,
    WrongDirection,
    ImplicitRedirect,
    ExplicitRedirect,
    ImplicitRedirectConverterUnavailable,
    ExplicitRedirectConverterUnavailable,
    OffCatalogMate,
    OffCatalogDuplicateDirectoryKey,
    MalformedTerminal,
    DeferredTerminal,
    DeferredTerminalNoticesUnavailable,
    ConverterUnavailable,
    ScheduleUnavailable,
    WrongDate,
    WrongPair,
    EmptyIds,
    NotFound,
    Refreshing,
    Warming,
    DirectoryUnavailable,
    DuplicateDirectoryKey,
    InvalidVesselShape,
    InvalidVesselShapeNoticesUnavailable,
    NoticesUnavailable,
}

struct TerminalDirectory {
    fault: Fault,
    trace: Rc<RefCell<Vec<String>>>,
}

impl DirectionalScheduleTerminalRead for TerminalDirectory {
    /// Select the exact fixture pair or return one explicitly detached directory result.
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
        // unavailable directory custody remains distinct from a missing key
        if self.fault == Fault::TerminalDirectoryUnavailable {
            return Err(DirectionalScheduleTerminalReadFailure::SourceUnavailable);
        }
        // malformed live source state is an integrity failure, not absence
        if self.fault == Fault::TerminalDirectoryInvalid {
            return Err(DirectionalScheduleTerminalReadFailure::Integrity);
        }
        // missing selection aborts before projection and cached reads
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
                    Fault::OffCatalogMate | Fault::OffCatalogDuplicateDirectoryKey
                ) =>
            {
                DirectionalScheduleSelectionView {
                    mate: complete(terminal_input(
                        STORE_NEW_MATE,
                        STORE_NEW_MATE_MATES,
                        CLINTON_ROUTES,
                    )),
                    terminal: complete(terminal_input(
                        CLINTON,
                        CLINTON_OFF_CATALOG_MATES,
                        CLINTON_ROUTES,
                    )),
                }
            }
            ("clinton", None) => DirectionalScheduleSelectionView {
                mate: complete(terminal_input(MUKILTEO, MUKILTEO_MATES, CLINTON_ROUTES)),
                terminal: complete(terminal_input(CLINTON, CLINTON_MATES, CLINTON_ROUTES)),
            },
            ("seattle", Some("bainbridge")) if self.fault == Fault::WrongDirection => {
                DirectionalScheduleSelectionView {
                    mate: complete(terminal_input(BREMERTON, BAINBRIDGE_MATES, SEATTLE_ROUTES)),
                    terminal: complete(terminal_input(SEATTLE, SEATTLE_MATES, SEATTLE_ROUTES)),
                }
            }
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
    directory_calls: Cell<usize>,
    trace: Rc<RefCell<Vec<String>>>,
}

struct NoticesOwner;

impl snapshot_notice_reads::SnapshotNoticesRead for NoticesOwner {
    /// Borrow the owned notice projection only for final map document assembly.
    fn with_notices<T>(&self, use_notices: impl FnOnce(HomeNotices<'_>) -> T) -> T {
        use_notices(HomeNotices {
            announcements: ANNOUNCEMENTS,
            maintenance_enabled: false,
            maintenance_message: "",
        })
    }
}

struct VesselDirectory {
    entries: &'static [RouteMapVesselDirectoryEntry<'static>],
}

impl RouteMapVesselDirectoryRead for VesselDirectory {
    /// Project fixture values through the same typed callback used by live directories.
    fn with_projected_vessels<T>(
        &self,
        schedule: snapshot_route_map_vessels::RouteMapSchedule<'_>,
        observed_at_millis: i64,
        use_source: impl FnOnce(
            Result<
                snapshot_route_map_vessels::ProjectedRouteMapVesselsSource<'_>,
                RouteMapVesselProjectionInvalid,
            >,
        ) -> T,
    ) -> T {
        let projected = project_route_map_vessels(schedule, observed_at_millis, || {
            Ok::<_, Infallible>(self.entries)
        })
        .map_err(|error| match error {
            snapshot_route_map_vessels::RouteMapVesselsError::InvalidVesselNumber { .. } => {
                RouteMapVesselProjectionInvalid::PublicShape
            }
            snapshot_route_map_vessels::RouteMapVesselsError::Directory(source) => match source {},
            snapshot_route_map_vessels::RouteMapVesselsError::DuplicateDirectoryKey { .. }
            | snapshot_route_map_vessels::RouteMapVesselsError::InvalidObservedAt => {
                RouteMapVesselProjectionInvalid::DirectoryStructure
            }
        });
        use_source(projected)
    }
}

impl Services {
    /// Construct one isolated held-source adapter with a shared effect trace.
    fn new(fault: Fault) -> Self {
        Self {
            fault,
            directory_calls: Cell::new(0),
            trace: Rc::new(RefCell::new(Vec::new())),
        }
    }

    /// Copy the complete effect trace after one loader attempt.
    fn trace(&self) -> Vec<String> {
        self.trace.borrow().clone()
    }
}

impl RouteMapSnapshotServices for Services {
    type Terminals = TerminalDirectory;
    type VesselDirectory = VesselDirectory;
    type Notices = NoticesOwner;

    /// Read the held terminal directory once before route selection.
    fn read_terminals(&self) -> Result<Self::Terminals, RouteMapSourceUnavailable> {
        self.trace.borrow_mut().push("terminals".to_owned());
        Ok(TerminalDirectory {
            fault: self.fault,
            trace: Rc::clone(&self.trace),
        })
    }

    /// Read exactly one cached schedule and preserve its requested pair and service day.
    fn with_cached_schedule<T>(
        &self,
        request: DirectionalScheduleRequest<'_>,
        use_read: impl FnOnce(Result<RouteMapScheduleRead<'_>, RouteMapSourceUnavailable>) -> T,
    ) -> T {
        self.trace.borrow_mut().push(format!(
            "schedule:{}:{}:{}",
            request.departing_id, request.arriving_id, request.date
        ));
        // an unavailable cache adapter does not fabricate a schedule status
        if self.fault == Fault::ScheduleUnavailable {
            return use_read(Err(RouteMapSourceUnavailable));
        }
        let (departing_id, arriving_id) = match (request.departing_id, request.arriving_id) {
            ("5", "14") => ("5", "14"),
            ("5", "store_new_mate") => ("5", "store_new_mate"),
            ("7", "3") => ("7", "3"),
            _ => panic!("unexpected map pair"),
        };
        let result = match self.fault {
            Fault::WrongDate => RouteMapScheduleRead::Available(available(
                "2026-04-01",
                departing_id,
                arriving_id,
                VALUE_IDS,
            )),
            Fault::WrongPair => RouteMapScheduleRead::Available(available(
                CURRENT_DATE,
                departing_id,
                "different",
                VALUE_IDS,
            )),
            Fault::EmptyIds => RouteMapScheduleRead::Available(available(
                CURRENT_DATE,
                departing_id,
                arriving_id,
                EMPTY_IDS,
            )),
            Fault::NotFound => RouteMapScheduleRead::NotFound,
            Fault::Refreshing => RouteMapScheduleRead::Refreshing,
            Fault::Warming => RouteMapScheduleRead::Warming,
            _ => RouteMapScheduleRead::Available(available(
                CURRENT_DATE,
                departing_id,
                arriving_id,
                VALUE_IDS,
            )),
        };
        use_read(Ok(result))
    }

    /// Borrow the held vessel directory once only when a truthy assignment authorizes it.
    fn read_vessel_directory(&self) -> Result<Self::VesselDirectory, RouteMapSourceUnavailable> {
        self.directory_calls.set(self.directory_calls.get() + 1);
        self.trace.borrow_mut().push("directory".to_owned());
        // adapter loss prevents the later notice read
        if self.fault == Fault::DirectoryUnavailable {
            return Err(RouteMapSourceUnavailable);
        }
        // malformed directory fixtures remain detached from the service handle
        let entries: &'static [RouteMapVesselDirectoryEntry<'static>] = match self.fault {
            Fault::DuplicateDirectoryKey | Fault::OffCatalogDuplicateDirectoryKey => {
                &DUPLICATE_DIRECTORY[..]
            }
            Fault::InvalidVesselShape | Fault::InvalidVesselShapeNoticesUnavailable => {
                &INVALID_VESSEL_DIRECTORY[..]
            }
            _ => &DIRECTORY[..],
        };
        Ok(VesselDirectory { entries })
    }

    /// Read notices only after schedule settlement and any conditional directory read.
    fn read_notices(&self) -> Result<Self::Notices, RouteMapSourceUnavailable> {
        self.trace.borrow_mut().push("notices".to_owned());
        // notice adapter loss remains a typed unavailable result
        if matches!(
            self.fault,
            Fault::NoticesUnavailable
                | Fault::InvalidVesselShapeNoticesUnavailable
                | Fault::DeferredTerminalNoticesUnavailable
        ) {
            return Err(RouteMapSourceUnavailable);
        }
        Ok(NoticesOwner)
    }

    /// Convert only reviewed terminal fields and expose converter loss as unavailability.
    fn html_to_plain_text(
        &self,
        html: &str,
        _: HtmlToPlainTextOptions,
    ) -> Result<String, RouteMapSourceUnavailable> {
        self.trace.borrow_mut().push("project-terminal".to_owned());
        // converter failure aborts before the cached schedule read
        if self.fault == Fault::ConverterUnavailable {
            return Err(RouteMapSourceUnavailable);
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
            return Err(RouteMapSourceUnavailable);
        }
        Ok(html.replace("<p>", "").replace("</p>", ""))
    }
}

/// Load one direct map request so failure tests can observe exact effect boundaries.
fn load(
    plan: &PublicDocumentPlan,
    canonical_url: &str,
    services: &Services,
) -> Result<document_render::LoadedPublicSnapshot, SnapshotLoadFailure> {
    load_route_map_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(plan),
            canonical_url,
            rendered_at_ms: RENDERED_AT_MILLIS,
        },
        services,
    )
}

/// Both map route families use one exact current-day cache read before directory and notices.
#[test]
fn loads_exact_terminal_and_explicit_mate_pairs_in_order() {
    // both route shapes share the same source ordering and fixed-day contract
    for (path, canonical, expected_select, expected_schedule) in [
        (
            "/clinton/map",
            "https://ferry.fyi/clinton/map",
            "select:clinton:-",
            "schedule:5:14:2026-03-31",
        ),
        (
            "/seattle/bainbridge/map",
            "https://ferry.fyi/seattle/bainbridge/map",
            "select:seattle:bainbridge",
            "schedule:7:3:2026-03-31",
        ),
    ] {
        let plan = map_plan(path, "?date=1999-01-01");
        assert!(plan.matched.query.query_key().0.is_empty());
        let services = Services::new(Fault::None);
        load(&plan, canonical, &services).expect("validated map snapshot");
        assert_eq!(services.directory_calls.get(), 1);
        assert_eq!(
            services.trace(),
            [
                "terminals",
                expected_select,
                "project-terminal",
                "project-terminal",
                expected_schedule,
                "directory",
                "notices",
            ]
        );
    }
}

/// Every non-value schedule outcome skips the directory while still reading notices.
#[test]
fn skips_directory_for_empty_and_unavailable_schedule_outcomes() {
    // each accepted status reaches notices with no directory sampling
    for fault in [
        Fault::EmptyIds,
        Fault::NotFound,
        Fault::Refreshing,
        Fault::Warming,
    ] {
        let plan = map_plan("/clinton/map", "");
        let services = Services::new(fault);
        load(&plan, "https://ferry.fyi/clinton/map", &services).expect("status map");
        assert_eq!(services.directory_calls.get(), 0);
        assert_eq!(services.trace().last().map(String::as_str), Some("notices"));
        assert!(!services.trace().iter().any(|entry| entry == "directory"));
    }
}

/// Detached selection, conversion and cache failures abort all later source effects.
#[test]
fn aborts_later_effects_after_early_failures() {
    let cases = [
        (
            Fault::MissingSelection,
            SnapshotLoadFailure::Unavailable,
            vec!["terminals", "select:clinton:-"],
        ),
        (
            Fault::TerminalDirectoryUnavailable,
            SnapshotLoadFailure::Unavailable,
            vec!["terminals", "select:clinton:-"],
        ),
        (
            Fault::TerminalDirectoryInvalid,
            SnapshotLoadFailure::Integrity,
            vec!["terminals", "select:clinton:-"],
        ),
        (
            Fault::WrongDirection,
            SnapshotLoadFailure::Integrity,
            vec!["terminals", "select:clinton:-"],
        ),
        (
            Fault::ConverterUnavailable,
            SnapshotLoadFailure::Unavailable,
            vec!["terminals", "select:clinton:-", "project-terminal"],
        ),
        (
            Fault::ScheduleUnavailable,
            SnapshotLoadFailure::Unavailable,
            vec![
                "terminals",
                "select:clinton:-",
                "project-terminal",
                "project-terminal",
                "schedule:5:14:2026-03-31",
            ],
        ),
    ];
    // no failed stage authorizes a downstream directory or notice read
    for (fault, expected, trace) in cases {
        let plan = map_plan("/clinton/map", "");
        let services = Services::new(fault);
        assert_eq!(
            load(&plan, "https://ferry.fyi/clinton/map", &services),
            Err(expected)
        );
        assert_eq!(services.trace(), trace);
    }
}

/// stale cardinality settles after projections while converter loss remains unavailable.
#[test]
fn preserves_late_cardinality_and_converter_precedence() {
    let cases = [
        (
            Fault::ImplicitRedirect,
            SnapshotLoadFailure::Integrity,
            "/clinton/map",
            "https://ferry.fyi/clinton/map",
            "select:clinton:-",
        ),
        (
            Fault::ExplicitRedirect,
            SnapshotLoadFailure::Integrity,
            "/seattle/bainbridge/map",
            "https://ferry.fyi/seattle/bainbridge/map",
            "select:seattle:bainbridge",
        ),
        (
            Fault::ImplicitRedirectConverterUnavailable,
            SnapshotLoadFailure::Unavailable,
            "/clinton/map",
            "https://ferry.fyi/clinton/map",
            "select:clinton:-",
        ),
        (
            Fault::ExplicitRedirectConverterUnavailable,
            SnapshotLoadFailure::Unavailable,
            "/seattle/bainbridge/map",
            "https://ferry.fyi/seattle/bainbridge/map",
            "select:seattle:bainbridge",
        ),
    ];
    // both stale directions project mate then terminal before any schedule source
    for (fault, expected, path, canonical, selected) in cases {
        let plan = map_plan(path, "");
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
        assert_eq!(services.directory_calls.get(), 0);
    }
}

/// off-catalog implicit SEO fails only after owned sources settle
#[test]
fn preserves_off_catalog_implicit_final_seo_ordering() {
    let plan = map_plan("/clinton/map", "");
    let services = Services::new(Fault::OffCatalogMate);
    assert_eq!(
        load(&plan, "https://ferry.fyi/clinton/map", &services),
        Err(SnapshotLoadFailure::Unavailable)
    );
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "select:clinton:-",
            "project-terminal",
            "project-terminal",
            "schedule:5:store_new_mate:2026-03-31",
            "directory",
            "notices",
        ]
    );
    assert_eq!(services.directory_calls.get(), 1);

    let services = Services::new(Fault::OffCatalogDuplicateDirectoryKey);
    assert_eq!(
        load(&plan, "https://ferry.fyi/clinton/map", &services),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "select:clinton:-",
            "project-terminal",
            "project-terminal",
            "schedule:5:store_new_mate:2026-03-31",
            "directory",
        ]
    );
}

/// Malformed held terminal records are integrity failures before any source read.
#[test]
fn rejects_malformed_held_terminal_without_schedule_directory_or_notices() {
    let plan = map_plan("/clinton/map", "");
    let services = Services::new(Fault::MalformedTerminal);
    assert_eq!(
        load(&plan, "https://ferry.fyi/clinton/map", &services),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "select:clinton:-",
            "project-terminal",
            "project-terminal",
        ]
    );
    assert_eq!(services.directory_calls.get(), 0);
}

/// Available schedule echoes must match both the exact pair and fixed current service day.
#[test]
fn rejects_detached_available_schedule_before_directory_and_notices() {
    // each detached echo fails before any payload slot is allowed to authorize the directory
    for fault in [Fault::WrongDate, Fault::WrongPair] {
        let plan = map_plan("/clinton/map", "");
        let services = Services::new(fault);
        assert_eq!(
            load(&plan, "https://ferry.fyi/clinton/map", &services),
            Err(SnapshotLoadFailure::Integrity)
        );
        assert_eq!(services.directory_calls.get(), 0);
        assert_eq!(
            services.trace().last().map(String::as_str),
            Some("schedule:5:14:2026-03-31")
        );
    }
}

/// Directory and notice adapter failures retain their exact sequential stop points.
#[test]
fn preserves_late_adapter_and_projection_failure_boundaries() {
    let cases = [
        (
            Fault::DirectoryUnavailable,
            SnapshotLoadFailure::Unavailable,
            "directory",
        ),
        (
            Fault::DuplicateDirectoryKey,
            SnapshotLoadFailure::Integrity,
            "directory",
        ),
        (
            Fault::NoticesUnavailable,
            SnapshotLoadFailure::Unavailable,
            "notices",
        ),
    ];
    // each late failure publishes only the effects that precede its owning boundary
    for (fault, expected, final_effect) in cases {
        let plan = map_plan("/clinton/map", "");
        let services = Services::new(fault);
        assert_eq!(
            load(&plan, "https://ferry.fyi/clinton/map", &services),
            Err(expected)
        );
        assert_eq!(services.directory_calls.get(), 1);
        assert_eq!(
            services.trace().last().map(String::as_str),
            Some(final_effect)
        );
    }
}

/// Notice unavailability wins before final validation of malformed live vessel shape.
#[test]
fn preserves_notice_precedence_over_invalid_public_vessel_shape() {
    let plan = map_plan("/clinton/map", "");
    let services = Services::new(Fault::InvalidVesselShape);
    assert_eq!(
        load(&plan, "https://ferry.fyi/clinton/map", &services),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert_eq!(services.trace().last().map(String::as_str), Some("notices"));

    let services = Services::new(Fault::InvalidVesselShapeNoticesUnavailable);
    assert_eq!(
        load(&plan, "https://ferry.fyi/clinton/map", &services),
        Err(SnapshotLoadFailure::Unavailable)
    );
    assert_eq!(services.trace().last().map(String::as_str), Some("notices"));
}

/// Terminal public-shape rejection settles after schedule, vessel, and notice effects.
#[test]
fn defers_terminal_public_shape_integrity_until_after_map_effects() {
    let plan = map_plan("/clinton/map", "");
    let cases = [
        (Fault::DeferredTerminal, SnapshotLoadFailure::Integrity),
        (
            Fault::DeferredTerminalNoticesUnavailable,
            SnapshotLoadFailure::Unavailable,
        ),
    ];
    // both cases must read the conditional vessel directory and notices first.
    for (fault, expected) in cases {
        let services = Services::new(fault);
        assert_eq!(
            load(&plan, "https://ferry.fyi/clinton/map", &services),
            Err(expected)
        );
        assert_eq!(services.directory_calls.get(), 1);
        assert_eq!(services.trace().last().map(String::as_str), Some("notices"));
    }
}

/// Canonical admission rejects ads and detached origins before reading terminals.
#[test]
fn admits_only_no_ad_canonical_map_requests() {
    let mut ad_plan = map_plan("/clinton/map", "");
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
        load(&ad_plan, "https://ferry.fyi/clinton/map", &services),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert!(services.trace().is_empty());

    let plan = map_plan("/clinton/map", "");
    let services = Services::new(Fault::None);
    assert_eq!(
        load(&plan, "https://wrong.example/clinton/map", &services),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert!(services.trace().is_empty());
}

#[cfg(test)]
#[derive(Default)]
struct CapturingRenderer {
    snapshot: Option<Vec<u8>>,
}

#[cfg(test)]
impl IsolatedRenderer for CapturingRenderer {
    /// Capture the validated snapshot bytes passed through the existing renderer envelope.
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

/// The complete loader transfers validator custody with current-day route and vessel sources.
#[test]
fn renders_complete_validated_map_snapshot_without_ad_or_query() {
    let plan = map_plan("/clinton/map", "?date=invalid");
    let services = Services::new(Fault::None);
    let template = PreparedRenderTemplate::prepare("<main>map</main>").unwrap();
    let mut renderer = CapturingRenderer::default();
    render_selected_document(
        DocumentLoad::Public(&plan),
        RenderEnvironment {
            origin: RenderOrigin::from_normalized("https://ferry.fyi").unwrap(),
            rendered_at_ms: RENDERED_AT_MILLIS,
            template: &template,
        },
        None,
        "map-loader",
        |request| load_route_map_snapshot(request, &services),
        &mut renderer,
    )
    .expect("rendered map");
    let snapshot = String::from_utf8(renderer.snapshot.unwrap()).unwrap();
    assert!(snapshot.contains(r#""normalizedUrl":{"path":"/clinton/map","query":{}}"#));
    assert!(snapshot.contains(r#""date":"2026-03-31","description":"Clinton to Mukilteo""#));
    assert!(snapshot.contains(r#""vessels":{"outcome":"value""#));
    assert!(snapshot.contains(r#""notices":{"outcome":"value""#));
    assert!(!snapshot.contains(r#""ad":"#));
}

/// Run one valid-source or source-failure case for the extracted TypeScript differential.
fn protocol_case(name: &str) -> (&'static str, Vec<&'static str>) {
    let fault = match name {
        "value" => Fault::None,
        "empty" => Fault::EmptyIds,
        "not-found" => Fault::NotFound,
        "refreshing" => Fault::Refreshing,
        "warming" => Fault::Warming,
        "schedule-failure" => Fault::ScheduleUnavailable,
        "directory-failure" => Fault::DirectoryUnavailable,
        "notices-failure" => Fault::NoticesUnavailable,
        _ => panic!("unknown protocol case"),
    };
    let plan = map_plan("/clinton/map", "");
    let services = Services::new(fault);
    let result = load(&plan, "https://ferry.fyi/clinton/map", &services);
    let outcome = if result.is_ok() { "ok" } else { "error" };
    let trace = services.trace();
    let mut source_trace = Vec::new();
    // normalize only the actual map-branch effects shared by both implementations
    for effect in trace.iter().skip(4) {
        // retain only the three source effects implemented by the extracted branch
        if effect.starts_with("schedule:") {
            source_trace.push("schedule");
        } else if effect == "directory" {
            source_trace.push("directory");
        } else if effect == "notices" {
            source_trace.push("notices");
        }
    }
    (outcome, source_trace)
}

/// Serve the closed behavior protocol to the exact extracted TypeScript checker.
fn main() {
    // retain input ordering so the checker can compare byte-for-byte lines
    for line in io::stdin().lock().lines() {
        let name = line.expect("case name");
        let (outcome, trace) = protocol_case(&name);
        println!("{name}\t{outcome}\t{}", trace.join(","));
    }
}
