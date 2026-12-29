//! Fetch live WSF inputs off the cache thread and apply only fenced typed batches.

use super::{wsf_https, wsf_json};
use ferry_application::jobs::{
    wsf_camera_refresh::WsfCamerasResponse,
    wsf_camera_refresh_async::WsfCameraRefreshProvider,
    wsf_job_json_async_provider::{
        WsfJobJsonAsyncBodyDelivery, WsfJobJsonAsyncClient, WsfJobJsonAsyncHeaderDelivery,
        WsfJobJsonAsyncTransport,
    },
    wsf_job_json_provider::{
        WsfJobJsonEndpoint, WsfJobJsonOutcome, WsfJobJsonProvider, WsfJobJsonValue,
    },
    wsf_json_provider::{WsfJsonEnvironment, WsfJsonRequest, WsfJsonStatus, WsfJsonTimeout},
    wsf_route_model_cache::{WsfRouteModelCache, WsfRouteModelCacheUpdate},
    wsf_route_refresh::{REMOVED_TERMINAL_IDS, WsfRouteDetails, WsfRouteMate, WsfRouteProjection},
    wsf_route_refresh_async::WsfRouteStaticDataAuthority,
    wsf_route_static_authority::{WsfRouteStaticAuthority, WsfRouteStaticMetadata},
    wsf_schedule_pair_refresh::WsfScheduleResponse,
    wsf_schedule_refresh::{WsfSchedulePair, WsfScheduleValidRange},
    wsf_terminal_refresh::WsfVerboseTerminal,
    wsf_vessel_metadata_async::WsfVesselMetadataProvider,
    wsf_vessel_metadata_refresh::{
        VesselCacheFlushTimestamp, VesselMetadataRecord, WsfVerboseVessel,
        WsfVesselMetadataEffects, WsfVesselMetadataResult, WsfVesselMetadataState,
        refresh_wsf_vessel_metadata,
    },
    wsf_vessel_model_cache::{WsfVesselHandle, WsfVesselModelCache, WsfVesselModelCacheError},
};
use futures_util::future::join_all;
use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

type HeaderFuture = Pin<
    Box<
        dyn Future<Output = WsfJobJsonAsyncHeaderDelivery<wsf_https::WsfHttpError, BodyFuture>>
            + Send,
    >,
>;
type BodyFuture =
    Pin<Box<dyn Future<Output = WsfJobJsonAsyncBodyDelivery<wsf_https::WsfHttpError>> + Send>>;

/// Classify cache application without moving source or cache failures across actors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum WsfLiveRefreshResult {
    Applied {
        entries: usize,
        changed: bool,
        offline: bool,
    },
    Failed,
    Revoked,
}

/// Carry one completely settled vessel source batch to the cache owner.
pub(super) struct WsfLiveVesselBatch {
    flush: VesselCacheFlushTimestamp,
    status: WsfJsonStatus,
    vessels: Option<Vec<WsfVerboseVessel>>,
}

/// Carry one settled camera document to the actor that owns camera identities.
pub(super) struct WsfLiveCameraBatch {
    status: WsfJsonStatus,
    response: Option<WsfCamerasResponse>,
}

impl WsfLiveCameraBatch {
    /// Transfer the provider document and shared status into actor-local application.
    pub(super) fn into_parts(self) -> (WsfJsonStatus, Option<WsfCamerasResponse>) {
        (self.status, self.response)
    }
}

impl WsfLiveVesselBatch {
    /// Expose only the marker needed to commit provider-side unchanged suppression.
    pub(super) const fn flush(&self) -> VesselCacheFlushTimestamp {
        self.flush
    }
}

/// Carry every settled route pair from one source generation to the cache owner.
pub(super) struct WsfLiveRouteBatch {
    pairs: Vec<(WsfRouteMate, Option<WsfRouteDetails>)>,
    status: WsfJsonStatus,
}

