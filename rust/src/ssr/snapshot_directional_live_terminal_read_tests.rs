use std::{convert::Infallible, rc::Rc};

use super::super::snapshot_terminal_projection::TerminalProjectionSource;
use super::*;
use crate::jobs::{
    wsf_bulletin_cache::{
        WsfBulletinCache, WsfBulletinHandle, WsfBulletinInput, WsfBulletinNormalizationAuthority,
    },
    wsf_camera_model_cache::WsfCameraHandle,
    wsf_terminal_cache_effects::WsfRefreshTerminalHandle,
    wsf_terminal_model_cache::{
        WsfTerminalOverrideAuthority, WsfTerminalOverrideProjection, WsfTerminalStaticOverride,
    },
    wsf_terminal_refresh::{
        TerminalAddressRecord, TerminalCacheRecord, TerminalInfoRecord,
        WsfTerminalCoordinatePresence, WsfTerminalLocationOrder, WsfTerminalTextPresence,
    },
};

/// Record exact live route-prefix lookups while keeping unused URL semantics inert.
#[derive(Clone)]
struct BulletinAuthority {
    aliases: Rc<RefCell<Vec<String>>>,
}

impl WsfBulletinNormalizationAuthority for BulletinAuthority {
    type HtmlError = Infallible;
    type ParsedUrl = String;

    /// Return already-reviewed fixture HTML unchanged.
    fn html_to_text(&mut self, html: &str) -> Result<String, Self::HtmlError> {
        Ok(html.to_owned())
    }

    /// Record every route-prefix alias in source order.
    fn terminal_abbreviation(&mut self, alias: &str) -> Option<String> {
        self.aliases.borrow_mut().push(alias.to_owned());
        Some(alias.to_owned())
    }

    /// Keep fixture bulletin URLs outside canonical terminal rewriting.
    fn static_terminal_slug(&mut self, _terminal_id: &str) -> Option<String> {
        None
    }

    /// Keep fixture bulletin URLs outside WHATWG parsing.
    fn parse_whatwg_url(&mut self, _url: &str, _base: &str) -> Option<Self::ParsedUrl> {
        None
    }

