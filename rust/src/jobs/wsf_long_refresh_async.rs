//! Compose the admitted asynchronous WSF long refresh over one shared provider client.

use std::cell::RefCell;

use super::{
    admin_operation_run::{AdminOperationEffectAdmissionError, AdminOperationRun},
    ownership::{AdmissionError, SchedulerOwnership},
    wsf_admitted_bulletin_sql::{
        WsfAdmittedBulletinSqlError, WsfAdmittedBulletinSqlTransport, WsfBulletinSqlAdmission,
        WsfBulletinSqlEffect,
    },
    wsf_bulletin_cache::{WsfBulletinHandle, WsfBulletinNormalizationAuthority},
    wsf_bulletin_terminal_adapter::{
        WsfBulletinNotificationTaskAuthority, WsfBulletinTerminalAdapter,
    },
    wsf_camera_model_cache::{
        WsfCameraHandle, WsfCameraModelCache, WsfCameraOverrideAuthority, WsfCameraTitleComparator,
    },
    wsf_camera_refresh_async::WsfConfiguredCameraSource,
    wsf_job_json_async_provider::{
        WsfJobJsonAdmissionError, WsfJobJsonAsyncClient, WsfJobJsonAsyncTransport,
        WsfJobJsonRequestAdmission,
    },
    wsf_job_json_provider::{WsfJobJsonEndpoint, WsfJobJsonParser, WsfJobJsonProvider},
    wsf_json_provider::{WsfJsonStatus, WsfJsonTimeout},
    wsf_long_metadata_parallel::{
        WsfLongCameraError, WsfLongMetadataDrain, WsfLongMetadataFailure,
        WsfLongMetadataParallelEvent, WsfLongMetadataParallelInputs, WsfLongVesselError,
        start_wsf_long_metadata_parallel,
    },
    wsf_long_refresh::{
        WSF_LONG_REFRESH, WsfLongRefreshInvocation, WsfLongRefreshPhase, WsfLongRefreshStart,
        WsfLongRefreshState,
    },
    wsf_route_model_cache::WsfRouteModelCache,
    wsf_route_refresh_async::{
        WsfRouteDateAuthority, WsfRouteRefreshAsyncError, WsfRouteRefreshAsyncRejection,
        WsfRouteRefreshAsyncResult, WsfRouteRefreshProvider, WsfRouteStaticDataAuthority,
        refresh_wsf_routes_async,
    },
    wsf_terminal_cache_effects::{
        WsfRefreshTerminalCache, WsfTerminalCacheEffects, WsfTerminalCacheEffectsError,
        WsfTerminalRefreshMetadata,
    },
    wsf_terminal_model_cache::WsfTerminalOverrideAuthority,
    wsf_terminal_refresh::{
        WsfTerminalRefreshAsyncError, WsfTerminalRefreshResult, WsfTerminalRefreshState,
        refresh_wsf_terminals_async,
    },
    wsf_terminal_refresh_async_provider::{
        WsfTerminalRefreshBulletinPersistenceAdapter, WsfTerminalRefreshBulletinPersistenceError,
        WsfTerminalRefreshProvider, WsfTerminalRefreshProviderError,
    },
    wsf_vessel_metadata_refresh::WsfVesselMetadataState,
    wsf_vessel_model_cache::WsfVesselModelCache,
};
use crate::api::admin_operations_route::AdminOperationName;
use crate::persistence::wsf_bulletin_sql::WsfBulletinSqlTransport;

/// Revalidate one exact operation and scheduler owner at every physical start boundary.
pub struct WsfLongOperationAuthority<'a> {
    run: &'a RefCell<AdminOperationRun>,
    scheduler: &'a RefCell<SchedulerOwnership>,
}

impl<'a> WsfLongOperationAuthority<'a> {
    /// Bind the already-committed operation run and its mutable ownership state.
    pub const fn new(
        run: &'a RefCell<AdminOperationRun>,
        scheduler: &'a RefCell<SchedulerOwnership>,
    ) -> Self {
        Self { run, scheduler }
    }

