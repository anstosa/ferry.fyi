use std::{
    collections::VecDeque,
    future::Future,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::jobs::{
    wsf_bulletin_terminal_adapter::tests::terminal_bulletin_integration_fixture,
    wsf_camera_model_cache::WsfCameraOverrideAuthority,
    wsf_camera_refresh::{
        CameraImageRecord, CameraLocationRecord, CameraRefreshRecord, ConfiguredCameraRecord,
        WsfCameraRecord,
    },
    wsf_job_json_async_provider::WsfJobJsonAsyncClient,
    wsf_json_provider::WsfJsonTimeout,
    wsf_route_refresh::{WsfRouteDetails, WsfRouteProjection},
    wsf_terminal_model_cache::{WsfTerminalOverrideProjection, WsfTerminalStaticOverride},
    wsf_terminal_refresh::{
        WsfTerminalRefreshAsyncSource, WsfTerminalRefreshPhase, WsfTerminalRefreshResult,
        WsfTerminalRefreshState, refresh_wsf_terminals_async,
    },
    wsf_terminal_refresh_async_provider::{
        WsfTerminalRefreshBulletinPersistenceAdapter, WsfTerminalRefreshProvider,
        tests::terminal_integration_fixture,
    },
};

struct Metadata {
    times: VecDeque<i64>,
    saves: Vec<String>,
    fail_sort: bool,
}

impl WsfTerminalRefreshMetadata for Metadata {
    /// Sample only the explicitly scripted source clock values.
    fn now_ms(&mut self) -> i64 {
        self.times.pop_front().expect("refresh clock")
    }

    /// Return the two canonical test slugs.
    fn public_terminal_slug(&mut self, terminal_id: &str) -> Option<String> {
        match terminal_id {
            "14" => Some("mukilteo".to_owned()),
            "5" => Some("clinton".to_owned()),
            _ => None,
        }
    }

    /// Return only the fixture's non-networked source base URL.
    fn base_url(&self) -> &str {
        "https://ferry.fyi"
    }

    /// Compare the source names for the narrow ASCII fixture.
    fn compare_terminal_names(&mut self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }
}

impl WsfTerminalOverrideAuthority<WsfBulletinHandle, WsfCameraHandle> for Metadata {
    type Error = &'static str;

    /// Apply the two known name and abbreviation fields on every save.
    fn terminal_override(
        &mut self,
        id: &str,
        record: Rc<TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle>>,
    ) -> Result<
        Option<WsfTerminalOverrideProjection<WsfBulletinHandle, WsfCameraHandle>>,
        Self::Error,
    > {
        self.saves.push(id.to_owned());
        let (name, abbreviation, slug) = match id {
            "5" => ("Clinton", "CLI", "clinton"),
            "14" => ("Mukilteo", "MUK", "mukilteo"),
            _ => return Ok(None),
        };
        // unchanged override data can retain the complete provider record
        let record = if record.name == name && record.abbreviation == abbreviation {
            record
        } else {
            let mut next = record.as_ref().clone();
            next.name = name.to_owned();
            next.abbreviation = abbreviation.to_owned();
            Rc::new(next)
        };
        Ok(Some(WsfTerminalOverrideProjection {
            record,
            static_data: WsfTerminalStaticOverride {
                aliases: vec![abbreviation.to_ascii_lowercase()],
                popularity: 0.173,
                slug: slug.to_owned(),
                vessel_watch_url:
                    "https://www.wsdot.com/ferries/vesselwatch/default.aspx?view=mukcl".to_owned(),
            },
        }))
    }
}

impl WsfCameraTitleComparator for Metadata {
    type Error = &'static str;

    /// Compare fixture titles or reject the exact sort phase.
    fn compare_camera_titles(&mut self, left: &str, right: &str) -> Result<Ordering, Self::Error> {
        // the rejected comparator must prevent subsequent terminal construction
        if self.fail_sort {
            return Err("collation rejected");
        }
        Ok(left.cmp(right))
    }
}

impl WsfCameraOverrideAuthority for Metadata {
    type Error = &'static str;

    /// No fixture camera has a configured override.
    fn camera_override(
        &mut self,
        _id: &str,
    ) -> Result<Option<ConfiguredCameraRecord>, Self::Error> {
        Ok(None)
    }
}

/// Construct a real source projection for a route cache entry.
fn route(id: &str) -> WsfRouteProjection<()> {
    WsfRouteProjection {
        details: WsfRouteDetails {
            abbreviation: "muk-cl".to_owned(),
            crossing_time: 20.0,
            description: "fixture route".to_owned(),
            route_id: id.to_owned(),
        },
        static_data: (),
    }
}

/// Construct one real Camera cache row before refresh starts.
fn camera(id: &str, title: &str) -> CameraRefreshRecord {
    CameraRefreshRecord::Wsf(WsfCameraRecord {
        car_capacity: None,
        cars_to_boat: None,
        id: id.to_owned(),
        image: CameraImageRecord {
            width: 640.0,
            height: 480.0,
            url: "https://fixture.test/camera.jpg".to_owned(),
        },
        is_active: true,
        location: CameraLocationRecord {
            latitude: 47.0,
            longitude: -122.0,
        },
        order_from_terminal: 1,
        owner: None,
        terminal_id: "14".to_owned(),
        title: title.to_owned(),
    })
}

/// Drive only fixture futures guaranteed to complete without a physical runtime.
fn ready<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("synthetic refresh unexpectedly pending"),
    }
}

