//! Bind canonical ordinary WSF registrations to their existing typed route owners.
//!
//! This boundary performs no authentication, transport, provider, storage, or listener work.
//! It consumes only a sealed ordinary resolution plus already-decoded query values and returns
//! every outer-middleware or path-decoder condition as a nonterminal handoff.

use crate::{
    contract::{PublicApiOperation, generated_backend_operations::BackendHttpOperation},
    jobs::{
        camera_frame_status_tracker::{CameraFrameHeadCommand, CameraFrameStatusTracker},
        camera_line_detection_refresh::CameraLineDetectionCacheState,
        public_camera_frame_service::{
            PendingPublicCameraFrameServiceRead, PublicCameraFrameServicePort,
            PublicCameraFrameServiceResult, PublicCameraFrameServiceStart,
            begin_public_camera_frame_service,
        },
        public_camera_line_detection_cache::{
            PendingPublicCameraLineDetectionCacheRead, PublicCameraLineDetectionCachePort,
            PublicCameraLineDetectionCacheReadStart, begin_public_camera_line_detection_cache_read,
        },
        wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::{WsfRefreshTerminalCache, WsfRefreshTerminalCacheRead},
        wsf_vessel_model_cache::WsfVesselModelCacheRead,
    },
    persistence::wsf_terminal_docks_sql::WsfTerminalDockSqlTransport,
};

use super::{
    bulletin_refresh::{
        BulletinFreshness, BulletinReadMethod, BulletinRefreshAdmission, BulletinRefreshGate,
        BulletinRefreshWait,
    },
    camera_line_detection::CameraLineDetectionReadOutcome,
    current_schedule::CurrentServiceDate,
    ordinary_api_dispatch::{
        OrdinaryApiEndpoint, OrdinaryApiResolution, OrdinaryApiResolutionKind,
        RouteParameterDecodeError,
    },
    public_schedule_json::ScheduleWireError,
    public_schedule_route_wire::{
        PublicScheduleReadMethod, PublicScheduleRouteErrorPort, PublicScheduleRouteStatusPort,
        PublicScheduleWireResponse, read_public_schedule_route,
    },
    public_schedule_service::{
        PublicScheduleActivePort, PublicScheduleInput, PublicScheduleService,
    },
    public_schedule_wire::PublicScheduleLiveWire,
    vessel_refresh::{VesselRefreshAdmission, VesselRefreshGate, VesselRefreshWait},
    wsf_public_route_wire::{WsfPublicReadMethod, WsfPublicRouteStatusPort, WsfPublicWireResponse},
    wsf_public_routes::{
        WsfPublicRefreshWorkerStopped, finish_wsf_bulletin_refresh_route,
        finish_wsf_vessel_refresh_route, read_wsf_bulletin_freshness_route,
        read_wsf_terminal_detail_route, read_wsf_terminal_directory_route,
        read_wsf_vessel_detail_route, read_wsf_vessel_directory_route,
        read_wsf_vessel_snapshot_route, write_wsf_camera_frame_route,
        write_wsf_camera_line_detection_route,
    },
    wsf_terminal_public_wire::WsfTerminalPublicDockWarning,
};

const LIST_TERMINALS: &str = "listTerminals";
const GET_TERMINAL: &str = "getTerminal";
const GET_BULLETIN_FRESHNESS: &str = "getBulletinFreshness";
const GET_CURRENT_SCHEDULE: &str = "getCurrentSchedule";
const GET_DATED_SCHEDULE: &str = "getDatedSchedule";
const LIST_VESSELS: &str = "listVessels";
const GET_VESSEL_SNAPSHOT: &str = "getVesselSnapshot";
const GET_VESSEL: &str = "getVessel";
const GET_CAMERA_FRAMES: &str = "getCameraFrames";
const GET_CAMERA_LINE_DETECTION: &str = "getCameraLineDetection";
const REFRESH_VESSELS: &str = "refreshVesselsInternal";
const REFRESH_BULLETINS: &str = "http.api-terminals.post.api-terminals-bulletins-refresh";

/// Already-decoded query values supplied by the installed ordinary query boundary.
#[derive(Clone, Copy, Debug, Default)]
pub struct WsfOrdinaryDispatchInput<'request> {
    pub camera_ids: &'request [String],
}