/// Carry one settled terminal source generation to its cache and persistence owner.
pub(super) struct WsfLiveTerminalBatch {
    flush: f64,
    status: WsfJsonStatus,
    terminals: Option<Vec<WsfVerboseTerminal>>,
}

/// Carry one completely settled daily schedule provider generation to the actor.
pub(super) struct WsfLiveScheduleBatch {
    date: String,
    flush: f64,
    pairs: Option<Vec<(WsfSchedulePair, Option<WsfScheduleResponse>)>>,
    status: WsfJsonStatus,
    valid_range: Option<WsfScheduleValidRange>,
}

impl WsfLiveScheduleBatch {
    /// Expose the marker committed only after every schedule publication succeeds.
    pub(super) const fn flush(&self) -> f64 {
        self.flush
    }

    /// Transfer the complete settled generation into actor-local schedule application.
    pub(super) fn into_parts(
        self,
    ) -> (
        String,
        f64,
        Option<Vec<(WsfSchedulePair, Option<WsfScheduleResponse>)>>,
        WsfJsonStatus,
        Option<WsfScheduleValidRange>,
    ) {
        (
            self.date,
            self.flush,
            self.pairs,
            self.status,
            self.valid_range,
        )
    }
}

impl WsfLiveTerminalBatch {
    /// Expose the marker committed only after cache and bulletin persistence finish.
    pub(super) const fn flush(&self) -> f64 {
        self.flush
    }

    /// Identify a generation that may create bulletin candidates.
    pub(super) const fn has_generation(&self) -> bool {
        self.terminals.is_some()
    }

    /// Transfer settled source values into the actor-local async adapter.
    pub(super) fn into_parts(self) -> (f64, WsfJsonStatus, Option<Vec<WsfVerboseTerminal>>) {
        (self.flush, self.status, self.terminals)
    }
}

/// Own WSF credential, provider lifecycle and fixed-origin transport outside public cache reads.
pub(super) struct WsfLiveProvider {
    access_code: String,
    last_vessel_flush: Option<VesselCacheFlushTimestamp>,
    last_terminal_flush: Option<f64>,
    last_schedule_flush: Option<f64>,
    provider: WsfJobJsonProvider,
    transport: wsf_https::Transport,
}

impl WsfLiveProvider {
    /// Validate bounded secret custody before admitting any provider request.
    pub(super) fn new(transport: wsf_https::Transport, access_code: String) -> Result<Self, ()> {
        // keep missing, oversized, and header-breaking secrets out of the provider owner
        if access_code.is_empty() || access_code.len() > 4_096 || access_code.contains(['\r', '\n'])
        {
            return Err(());
        }
        Ok(Self {
            access_code,
            last_vessel_flush: None,
            last_terminal_flush: None,
            last_schedule_flush: None,
            provider: WsfJobJsonProvider::new(),
            transport,
        })
    }

    /// Fetch one camera generation without moving cache identities off their actor.
    pub(super) async fn fetch_cameras(
        &mut self,
        admitted: Arc<AtomicBool>,
    ) -> Result<WsfLiveCameraBatch, WsfLiveRefreshResult> {
        let mut parser = wsf_json::Parser;
        let mut transport = FencedTransport {
            admitted: Arc::clone(&admitted),
            inner: &mut self.transport,
        };
        let client = WsfJobJsonAsyncClient::new(&mut self.provider, &mut transport, &mut parser);
        let source = WsfCameraRefreshProvider::new(
            &client,
            &self.access_code,
            WsfJsonTimeout::for_environment(WsfJsonEnvironment::Production, None),
        );
        let completion = source
            .fetch_cameras()
            .await
            .map_err(|_| WsfLiveRefreshResult::Failed)?;
        // a settled response may cross the actor boundary only under current custody
        if !admitted.load(Ordering::Acquire) {
            return Err(WsfLiveRefreshResult::Revoked);
        }
        Ok(WsfLiveCameraBatch {
            status: completion.provider_status,
            response: completion.response,
        })
    }

