//! Physical WSF JSON headers and bounded bodies over the verified fixture transport.

use super::{
    fixture_https::{Authority, FixtureHttpsError, HttpsClient},
    wsf_live,
};
use ferry_application::jobs::{
    wsf_job_json_async_provider::{
        WsfJobJsonAsyncBodyDelivery, WsfJobJsonAsyncClient, WsfJobJsonAsyncHeaderDelivery,
        WsfJobJsonAsyncTransport,
    },
    wsf_job_json_provider::WsfJobJsonProvider,
    wsf_json_provider::{WSF_JSON_ORIGIN, WsfJsonRequest, WsfJsonTimeout},
    wsf_route_model_cache::WsfRouteModelCache,
    wsf_schedule_refresh::WsfSchedulePair,
    wsf_vessel_metadata_async::{WsfVesselMetadataProvider, refresh_wsf_vessel_metadata_async},
    wsf_vessel_metadata_refresh::{WsfVesselMetadataResult, WsfVesselMetadataState},
    wsf_vessel_model_cache::WsfVesselModelCache,
};
use hyper::Uri;
use rustls::RootCertStore;
use std::{
    future::Future,
    net::SocketAddr,
    pin::Pin,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};
use tokio::{sync::Semaphore, time::Instant};

pub(super) const MAX_BODY: usize = 16 * 1024 * 1024;
const CONNECTIONS: usize = 8;
const CAMERA_FEED_PATH: &str = "/ferries/vesselwatch/Cameras.ashx";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum WsfHttpError {
    Admission,
    Fixture(FixtureHttpsError),
    Verification,
}

type HeaderFuture =
    Pin<Box<dyn Future<Output = WsfJobJsonAsyncHeaderDelivery<WsfHttpError, BodyFuture>> + Send>>;
type BodyFuture = Pin<Box<dyn Future<Output = WsfJobJsonAsyncBodyDelivery<WsfHttpError>> + Send>>;

#[derive(Clone)]
pub(super) struct Transport {
    client: HttpsClient,
    camera_feed: Option<HttpsClient>,
    slots: Arc<Semaphore>,
}

impl Transport {
    /// Bind WSF's exact production TLS identity to the system trust roots.
    pub(super) fn production(roots: RootCertStore) -> Result<Self, WsfHttpError> {
        Ok(Self {
            client: HttpsClient::production_wsf(roots.clone()).map_err(WsfHttpError::Fixture)?,
            camera_feed: Some(
                HttpsClient::production_wsf_camera_feed(roots).map_err(WsfHttpError::Fixture)?,
            ),
            slots: Arc::new(Semaphore::new(CONNECTIONS)),
        })
    }

    /// Bind WSF's exact TLS identity to a disposable endpoint.
    pub(super) fn local(endpoint: SocketAddr, roots: RootCertStore) -> Result<Self, WsfHttpError> {
        Ok(Self {
            client: HttpsClient::new(endpoint, roots, Authority::Wsf)
                .map_err(WsfHttpError::Fixture)?,
            camera_feed: None,
            slots: Arc::new(Semaphore::new(CONNECTIONS)),
        })
    }
}

impl WsfJobJsonAsyncTransport for Transport {
    type Error = WsfHttpError;
    type BodyFuture = BodyFuture;
    type RequestFuture = HeaderFuture;

