//! Bind Camera refresh to the shared async JSON provider and retained model cache.

use super::{
    wsf_camera_model_cache::{
        WsfCameraHandle, WsfCameraModelCache, WsfCameraModelCacheError, WsfCameraOverrideAuthority,
    },
    wsf_camera_refresh::{
        CameraRefreshRecord, ConfiguredCameraRecord, WsfCameraRefreshEffects,
        WsfCameraRefreshPhase, WsfCameraRefreshResult, WsfCamerasResponse, refresh_wsf_cameras,
    },
    wsf_job_json_async_provider::{
        WsfJobJsonAsyncClient, WsfJobJsonAsyncLocalFailure, WsfJobJsonAsyncSourceFailure,
        WsfJobJsonAsyncTransport,
    },
    wsf_job_json_provider::{
        WsfJobJsonCompletion, WsfJobJsonEndpoint, WsfJobJsonOutcome, WsfJobJsonParser,
        WsfJobJsonValue,
    },
    wsf_json_provider::{WsfJsonStatus, WsfJsonTimeout},
    wsf_json_shape::WsfJsonShapeError,
};

/// Supply reviewed configured cameras in canonical Object.values order.
pub trait WsfConfiguredCameraSource {
    /// Return one owned source-order snapshot for the current refresh.
    fn configured_cameras(&mut self) -> Vec<ConfiguredCameraRecord>;
}

/// Preserve shared-provider lifecycle, decoded-shape, and endpoint-contract failures.
#[derive(Debug)]
pub enum WsfCameraRefreshProviderError<E, D> {
    Local(WsfJobJsonAsyncLocalFailure),
    InvalidShape {
        status: WsfJsonStatus,
        source: WsfJsonShapeError,
    },
    UnexpectedCompletion {
        status: WsfJsonStatus,
        completion: Box<WsfJobJsonCompletion<WsfJobJsonAsyncSourceFailure<E, D>>>,
    },
}

/// Return the source value or the actual upstream failure beside its fallback.
#[derive(Debug, PartialEq)]
pub struct WsfCameraRefreshProviderCompletion<F> {
    pub response: Option<WsfCamerasResponse>,
    pub provider_status: WsfJsonStatus,
    pub unavailable: Option<F>,
}

/// Name one settled Camera provider request without repeating its failure graph.
pub type WsfCameraRequestResult<E, D> = Result<
    WsfCameraRefreshProviderCompletion<WsfJobJsonAsyncSourceFailure<E, D>>,
    WsfCameraRefreshProviderError<E, D>,
>;

/// Retain actual provider failure evidence without changing the source's missing-response skip.
#[derive(Debug, PartialEq)]
pub struct WsfCameraRefreshAsyncResult<F> {
    pub result: WsfCameraRefreshResult,
    pub provider_status: WsfJsonStatus,
    pub unavailable: Option<F>,
}

/// Keep provider and cache ownership distinct at the async refresh boundary.
#[derive(Debug, PartialEq)]
pub enum WsfCameraRefreshAsyncSource<P, C> {
    Provider(P),
    Cache(C),
}

/// Preserve the accepted actor phase and both source-order progress cursors.
#[derive(Debug, PartialEq)]
pub struct WsfCameraRefreshAsyncError<P, C> {
    pub phase: WsfCameraRefreshPhase,
    pub processed_configured_cameras: usize,
    pub processed_wsf_cameras: usize,
    pub source: WsfCameraRefreshAsyncSource<P, C>,
}

/// Borrow the one shared provider actor and its camera request dependencies.
pub struct WsfCameraRefreshProvider<'a, 'owner, T, P> {
    client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
    access_code: &'a str,
    timeout: WsfJsonTimeout,
}

impl<'a, 'owner, T, P> WsfCameraRefreshProvider<'a, 'owner, T, P> {
    /// Bind existing provider, transport, and parser owners without duplicating state.
    pub const fn new(
        client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
        access_code: &'a str,
        timeout: WsfJsonTimeout,
    ) -> Self {
        Self {
            client,
            access_code,
            timeout,
        }
    }

