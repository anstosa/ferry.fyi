//! Exercise every reviewed public WSF method through the canonical ordinary resolver.

use super::*;
use crate::{
    contract::{CameraLineDetectionStatus, PUBLIC_API_OPERATIONS, WsfStatus},
    http::{
        early_policy::PeerTransport,
        ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
    },
    jobs::{
        camera_frame_status_tracker::{CameraFrameSource, CameraFrameStatusTracker},
        camera_line_detection_refresh::CameraLineDetectionCacheState,
        public_camera_frame_service::PublicCameraFrameServicePort,
        public_camera_line_detection_cache::PublicCameraLineDetectionCachePort,
        wsf_vessel_model_cache::WsfVesselModelCache,
    },
};

/// Construct one normal development ingress head.
fn bound<'request>(method: &'request str, target: &'request str) -> BoundIngress<'request> {
    dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
    })
}

/// Resolve one operation through the same canonical index used by ordinary APIs.
fn resolve<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
) -> OrdinaryApiResolution<'head, 'request> {
    super::super::ordinary_api_dispatch::resolve_ordinary_api(
        ingress,
        super::super::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Development,
    )
}

/// Substitute inert opaque identities for every generated path parameter.
fn sample_path(template: &str) -> String {
    let mut sample = String::new();
    let mut remaining = template;
    // replace every canonical parameter without changing surrounding literals
    while let Some((prefix, parameter)) = remaining.split_once('{') {
        let (_, suffix) = parameter.split_once('}').expect("canonical parameter");
        sample.push_str(prefix);
        sample.push_str("fixture");
        remaining = suffix;
    }
    sample.push_str(remaining);
    sample
}

/// Map each reviewed identity to the existing route owner selected by the dispatcher.
fn expected_family(operation_id: &str) -> WsfOrdinaryRouteFamily {
    match operation_id {
        LIST_TERMINALS => WsfOrdinaryRouteFamily::TerminalDirectory,
        GET_TERMINAL => WsfOrdinaryRouteFamily::TerminalDetail,
        GET_BULLETIN_FRESHNESS => WsfOrdinaryRouteFamily::BulletinFreshness,
        GET_CURRENT_SCHEDULE => WsfOrdinaryRouteFamily::CurrentSchedule,
        GET_DATED_SCHEDULE => WsfOrdinaryRouteFamily::DatedSchedule,
        LIST_VESSELS => WsfOrdinaryRouteFamily::VesselDirectory,
        GET_VESSEL_SNAPSHOT => WsfOrdinaryRouteFamily::VesselSnapshot,
        GET_VESSEL => WsfOrdinaryRouteFamily::VesselDetail,
        GET_CAMERA_FRAMES => WsfOrdinaryRouteFamily::CameraFrames,
        GET_CAMERA_LINE_DETECTION => WsfOrdinaryRouteFamily::CameraLineDetection,
        REFRESH_VESSELS => WsfOrdinaryRouteFamily::VesselRefresh,
        REFRESH_BULLETINS => WsfOrdinaryRouteFamily::BulletinRefresh,
        _ => panic!("unexpected WSF operation {operation_id}"),
    }
}

/// Return one stable ordinary WSF status fixture.
fn wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

struct Status;

impl WsfPublicRouteStatusPort for Status {
    /// Return the inert ready status only when an actual route serializes.
    fn wsf_status(&mut self) -> WsfStatus {
        wsf_status()
    }
}

struct Freshness;

impl BulletinFreshness for Freshness {
    /// Return one stable published freshness marker.
    fn bulletin_source_updated_at(&self) -> Option<f64> {
        Some(100.0)
    }

    /// Keep refresh admission within the existing sixty-second freshness window.
    fn now_ms(&self) -> i64 {
        120_000
    }
}

struct EmptyFramePort;

impl PublicCameraFrameServicePort for EmptyFramePort {
    /// Reject unexpected camera lookup because the request fixture is empty.
    fn camera_by_index(&mut self, _camera_id: &str) -> Option<CameraFrameSource> {
        panic!("empty frame request must not resolve a camera")
    }

    /// Reject unexpected clock reads because no camera was selected.
    fn now_ms(&mut self) -> i64 {
        panic!("empty frame request must not read a clock")
    }
}

#[derive(Default)]
struct LinePort {
    clock_calls: usize,
}

impl PublicCameraLineDetectionCachePort for LinePort {
    /// Record any unexpected clock sample after invalid-id selection.
    fn now_ms(&mut self) -> i64 {
        self.clock_calls += 1;
        100_000
    }