/// A nonterminal return to an already-installed ordinary middleware owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfOrdinaryDispatchHandoff {
    OrdinaryMiddleware,
    NotWsfOrdinary,
    RouteParameters(RouteParameterDecodeError),
    MissingRouteParameter(&'static str),
}

/// The exact canonical declaration retained by one selected route.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WsfOrdinaryOperation {
    Public(&'static PublicApiOperation),
    Registered(&'static BackendHttpOperation),
}

impl WsfOrdinaryOperation {
    /// Return the canonical generated identity without substituting a local route name.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Public(operation) => operation.operation_id,
            Self::Registered(operation) => operation.id,
        }
    }
}

/// Preserve GET versus the installed implicit HEAD branch for the response sender.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfOrdinaryReadMethod {
    Get,
    Head,
}

impl WsfOrdinaryReadMethod {
    /// Project the method into the ordinary WSF buffered response owner.
    pub const fn wsf(self) -> WsfPublicReadMethod {
        match self {
            Self::Get => WsfPublicReadMethod::Get,
            Self::Head => WsfPublicReadMethod::Head,
        }
    }

    /// Project the method into the schedule buffered response owner.
    pub const fn schedule(self) -> PublicScheduleReadMethod {
        match self {
            Self::Get => PublicScheduleReadMethod::Get,
            Self::Head => PublicScheduleReadMethod::Head,
        }
    }

    /// Project the method into the bulletin freshness handler.
    const fn bulletin(self) -> BulletinReadMethod {
        match self {
            Self::Get => BulletinReadMethod::Get,
            Self::Head => BulletinReadMethod::Head,
        }
    }
}

/// Existing handler family selected by one canonical WSF operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfOrdinaryRouteFamily {
    TerminalDirectory,
    TerminalDetail,
    BulletinFreshness,
    CurrentSchedule,
    DatedSchedule,
    VesselDirectory,
    VesselSnapshot,
    VesselDetail,
    CameraFrames,
    CameraLineDetection,
    VesselRefresh,
    BulletinRefresh,
}

/// A canonical route ready for its existing handler, or a nonterminal handoff.
pub enum WsfOrdinaryDispatch {
    Route(WsfOrdinaryRoute),
    Handoff(WsfOrdinaryDispatchHandoff),
}

/// Every selected public WSF registration grouped by its actual route owner.
pub enum WsfOrdinaryRoute {
    TerminalDirectory(WsfTerminalDirectoryRoute),
    TerminalDetail(WsfTerminalDetailRoute),
    BulletinFreshness(WsfBulletinFreshnessRoute),
    CurrentSchedule(WsfCurrentScheduleRoute),
    DatedSchedule(WsfDatedScheduleRoute),
    VesselDirectory(WsfVesselDirectoryRoute),
    VesselSnapshot(WsfVesselSnapshotRoute),
    VesselDetail(WsfVesselDetailRoute),
    CameraFrames(WsfCameraFramesRoute),
    CameraLineDetection(WsfCameraLineDetectionRoute),
    VesselRefresh(WsfVesselRefreshRoute),
    BulletinRefresh(WsfBulletinRefreshRoute),
}

impl WsfOrdinaryRoute {
    /// Return the exact generated operation retained by the ordinary resolver.
    pub const fn operation(&self) -> WsfOrdinaryOperation {
        match self {
            Self::TerminalDirectory(route) => route.operation,
            Self::TerminalDetail(route) => route.operation,
            Self::BulletinFreshness(route) => route.operation,
            Self::CurrentSchedule(route) => route.operation,
            Self::DatedSchedule(route) => route.operation,
            Self::VesselDirectory(route) => route.operation,
            Self::VesselSnapshot(route) => route.operation,
            Self::VesselDetail(route) => route.operation,
            Self::CameraFrames(route) => route.operation,
            Self::CameraLineDetection(route) => route.operation,
            Self::VesselRefresh(route) => route.operation,
            Self::BulletinRefresh(route) => route.operation,
        }
    }