/// Exercise the actual provider, SQL, bulletin, terminal, camera and route cache owners together.
#[test]
fn terminal_provider_refresh_publishes_actual_model_handles_and_links() {
    let (mut provider, mut transport, mut parser, requests) = terminal_integration_fixture();
    let (mut bulletins, mut sql, sql_state) = terminal_bulletin_integration_fixture();
    let mut persistence = WsfTerminalRefreshBulletinPersistenceAdapter::new(&mut sql);
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let mut async_effects = WsfTerminalRefreshProvider::new(
        &client,
        &mut persistence,
        "fixture-key",
        WsfJsonTimeout::from_number(10_000.0),
    );
    let mut metadata = Metadata {
        times: [1_795_550_420_000, 1_795_550_421_000].into(),
        saves: Vec::new(),
        fail_sort: false,
    };
    let mut cameras = WsfCameraModelCache::new();
    let zulu = cameras
        .get_or_create(camera("10", "Zulu"), &mut metadata)
        .expect("camera")
        .camera;
    let alpha = cameras
        .get_or_create(camera("2", "Alpha"), &mut metadata)
        .expect("camera")
        .camera;
    let mut routes = WsfRouteModelCache::new();
    let active_route = routes
        .get_or_create(
            route("3"),
            vec!["5".to_owned(), "14".to_owned(), "99".to_owned()],
        )
        .route;
    routes.get_or_create(route("9"), vec!["19".to_owned(), "5".to_owned()]);
    let mut terminals = WsfRefreshTerminalCache::new();
    let mut state = WsfTerminalRefreshState::new();
    let result = ready(refresh_wsf_terminals_async(
        &mut state,
        false,
        &mut async_effects,
        &mut WsfTerminalCacheEffects {
            bulletins: &mut bulletins,
            cameras: &cameras,
            routes: &mut routes,
            terminals: &mut terminals,
            metadata: &mut metadata,
        },
    ))
    .expect("actual terminal refresh");
    assert_eq!(
        result,
        WsfTerminalRefreshResult::Refreshed {
            cached_terminals: 2,
            refreshed_terminals: 2
        }
    );
    assert_eq!(metadata.saves, ["14", "14", "5", "5", "14", "5"]);
    assert!(metadata.times.is_empty());
    assert_eq!(requests.borrow().len(), 2);
    assert_eq!(
        sql_state.borrow().events,
        [
            "find", "clock", "insert", "clock", "update", "clock", "update"
        ]
    );
    assert_eq!(sql_state.borrow().inserted_body_text, ["Original body"]);
    assert!(routes.get("9").is_none());
    assert!(terminals.get("19").is_none());

    let muk = terminals.get("14").expect("cached Mukilteo");
    let publication = muk.publication();
    assert_eq!(publication.record.name, "Mukilteo");
    assert_eq!(publication.record.abbreviation, "MUK");
    assert_eq!(publication.record.bulletins.len(), 1);
    let bulletin = &publication.record.bulletins[0];
    assert!(
        bulletins
            .get(&bulletin.publication().id)
            .expect("cached bulletin")
            .same_object(bulletin)
    );
    assert!(publication.record.cameras[0].same_object(&alpha));
    assert!(publication.record.cameras[1].same_object(&zulu));
    let links = publication.links.as_ref().expect("second pass links");
    let mate_ids = links
        .mates
        .iter()
        .map(|mate| mate.publication().record.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(mate_ids, ["5"]);
    assert_eq!(links.routes.len(), 1);
    assert!(links.routes[0].same_object(&active_route));
    assert_eq!(
        terminals
            .get("5")
            .expect("Clinton")
            .publication()
            .links
            .as_ref()
            .expect("links")
            .mates[0]
            .publication()
            .record
            .id,
        "14"
    );
    assert_eq!(state.last_flush_date(), Some(100.0));
    assert_eq!(state.bulletin_source_updated_at(), Some(1_795_550_421.0));
    let terminal_ids = terminals
        .ordered_handles()
        .iter()
        .map(WsfRefreshTerminalHandle::id)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let camera_ids = publication
        .record
        .cameras
        .iter()
        .map(WsfCameraHandle::id)
        .collect::<Vec<_>>();
    let route_ids = links
        .routes
        .iter()
        .map(WsfRouteHandle::id)
        .collect::<Vec<_>>();
    println!(
        "TRACE [\"terminal-cache-composition\",[{:?},{:?},{:?},{:?},{:?},{}]]",
        terminal_ids,
        publication.record.name,
        camera_ids,
        mate_ids,
        route_ids,
        terminals.len()
    );
}

/// A camera collation rejection stops before terminal construction and final marker publication.
#[test]
fn terminal_camera_sort_failure_preserves_completed_persistence_and_cursor() {
    let (mut provider, mut transport, mut parser, _) = terminal_integration_fixture();
    let (mut bulletins, mut sql, sql_state) = terminal_bulletin_integration_fixture();
    let mut persistence = WsfTerminalRefreshBulletinPersistenceAdapter::new(&mut sql);
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let mut async_effects = WsfTerminalRefreshProvider::new(
        &client,
        &mut persistence,
        "fixture-key",
        WsfJsonTimeout::from_number(10_000.0),
    );
    let mut metadata = Metadata {
        times: [1_795_550_420_000].into(),
        saves: Vec::new(),
        fail_sort: true,
    };
    let mut cameras = WsfCameraModelCache::new();
    cameras
        .get_or_create(camera("10", "Zulu"), &mut metadata)
        .expect("camera");
    cameras
        .get_or_create(camera("2", "Alpha"), &mut metadata)
        .expect("camera");
    let mut routes = WsfRouteModelCache::<()>::new();
    let mut terminals = WsfRefreshTerminalCache::new();
    let mut state = WsfTerminalRefreshState::new();
    let error = ready(refresh_wsf_terminals_async(
        &mut state,
        false,
        &mut async_effects,
        &mut WsfTerminalCacheEffects {
            bulletins: &mut bulletins,
            cameras: &cameras,
            routes: &mut routes,
            terminals: &mut terminals,
            metadata: &mut metadata,
        },
    ))
    .expect_err("sort failure");
    assert_eq!(error.phase, WsfTerminalRefreshPhase::SortCameras);
    assert_eq!(error.refreshed_terminals, 0);
    assert_eq!(error.linked_terminals, 0);
    assert!(matches!(
        error.source,
        WsfTerminalRefreshAsyncSource::Cache(WsfTerminalCacheEffectsError::Camera(
            WsfCameraModelCacheError::TitleComparison("collation rejected")
        ))
    ));
    assert_eq!(
        sql_state.borrow().events,
        ["find", "clock", "insert", "clock", "update"]
    );
    assert!(terminals.is_empty());
    assert!(metadata.saves.is_empty());
    assert_eq!(state.last_flush_date(), None);
    assert_eq!(state.bulletin_source_updated_at(), None);
}

/// Drive public refresh admission through the same real terminal/cache/SQL actor.
#[test]
fn public_bulletin_flight_reads_actual_terminal_publication_and_joins() {
    use crate::api::{
        bulletin_refresh::{
            BulletinFreshnessReply, BulletinReadMethod, BulletinRefreshAdmission,
            BulletinRefreshGate, read_bulletin_freshness,
        },
        wsf_bulletin_refresh_actual::{WsfBulletinFreshnessSource, WsfBulletinRefreshActor},
    };

    let (mut provider, mut transport, mut parser, requests) = terminal_integration_fixture();
    let (mut bulletins, mut sql, sql_state) = terminal_bulletin_integration_fixture();
    let mut persistence = WsfTerminalRefreshBulletinPersistenceAdapter::new(&mut sql);
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let mut async_effects = WsfTerminalRefreshProvider::new(
        &client,
        &mut persistence,
        "fixture-key",
        WsfJsonTimeout::from_number(10_000.0),
    );
    let mut metadata = Metadata {
        times: [1_795_550_420_000, 1_795_550_421_250].into(),
        saves: Vec::new(),
        fail_sort: false,
    };
    let cameras = WsfCameraModelCache::new();
    let mut routes = WsfRouteModelCache::<()>::new();
    let mut terminals = WsfRefreshTerminalCache::new();
    let mut state = WsfTerminalRefreshState::new();
    let clock_calls = std::cell::Cell::new(0);
    let source = WsfBulletinFreshnessSource::new(state.freshness_view(), || {
        clock_calls.set(clock_calls.get() + 1);
        1_795_550_430_000
    });
    let before = read_bulletin_freshness(BulletinReadMethod::Get, &source).source_updated_at;
    assert_eq!(before, None);
    assert_eq!(clock_calls.get(), 0);

    let gate = BulletinRefreshGate::default();
    let BulletinRefreshAdmission::Start { task, wait } = gate.admit(&source) else {
        panic!("initial missing marker must admit one actual terminal refresh");
    };
    let BulletinRefreshAdmission::Join(follower) = gate.admit(&source) else {
        panic!("concurrent stale request must join the one detached flight");
    };
    // a disconnected initiating request does not own the terminal actor
    drop(wait);
    let (pending, after) = {
        let mut cache = WsfTerminalCacheEffects {
            bulletins: &mut bulletins,
            cameras: &cameras,
            routes: &mut routes,
            terminals: &mut terminals,
            metadata: &mut metadata,
        };
        let mut actor = WsfBulletinRefreshActor::new(&mut state, &mut async_effects, &mut cache);
        let pending = read_bulletin_freshness(BulletinReadMethod::Head, &source);
        assert_eq!(
            pending,
            BulletinFreshnessReply {
                source_updated_at: None,
                suppress_body: true
            }
        );
        ready(task.run_local(&mut actor));
        let after = ready(follower.response(&source)).expect("fulfilled actual refresh");
        assert_eq!(
            after,
            BulletinFreshnessReply {
                source_updated_at: Some(1_795_550_421.25),
                suppress_body: false
            }
        );
        (pending.source_updated_at, after.source_updated_at)
    };
    assert_eq!(state.bulletin_source_updated_at(), Some(1_795_550_421.25));
    assert_eq!(requests.borrow().len(), 2);
    assert!(!sql_state.borrow().events.is_empty());
    assert_eq!(terminals.len(), 2);
    let BulletinRefreshAdmission::Fresh(reply) = gate.admit(&source) else {
        panic!("actual published marker must bypass another refresh");
    };
    assert_eq!(reply.source_updated_at, state.bulletin_source_updated_at());
    assert_eq!(requests.borrow().len(), 2);
    assert_eq!(clock_calls.get(), 3);
    println!(
        "TRACE [\"bulletin-actual-bridge\",{{\"before\":{},\"pending\":{},\"after\":{},\"fresh\":{},\"refreshes\":{},\"clockReads\":{}}}]",
        before.map_or_else(|| "null".to_owned(), |value| value.to_string()),
        pending.map_or_else(|| "null".to_owned(), |value| value.to_string()),
        after.unwrap(),
        reply.source_updated_at.unwrap(),
        requests.borrow().len() / 2,
        clock_calls.get()
    );
}
