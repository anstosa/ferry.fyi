//! One bounded NWS cache behind the admitted route weather read.
//!
//! Retirement budget exhaustion keeps this process cache incomplete. The active feed
//! cannot supply a complete history of the lost cancellations, so polling stops.

use super::{
    InvalidOutput, Output, configure_provider_fixture,
    fixture_https::{Authority, HttpsClient},
    nws_alerts::{Snapshot, Unavailable, iso_millis},
    nws_geography::{Pair, Routes},
    production_http,
};
use ferry_application::{
    api::{
        ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
        ordinary_public_nonwsf_application::{select_public_weather_read, weather_wire_timestamp},
    },
    contract::WsfStatus,
    http::{
        api_policy::{ApiError, ApiErrorCode},
        buffered_response::{BufferedPlan, ContentLengthPlan},
        buffered_response_writer::{BufferedResponseHeaders, write_buffered_response},
        cache::CachePolicy,
        http_date::{HeaderDate, parse_header_date},
        ordinary_request_body::BoundOrdinaryApplicationRequest,
    },
};
use hyper::{HeaderMap, StatusCode};
use serde_json::{Value, json};
use std::{
    env, io,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::{Mutex, watch},
    time::Instant,
};

const MIN_INTERVAL: Duration = Duration::from_secs(60);
const DEADLINE: Duration = Duration::from_secs(4);
const MAX_BYTES: usize = 4 * 1024 * 1024;

pub(super) struct Weather {
    routes: Routes,
    client: Option<Arc<HttpsClient>>,
    cache: Arc<Mutex<Cache>>,
}

struct Cache {
    state: Option<Cached>,
    failure: Option<Unavailable>,
    failures: u32,
    next_check: Instant,
    in_flight: Option<watch::Receiver<bool>>,
}

struct Cached {
    snapshot: Arc<Snapshot>,
    checked_at: i64,
}

struct Acquisition {
    result: Result<Snapshot, Unavailable>,
    next_delay: Duration,
}

impl Weather {
    /// configure the production or explicitly isolated local transport
    pub(super) fn configure(deployed: bool, development: bool) -> io::Result<Self> {
        let client = match env::var("FERRY_LOCAL_NWS_FIXTURE").as_deref() {
            Ok("1") if !deployed && !development => {
                let (endpoint, roots) = configure_provider_fixture(
                    "FERRY_LOCAL_NWS_FIXTURE_ENDPOINT",
                    "FERRY_LOCAL_NWS_FIXTURE_CA",
                )?;
                Some(
                    HttpsClient::new(endpoint, roots, Authority::NwsAlerts)
                        .map_err(|_| io::Error::other("invalid disposable NWS provider"))?,
                )
            }
            Err(env::VarError::NotPresent) if deployed || development => {
                // unavailable trust leaves the NWS read independently unavailable
                production_http::load_system_roots()
                    .ok()
                    .and_then(|roots| HttpsClient::production_nws(roots).ok())
            }
            Err(env::VarError::NotPresent) => None,
            _ => {
                return Err(io::Error::other(
                    "NWS fixtures require an isolated local runtime",
                ));
            }
        };
        Ok(Self {
            routes: Routes::load(),
            client: client.map(Arc::new),
            cache: Arc::new(Mutex::new(Cache {
                state: None,
                failure: None,
                failures: 0,
                next_check: Instant::now(),
                in_flight: None,
            })),
        })
    }

    /// enter only the sealed canonical weather operation
    pub(super) async fn write(
        &self,
        request: &BoundOrdinaryApplicationRequest<'_, Value>,
        environment: OrdinaryRuntimeEnvironment,
        wsf_status: impl FnOnce() -> WsfStatus,
        output: &mut Output,
    ) -> Result<bool, InvalidOutput> {
        let (status, body, head) = match select_public_weather_read(request, environment) {
            Ok(Some(route)) if self.routes.admits(&route.departing_id, &route.arriving_id) => (
                200,
                self.read(&route.departing_id, &route.arriving_id, !route.head)
                    .await,
                route.head,
            ),
            Ok(Some(route)) => (404, json!({"error":"resource_not_found"}), route.head),
            Ok(None) => return Ok(false),
            Err(_) => (
                400,
                json!({"error":ApiErrorCode::InvalidRequest.wire()}),
                request.ingress().request().method == "HEAD",
            ),
        };
        let status_wire = wsf_status();
        let mut source = json!({"offline": status_wire.offline});
        // preserve optional wsf status fields
        if let Some(ready) = status_wire.core_ready {
            source["coreReady"] = json!(ready);
        }
        // preserve optional wsf warmup state
        if let Some(warming) = status_wire.warming {
            source["warming"] = json!(warming);
        }
        let bytes = serde_json::to_vec(&json!({"body": body, "wsfStatus": source}))
            .map_err(|_| InvalidOutput)?;
        let [_, (_, error_robots), _] = ApiError::HEADERS;
        write_buffered_response(
            output,
            BufferedResponseHeaders {
                cache: CachePolicy::Live.headers(),
                allow_origin: request.cors.origin,
                strict_transport_security: request.ingress().selection().strict_transport_security,
                vary_append: &request.cors.vary.into_iter().collect::<Vec<_>>(),
                rate: &request.rate_headers.iter().collect::<Vec<_>>(),
                nested_rate: &[],
                retry_after: None,
                www_authenticate: None,
                robots: (status >= 400).then_some(error_robots),
                content_disposition: None,
                content_type: Some("application/json; charset=utf-8"),
                x_content_type_options: None,
                additional: &[],
            },
            BufferedPlan {
                status,
                etag: None,
                content_length: ContentLengthPlan::Set(bytes.len()),
                strip_content_type: false,
                strip_transfer_encoding: false,
                body: (!head).then_some(&bytes),
            },
        )?;
        Ok(true)
    }

