//! Select one public WSF, public non-WSF, or OTA owner before building request-local ports.

use std::future::Future;

use js_json_text::Json;

use crate::{
    http::{
        buffered_response_writer::BufferedResponseSink,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
    },
    jobs::{
        public_camera_frame_service::PublicCameraFrameServicePort,
        public_camera_line_detection_cache::PublicCameraLineDetectionCachePort,
    },
};

use super::{
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_application_dispatch::{
        OrdinaryApplicationFamily, OrdinaryApplicationSelection, select_ordinary_application,
    },
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_ota_schedule_terminal_application::{
        OrdinaryOtaScheduleTerminalPorts, execute_ordinary_ota_schedule_terminal,
    },
    ordinary_public_terminal_application::{
        OrdinaryPublicTerminalPorts, execute_ordinary_public_terminal,
    },
    ordinary_wsf_camera_application::OrdinaryWsfCameraPorts,
    ordinary_wsf_camera_terminal_application::{
        OrdinaryWsfCameraTerminal, execute_ordinary_wsf_camera_terminal,
    },
    ordinary_wsf_refresh_terminal_application::{
        OrdinaryWsfRefreshTerminalHandoff, OrdinaryWsfRefreshTerminalPorts,
        execute_ordinary_wsf_refresh_terminal,
    },
    ota_manifest::{OtaManifestEffects, OtaManifestJson},
    public_nonwsf_dispatch::PublicNonWsfDispatchInput,
    public_schedule_route_wire::PublicScheduleRouteStatusPort,
    public_schedule_service::PublicScheduleCachePort,
    public_schedule_wire::PublicScheduleLiveWire,
    wsf_ordinary_dispatch::{
        WsfOrdinaryDispatch, WsfOrdinaryDispatchInput, WsfOrdinaryRouteFamily,
        dispatch_wsf_ordinary,
    },
};

/// The four disjoint existing terminal owners behind this source-only root.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryPublicWsfRootFamily {
    Public,
    Camera,
    Refresh,
    OtaSchedule,
}

/// Preserve an unopened factory or the exact completion returned by the selected leaf.
#[expect(
    clippy::large_enum_variant,
    reason = "an unselected request retains its linear parser and unopened factory without heap allocation"
)]
pub enum OrdinaryPublicWsfRootOutcome<'request, T, F, C> {
    Completed(C),
    Other {
        dispatch: OrdinaryParsedDispatch<'request, T>,
        make_bundle: F,
    },
}

/// Retain intake failure metadata with the admitted request that selected it.
#[expect(
    clippy::large_enum_variant,
    reason = "intake failure retains the exact admitted request inline for its response owner"
)]
pub enum OrdinaryPublicWsfRootError<'request, T, I, E> {
    Intake {
        dispatch: OrdinaryParsedDispatch<'request, T>,
        error: I,
    },
    Terminal(E),
}

mod sealed {
    pub trait Bundle {}
}
pub struct OrdinaryPublicWsfSelectionProof(());

/// One statically typed existing terminal owner.
pub trait OrdinaryPublicWsfRootBundle<'request, T, O>: sealed::Bundle + Sized
where
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryPublicWsfRootFamily;
    type Completion;
    type Error;
    fn run_selected(
        self,
        _: OrdinaryPublicWsfSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> impl Future<Output = Result<Self::Completion, Self::Error>>;
}

/// Resolve an exact existing owner without opening a request-local factory.
pub fn select_ordinary_public_wsf_root_family<T>(
    dispatch: &OrdinaryParsedDispatch<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<OrdinaryPublicWsfRootFamily> {
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return None;
    };
    let resolution = request.resolution(environment);
    let OrdinaryApplicationSelection::Route(application) = select_ordinary_application(&resolution)
    else {
        return None;
    };
    match application.family() {
        OrdinaryApplicationFamily::PublicNonWsf => Some(OrdinaryPublicWsfRootFamily::Public),
        OrdinaryApplicationFamily::OtaSchedule => Some(OrdinaryPublicWsfRootFamily::OtaSchedule),
        OrdinaryApplicationFamily::Wsf => {
            match dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default()) {
                WsfOrdinaryDispatch::Route(route) => Some(match route.family() {
                    WsfOrdinaryRouteFamily::CameraFrames
                    | WsfOrdinaryRouteFamily::CameraLineDetection => {
                        OrdinaryPublicWsfRootFamily::Camera
                    }
                    WsfOrdinaryRouteFamily::VesselRefresh
                    | WsfOrdinaryRouteFamily::BulletinRefresh => {
                        OrdinaryPublicWsfRootFamily::Refresh
                    }
                    _ => OrdinaryPublicWsfRootFamily::Public,
                }),
                WsfOrdinaryDispatch::Handoff(_) => None,
            }
        }
        _ => None,
    }
}