    /// Borrow current shared-provider status without creating another actor.
    pub fn status(&self) -> WsfJsonStatus {
        self.client.status()
    }
}

impl<T, P> WsfCameraRefreshProvider<'_, '_, T, P>
where
    T: WsfJobJsonAsyncTransport,
    P: WsfJobJsonParser,
{
    /// Fetch and narrow the one fixed Camera endpoint completion.
    pub async fn fetch_cameras(
        &self,
    ) -> Result<
        WsfCameraRefreshProviderCompletion<WsfJobJsonAsyncSourceFailure<T::Error, P::Error>>,
        WsfCameraRefreshProviderError<T::Error, P::Error>,
    > {
        start_wsf_camera_request(self.client, self.access_code, self.timeout).await
    }
}

/// Synchronously admit Camera transport before returning its retained settlement future.
pub fn start_wsf_camera_request<'a, 'owner, T, P>(
    client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
    access_code: &'a str,
    timeout: WsfJsonTimeout,
) -> impl std::future::Future<Output = WsfCameraRequestResult<T::Error, P::Error>> + 'a
where
    T: WsfJobJsonAsyncTransport,
    P: WsfJobJsonParser,
{
    let attempt = client.start(WsfJobJsonEndpoint::Cameras, access_code, timeout);
    async move {
        let completion = attempt
            .await
            .map_err(WsfCameraRefreshProviderError::Local)?;
        finish_wsf_camera_request(client.status(), completion)
    }
}

/// Narrow one settled Camera request without starting another physical attempt.
fn finish_wsf_camera_request<E, D>(
    status: WsfJsonStatus,
    completion: WsfJobJsonCompletion<WsfJobJsonAsyncSourceFailure<E, D>>,
) -> Result<
    WsfCameraRefreshProviderCompletion<WsfJobJsonAsyncSourceFailure<E, D>>,
    WsfCameraRefreshProviderError<E, D>,
> {
    let valid = matches!(
        (completion.endpoint(), completion.outcome()),
        (
            WsfJobJsonEndpoint::Cameras,
            WsfJobJsonOutcome::Value(WsfJobJsonValue::Cameras(_))
                | WsfJobJsonOutcome::Unavailable {
                    fallback: WsfJobJsonValue::Cameras(None),
                    ..
                }
                | WsfJobJsonOutcome::InvalidShape(_)
        )
    );
    // reject any impossible endpoint or value pairing without discarding its evidence
    if !valid {
        return Err(WsfCameraRefreshProviderError::UnexpectedCompletion {
            status,
            completion: Box::new(completion),
        });
    }
    let (_, outcome) = completion.into_parts();
    match outcome {
        WsfJobJsonOutcome::Value(WsfJobJsonValue::Cameras(response)) => {
            Ok(WsfCameraRefreshProviderCompletion {
                response,
                provider_status: status,
                unavailable: None,
            })
        }
        WsfJobJsonOutcome::Unavailable {
            fallback: WsfJobJsonValue::Cameras(None),
            failure,
        } => Ok(WsfCameraRefreshProviderCompletion {
            response: None,
            provider_status: status,
            unavailable: Some(failure),
        }),
        WsfJobJsonOutcome::InvalidShape(source) => {
            Err(WsfCameraRefreshProviderError::InvalidShape { status, source })
        }
        _ => unreachable!("camera completion was validated before consumption"),
    }
}

/// Fetch through the one shared provider and run the accepted Camera actor unchanged.
pub async fn refresh_wsf_cameras_async<T, P, S, A>(
    provider: &WsfCameraRefreshProvider<'_, '_, T, P>,
    configured: &mut S,
    cache: &mut WsfCameraModelCache,
    overrides: &mut A,
) -> Result<
    WsfCameraRefreshAsyncResult<WsfJobJsonAsyncSourceFailure<T::Error, P::Error>>,
    WsfCameraRefreshAsyncError<
        WsfCameraRefreshProviderError<T::Error, P::Error>,
        WsfCameraModelCacheError<A::Error>,
    >,
