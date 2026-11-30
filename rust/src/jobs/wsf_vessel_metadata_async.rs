//! Connect serialized vessel metadata refresh to the shared endpoint-bound async provider.

use super::{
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
    wsf_vessel_metadata_refresh::{
        VesselCacheFlushTimestamp, VesselMetadataRecord, WsfVerboseVessel,
        WsfVesselMetadataEffects, WsfVesselMetadataPhase, WsfVesselMetadataResult,
        WsfVesselMetadataState, refresh_wsf_vessel_metadata,
    },
    wsf_vessel_model_cache::{WsfVesselHandle, WsfVesselModelCache, WsfVesselModelCacheError},
};

/// Preserve lifecycle and source-shape rejection without hiding provider evidence.
#[derive(Debug)]
pub enum WsfVesselMetadataProviderError<E, D> {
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

/// Retain one actual source fallback alongside its parsed value.
#[derive(Debug, PartialEq)]
pub struct WsfVesselMetadataProviderCompletion<T, F> {
    pub value: T,
    pub provider_status: WsfJsonStatus,
    pub unavailable: Option<F>,
}

/// Name one settled vessel cache-flush request without repeating its failure graph.
pub type WsfVesselCacheFlushRequestResult<E, D> = Result<
    WsfVesselMetadataProviderCompletion<
        VesselCacheFlushTimestamp,
        WsfJobJsonAsyncSourceFailure<E, D>,
    >,
    WsfVesselMetadataProviderError<E, D>,
>;

/// Report the source's fixed result and both typed unavailable observations.
#[derive(Debug, PartialEq)]
pub struct WsfVesselMetadataAsyncResult<F> {
    pub result: WsfVesselMetadataResult,
    pub provider_status: WsfJsonStatus,
    pub flush_unavailable: Option<F>,
    pub verbose_unavailable: Option<F>,
}

/// Preserve the exact rejecting authority and metadata-loop cursor.
#[derive(Debug, PartialEq)]
pub enum WsfVesselMetadataAsyncSource<P, C> {
    Provider(P),
    Cache(C),
}

#[derive(Debug, PartialEq)]
pub struct WsfVesselMetadataAsyncError<P, C, F> {
    pub phase: WsfVesselMetadataPhase,
    pub completed_vessels: usize,
    pub source: WsfVesselMetadataAsyncSource<P, C>,
    pub flush_unavailable: Option<F>,
}

/// Borrow the one shared job provider and physical transport dependencies.
pub struct WsfVesselMetadataProvider<'a, 'owner, T, P> {
    client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
    access_code: &'a str,
    timeout: WsfJsonTimeout,
}

impl<'a, 'owner, T, P> WsfVesselMetadataProvider<'a, 'owner, T, P> {
    /// Bind existing shared-state owners without allocating another provider actor.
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

