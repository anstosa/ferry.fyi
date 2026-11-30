//! Exercise the typed directional fare loader and its Pacific calendar seam.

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
mod snapshot_directional_fare_document;
mod snapshot_directional_fare_loader;
mod snapshot_directional_fare_source;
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

use canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity};
use contract::{
    FareCatalog, FareCatalogKind, FareDefaultRate, FareDefaultRateComparison, FareDefaultRateState,
    FareDefaultRates, FareFreshness, FareLineItem, FareNoFare, FareNoFareKind, FareTripRequest,
};
use document_admission::PublicDocumentPlan;
use document_cache::HostProfile;
#[cfg(test)]
use document_cache_fill::EffectiveAdServingBinding;
#[cfg(test)]
use document_render::{DocumentLoad, SnapshotLoad, SnapshotLoadFailure};
use route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route};
use snapshot_directional_fare_loader::*;
use snapshot_directional_fare_source::DirectionalFareUnavailableReason;
use snapshot_directional_schedule_loader::{
    DirectionalScheduleSelectionRequest, DirectionalScheduleSelectionView,
    DirectionalScheduleTerminalRead, DirectionalScheduleTerminalReadFailure,
    plan_directional_schedule_dates,
};
use snapshot_home::{HomeAnnouncement, HomeNotices};
use snapshot_json::AdCampaignCreative;
use snapshot_terminal_projection::{
    DeferredTerminalProjectionInput, GuardedString, HtmlToPlainTextOptions, TerminalIdentity,
    TerminalInfoEntry, TerminalInfoKey, TerminalLocationInput, TerminalProjectionInput,
    TerminalProjectionSource,
};
use std::{
    cell::{Cell, RefCell},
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
const MUKILTEO_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const SEATTLE_MATES: &[TerminalIdentity<'static>] = &[BAINBRIDGE, BREMERTON];
const BAINBRIDGE_MATES: &[TerminalIdentity<'static>] = &[SEATTLE];
const CHANGED_EXPLICIT_SINGLE_MATES: &[TerminalIdentity<'static>] = &[BAINBRIDGE];
const STORE_NEW_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const CHANGED_SINGLE_MATES: &[TerminalIdentity<'static>] = &[STORE_NEW_MATE];
const CHANGED_MULTIPLE_MATES: &[TerminalIdentity<'static>] = &[MUKILTEO, STORE_NEW_MATE];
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
const ANNOUNCEMENTS: &[HomeAnnouncement<'static>] = &[HomeAnnouncement {
    body: "Fare notice",
    id: "fare-notice",
    title: "Prices",
}];

/// Construct one selected fare plan, including raw query rejection metadata.
fn fare_plan(raw_search: &str) -> PublicDocumentPlan {
    fare_plan_for("/clinton/fare", raw_search, "5", "14")
}

/// Construct either canonical fare route family with its exact selected IDs.
fn fare_plan_for(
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
    .expect("fare route");
    PublicDocumentPlan {
        ad_placement_binding: Some(CanonicalAdPlacementBinding {
            placement_key: format!("fare--{departure_id}--{arrival_id}"),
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
        campaign_id: "fare-loader".to_owned(),
        headline: "Estimate fares".to_owned(),
        placement_key: "fare--5--14".to_owned(),
        target_url: "https://ferry.fyi/about".to_owned(),
    }
}

/// Construct one complete raw terminal retained by the detached directory.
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

/// Construct source freshness at one retained acquisition second.
fn freshness(fetched_at: f64) -> FareFreshness {
    FareFreshness {
        fetched_at,
        source_cache_flush_date: Some("generation".to_owned()),
        valid_from: "2026-01-01".to_owned(),
        valid_through: "2026-12-31".to_owned(),
        policy_version: "policy".to_owned(),
    }
}

/// Construct optional flattened enrichment without a second service read.
fn rates() -> FareDefaultRates {
    FareDefaultRates {
        passenger: FareDefaultRateComparison {
            one_way: Some(FareDefaultRate {
                amount: 9.25,
                freshness: freshness(1_775_000_000.0),
                state: FareDefaultRateState::Current,
            }),
            round_trip: None,
        },
        standard_vehicle: FareDefaultRateComparison {
            one_way: None,
            round_trip: None,
        },
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fault {
    None,
    MissingSelection,
    SelectionUnavailable,
    SelectionIntegrity,
    WrongSelection,
    ConverterUnavailable,
    ChangedSingle,
    ChangedSingleConverterUnavailable,
    ChangedMultiple,
    ChangedMultipleConverterUnavailable,
    ChangedExplicitSingle,
    ChangedExplicitSingleConverterUnavailable,
    OffCatalog,
    OffCatalogFareUnavailable,
    DuplicateInfo,
    DeferredTerminal,
    DeferredTerminalNoticeUnavailable,
    FareReadUnavailable,
    NoticeUnavailable,
    WrongPair,
    LeadingZeroPair,
    WrongDate,
    NoFare,
    Policy,
    GenerationRace,
    InvalidRequest,
    InvalidSource,
    UpstreamUnavailable,
    MalformedCatalog,
    OffsetSuccess,
    OffsetUnavailable,
}

struct TerminalDirectory {
    fault: Fault,
    trace: Rc<RefCell<Vec<String>>>,
}

impl DirectionalScheduleTerminalRead for TerminalDirectory {
    /// Borrow one selected pair from this already-detached directory handle.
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
        // a missing result differs from a detached returned direction
        match self.fault {
            Fault::MissingSelection => return Ok(None),
            Fault::SelectionUnavailable => {
                return Err(DirectionalScheduleTerminalReadFailure::SourceUnavailable);
            }
            Fault::SelectionIntegrity => {
                return Err(DirectionalScheduleTerminalReadFailure::Integrity);
            }
            _ => {}
        }
        let duplicate = if self.fault == Fault::DuplicateInfo {
            DUPLICATE_INFO
        } else {
            INFO
        };
        // store races change only the loader directory after canonical admission
        let (terminal, mate) = match self.fault {
            Fault::WrongSelection => (
                terminal_input(MUKILTEO, MUKILTEO_MATES, INFO),
                terminal_input(CLINTON, CLINTON_MATES, INFO),
            ),
            Fault::ChangedSingle | Fault::ChangedSingleConverterUnavailable => (
                terminal_input(CLINTON, CHANGED_SINGLE_MATES, duplicate),
                terminal_input(STORE_NEW_MATE, STORE_NEW_MATES, INFO),
            ),
            Fault::OffCatalog | Fault::OffCatalogFareUnavailable => (
                terminal_input(CLINTON, CHANGED_SINGLE_MATES, duplicate),
                terminal_input(STORE_NEW_MATE, STORE_NEW_MATES, INFO),
            ),
            Fault::ChangedMultiple | Fault::ChangedMultipleConverterUnavailable => (
                terminal_input(CLINTON, CHANGED_MULTIPLE_MATES, duplicate),
                terminal_input(MUKILTEO, MUKILTEO_MATES, INFO),
            ),
            Fault::ChangedExplicitSingle | Fault::ChangedExplicitSingleConverterUnavailable => (
                terminal_input(SEATTLE, CHANGED_EXPLICIT_SINGLE_MATES, duplicate),
                terminal_input(BAINBRIDGE, BAINBRIDGE_MATES, INFO),
            ),
            _ if request.terminal_slug == "seattle" => (
                terminal_input(SEATTLE, SEATTLE_MATES, duplicate),
                terminal_input(BAINBRIDGE, BAINBRIDGE_MATES, INFO),
            ),
            _ => (
                terminal_input(CLINTON, CLINTON_MATES, duplicate),
                terminal_input(MUKILTEO, MUKILTEO_MATES, INFO),
            ),
        };
        // malformed public shape retains only the real fields needed before final validation.
        let terminal = if matches!(
            self.fault,
            Fault::DeferredTerminal | Fault::DeferredTerminalNoticeUnavailable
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
            mate: TerminalProjectionSource::Complete(mate),
            terminal,
        })))
    }
}

enum FareHandle {
    Catalog {
        catalog: Box<FareCatalog>,
        default_rates: Box<FareDefaultRates>,
    },
    NoFare(Box<FareNoFare>),
    Unavailable(DirectionalFareUnavailableReason),
}

impl DirectionalFareResultRead for FareHandle {
    /// Borrow the complete settled outcome from this detached result handle.
    fn value(&self) -> DirectionalFareRead<'_> {
        match self {
            Self::Catalog {
                catalog,
                default_rates,
            } => DirectionalFareRead::Catalog {
                catalog,
                default_rates: Some(default_rates),
            },
            Self::NoFare(no_fare) => DirectionalFareRead::NoFare {
                default_rates: None,
                no_fare,
            },
            Self::Unavailable(reason) => DirectionalFareRead::Unavailable(*reason),
        }
    }
}

struct Services {
    fare_calls: Cell<usize>,
    fault: Fault,
    trace: Rc<RefCell<Vec<String>>>,
}

impl Services {
    /// Construct one isolated adapter with shared trace custody.
    fn new(fault: Fault) -> Self {
        Self {
            fare_calls: Cell::new(0),
            fault,
            trace: Rc::new(RefCell::new(Vec::new())),
        }
    }

    /// Copy the complete trace after one loader attempt.
    fn trace(&self) -> Vec<String> {
        self.trace.borrow().clone()
    }
}

impl DirectionalFareSnapshotServices for Services {
    type Terminals = TerminalDirectory;
    type Fare = FareHandle;
    type Notices = HomeNotices<'static>;

    /// Read one detached terminal directory before pair selection.
    fn read_terminals(&self) -> Result<Self::Terminals, DirectionalFareSourceUnavailable> {
        self.trace.borrow_mut().push("terminals".to_owned());
        Ok(TerminalDirectory {
            fault: self.fault,
            trace: Rc::clone(&self.trace),
        })
    }

    /// Record and settle exactly one public fare catalog service operation.
    fn get_public_fare_catalog(
        &self,
        request: DirectionalFareRequest<'_>,
    ) -> Result<Self::Fare, DirectionalFareSourceUnavailable> {
        self.fare_calls.set(self.fare_calls.get() + 1);
        self.trace.borrow_mut().push(format!(
            "fare:{}:{}:{}:{}",
            request.departing_terminal_id,
            request.arriving_terminal_id,
            request.trip_date,
            request.round_trip
        ));
        // a true service failure never becomes an unavailable payload value
        if matches!(
            self.fault,
            Fault::FareReadUnavailable | Fault::OffCatalogFareUnavailable
        ) {
            return Err(DirectionalFareSourceUnavailable);
        }
        let mut response = FareTripRequest {
            arriving_terminal_id: request.arriving_terminal_id.to_owned(),
            departing_terminal_id: request.departing_terminal_id.to_owned(),
            round_trip: true,
            trip_date: request.trip_date.to_owned(),
        };
        // detached identities are returned as data so the loader must reject them
        match self.fault {
            Fault::WrongPair => response.arriving_terminal_id = "different".to_owned(),
            Fault::LeadingZeroPair => response.departing_terminal_id = "05".to_owned(),
            Fault::WrongDate => response.trip_date = "2026-04-02".to_owned(),
            _ => {}
        }
        let unavailable = match self.fault {
            Fault::Policy => Some(DirectionalFareUnavailableReason::Policy),
            Fault::GenerationRace => Some(DirectionalFareUnavailableReason::GenerationRace),
            Fault::InvalidRequest => Some(DirectionalFareUnavailableReason::InvalidRequest),
            Fault::InvalidSource => Some(DirectionalFareUnavailableReason::InvalidSource),
            Fault::UpstreamUnavailable => {
                Some(DirectionalFareUnavailableReason::UpstreamUnavailable)
            }
            _ => None,
        };
        // exact unavailable outcomes carry no fabricated primary request
        if let Some(reason) = unavailable {
            return Ok(FareHandle::Unavailable(reason));
        }
        if self.fault == Fault::NoFare {
            return Ok(FareHandle::NoFare(Box::new(FareNoFare {
                freshness: freshness(1_775_000_000.0),
                kind: FareNoFareKind::NoFare,
                message: None,
                request: response,
                source_url: None,
            })));
        }
        let fetched_at = if matches!(self.fault, Fault::OffsetSuccess | Fault::OffsetUnavailable) {
            8_640_000_000_000.0
        } else {
            1_775_000_000.0
        };
        let amount = if self.fault == Fault::MalformedCatalog {
            f64::NAN
        } else {
            12.5
        };
        Ok(FareHandle::Catalog {
            catalog: Box::new(FareCatalog {
                collection_description: None,
                fares: vec![FareLineItem {
                    amount,
                    category: "passenger".to_owned(),
                    direction_independent: false,
                    id: 1.0,
                    label: "Adult".to_owned(),
                }],
                freshness: freshness(fetched_at),
                kind: FareCatalogKind::Catalog,
                request: response,
            }),
            default_rates: Box::new(rates()),
        })
    }

    /// Read notices only after fare identity and outcome validation.
    fn read_notices(&self) -> Result<Self::Notices, DirectionalFareSourceUnavailable> {
        self.trace.borrow_mut().push("notices".to_owned());
        // notice failure must not publish a partial fare snapshot
        if matches!(
            self.fault,
            Fault::NoticeUnavailable | Fault::DeferredTerminalNoticeUnavailable
        ) {
            return Err(DirectionalFareSourceUnavailable);
        }
        Ok(HomeNotices {
            announcements: ANNOUNCEMENTS,
            maintenance_enabled: false,
            maintenance_message: "",
        })
    }

    /// Record the typed source-zone port only when TimeClip requires it.
    fn fare_source_offset_minutes(&self, _: i64) -> Result<i32, DirectionalFareSourceUnavailable> {
        self.trace.borrow_mut().push("offset".to_owned());
        // the edge fault represents unavailable source-zone state
        if self.fault == Fault::OffsetUnavailable {
            return Err(DirectionalFareSourceUnavailable);
        }
        Ok(-420)
    }

    /// Record projection and separate converter loss from malformed structure.
    fn html_to_plain_text(
        &self,
        html: &str,
        _: HtmlToPlainTextOptions,
    ) -> Result<String, DirectionalFareSourceUnavailable> {
        self.trace.borrow_mut().push("project-terminal".to_owned());
        // external converter loss is unavailable rather than integrity drift
        if matches!(
            self.fault,
            Fault::ConverterUnavailable
                | Fault::ChangedSingleConverterUnavailable
                | Fault::ChangedMultipleConverterUnavailable
                | Fault::ChangedExplicitSingleConverterUnavailable
        ) {
            return Err(DirectionalFareSourceUnavailable);
        }
        Ok(html.replace("<p>", "").replace("</p>", ""))
    }
}

#[cfg(test)]
/// Invoke one canonical terminal fare load with the trusted held ad state.
fn load(
    plan: &PublicDocumentPlan,
    creative: Option<&AdCampaignCreative>,
    canonical_url: &str,
    services: &Services,
) -> Result<document_render::LoadedPublicSnapshot, SnapshotLoadFailure> {
    let canonical = plan.ad_placement_binding.as_ref().expect("fare ad");
    load_directional_fare_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(plan),
            canonical_url,
            rendered_at_ms: RENDERED_AT_MILLIS,
        },
        Some(EffectiveAdServingBinding {
            canonical,
            creative,
            fingerprint: "fare-loader",
        }),
        services,
    )
}

#[test]
fn reads_one_fare_then_notices_with_exact_explicit_request() {
    let plan = fare_plan("?date=2000-02-29");
    let creative = creative();
    let services = Services::new(Fault::None);
    assert!(
        load(
            &plan,
            Some(&creative),
            "https://ferry.fyi/clinton/fare?date=2000-02-29",
            &services,
        )
        .is_ok()
    );
    assert_eq!(services.fare_calls.get(), 1);
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "select:clinton:-",
            "project-terminal",
            "project-terminal",
            "fare:5:14:2000-02-29:false",
            "notices",
        ]
    );
}