    // join one budgeted regional refresh before projecting the selected pair
    async fn read(&self, departing: &str, arriving: &str, may_refresh: bool) -> Value {
        let Some(pair) = self.routes.pair(departing, arriving) else {
            return unavailable(departing, arriving, Unavailable::Coverage, None);
        };
        let mut cache = self.cache.lock().await;
        // head and unrecoverable continuity loss read only existing state
        if may_refresh && !cache.retirement_continuity_lost() {
            let waiter = match (&cache.in_flight, &self.client) {
                (Some(waiter), _) => Some(waiter.clone()),
                (None, Some(client)) if Instant::now() >= cache.next_check => {
                    let (signal, waiter) = watch::channel(false);
                    let previous = cache
                        .state
                        .as_ref()
                        .map(|state| Arc::clone(&state.snapshot));
                    cache.in_flight = Some(waiter.clone());
                    let cache = Arc::clone(&self.cache);
                    let client = Arc::clone(client);
                    // keep provider custody independent of request cancellation
                    tokio::spawn(async move {
                        let started_at = Instant::now();
                        let acquisition = fetch(&client, previous.as_deref()).await;
                        let mut state = cache.lock().await;
                        state.apply(acquisition, started_at, unix_millis());
                        signal.send_replace(true);
                    });
                    Some(waiter)
                }
                _ => None
            };
            // await the existing bounded worker at most once
            if let Some(mut waiter) = waiter {
                drop(cache);
                let _ = waiter.wait_for(|ready| *ready).await;
                cache = self.cache.lock().await;
            }
        }
        cache.project(departing, arriving, &pair, unix_millis())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nws_alerts::RETIREMENT_BUDGET;

    const OLD_SENT: &str = "2026-12-31T23:00:00Z";
    const NOW: &str = "2027-01-01T00:00:20Z";
    const LOST: &str = "urn:oid:1.3.0";

    // start each cache scenario with no earlier observation
    fn empty_cache() -> Cache {
        Cache {
            state: None,
            failure: None,
            failures: 0,
            next_check: Instant::now(),
            in_flight: None
        }
    }

    // decode the next regional collection against the actual held evidence
    fn observation(cache: &Cache, features: Vec<Value>, checked_at: i64) -> Result<Snapshot, Unavailable> {
        let bytes = serde_json::to_vec(&json!({"type":"FeatureCollection","features":features})).unwrap();
        Snapshot::decode(&bytes, cache.state.as_ref().map(|held| held.snapshot.as_ref()), checked_at)
    }

    // apply an acquisition through the runtime cache path
    fn publish(cache: &mut Cache, result: Result<Snapshot, Unavailable>, checked_at: i64) {
        cache.apply(Acquisition { result, next_delay: MIN_INTERVAL }, Instant::now(), checked_at);
    }

    // build one actual public cancellation containing exact earlier references
    fn cancel(id: &str, references: Vec<Value>) -> Value {
        json!({
            "type":"Feature", "properties":{
                "id":id, "sent":NOW, "status":"Actual", "scope":"Public",
                "messageType":"Cancel", "references":references
            }
        })
    }

    // project the valid publication that a later feed may repeat
    fn warning() -> Value {
        json!({
            "type":"Feature", "geometry":null, "properties":{
                "id":LOST, "sent":OLD_SENT, "effective":OLD_SENT,
                "expires":"2027-01-01T04:00:00Z", "status":"Actual", "scope":"Public",
                "messageType":"Alert", "event":"Gale Warning", "geocode":{"UGC":["PZZ134"]}
            }
        })
    }

    #[test]
    // ensure losing a valid cancellation cannot become a later clear or replay
    fn retirement_overflow_latches_across_later_observations() {
        let routes = Routes::load();
        let pair = routes.pair("11", "17").unwrap();
        let mut cache = empty_cache();
        let now = iso_millis(NOW).unwrap();
        let full = cancel("urn:oid:1.0.0", (0..RETIREMENT_BUDGET)
            .map(|index| json!({"identifier":format!("urn:oid:1.2.{index}"), "sent":OLD_SENT}))
            .collect());
        let initial = observation(&cache, vec![full], now).unwrap();
        publish(&mut cache, Ok(initial), now);
        assert_eq!(cache.project("11", "17", &pair, now)["status"], "current");

        let overflow = cancel("urn:oid:1.0.1", vec![json!({"identifier":LOST,"sent":OLD_SENT})]);
        let next = now + 60_000;
        let lost = observation(&cache, vec![overflow], next);
        assert!(matches!(&lost, Err(Unavailable::RetirementContinuityLost)));
        publish(&mut cache, lost, next);
        assert_eq!(cache.project("11", "17", &pair, next)["reason"], "incomplete");

        // simulate both a replay and a later clean feed reaching acquisition completion
        for (minutes, features) in [(2, vec![warning()]), (3, vec![]), (4, vec![warning()])] {
            let checked = now + minutes * 60_000;
            let later = observation(&cache, features, checked).unwrap();
            let rows = later.project(&pair, checked, checked).unwrap().advisories;
            assert_eq!(rows.len(), usize::from(minutes != 3));
            publish(&mut cache, Ok(later), checked);
            assert!(cache.retirement_continuity_lost());
            let body = cache.project("11", "17", &pair, checked);
            assert_eq!(body["status"], "unavailable");
            assert_eq!(body["reason"], "incomplete");
            assert!(body.get("advisories").is_none());
        }
    }

    #[test]
    // keep recoverable source errors separate from lost retirement evidence
    fn ordinary_incomplete_collection_recovers_on_valid_observation() {
        let routes = Routes::load();
        let pair = routes.pair("11", "17").unwrap();
        let mut cache = empty_cache();
        let now = iso_millis(NOW).unwrap();
        let malformed = Snapshot::decode(b"{}", None, now);
        assert!(matches!(&malformed, Err(Unavailable::Incomplete)));
        publish(&mut cache, malformed, now);
        assert_eq!(cache.project("11", "17", &pair, now)["reason"], "incomplete");
        assert!(!cache.retirement_continuity_lost());

        let checked = now + 60_000;
        let valid = observation(&cache, vec![warning()], checked).unwrap();
        publish(&mut cache, Ok(valid), checked);
        let body = cache.project("11", "17", &pair, checked);
        assert_eq!(body["status"], "current");
        assert_eq!(body["advisories"][0]["id"], LOST);
    }

    #[test]
    // verify both readers subscribe before releasing the shared observation
    fn concurrent_route_reads_join_the_pending_observation() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        runtime.block_on(async {
            let (worker, pending) = watch::channel(false);
            let weather = Arc::new(Weather {
                routes: Routes::load(),
                client: None,
                cache: Arc::new(Mutex::new(Cache {
                    state: None,
                    failure: None,
                    failures: 0,
                    next_check: Instant::now(),
                    in_flight: Some(pending)
                }))
            });
            let admiralty = Arc::clone(&weather);
            let sound = Arc::clone(&weather);
            let first = tokio::spawn(async move { admiralty.read("11", "17", true).await });
            let second = tokio::spawn(async move { sound.read("3", "7", true).await });
            tokio::time::timeout(Duration::from_secs(1), async {
                // the cache holds the first receiver and each get holds another
                while worker.receiver_count() != 3 {
                    tokio::task::yield_now().await;
                }
            }).await.unwrap();
            assert!(!first.is_finished() && !second.is_finished());
            let now = unix_millis();
            let snapshot = Snapshot::decode(br#"{"type":"FeatureCollection","features":[]}"#, None, now).unwrap();
            weather.cache.lock().await.apply(Acquisition {
                result: Ok(snapshot),
                next_delay: MIN_INTERVAL
            }, Instant::now(), now);
            worker.send_replace(true);
            let first = first.await.unwrap();
            let second = second.await.unwrap();
            assert_eq!(first["status"], "current");
            assert_eq!(second["status"], "current");
            assert_eq!(first["checkedAt"], second["checkedAt"]);
            assert_eq!(first["departingId"], "11");
            assert_eq!(second["departingId"], "3");
        });
    }
}

impl Cache {
    // an active collection cannot reconstruct a cancellation lost at capacity
    fn retirement_continuity_lost(&self) -> bool {
        self.failure == Some(Unavailable::RetirementContinuityLost)
    }