    /// Return no unused fixture hostname.
    fn whatwg_hostname(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// Return no unused fixture pathname.
    fn whatwg_pathname(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// Return no unused fixture query.
    fn whatwg_search(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// Return no unused fixture fragment.
    fn whatwg_hash(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// Retain the unused fixture pathname mutation.
    fn set_whatwg_pathname(&mut self, parsed: &mut Self::ParsedUrl, pathname: &str) {
        *parsed = pathname.to_owned();
    }

    /// Clone the unused fixture URL.
    fn whatwg_href(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.clone()
    }

    /// Reject every unused fixture public host.
    fn is_ferry_fyi_public_host(&mut self, _hostname: &str) -> bool {
        false
    }
}

/// Attach deterministic SSR static fields except for one requested gap.
struct StaticAuthority {
    missing_id: Option<String>,
}

impl WsfTerminalOverrideAuthority<WsfBulletinHandle, WsfCameraHandle> for StaticAuthority {
    type Error = Infallible;

    /// Preserve the record while publishing the fixture's public static values.
    fn terminal_override(
        &mut self,
        terminal_id: &str,
        record: Rc<TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle>>,
    ) -> Result<
        Option<WsfTerminalOverrideProjection<WsfBulletinHandle, WsfCameraHandle>>,
        Self::Error,
    > {
        // one deliberate missing override exercises typed projection integrity.
        if self.missing_id.as_deref() == Some(terminal_id) {
            return Ok(None);
        }
        Ok(Some(WsfTerminalOverrideProjection {
            record,
            static_data: WsfTerminalStaticOverride {
                aliases: Vec::new(),
                popularity: 0.5,
                slug: format!("terminal-{terminal_id}"),
                vessel_watch_url: format!("https://vessels.test/{terminal_id}"),
            },
        }))
    }
}

/// Build one included bulletin whose route alias is observed again during projection.
fn bulletin(
    terminal_id: &str,
    abbreviation: &str,
    authority: &mut BulletinAuthority,
) -> WsfBulletinHandle {
    WsfBulletinCache::default()
        .get_or_update(
            &WsfBulletinInput {
                body_html: "<p>Held</p>".to_owned(),
                body_text: Some("Held".to_owned()),
                date: 1_785_000_000.0,
                terminal_id: terminal_id.to_owned(),
                title: format!("{abbreviation} - Alert - Held"),
                url: None,
            },
            authority,
        )
        .expect("fixture bulletin")
        .bulletin
}

/// Build one complete provider terminal without unrelated child models.
fn record(
    id: &str,
    abbreviation: &str,
    name: &str,
    bulletins: Vec<WsfBulletinHandle>,
) -> TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle> {
    TerminalCacheRecord {
        abbreviation: abbreviation.to_owned(),
        bulletins,
        cameras: Vec::new(),
        has_elevator: false,
        has_food: false,
        has_overhead_loading: false,
        has_restroom: false,
        has_waiting_room: false,
        id: id.to_owned(),
        info: TerminalInfoRecord {
            ada: WsfTerminalTextPresence::Absent,
            airport: String::new(),
            bicycle: WsfTerminalTextPresence::Absent,
            construction: WsfTerminalTextPresence::Absent,
            food: WsfTerminalTextPresence::Absent,
            lost: WsfTerminalTextPresence::Absent,
            motorcycle: WsfTerminalTextPresence::Absent,
            parking: String::new(),
            security: WsfTerminalTextPresence::Absent,
            train: WsfTerminalTextPresence::Absent,
            truck: WsfTerminalTextPresence::Absent,
        },
        latitude: WsfTerminalCoordinatePresence::Value(47.9),
        location_address: TerminalAddressRecord {
            city: WsfTerminalTextPresence::Null,
            line_one: WsfTerminalTextPresence::Null,
            line_two: WsfTerminalTextPresence::Null,
            state: WsfTerminalTextPresence::Null,
            zip: WsfTerminalTextPresence::Null,
        },
        location_link: WsfTerminalTextPresence::Null,
        location_order: WsfTerminalLocationOrder::Provider,
        longitude: WsfTerminalCoordinatePresence::Value(-122.3),
        name: name.to_owned(),
        terminal_url: format!("https://terminals.test/{id}"),
        wait_times: Vec::new(),
    }
}

struct Fixture {
    aliases: Rc<RefCell<Vec<String>>>,
    authority: BulletinAuthority,
    cache: WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    mukilteo: WsfRefreshTerminalHandle<WsfRouteStaticMetadata>,
}

/// Build the exact top-level directory plus root-retained mate payloads.
fn fixture(missing_id: Option<&str>) -> Fixture {
    fixture_with_cameras(missing_id, Vec::new())
}

/// Retain actual camera publications in the departure record before linking mates.
fn fixture_with_cameras(missing_id: Option<&str>, cameras: Vec<WsfCameraHandle>) -> Fixture {
    let aliases = Rc::new(RefCell::new(Vec::new()));
    let mut authority = BulletinAuthority {
        aliases: Rc::clone(&aliases),
    };
    let mut static_authority = StaticAuthority {
        missing_id: missing_id.map(str::to_owned),
    };
    let mut cache = WsfRefreshTerminalCache::new();
    let clinton_bulletin = bulletin("5", "CLI", &mut authority);
    let mukilteo_bulletin = bulletin("14", "MUK", &mut authority);
    let mut clinton_record = record("5", "CLI", "Clinton", vec![clinton_bulletin]);
    clinton_record.cameras = cameras;
    let clinton = cache
        .get_or_create(clinton_record, &mut static_authority)
        .expect("Clinton")
        .terminal;
    let mukilteo = cache
        .get_or_create(
            record("14", "MUK", "Mukilteo", vec![mukilteo_bulletin]),
            &mut static_authority,
        )
        .expect("Mukilteo")
        .terminal;
    let seattle = cache
        .get_or_create(
            record("7", "SEA", "Seattle", Vec::new()),
            &mut static_authority,
        )
        .expect("Seattle")
        .terminal;
    cache.link(&mukilteo, Vec::new(), Vec::new());
    cache.link(&seattle, Vec::new(), Vec::new());
    cache.link(
        &clinton,
        vec![mukilteo.payload_handle(), seattle.payload_handle()],
        Vec::new(),
    );
    aliases.borrow_mut().clear();
    Fixture {
        aliases,
        authority,
        cache,
        mukilteo,
    }
}

/// Supply public dock overrides for both implicit endpoints.
fn docks() -> BTreeMap<String, TerminalPoint> {
    BTreeMap::from([
        (
            "5".to_owned(),
            TerminalPoint {
                latitude: 47.98,
                longitude: -122.35,
            },
        ),
        (
            "14".to_owned(),
            TerminalPoint {
                latitude: 47.95,
                longitude: -122.30,
            },
        ),
    ])
}

/// Implicit selection borrows the first top-level mate and builds mate before terminal.
#[test]
fn selects_implicit_mate_with_docks_and_source_order() {
    let fixture = fixture(None);
    let docks = docks();
    let directory = DirectionalLiveTerminalRead::new(&fixture.cache, &docks, fixture.authority);
    let selected = directory
        .try_with_selected(
            DirectionalScheduleSelectionRequest {
                mate_slug: None,
                terminal_slug: "clinton",
            },
            |selected| {
                (
                    selected.mate.identity().id.to_owned(),
                    selected.terminal.identity().id.to_owned(),
                    match selected.mate {
                        TerminalProjectionSource::Complete(input) => input.location.latitude,
                        TerminalProjectionSource::DeferredIntegrity(_) => {
                            panic!("complete mate fixture")
                        }
                    },
                    match selected.terminal {
                        TerminalProjectionSource::Complete(input) => input.location.longitude,
                        TerminalProjectionSource::DeferredIntegrity(_) => {
                            panic!("complete terminal fixture")
                        }
                    },
                )
            },
        )
        .expect("live read")
        .expect("selected pair");

    assert_eq!(selected, ("14".to_owned(), "5".to_owned(), 47.95, -122.35));
    assert_eq!(&*fixture.aliases.borrow(), &["MUK", "CLI"]);
}

/// Explicit canonical selection and later child updates use the current top-level publication.
#[test]
fn selects_explicit_mate_and_observes_late_child_update() {
    let fixture = fixture(None);
    fixture
        .cache
        .update::<Infallible>(
            &fixture.mukilteo,
            record("14", "MUK", "Mukilteo Updated", Vec::new()),
        )
        .expect("late mate update");
    let docks = docks();
    let directory = DirectionalLiveTerminalRead::new(&fixture.cache, &docks, fixture.authority);
    let explicit = directory
        .try_with_selected(
            DirectionalScheduleSelectionRequest {
                mate_slug: Some("seattle"),
                terminal_slug: "clinton",
            },
            |selected| selected.mate.identity().id.to_owned(),
        )
        .expect("explicit read");
    let implicit = directory
        .try_with_selected(
            DirectionalScheduleSelectionRequest {
                mate_slug: None,
                terminal_slug: "clinton",
            },
            |selected| selected.mate.identity().name.to_owned(),
        )
        .expect("implicit read");

    assert_eq!(explicit, Some("7".to_owned()));
    assert_eq!(implicit, Some("Mukilteo Updated".to_owned()));
}

/// Off-catalog, absent, and purged top-level identities remain ordinary missing selections.
#[test]
fn distinguishes_missing_selection_from_retained_nested_mate() {
    let mut fixture = fixture(None);
    fixture.cache.purge("14").expect("purged top-level mate");
    let docks = docks();
    let directory = DirectionalLiveTerminalRead::new(&fixture.cache, &docks, fixture.authority);

    // each miss returns before invoking the selected-pair callback.
    for request in [
        DirectionalScheduleSelectionRequest {
            mate_slug: None,
            terminal_slug: "clinton",
        },
        DirectionalScheduleSelectionRequest {
            mate_slug: Some("not-a-terminal"),
            terminal_slug: "clinton",
        },
        DirectionalScheduleSelectionRequest {
            mate_slug: None,
            terminal_slug: "not-a-terminal",
        },
    ] {
        let result = directory
            .try_with_selected(request, |_| panic!("missing selection callback"))
            .expect("ordinary missing result");
        assert_eq!(result, None);
    }
}

/// Missing static source remains deferred rather than becoming a read failure or fake value.
#[test]
fn defers_projection_integrity_failure() {
    let fixture = fixture(Some("5"));
    let docks = docks();
    let directory = DirectionalLiveTerminalRead::new(&fixture.cache, &docks, fixture.authority);
    let request = DirectionalScheduleSelectionRequest {
        mate_slug: None,
        terminal_slug: "clinton",
    };
    let detailed = directory.try_with_selected(request, |selected| {
        matches!(
            selected.terminal,
            TerminalProjectionSource::DeferredIntegrity(input)
                if input.identity.id == "5"
        )
    });
    assert_eq!(detailed, Ok(Some(true)));
    let classified = DirectionalScheduleTerminalRead::with_selected(&directory, request, |_| ());
    assert_eq!(classified, Ok(Some(())));
}

/// Reentrant authority custody is unavailable rather than missing or malformed source.
#[test]
fn classifies_authority_contention_as_source_unavailable() {
    let fixture = fixture(None);
    let docks = docks();
    let directory = DirectionalLiveTerminalRead::new(&fixture.cache, &docks, fixture.authority);
    let _borrow = directory.bulletin_authority.borrow_mut();
    let request = DirectionalScheduleSelectionRequest {
        mate_slug: None,
        terminal_slug: "clinton",
    };

    assert_eq!(
        directory.try_with_selected(request, |_| ()),
        Err(DirectionalLiveTerminalReadError::AuthorityBorrowed)
    );
    assert_eq!(
        DirectionalScheduleTerminalRead::with_selected(&directory, request, |_| ()),
        Err(DirectionalScheduleTerminalReadFailure::SourceUnavailable)
    );
}

/// Use the actual owned source result and cache through both held notice-only loaders.
#[test]
fn actual_owned_content_and_terminal_cache_feed_both_notice_loaders() {
    use std::cell::Cell;

    use super::super::{
        canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity},
        document_admission::PublicDocumentPlan,
        document_cache::HostProfile,
        document_cache_fill::EffectiveAdServingBinding,
        document_render::{DocumentLoad, SnapshotLoad, SnapshotLoadFailure},
        route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route},
        snapshot_directional_alert_loader::load_directional_alert_snapshot,
        snapshot_live_directional_notices::LiveDirectionalNoticeServices,
        snapshot_terminal_details_loader::load_terminal_details_snapshot,
        snapshot_terminal_projection::HtmlToPlainTextOptions,
    };
    use crate::persistence::public_content_sql::tests::fixture_content_from_sql_owner;

    // each route invokes the actual cache and an owned content result only after admission
    for (path, terminal_details) in [
        ("/clinton/mukilteo/alerts", false),
        ("/clinton/terminal", true),
    ] {
        // final shape rejection follows source notice failure rather than masking it
        for (missing, fail_content, expected) in [
            (None, false, Ok(())),
            (Some("5"), false, Err(SnapshotLoadFailure::Integrity)),
            (Some("5"), true, Err(SnapshotLoadFailure::Unavailable)),
        ] {
            let fixture = fixture(missing);
            let docks = docks();
            let notices = Cell::new(0);
            let services = LiveDirectionalNoticeServices::new(
                &fixture.cache,
                &docks,
                || fixture.authority.clone(),
                || {
                    notices.set(notices.get() + 1);
                    assert_eq!(&*fixture.aliases.borrow(), &["MUK", "CLI"]);
                    // reject only the explicitly selected real content effect
                    if fail_content {
                        return Err(());
                    }
                    Ok(fixture_content_from_sql_owner())
                },
                |html: &str, _options: HtmlToPlainTextOptions| Ok::<_, Infallible>(html.to_owned()),
            );
            let matched = match_public_ssr_route(
                ParsedPublicUrl {
                    hostname: "ferry.fyi",
                    pathname: path,
                    raw_search: "",
                },
                Some(StaticTerminalResolver),
            )
            .expect("canonical public route");
            let placement = terminal_details.then(|| CanonicalAdPlacementBinding {
                placement_key: String::from("terminal--5--14"),
                route_identity: CanonicalAdRouteIdentity {
                    departure_terminal_id: Some(String::from("5")),
                    arrival_terminal_id: Some(String::from("14")),
                    canonical_path: matched.canonical_path.clone(),
                    route_id: matched.route.id,
                },
            });
            let plan = PublicDocumentPlan {
                ad_placement_binding: placement,
                host: HostProfile::FerryFyi,
                matched,
            };
            let url = format!("https://ferry.fyi{path}");
            let request = SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: &url,
                rendered_at_ms: 1_775_000_000_000,
            };
            // retain exact injected ad custody only for the terminal-details route
            let outcome = if terminal_details {
                load_terminal_details_snapshot(
                    request,
                    Some(EffectiveAdServingBinding {
                        canonical: plan.ad_placement_binding.as_ref().expect("binding"),
                        creative: None,
                        fingerprint: "actual-terminal-notices",
                    }),
                    &services,
                )
            } else {
                load_directional_alert_snapshot(request, &services)
            };
            assert_eq!(
                outcome.map(|_| ()),
                expected,
                "{path}, {missing:?}, {fail_content}"
            );
            assert_eq!(notices.get(), 1);
        }
    }
}

/// Compose the actual camera model, terminal read, frame tracker and owned content through the loader.
#[test]
fn actual_camera_route_uses_raw_model_ids_and_real_group_results() {
    use super::super::{
        canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity},
        document_admission::PublicDocumentPlan,
        document_cache::HostProfile,
        document_cache_fill::EffectiveAdServingBinding,
        document_render::{DocumentLoad, SnapshotLoad, SnapshotLoadFailure},
        route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route},
        snapshot_actual_camera_group::ActualCameraRouteGroup,
        snapshot_actual_camera_services::{ActualCameraRouteEffects, ActualCameraRouteServices},
        snapshot_camera_route_loader::{
            CameraRoutePendingReads, CameraRouteSettlement, load_camera_route_snapshot,
        },
        snapshot_terminal_projection::HtmlToPlainTextOptions,
    };
    use crate::{
        api::public_content_read::PublicContent,
        jobs::{
            camera_frame_status_tracker::{
                CameraFrameDateParseBoundary, CameraFrameHeadHeaders, CameraFrameHeadObservation,
                CameraFrameHeadOutcome, CameraFrameStatusTracker,
            },
            public_camera_frame_service::{
                PublicCameraFrameServiceObservation, PublicCameraFrameServiceStart,
            },
            wsf_camera_frame_model_source::{
                WsfCameraFrameModelClock, begin_wsf_camera_frame_model_service,
            },
            wsf_camera_model_cache::{WsfCameraModelCache, WsfCameraOverrideAuthority},
            wsf_camera_refresh::{
                CameraImageRecord, CameraLocationRecord, CameraRefreshRecord,
                ConfiguredCameraRecord, WsfCameraRecord,
            },
        },
        persistence::public_content_sql::tests::fixture_content_from_sql_owner,
    };

    struct NoOverrides;
    impl WsfCameraOverrideAuthority for NoOverrides {
        type Error = Infallible;
        /// Preserve the actual configured camera fields.
        fn camera_override(
            &mut self,
            _: &str,
        ) -> Result<Option<ConfiguredCameraRecord>, Self::Error> {
            Ok(None)
        }
    }
    struct Clock;
    impl WsfCameraFrameModelClock for Clock {
        /// Sample the fixed request clock for every known model.
        fn now_ms(&mut self) -> i64 {
            1_775_000_000_000
        }
    }
    struct NoDates;
    impl CameraFrameDateParseBoundary for NoDates {
        /// The synthetic response does not carry a last-modified date.
        fn observed_milliseconds(&self, _: &str) -> Option<i64> {
            None
        }
    }
    struct Effects<'a> {
        authority: BulletinAuthority,
        cameras: &'a WsfCameraModelCache,
        tracker: RefCell<CameraFrameStatusTracker>,
        trace: &'a RefCell<Vec<&'static str>>,
    }
    impl ActualCameraRouteEffects for Effects<'_> {
        type Authority = BulletinAuthority;
        type FramesRead = PublicCameraFrameServiceStart;
        type NoticesRead = PublicContent;
        type FailedDrain = Infallible;
        type Error = Infallible;
        /// Retain the actual raw terminal authority after admission.
        fn terminal_authority(&self) -> Result<Self::Authority, Self::Error> {
            self.trace.borrow_mut().push("directory");
            Ok(self.authority.clone())
        }
        /// Start the actual model frame owner without observing HEAD results yet.
        fn start_camera_frames(&self, ids: Vec<String>) -> Self::FramesRead {
            assert_eq!(ids, ["camera-b", "camera-a"]);
            self.trace.borrow_mut().push("frames");
            begin_wsf_camera_frame_model_service(
                &mut self.tracker.borrow_mut(),
                &ids,
                self.cameras,
                &mut Clock,
            )
            .expect("actual frame source")
        }
        /// Read the actual prepared-SQL public content result before group settlement.
        fn start_notices(&self) -> Self::NoticesRead {
            self.trace.borrow_mut().push("notices");
            fixture_content_from_sql_owner()
        }
        /// Observe the held commands in reverse order without performing transport work.
        fn settle(
            &self,
            pending: CameraRoutePendingReads<Self::FramesRead, Self::NoticesRead>,
        ) -> CameraRouteSettlement<ActualCameraRouteGroup, Self::FailedDrain> {
            self.trace.borrow_mut().push("settle");
            let PublicCameraFrameServiceStart::Pending { commands, mut read } = pending.frames
            else {
                panic!("initial frame source must remain pending");
            };
            let mut result = None;
            // deliver exact command observations after both sources have started
            for command in commands.into_iter().rev() {
                let CameraFrameHeadObservation::Published(publication) =
                    self.tracker.borrow_mut().observe_head(
                        command,
                        CameraFrameHeadOutcome::Response {
                            status: 200,
                            headers: CameraFrameHeadHeaders::default(),
                        },
                        &NoDates,
                    )
                else {
                    panic!("held command")
                };
                match read.observe_publication(&publication) {
                    PublicCameraFrameServiceObservation::Pending => {}
                    PublicCameraFrameServiceObservation::Completed(value) => result = Some(value),
                    _ => panic!("exact tracker observation"),
                }
            }
            let frames = result.expect("completed frame source");
            assert_eq!(frames.ordered_camera_ids(), ["camera-b", "camera-a"]);
            CameraRouteSettlement::Complete(ActualCameraRouteGroup {
                frames,
                notices: pending.notices,
            })
        }
        /// The successful actual frame fixture has no failed survivor.
        fn retain_failed_group(&self, drain: Self::FailedDrain) {
            match drain {}
        }
        /// Keep the already reviewed HTML field conversion inside the original effect boundary.
        fn html_to_plain_text(
            &self,
            html: &str,
            _: HtmlToPlainTextOptions,
        ) -> Result<String, Self::Error> {
            Ok(html.to_owned())
        }
    }

    let mut cameras = WsfCameraModelCache::new();
    let mut handles = Vec::new();
    // use complete live camera records in nonnumeric source order
    for (index, id) in ["camera-b", "camera-a"].into_iter().enumerate() {
        let camera = cameras
            .get_or_create(
                CameraRefreshRecord::Wsf(WsfCameraRecord {
                    car_capacity: None,
                    cars_to_boat: None,
                    id: id.to_owned(),
                    image: CameraImageRecord {
                        height: 480.0,
                        url: format!("https://frames.test/{id}.jpg"),
                        width: 640.0,
                    },
                    is_active: true,
                    location: CameraLocationRecord {
                        latitude: 47.9,
                        longitude: -122.3,
                    },
                    order_from_terminal: (index + 1) as i64,
                    owner: None,
                    terminal_id: String::from("5"),
                    title: String::from("Holding lanes"),
                }),
                &mut NoOverrides,
            )
            .expect("actual camera model")
            .camera;
        handles.push(camera);
    }
    // the same frame requests must settle even when terminal static shape fails at final validation
    for (missing, expected) in [
        (None, Ok(())),
        (Some("5"), Err(SnapshotLoadFailure::Integrity)),
    ] {
        let fixture = fixture_with_cameras(missing, handles.clone());
        let docks = docks();
        let trace = RefCell::new(Vec::new());
        let services = ActualCameraRouteServices::new(
            &fixture.cache,
            &docks,
            Effects {
                authority: fixture.authority.clone(),
                cameras: &cameras,
                tracker: RefCell::new(CameraFrameStatusTracker::new()),
                trace: &trace,
            },
        );
        let path = "/clinton/mukilteo/cameras";
        let matched = match_public_ssr_route(
            ParsedPublicUrl {
                hostname: "ferry.fyi",
                pathname: path,
                raw_search: "",
            },
            Some(StaticTerminalResolver),
        )
        .expect("explicit camera route");
        let plan = PublicDocumentPlan {
            ad_placement_binding: Some(CanonicalAdPlacementBinding {
                placement_key: String::from("cameras--5--14"),
                route_identity: CanonicalAdRouteIdentity {
                    arrival_terminal_id: Some(String::from("14")),
                    departure_terminal_id: Some(String::from("5")),
                    canonical_path: matched.canonical_path.clone(),
                    route_id: matched.route.id,
                },
            }),
            host: HostProfile::FerryFyi,
            matched,
        };
        let absolute = format!("https://ferry.fyi{path}");
        let outcome = load_camera_route_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: &absolute,
                rendered_at_ms: 1_775_000_000_000,
            },
            Some(EffectiveAdServingBinding {
                canonical: plan.ad_placement_binding.as_ref().expect("camera binding"),
                creative: None,
                fingerprint: "actual-camera",
            }),
            &services,
        );
        assert_eq!(outcome.map(|_| ()), expected);
        assert_eq!(
            &*trace.borrow(),
            &["directory", "frames", "notices", "settle"]
        );
    }
}

