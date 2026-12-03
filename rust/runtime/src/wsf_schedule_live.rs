//! Reconcile settled WSF schedule documents with physical crossing rows on the cache actor.

use super::{wsf_live, wsf_schedule_sql, wsf_seed_models::WsfSeedModels};
use ferry_application::{
    contract::Vessel,
    jobs::{
        wsf_owned_schedule_crossing::WsfOwnedScheduleCrossing,
        wsf_public_schedule_cache::WsfPublicScheduleCache,
        wsf_schedule_pair_refresh::{
            WsfScheduleCrossingEvent, WsfScheduleCrossingToken, WsfSchedulePairData,
            WsfSchedulePairEffects, WsfSchedulePairSlot, WsfSchedulePairStart,
            WsfSchedulePairValidRange, WsfScheduleResponse, start_wsf_schedule_pair,
        },
        wsf_schedule_provider_postgres::{
            WsfScheduleProviderPostgresError, WsfScheduleProviderPostgresStart,
            finish_wsf_schedule_provider_postgres_lookup,
            start_wsf_schedule_provider_postgres_lookup,
        },
        wsf_vessel_model_cache::WsfVesselModelCache,
    },
};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

type CrossingError = WsfScheduleProviderPostgresError<wsf_schedule_sql::DatabaseError>;
type StartedCrossing = WsfScheduleProviderPostgresStart<
    <wsf_schedule_sql::Transport as ferry_application::jobs::wsf_schedule_provider_postgres::WsfScheduleProviderPostgresTransport>::Pending,
    wsf_schedule_sql::DatabaseError,
>;

/// Apply one complete schedule generation or retain the previous unchanged publication.
pub(super) async fn apply(
    cache: &WsfPublicScheduleCache,
    models: &WsfSeedModels,
    vessels: &WsfVesselModelCache,
    transport: &mut wsf_schedule_sql::Transport,
    batch: wsf_live::WsfLiveScheduleBatch,
) -> wsf_live::WsfLiveRefreshResult {
    apply_inner(cache, models, vessels, transport, batch, None).await
}

/// Apply one public foreground generation while checking its physical-owner fence.
pub(super) async fn apply_fenced(
    cache: &WsfPublicScheduleCache,
    models: &WsfSeedModels,
    vessels: &WsfVesselModelCache,
    transport: &mut wsf_schedule_sql::Transport,
    batch: wsf_live::WsfLiveScheduleBatch,
    fence: &AtomicBool,
) -> wsf_live::WsfLiveRefreshResult {
    apply_inner(cache, models, vessels, transport, batch, Some(fence)).await
}

/// Reconcile one settled generation and publish only under an optional current fence.
async fn apply_inner(
    cache: &WsfPublicScheduleCache,
    models: &WsfSeedModels,
    vessels: &WsfVesselModelCache,
    transport: &mut wsf_schedule_sql::Transport,
    batch: wsf_live::WsfLiveScheduleBatch,
    fence: Option<&AtomicBool>,
) -> wsf_live::WsfLiveRefreshResult {
    let (date, _flush, pairs, status, valid_range) = batch.into_parts();
    let Some(pairs) = pairs else {
        return wsf_live::WsfLiveRefreshResult::Applied {
            entries: cache.ordered_handles().len(),
            changed: false,
            offline: status.offline(),
        };
    };
    let valid_range = valid_range.map(|range| WsfSchedulePairValidRange {
        from: range.from,
        to: range.to,
    });
    let mut published = 0;
    // pair publications remain serial on the actor while each pair's SQL starts together
    for (pair, response) in pairs {
        // owner loss before a pair suppresses all of its physical reads and publication
        if fence.is_some_and(|fence| !fence.load(Ordering::Acquire)) {
            return wsf_live::WsfLiveRefreshResult::Revoked;
        }
        let mut effects = Effects {
            lookups: Vec::new(),
            models,
            response: Some(response),
            transport,
            vessels,
        };
        let started = match start_wsf_schedule_pair(
            &pair.terminal_id,
            &pair.mate_id,
            &date,
            valid_range,
            &mut effects,
        ) {
            Ok(started) => started,
            Err(_) => return wsf_live::WsfLiveRefreshResult::Failed,
        };
        let ready = match started {
            WsfSchedulePairStart::SkippedNoResponse => continue,
            WsfSchedulePairStart::Ready(ready) => ready,
            WsfSchedulePairStart::Running(mut running) => {
                let lookups = std::mem::take(&mut effects.lookups);
                let mut succeeded = false;
                // drain every already-started sibling even after the first row failure
                for lookup in lookups {
                    let completion =
                        finish_wsf_schedule_provider_postgres_lookup(effects.transport, lookup)
                            .await;
                    match running.complete_crossing(
                        completion.token,
                        completion.result,
                        &mut effects,
                    ) {
                        WsfScheduleCrossingEvent::Succeeded => succeeded = true,
                        WsfScheduleCrossingEvent::Failure { .. } => succeeded = false,
                        WsfScheduleCrossingEvent::Ignored
                        | WsfScheduleCrossingEvent::Running
                        | WsfScheduleCrossingEvent::SettledAfterFailure => {}
                    }
                }
                // only a completely fulfilled barrier owns publishable pair data
                if !succeeded {
                    return wsf_live::WsfLiveRefreshResult::Failed;
                }
                let Some(ready) = running.into_ready() else {
                    return wsf_live::WsfLiveRefreshResult::Failed;
                };
                ready
            }
        };
        let data = ready.into_publication(&mut effects);
        // physical reads may drain after loss but their cache result remains unpublished
        if fence.is_some_and(|fence| !fence.load(Ordering::Acquire)) {
            return wsf_live::WsfLiveRefreshResult::Revoked;
        }
        cache.publish_owned(data);
        published += 1;
    }
    wsf_live::WsfLiveRefreshResult::Applied {
        entries: cache.ordered_handles().len(),
        changed: published > 0,
        offline: status.offline(),
    }
}