    /// Fetch the dependent cache marker and verbose vessel document without cache custody.
    pub(super) async fn fetch_vessels(
        &mut self,
        admitted: Arc<AtomicBool>,
    ) -> Result<WsfLiveVesselBatch, WsfLiveRefreshResult> {
        let mut parser = wsf_json::Parser;
        let mut transport = FencedTransport {
            admitted: Arc::clone(&admitted),
            inner: &mut self.transport,
        };
        let client = WsfJobJsonAsyncClient::new(&mut self.provider, &mut transport, &mut parser);
        let source = WsfVesselMetadataProvider::new(
            &client,
            &self.access_code,
            WsfJsonTimeout::for_environment(WsfJsonEnvironment::Production, None),
        );
        let flush = source
            .fetch_cache_flush()
            .await
            .map_err(|_| WsfLiveRefreshResult::Failed)?;
        // owner loss after the handed request suppresses every dependent request
        if !admitted.load(Ordering::Acquire) {
            return Err(WsfLiveRefreshResult::Revoked);
        }
        let vessels = if self.last_vessel_flush == Some(flush.value) {
            None
        } else {
            source
                .fetch_verbose_vessels()
                .await
                .map_err(|_| WsfLiveRefreshResult::Failed)?
                .value
        };
        let status = source.status();
        // no settled batch crosses into the cache actor after revocation
        if !admitted.load(Ordering::Acquire) {
            return Err(WsfLiveRefreshResult::Revoked);
        }
        Ok(WsfLiveVesselBatch {
            flush: flush.value,
            status,
            vessels,
        })
    }

    /// Commit unchanged suppression only after the cache actor accepted the complete batch.
    pub(super) fn commit_vessel_flush(&mut self, flush: VesselCacheFlushTimestamp) {
        self.last_vessel_flush = Some(flush);
    }

    /// Fetch terminal markers and verbose data without borrowing any cache identity.
    pub(super) async fn fetch_terminals(
        &mut self,
        admitted: Arc<AtomicBool>,
    ) -> Result<WsfLiveTerminalBatch, WsfLiveRefreshResult> {
        self.fetch_terminals_inner(admitted, false).await
    }

    /// Fetch verbose terminals even when the cache marker is unchanged for the public bulletin POST.
    pub(super) async fn fetch_terminals_forced(
        &mut self,
        admitted: Arc<AtomicBool>,
    ) -> Result<WsfLiveTerminalBatch, WsfLiveRefreshResult> {
        self.fetch_terminals_inner(admitted, true).await
    }

    /// Preserve one provider sequence while selecting only the installed force-bulletin bypass.
    async fn fetch_terminals_inner(
        &mut self,
        admitted: Arc<AtomicBool>,
        force_bulletins: bool,
    ) -> Result<WsfLiveTerminalBatch, WsfLiveRefreshResult> {
        let mut parser = wsf_json::Parser;
        let mut transport = FencedTransport {
            admitted: Arc::clone(&admitted),
            inner: &mut self.transport,
        };
        let client = WsfJobJsonAsyncClient::new(&mut self.provider, &mut transport, &mut parser);
        let timeout = WsfJsonTimeout::for_environment(WsfJsonEnvironment::Production, None);
        let completion = client
            .fetch(
                WsfJobJsonEndpoint::TerminalCacheFlush,
                &self.access_code,
                timeout,
            )
            .await
            .map_err(|_| WsfLiveRefreshResult::Failed)?;
        let flush = match completion.into_parts().1 {
            WsfJobJsonOutcome::Value(WsfJobJsonValue::TerminalCacheFlush(flush))
            | WsfJobJsonOutcome::Unavailable {
                fallback: WsfJobJsonValue::TerminalCacheFlush(flush),
                ..
            } => flush,
            _ => return Err(WsfLiveRefreshResult::Failed),
        };
        // only the public force-bulletin path bypasses unchanged terminal suppression
        let terminals = if self.last_terminal_flush == Some(flush) && !force_bulletins {
            None
        } else {
            // a fresh or forced generation must be re-read until handoff is definitive
            self.last_terminal_flush = None;
            let completion = client
                .fetch(
                    WsfJobJsonEndpoint::VerboseTerminals,
                    &self.access_code,
                    timeout,
                )
                .await
                .map_err(|_| WsfLiveRefreshResult::Failed)?;
            match completion.into_parts().1 {
                WsfJobJsonOutcome::Value(WsfJobJsonValue::VerboseTerminals(terminals))
                | WsfJobJsonOutcome::Unavailable {
                    fallback: WsfJobJsonValue::VerboseTerminals(terminals),
                    ..
                } => terminals,
                _ => return Err(WsfLiveRefreshResult::Failed),
            }
        };
        if !admitted.load(Ordering::Acquire) {
            return Err(WsfLiveRefreshResult::Revoked);
        }
        Ok(WsfLiveTerminalBatch {
            flush,
            status: client.status(),
            terminals,
        })
    }