    // publish the normalized region atomically and update the shared request budget
    fn apply(&mut self, acquisition: Acquisition, started_at: Instant, checked_at: i64) {
        self.in_flight = None;
        // retain the failure for this cache lifetime when proof cannot be restored
        if self.retirement_continuity_lost() {
            return;
        }
        self.next_check = started_at + MIN_INTERVAL.max(acquisition.next_delay);
        match acquisition.result {
            Ok(snapshot) => {
                self.state = Some(Cached {
                    snapshot: Arc::new(snapshot),
                    checked_at,
                });
                self.failure = None;
                self.failures = 0;
            }
            Err(reason) => {
                self.failure = Some(reason);
                self.failures = self.failures.saturating_add(1);
                let backoff = MIN_INTERVAL * (1 << self.failures.saturating_sub(1).min(4));
                self.next_check = self.next_check.max(started_at + backoff);
            }
        }
    }

    // expose source failure independently of a previous observation
    fn project(&self, departing: &str, arriving: &str, pair: &Pair<'_>, now: i64) -> Value {
        let last_checked = self
            .state
            .as_ref()
            .and_then(|state| weather_wire_timestamp(state.checked_at));
        // held snapshots never override a current fetch failure
        if let Some(reason) = self.failure {
            return unavailable(departing, arriving, reason, last_checked);
        }
        let Some(state) = &self.state else {
            return unavailable(departing, arriving, Unavailable::Source, None);
        };
        match state.snapshot.project(pair, state.checked_at, now) {
            Ok(result) => json!({
                "source":"nws", "departingId":departing, "arrivingId":arriving, "status":"current",
                "checkedAt": last_checked,
                "freshUntil": weather_wire_timestamp(result.fresh_until),
                "sourceUpdatedAt": state.snapshot.updated_at.and_then(weather_wire_timestamp),
                "advisories": result.advisories,
            }),
            Err(reason) => unavailable(departing, arriving, reason, last_checked),
        }
    }
}

// provide an explicit unavailable response without an empty list
fn unavailable(
    departing: &str,
    arriving: &str,
    reason: Unavailable,
    checked: Option<String>,
) -> Value {
    json!({
        "source":"nws", "departingId":departing, "arrivingId":arriving, "status":"unavailable",
        "reason":reason.wire(), "lastCheckedAt":checked,
    })
}

// apply one deadline across tls headers and the bounded identity body
async fn fetch(client: &HttpsClient, previous: Option<&Snapshot>) -> Acquisition {
    let deadline = Instant::now() + DEADLINE;
    let Ok(response) = client.get_nws_alerts(deadline).await else {
        return Acquisition {
            result: Err(Unavailable::Source),
            next_delay: MIN_INTERVAL,
        };
    };
    let next_delay = provider_delay(response.headers(), unix_millis());
    let status = response.status();
    let result = match status {
        StatusCode::OK => match response.body(MAX_BYTES, deadline).await {
            Ok(bytes) => Snapshot::decode(&bytes, previous, unix_millis()),
            Err(_) => Err(Unavailable::Incomplete),
        },
        // a conditional response is not valid when this reader sends no validators
        StatusCode::NOT_MODIFIED => Err(Unavailable::Incomplete),
        _ => Err(Unavailable::Source),
    };
    Acquisition { result, next_delay }
}

// honor provider retry times and shared cache freshness requirements
fn provider_delay(headers: &HeaderMap, now: i64) -> Duration {
    let cache = headers
        .get_all("cache-control")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|value| {
            let (name, seconds) = value.trim().split_once('=')?;
            matches!(name, "max-age" | "s-maxage")
                .then_some(seconds.trim_matches('"').parse::<u64>().ok()?)
        })
        .max()
        .unwrap_or(0);
    let retry = headers
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            value.parse::<u64>().ok().or_else(|| {
                let stamp = match parse_header_date(Some(value)) {
                    HeaderDate::UtcMillis(stamp) => Some(stamp),
                    _ => iso_millis(value),
                }?;
                Some((stamp.saturating_sub(now).max(0) as u64).div_ceil(1_000))
            })
        })
        .unwrap_or(0);
    // cap untrusted header arithmetic at the supported day-scale hold
    Duration::from_secs(cache.max(retry).min(86_400))
}

// read the wall clock for public source timestamps
fn unix_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}
