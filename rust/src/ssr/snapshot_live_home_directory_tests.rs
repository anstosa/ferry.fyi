use std::{cell::RefCell, collections::BTreeMap, convert::Infallible, rc::Rc};

use crate::{
    contract::TerminalPoint,
    jobs::{
        wsf_bulletin_cache::WsfBulletinHandle,
        wsf_camera_model_cache::WsfCameraHandle,
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::{WsfRefreshTerminalCache, WsfRefreshTerminalHandle},
        wsf_terminal_model_cache::{WsfTerminalOverrideAuthority, WsfTerminalOverrideProjection},
        wsf_terminal_refresh::{
            TerminalAddressRecord, TerminalCacheRecord, TerminalInfoRecord,
            WsfTerminalCoordinatePresence, WsfTerminalLocationOrder, WsfTerminalTextPresence,
        },
    },
};

use super::*;
use crate::ssr::{
    canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity},
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_cache_fill::EffectiveAdServingBinding,
    document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
    route_match::{ParsedPublicUrl, ROUTES, match_public_ssr_route},
    snapshot_home::{HomeNotices, HomeSelectedAd, HomeSnapshotInput, produce_home_snapshot},
    snapshot_home_loader::{HomeSnapshotServices, HomeSourceReadFailure, load_home_route_snapshot},
};

const NO_NOTICES: HomeNotices<'static> = HomeNotices {
    announcements: &[],
    maintenance_enabled: false,
    maintenance_message: "",
};

struct NoStaticOverride;

impl WsfTerminalOverrideAuthority<WsfBulletinHandle, WsfCameraHandle> for NoStaticOverride {
    type Error = Infallible;

    /// Keep provider fields unchanged because summaries do not read static-only metadata.
    fn terminal_override(
        &mut self,
        _terminal_id: &str,
        _record: Rc<TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle>>,
    ) -> Result<
        Option<WsfTerminalOverrideProjection<WsfBulletinHandle, WsfCameraHandle>>,
        Self::Error,
    > {
        Ok(None)
    }
}

/// Build one actual cache record with summary fields and deliberately private extra data.
fn record(
    id: &str,
    name: &str,
    latitude: WsfTerminalCoordinatePresence,
    longitude: WsfTerminalCoordinatePresence,
) -> TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle> {
    TerminalCacheRecord {
        abbreviation: format!("A{id}"),
        bulletins: Vec::new(),
        cameras: Vec::new(),
        has_elevator: true,
        has_food: true,
        has_overhead_loading: true,
        has_restroom: true,
        has_waiting_room: true,
        id: id.to_owned(),
        info: TerminalInfoRecord {
            ada: WsfTerminalTextPresence::Value("private ada".to_owned()),
            airport: "private airport".to_owned(),
            bicycle: WsfTerminalTextPresence::Absent,
            construction: WsfTerminalTextPresence::Absent,
            food: WsfTerminalTextPresence::Absent,
            lost: WsfTerminalTextPresence::Absent,
            motorcycle: WsfTerminalTextPresence::Absent,
            parking: "private parking".to_owned(),
            security: WsfTerminalTextPresence::Absent,
            train: WsfTerminalTextPresence::Absent,
            truck: WsfTerminalTextPresence::Absent,
        },
        latitude,
        location_address: TerminalAddressRecord {
            // retain one unicode present value beside explicit null
            city: match id {
                "B" => WsfTerminalTextPresence::Value("City \"B\"\n東京".to_owned()),
                _ => WsfTerminalTextPresence::Null,
            },
            line_one: WsfTerminalTextPresence::Value(format!("Line {id}")),
            line_two: WsfTerminalTextPresence::Absent,
            state: WsfTerminalTextPresence::Null,
            zip: WsfTerminalTextPresence::Value(String::new()),
        },
        // retain empty, null, and absent link states
        location_link: match id {
            "B" => WsfTerminalTextPresence::Value(String::new()),
            "01" => WsfTerminalTextPresence::Null,
            _ => WsfTerminalTextPresence::Absent,
        },
        location_order: WsfTerminalLocationOrder::Provider,
        longitude,
        name: name.to_owned(),
        terminal_url: "https://private.example/terminal".to_owned(),
        wait_times: Vec::new(),
    }
}

/// Insert one record through the actual get-or-create and save boundary.
fn insert(
    cache: &mut WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    data: TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle>,
) -> WsfRefreshTerminalHandle<WsfRouteStaticMetadata> {
    cache
        .get_or_create(data, &mut NoStaticOverride)
        .expect("insert terminal")
        .terminal
}