    /// Promote unchanged suppression only after owner settlement and actor acknowledgement.
    pub(super) fn commit_terminal_flush(&mut self, flush: f64) {
        self.last_terminal_flush = Some(flush);
    }

    /// Fetch daily schedule metadata and pair documents in bounded four-request waves.
    pub(super) async fn fetch_schedules(
        &mut self,
        date: &str,
        pairs: Vec<WsfSchedulePair>,
        admitted: Arc<AtomicBool>,
    ) -> Result<WsfLiveScheduleBatch, WsfLiveRefreshResult> {
        let mut parser = wsf_json::Parser;
        let mut transport = FencedTransport {
            admitted: Arc::clone(&admitted),
            inner: &mut self.transport,
        };
        let client = WsfJobJsonAsyncClient::new(&mut self.provider, &mut transport, &mut parser);
        let timeout = WsfJsonTimeout::for_environment(WsfJsonEnvironment::Production, None);
        let completion = client
            .fetch(
                WsfJobJsonEndpoint::ScheduleCacheFlush,
                &self.access_code,
                timeout,
            )
            .await
            .map_err(|_| WsfLiveRefreshResult::Failed)?;
        let flush = match completion.into_parts().1 {
            WsfJobJsonOutcome::Value(WsfJobJsonValue::ScheduleCacheFlush(flush))
            | WsfJobJsonOutcome::Unavailable {
                fallback: WsfJobJsonValue::ScheduleCacheFlush(flush),
                ..
            } => flush,
            _ => return Err(WsfLiveRefreshResult::Failed),
        };
        // an unchanged generation reuses the actor's complete previous publications
        if self.last_schedule_flush == Some(flush) {
            return Ok(WsfLiveScheduleBatch {
                date: date.to_owned(),
                flush,
                pairs: None,
                status: client.status(),
                valid_range: None,
            });
        }
        let completion = client
            .fetch(
                WsfJobJsonEndpoint::ScheduleValidRange,
                &self.access_code,
                timeout,
            )
            .await
            .map_err(|_| WsfLiveRefreshResult::Failed)?;
        let valid_range = match completion.into_parts().1 {
            WsfJobJsonOutcome::Value(WsfJobJsonValue::ScheduleValidRange(range))
            | WsfJobJsonOutcome::Unavailable {
                fallback: WsfJobJsonValue::ScheduleValidRange(range),
                ..
            } => range,
            _ => return Err(WsfLiveRefreshResult::Failed),
        };
        let mut settled = Vec::with_capacity(pairs.len());
        // preserve the source's four-worker provider concurrency without sharing cache state
        for wave in pairs.chunks(4) {
            let results = join_all(wave.iter().map(|pair| {
                client.fetch(
                    WsfJobJsonEndpoint::SchedulePair {
                        date: date.to_owned(),
                        departing_terminal_id: pair.terminal_id.clone(),
                        arriving_terminal_id: pair.mate_id.clone(),
                    },
                    &self.access_code,
                    timeout,
                )
            }))
            .await;
            // each failed worker rejects the complete source generation after siblings drain
            for (pair, result) in wave.iter().zip(results) {
                let completion = result.map_err(|_| WsfLiveRefreshResult::Failed)?;
                let response = match completion.into_parts().1 {
                    WsfJobJsonOutcome::Value(WsfJobJsonValue::SchedulePair(response))
                    | WsfJobJsonOutcome::Unavailable {
                        fallback: WsfJobJsonValue::SchedulePair(response),
                        ..
                    } => response,
                    _ => return Err(WsfLiveRefreshResult::Failed),
                };
                settled.push((pair.clone(), response));
            }
            // revoke before another wave starts after any already-handed requests drain
            if !admitted.load(Ordering::Acquire) {
                return Err(WsfLiveRefreshResult::Revoked);
            }
        }
        Ok(WsfLiveScheduleBatch {
            date: date.to_owned(),
            flush,
            pairs: Some(settled),
            status: client.status(),
            valid_range,
        })
    }