    /// Expose the shared status after the latest provider settlement.
    pub fn status(&self) -> WsfJsonStatus {
        self.client.status()
    }
}

impl<T, P> WsfVesselMetadataProvider<'_, '_, T, P>
where
    T: WsfJobJsonAsyncTransport,
    P: WsfJobJsonParser,
{
    /// Read the cache-flush endpoint while retaining the exact numeric source marker.
    pub async fn fetch_cache_flush(
        &self,
    ) -> Result<
        WsfVesselMetadataProviderCompletion<
            VesselCacheFlushTimestamp,
            WsfJobJsonAsyncSourceFailure<T::Error, P::Error>,
        >,
        WsfVesselMetadataProviderError<T::Error, P::Error>,
    > {
        start_wsf_vessel_cache_flush_request(self.client, self.access_code, self.timeout).await
    }

    /// Read the verbose endpoint while retaining decoded null versus typed unavailable input.
    pub async fn fetch_verbose_vessels(
        &self,
    ) -> Result<
        WsfVesselMetadataProviderCompletion<
            Option<Vec<WsfVerboseVessel>>,
            WsfJobJsonAsyncSourceFailure<T::Error, P::Error>,
        >,
        WsfVesselMetadataProviderError<T::Error, P::Error>,
    > {
        let completion = self.fetch(WsfJobJsonEndpoint::VerboseVessels).await?;
        let status = self.client.status();
        let valid = matches!(
            (completion.endpoint(), completion.outcome()),
            (
                WsfJobJsonEndpoint::VerboseVessels,
                WsfJobJsonOutcome::Value(WsfJobJsonValue::VerboseVessels(_))
                    | WsfJobJsonOutcome::Unavailable {
                        fallback: WsfJobJsonValue::VerboseVessels(None),
                        ..
                    }
                    | WsfJobJsonOutcome::InvalidShape(_)
            )
        );
        // reject an endpoint/value mismatch before consuming its evidence
        if !valid {
            return Err(WsfVesselMetadataProviderError::UnexpectedCompletion {
                status,
                completion: Box::new(completion),
            });
        }
        let (_, outcome) = completion.into_parts();
        match outcome {
            WsfJobJsonOutcome::Value(WsfJobJsonValue::VerboseVessels(value)) => {
                Ok(WsfVesselMetadataProviderCompletion {
                    value,
                    provider_status: status,
                    unavailable: None,
                })
            }
            WsfJobJsonOutcome::Unavailable {
                fallback: WsfJobJsonValue::VerboseVessels(None),
                failure,
            } => Ok(WsfVesselMetadataProviderCompletion {
                value: None,
                provider_status: status,
                unavailable: Some(failure),
            }),
            WsfJobJsonOutcome::InvalidShape(source) => {
                Err(WsfVesselMetadataProviderError::InvalidShape { status, source })
            }
            _ => unreachable!("validated verbose vessel completion"),
        }
    }

    /// Execute the shared physical header and body lifecycle.
    async fn fetch(
        &self,
        endpoint: WsfJobJsonEndpoint,
    ) -> Result<
        WsfJobJsonCompletion<WsfJobJsonAsyncSourceFailure<T::Error, P::Error>>,
        WsfVesselMetadataProviderError<T::Error, P::Error>,
    > {
        self.client
            .fetch(endpoint, self.access_code, self.timeout)
            .await
            .map_err(WsfVesselMetadataProviderError::Local)
    }
}

/// Synchronously admit the cache-flush transport before returning its settlement future.
pub fn start_wsf_vessel_cache_flush_request<'a, 'owner, T, P>(
    client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
    access_code: &'a str,
    timeout: WsfJsonTimeout,
) -> impl std::future::Future<Output = WsfVesselCacheFlushRequestResult<T::Error, P::Error>> + 'a
where
    T: WsfJobJsonAsyncTransport,
    P: WsfJobJsonParser,
{
    let attempt = client.start(WsfJobJsonEndpoint::VesselCacheFlush, access_code, timeout);
    async move {
        let completion = attempt
            .await
            .map_err(WsfVesselMetadataProviderError::Local)?;
        finish_wsf_vessel_cache_flush_request(client.status(), completion)
    }
}

/// Narrow one settled cache-flush request without starting another physical attempt.
fn finish_wsf_vessel_cache_flush_request<E, D>(
    status: WsfJsonStatus,
    completion: WsfJobJsonCompletion<WsfJobJsonAsyncSourceFailure<E, D>>,
) -> Result<
    WsfVesselMetadataProviderCompletion<
        VesselCacheFlushTimestamp,
        WsfJobJsonAsyncSourceFailure<E, D>,
    >,
    WsfVesselMetadataProviderError<E, D>,
> {
    let valid = matches!(
        (completion.endpoint(), completion.outcome()),
        (
            WsfJobJsonEndpoint::VesselCacheFlush,
            WsfJobJsonOutcome::Value(WsfJobJsonValue::VesselCacheFlush(_))
                | WsfJobJsonOutcome::Unavailable {
                    fallback: WsfJobJsonValue::VesselCacheFlush(0.0),
                    ..
                }
                | WsfJobJsonOutcome::InvalidShape(_)
        )
    );
    // reject an endpoint/value mismatch before consuming its evidence
    if !valid {
        return Err(WsfVesselMetadataProviderError::UnexpectedCompletion {
            status,
            completion: Box::new(completion),
        });
    }
    let (_, outcome) = completion.into_parts();
    match outcome {
        WsfJobJsonOutcome::Value(WsfJobJsonValue::VesselCacheFlush(value)) => {
            Ok(WsfVesselMetadataProviderCompletion {
                value: VesselCacheFlushTimestamp::from_source_seconds(value),
                provider_status: status,
                unavailable: None,
            })
        }
        WsfJobJsonOutcome::Unavailable {
            fallback: WsfJobJsonValue::VesselCacheFlush(0.0),
            failure,
        } => Ok(WsfVesselMetadataProviderCompletion {
            value: VesselCacheFlushTimestamp::from_source_seconds(0.0),
            provider_status: status,
            unavailable: Some(failure),
        }),
        WsfJobJsonOutcome::InvalidShape(source) => {
            Err(WsfVesselMetadataProviderError::InvalidShape { status, source })
        }
        _ => unreachable!("validated vessel cache-flush completion"),
    }
}

/// Await the exact two source reads, then reuse the accepted synchronous model actor.
pub async fn refresh_wsf_vessel_metadata_async<T, P>(
    state: &mut WsfVesselMetadataState,
    provider: &WsfVesselMetadataProvider<'_, '_, T, P>,
    cache: &mut WsfVesselModelCache,
) -> Result<
    WsfVesselMetadataAsyncResult<WsfJobJsonAsyncSourceFailure<T::Error, P::Error>>,
    WsfVesselMetadataAsyncError<
        WsfVesselMetadataProviderError<T::Error, P::Error>,
        WsfVesselModelCacheError,
        WsfJobJsonAsyncSourceFailure<T::Error, P::Error>,
    >,
>
where
    T: WsfJobJsonAsyncTransport,
    P: WsfJobJsonParser,
{
    let flush =
        provider
            .fetch_cache_flush()
            .await
            .map_err(|source| WsfVesselMetadataAsyncError {
                phase: WsfVesselMetadataPhase::FetchCacheFlush,
                completed_vessels: 0,
                source: WsfVesselMetadataAsyncSource::Provider(source),
                flush_unavailable: None,
            })?;
    refresh_wsf_vessel_metadata_after_flush(state, provider, cache, flush).await
}

/// Continue the dependent verbose request after a prestarted flush request settles.
pub async fn refresh_wsf_vessel_metadata_after_flush<T, P>(
    state: &mut WsfVesselMetadataState,
    provider: &WsfVesselMetadataProvider<'_, '_, T, P>,
    cache: &mut WsfVesselModelCache,
    flush: WsfVesselMetadataProviderCompletion<
        VesselCacheFlushTimestamp,
        WsfJobJsonAsyncSourceFailure<T::Error, P::Error>,
    >,
) -> Result<
    WsfVesselMetadataAsyncResult<WsfJobJsonAsyncSourceFailure<T::Error, P::Error>>,
    WsfVesselMetadataAsyncError<
        WsfVesselMetadataProviderError<T::Error, P::Error>,
        WsfVesselModelCacheError,
        WsfJobJsonAsyncSourceFailure<T::Error, P::Error>,
    >,
>
where
    T: WsfJobJsonAsyncTransport,
    P: WsfJobJsonParser,
{
    // unchanged markers must not begin a verbose physical request
    if state.last_flush() == Some(flush.value) {
        return Ok(WsfVesselMetadataAsyncResult {
            result: WsfVesselMetadataResult::SkippedUnchanged,
            provider_status: flush.provider_status,
            flush_unavailable: flush.unavailable,
            verbose_unavailable: None,
        });
    }
    let verbose = match provider.fetch_verbose_vessels().await {
        Ok(verbose) => verbose,
        Err(source) => {
            return Err(WsfVesselMetadataAsyncError {
                phase: WsfVesselMetadataPhase::FetchVerboseVessels,
                completed_vessels: 0,
                source: WsfVesselMetadataAsyncSource::Provider(source),
                flush_unavailable: flush.unavailable,
            });
        }
    };
    let mut effects = ReadyMetadataEffects {
        cache,
        flush: flush.value,
        verbose: verbose.value,
    };
    let result = match refresh_wsf_vessel_metadata(state, &mut effects) {
        Ok(result) => result,
        Err(error) => {
            return Err(WsfVesselMetadataAsyncError {
                phase: error.phase,
                completed_vessels: error.completed_vessels,
                source: WsfVesselMetadataAsyncSource::Cache(error.source),
                flush_unavailable: flush.unavailable,
            });
        }
    };
    Ok(WsfVesselMetadataAsyncResult {
        result,
        provider_status: verbose.provider_status,
        flush_unavailable: flush.unavailable,
        verbose_unavailable: verbose.unavailable,
    })
}

struct ReadyMetadataEffects<'a> {
    cache: &'a mut WsfVesselModelCache,
    flush: VesselCacheFlushTimestamp,
    verbose: Option<Vec<WsfVerboseVessel>>,
}