struct Effects<'a> {
    lookups: Vec<StartedCrossing>,
    models: &'a WsfSeedModels,
    response: Option<Option<WsfScheduleResponse>>,
    transport: &'a mut wsf_schedule_sql::Transport,
    vessels: &'a WsfVesselModelCache,
}

impl WsfSchedulePairEffects for Effects<'_> {
    type Crossing = WsfOwnedScheduleCrossing;
    type Error = CrossingError;
    type Schedule = ();
    type Vessel = Vessel;

    /// Return the provider response already settled outside cache custody exactly once.
    fn fetch_schedule(
        &mut self,
        _terminal_id: &str,
        _mate_id: &str,
        _date: &str,
    ) -> Result<Option<WsfScheduleResponse>, Self::Error> {
        self.response.take().ok_or_else(legacy_error)
    }

    /// Start each physical row lookup before the pair barrier begins awaiting callbacks.
    fn start_crossing_lookup(
        &mut self,
        _time_index: usize,
        terminal_id: &str,
        mate_id: &str,
        departure_time: f64,
        token: WsfScheduleCrossingToken,
    ) {
        self.lookups
            .push(start_wsf_schedule_provider_postgres_lookup(
                self.transport,
                terminal_id,
                mate_id,
                departure_time,
                token,
            ));
    }

    /// Read the nullable vessel identity from the exact public half of the selected row.
    fn crossing_vessel_id<'a>(&mut self, crossing: &'a Self::Crossing) -> Option<&'a str> {
        crossing
            .public()
            .vessel_id
            .as_ref()
            .and_then(Option::as_deref)
    }

    /// Read the nullable vessel name from the exact public half of the selected row.
    fn crossing_vessel_name<'a>(&mut self, crossing: &'a Self::Crossing) -> Option<&'a str> {
        crossing
            .public()
            .vessel_name
            .as_ref()
            .and_then(Option::as_deref)
    }

    /// Project a complete current vessel or retain the provider's partial fallback.
    fn cached_vessel(&mut self, vessel_id: &str) -> Option<Self::Vessel> {
        self.vessels
            .read_view()
            .get(vessel_id)
            .and_then(|vessel| vessel.public_vessel().ok())
    }

    /// Use the first current route containing both directed terminal identities.
    fn route_crossing_time_minutes(&mut self, terminal_id: &str, mate_id: &str) -> Option<f64> {
        self.models
            .route_crossing_time_minutes(terminal_id, mate_id)
    }

    /// Sample real local epoch seconds at the source's passage and publication boundaries.
    fn local_now_seconds(&mut self) -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |duration| duration.as_secs_f64())
    }

    /// Format the source's Pacific weekly sailing identifier without ambient timezone state.
    fn format_wuid(&mut self, departure_time: f64) -> String {
        format_wuid(departure_time)
    }

    /// Preserve provider slots when the best-effort tidal source is unavailable.
    fn merge_tidal_cancellations(
        &mut self,
        _date: &str,
        _terminal_id: &str,
        _mate_id: &str,
        slots: Vec<WsfSchedulePairSlot<Self::Crossing, Self::Vessel>>,
    ) -> Vec<WsfSchedulePairSlot<Self::Crossing, Self::Vessel>> {
        eprintln!("WSF schedule tidal source unavailable; retaining provider slots");
        slots
    }

    /// Reject the legacy publication path outside the owned schedule cache.
    fn get_or_create_schedule(
        &mut self,
        _key: &str,
        _data: &WsfSchedulePairData<Self::Crossing, Self::Vessel>,
    ) -> Result<(Self::Schedule, bool), Self::Error> {
        Err(legacy_error())
    }

    /// Reject legacy mutation outside the owned schedule cache.
    fn update_existing_schedule(
        &mut self,
        _schedule: &mut Self::Schedule,
        _data: &WsfSchedulePairData<Self::Crossing, Self::Vessel>,
    ) -> Result<(), Self::Error> {
        Err(legacy_error())
    }

    /// Reject legacy save outside the owned schedule cache.
    fn save_schedule(&mut self, _schedule: &mut Self::Schedule) -> Result<(), Self::Error> {
        Err(legacy_error())
    }
}

/// Build one unreachable legacy-path error without inventing provider data.
fn legacy_error() -> CrossingError {
    WsfScheduleProviderPostgresError::Driver(wsf_schedule_sql::DatabaseError::InvalidQuery)
}

/// Match Luxon's `CCC-HH-mm` output for the reviewed Pacific time zone.
fn format_wuid(departure_time: f64) -> String {
    let utc_seconds = departure_time.floor() as i64;
    let offset = ferry_application::ssr::pacific_projection::offset_at_utc(utc_seconds);
    let local_seconds = utc_seconds.saturating_add(i64::from(offset));
    let day = local_seconds.div_euclid(86_400);
    let seconds = local_seconds.rem_euclid(86_400);
    let weekday = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
        [usize::try_from((day + 4).rem_euclid(7)).expect("weekday range")];
    format!(
        "{weekday}-{:02}-{:02}",
        seconds.div_euclid(3_600),
        seconds.rem_euclid(3_600).div_euclid(60)
    )
}