    /// Reject configured-empty projection because invalid ids return first.
    fn configured_empty_status(
        &mut self,
        _camera_id: &str,
        _checked_at: i64,
    ) -> CameraLineDetectionStatus {
        panic!("invalid camera ids must return before cache projection")
    }
}

// every declared public WSF method reaches exactly one existing route family
#[test]
fn covers_every_reviewed_wsf_method() {
    let mut methods = 0;
    // cover each reviewed public registration and implicit HEAD independently
    for operation in PUBLIC_API_OPERATIONS
        .iter()
        .filter(|operation| is_wsf_public_operation(operation.operation_id))
    {
        let target = sample_path(operation.path);
        let declared = operation.method.as_str();
        let request_methods: &[&str] = match declared {
            "GET" => &["GET", "HEAD"],
            "POST" => &["POST"],
            _ => panic!("unexpected reviewed method {declared}"),
        };
        // retain each admitted method's distinct response transmission branch
        for method in request_methods {
            methods += 1;
            let ingress = bound(method, &target);
            let resolution = resolve(&ingress);
            let WsfOrdinaryDispatch::Route(route) =
                dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default())
            else {
                panic!("{method} {target} did not dispatch");
            };
            assert_eq!(route.operation().id(), operation.operation_id);
            assert_eq!(route.family(), expected_family(operation.operation_id));
            let expected_method = match *method {
                "HEAD" => Some(WsfOrdinaryReadMethod::Head),
                "GET" => Some(WsfOrdinaryReadMethod::Get),
                _ => None,
            };
            assert_eq!(route.read_method(), expected_method);
        }
    }

    let ingress = bound("POST", "/api/terminals/bulletins/refresh");
    let resolution = resolve(&ingress);
    let WsfOrdinaryDispatch::Route(route) =
        dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default())
    else {
        panic!("registered bulletin refresh did not dispatch");
    };
    methods += 1;
    assert_eq!(route.operation().id(), REFRESH_BULLETINS);
    assert_eq!(route.family(), WsfOrdinaryRouteFamily::BulletinRefresh);
    assert_eq!(route.read_method(), None);
    assert_eq!(methods, 22);
}

// actual URI-component decoding supplies terminal, vessel and dated schedule handlers
#[test]
fn decodes_all_wsf_path_inputs_before_handler_selection() {
    let ingress = bound(
        "GET",
        "/api/schedule/departing%2Ffixture/arriving%20fixture/date%2Bfixture",
    );
    let resolution = resolve(&ingress);
    let WsfOrdinaryDispatch::Route(WsfOrdinaryRoute::DatedSchedule(route)) =
        dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default())
    else {
        panic!("dated schedule did not dispatch");
    };
    let input = route.input();
    assert_eq!(input.departing_id, "departing/fixture");
    assert_eq!(input.arriving_id, "arriving fixture");
    assert_eq!(input.date, "date+fixture");

    let ingress = bound("GET", "/api/terminals/terminal%20fixture");
    let resolution = resolve(&ingress);
    let WsfOrdinaryDispatch::Route(WsfOrdinaryRoute::TerminalDetail(route)) =
        dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default())
    else {
        panic!("terminal detail did not dispatch");
    };
    assert_eq!(route.terminal_id(), "terminal fixture");

    let ingress = bound("GET", "/api/vessels/vessel%2Ffixture");
    let resolution = resolve(&ingress);
    let WsfOrdinaryDispatch::Route(WsfOrdinaryRoute::VesselDetail(route)) =
        dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default())
    else {
        panic!("vessel detail did not dispatch");
    };
    assert_eq!(route.vessel_id(), "vessel/fixture");
}

// malformed encoded components remain owned by the ordinary API error boundary
#[test]
fn malformed_parameter_is_a_nonterminal_handoff() {
    let ingress = bound("GET", "/api/terminals/terminal%ZZ");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default()),
        WsfOrdinaryDispatch::Handoff(WsfOrdinaryDispatchHandoff::RouteParameters(
            RouteParameterDecodeError::InvalidEscape
        ))
    ));
}

// unrelated endpoint and outer middleware outcomes remain nonterminal
#[test]
fn preserves_non_wsf_and_outer_handoffs() {
    let ingress = bound("GET", "/api/features");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default()),
        WsfOrdinaryDispatch::Handoff(WsfOrdinaryDispatchHandoff::NotWsfOrdinary)
    ));

    let ingress = bound("OPTIONS", "/api/vessels");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default()),
        WsfOrdinaryDispatch::Handoff(WsfOrdinaryDispatchHandoff::OrdinaryMiddleware)
    ));

    let ingress = bound("POST", "/api/schedule/5/14");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default()),
        WsfOrdinaryDispatch::Handoff(WsfOrdinaryDispatchHandoff::NotWsfOrdinary)
    ));
}