#[test]
fn loads_the_explicit_multi_mate_direction() {
    let plan = fare_plan_for("/seattle/bainbridge/fare", "?date=2026-04-01", "7", "3");
    let services = Services::new(Fault::Policy);
    assert!(
        load(
            &plan,
            None,
            "https://ferry.fyi/seattle/bainbridge/fare?date=2026-04-01",
            &services,
        )
        .is_ok()
    );
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "select:seattle:bainbridge",
            "project-terminal",
            "project-terminal",
            "fare:7:3:2026-04-01:false",
            "notices",
        ]
    );
}

#[test]
fn derives_default_fare_day_without_replacing_route_projection_day() {
    let plan = fare_plan("?fareMode=vehicle&fareAdults=02");
    let services = Services::new(Fault::None);
    assert!(load(&plan, None, "https://ferry.fyi/clinton/fare", &services,).is_ok());
    assert_eq!(services.trace()[4], "fare:5:14:2026-03-31:false");
    let dates = plan_directional_schedule_dates(RENDERED_AT_MILLIS as i64, None).unwrap();
    assert_eq!(dates.route, "2026-03-31");
    assert_eq!(dates.current, "2026-03-31");
}

#[test]
fn no_fare_and_policy_are_the_only_non_catalog_publications() {
    let plan = fare_plan("?date=2026-04-01");
    // both authoritative values continue through the notice barrier
    for fault in [Fault::NoFare, Fault::Policy] {
        let services = Services::new(fault);
        assert!(
            load(
                &plan,
                None,
                "https://ferry.fyi/clinton/fare?date=2026-04-01",
                &services,
            )
            .is_ok()
        );
        assert_eq!(services.fare_calls.get(), 1);
        assert_eq!(services.trace().last().map(String::as_str), Some("notices"));
    }
}