    /// Construct the only admissible long-refresh client directly from this operation.
    pub fn bind_client<'owner, T, P>(
        &'owner self,
        provider: &'owner mut WsfJobJsonProvider,
        transport: &'owner mut T,
        parser: &'owner mut P,
    ) -> WsfLongBoundClient<'owner, 'a, T, P> {
        WsfLongBoundClient {
            authority: self,
            client: WsfJobJsonAsyncClient::new_admitted(provider, transport, parser, self),
        }
    }

    /// Admit one immediate effect without retaining either short RefCell borrow.
    fn start_effect<R>(
        &self,
        start: impl FnOnce(&SchedulerOwnership) -> R,
    ) -> Result<R, AdminOperationEffectAdmissionError> {
        let scheduler = self.scheduler.borrow();
        self.run
            .borrow_mut()
            .start_new_effect(&scheduler, || start(&scheduler))
    }

    /// Require the exact WSF registry operation and shared physical lease row.
    fn owns_long_refresh(&self) -> bool {
        let run = self.run.borrow();
        matches!(
            run.requested_operation(),
            AdminOperationName::WsfLongRefresh
                | AdminOperationName::WsfRefresh
                | AdminOperationName::WsfNotifyingRefresh
        ) && run.lease_operation() == AdminOperationName::WsfRefresh
    }
}

/// Own the shared provider plus its exact operation authority as one typed binding.
///
/// Private construction prevents an ungated or differently gated provider from entering
/// the outer actor. This does not rely on trait-object vtable pointer equality, which
/// can differ between Rust codegen units for the same concrete object.
pub struct WsfLongBoundClient<'owner, 'authority, T, P> {
    authority: &'owner WsfLongOperationAuthority<'authority>,
    client: WsfJobJsonAsyncClient<'owner, T, P>,
}

impl<'owner, T, P> WsfLongBoundClient<'owner, '_, T, P> {
    /// Borrow the same endpoint client for subactors under the bound operation.
    fn shared_client(&self) -> &WsfJobJsonAsyncClient<'owner, T, P> {
        &self.client
    }
}

impl WsfJobJsonRequestAdmission for WsfLongOperationAuthority<'_> {
    /// Revalidate the same committed operation before every endpoint-specific request.
    fn admit_request(
        &self,
        _endpoint: &WsfJobJsonEndpoint,
    ) -> Result<(), WsfJobJsonAdmissionError> {
        self.start_effect(|_| ()).map_err(admission_error)
    }
}

impl WsfBulletinSqlAdmission for WsfLongOperationAuthority<'_> {
    /// Revalidate the same committed operation before each serial bulletin SQL effect.
    fn admit_bulletin_sql(
        &self,
        _effect: WsfBulletinSqlEffect,
    ) -> Result<(), WsfJobJsonAdmissionError> {
        self.start_effect(|_| ()).map_err(admission_error)
    }
}

/// Report exact typed logical rejection before physical sibling or worker drain completes.
pub trait WsfLongRefreshAsyncObserver<C, V, T, F> {
    /// Observe a stage authority rejection without starting that stage.
    fn authority_failed(
        &mut self,
        phase: WsfLongRefreshPhase,
        source: &AdminOperationEffectAdmissionError,
    );

    /// Observe the Camera branch rejection while the vessel branch stays retained.
    fn camera_failed(&mut self, source: &C);

    /// Observe the vessel branch rejection while the Camera branch stays retained.
    fn vessel_failed(&mut self, source: &V);

    /// Observe the first route rejection before retained workers drain.
    fn routes_failed(&mut self, source: &WsfRouteRefreshAsyncError);

    /// Observe the serial terminal actor rejection after its last awaited effect.
    fn terminals_failed(&mut self, source: &T);

    /// Preserve every typed common-provider fallback consumed by an actual actor.
    fn provider_fallback(&mut self, endpoint: WsfLongRefreshFallbackEndpoint<'_>, source: &F);
}

/// Identify the exact endpoint whose typed source fallback was consumed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfLongRefreshFallbackEndpoint<'a> {
    Cameras,
    VesselCacheFlush,
    VerboseVessels,
    Route(&'a super::wsf_route_refresh_async::WsfRouteRefreshRequestEndpoint),
    TerminalCacheFlush,
    VerboseTerminals,
}

/// Separate logical rejection from the physical custody that settled afterward.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfLongRefreshPhysicalDrain {
    None,
    MetadataSibling { failed: bool },
    RouteWorkers { additional_failures: usize },
}