    /// Return the existing handler family without consuming its decoded input.
    pub const fn family(&self) -> WsfOrdinaryRouteFamily {
        match self {
            Self::TerminalDirectory(_) => WsfOrdinaryRouteFamily::TerminalDirectory,
            Self::TerminalDetail(_) => WsfOrdinaryRouteFamily::TerminalDetail,
            Self::BulletinFreshness(_) => WsfOrdinaryRouteFamily::BulletinFreshness,
            Self::CurrentSchedule(_) => WsfOrdinaryRouteFamily::CurrentSchedule,
            Self::DatedSchedule(_) => WsfOrdinaryRouteFamily::DatedSchedule,
            Self::VesselDirectory(_) => WsfOrdinaryRouteFamily::VesselDirectory,
            Self::VesselSnapshot(_) => WsfOrdinaryRouteFamily::VesselSnapshot,
            Self::VesselDetail(_) => WsfOrdinaryRouteFamily::VesselDetail,
            Self::CameraFrames(_) => WsfOrdinaryRouteFamily::CameraFrames,
            Self::CameraLineDetection(_) => WsfOrdinaryRouteFamily::CameraLineDetection,
            Self::VesselRefresh(_) => WsfOrdinaryRouteFamily::VesselRefresh,
            Self::BulletinRefresh(_) => WsfOrdinaryRouteFamily::BulletinRefresh,
        }
    }

    /// Return the retained GET or implicit HEAD branch for read routes only.
    pub const fn read_method(&self) -> Option<WsfOrdinaryReadMethod> {
        match self {
            Self::TerminalDirectory(route) => Some(route.method),
            Self::TerminalDetail(route) => Some(route.method),
            Self::BulletinFreshness(route) => Some(route.method),
            Self::CurrentSchedule(route) => Some(route.method),
            Self::DatedSchedule(route) => Some(route.method),
            Self::VesselDirectory(route) => Some(route.method),
            Self::VesselSnapshot(route) => Some(route.method),
            Self::VesselDetail(route) => Some(route.method),
            Self::CameraFrames(route) => Some(route.method),
            Self::CameraLineDetection(route) => Some(route.method),
            Self::VesselRefresh(_) | Self::BulletinRefresh(_) => None,
        }
    }
}

/// One terminal-directory read retaining canonical identity and method.
pub struct WsfTerminalDirectoryRoute {
    operation: WsfOrdinaryOperation,
    method: WsfOrdinaryReadMethod,
}

impl WsfTerminalDirectoryRoute {
    /// Execute the actual live terminal-directory route owner.
    pub async fn execute<A, T, W, S>(
        self,
        cache: WsfRefreshTerminalCacheRead<WsfRouteStaticMetadata>,
        dock_transport: &mut T,
        warn: &mut W,
        bulletin_authority: &mut A,
        status: &mut S,
    ) -> WsfPublicWireResponse
    where
        A: WsfBulletinNormalizationAuthority,
        T: WsfTerminalDockSqlTransport,
        W: FnMut(WsfTerminalPublicDockWarning),
        S: WsfPublicRouteStatusPort,
    {
        read_wsf_terminal_directory_route(cache, dock_transport, warn, bulletin_authority, status)
            .await
    }
}

/// One decoded terminal-detail read retaining canonical identity and method.
pub struct WsfTerminalDetailRoute {
    operation: WsfOrdinaryOperation,
    method: WsfOrdinaryReadMethod,
    terminal_id: String,
}

impl WsfTerminalDetailRoute {
    /// Borrow the decoded terminal identity selected for the actual handler.
    pub fn terminal_id(&self) -> &str {
        &self.terminal_id
    }

    /// Execute the actual terminal-detail route owner with the decoded identity.
    pub async fn execute<A, T, W, S>(
        self,
        cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
        dock_transport: &mut T,
        warn: &mut W,
        bulletin_authority: &mut A,
        status: &mut S,
    ) -> WsfPublicWireResponse
    where
        A: WsfBulletinNormalizationAuthority,
        T: WsfTerminalDockSqlTransport,
        W: FnMut(WsfTerminalPublicDockWarning),
        S: WsfPublicRouteStatusPort,
    {
        read_wsf_terminal_detail_route(
            cache,
            &self.terminal_id,
            dock_transport,
            warn,
            bulletin_authority,
            status,
        )
        .await
    }
}

/// One bulletin-freshness read retaining the exact GET or HEAD branch.
pub struct WsfBulletinFreshnessRoute {
    operation: WsfOrdinaryOperation,
    method: WsfOrdinaryReadMethod,
}

impl WsfBulletinFreshnessRoute {
    /// Retain the admitted GET or HEAD independently of fleet cache dispatch.
    pub(super) const fn read_method(&self) -> WsfOrdinaryReadMethod {
        self.method
    }

