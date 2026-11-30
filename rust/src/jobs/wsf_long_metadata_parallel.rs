//! Retain Camera and vessel-metadata branch custody across source Promise.all settlement.

use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

use super::{
    wsf_camera_model_cache::{
        WsfCameraModelCache, WsfCameraModelCacheError, WsfCameraOverrideAuthority,
    },
    wsf_camera_refresh_async::{
        WsfCameraRefreshAsyncError, WsfCameraRefreshAsyncResult, WsfCameraRefreshProviderError,
        WsfConfiguredCameraSource, provider_error, refresh_wsf_cameras_from_completion,
        start_wsf_camera_request,
    },
    wsf_job_json_async_provider::{
        WsfJobJsonAsyncClient, WsfJobJsonAsyncSourceFailure, WsfJobJsonAsyncTransport,
    },
    wsf_job_json_provider::WsfJobJsonParser,
    wsf_json_provider::WsfJsonTimeout,
    wsf_vessel_metadata_async::{
        WsfVesselMetadataAsyncError, WsfVesselMetadataAsyncResult, WsfVesselMetadataAsyncSource,
        WsfVesselMetadataProvider, WsfVesselMetadataProviderError,
        refresh_wsf_vessel_metadata_after_flush, start_wsf_vessel_cache_flush_request,
    },
    wsf_vessel_metadata_refresh::{WsfVesselMetadataPhase, WsfVesselMetadataState},
    wsf_vessel_model_cache::{WsfVesselModelCache, WsfVesselModelCacheError},
};

/// Name the first rejecting branch while leaving its sibling under barrier custody.
#[derive(Debug)]
pub enum WsfLongMetadataFailure<C, V> {
    Camera(C),
    Vessel(V),
}

/// Return the sibling's eventual result after the first failure was exposed.
#[derive(Debug)]
pub enum WsfLongMetadataDrain<C, V> {
    Camera(C),
    Vessel(V),
}

/// Expose one route-permitting success, first failure, or retained sibling settlement.
#[derive(Debug)]
pub enum WsfLongMetadataParallelEvent<C, V, CE, VE> {
    Ready { camera: C, vessel: V },
    Failed(WsfLongMetadataFailure<CE, VE>),
    Drained(WsfLongMetadataDrain<Result<C, CE>, Result<V, VE>>),
}

enum Branch<'a, R> {
    Pending(Pin<Box<dyn Future<Output = R> + 'a>>),
    Settled(R),
    Taken,
}

#[derive(Clone, Copy)]
enum Phase {
    Undecided,
    CameraFailed,
    VesselFailed,
    Terminal,
}

/// Own both pinned branch futures until success or explicit sibling drain.
pub struct WsfLongMetadataParallel<'a, C, V, CE, VE> {
    camera: Branch<'a, Result<C, CE>>,
    vessel: Branch<'a, Result<V, VE>>,
    phase: Phase,
}

impl<'a, C, V, CE, VE> WsfLongMetadataParallel<'a, C, V, CE, VE> {
    /// Capture Camera first and vessel second without polling either outside the barrier.
    pub fn new(
        camera: impl Future<Output = Result<C, CE>> + 'a,
        vessel: impl Future<Output = Result<V, VE>> + 'a,
    ) -> Self {
        Self {
            camera: Branch::Pending(Box::pin(camera)),
            vessel: Branch::Pending(Box::pin(vessel)),
            phase: Phase::Undecided,
        }
    }

    /// Wait for the next route decision or retained sibling settlement.
    pub fn next_event(&mut self) -> WsfLongMetadataParallelNext<'_, 'a, C, V, CE, VE> {
        WsfLongMetadataParallelNext { barrier: self }
    }

