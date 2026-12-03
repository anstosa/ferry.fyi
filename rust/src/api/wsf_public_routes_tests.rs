use std::{
    cell::{Cell, RefCell},
    convert::Infallible,
    future::Future,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    jobs::{
        wsf_bulletin_cache::{WsfBulletinHandle, WsfBulletinNormalizationAuthority},
        wsf_camera_model_cache::WsfCameraHandle,
        wsf_terminal_refresh::{
            TerminalAddressRecord, TerminalCacheRecord, TerminalInfoRecord, TerminalWaitTimeRecord,
            WsfTerminalCoordinatePresence, WsfTerminalLocationOrder, WsfTerminalTextPresence,
        },
        wsf_terminal_static_authority::WsfTerminalStaticAuthority,
    },
    persistence::wsf_terminal_docks_sql::{
        WSF_TERMINAL_DOCKS_SCAN_SQL, WsfTerminalDockSqlRow, WsfTerminalDockSqlTransport,
    },
};

/// provide the unused normalization surface for empty bulletin fixtures
struct BulletinAuthority;

impl WsfBulletinNormalizationAuthority for BulletinAuthority {
    type HtmlError = Infallible;
    type ParsedUrl = String;

    /// return fixture HTML unchanged
    fn html_to_text(&mut self, html: &str) -> Result<String, Self::HtmlError> {
        Ok(html.to_owned())
    }

    /// reject unused terminal aliases
    fn terminal_abbreviation(&mut self, _alias: &str) -> Option<String> {
        None
    }

    /// reject unused static slugs
    fn static_terminal_slug(&mut self, _terminal_id: &str) -> Option<String> {
        None
    }

    /// reject unused fixture URLs
    fn parse_whatwg_url(&mut self, _url: &str, _base: &str) -> Option<Self::ParsedUrl> {
        None
    }