    /// Execute the existing freshness handler without consulting refresh admission.
    pub fn execute<S>(
        self,
        source: &impl BulletinFreshness,
        status: &mut S,
    ) -> WsfPublicWireResponse
    where
        S: WsfPublicRouteStatusPort,
    {
        read_wsf_bulletin_freshness_route(self.method.bulletin(), source, status)
    }
}

/// One decoded current-schedule read awaiting the runtime's typed service date.
pub struct WsfCurrentScheduleRoute {
    operation: WsfOrdinaryOperation,
    method: WsfOrdinaryReadMethod,
    departing_id: String,
    arriving_id: String,
}

impl WsfCurrentScheduleRoute {
    /// Borrow the decoded directional terminal identities.
    pub fn terminal_ids(&self) -> (&str, &str) {
        (&self.departing_id, &self.arriving_id)
    }

    /// Execute the active schedule owner with the runtime-validated current service date.
    pub async fn execute<P>(
        self,
        service: &PublicScheduleService,
        date: CurrentServiceDate<'_>,
        ports: &mut P,
    ) -> Result<PublicScheduleWireResponse, ScheduleWireError>
    where
        P: PublicScheduleActivePort
            + PublicScheduleRouteStatusPort
            + PublicScheduleRouteErrorPort<
                <P as crate::jobs::public_schedule_historical_read::PublicScheduleHistoricalPort>::Error,
            >,
        P::LiveSnapshot: PublicScheduleLiveWire,
    {
        read_public_schedule_route(
            service,
            PublicScheduleInput {
                arriving_id: &self.arriving_id,
                date: date.as_str(),
                departing_id: &self.departing_id,
            },
            ports,
        )
        .await
    }
}

/// One fully decoded explicitly dated schedule read.
pub struct WsfDatedScheduleRoute {
    operation: WsfOrdinaryOperation,
    method: WsfOrdinaryReadMethod,
    departing_id: String,
    arriving_id: String,
    date: String,
}

impl WsfDatedScheduleRoute {
    /// Borrow the exact decoded path inputs passed to the active schedule owner.
    pub fn input(&self) -> PublicScheduleInput<'_> {
        PublicScheduleInput {
            arriving_id: &self.arriving_id,
            date: &self.date,
            departing_id: &self.departing_id,
        }
    }

    /// Execute the actual active schedule route without adding provider authority.
    pub async fn execute<P>(
        self,
        service: &PublicScheduleService,
        ports: &mut P,
    ) -> Result<PublicScheduleWireResponse, ScheduleWireError>
    where
        P: PublicScheduleActivePort
            + PublicScheduleRouteStatusPort
            + PublicScheduleRouteErrorPort<
                <P as crate::jobs::public_schedule_historical_read::PublicScheduleHistoricalPort>::Error,
            >,
        P::LiveSnapshot: PublicScheduleLiveWire,
    {
        let input = PublicScheduleInput {
            arriving_id: &self.arriving_id,
            date: &self.date,
            departing_id: &self.departing_id,
        };
        read_public_schedule_route(service, input, ports).await
    }
}

/// One vessel-directory read retaining canonical identity and method.
pub struct WsfVesselDirectoryRoute {
    operation: WsfOrdinaryOperation,
    method: WsfOrdinaryReadMethod,
}

impl WsfVesselDirectoryRoute {
    /// Execute the actual held-vessel directory route owner.
    pub fn execute<S>(
        self,
        cache: &WsfVesselModelCacheRead,
        status: &mut S,
    ) -> WsfPublicWireResponse
    where
        S: WsfPublicRouteStatusPort,
    {
        read_wsf_vessel_directory_route(cache, status)
    }
}

/// One coherent vessel-snapshot read retaining canonical identity and method.
pub struct WsfVesselSnapshotRoute {
    operation: WsfOrdinaryOperation,
    method: WsfOrdinaryReadMethod,
}

impl WsfVesselSnapshotRoute {
    /// Execute the actual held-vessel snapshot route owner.
    pub fn execute<S>(
        self,
        cache: &WsfVesselModelCacheRead,
        status: &mut S,
    ) -> WsfPublicWireResponse
    where
        S: WsfPublicRouteStatusPort,
    {
        read_wsf_vessel_snapshot_route(cache, status)
    }
}

/// One decoded vessel-detail read retaining canonical identity and method.
pub struct WsfVesselDetailRoute {
    operation: WsfOrdinaryOperation,
    method: WsfOrdinaryReadMethod,
    vessel_id: String,
}