/// Capture one cache with an empty validated dock map.
fn capture(
    cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
) -> LiveHomeDirectory<HomeNotices<'static>> {
    capture_live_home_directory(cache, &BTreeMap::new(), NO_NOTICES)
}

/// Extract terminal array bytes produced through the canonical home snapshot writer.
fn terminal_value_json(
    directory: &LiveHomeDirectory<HomeNotices<'_>>,
) -> Result<String, HomeCollectionIntegrityFailure> {
    directory.with_public_values(|values| {
        let route = ROUTES
            .iter()
            .find(|route| route.id == "home")
            .expect("home route");
        let snapshot = produce_home_snapshot(
            route,
            HostProfile::FerryFyi,
            1_775_000_000_000,
            HomeSnapshotInput {
                ad: HomeSelectedAd {
                    creative: None,
                    placement_key: "home",
                },
                leaderboards_enabled: false,
                notices: values.notices,
                terminals: values.terminals,
            },
        )
        .expect("canonical home snapshot");
        let json = String::from_utf8(snapshot.into_snapshot_json()).expect("snapshot UTF-8");
        let terminals = json
            .find(r#""terminals":{"outcome":"#)
            .expect("terminal source");
        let value = terminals
            + json[terminals..]
                .find(r#""sourceUpdatedAt":null,"value":"#)
                .expect("terminal value")
            + r#""sourceUpdatedAt":null,"value":"#.len();
        let end = value
            + json[value..]
                .find(r#"},"features":{"#)
                .expect("feature source");
        json[value..end].to_owned()
    })
}

/// Emit one protocol observation in the same format as the exact TypeScript oracle.
fn trace(case: &str, directory: LiveHomeDirectory<HomeNotices<'_>>) {
    // rejected source shapes never enter the canonical home producer
    match terminal_value_json(&directory) {
        Ok(json) => println!("LIVE_HOME_DIRECTORY\t{case}\t{json}"),
        Err(_) => println!("LIVE_HOME_DIRECTORY\t{case}\tREJECT"),
    }
}

/// Current publications preserve Object.values order, dock precedence, and the summary allow-list.
#[test]
fn matches_actual_source_cases() {
    let mut ordered = WsfRefreshTerminalCache::new();
    // retain insertion order for ordinary keys while numeric keys sort first
    for (id, latitude) in [
        ("B", 47.1),
        ("20", 47.2),
        ("2", 47.3),
        ("01", 47.4),
        ("4294967295", 47.5),
        ("4294967294", 47.6),
    ] {
        insert(
            &mut ordered,
            record(
                id,
                &format!("Name {id}"),
                WsfTerminalCoordinatePresence::Value(latitude),
                WsfTerminalCoordinatePresence::Value(-122.0 - latitude / 100.0),
            ),
        );
    }
    let mut docks = BTreeMap::new();
    docks.insert(
        "B".to_owned(),
        TerminalPoint {
            latitude: 47.98,
            longitude: -122.35,
        },
    );
    let available = capture_live_home_directory(&ordered, &docks, NO_NOTICES);
    // trace the exact current home source bytes
    trace("available-order", available);

    let mut nullish = WsfRefreshTerminalCache::new();
    insert(
        &mut nullish,
        record(
            "B",
            "Nullish",
            WsfTerminalCoordinatePresence::Value(47.9),
            WsfTerminalCoordinatePresence::Value(-122.3),
        ),
    );
    trace("nullish-private", capture(&nullish));

    let mut rescued = WsfRefreshTerminalCache::new();
    insert(
        &mut rescued,
        record(
            "rescue",
            "Rescue",
            WsfTerminalCoordinatePresence::Null,
            WsfTerminalCoordinatePresence::Absent,
        ),
    );
    let mut rescue_dock = BTreeMap::new();
    rescue_dock.insert(
        "rescue".to_owned(),
        TerminalPoint {
            latitude: 47.8,
            longitude: -122.4,
        },
    );
    trace(
        "dock-rescues-invalid",
        capture_live_home_directory(&rescued, &rescue_dock, NO_NOTICES),
    );

    let invalid_cases = [
        (
            "absent-latitude",
            WsfTerminalCoordinatePresence::Absent,
            WsfTerminalCoordinatePresence::Value(-122.3),
        ),
        (
            "null-longitude",
            WsfTerminalCoordinatePresence::Value(47.9),
            WsfTerminalCoordinatePresence::Null,
        ),
        (
            "nonfinite-latitude",
            WsfTerminalCoordinatePresence::Value(f64::NAN),
            WsfTerminalCoordinatePresence::Value(-122.3),
        ),
    ];
    // every invalid required coordinate rejects before the home writer
    for (case, latitude, longitude) in invalid_cases {
        let mut cache = WsfRefreshTerminalCache::new();
        insert(
            &mut cache,
            record("invalid", "Invalid", latitude, longitude),
        );
        trace(case, capture(&cache));
    }

    let mut invalid_dock_cache = WsfRefreshTerminalCache::new();
    insert(
        &mut invalid_dock_cache,
        record(
            "dock",
            "Dock",
            WsfTerminalCoordinatePresence::Value(47.9),
            WsfTerminalCoordinatePresence::Value(-122.3),
        ),
    );
    let mut invalid_dock = BTreeMap::new();
    invalid_dock.insert(
        "dock".to_owned(),
        TerminalPoint {
            latitude: f64::INFINITY,
            longitude: -122.4,
        },
    );
    trace(
        "nonfinite-dock",
        capture_live_home_directory(&invalid_dock_cache, &invalid_dock, NO_NOTICES),
    );
    trace("empty", capture(&WsfRefreshTerminalCache::new()));
}

/// A captured directory retains its immutable publication revision across later model updates.
#[test]
fn freezes_current_publications_without_shadow_terminals() {
    let mut cache = WsfRefreshTerminalCache::new();
    let terminal = insert(
        &mut cache,
        record(
            "5",
            "Before",
            WsfTerminalCoordinatePresence::Value(47.9),
            WsfTerminalCoordinatePresence::Value(-122.3),
        ),
    );
    let captured = capture(&cache);
    cache
        .update::<Infallible>(
            &terminal,
            record(
                "5",
                "After",
                WsfTerminalCoordinatePresence::Value(48.0),
                WsfTerminalCoordinatePresence::Value(-122.2),
            ),
        )
        .expect("publish update");
    captured
        .with_public_values(|values| {
            assert_eq!(values.terminals.len(), 1);
            assert_eq!(values.terminals[0].name, "Before");
            assert_eq!(values.terminals[0].location.latitude, 47.9);
        })
        .expect("captured directory");
    capture(&cache)
        .with_public_values(|values| assert_eq!(values.terminals[0].name, "After"))
        .expect("current directory");
}

/// Coordinate failures retain exact source presence and field identity.
#[test]
fn rejects_coordinates_before_crossing_home_validation() {
    let mut cache = WsfRefreshTerminalCache::new();
    insert(
        &mut cache,
        record(
            "5",
            "Missing",
            WsfTerminalCoordinatePresence::Absent,
            WsfTerminalCoordinatePresence::Value(-122.3),
        ),
    );
    assert!(matches!(
        capture(&cache).projection_error(),
        Some(LiveHomeDirectoryError::Coordinate {
            terminal_id,
            field: LiveHomeDirectoryCoordinateField::Latitude,
            state: LiveHomeDirectoryCoordinateState::Missing,
        }) if terminal_id == "5"
    ));

    let mut null_cache = WsfRefreshTerminalCache::new();
    insert(
        &mut null_cache,
        record(
            "14",
            "Null",
            WsfTerminalCoordinatePresence::Value(47.9),
            WsfTerminalCoordinatePresence::Null,
        ),
    );
    assert!(matches!(
        capture(&null_cache).projection_error(),
        Some(LiveHomeDirectoryError::Coordinate {
            terminal_id,
            field: LiveHomeDirectoryCoordinateField::Longitude,
            state: LiveHomeDirectoryCoordinateState::Null,
        }) if terminal_id == "14"
    ));
}

/// Empty current model state crosses the existing callback as an empty terminal slice.
#[test]
fn preserves_empty_directory_and_notices() {
    let announcements = [crate::ssr::snapshot_home::HomeAnnouncement {
        body: "Body",
        id: "notice",
        title: "Title",
    }];
    let notices = HomeNotices {
        announcements: &announcements,
        maintenance_enabled: true,
        maintenance_message: "Maintenance",
    };
    let cache = WsfRefreshTerminalCache::new();
    let directory = capture_live_home_directory(&cache, &BTreeMap::new(), notices);
    directory
        .with_public_values(|values| {
            assert!(values.terminals.is_empty());
            assert_eq!(values.notices, notices);
        })
        .expect("empty directory");
}

struct ActualHomeServices<'a> {
    cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    collection_available: bool,
    feature_available: bool,
    trace: RefCell<Vec<&'static str>>,
}

impl HomeSnapshotServices for ActualHomeServices<'_> {
    type Collections = LiveHomeDirectory<HomeNotices<'static>>;

    /// Settle actual cache observations without converting invalid values into source failure.
    fn read_home_collections(&self) -> Result<Self::Collections, HomeSourceReadFailure> {
        self.trace.borrow_mut().push("collections");
        // keep a failed underlying read distinct from a held projection gap
        if !self.collection_available {
            return Err(HomeSourceReadFailure);
        }
        Ok(capture(self.cache))
    }

    /// Record the exact later feature read and its independent outcome.
    fn read_home_leaderboards_enabled(&self) -> Result<bool, HomeSourceReadFailure> {
        self.trace.borrow_mut().push("features");
        self.feature_available
            .then_some(true)
            .ok_or(HomeSourceReadFailure)
    }
}

/// Exercise the actual cache read through the admitted home loader, not a copied producer.
#[test]
fn actual_home_loader_preserves_feature_precedence_and_integrity() {
    let plan = PublicDocumentPlan {
        host: HostProfile::FerryFyi,
        matched: match_public_ssr_route(
            ParsedPublicUrl {
                hostname: "ferry.fyi",
                pathname: "/",
                raw_search: "",
            },
            None,
        )
        .expect("home match"),
        ad_placement_binding: Some(CanonicalAdPlacementBinding {
            placement_key: "home".to_owned(),
            route_identity: CanonicalAdRouteIdentity {
                arrival_terminal_id: None,
                canonical_path: "/".to_owned(),
                departure_terminal_id: None,
                route_id: "home",
            },
        }),
    };
    let request = SnapshotLoad {
        selected: DocumentLoad::Public(&plan),
        canonical_url: "https://ferry.fyi/",
        rendered_at_ms: 1_775_000_000_000,
    };
    // reuse the same authoritative binding for independent fill attempts
    let ad = || EffectiveAdServingBinding {
        canonical: plan.ad_placement_binding.as_ref().expect("bound home ad"),
        creative: None,
        fingerprint: "none",
    };
    let mut cache = WsfRefreshTerminalCache::new();
    let terminal = insert(
        &mut cache,
        record(
            "5",
            "Clinton",
            WsfTerminalCoordinatePresence::Value(47.9),
            WsfTerminalCoordinatePresence::Value(-122.3),
        ),
    );
    let services = ActualHomeServices {
        cache: &cache,
        collection_available: true,
        feature_available: true,
        trace: RefCell::new(Vec::new()),
    };
    let actual =
        load_home_route_snapshot(request, Some(ad()), &services).expect("actual loaded home");
    let expected = capture(&cache)
        .with_public_values(|values| {
            produce_home_snapshot(
                plan.matched.route,
                plan.host,
                1_775_000_000_000,
                HomeSnapshotInput {
                    ad: HomeSelectedAd {
                        creative: None,
                        placement_key: "home",
                    },
                    leaderboards_enabled: true,
                    notices: values.notices,
                    terminals: values.terminals,
                },
            )
            .expect("canonical home bytes")
            .into_validated_snapshot()
        })
        .expect("held home source");
    assert_eq!(
        actual,
        LoadedPublicSnapshot::from_validated(plan.matched.clone(), expected)
    );
    assert_eq!(*services.trace.borrow(), ["collections", "features"]);

    cache
        .update::<Infallible>(
            &terminal,
            record(
                "5",
                "Clinton",
                WsfTerminalCoordinatePresence::Absent,
                WsfTerminalCoordinatePresence::Value(-122.3),
            ),
        )
        .expect("publish invalid coordinate");
    // feature failure must precede integrity when the underlying collection read succeeded
    for (collection_available, feature_available, failure, expected_trace) in [
        (
            true,
            true,
            SnapshotLoadFailure::Integrity,
            &["collections", "features"][..],
        ),
        (
            true,
            false,
            SnapshotLoadFailure::Unavailable,
            &["collections", "features"][..],
        ),
        (
            false,
            true,
            SnapshotLoadFailure::Unavailable,
            &["collections"][..],
        ),
    ] {
        let services = ActualHomeServices {
            cache: &cache,
            collection_available,
            feature_available,
            trace: RefCell::new(Vec::new()),
        };
        assert_eq!(
            load_home_route_snapshot(request, Some(ad()), &services),
            Err(failure)
        );
        assert_eq!(services.trace.borrow().as_slice(), expected_trace);
    }
}

/// The home source captures the actual terminal revision before actual content and feature reads.
#[test]
fn actual_home_services_capture_directory_before_content() {
    use crate::persistence::{
        public_content_sql::tests::fixture_content_from_sql_owner,
        public_feature_sql::tests::fixture_leaderboards_enabled_from_sql_owner,
    };

    let mut cache = WsfRefreshTerminalCache::new();
    let terminal = insert(
        &mut cache,
        record(
            "5",
            "Original Clinton",
            WsfTerminalCoordinatePresence::Value(47.9),
            WsfTerminalCoordinatePresence::Value(-122.3),
        ),
    );
    let docks = BTreeMap::new();
    let trace = RefCell::new(Vec::new());
    let services = LiveHomeSnapshotServices::new(
        &cache,
        &docks,
        || {
            trace.borrow_mut().push("content");
            cache
                .update::<Infallible>(
                    &terminal,
                    record(
                        "5",
                        "New Clinton",
                        WsfTerminalCoordinatePresence::Value(47.9),
                        WsfTerminalCoordinatePresence::Value(-122.3),
                    ),
                )
                .expect("later terminal revision");
            Ok::<_, Infallible>(fixture_content_from_sql_owner())
        },
        || {
            trace.borrow_mut().push("feature");
            Ok::<_, Infallible>(fixture_leaderboards_enabled_from_sql_owner(true))
        },
    );
    let collections = services
        .read_home_collections()
        .expect("actual owned group");
    assert!(
        services
            .read_home_leaderboards_enabled()
            .expect("actual feature")
    );
    collections
        .with_public_values(|values| {
            assert_eq!(values.terminals[0].name, "Original Clinton");
            assert_eq!(
                values
                    .notices
                    .announcements
                    .iter()
                    .map(|notice| notice.id)
                    .collect::<Vec<_>>(),
                ["b", "a"]
            );
        })
        .expect("detached original publication");
    assert_eq!(terminal.publication().record.name, "New Clinton");
    assert_eq!(&*trace.borrow(), &["content", "feature"]);

    // malformed retained directory data still settles content and then feature before final integrity
    cache
        .update::<Infallible>(
            &terminal,
            record(
                "5",
                "Invalid Clinton",
                WsfTerminalCoordinatePresence::Absent,
                WsfTerminalCoordinatePresence::Value(-122.3),
            ),
        )
        .expect("later malformed revision");
    let plan = PublicDocumentPlan {
        host: HostProfile::FerryFyi,
        matched: match_public_ssr_route(
            ParsedPublicUrl {
                hostname: "ferry.fyi",
                pathname: "/",
                raw_search: "",
            },
            None,
        )
        .expect("home"),
        ad_placement_binding: Some(CanonicalAdPlacementBinding {
            placement_key: String::from("home"),
            route_identity: CanonicalAdRouteIdentity {
                arrival_terminal_id: None,
                canonical_path: String::from("/"),
                departure_terminal_id: None,
                route_id: "home",
            },
        }),
    };
    // vary only the actual source outcome; the feature read remains later than content
    for (content_fail, feature_fail, expected, expected_trace) in [
        (
            false,
            false,
            SnapshotLoadFailure::Integrity,
            &["content", "feature"][..],
        ),
        (
            false,
            true,
            SnapshotLoadFailure::Unavailable,
            &["content", "feature"][..],
        ),
        (
            true,
            false,
            SnapshotLoadFailure::Unavailable,
            &["content"][..],
        ),
    ] {
        let trace = RefCell::new(Vec::new());
        let services = LiveHomeSnapshotServices::new(
            &cache,
            &docks,
            || {
                trace.borrow_mut().push("content");
                if content_fail {
                    return Err(());
                }
                Ok(fixture_content_from_sql_owner())
            },
            || {
                trace.borrow_mut().push("feature");
                if feature_fail {
                    return Err(());
                }
                Ok(fixture_leaderboards_enabled_from_sql_owner(true))
            },
        );
        assert_eq!(
            load_home_route_snapshot(
                SnapshotLoad {
                    selected: DocumentLoad::Public(&plan),
                    canonical_url: "https://ferry.fyi/",
                    rendered_at_ms: 1_775_000_000_000
                },
                Some(EffectiveAdServingBinding {
                    canonical: plan.ad_placement_binding.as_ref().expect("held binding"),
                    creative: None,
                    fingerprint: "actual-home"
                }),
                &services
            ),
            Err(expected)
        );
        assert_eq!(&*trace.borrow(), expected_trace);
    }
}