#[test]
fn operational_outcomes_and_read_failures_stop_before_notices() {
    let plan = fare_plan("?date=2026-04-01");
    // every operational reason and true read failure is retryable, never absence
    for fault in [
        Fault::GenerationRace,
        Fault::InvalidRequest,
        Fault::InvalidSource,
        Fault::UpstreamUnavailable,
        Fault::FareReadUnavailable,
    ] {
        let services = Services::new(fault);
        assert_eq!(
            load(
                &plan,
                None,
                "https://ferry.fyi/clinton/fare?date=2026-04-01",
                &services,
            ),
            Err(SnapshotLoadFailure::Unavailable)
        );
        assert_eq!(services.fare_calls.get(), 1);
        assert!(!services.trace().iter().any(|event| event == "notices"));
    }
}

#[test]
fn detached_primary_response_identity_stops_before_notices() {
    let plan = fare_plan("?date=2026-04-01");
    // pair reversal, aliasing, and date drift are structural integrity failures
    for fault in [Fault::WrongPair, Fault::LeadingZeroPair, Fault::WrongDate] {
        let services = Services::new(fault);
        assert_eq!(
            load(
                &plan,
                None,
                "https://ferry.fyi/clinton/fare?date=2026-04-01",
                &services,
            ),
            Err(SnapshotLoadFailure::Integrity)
        );
        assert!(!services.trace().iter().any(|event| event == "notices"));
    }
}