impl WsfVesselDetailRoute {
    /// Borrow the decoded vessel identity selected for the actual handler.
    pub fn vessel_id(&self) -> &str {
        &self.vessel_id
    }

    /// Execute the actual vessel-detail route owner with the decoded identity.
    pub fn execute<S>(
        self,
        cache: &WsfVesselModelCacheRead,
        status: &mut S,
    ) -> WsfPublicWireResponse
    where
        S: WsfPublicRouteStatusPort,
    {
        read_wsf_vessel_detail_route(cache, &self.vessel_id, status)
    }
}

/// Synchronous wire output or pending actual camera-frame tracker custody.
pub enum WsfCameraFramesStart {
    Ready(WsfPublicWireResponse),
    Pending {
        commands: Vec<CameraFrameHeadCommand>,
        read: PendingPublicCameraFrameServiceRead,
    },
}

/// One public camera-frame read retaining already-decoded requested ids.
pub struct WsfCameraFramesRoute {
    operation: WsfOrdinaryOperation,
    method: WsfOrdinaryReadMethod,
    camera_ids: Vec<String>,
}

impl WsfCameraFramesRoute {
    /// Borrow the decoded camera ids supplied by the ordinary query owner.
    pub fn camera_ids(&self) -> &[String] {
        &self.camera_ids
    }

    /// Begin the actual frame service and wrap only an already-ready result.
    pub fn begin<P, S>(
        &self,
        tracker: &mut CameraFrameStatusTracker,
        port: &mut P,
        status: &mut S,
    ) -> WsfCameraFramesStart
    where
        P: PublicCameraFrameServicePort,
        S: WsfPublicRouteStatusPort,
    {
        match begin_public_camera_frame_service(tracker, &self.camera_ids, port) {
            PublicCameraFrameServiceStart::Ready(result) => {
                WsfCameraFramesStart::Ready(write_wsf_camera_frame_route(&result, status))
            }
            PublicCameraFrameServiceStart::Pending { commands, read } => {
                WsfCameraFramesStart::Pending { commands, read }
            }
        }
    }

    /// Wrap one actual settled frame-service result without starting transport work.
    pub fn finish<S>(
        &self,
        result: &PublicCameraFrameServiceResult,
        status: &mut S,
    ) -> WsfPublicWireResponse
    where
        S: WsfPublicRouteStatusPort,
    {
        write_wsf_camera_frame_route(result, status)
    }
}

/// Synchronous wire output or pending actual camera-line cache custody.
pub enum WsfCameraLineDetectionStart {
    Ready(WsfPublicWireResponse),
    Pending(PendingPublicCameraLineDetectionCacheRead),
}

/// One public camera-line read retaining already-decoded requested ids.
pub struct WsfCameraLineDetectionRoute {
    operation: WsfOrdinaryOperation,
    method: WsfOrdinaryReadMethod,
    camera_ids: Vec<String>,
}

impl WsfCameraLineDetectionRoute {
    /// Borrow the decoded camera ids supplied by the ordinary query owner.
    pub fn camera_ids(&self) -> &[String] {
        &self.camera_ids
    }

    /// Begin the actual cached-only line-detection owner and wrap ready output.
    pub fn begin<P, S>(
        &self,
        configured_camera_ids: &[String],
        cache: &CameraLineDetectionCacheState<crate::contract::CameraLineDetectionStatus>,
        port: &mut P,
        status: &mut S,
    ) -> WsfCameraLineDetectionStart
    where
        P: PublicCameraLineDetectionCachePort,
        S: WsfPublicRouteStatusPort,
    {
        match begin_public_camera_line_detection_cache_read(
            &self.camera_ids,
            configured_camera_ids,
            cache,
            port,
        ) {
            PublicCameraLineDetectionCacheReadStart::Ready(outcome) => {
                WsfCameraLineDetectionStart::Ready(write_wsf_camera_line_detection_route(
                    &outcome, status,
                ))
            }
            PublicCameraLineDetectionCacheReadStart::Pending(read) => {
                WsfCameraLineDetectionStart::Pending(read)
            }
        }
    }

    /// Wrap one actual settled cached-only outcome without granting refresh authority.
    pub fn finish<S>(
        &self,
        outcome: &CameraLineDetectionReadOutcome,
        status: &mut S,
    ) -> WsfPublicWireResponse
    where
        S: WsfPublicRouteStatusPort,
    {
        write_wsf_camera_line_detection_route(outcome, status)
    }
}