    /// Poll both source-order branches before exposing their first decision.
    fn poll_event(
        &mut self,
        context: &mut Context<'_>,
    ) -> Poll<Option<WsfLongMetadataParallelEvent<C, V, CE, VE>>> {
        match self.phase {
            Phase::Undecided => {
                poll_branch(&mut self.camera, context);
                poll_branch(&mut self.vessel, context);
                // camera was invoked first and wins a same-turn double rejection
                if branch_failed(&self.camera) {
                    let Err(source) = take_branch(&mut self.camera) else {
                        unreachable!("failed camera branch retains its error")
                    };
                    self.phase = Phase::CameraFailed;
                    return Poll::Ready(Some(WsfLongMetadataParallelEvent::Failed(
                        WsfLongMetadataFailure::Camera(source),
                    )));
                }
                if branch_failed(&self.vessel) {
                    let Err(source) = take_branch(&mut self.vessel) else {
                        unreachable!("failed vessel branch retains its error")
                    };
                    self.phase = Phase::VesselFailed;
                    return Poll::Ready(Some(WsfLongMetadataParallelEvent::Failed(
                        WsfLongMetadataFailure::Vessel(source),
                    )));
                }
                // routes are eligible only after both successful branches settle
                if branch_succeeded(&self.camera) && branch_succeeded(&self.vessel) {
                    let Ok(camera) = take_branch(&mut self.camera) else {
                        unreachable!("successful camera branch retains its value")
                    };
                    let Ok(vessel) = take_branch(&mut self.vessel) else {
                        unreachable!("successful vessel branch retains its value")
                    };
                    self.phase = Phase::Terminal;
                    return Poll::Ready(Some(WsfLongMetadataParallelEvent::Ready {
                        camera,
                        vessel,
                    }));
                }
                Poll::Pending
            }
            Phase::CameraFailed => {
                poll_branch(&mut self.vessel, context);
                // keep the sibling result until its explicit drain event
                if branch_settled(&self.vessel) {
                    let result = take_branch(&mut self.vessel);
                    self.phase = Phase::Terminal;
                    return Poll::Ready(Some(WsfLongMetadataParallelEvent::Drained(
                        WsfLongMetadataDrain::Vessel(result),
                    )));
                }
                Poll::Pending
            }
            Phase::VesselFailed => {
                poll_branch(&mut self.camera, context);
                // keep the sibling result until its explicit drain event
                if branch_settled(&self.camera) {
                    let result = take_branch(&mut self.camera);
                    self.phase = Phase::Terminal;
                    return Poll::Ready(Some(WsfLongMetadataParallelEvent::Drained(
                        WsfLongMetadataDrain::Camera(result),
                    )));
                }
                Poll::Pending
            }
            Phase::Terminal => Poll::Ready(None),
        }
    }
}

/// Borrow one retained barrier while its next event is pending.
pub struct WsfLongMetadataParallelNext<'barrier, 'future, C, V, CE, VE> {
    barrier: &'barrier mut WsfLongMetadataParallel<'future, C, V, CE, VE>,
}

impl<C, V, CE, VE> Future for WsfLongMetadataParallelNext<'_, '_, C, V, CE, VE> {
    type Output = Option<WsfLongMetadataParallelEvent<C, V, CE, VE>>;

    /// Delegate polling without moving either retained branch future.
    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        self.barrier.poll_event(context)
    }
}

/// Name the actual Camera branch success type.
pub type WsfLongCameraResult<E, D> =
    WsfCameraRefreshAsyncResult<WsfJobJsonAsyncSourceFailure<E, D>>;
/// Name the actual Camera branch failure type.
pub type WsfLongCameraError<E, D, C> =
    WsfCameraRefreshAsyncError<WsfCameraRefreshProviderError<E, D>, WsfCameraModelCacheError<C>>;
/// Name the actual vessel-metadata branch success type.
pub type WsfLongVesselResult<E, D> =
    WsfVesselMetadataAsyncResult<WsfJobJsonAsyncSourceFailure<E, D>>;
/// Name the actual vessel-metadata branch failure type.
pub type WsfLongVesselError<E, D> = WsfVesselMetadataAsyncError<
    WsfVesselMetadataProviderError<E, D>,
    WsfVesselModelCacheError,
    WsfJobJsonAsyncSourceFailure<E, D>,
>;