/// Report the final physical state after every admitted future has settled.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfLongRefreshAsyncCompletion {
    Overlapping,
    Completed {
        terminals: WsfTerminalRefreshResult,
        provider_status: WsfJsonStatus,
    },
    Failed {
        phase: WsfLongRefreshPhase,
        drain: WsfLongRefreshPhysicalDrain,
        provider_status: WsfJsonStatus,
    },
}

/// Reject before warming when the supplied runtime does not prove one authority chain.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfLongRefreshAsyncStartError {
    InvalidOperation,
    EffectAdmission(AdminOperationEffectAdmissionError),
    LongAdmission(AdmissionError),
}

enum SettledRouteStage {
    Continue { refreshed: bool },
    Failed { drain: WsfLongRefreshPhysicalDrain },
}

/// Group the actual long-refresh caches and authorities under one move-only invocation.
pub struct WsfLongRefreshAsyncInputs<'call, 'owner, 'authority, T, P, CS, CO, RA, BA, BN, TM, D>
where
    RA: WsfRouteStaticDataAuthority,
{
    pub client: &'call WsfLongBoundClient<'owner, 'authority, T, P>,
    pub state: &'call RefCell<WsfLongRefreshState>,
    pub invocation: WsfLongRefreshInvocation,
    pub access_code: &'call str,
    pub timeout: WsfJsonTimeout,
    pub configured_cameras: &'call mut CS,
    pub camera_cache: &'call mut WsfCameraModelCache,
    pub camera_overrides: &'call mut CO,
    pub vessel_state: &'call mut WsfVesselMetadataState,
    pub vessel_cache: &'call mut WsfVesselModelCache,
    pub route_cache: &'call mut WsfRouteModelCache<RA::StaticData>,
    pub route_static: &'call mut RA,
    pub route_dates: &'call mut dyn WsfRouteDateAuthority,
    pub route_date: &'call str,
    pub bulletin_adapter: &'call mut WsfBulletinTerminalAdapter<BA, BN>,
    pub terminal_cache: &'call mut WsfRefreshTerminalCache<RA::StaticData>,
    pub terminal_metadata: &'call mut TM,
    pub terminal_sql: &'call mut D,
    pub terminal_state: &'call mut WsfTerminalRefreshState,
    pub force_bulletins: bool,
}

/// Name the concrete terminal cache error used by the actual cache composition.
pub type WsfLongTerminalCacheError<BA, BN, TM> = WsfTerminalCacheEffectsError<
    <BA as WsfBulletinNormalizationAuthority>::HtmlError,
    <BN as WsfBulletinNotificationTaskAuthority>::Error,
    <TM as WsfTerminalOverrideAuthority<WsfBulletinHandle, WsfCameraHandle>>::Error,
    <TM as WsfCameraTitleComparator>::Error,
>;

/// Name the actual terminal actor error observed by the outer long refresh.
pub type WsfLongTerminalError<DE, CE> =
    WsfTerminalRefreshAsyncError<WsfTerminalRefreshProviderError, DE, CE>;

