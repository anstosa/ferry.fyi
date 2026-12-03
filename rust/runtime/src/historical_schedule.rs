//! Serve completed schedule history through the existing typed public owner.

use ferry_application::{
    api::{
        current_schedule::CurrentServiceDate,
        ordinary_cached_schedule_post_application::CachedSchedulePostCommand,
        public_schedule_route_wire::{
            PublicScheduleRouteErrorPort, PublicScheduleWireResponse,
            encode_public_schedule_exception, encode_public_schedule_response,
        },
        public_schedule_service::{
            PublicScheduleInput, PublicScheduleService, PublicScheduleServiceResult,
        },
        wsf_ordinary_dispatch::{WsfCurrentScheduleRoute, WsfDatedScheduleRoute},
        wsf_public_schedule_read::{
            WsfPublicScheduleActiveEffects, WsfPublicScheduleRead, WsfPublicScheduleReadClock,
        },
    },
    contract::{Vessel, WsfStatus},
    http::api_policy::{ChallengeHint, ErrorHints},
    jobs::{
        forecast_pacific_calendar::ForecastPacificCalendar,
        forecast_public_named_zone::ReviewedPublicForecastNamedZones,
        public_schedule_historical_postgres::{
            PublicScheduleHistoricalPostgres, PublicScheduleHistoricalPostgresTransport,
            PublicScheduleHistoricalProjectionDelegate,
        },
        public_schedule_historical_read::{
            PublicHistoricalCrossing, PublicScheduleHistoricalPort, PublicScheduleHistoricalQuery,
        },
        wsf_public_schedule_cache::WsfPublicScheduleCache,
        wsf_public_schedule_record::WsfPublicScheduleRecord,
        wsf_vessel_model_cache::WsfVesselModelCacheRead,
    },
};
use std::{
    convert::Infallible,
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

struct NoHistory;

impl PublicScheduleHistoricalPort for NoHistory {
    type Error = Infallible;

    /// A caller-proven current cache hit never opens historical PostgreSQL.
    async fn read_ordered_public_crossings<'a>(
        &'a mut self,
        _query: PublicScheduleHistoricalQuery<'a>,
    ) -> Result<Vec<PublicHistoricalCrossing>, Self::Error> {
        Ok(Vec::new())
    }

    /// Current cache-hit forecasting never resolves a persisted historical vessel.
    fn cached_historical_vessel(&mut self, _id: &str) -> Option<Vessel> {
        None
    }

    /// Current cache-hit forecasting never formats a persisted historical sailing.
    fn historical_wuid(&mut self, _departure_seconds: f64) -> Result<String, Self::Error> {
        unreachable!("current cache hit cannot format historical WUID")
    }
}

struct HistoricalVessels<'a>(&'a WsfVesselModelCacheRead);

impl PublicScheduleHistoricalProjectionDelegate for HistoricalVessels<'_> {
    type Error = ();

    /// Resolve from the same real fleet cache used by the public vessel owner.
    fn cached_historical_vessel(&mut self, id: &str) -> Option<Vessel> {
        self.0.get(id)?.public_vessel().ok()
    }

    /// Reproduce the installed Luxon literal CCC and server-local UTC time.
    fn historical_wuid(&mut self, departure_seconds: f64) -> Result<String, ()> {
        // PostgreSQL's installed departureTime column is int4 epoch seconds
        if !departure_seconds.is_finite()
            || departure_seconds.fract() != 0.0
            || !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&departure_seconds)
        {
            return Err(());
        }
        let local = (departure_seconds as i32).rem_euclid(86_400);
        Ok(format!("CCC-{:02}-{:02}", local / 3_600, local / 60 % 60))
    }
}

/// Read only the actor's existing schedule cache, never the history or provider transport.
pub(super) fn cached_post(
    command: CachedSchedulePostCommand,
    service: &PublicScheduleService,
    schedules: &WsfPublicScheduleCache,
    status: WsfStatus,
) -> Option<PublicScheduleWireResponse> {
    let mut clock = Clock(status);
    // an explicit date retains its source spelling and needs no current clock lookup
    let current = if command.needs_current_date() {
        Some(
            ForecastPacificCalendar::project_service_date(clock.now_milliseconds() / 1_000.0)
                .ok()
                .flatten()?,
        )
    } else {
        None
    };
    let mut owner = WsfPublicScheduleRead {
        cache: schedules,
        clock,
        effects: (),
        history: (),
        named_zones: (),
    };
    command
        .execute(
            service,
            current.as_deref().and_then(CurrentServiceDate::new),
            &mut owner,
        )
        .ok()
        .flatten()
}