    /// Commit schedule unchanged suppression only after SQL and cache publication finish.
    pub(super) fn commit_schedule_flush(&mut self, flush: f64) {
        self.last_schedule_flush = Some(flush);
    }

    /// Fetch mates and route details in bounded four-request waves outside the cache actor.
    pub(super) async fn fetch_routes<F>(
        &mut self,
        mates_date: &str,
        admitted: Arc<AtomicBool>,
        mut pair_date: F,
    ) -> Result<WsfLiveRouteBatch, WsfLiveRefreshResult>
    where
        F: FnMut() -> Result<String, ()>,
    {
        let mut parser = wsf_json::Parser;
        let mut transport = FencedTransport {
            admitted: Arc::clone(&admitted),
            inner: &mut self.transport,
        };
        let client = WsfJobJsonAsyncClient::new(&mut self.provider, &mut transport, &mut parser);
        let timeout = WsfJsonTimeout::for_environment(WsfJsonEnvironment::Production, None);
        let completion = client
            .fetch(
                WsfJobJsonEndpoint::TerminalsAndMates {
                    date: mates_date.to_owned(),
                },
                &self.access_code,
                timeout,
            )
            .await
            .map_err(|_| WsfLiveRefreshResult::Failed)?;
        let mates = match completion.into_parts().1 {
            WsfJobJsonOutcome::Value(WsfJobJsonValue::TerminalsAndMates(mates))
            | WsfJobJsonOutcome::Unavailable {
                fallback: WsfJobJsonValue::TerminalsAndMates(mates),
                ..
            } => mates,
            _ => return Err(WsfLiveRefreshResult::Failed),
        };
        // source absence is a valid no-op but still reports provider health
        let Some(mates) = mates else {
            return Ok(WsfLiveRouteBatch {
                pairs: Vec::new(),
                status: client.status(),
            });
        };
        let mut pairs = Vec::with_capacity(mates.len());
        // four-request waves preserve the installed route refresh concurrency ceiling
        for wave in mates.chunks(4) {
            // owner loss before a wave suppresses every request in that wave
            if !admitted.load(Ordering::Acquire) {
                return Err(WsfLiveRefreshResult::Revoked);
            }
            let attempts = wave
                .iter()
                .map(|mate| {
                    let date = pair_date().map_err(|()| WsfLiveRefreshResult::Failed)?;
                    Ok(client.fetch(
                        WsfJobJsonEndpoint::RouteDetails {
                            date,
                            departing_terminal_id: mate.departing_terminal_id.clone(),
                            arriving_terminal_id: mate.arriving_terminal_id.clone(),
                        },
                        &self.access_code,
                        timeout,
                    ))
                })
                .collect::<Result<Vec<_>, WsfLiveRefreshResult>>()?;
            let completions = join_all(attempts).await;
            // every handed request drains before a failure leaves the provider owner
            for (mate, completion) in wave.iter().cloned().zip(completions) {
                let completion = completion.map_err(|_| WsfLiveRefreshResult::Failed)?;
                let details = match completion.into_parts().1 {
                    WsfJobJsonOutcome::Value(WsfJobJsonValue::RouteDetails(details))
                    | WsfJobJsonOutcome::Unavailable {
                        fallback: WsfJobJsonValue::RouteDetails(details),
                        ..
                    } => details,
                    _ => return Err(WsfLiveRefreshResult::Failed),
                };
                pairs.push((mate, details));
            }
        }
        // a settled generation may not cross the actor boundary after revocation
        if !admitted.load(Ordering::Acquire) {
            return Err(WsfLiveRefreshResult::Revoked);
        }
        Ok(WsfLiveRouteBatch {
            pairs,
            status: client.status(),
        })
    }
}