/// Run one physically admitted long refresh and settle every retained rejection path.
///
/// Unlike the source's logical Promise rejection, the physical guard remains occupied
/// until sibling and worker custody settles. The isolated model caches are exclusively
/// borrowed for that interval; reopening before drain would abandon accepted work.
pub async fn run_wsf_long_refresh_async<T, P, CS, CO, RA, BA, BN, TM, D, O>(
    inputs: WsfLongRefreshAsyncInputs<'_, '_, '_, T, P, CS, CO, RA, BA, BN, TM, D>,
    observer: &mut O,
) -> Result<WsfLongRefreshAsyncCompletion, WsfLongRefreshAsyncStartError>
where
    T: WsfJobJsonAsyncTransport,
    P: WsfJobJsonParser,
    CS: WsfConfiguredCameraSource,
    CO: WsfCameraOverrideAuthority,
    RA: WsfRouteStaticDataAuthority,
    BA: WsfBulletinNormalizationAuthority,
    BN: WsfBulletinNotificationTaskAuthority,
    TM: WsfTerminalRefreshMetadata
        + WsfTerminalOverrideAuthority<WsfBulletinHandle, WsfCameraHandle>
        + WsfCameraTitleComparator,
    D: WsfBulletinSqlTransport,
    D::Error: 'static,
    O: WsfLongRefreshAsyncObserver<
            WsfLongCameraError<T::Error, P::Error, CO::Error>,
            WsfLongVesselError<T::Error, P::Error>,
            WsfLongTerminalError<
                WsfTerminalRefreshBulletinPersistenceError<WsfAdmittedBulletinSqlError<D::Error>>,
                WsfLongTerminalCacheError<BA, BN, TM>,
            >,
            super::wsf_job_json_async_provider::WsfJobJsonAsyncSourceFailure<T::Error, P::Error>,
        >,
{
    // the private binding supplies the same authority for JSON, SQL, and stage admission
    let authority = inputs.client.authority;
    let client = inputs.client.shared_client();
    // another registry operation cannot borrow the WSF long-refresh guard
    if !authority.owns_long_refresh() {
        return Err(WsfLongRefreshAsyncStartError::InvalidOperation);
    }
    let token = authority
        .start_effect(|scheduler| {
            let started = WSF_LONG_REFRESH.start(
                scheduler,
                &mut inputs.state.borrow_mut(),
                inputs.invocation,
            )?;
            match started {
                WsfLongRefreshStart::Overlapping => Ok(None),
                WsfLongRefreshStart::Started(running) => running
                    .begin_async(scheduler, &mut inputs.state.borrow_mut())
                    .map(Some),
            }
        })
        .map_err(WsfLongRefreshAsyncStartError::EffectAdmission)?
        .map_err(WsfLongRefreshAsyncStartError::LongAdmission)?;
    let Some(token) = token else {
        return Ok(WsfLongRefreshAsyncCompletion::Overlapping);
    };
    client.set_warming(true);

    let mut metadata = start_wsf_long_metadata_parallel(
        client,
        WsfLongMetadataParallelInputs {
            access_code: inputs.access_code,
            timeout: inputs.timeout,
            configured_cameras: inputs.configured_cameras,
            camera_cache: inputs.camera_cache,
            camera_overrides: inputs.camera_overrides,
            vessel_state: inputs.vessel_state,
            vessel_cache: inputs.vessel_cache,
        },
    );
    let metadata_event = metadata
        .next_event()
        .await
        .expect("new metadata barrier produces one logical decision");
    match metadata_event {
        WsfLongMetadataParallelEvent::Ready { camera, vessel } => {
            if let Some(source) = camera.unavailable.as_ref() {
                observer.provider_fallback(WsfLongRefreshFallbackEndpoint::Cameras, source);
            }
            if let Some(source) = vessel.flush_unavailable.as_ref() {
                observer
                    .provider_fallback(WsfLongRefreshFallbackEndpoint::VesselCacheFlush, source);
            }
            if let Some(source) = vessel.verbose_unavailable.as_ref() {
                observer.provider_fallback(WsfLongRefreshFallbackEndpoint::VerboseVessels, source);
            }
        }
        WsfLongMetadataParallelEvent::Failed(failure) => {
            let phase = match &failure {
                WsfLongMetadataFailure::Camera(source) => {
                    client.set_warming(false);
                    observer.camera_failed(source);
                    WsfLongRefreshPhase::Cameras
                }
                WsfLongMetadataFailure::Vessel(source) => {
                    client.set_warming(false);
                    if let Some(fallback) = source.flush_unavailable.as_ref() {
                        observer.provider_fallback(
                            WsfLongRefreshFallbackEndpoint::VesselCacheFlush,
                            fallback,
                        );
                    }
                    observer.vessel_failed(source);
                    WsfLongRefreshPhase::Vessels
                }
            };
            let drained = metadata
                .next_event()
                .await
                .expect("failed metadata barrier retains one sibling result");
            let failed = match drained {
                WsfLongMetadataParallelEvent::Drained(WsfLongMetadataDrain::Camera(result)) => {
                    match result {
                        Ok(camera) => {
                            if let Some(source) = camera.unavailable.as_ref() {
                                observer.provider_fallback(
                                    WsfLongRefreshFallbackEndpoint::Cameras,
                                    source,
                                );
                            }
                            false
                        }
                        Err(_) => true,
                    }
                }
                WsfLongMetadataParallelEvent::Drained(WsfLongMetadataDrain::Vessel(result)) => {
                    match result {
                        Ok(vessel) => {
                            if let Some(source) = vessel.flush_unavailable.as_ref() {
                                observer.provider_fallback(
                                    WsfLongRefreshFallbackEndpoint::VesselCacheFlush,
                                    source,
                                );
                            }
                            if let Some(source) = vessel.verbose_unavailable.as_ref() {
                                observer.provider_fallback(
                                    WsfLongRefreshFallbackEndpoint::VerboseVessels,
                                    source,
                                );
                            }
                            false
                        }
                        Err(source) => {
                            if let Some(fallback) = source.flush_unavailable.as_ref() {
                                observer.provider_fallback(
                                    WsfLongRefreshFallbackEndpoint::VesselCacheFlush,
                                    fallback,
                                );
                            }
                            true
                        }
                    }
                }
                _ => unreachable!("metadata failure drains only its sibling"),
            };
            inputs.state.borrow_mut().finish(token);
            return Ok(WsfLongRefreshAsyncCompletion::Failed {
                phase,
                drain: WsfLongRefreshPhysicalDrain::MetadataSibling { failed },
                provider_status: client.status(),
            });
        }
        WsfLongMetadataParallelEvent::Drained(_) => {
            unreachable!("metadata drain cannot precede its first failure")
        }
    }
    drop(metadata);

    if let Err(source) = authority.start_effect(|_| ()) {
        return Ok(fail_stage(
            client,
            inputs.state,
            token,
            observer,
            WsfLongRefreshPhase::Routes,
            source,
        ));
    }
    let route_provider = WsfRouteRefreshProvider::new(client, inputs.access_code, inputs.timeout);
    let route_stage = {
        let routes = refresh_wsf_routes_async(
            &route_provider,
            inputs.route_cache,
            inputs.route_static,
            inputs.route_dates,
            inputs.route_date,
        )
        .await;
        // a route rejection may retain accepted workers beyond its logical failure
        match routes {
            Ok(WsfRouteRefreshAsyncResult::SkippedNoMates { fallback, .. }) => {
                if let Some(fallback) = fallback.as_ref() {
                    observer.provider_fallback(
                        WsfLongRefreshFallbackEndpoint::Route(&fallback.endpoint),
                        &fallback.failure,
                    );
                }
                SettledRouteStage::Continue { refreshed: false }
            }
            Ok(WsfRouteRefreshAsyncResult::Refreshed { fallbacks, .. }) => {
                for fallback in &fallbacks {
                    observer.provider_fallback(
                        WsfLongRefreshFallbackEndpoint::Route(&fallback.endpoint),
                        &fallback.failure,
                    );
                }
                SettledRouteStage::Continue { refreshed: true }
            }
            Err(rejection) => {
                // logical rejection precedes draining accepted route workers
                client.set_warming(false);
                let (error, drain) = match rejection {
                    WsfRouteRefreshAsyncRejection::Terminal { error, fallbacks } => {
                        for fallback in &fallbacks {
                            observer.provider_fallback(
                                WsfLongRefreshFallbackEndpoint::Route(&fallback.endpoint),
                                &fallback.failure,
                            );
                        }
                        (error, None)
                    }
                    WsfRouteRefreshAsyncRejection::Draining { error, drain } => {
                        (error, Some(drain))
                    }
                };
                observer.routes_failed(&error);
                let drain = match drain {
                    Some(drain) => {
                        let settled = drain.settle().await;
                        for fallback in &settled.fallbacks {
                            observer.provider_fallback(
                                WsfLongRefreshFallbackEndpoint::Route(&fallback.endpoint),
                                &fallback.failure,
                            );
                        }
                        WsfLongRefreshPhysicalDrain::RouteWorkers {
                            additional_failures: settled.additional_failures.len(),
                        }
                    }
                    None => WsfLongRefreshPhysicalDrain::None,
                };
                SettledRouteStage::Failed { drain }
            }
        }
    };
    match route_stage {
        SettledRouteStage::Continue { refreshed } => {
            // route refresh purges routes first and its paired terminal cache second
            if refreshed {
                inputs.terminal_cache.purge_removed();
            }
        }
        SettledRouteStage::Failed { drain } => {
            inputs.state.borrow_mut().finish(token);
            return Ok(WsfLongRefreshAsyncCompletion::Failed {
                phase: WsfLongRefreshPhase::Routes,
                drain,
                provider_status: client.status(),
            });
        }
    }

    if let Err(source) = authority.start_effect(|_| ()) {
        return Ok(fail_stage(
            client,
            inputs.state,
            token,
            observer,
            WsfLongRefreshPhase::Terminals,
            source,
        ));
    }
    let mut admitted_sql = WsfAdmittedBulletinSqlTransport::new(inputs.terminal_sql, authority);
    let mut persistence = WsfTerminalRefreshBulletinPersistenceAdapter::new(&mut admitted_sql);
    let mut terminal_provider = WsfTerminalRefreshProvider::new(
        client,
        &mut persistence,
        inputs.access_code,
        inputs.timeout,
    );
    let mut terminal_cache = WsfTerminalCacheEffects {
        bulletins: inputs.bulletin_adapter,
        cameras: inputs.camera_cache,
        routes: inputs.route_cache,
        terminals: inputs.terminal_cache,
        metadata: inputs.terminal_metadata,
    };
    let terminals = refresh_wsf_terminals_async(
        inputs.terminal_state,
        inputs.force_bulletins,
        &mut terminal_provider,
        &mut terminal_cache,
    )
    .await;
    // clear the logical warming flag before any rejection diagnostics
    if terminals.is_err() {
        client.set_warming(false);
    }
    let unavailable = terminal_provider.take_unavailable();
    if let Some(source) = unavailable.flush.as_ref() {
        observer.provider_fallback(WsfLongRefreshFallbackEndpoint::TerminalCacheFlush, source);
    }
    if let Some(source) = unavailable.verbose.as_ref() {
        observer.provider_fallback(WsfLongRefreshFallbackEndpoint::VerboseTerminals, source);
    }
    let terminals = match terminals {
        Ok(terminals) => terminals,
        Err(source) => {
            observer.terminals_failed(&source);
            inputs.state.borrow_mut().finish(token);
            return Ok(WsfLongRefreshAsyncCompletion::Failed {
                phase: WsfLongRefreshPhase::Terminals,
                drain: WsfLongRefreshPhysicalDrain::None,
                provider_status: client.status(),
            });
        }
    };

    if let Err(source) = authority.start_effect(|_| ()) {
        return Ok(fail_stage(
            client,
            inputs.state,
            token,
            observer,
            WsfLongRefreshPhase::Terminals,
            source,
        ));
    }
    client.set_core_ready(true);
    inputs.state.borrow_mut().finish(token);
    client.set_warming(false);
    Ok(WsfLongRefreshAsyncCompletion::Completed {
        terminals,
        provider_status: client.status(),
    })
}