/// Serve one canonical current route from the actor's already-refreshed schedule cache.
pub(super) fn current(
    route: WsfCurrentScheduleRoute,
    service: &PublicScheduleService,
    schedules: &WsfPublicScheduleCache,
    status: WsfStatus,
) -> Option<PublicScheduleWireResponse> {
    let mut clock = Clock(status);
    let service_date =
        ForecastPacificCalendar::project_service_date(clock.now_milliseconds() / 1_000.0)
            .ok()
            .flatten()?;
    let (departing_id, arriving_id) = route.terminal_ids();
    let input = ferry_application::api::public_schedule_service::PublicScheduleInput {
        arriving_id,
        date: &service_date,
        departing_id,
    };
    let mut owner = WsfPublicScheduleRead {
        cache: schedules,
        clock,
        effects: (),
        history: (),
        named_zones: (),
    };
    let result = service.get_cached_public_schedule(input, &mut owner);
    encode_public_schedule_response(&result, status).ok()
}

/// Serve today's cache hit, or defer a miss to the admitted live reader.
pub(super) fn dated_current(
    input: PublicScheduleInput<'_>,
    service: &PublicScheduleService,
    schedules: &WsfPublicScheduleCache,
    status: WsfStatus,
    current_service_date: Option<&str>,
    refresh_admitted: bool,
) -> Option<PublicScheduleWireResponse> {
    // keep completed history and future dates on their existing paths
    if Some(input.date) != current_service_date {
        return None;
    }
    let mut owner = WsfPublicScheduleRead {
        cache: schedules,
        clock: Clock(status),
        effects: (),
        history: (),
        named_zones: (),
    };
    let result = service.get_current_ssr_schedule(input, &mut owner);
    // let the active reader claim or join a cold refresh
    if refresh_admitted
        && matches!(
            result,
            PublicScheduleServiceResult::Warming | PublicScheduleServiceResult::Refreshing
        )
    {
        return None;
    }
    encode_public_schedule_response(&result, status).ok()
}

/// Run forecast readiness only for a caller-proven current live cache hit.
pub(super) async fn current_active<E>(
    route: WsfCurrentScheduleRoute,
    service: &PublicScheduleService,
    schedules: &WsfPublicScheduleCache,
    status: WsfStatus,
    effects: E,
) -> Option<PublicScheduleWireResponse>
where
    E: WsfPublicScheduleActiveEffects + PublicScheduleRouteErrorPort<Infallible>,
{
    let mut clock = Clock(status);
    let service_date =
        ForecastPacificCalendar::project_service_date(clock.now_milliseconds() / 1_000.0)
            .ok()
            .flatten()?;
    let mut owner = WsfPublicScheduleRead {
        cache: schedules,
        clock,
        effects,
        history: NoHistory,
        named_zones: ReviewedPublicForecastNamedZones,
    };
    route
        .execute(service, CurrentServiceDate::new(&service_date)?, &mut owner)
        .await
        .ok()
}

/// Refresh a live miss or run forecast readiness for a dated live schedule.
pub(super) async fn dated_active<E>(
    route: WsfDatedScheduleRoute,
    service: &PublicScheduleService,
    schedules: &WsfPublicScheduleCache,
    status: WsfStatus,
    effects: E,
) -> Option<PublicScheduleWireResponse>
where
    E: WsfPublicScheduleActiveEffects + PublicScheduleRouteErrorPort<Infallible>,
{
    let mut owner = WsfPublicScheduleRead {
        cache: schedules,
        clock: Clock(status),
        effects,
        history: NoHistory,
        named_zones: ReviewedPublicForecastNamedZones,
    };
    route.execute(service, &mut owner).await.ok()
}

#[derive(Clone, Copy)]
struct Clock(WsfStatus);

impl WsfPublicScheduleReadClock for Clock {
    /// Sample the same wall clock after the real historical lookup settles.
    fn now_milliseconds(&mut self) -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(-1.0, |offset| offset.as_millis() as f64)
    }

    /// Use readiness from the current owner turn rather than the request thread.
    fn wsf_status(&mut self) -> WsfStatus {
        self.0
    }
}