/// Name the concrete Camera and vessel actor barrier without repeating its nested outcomes.
pub type WsfLongMetadataActorParallel<'a, E, D, C> = WsfLongMetadataParallel<
    'a,
    WsfLongCameraResult<E, D>,
    WsfLongVesselResult<E, D>,
    WsfLongCameraError<E, D, C>,
    WsfLongVesselError<E, D>,
>;

/// Group disjoint mutable long-refresh owners under one source invocation input.
pub struct WsfLongMetadataParallelInputs<'a, S, A> {
    pub access_code: &'a str,
    pub timeout: WsfJsonTimeout,
    pub configured_cameras: &'a mut S,
    pub camera_cache: &'a mut WsfCameraModelCache,
    pub camera_overrides: &'a mut A,
    pub vessel_state: &'a mut WsfVesselMetadataState,
    pub vessel_cache: &'a mut WsfVesselModelCache,
}

/// Start the source-order Camera and vessel metadata branches on one shared client.
pub fn start_wsf_long_metadata_parallel<'a, 'owner, T, P, S, A>(
    client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
    inputs: WsfLongMetadataParallelInputs<'a, S, A>,
) -> WsfLongMetadataActorParallel<'a, T::Error, P::Error, A::Error>
where
    T: WsfJobJsonAsyncTransport + 'a,
    P: WsfJobJsonParser + 'a,
    S: WsfConfiguredCameraSource + 'a,
    A: WsfCameraOverrideAuthority + 'a,
{
    let WsfLongMetadataParallelInputs {
        access_code,
        timeout,
        configured_cameras,
        camera_cache,
        camera_overrides,
        vessel_state,
        vessel_cache,
    } = inputs;
    let camera_request = start_wsf_camera_request(client, access_code, timeout);
    let vessel_flush_request = start_wsf_vessel_cache_flush_request(client, access_code, timeout);
    let vessel_provider = WsfVesselMetadataProvider::new(client, access_code, timeout);
    let camera = async move {
        let completion = camera_request.await.map_err(provider_error)?;
        refresh_wsf_cameras_from_completion::<
            _,
            _,
            _,
            WsfCameraRefreshProviderError<T::Error, P::Error>,
        >(
            completion,
            configured_cameras,
            camera_cache,
            camera_overrides,
        )
    };
    let vessel = async move {
        let flush = vessel_flush_request
            .await
            .map_err(|source| WsfVesselMetadataAsyncError {
                phase: WsfVesselMetadataPhase::FetchCacheFlush,
                completed_vessels: 0,
                source: WsfVesselMetadataAsyncSource::Provider(source),
                flush_unavailable: None,
            })?;
        refresh_wsf_vessel_metadata_after_flush(vessel_state, &vessel_provider, vessel_cache, flush)
            .await
    };
    WsfLongMetadataParallel::new(camera, vessel)
}

/// Poll one branch without removing a pending or settled owner.
fn poll_branch<R>(branch: &mut Branch<'_, R>, context: &mut Context<'_>) {
    let result = match branch {
        Branch::Pending(future) => future.as_mut().poll(context),
        Branch::Settled(_) | Branch::Taken => return,
    };
    // retain terminal output inside the barrier until one event transfers it
    if let Poll::Ready(result) = result {
        *branch = Branch::Settled(result);
    }
}

/// Return whether one branch owns a settled result.
fn branch_settled<R>(branch: &Branch<'_, R>) -> bool {
    matches!(branch, Branch::Settled(_))
}

/// Return whether one branch owns a settled success.
fn branch_succeeded<T, E>(branch: &Branch<'_, Result<T, E>>) -> bool {
    matches!(branch, Branch::Settled(Ok(_)))
}

/// Return whether one branch owns a settled failure.
fn branch_failed<T, E>(branch: &Branch<'_, Result<T, E>>) -> bool {
    matches!(branch, Branch::Settled(Err(_)))
}

/// Transfer one known-settled result exactly once.
fn take_branch<R>(branch: &mut Branch<'_, R>) -> R {
    let Branch::Settled(result) = std::mem::replace(branch, Branch::Taken) else {
        unreachable!("only settled branches can transfer custody")
    };
    result
}

#[cfg(test)]
#[path = "wsf_long_metadata_parallel_tests.rs"]
mod tests;