// parsed camera query ids are retained as typed handler input, not reparsed from target text
#[test]
fn retains_decoded_camera_query_input() {
    let requested = ["camera 1".to_owned(), "camera/2".to_owned()];
    let ingress = bound("GET", "/api/cameras/frames?ids=ignored");
    let resolution = resolve(&ingress);
    let WsfOrdinaryDispatch::Route(WsfOrdinaryRoute::CameraFrames(route)) = dispatch_wsf_ordinary(
        &resolution,
        WsfOrdinaryDispatchInput {
            camera_ids: &requested,
        },
    ) else {
        panic!("camera frames did not dispatch");
    };
    assert_eq!(route.camera_ids(), requested);
}

// selected simple read routes execute their actual route owners
#[test]
fn executes_existing_vessel_and_bulletin_routes() {
    let ingress = bound("GET", "/api/vessels");
    let resolution = resolve(&ingress);
    let WsfOrdinaryDispatch::Route(WsfOrdinaryRoute::VesselDirectory(route)) =
        dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default())
    else {
        panic!("vessel directory did not dispatch");
    };
    let cache = WsfVesselModelCache::new();
    let response = route.execute(&cache.read_view(), &mut Status);
    assert_eq!(response.status, 200);

    let ingress = bound("HEAD", "/api/terminals/bulletins/freshness");
    let resolution = resolve(&ingress);
    let WsfOrdinaryDispatch::Route(WsfOrdinaryRoute::BulletinFreshness(route)) =
        dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default())
    else {
        panic!("bulletin freshness did not dispatch");
    };
    let response = route.execute(&Freshness, &mut Status);
    assert_eq!(response.status, 200);
    assert!(
        response
            .representation()
            .windows(b"100".len())
            .any(|window| window == b"100")
    );
}

// selected camera routes call the existing inert service and cached-read owners
#[test]
fn executes_existing_camera_composition_without_transport() {
    let ingress = bound("GET", "/api/cameras/frames");
    let resolution = resolve(&ingress);
    let WsfOrdinaryDispatch::Route(WsfOrdinaryRoute::CameraFrames(route)) =
        dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default())
    else {
        panic!("camera frames did not dispatch");
    };
    let mut tracker = CameraFrameStatusTracker::new();
    let WsfCameraFramesStart::Ready(response) =
        route.begin(&mut tracker, &mut EmptyFramePort, &mut Status)
    else {
        panic!("empty camera request must resolve synchronously");
    };
    assert_eq!(response.status, 200);

    let requested = ["missing".to_owned()];
    let ingress = bound("GET", "/api/cameras/line-detection");
    let resolution = resolve(&ingress);
    let WsfOrdinaryDispatch::Route(WsfOrdinaryRoute::CameraLineDetection(route)) =
        dispatch_wsf_ordinary(
            &resolution,
            WsfOrdinaryDispatchInput {
                camera_ids: &requested,
            },
        )
    else {
        panic!("camera line detection did not dispatch");
    };
    let cache = CameraLineDetectionCacheState::new();
    let mut port = LinePort::default();
    let WsfCameraLineDetectionStart::Ready(response) =
        route.begin(&["known".to_owned()], &cache, &mut port, &mut Status)
    else {
        panic!("invalid camera id must resolve synchronously");
    };
    assert_eq!(response.status, 400);
    assert_eq!(port.clock_calls, 0);
}

// selected refresh POST routes retain the existing process-local admission owners
#[test]
fn executes_existing_refresh_admission() {
    let ingress = bound("POST", "/api/vessels/refresh");
    let resolution = resolve(&ingress);
    let WsfOrdinaryDispatch::Route(WsfOrdinaryRoute::VesselRefresh(route)) =
        dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default())
    else {
        panic!("vessel refresh did not dispatch");
    };
    assert!(matches!(
        route.admit(&VesselRefreshGate::default()),
        VesselRefreshAdmission::Start { .. }
    ));

    let ingress = bound("POST", "/api/terminals/bulletins/refresh");
    let resolution = resolve(&ingress);
    let WsfOrdinaryDispatch::Route(WsfOrdinaryRoute::BulletinRefresh(route)) =
        dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default())
    else {
        panic!("bulletin refresh did not dispatch");
    };
    assert!(matches!(
        route.admit(&BulletinRefreshGate::default(), &Freshness),
        BulletinRefreshAdmission::Fresh(_)
    ));
}