/// Apply one settled provider batch synchronously on the vessel cache owner.
pub(super) fn apply_vessels(
    state: &mut WsfVesselMetadataState,
    cache: &mut WsfVesselModelCache,
    batch: WsfLiveVesselBatch,
) -> (WsfLiveRefreshResult, WsfJsonStatus) {
    let status = batch.status;
    let mut effects = VesselEffects {
        cache,
        flush: batch.flush,
        vessels: batch.vessels,
    };
    let result = match refresh_wsf_vessel_metadata(state, &mut effects) {
        Ok(WsfVesselMetadataResult::Refreshed {
            cached_vessels,
            created_vessels,
            updated_vessels,
            ..
        }) => WsfLiveRefreshResult::Applied {
            entries: cached_vessels,
            changed: created_vessels > 0 || updated_vessels > 0,
            offline: status.offline(),
        },
        Ok(WsfVesselMetadataResult::SkippedUnchanged) => WsfLiveRefreshResult::Applied {
            entries: effects.cache.len(),
            changed: false,
            offline: status.offline(),
        },
        Ok(WsfVesselMetadataResult::SkippedNoData) => WsfLiveRefreshResult::Applied {
            entries: effects.cache.len(),
            changed: false,
            offline: status.offline(),
        },
        Err(_) => WsfLiveRefreshResult::Failed,
    };
    (result, status)
}

/// Apply one settled route generation on the sole route-cache owner.
pub(super) fn apply_routes(
    cache: &mut WsfRouteModelCache<WsfRouteStaticMetadata>,
    batch: WsfLiveRouteBatch,
) -> (WsfLiveRefreshResult, WsfJsonStatus) {
    let status = batch.status;
    let mut authority = WsfRouteStaticAuthority;
    let mut changed = 0_usize;
    // cache mutations preserve source pair order after concurrent request settlement
    for (mate, details) in batch.pairs {
        // retired terminal pairs are purged rather than republished
        if [
            mate.departing_terminal_id.as_str(),
            mate.arriving_terminal_id.as_str(),
        ]
        .iter()
        .any(|terminal_id| REMOVED_TERMINAL_IDS.contains(terminal_id))
        {
            continue;
        }
        let Some(details) = details else {
            continue;
        };
        let route_id = details.route_id.clone();
        let mut projection = WsfRouteProjection {
            static_data: authority.static_route_data(&route_id),
            details,
        };
        // existing inferred fields survive when the checked-in partial omits them
        if let Some(route) = cache.get(&route_id) {
            projection.static_data = authority.merge_existing_static_data(
                &route.publication().projection.static_data,
                projection.static_data,
            );
            if cache
                .update_pair(
                    &route,
                    projection,
                    &mate.departing_terminal_id,
                    &mate.arriving_terminal_id,
                )
                .is_err()
            {
                return (WsfLiveRefreshResult::Failed, status);
            }
            cache.save(&route);
        } else {
            let WsfRouteModelCacheUpdate { route, .. } = cache.get_or_create(
                projection,
                vec![mate.departing_terminal_id, mate.arriving_terminal_id],
            );
            // match the explicit save after getOrCreate's constructor save
            cache.save(&route);
        }
        changed += 1;
    }
    // removed identities are purged only after the whole generation applies
    cache.purge_removed();
    (
        WsfLiveRefreshResult::Applied {
            entries: cache.len(),
            changed: changed > 0,
            offline: status.offline(),
        },
        status,
    )
}