/// Bind the actual selected terminal label and privacy-filtered service result in a detail document.
#[test]
fn actual_leaderboard_detail_uses_live_entity_and_owned_result() {
    use super::super::{
        document_admission::PublicDocumentPlan,
        document_cache::HostProfile,
        document_render::{DocumentLoad, SnapshotLoad},
        route_match::{ParsedPublicUrl, match_public_ssr_route},
        snapshot_leaderboard_loader::load_leaderboard_snapshot,
        snapshot_live_leaderboard_services::LiveLeaderboardSnapshotServices,
    };
    use crate::{
        api::leaderboards::{
            PublicLeaderboardKind, PublicLeaderboardRow, assemble_public_leaderboard,
        },
        contract::LeaderboardPeriod,
        jobs::wsf_vessel_model_cache::WsfVesselModelCache,
        persistence::public_content_sql::tests::fixture_content_from_sql_owner,
    };
    use std::collections::BTreeSet;
    let fixture = fixture(None);
    let vessels = WsfVesselModelCache::new().read_view();
    let trace = RefCell::new(Vec::new());
    let services = LiveLeaderboardSnapshotServices::new(
        &fixture.cache,
        &vessels,
        || {
            trace.borrow_mut().push("feature");
            Ok::<_, ()>(true)
        },
        || {
            trace.borrow_mut().push("content");
            Ok::<_, ()>(fixture_content_from_sql_owner())
        },
        |request: crate::api::leaderboards::PublicLeaderboardReadRequest| {
            assert_eq!(request.entity_id, "5");
            assert_eq!(request.kind, PublicLeaderboardKind::Terminal);
            assert_eq!(request.period, LeaderboardPeriod::All);
            trace.borrow_mut().push("leaderboard");
            Ok::<_, ()>(assemble_public_leaderboard(
                request,
                vec![PublicLeaderboardRow {
                    score: 4.0,
                    subject: String::from("fixture-rider"),
                }],
                Vec::new(),
                &BTreeSet::new(),
            ))
        },
    );
    let path = "/leaderboards/terminals/5";
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search: "",
        },
        None,
    )
    .expect("terminal leaderboard route");
    let plan = PublicDocumentPlan {
        ad_placement_binding: None,
        host: HostProfile::FerryFyi,
        matched,
    };
    let absolute = format!("https://ferry.fyi{path}");
    assert!(
        load_leaderboard_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: &absolute,
                rendered_at_ms: 1_775_000_000_000
            },
            &services,
        )
        .is_ok()
    );
    assert_eq!(&*trace.borrow(), &["feature", "content", "leaderboard"]);
}