    /// Keep the slot through the body event and use one absolute deadline across both events.
    fn start_wsf_job_json_request(
        &mut self,
        request: WsfJsonRequest,
    ) -> Result<HeaderFuture, WsfHttpError> {
        let deadline =
            Instant::now() + Duration::from_millis(u64::from(request.timeout().delay_ms()));
        let target = origin_target(&request).map_err(WsfHttpError::Fixture)?;
        let (client, target) = self
            .camera_feed
            .as_ref()
            .and_then(|client| public_camera_target(&target).map(|path| (client, path)))
            .unwrap_or((&self.client, target));
        // acquire capacity before the first physical request
        let permit = Arc::clone(&self.slots)
            .try_acquire_owned()
            .map_err(|_| WsfHttpError::Admission)?;
        let client = client.clone();
        Ok(Box::pin(async move {
            let response = match client.get(target, request.accept(), deadline).await {
                Ok(response) => response,
                Err(FixtureHttpsError::HeaderTimeout) => {
                    return WsfJobJsonAsyncHeaderDelivery::Timeout;
                }
                Err(error) => {
                    return WsfJobJsonAsyncHeaderDelivery::Transport(WsfHttpError::Fixture(error));
                }
            };
            let status = response.status().as_u16();
            let body: BodyFuture = Box::pin(async move {
                let _permit = permit;
                match response.body(MAX_BODY, deadline).await {
                    Ok(bytes) => WsfJobJsonAsyncBodyDelivery::Bytes(bytes.to_vec()),
                    Err(FixtureHttpsError::BodyTimeout) => WsfJobJsonAsyncBodyDelivery::Timeout,
                    Err(error) => WsfJobJsonAsyncBodyDelivery::Body(WsfHttpError::Fixture(error)),
                }
            });
            WsfJobJsonAsyncHeaderDelivery::Response { status, body }
        }))
    }
}

/// Use the canonical public feed without forwarding the WSF API credential.
fn public_camera_target(target: &Uri) -> Option<Uri> {
    (target.path() == CAMERA_FEED_PATH).then(|| Uri::from_static(CAMERA_FEED_PATH))
}

#[cfg(test)]
mod tests {
    use super::{CAMERA_FEED_PATH, public_camera_target};
    use hyper::Uri;

    #[test]
    // route only the exact feed without its legacy credential query
    fn routes_only_the_public_camera_feed_without_credentials() {
        let camera = Uri::from_static("/ferries/vesselwatch/Cameras.ashx?apiaccesscode=test");
        let public = public_camera_target(&camera).expect("public camera feed");
        assert_eq!(public.path(), CAMERA_FEED_PATH);
        assert!(public.query().is_none());
        assert!(
            public_camera_target(&Uri::from_static(
                "/ferries/api/vessels/rest/vessellocations?apiaccesscode=test"
            ))
            .is_none()
        );
    }
}

/// Reduce the sealed absolute WSF URL to its original path and query.
fn origin_target(request: &WsfJsonRequest) -> Result<Uri, FixtureHttpsError> {
    // the typed WSF JSON facade never supplies another method
    if request.method() != "GET" {
        return Err(FixtureHttpsError::Configuration);
    }
    request
        .url()
        .strip_prefix(WSF_JSON_ORIGIN)
        .filter(|part| part.starts_with('/'))
        .ok_or(FixtureHttpsError::Configuration)?
        .parse()
        .map_err(|_| FixtureHttpsError::Configuration)
}

/// Drive the real header/body boundary only against the isolated TLS fixture.
pub(super) async fn verify_fixture(
    endpoint: SocketAddr,
    roots: RootCertStore,
) -> Result<(), WsfHttpError> {
    let mut transport = Transport::local(endpoint, roots)?;
    let cases = [
        ("fixture-json", 1_500.0),
        ("cacheflushdate", 1_500.0),
        ("fixture-header-timeout", 300.0),
        ("fixture-body-timeout", 300.0),
        ("fixture-large-body", 1_500.0),
    ];
    // issue independent cases; no upstream provider, operation, or scheduler is activated
    for (name, deadline) in cases {
        let request = WsfJsonRequest::build(
            &format!("{WSF_JSON_ORIGIN}/ferries/api/{name}"),
            "fixture + key",
            WsfJsonTimeout::from_number(deadline),
        )
        .map_err(|_| WsfHttpError::Verification)?;
        let headers = transport.start_wsf_job_json_request(request)?.await;
        if name == "fixture-header-timeout" {
            if !matches!(headers, WsfJobJsonAsyncHeaderDelivery::Timeout) {
                return Err(WsfHttpError::Verification);
            }
            continue;
        }
        let WsfJobJsonAsyncHeaderDelivery::Response { status: 200, body } = headers else {
            return Err(WsfHttpError::Verification);
        };
        let matched = match (name, body.await) {
            ("fixture-json" | "cacheflushdate", WsfJobJsonAsyncBodyDelivery::Bytes(bytes)) => {
                bytes == b"{}"
            }
            ("fixture-body-timeout", WsfJobJsonAsyncBodyDelivery::Timeout) => true,
            (
                "fixture-large-body",
                WsfJobJsonAsyncBodyDelivery::Body(WsfHttpError::Fixture(
                    FixtureHttpsError::BodyLimit,
                )),
            ) => true,
            _ => false,
        };
        if !matched {
            return Err(WsfHttpError::Verification);
        }
    }
    verify_fixture_vessel_metadata(&mut transport).await?;
    verify_fixture_live_batches(transport).await
}