>
where
    T: WsfJobJsonAsyncTransport,
    P: WsfJobJsonParser,
    S: WsfConfiguredCameraSource,
    A: WsfCameraOverrideAuthority,
{
    let completion = provider.fetch_cameras().await.map_err(provider_error)?;
    refresh_wsf_cameras_from_completion(completion, configured, cache, overrides)
}

/// Apply one already-settled Camera provider completion through the accepted cache actor.
pub fn refresh_wsf_cameras_from_completion<F, S, A, PE>(
    completion: WsfCameraRefreshProviderCompletion<F>,
    configured: &mut S,
    cache: &mut WsfCameraModelCache,
    overrides: &mut A,
) -> Result<
    WsfCameraRefreshAsyncResult<F>,
    WsfCameraRefreshAsyncError<PE, WsfCameraModelCacheError<A::Error>>,
>
where
    S: WsfConfiguredCameraSource,
    A: WsfCameraOverrideAuthority,
{
    let mut effects = WsfCameraModelRefreshEffects {
        cache,
        configured,
        overrides,
        response: completion.response,
    };
    let result = refresh_wsf_cameras(&mut effects).map_err(|error| WsfCameraRefreshAsyncError {
        phase: error.phase,
        processed_configured_cameras: error.processed_configured_cameras,
        processed_wsf_cameras: error.processed_wsf_cameras,
        source: WsfCameraRefreshAsyncSource::Cache(error.source),
    })?;
    Ok(WsfCameraRefreshAsyncResult {
        result,
        provider_status: completion.provider_status,
        unavailable: completion.unavailable,
    })
}

struct WsfCameraModelRefreshEffects<'a, S, A> {
    cache: &'a mut WsfCameraModelCache,
    configured: &'a mut S,
    overrides: &'a mut A,
    response: Option<WsfCamerasResponse>,
}

impl<S, A> WsfCameraRefreshEffects for WsfCameraModelRefreshEffects<'_, S, A>
where
    S: WsfConfiguredCameraSource,
    A: WsfCameraOverrideAuthority,
{
    type Camera = WsfCameraHandle;
    type Error = WsfCameraModelCacheError<A::Error>;

    /// Transfer the one shared-provider response into the synchronous actor.
    fn fetch_cameras(&mut self) -> Result<Option<WsfCamerasResponse>, Self::Error> {
        Ok(self.response.take())
    }

    /// Preserve canonical configured-camera order after every provider row settles.
    fn configured_cameras(&mut self) -> Vec<ConfiguredCameraRecord> {
        self.configured.configured_cameras()
    }

    /// Find the existing stable handle without creating cache state.
    fn find_camera(&mut self, camera_id: &str) -> Result<Option<Self::Camera>, Self::Error> {
        Ok(self.cache.get(camera_id))
    }

    /// Construct one uncached handle before the actor performs its initial save.
    fn construct_camera(&mut self, data: CameraRefreshRecord) -> Result<Self::Camera, Self::Error> {
        self.cache.construct(data)
    }

    /// Delegate complete and partial mutations to the retained Camera model.
    fn update_camera(
        &mut self,
        camera: &mut Self::Camera,
        data: CameraRefreshRecord,
    ) -> Result<(), Self::Error> {
        self.cache.update(camera, data)
    }

    /// Reapply canonical override data on every initial or explicit source save.
    fn save_camera(&mut self, camera: &mut Self::Camera) -> Result<(), Self::Error> {
        self.cache.save(camera, self.overrides)
    }

    /// Return sanitized completion telemetry from the one real Camera cache.
    fn cached_camera_count(&mut self) -> usize {
        self.cache.len()
    }
}

/// Build the fixed provider-phase failure before any Camera row is processed.
pub(super) fn provider_error<P, C>(source: P) -> WsfCameraRefreshAsyncError<P, C> {
    WsfCameraRefreshAsyncError {
        phase: WsfCameraRefreshPhase::FetchCameras,
        processed_configured_cameras: 0,
        processed_wsf_cameras: 0,
        source: WsfCameraRefreshAsyncSource::Provider(source),
    }
}

#[cfg(test)]
#[path = "wsf_camera_refresh_async_tests.rs"]
pub(crate) mod tests;