impl WsfVesselMetadataEffects for ReadyMetadataEffects<'_> {
    type Vessel = WsfVesselHandle;
    type Error = WsfVesselModelCacheError;

    /// Transfer the already-settled flush marker to the synchronous actor.
    fn fetch_cache_flush(&mut self) -> Result<VesselCacheFlushTimestamp, Self::Error> {
        Ok(self.flush)
    }

    /// Transfer the owned verbose response exactly once.
    fn fetch_verbose_vessels(&mut self) -> Result<Option<Vec<WsfVerboseVessel>>, Self::Error> {
        Ok(self.verbose.take())
    }

    /// Find the actual shared vessel cache identity.
    fn find_vessel(&mut self, id: &str) -> Result<Option<Self::Vessel>, Self::Error> {
        Ok(self.cache.get(id))
    }

    /// Move projected metadata into the new retained model.
    fn construct_vessel(
        &mut self,
        data: VesselMetadataRecord,
    ) -> Result<Self::Vessel, Self::Error> {
        self.cache.construct_metadata(data)
    }

    /// Mutate the same model without cloning provider strings.
    fn update_vessel(
        &mut self,
        vessel: &mut Self::Vessel,
        data: VesselMetadataRecord,
    ) -> Result<(), Self::Error> {
        self.cache.update_metadata(vessel, data)
    }

    /// Publish the exact initial or explicit source save.
    fn save_vessel(&mut self, vessel: &mut Self::Vessel) -> Result<(), Self::Error> {
        self.cache.save(vessel)
    }

    /// Read the actual cache count after the source loop.
    fn cached_vessel_count(&mut self) -> usize {
        self.cache.len()
    }
}

#[cfg(test)]
#[path = "wsf_vessel_metadata_async_tests.rs"]
mod tests;