/// Exercise cache flush, strict payload projection, and same-object restoration end to end.
async fn verify_fixture_vessel_metadata(transport: &mut Transport) -> Result<(), WsfHttpError> {
    let mut owner = WsfJobJsonProvider::new();
    let mut parser = super::wsf_json::Parser;
    let client = WsfJobJsonAsyncClient::new(&mut owner, transport, &mut parser);
    let source = WsfVesselMetadataProvider::new(
        &client,
        "fixture + key",
        WsfJsonTimeout::from_number(1_500.0),
    );
    let mut cache = WsfVesselModelCache::new();
    let mut state = WsfVesselMetadataState::new();
    let first = refresh_wsf_vessel_metadata_async(&mut state, &source, &mut cache)
        .await
        .map_err(|_| WsfHttpError::Verification)?;
    let handle = cache.get("74").ok_or(WsfHttpError::Verification)?;
    let original = handle.publication();
    // common shape projection must compose with the existing local ship override
    if first.result
        != (WsfVesselMetadataResult::Refreshed {
            cached_vessels: 1,
            created_vessels: 1,
            received_vessels: 1,
            updated_vessels: 0,
        })
        || first.flush_unavailable.is_some()
        || first.verbose_unavailable.is_some()
        || original.metadata.name != "Chimacum"
        || !original.metadata.has_wifi
        || original.metadata.vehicle_capacity != 120.0
    {
        return Err(WsfHttpError::Verification);
    }
    let second = refresh_wsf_vessel_metadata_async(&mut state, &source, &mut cache)
        .await
        .map_err(|_| WsfHttpError::Verification)?;
    // unchanged markers never request or decode a second verbose body
    if second.result != WsfVesselMetadataResult::SkippedUnchanged {
        return Err(WsfHttpError::Verification);
    }
    let previous = state.last_flush();
    // malformed response cannot advance the marker or replace the model
    if refresh_wsf_vessel_metadata_async(&mut state, &source, &mut cache)
        .await
        .is_ok()
        || state.last_flush() != previous
        || handle.publication().metadata.name != "Chimacum"
    {
        return Err(WsfHttpError::Verification);
    }

    let recovered = refresh_wsf_vessel_metadata_async(&mut state, &source, &mut cache)
        .await
        .map_err(|_| WsfHttpError::Verification)?;
    let current = cache.get("74").ok_or(WsfHttpError::Verification)?;
    // verify that an accepted new generation updates the observed object in place
    if recovered.result
        != (WsfVesselMetadataResult::Refreshed {
            cached_vessels: 1,
            created_vessels: 0,
            received_vessels: 1,
            updated_vessels: 1,
        })
        || recovered.flush_unavailable.is_some()
        || recovered.verbose_unavailable.is_some()
        || state.last_flush().map(|stamp| stamp.epoch_seconds()) != Some(101.0)
        || !handle.same_object(&current)
        || handle.publication().metadata.name != "Chimacum updated"
        || original.metadata.name != "Chimacum"
    {
        return Err(WsfHttpError::Verification);
    }
    Ok(())
}