/// One canonical vessel-refresh POST retaining existing gate and route ownership.
pub struct WsfVesselRefreshRoute {
    operation: WsfOrdinaryOperation,
}

impl WsfVesselRefreshRoute {
    /// Claim or join the existing process-local vessel refresh flight.
    pub fn admit(&self, gate: &VesselRefreshGate) -> VesselRefreshAdmission {
        gate.admit()
    }

    /// Finish one admitted waiter through the actual vessel-refresh wire route.
    pub async fn finish<S>(
        &self,
        wait: VesselRefreshWait,
        cache: &WsfVesselModelCacheRead,
        status: &mut S,
    ) -> Result<WsfPublicWireResponse, WsfPublicRefreshWorkerStopped>
    where
        S: WsfPublicRouteStatusPort,
    {
        finish_wsf_vessel_refresh_route(wait, cache, status).await
    }
}

/// One canonical bulletin-refresh POST retaining existing gate and route ownership.
pub struct WsfBulletinRefreshRoute {
    operation: WsfOrdinaryOperation,
}

impl WsfBulletinRefreshRoute {
    /// Read freshness and claim or join the existing bulletin refresh flight.
    pub fn admit(
        &self,
        gate: &BulletinRefreshGate,
        source: &impl BulletinFreshness,
    ) -> BulletinRefreshAdmission {
        gate.admit(source)
    }

    /// Finish one admitted waiter through the actual bulletin-refresh wire route.
    pub async fn finish<S>(
        &self,
        wait: BulletinRefreshWait,
        source: &impl BulletinFreshness,
        status: &mut S,
    ) -> Result<WsfPublicWireResponse, WsfPublicRefreshWorkerStopped>
    where
        S: WsfPublicRouteStatusPort,
    {
        finish_wsf_bulletin_refresh_route(wait, source, status).await
    }
}

/// Dispatch one canonical WSF operation without owning any outer error response.
pub fn dispatch_wsf_ordinary(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: WsfOrdinaryDispatchInput<'_>,
) -> WsfOrdinaryDispatch {
    let endpoint = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(endpoint) => endpoint,
        _ => {
            return WsfOrdinaryDispatch::Handoff(WsfOrdinaryDispatchHandoff::OrdinaryMiddleware);
        }
    };
    let operation = match endpoint {
        // accept only reviewed public wsf identities
        OrdinaryApiEndpoint::Public(operation)
            if is_wsf_public_operation(operation.operation_id) =>
        {
            WsfOrdinaryOperation::Public(operation)
        }
        // retain the separately registered bulletin post
        OrdinaryApiEndpoint::Registered(operation) if operation.id == REFRESH_BULLETINS => {
            WsfOrdinaryOperation::Registered(operation)
        }
        _ => {
            return WsfOrdinaryDispatch::Handoff(WsfOrdinaryDispatchHandoff::NotWsfOrdinary);
        }
    };
    let parameters = match resolution.decode_parameters() {
        Ok(parameters) => parameters,
        Err(error) => {
            return WsfOrdinaryDispatch::Handoff(WsfOrdinaryDispatchHandoff::RouteParameters(
                error,
            ));
        }
    };
    let method = read_method(resolution.ingress().request().method);
    dispatch_wsf_operation(operation, method, &parameters, input)
}