/// Run only the selected completed-date branch using the actor's own cache identities.
pub(super) async fn read<T: PublicScheduleHistoricalPostgresTransport>(
    command: WsfDatedScheduleRoute,
    service: &PublicScheduleService,
    schedules: &WsfPublicScheduleCache,
    vessels: &WsfVesselModelCacheRead,
    status: WsfStatus,
    transport: &mut T,
) -> Option<PublicScheduleWireResponse> {
    let mut projection = HistoricalVessels(vessels);
    let mut owner = WsfPublicScheduleRead {
        cache: schedules,
        clock: Clock(status),
        effects: (),
        history: PublicScheduleHistoricalPostgres::new(transport, &mut projection),
        named_zones: ReviewedPublicForecastNamedZones,
    };
    match service
        .get_completed_public_schedule(command.input(), &mut owner)
        .await
    {
        Ok(Some(result)) => encode_public_schedule_response(&result, status).ok(),
        Ok(None) => None,
        Err(_) => encode_public_schedule_exception(
            ErrorHints {
                status: None,
                status_code: None,
                canonical_challenge: ChallengeHint::Nullish,
                lowercase_challenge: ChallengeHint::Nullish,
            },
            status,
        )
        .ok(),
    }
}

/// Read one exact passive render source, including persisted completed dates.
pub(super) async fn read_passive<T: PublicScheduleHistoricalPostgresTransport>(
    input: PublicScheduleInput<'_>,
    service: &PublicScheduleService,
    schedules: &WsfPublicScheduleCache,
    vessels: &WsfVesselModelCacheRead,
    status: WsfStatus,
    transport: &mut T,
) -> Result<PublicScheduleServiceResult<Rc<WsfPublicScheduleRecord>>, ()> {
    let mut projection = HistoricalVessels(vessels);
    let mut owner = WsfPublicScheduleRead {
        cache: schedules,
        clock: Clock(status),
        effects: (),
        history: PublicScheduleHistoricalPostgres::new(transport, &mut projection),
        named_zones: ReviewedPublicForecastNamedZones,
    };
    service
        .get_public_ssr_schedule(input, &mut owner)
        .await
        .map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferry_application::jobs::wsf_schedule_pair_refresh::{
        WsfSchedulePairData, wsf_schedule_key,
    };

    /// Verify the directed cache response and the 03:00 Pacific service-day change.
    #[test]
    fn explicitly_dated_current_schedule_uses_the_live_cache() {
        const SERVICE_START: f64 = 1_796_036_400_000.0;
        let service = PublicScheduleService::default();
        let schedules = WsfPublicScheduleCache::default();
        let status = WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        };
        // select the same directed schedule the browser requests
        let current = |date, now, refresh_admitted| {
            let service_date =
                ForecastPacificCalendar::project_service_date(now / 1_000.0).unwrap();
            dated_current(
                PublicScheduleInput {
                    arriving_id: "14",
                    date,
                    departing_id: "5",
                },
                &service,
                &schedules,
                status,
                service_date.as_deref(),
                refresh_admitted,
            )
        };

        assert!(current("2026-11-30", SERVICE_START - 1.0, true).is_none());
        assert!(current("2026-11-29", SERVICE_START, true).is_none());
        assert!(current("2026-12-01", SERVICE_START, true).is_none());

        assert!(current("2026-11-30", SERVICE_START, true).is_none());
        let warming = current("2026-11-30", SERVICE_START, false).expect("retryable cache miss");
        assert_eq!(warming.metadata.status, 503);
        let body: serde_json::Value =
            serde_json::from_slice(warming.representation()).expect("warming response");
        assert_eq!(body["body"]["status"], "warming");

        schedules.publish_owned(WsfSchedulePairData {
            date: "2026-11-30".to_owned(),
            forecast_source_updated_at: None,
            key: wsf_schedule_key("5", "14", "2026-11-30"),
            mate_id: "14".to_owned(),
            slots: Vec::new(),
            source_updated_at: SERVICE_START / 1_000.0,
            terminal_id: "5".to_owned(),
            valid_range: None,
        });
        let response = current("2026-11-30", SERVICE_START, true).expect("cached current schedule");
        assert_eq!(response.metadata.status, 200);
        let body: serde_json::Value =
            serde_json::from_slice(response.representation()).expect("schedule response");
        assert_eq!(body["body"]["schedule"]["date"], "2026-11-30");
        assert_eq!(body["body"]["schedule"]["terminalId"], "5");
        assert_eq!(body["body"]["schedule"]["mateId"], "14");
    }
}