/// Invoke a request-local factory only after the canonical terminal family is fixed.
pub async fn execute_ordinary_public_wsf_root<'request, T, B, F, I, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    make_bundle: F,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    OrdinaryPublicWsfRootOutcome<'request, T, F, B::Completion>,
    OrdinaryPublicWsfRootError<'request, T, I, B::Error>,
>
where
    O: BufferedResponseSink,
    B: OrdinaryPublicWsfRootBundle<'request, T, O>,
    F: AsyncFnOnce(&BoundOrdinaryApplicationRequest<'request, T>) -> Result<B, I>,
{
    // do not authenticate or build route-local ports for another canonical owner
    if select_ordinary_public_wsf_root_family(&dispatch, environment) != Some(B::FAMILY) {
        return Ok(OrdinaryPublicWsfRootOutcome::Other {
            dispatch,
            make_bundle,
        });
    }
    let OrdinaryParsedDispatch::Admitted(request) = &dispatch else {
        return Ok(OrdinaryPublicWsfRootOutcome::Other {
            dispatch,
            make_bundle,
        });
    };
    let bundle = match make_bundle(request).await {
        Ok(bundle) => bundle,
        Err(error) => return Err(OrdinaryPublicWsfRootError::Intake { dispatch, error }),
    };
    bundle
        .run_selected(
            OrdinaryPublicWsfSelectionProof(()),
            dispatch,
            environment,
            freshness,
            output,
        )
        .await
        .map(OrdinaryPublicWsfRootOutcome::Completed)
        .map_err(OrdinaryPublicWsfRootError::Terminal)
}

/// Existing general public read chain and its request-local decoded query input.
pub struct OrdinaryPublicReadBundle<'p, 'request, J, B, C, D, P, A, Q, W, S, F, E, FS, NS> {
    pub input: PublicNonWsfDispatchInput<'request>,
    pub json: &'p J,
    pub ports: OrdinaryPublicTerminalPorts<'p, B, C, D, P, A, Q, W, S, F, E, FS, NS>,
}
impl<J, B, C, D, P, A, Q, W, S, F, E, FS, NS> sealed::Bundle
    for OrdinaryPublicReadBundle<'_, '_, J, B, C, D, P, A, Q, W, S, F, E, FS, NS>
{
}
impl<'request, J, B, C, D, P, A, Q, W, S, F, E, FS, NS, O>
    OrdinaryPublicWsfRootBundle<'request, J::Node, O>
    for OrdinaryPublicReadBundle<'_, 'request, J, B, C, D, P, A, Q, W, S, F, E, FS, NS>
where
    J: Json,
    B: super::bulletin_refresh::BulletinFreshness,
    C: super::wsf_public_route_wire::WsfPublicRouteStatusPort,
    D: super::ordinary_schedule_read_application::OrdinaryCurrentServiceDatePort,
    P: super::public_schedule_service::PublicScheduleActivePort
        + super::public_schedule_route_wire::PublicScheduleRouteStatusPort
        + super::public_schedule_route_wire::PublicScheduleRouteErrorPort<
            <P as crate::jobs::public_schedule_historical_read::PublicScheduleHistoricalPort>::Error,
        >,
    P::LiveSnapshot: PublicScheduleLiveWire,
    A: crate::jobs::wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
    Q: crate::persistence::wsf_terminal_docks_sql::WsfTerminalDockSqlTransport,
    W: FnMut(super::wsf_terminal_public_wire::WsfTerminalPublicDockWarning),
    S: super::wsf_public_route_wire::WsfPublicRouteStatusPort,
    F: super::public_fare_catalog_service::PublicFareQueryEffects + Send + 'static,
    E: super::public_feature_read::PublicFeatureReadEffects
        + super::public_leaderboard_read::PublicLeaderboardReadEffects,
    FS: super::public_fare_route::PublicFareRouteStatusPort,
    NS: FnMut() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryPublicWsfRootFamily = OrdinaryPublicWsfRootFamily::Public;
    type Completion = Option<OrdinaryParsedDispatch<'request, J::Node>>;
    type Error = OrdinaryTerminalError<O::Error>;

    /// Delegate to the existing complete public owner chain after exact root selection.
    async fn run_selected(
        self,
        _: OrdinaryPublicWsfSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, J::Node>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<Self::Completion, Self::Error> {
        execute_ordinary_public_terminal(
            dispatch,
            environment,
            self.input,
            self.json,
            self.ports,
            freshness,
            output,
        )
        .await
    }
}

/// Existing camera owner, retaining pending frame commands and line tasks.
pub struct OrdinaryPublicCameraBundle<'p, 'request, F, L, S> {
    pub camera_ids: &'request [String],
    pub ports: OrdinaryWsfCameraPorts<'p, F, L, S>,
}
impl<F, L, S> sealed::Bundle for OrdinaryPublicCameraBundle<'_, '_, F, L, S> {}
impl<'request, T, F, L, S, O> OrdinaryPublicWsfRootBundle<'request, T, O>
    for OrdinaryPublicCameraBundle<'_, 'request, F, L, S>
where
    F: PublicCameraFrameServicePort,
    L: PublicCameraLineDetectionCachePort,
    S: super::wsf_public_route_wire::WsfPublicRouteStatusPort,
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryPublicWsfRootFamily = OrdinaryPublicWsfRootFamily::Camera;
    type Completion = OrdinaryWsfCameraTerminal<'request, T>;
    type Error = OrdinaryTerminalError<O::Error>;

    /// Preserve frame-command or line-task custody returned by the selected camera owner.
    async fn run_selected(
        self,
        _: OrdinaryPublicWsfSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<Self::Completion, Self::Error> {
        execute_ordinary_wsf_camera_terminal(
            dispatch,
            environment,
            self.camera_ids,
            self.ports,
            freshness,
            output,
        )
    }
}

/// Existing refresh owner retaining join/start decisions.
pub struct OrdinaryPublicRefreshBundle<'p, B, S> {
    pub ports: OrdinaryWsfRefreshTerminalPorts<'p, B, S>,
}
impl<B, S> sealed::Bundle for OrdinaryPublicRefreshBundle<'_, B, S> {}
impl<'request, T, B, S, O> OrdinaryPublicWsfRootBundle<'request, T, O>
    for OrdinaryPublicRefreshBundle<'_, B, S>