/// Prove the production fetch/apply split for vessel and route metadata against loopback TLS.
async fn verify_fixture_live_batches(transport: Transport) -> Result<(), WsfHttpError> {
    let mut provider = wsf_live::WsfLiveProvider::new(transport, "fixture + key".to_owned())
        .map_err(|()| WsfHttpError::Verification)?;
    let admitted = Arc::new(AtomicBool::new(true));
    let camera_batch = provider
        .fetch_cameras(Arc::clone(&admitted))
        .await
        .map_err(|_| WsfHttpError::Verification)?;
    let (camera_status, cameras) = camera_batch.into_parts();
    // prove the non-API WSDOT endpoint is decoded before long terminal work depends on it
    if camera_status.offline()
        || cameras
            .as_ref()
            .map(|response| response.feed_content_list.len())
            != Some(1)
    {
        return Err(WsfHttpError::Verification);
    }
    let batch = provider
        .fetch_vessels(Arc::clone(&admitted))
        .await
        .map_err(|_| WsfHttpError::Verification)?;
    let vessel_flush = batch.flush();
    let mut state = WsfVesselMetadataState::new();
    let mut vessels = WsfVesselModelCache::new();
    let (result, _) = wsf_live::apply_vessels(&mut state, &mut vessels, batch);
    let vessel = vessels.get("74").ok_or(WsfHttpError::Verification)?;
    if !matches!(
        result,
        wsf_live::WsfLiveRefreshResult::Applied {
            entries: 1,
            changed: true,
            offline: false
        }
    ) || vessel.publication().metadata.name != "Live batch"
    {
        return Err(WsfHttpError::Verification);
    }
    provider.commit_vessel_flush(vessel_flush);
    let batch = provider
        .fetch_vessels(Arc::clone(&admitted))
        .await
        .map_err(|_| WsfHttpError::Verification)?;
    let (result, _) = wsf_live::apply_vessels(&mut state, &mut vessels, batch);
    if !matches!(
        result,
        wsf_live::WsfLiveRefreshResult::Applied {
            entries: 1,
            changed: false,
            offline: false
        }
    ) {
        return Err(WsfHttpError::Verification);
    }
    let batch = provider
        .fetch_routes("2026-11-29", Arc::clone(&admitted), || {
            Ok("2026-11-29".to_owned())
        })
        .await
        .map_err(|_| WsfHttpError::Verification)?;
    let mut routes = WsfRouteModelCache::new();
    let (result, _) = wsf_live::apply_routes(&mut routes, batch);
    let route = routes.get("7").ok_or(WsfHttpError::Verification)?;
    let publication = route.publication();
    if !matches!(
        result,
        wsf_live::WsfLiveRefreshResult::Applied {
            entries: 1,
            changed: true,
            offline: false
        }
    ) || publication.projection.details.abbreviation != "BAT"
        || publication.terminal_ids.as_ref() != [1.to_string(), 2.to_string()]
    {
        return Err(WsfHttpError::Verification);
    }
    let batch = provider
        .fetch_schedules(
            "2026-11-29",
            vec![WsfSchedulePair {
                terminal_id: "1".to_owned(),
                mate_id: "2".to_owned(),
            }],
            Arc::clone(&admitted),
        )
        .await
        .map_err(|_| WsfHttpError::Verification)?;
    let schedule_flush = batch.flush();
    let (date, _, pairs, status, valid_range) = batch.into_parts();
    let Some([(pair, Some(response))]) = pairs.as_deref() else {
        return Err(WsfHttpError::Verification);
    };
    // prove fixed endpoints, directed identity, range parsing and empty sailing preservation
    if date != "2026-11-29"
        || pair.terminal_id != "1"
        || pair.mate_id != "2"
        || response
            .terminal_combos
            .first()
            .map(|combo| combo.times.len())
            != Some(0)
        || valid_range.map(|range| (range.from, range.to)) != Some((100.0, 200.0))
        || status.offline()
    {
        return Err(WsfHttpError::Verification);
    }
    provider.commit_schedule_flush(schedule_flush);
    let unchanged = provider
        .fetch_schedules("2026-11-29", Vec::new(), Arc::clone(&admitted))
        .await
        .map_err(|_| WsfHttpError::Verification)?;
    // unchanged schedule markers suppress valid-range and pair requests
    if unchanged.into_parts().2.is_some() {
        return Err(WsfHttpError::Verification);
    }
    Ok(())
}