#[test]
fn preserves_unavailable_vs_integrity_failure_classes() {
    let plan = fare_plan("?date=2026-04-01");
    // external conversion and notice loss remain retryable source failures
    for fault in [Fault::ConverterUnavailable, Fault::NoticeUnavailable] {
        let services = Services::new(fault);
        assert_eq!(
            load(
                &plan,
                None,
                "https://ferry.fyi/clinton/fare?date=2026-04-01",
                &services,
            ),
            Err(SnapshotLoadFailure::Unavailable)
        );
    }
    let structural = Services::new(Fault::DuplicateInfo);
    assert_eq!(
        load(
            &plan,
            None,
            "https://ferry.fyi/clinton/fare?date=2026-04-01",
            &structural,
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert_eq!(structural.fare_calls.get(), 0);
    let malformed = Services::new(Fault::MalformedCatalog);
    assert_eq!(
        load(
            &plan,
            None,
            "https://ferry.fyi/clinton/fare?date=2026-04-01",
            &malformed,
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert_eq!(
        malformed.trace().last().map(String::as_str),
        Some("notices")
    );
}

/// Terminal public-shape rejection remains behind fare, timezone, and notice effects.
#[test]
fn defers_terminal_public_shape_integrity_until_after_fare_effects() {
    let plan = fare_plan("?date=2026-04-01");
    let cases = [
        (Fault::DeferredTerminal, SnapshotLoadFailure::Integrity),
        (
            Fault::DeferredTerminalNoticeUnavailable,
            SnapshotLoadFailure::Unavailable,
        ),
    ];
    // notice loss must win over final terminal integrity after the same fare request.
    for (fault, expected) in cases {
        let services = Services::new(fault);
        assert_eq!(
            load(
                &plan,
                None,
                "https://ferry.fyi/clinton/fare?date=2026-04-01",
                &services,
            ),
            Err(expected)
        );
        assert_eq!(services.fare_calls.get(), 1);
        assert_eq!(services.trace().last().map(String::as_str), Some("notices"));
    }
}

#[test]
fn source_timezone_port_settles_before_notices_and_is_never_reread() {
    let plan = fare_plan("?date=2026-04-01");
    let available = Services::new(Fault::OffsetSuccess);
    assert!(
        load(
            &plan,
            None,
            "https://ferry.fyi/clinton/fare?date=2026-04-01",
            &available,
        )
        .is_ok()
    );
    assert_eq!(
        available.trace()[4..],
        ["fare:5:14:2026-04-01:false", "offset", "notices"]
    );
    let services = Services::new(Fault::OffsetUnavailable);
    assert_eq!(
        load(
            &plan,
            None,
            "https://ferry.fyi/clinton/fare?date=2026-04-01",
            &services,
        ),
        Err(SnapshotLoadFailure::Unavailable)
    );
    assert_eq!(
        services.trace()[4..],
        ["fare:5:14:2026-04-01:false", "offset"]
    );
}

#[test]
fn normalizes_rejected_raw_query_metadata_before_service_reads() {
    // both raw forms replay to the same undated canonical fare URL
    for raw in ["?date=not-a-date", "?date=2026-04-01&date=2026-04-02"] {
        let plan = fare_plan(raw);
        let services = Services::new(Fault::Policy);
        assert!(load(&plan, None, "https://ferry.fyi/clinton/fare", &services,).is_ok());
        assert_eq!(services.trace()[4], "fare:5:14:2026-03-31:false");
    }
}

#[test]
fn accepts_lawful_normalized_origins() {
    let plan = fare_plan("?date=2026-04-01");
    // every origin is accepted by the existing normalized RenderOrigin policy
    for origin in [
        "http://ferry.fyi:4040",
        "https://ferry.fyi:8443",
        "https://dev.ferry.fyi",
        "http://localhost:4040",
        "https://ferry.fyi.",
    ] {
        let services = Services::new(Fault::Policy);
        let url = format!("{origin}/clinton/fare?date=2026-04-01");
        assert!(load(&plan, None, &url, &services).is_ok(), "{origin}");
        assert_eq!(services.fare_calls.get(), 1);
    }
}

#[test]
fn rejects_pre_read_url_and_ad_detachments() {
    let plan = fare_plan("?date=2026-04-01");
    let canonical = plan.ad_placement_binding.as_ref().expect("fare ad");
    // malformed query, path, and origin suffixes stop before directory effects
    for url in [
        "https://ferry.fyi/clinton/fare?date=wrong",
        "https://ferry.fyi/mukilteo/fare?date=2026-04-01",
        "https://evilferry.fyi/clinton/fare?date=2026-04-01",
        "https://ferry.fyi.evil/clinton/fare?date=2026-04-01",
    ] {
        let services = Services::new(Fault::None);
        assert_eq!(
            load_directional_fare_snapshot(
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
            ),
            Err(SnapshotLoadFailure::Integrity)
        );
        assert!(services.trace().is_empty());
    }
    let services = Services::new(Fault::None);
    assert_eq!(
        load_directional_fare_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: "https://ferry.fyi/clinton/fare?date=2026-04-01",
                rendered_at_ms: RENDERED_AT_MILLIS,
            },
            None,
            &services,
        ),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert!(services.trace().is_empty());
}

#[test]
fn missing_and_detached_selection_stop_before_fare_read() {
    let plan = fare_plan("?date=2026-04-01");
    // missing is unavailable while a returned wrong pair is integrity drift
    for (fault, expected) in [
        (Fault::MissingSelection, SnapshotLoadFailure::Unavailable),
        (
            Fault::SelectionUnavailable,
            SnapshotLoadFailure::Unavailable,
        ),
        (Fault::SelectionIntegrity, SnapshotLoadFailure::Integrity),
        (Fault::WrongSelection, SnapshotLoadFailure::Integrity),
    ] {
        let services = Services::new(fault);
        assert_eq!(
            load(
                &plan,
                None,
                "https://ferry.fyi/clinton/fare?date=2026-04-01",
                &services,
            ),
            Err(expected)
        );
        assert_eq!(services.fare_calls.get(), 0);
        assert!(
            !services
                .trace()
                .iter()
                .any(|event| event == "project-terminal")
        );
    }
}

/// Loader-store converter loss wins before stale-ad or late-redirect integrity.
#[test]
fn changed_store_first_converter_failure_wins_before_late_checks() {
    // stale-ad and both cardinality races stop on the first mate projection
    for (path, departure, arrival, fault) in [
        (
            "/clinton/fare",
            "5",
            "14",
            Fault::ChangedSingleConverterUnavailable,
        ),
        (
            "/clinton/fare",
            "5",
            "14",
            Fault::ChangedMultipleConverterUnavailable,
        ),
        (
            "/seattle/bainbridge/fare",
            "7",
            "3",
            Fault::ChangedExplicitSingleConverterUnavailable,
        ),
    ] {
        let plan = fare_plan_for(path, "?date=2026-04-01", departure, arrival);
        let services = Services::new(fault);
        let url = format!("https://ferry.fyi{path}?date=2026-04-01");
        assert_eq!(
            load(&plan, None, &url, &services),
            Err(SnapshotLoadFailure::Unavailable)
        );
        let selection = format!(
            "select:{}:{}",
            plan.matched.params.terminal_slug.as_deref().unwrap(),
            plan.matched.params.mate_slug.as_deref().unwrap_or("-")
        );
        assert_eq!(
            services.trace(),
            ["terminals", selection.as_str(), "project-terminal"]
        );
        assert_eq!(services.fare_calls.get(), 0);
    }
}

/// Store races project mate then terminal before stale-ad or redirect rejection.
#[test]
fn changed_store_projects_both_before_integrity_without_secondary_ports() {
    // a changed mate is stale ad while both cardinality transitions redirect late
    for (path, departure, arrival, fault) in [
        ("/clinton/fare", "5", "14", Fault::ChangedSingle),
        ("/clinton/fare", "5", "14", Fault::ChangedMultiple),
        (
            "/seattle/bainbridge/fare",
            "7",
            "3",
            Fault::ChangedExplicitSingle,
        ),
    ] {
        let plan = fare_plan_for(path, "?date=2026-04-01", departure, arrival);
        let services = Services::new(fault);
        let url = format!("https://ferry.fyi{path}?date=2026-04-01");
        assert_eq!(
            load(&plan, None, &url, &services),
            Err(SnapshotLoadFailure::Integrity)
        );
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
        assert_eq!(services.fare_calls.get(), 0);
    }
}

/// An off-catalog held mate reaches fare and notices before final SEO fails.
#[test]
fn off_catalog_implicit_mate_fails_only_after_complete_fare_effects() {
    let plan = fare_plan_for("/clinton/fare", "?date=2026-04-01", "5", "store_new_mate");
    let services = Services::new(Fault::OffCatalog);
    assert_eq!(
        load(
            &plan,
            None,
            "https://ferry.fyi/clinton/fare?date=2026-04-01",
            &services,
        ),
        Err(SnapshotLoadFailure::Unavailable)
    );
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "select:clinton:-",
            "project-terminal",
            "project-terminal",
            "fare:5:store_new_mate:2026-04-01:false",
            "notices",
        ]
    );
}

/// An earlier fare failure wins before notices and final SEO validation.
#[test]
fn off_catalog_fare_failure_short_circuits_notices_and_final_seo() {
    let plan = fare_plan_for("/clinton/fare", "?date=2026-04-01", "5", "store_new_mate");
    let services = Services::new(Fault::OffCatalogFareUnavailable);
    assert_eq!(
        load(
            &plan,
            None,
            "https://ferry.fyi/clinton/fare?date=2026-04-01",
            &services,
        ),
        Err(SnapshotLoadFailure::Unavailable)
    );
    assert_eq!(
        services.trace(),
        [
            "terminals",
            "select:clinton:-",
            "project-terminal",
            "project-terminal",
            "fare:5:store_new_mate:2026-04-01:false",
        ]
    );
}

/// Emit calendar cases for the actual TypeScript and Luxon differential.
fn main() {
    // preserve checker case order exactly
    for line in io::stdin().lock().lines() {
        let name = line.expect("case line");
        let (clock, explicit) = match name.as_str() {
            "spring-before" => (1_772_963_999_999, None),
            "spring-after" => (1_772_964_000_000, None),
            "fall-before" => (1_793_523_599_999, None),
            "fall-after" => (1_793_523_600_000, None),
            "explicit-year-zero" => (1_780_315_200_000, Some("0000-02-29")),
            "explicit-year-max" => (1_780_315_200_000, Some("9999-12-31")),
            _ => panic!("unknown calendar case"),
        };
        let dates = plan_directional_schedule_dates(clock, explicit).expect("calendar");
        println!("{}|{}", dates.route, dates.current);
    }
}