/// Exercise actual passive schedule results and owned notices through schedule and map loaders.
#[test]
fn actual_directional_schedule_and_map_use_the_passive_service_owner() {
    use super::super::{
        canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity},
        document_admission::PublicDocumentPlan,
        document_cache::HostProfile,
        document_cache_fill::EffectiveAdServingBinding,
        document_render::{DocumentLoad, SnapshotLoad},
        route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route},
        snapshot_actual_directional_schedule_group::ActualDirectionalScheduleGroup,
        snapshot_actual_directional_services::{
            ActualDirectionalScheduleEffects, ActualDirectionalScheduleServices,
            ActualRouteMapEffects, ActualRouteMapServices, OwnedPassiveScheduleRequest,
        },
        snapshot_directional_schedule_loader::{
            DirectionalSchedulePendingReads, DirectionalScheduleSettlement,
            load_directional_schedule_snapshot,
        },
        snapshot_route_map_loader::load_route_map_snapshot,
        snapshot_terminal_projection::HtmlToPlainTextOptions,
    };
    use crate::{
        api::{
            public_content_read::PublicContent,
            public_schedule_service::{
                PublicScheduleCachePort, PublicScheduleInput, PublicSchedulePassivePort,
                PublicScheduleService, PublicScheduleServiceResult,
            },
        },
        contract::{Vessel, WsfStatus},
        jobs::{
            forecast_public_named_zone::{PublicForecastNamedZoneError, PublicForecastNamedZones},
            public_schedule_historical_read::{
                PublicHistoricalCrossing, PublicScheduleHistoricalPort,
                PublicScheduleHistoricalQuery,
            },
            wsf_public_schedule_record::WsfPublicScheduleRecord,
            wsf_vessel_model_cache::WsfVesselModelCache,
        },
        persistence::public_content_sql::tests::fixture_content_from_sql_owner,
    };
    use std::{
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    struct CacheHit(Rc<WsfPublicScheduleRecord>);
    impl PublicScheduleCachePort for CacheHit {
        type LiveHandle = Rc<WsfPublicScheduleRecord>;
        type LiveSnapshot = Rc<WsfPublicScheduleRecord>;
        /// Return the exact actual held record and prove its cache key.
        fn cached_schedule(&mut self, key: &str) -> Option<Self::LiveHandle> {
            assert_eq!(self.0.key, key);
            Some(Rc::clone(&self.0))
        }
        /// Retain the live publication without copying the schedule.
        fn project_live_schedule(&mut self, original: &Self::LiveHandle) -> Self::LiveSnapshot {
            Rc::clone(original)
        }
        /// Sample a fixed service response timestamp.
        fn now_milliseconds(&mut self) -> f64 {
            1_775_000_000_000.0
        }
    }
    impl PublicScheduleHistoricalPort for CacheHit {
        type Error = Infallible;
        /// A live cache hit must not query persisted rows.
        async fn read_ordered_public_crossings<'a>(
            &'a mut self,
            _: PublicScheduleHistoricalQuery<'a>,
        ) -> Result<Vec<PublicHistoricalCrossing>, Self::Error> {
            panic!("live passive cache hit")
        }
        /// A live cache hit must not resolve historical vessels.
        fn cached_historical_vessel(&mut self, _: &str) -> Option<Vessel> {
            panic!("live passive cache hit")
        }
        /// A live cache hit must not format historical WUIDs.
        fn historical_wuid(&mut self, _: f64) -> Result<String, Self::Error> {
            panic!("live passive cache hit")
        }
    }
    impl PublicForecastNamedZones for CacheHit {
        /// A live cache hit must not sample named calendars.
        fn offset_seconds(
            &mut self,
            _: &str,
            _: i64,
        ) -> Result<Option<i32>, PublicForecastNamedZoneError> {
            panic!("live passive cache hit")
        }
    }
    impl PublicSchedulePassivePort for CacheHit {
        /// A live cache hit must not inspect readiness.
        fn core_ready(&mut self) -> bool {
            panic!("live passive cache hit")
        }
    }

    type ScheduleResult = PublicScheduleServiceResult<Rc<WsfPublicScheduleRecord>>;
    struct Effects<'a> {
        authority: BulletinAuthority,
        service: &'a PublicScheduleService,
        trace: &'a RefCell<Vec<String>>,
    }
    impl Effects<'_> {
        /// Execute the actual passive owner against one retained live publication.
        fn passive(&self, input: PublicScheduleInput<'_>) -> ScheduleResult {
            assert_eq!((input.departing_id, input.arriving_id), ("5", "14"));
            self.trace
                .borrow_mut()
                .push(format!("schedule:{}", input.date));
            let mut port = CacheHit(Rc::new(WsfPublicScheduleRecord {
                date: input.date.to_owned(),
                key: input.schedule_key(),
                mate_id: input.arriving_id.to_owned(),
                terminal_id: input.departing_id.to_owned(),
                slots: Vec::new(),
                source_updated_at: Some(Some(1_775_000_000.0)),
                forecast_source_updated_at: None,
                valid_range: None,
            }));
            match pin!(self.service.get_public_ssr_schedule(input, &mut port))
                .poll(&mut Context::from_waker(Waker::noop()))
            {
                Poll::Ready(Ok(result)) => result,
                _ => panic!("passive cache hit must settle without provider or timer"),
            }
        }
        /// Transfer the actual content owner result in source order.
        fn content(&self) -> PublicContent {
            self.trace.borrow_mut().push("notices".into());
            fixture_content_from_sql_owner()
        }
    }
    impl ActualDirectionalScheduleEffects for Effects<'_> {
        type Authority = BulletinAuthority;
        type ScheduleRead = ScheduleResult;
        type WsfRead = WsfStatus;
        type NoticesRead = PublicContent;
        type FailedDrain = Infallible;
        type Error = Infallible;
        /// Sample the actual directory once.
        fn terminal_authority(&self) -> Result<Self::Authority, Self::Error> {
            self.trace.borrow_mut().push("directory".into());
            Ok(self.authority.clone())
        }
        /// Start the canonical passive owner with the owned request.
        fn start_passive_schedule(
            &self,
            request: OwnedPassiveScheduleRequest,
        ) -> Self::ScheduleRead {
            self.passive(request.input())
        }
        /// Start public WSF status after both schedule operations.
        fn start_wsf(&self) -> Self::WsfRead {
            self.trace.borrow_mut().push("wsf".into());
            WsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: Some(false),
            }
        }
        /// Start actual notices after WSF status.
        fn start_notices(&self) -> Self::NoticesRead {
            self.content()
        }
        /// Observe both source results without rebuilding their payloads.
        fn settle(
            &self,
            pending: DirectionalSchedulePendingReads<
                Self::ScheduleRead,
                Self::WsfRead,
                Self::NoticesRead,
            >,
        ) -> DirectionalScheduleSettlement<ActualDirectionalScheduleGroup, Self::FailedDrain>
        {
            self.trace.borrow_mut().push("settle".into());
            DirectionalScheduleSettlement::Complete(ActualDirectionalScheduleGroup {
                current: pending.current,
                next: pending.next,
                wsf: pending.wsf,
                notices: pending.notices,
            })
        }
        /// The exact successful fixture has no failed survivor.
        fn retain_failed(&self, drain: Self::FailedDrain) {
            match drain {}
        }
        /// The fixed normal timestamps never require a near-clip offset.
        fn schedule_source_offset_minutes(&self, _: i64) -> Result<i32, Self::Error> {
            panic!("normal source timestamp")
        }
        /// Preserve the reviewed fixture HTML.
        fn html_to_plain_text(
            &self,
            html: &str,
            _: HtmlToPlainTextOptions,
        ) -> Result<String, Self::Error> {
            Ok(html.to_owned())
        }
    }
    impl ActualRouteMapEffects for Effects<'_> {
        type Authority = BulletinAuthority;
        type Error = Infallible;
        /// Reuse the same actual retained directory authority.
        fn terminal_authority(&self) -> Result<Self::Authority, Self::Error> {
            ActualDirectionalScheduleEffects::terminal_authority(self)
        }
        /// Read only the actual passive schedule owner.
        fn read_passive_schedule(
            &self,
            input: PublicScheduleInput<'_>,
        ) -> Result<ScheduleResult, Self::Error> {
            Ok(self.passive(input))
        }
        /// Read the actual content only after the map schedule.
        fn read_notices(&self) -> Result<PublicContent, Self::Error> {
            Ok(self.content())
        }
        /// Preserve the same reviewed converter.
        fn html_to_plain_text(
            &self,
            html: &str,
            options: HtmlToPlainTextOptions,
        ) -> Result<String, Self::Error> {
            ActualDirectionalScheduleEffects::html_to_plain_text(self, html, options)
        }
    }

    let fixture = fixture(None);
    let docks = docks();
    let owner = PublicScheduleService::default();
    let vessels = WsfVesselModelCache::new().read_view();
    // schedule has the held ad while the map has no ad or unrelated provider effects
    for (path, directional_schedule) in [
        ("/clinton/mukilteo", true),
        ("/clinton/mukilteo/map", false),
    ] {
        let trace = RefCell::new(Vec::new());
        let effects = Effects {
            authority: fixture.authority.clone(),
            service: &owner,
            trace: &trace,
        };
        let matched = match_public_ssr_route(
            ParsedPublicUrl {
                hostname: "ferry.fyi",
                pathname: path,
                raw_search: "",
            },
            Some(StaticTerminalResolver),
        )
        .expect("exact directional route");
        let plan = PublicDocumentPlan {
            ad_placement_binding: directional_schedule.then(|| CanonicalAdPlacementBinding {
                placement_key: String::from("schedule--5--14"),
                route_identity: CanonicalAdRouteIdentity {
                    arrival_terminal_id: Some(String::from("14")),
                    departure_terminal_id: Some(String::from("5")),
                    canonical_path: matched.canonical_path.clone(),
                    route_id: matched.route.id,
                },
            }),
            host: HostProfile::FerryFyi,
            matched,
        };
        let absolute = format!("https://ferry.fyi{path}");
        let request = SnapshotLoad {
            selected: DocumentLoad::Public(&plan),
            canonical_url: &absolute,
            rendered_at_ms: 1_775_000_000_000,
        };
        if directional_schedule {
            let services = ActualDirectionalScheduleServices::new(&fixture.cache, &docks, effects);
            assert!(
                load_directional_schedule_snapshot(
                    request,
                    Some(EffectiveAdServingBinding {
                        canonical: plan.ad_placement_binding.as_ref().expect("held ad"),
                        creative: None,
                        fingerprint: "actual-schedule",
                    }),
                    &services
                )
                .is_ok()
            );
            assert_eq!(
                &*trace.borrow(),
                &[
                    "directory",
                    "schedule:2026-03-31",
                    "schedule:2026-04-01",
                    "wsf",
                    "notices",
                    "settle"
                ]
            );
        } else {
            let services = ActualRouteMapServices::new(&fixture.cache, &docks, &vessels, effects);
            assert!(load_route_map_snapshot(request, &services).is_ok());
            assert_eq!(
                &*trace.borrow(),
                &["directory", "schedule:2026-03-31", "notices"]
            );
        }
    }
}