where
    B: super::bulletin_refresh::BulletinFreshness,
    S: super::wsf_public_route_wire::WsfPublicRouteStatusPort,
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryPublicWsfRootFamily = OrdinaryPublicWsfRootFamily::Refresh;
    type Completion = Option<OrdinaryWsfRefreshTerminalHandoff<'request, T>>;
    type Error = OrdinaryTerminalError<O::Error>;

    /// Preserve join or unique-start custody returned by the selected refresh owner.
    async fn run_selected(
        self,
        _: OrdinaryPublicWsfSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<Self::Completion, Self::Error> {
        execute_ordinary_wsf_refresh_terminal(dispatch, environment, self.ports, freshness, output)
    }
}

/// Existing OTA manifest and cache-only schedule owner.
pub struct OrdinaryPublicOtaBundle<'p, D, P, E> {
    pub ports: OrdinaryOtaScheduleTerminalPorts<'p, D, P, E>,
}
impl<D, P, E> sealed::Bundle for OrdinaryPublicOtaBundle<'_, D, P, E> {}
impl<'request, D, P, E, O> OrdinaryPublicWsfRootBundle<'request, OtaManifestJson, O>
    for OrdinaryPublicOtaBundle<'_, D, P, E>
where
    D: super::ordinary_schedule_read_application::OrdinaryCurrentServiceDatePort,
    P: PublicScheduleCachePort + PublicScheduleRouteStatusPort,
    P::LiveSnapshot: PublicScheduleLiveWire,
    E: OtaManifestEffects,
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryPublicWsfRootFamily = OrdinaryPublicWsfRootFamily::OtaSchedule;
    type Completion = Option<OrdinaryParsedDispatch<'request, OtaManifestJson>>;
    type Error = OrdinaryTerminalError<O::Error>;

    /// Delegate manifest and cache-only schedule POSTs to their existing terminal chain.
    async fn run_selected(
        self,
        _: OrdinaryPublicWsfSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, OtaManifestJson>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<Self::Completion, Self::Error> {
        execute_ordinary_ota_schedule_terminal(dispatch, environment, self.ports, freshness, output)
            .await
    }
}