/// Map the operation controller's closed-owner evidence into the shared request gate.
fn admission_error(source: AdminOperationEffectAdmissionError) -> WsfJobJsonAdmissionError {
    match source {
        AdminOperationEffectAdmissionError::Closed => WsfJobJsonAdmissionError::OperationClosed,
        AdminOperationEffectAdmissionError::Admission(AdmissionError::Closed(_)) => {
            WsfJobJsonAdmissionError::OwnerUnavailable
        }
        AdminOperationEffectAdmissionError::Admission(AdmissionError::EpochMismatch { .. }) => {
            WsfJobJsonAdmissionError::OwnerEpochChanged
        }
    }
}

/// Publish one authority failure and release only its exact physical generation.
fn fail_stage<C, V, T, O, TP, PP>(
    client: &WsfJobJsonAsyncClient<'_, TP, PP>,
    state: &RefCell<WsfLongRefreshState>,
    token: super::wsf_long_refresh::WsfLongRefreshToken,
    observer: &mut O,
    phase: WsfLongRefreshPhase,
    source: AdminOperationEffectAdmissionError,
) -> WsfLongRefreshAsyncCompletion
where
    TP: WsfJobJsonAsyncTransport,
    PP: WsfJobJsonParser,
    O: WsfLongRefreshAsyncObserver<
            C,
            V,
            T,
            super::wsf_job_json_async_provider::WsfJobJsonAsyncSourceFailure<TP::Error, PP::Error>,
        >,
{
    client.set_warming(false);
    observer.authority_failed(phase, &source);
    state.borrow_mut().finish(token);
    WsfLongRefreshAsyncCompletion::Failed {
        phase,
        drain: WsfLongRefreshPhysicalDrain::None,
        provider_status: client.status(),
    }
}

#[cfg(test)]
#[path = "wsf_long_refresh_async_tests.rs"]
mod tests;