/// Compose the actual enriched fare result with a live selected pair and owned content.
#[test]
fn actual_directional_fare_services_preserve_policy_and_operational_outcomes() {
    use super::super::{
        canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity},
        document_admission::PublicDocumentPlan,
        document_cache::HostProfile,
        document_cache_fill::EffectiveAdServingBinding,
        document_render::{DocumentLoad, SnapshotLoad, SnapshotLoadFailure},
        route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route},
        snapshot_actual_fare_services::{
            ActualDirectionalFareEffects, ActualDirectionalFareServices,
        },
        snapshot_directional_fare_loader::load_directional_fare_snapshot,
        snapshot_terminal_projection::HtmlToPlainTextOptions,
    };
    use crate::{
        api::{
            fares::{FareProviderUnavailableReason, PublicFareCatalogOutcome},
            public_content_read::PublicContent,
            public_fare_catalog_service::EnrichedPublicFareCatalog,
        },
        contract::FareTripRequest,
        persistence::public_content_sql::tests::fixture_content_from_sql_owner,
    };
    use std::sync::Arc;
    struct Effects<'a> {
        authority: BulletinAuthority,
        reason: FareProviderUnavailableReason,
        trace: &'a RefCell<Vec<&'static str>>,
    }
    impl ActualDirectionalFareEffects for Effects<'_> {
        type Authority = BulletinAuthority;
        type Error = Infallible;
        /// Retain the actual live terminal authority after admission.
        fn terminal_authority(&self) -> Result<Self::Authority, Self::Error> {
            self.trace.borrow_mut().push("directory");
            Ok(self.authority.clone())
        }
        /// Observe one exact generated request and a retained typed service outcome.
        fn read_enriched_catalog(
            &self,
            request: Arc<FareTripRequest>,
        ) -> Result<EnrichedPublicFareCatalog, Self::Error> {
            assert_eq!(request.departing_terminal_id, "5");
            assert_eq!(request.arriving_terminal_id, "14");
            assert_eq!(request.trip_date, "2026-03-31");
            assert!(!request.round_trip);
            self.trace.borrow_mut().push("fare");
            Ok(EnrichedPublicFareCatalog {
                outcome: Arc::new(PublicFareCatalogOutcome::Unavailable(self.reason)),
                default_rates: Arc::new(None),
            })
        }
        /// Use the actual prepared-SQL content owner after a stable policy outcome.
        fn read_notices(&self) -> Result<PublicContent, Self::Error> {
            self.trace.borrow_mut().push("notices");
            Ok(fixture_content_from_sql_owner())
        }
        /// Neither tested unavailable class has a source timestamp.
        fn fare_source_offset_minutes(&self, _: i64) -> Result<i32, Self::Error> {
            panic!("unavailable fare has no source timestamp")
        }
        /// Preserve the original fixture text.
        fn html_to_plain_text(
            &self,
            html: &str,
            _: HtmlToPlainTextOptions,
        ) -> Result<String, Self::Error> {
            Ok(html.to_owned())
        }
    }

    let fixture = fixture(None);
    let docks = docks();
    let path = "/clinton/mukilteo/fare";
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search: "",
        },
        Some(StaticTerminalResolver),
    )
    .expect("exact directional fare route");
    let plan = PublicDocumentPlan {
        ad_placement_binding: Some(CanonicalAdPlacementBinding {
            placement_key: String::from("fare--5--14"),
            route_identity: CanonicalAdRouteIdentity {
                arrival_terminal_id: Some(String::from("14")),
                departure_terminal_id: Some(String::from("5")),
                canonical_path: matched.canonical_path.clone(),
                route_id: matched.route.id,
            },
        }),
        host: HostProfile::FerryFyi,
        matched,
    };
    let absolute = format!("https://ferry.fyi{path}");
    // only reviewed policy absence is stable; operational failure stops before notices
    for (reason, expected, expected_trace) in [
        (
            FareProviderUnavailableReason::Policy,
            Ok(()),
            &["directory", "fare", "notices"][..],
        ),
        (
            FareProviderUnavailableReason::UpstreamUnavailable,
            Err(SnapshotLoadFailure::Unavailable),
            &["directory", "fare"][..],
        ),
    ] {
        let trace = RefCell::new(Vec::new());
        let services = ActualDirectionalFareServices::new(
            &fixture.cache,
            &docks,
            Effects {
                authority: fixture.authority.clone(),
                reason,
                trace: &trace,
            },
        );
        let outcome = load_directional_fare_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: &absolute,
                rendered_at_ms: 1_775_000_000_000,
            },
            Some(EffectiveAdServingBinding {
                canonical: plan.ad_placement_binding.as_ref().expect("held fare ad"),
                creative: None,
                fingerprint: "actual-fare",
            }),
            &services,
        );
        assert_eq!(outcome.map(|_| ()), expected);
        assert_eq!(&*trace.borrow(), expected_trace);
    }
}