/// Supply already-settled vessel inputs to the reviewed synchronous cache actor.
struct VesselEffects<'a> {
    cache: &'a mut WsfVesselModelCache,
    flush: VesselCacheFlushTimestamp,
    vessels: Option<Vec<WsfVerboseVessel>>,
}

impl WsfVesselMetadataEffects for VesselEffects<'_> {
    type Vessel = WsfVesselHandle;
    type Error = WsfVesselModelCacheError;

    /// Return the settled source marker without another provider request.
    fn fetch_cache_flush(&mut self) -> Result<VesselCacheFlushTimestamp, Self::Error> {
        Ok(self.flush)
    }

    /// Move the settled verbose document into the synchronous refresh exactly once.
    fn fetch_verbose_vessels(&mut self) -> Result<Option<Vec<WsfVerboseVessel>>, Self::Error> {
        Ok(self.vessels.take())
    }

    /// Find one current shared cache identity.
    fn find_vessel(&mut self, id: &str) -> Result<Option<Self::Vessel>, Self::Error> {
        Ok(self.cache.get(id))
    }

    /// Construct one missing vessel from the typed provider projection.
    fn construct_vessel(
        &mut self,
        data: VesselMetadataRecord,
    ) -> Result<Self::Vessel, Self::Error> {
        self.cache.construct_metadata(data)
    }

    /// Update one retained vessel without replacing its identity.
    fn update_vessel(
        &mut self,
        vessel: &mut Self::Vessel,
        data: VesselMetadataRecord,
    ) -> Result<(), Self::Error> {
        self.cache.update_metadata(vessel, data)
    }

    /// Publish one constructed or updated vessel revision.
    fn save_vessel(&mut self, vessel: &mut Self::Vessel) -> Result<(), Self::Error> {
        self.cache.save(vessel)
    }

    /// Return the authoritative cache count after the source loop.
    fn cached_vessel_count(&mut self) -> usize {
        self.cache.len()
    }
}

/// Reject new physical requests as soon as scheduler custody is revoked.
pub(super) struct FencedTransport<'a> {
    admitted: Arc<AtomicBool>,
    inner: &'a mut wsf_https::Transport,
}

impl<'a> FencedTransport<'a> {
    /// Bind one transport borrow to the scheduler's monitored operation fence.
    pub(super) fn new(inner: &'a mut wsf_https::Transport, admitted: Arc<AtomicBool>) -> Self {
        Self { admitted, inner }
    }
}

impl WsfJobJsonAsyncTransport for FencedTransport<'_> {
    type Error = wsf_https::WsfHttpError;
    type BodyFuture = BodyFuture;
    type RequestFuture = HeaderFuture;

    /// Check shared owner admission immediately before each fixed-origin request.
    fn start_wsf_job_json_request(
        &mut self,
        request: WsfJsonRequest,
    ) -> Result<Self::RequestFuture, Self::Error> {
        // revoked commands may drain but may not initiate successor requests
        if !self.admitted.load(Ordering::Acquire) {
            return Err(wsf_https::WsfHttpError::Admission);
        }
        self.inner.start_wsf_job_json_request(request)
    }
}