    /// return the unused fixture hostname
    fn whatwg_hostname(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// return the unused fixture pathname
    fn whatwg_pathname(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// return the unused fixture query
    fn whatwg_search(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// return the unused fixture fragment
    fn whatwg_hash(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// retain the unused fixture pathname
    fn set_whatwg_pathname(&mut self, parsed: &mut Self::ParsedUrl, pathname: &str) {
        *parsed = pathname.to_owned();
    }

    /// clone the unused fixture URL
    fn whatwg_href(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.clone()
    }

    /// reject every unused fixture host
    fn is_ferry_fyi_public_host(&mut self, _hostname: &str) -> bool {
        false
    }
}

/// retain manual dock completion and exact route-side effect order
struct DockControl {
    events: Rc<RefCell<Vec<&'static str>>>,
    outcome: RefCell<Option<Result<Vec<WsfTerminalDockSqlRow>, &'static str>>>,
    ready: Cell<bool>,
}

/// expose a pending dock lookup without performing database work
struct SuspendedDockTransport {
    calls: Rc<Cell<usize>>,
    control: Rc<DockControl>,
}

impl SuspendedDockTransport {
    /// create one externally completed dock lookup
    fn new(
        events: Rc<RefCell<Vec<&'static str>>>,
        outcome: Result<Vec<WsfTerminalDockSqlRow>, &'static str>,
    ) -> (Self, Rc<DockControl>, Rc<Cell<usize>>) {
        let calls = Rc::new(Cell::new(0));
        let control = Rc::new(DockControl {
            events,
            outcome: RefCell::new(Some(outcome)),
            ready: Cell::new(false),
        });
        (
            Self {
                calls: Rc::clone(&calls),
                control: Rc::clone(&control),
            },
            control,
            calls,
        )
    }
}

/// finish one dock lookup only after the fixture releases it
struct SuspendedDockFuture {
    control: Rc<DockControl>,
}

impl Future for SuspendedDockFuture {
    type Output = Result<Vec<WsfTerminalDockSqlRow>, &'static str>;

    /// retain pending state until the actor-local fixture completes the lookup
    fn poll(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        // no status or cache read may run while optional storage remains pending
        if !self.control.ready.get() {
            return Poll::Pending;
        }
        let outcome = self
            .control
            .outcome
            .borrow_mut()
            .take()
            .expect("single dock completion");
        // distinguish optional storage success from its fixed fallback path
        self.control.events.borrow_mut().push(if outcome.is_ok() {
            "dock-ok"
        } else {
            "dock-error"
        });
        Poll::Ready(outcome)
    }
}

impl WsfTerminalDockSqlTransport for SuspendedDockTransport {
    type Error = &'static str;
    type LoadFuture<'a> = SuspendedDockFuture;

    /// start the exact installed dock scan without completing it
    fn load_terminal_docks<'a>(&'a mut self, sql: &'static str) -> Self::LoadFuture<'a> {
        assert_eq!(sql, WSF_TERMINAL_DOCKS_SCAN_SQL);
        self.calls.set(self.calls.get() + 1);
        self.control.events.borrow_mut().push("dock-start");
        SuspendedDockFuture {
            control: Rc::clone(&self.control),
        }
    }
}

/// record readiness and final status samples independently
struct StatusPort {
    core_ready: bool,
    events: Rc<RefCell<Vec<&'static str>>>,
    status: WsfStatus,
}

impl WsfPublicRouteStatusPort for StatusPort {
    /// sample final response status
    fn wsf_status(&mut self) -> WsfStatus {
        self.events.borrow_mut().push("status");
        self.status
    }

    /// sample readiness only for a detail miss
    fn core_ready(&mut self) -> bool {
        self.events.borrow_mut().push("readiness");
        self.core_ready
    }
}

/// build one terminal with optional JSON.stringify nonfinite coverage
fn record(
    id: &str,
    nonfinite_wait: bool,
) -> TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle> {
    TerminalCacheRecord {
        abbreviation: format!("T{id}"),
        bulletins: Vec::new(),
        cameras: Vec::new(),
        has_elevator: false,
        has_food: false,
        has_overhead_loading: false,
        has_restroom: true,
        has_waiting_room: true,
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
        latitude: WsfTerminalCoordinatePresence::Value(47.6),
        location_address: TerminalAddressRecord {
            city: WsfTerminalTextPresence::Value("Seattle".to_owned()),
            line_one: WsfTerminalTextPresence::Value("1 Dock".to_owned()),
            line_two: WsfTerminalTextPresence::Absent,
            state: WsfTerminalTextPresence::Value("WA".to_owned()),
            zip: WsfTerminalTextPresence::Value("98101".to_owned()),
        },
        location_link: WsfTerminalTextPresence::Absent,
        location_order: WsfTerminalLocationOrder::Provider,
        longitude: WsfTerminalCoordinatePresence::Value(-122.3),
        name: format!("Terminal {id}"),
        terminal_url: format!("https://example.invalid/terminal/{id}"),
        wait_times: vec![TerminalWaitTimeRecord {
            description: "wait".to_owned(),
            // nonfinite time retains JSON.stringify null semantics
            time: if nonfinite_wait { f64::NAN } else { 0.0 },
            title: WsfTerminalTextPresence::Absent,
        }],
    }
}

/// insert one actual terminal handle through the canonical save boundary
fn insert_terminal(
    cache: &mut WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    id: &str,
    nonfinite_wait: bool,
) {
    cache
        .get_or_create(record(id, nonfinite_wait), &mut WsfTerminalStaticAuthority)
        .expect("terminal fixture");
}

/// create one exact final WSF status fixture
fn status(events: Rc<RefCell<Vec<&'static str>>>, core_ready: bool) -> StatusPort {
    StatusPort {
        core_ready,
        events,
        status: WsfStatus {
            core_ready: Some(core_ready),
            offline: false,
            warming: Some(!core_ready),
        },
    }
}

/// poll one future without an executor
fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    let mut context = Context::from_waker(Waker::noop());
    future.poll(&mut context)
}

/// decode one route representation as UTF-8
fn wire(response: &WsfPublicWireResponse) -> &str {
    std::str::from_utf8(response.representation()).expect("UTF-8 route response")
}

/// enumerate membership only after suspended dock lookup completion
#[test]
fn terminal_directory_observes_membership_changes_after_dock_lookup() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let (mut transport, control, calls) =
        SuspendedDockTransport::new(Rc::clone(&events), Ok(Vec::new()));
    let mut cache = WsfRefreshTerminalCache::<WsfRouteStaticMetadata>::new();
    insert_terminal(&mut cache, "7", false);
    let read = cache.read_view();
    let mut warnings = Vec::new();
    let mut bulletin_authority = BulletinAuthority;
    let mut status = status(Rc::clone(&events), true);

    let response = {
        let warning_events = Rc::clone(&events);
        let mut warn = |warning| {
            warning_events.borrow_mut().push("warning");
            warnings.push(warning);
        };
        let mut future = std::pin::pin!(read_wsf_terminal_directory_route(
            read,
            &mut transport,
            &mut warn,
            &mut bulletin_authority,
            &mut status,
        ));
        assert!(poll_once(future.as_mut()).is_pending());
        assert_eq!(calls.get(), 1);
        assert_eq!(&*events.borrow(), &["dock-start"]);

        cache.purge("7").expect("purge suspended terminal");
        insert_terminal(&mut cache, "5", false);
        control.ready.set(true);
        match poll_once(future.as_mut()) {
            Poll::Ready(response) => response,
            Poll::Pending => panic!("released directory remained pending"),
        }
    };

    assert_eq!(response.status, 200);
    assert!(wire(&response).contains(",\"body\":{\"5\":"));
    assert!(!wire(&response).contains(",\"body\":{\"7\":"));
    assert!(warnings.is_empty());
    assert_eq!(&*events.borrow(), &["dock-start", "dock-ok", "status"]);
}

/// warn on dock failure before sampling final response status
#[test]
fn terminal_directory_orders_dock_warning_before_status() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let (mut transport, control, _) =
        SuspendedDockTransport::new(Rc::clone(&events), Err("dock unavailable"));
    let mut cache = WsfRefreshTerminalCache::<WsfRouteStaticMetadata>::new();
    insert_terminal(&mut cache, "7", false);
    let mut warnings = Vec::new();
    let mut bulletin_authority = BulletinAuthority;
    let mut status = status(Rc::clone(&events), true);

    let response = {
        let warning_events = Rc::clone(&events);
        let mut warn = |warning| {
            warning_events.borrow_mut().push("warning");
            warnings.push(warning);
        };
        let mut future = std::pin::pin!(read_wsf_terminal_directory_route(
            cache.read_view(),
            &mut transport,
            &mut warn,
            &mut bulletin_authority,
            &mut status,
        ));
        assert!(poll_once(future.as_mut()).is_pending());
        control.ready.set(true);
        match poll_once(future.as_mut()) {
            Poll::Ready(response) => response,
            Poll::Pending => panic!("released fallback remained pending"),
        }
    };

    assert_eq!(response.status, 200);
    assert_eq!(
        warnings,
        [WsfTerminalPublicDockWarning::FallbackToWsfLocations]
    );
    assert_eq!(
        &*events.borrow(),
        &["dock-start", "dock-error", "warning", "status"]
    );
}

/// sample readiness before final status and skip dock lookup on a detail miss
#[test]
fn terminal_detail_miss_skips_docks_and_orders_readiness_before_status() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let (mut transport, _control, calls) =
        SuspendedDockTransport::new(Rc::clone(&events), Ok(Vec::new()));
    let cache = WsfRefreshTerminalCache::<WsfRouteStaticMetadata>::new();
    let mut warnings = Vec::new();
    let mut bulletin_authority = BulletinAuthority;
    let mut status = status(Rc::clone(&events), false);
    let response = {
        let mut warn = |warning| warnings.push(warning);
        let mut future = std::pin::pin!(read_wsf_terminal_detail_route(
            &cache,
            "missing",
            &mut transport,
            &mut warn,
            &mut bulletin_authority,
            &mut status,
        ));
        match poll_once(future.as_mut()) {
            Poll::Ready(response) => response,
            Poll::Pending => panic!("cache miss queried dock storage"),
        }
    };