/// Bind one retained canonical identity to its actual typed handler route.
fn dispatch_wsf_operation(
    operation: WsfOrdinaryOperation,
    method: WsfOrdinaryReadMethod,
    parameters: &[super::ordinary_api_dispatch::DecodedRouteParameter<'_>],
    input: WsfOrdinaryDispatchInput<'_>,
) -> WsfOrdinaryDispatch {
    let route = match operation.id() {
        LIST_TERMINALS => {
            WsfOrdinaryRoute::TerminalDirectory(WsfTerminalDirectoryRoute { operation, method })
        }
        GET_TERMINAL => WsfOrdinaryRoute::TerminalDetail(WsfTerminalDetailRoute {
            operation,
            method,
            terminal_id: match parameter(parameters, "terminalId") {
                Ok(value) => value,
                Err(handoff) => return WsfOrdinaryDispatch::Handoff(handoff),
            },
        }),
        GET_BULLETIN_FRESHNESS => {
            WsfOrdinaryRoute::BulletinFreshness(WsfBulletinFreshnessRoute { operation, method })
        }
        GET_CURRENT_SCHEDULE => WsfOrdinaryRoute::CurrentSchedule(WsfCurrentScheduleRoute {
            operation,
            method,
            departing_id: match parameter(parameters, "departingId") {
                Ok(value) => value,
                Err(handoff) => return WsfOrdinaryDispatch::Handoff(handoff),
            },
            arriving_id: match parameter(parameters, "arrivingId") {
                Ok(value) => value,
                Err(handoff) => return WsfOrdinaryDispatch::Handoff(handoff),
            },
        }),
        GET_DATED_SCHEDULE => WsfOrdinaryRoute::DatedSchedule(WsfDatedScheduleRoute {
            operation,
            method,
            departing_id: match parameter(parameters, "departingId") {
                Ok(value) => value,
                Err(handoff) => return WsfOrdinaryDispatch::Handoff(handoff),
            },
            arriving_id: match parameter(parameters, "arrivingId") {
                Ok(value) => value,
                Err(handoff) => return WsfOrdinaryDispatch::Handoff(handoff),
            },
            date: match parameter(parameters, "date") {
                Ok(value) => value,
                Err(handoff) => return WsfOrdinaryDispatch::Handoff(handoff),
            },
        }),
        LIST_VESSELS => {
            WsfOrdinaryRoute::VesselDirectory(WsfVesselDirectoryRoute { operation, method })
        }
        GET_VESSEL_SNAPSHOT => {
            WsfOrdinaryRoute::VesselSnapshot(WsfVesselSnapshotRoute { operation, method })
        }
        GET_VESSEL => WsfOrdinaryRoute::VesselDetail(WsfVesselDetailRoute {
            operation,
            method,
            vessel_id: match parameter(parameters, "vesselId") {
                Ok(value) => value,
                Err(handoff) => return WsfOrdinaryDispatch::Handoff(handoff),
            },
        }),
        GET_CAMERA_FRAMES => WsfOrdinaryRoute::CameraFrames(WsfCameraFramesRoute {
            operation,
            method,
            camera_ids: input.camera_ids.to_vec(),
        }),
        GET_CAMERA_LINE_DETECTION => {
            WsfOrdinaryRoute::CameraLineDetection(WsfCameraLineDetectionRoute {
                operation,
                method,
                camera_ids: input.camera_ids.to_vec(),
            })
        }
        REFRESH_VESSELS => WsfOrdinaryRoute::VesselRefresh(WsfVesselRefreshRoute { operation }),
        REFRESH_BULLETINS => {
            WsfOrdinaryRoute::BulletinRefresh(WsfBulletinRefreshRoute { operation })
        }
        _ => {
            return WsfOrdinaryDispatch::Handoff(WsfOrdinaryDispatchHandoff::NotWsfOrdinary);
        }
    };
    WsfOrdinaryDispatch::Route(route)
}

/// Recognize only the reviewed public WSF identities from the sealed operation table.
fn is_wsf_public_operation(operation_id: &str) -> bool {
    matches!(
        operation_id,
        LIST_TERMINALS
            | GET_TERMINAL
            | GET_BULLETIN_FRESHNESS
            | GET_CURRENT_SCHEDULE
            | GET_DATED_SCHEDULE
            | LIST_VESSELS
            | GET_VESSEL_SNAPSHOT
            | GET_VESSEL
            | GET_CAMERA_FRAMES
            | GET_CAMERA_LINE_DETECTION
            | REFRESH_VESSELS
    )
}

/// Project only methods already admitted by a matching canonical read registration.
fn read_method(method: &str) -> WsfOrdinaryReadMethod {
    match method {
        "HEAD" => WsfOrdinaryReadMethod::Head,
        _ => WsfOrdinaryReadMethod::Get,
    }
}

/// Copy one actual decoded route component, never its encoded request spelling.
fn parameter(
    parameters: &[super::ordinary_api_dispatch::DecodedRouteParameter<'_>],
    name: &'static str,
) -> Result<String, WsfOrdinaryDispatchHandoff> {
    parameters
        .iter()
        .find(|parameter| parameter.name == name)
        .map(|parameter| parameter.value.to_string())
        .ok_or(WsfOrdinaryDispatchHandoff::MissingRouteParameter(name))
}

#[cfg(test)]
#[path = "wsf_ordinary_dispatch_tests.rs"]
mod tests;