    assert_eq!(calls.get(), 0);
    assert_eq!(response.status, 503);
    assert!(warnings.is_empty());
    assert_eq!(&*events.borrow(), &["readiness", "status"]);
}

/// serialize nonfinite detail values only after dock completion
#[test]
fn terminal_detail_nonfinite_value_serializes_after_dock_before_status() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let (mut transport, control, _) =
        SuspendedDockTransport::new(Rc::clone(&events), Ok(Vec::new()));
    let mut cache = WsfRefreshTerminalCache::<WsfRouteStaticMetadata>::new();
    insert_terminal(&mut cache, "7", true);
    let mut warnings = Vec::new();
    let mut bulletin_authority = BulletinAuthority;
    let mut status = status(Rc::clone(&events), true);
    let response = {
        let mut warn = |warning| warnings.push(warning);
        let mut future = std::pin::pin!(read_wsf_terminal_detail_route(
            &cache,
            "7",
            &mut transport,
            &mut warn,
            &mut bulletin_authority,
            &mut status,
        ));
        assert!(poll_once(future.as_mut()).is_pending());
        assert_eq!(&*events.borrow(), &["dock-start"]);
        control.ready.set(true);
        match poll_once(future.as_mut()) {
            Poll::Ready(response) => response,
            Poll::Pending => panic!("released detail remained pending"),
        }
    };

    assert_eq!(response.status, 200);
    assert!(wire(&response).contains("\"time\":null"));
    assert!(warnings.is_empty());
    assert_eq!(&*events.borrow(), &["dock-start", "dock-ok", "status"]);
}
