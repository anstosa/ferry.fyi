use super::*;

use std::{
    convert::Infallible,
    future::{Future, ready},
    task::{Context, Poll, Waker},
};

use crate::{
    api::{
        public_schedule_service::{
            PublicScheduleInput, PublicSchedulePayload, PublicScheduleService,
            PublicScheduleServiceResult,
        },
        public_schedule_wire::encode_public_historical_schedule,
    },
    jobs::{
        forecast_postgres_crossing::ForecastPostgresCrossingRow,
        forecast_postgres_query::ForecastPostgresBind,
        forecast_public_named_zone::ReviewedPublicForecastNamedZones,
        public_schedule_historical_postgres::{
            PublicScheduleHistoricalPostgres, PublicScheduleHistoricalPostgresQuery,
            PublicScheduleHistoricalPostgresTransport, PublicScheduleHistoricalProjectionDelegate,
        },
    },
};

const FROM: i32 = 1_795_172_400;
const TO: i32 = 1_795_258_800;
const NOW_MILLIS: f64 = 1_795_521_600_000.0;

struct Clock;

impl WsfPublicScheduleReadClock for Clock {
    /// Hold the explicit Pacific service-day observation.
    fn now_milliseconds(&mut self) -> f64 {
        NOW_MILLIS
    }

    /// A returned historical row needs no core readiness check.
    fn wsf_status(&mut self) -> WsfStatus {
        panic!("a historical hit must not sample readiness")
    }
}

#[derive(Default)]
struct InertDriver {
    statement: Option<PublicScheduleHistoricalPostgresQuery>,
}

impl PublicScheduleHistoricalPostgresTransport for InertDriver {
    type Error = Infallible;

    /// Observe real bound values and return one source-shaped nullable row without a database.
    fn read_public_schedule_historical_rows<'a>(
        &'a mut self,
        query: PublicScheduleHistoricalPostgresQuery,
    ) -> impl Future<Output = Result<Vec<ForecastPostgresCrossingRow>, Self::Error>> + 'a {
        assert!(self.statement.replace(query).is_none());
        ready(Ok(vec![ForecastPostgresCrossingRow {
            id: 27,
            arrival_id: Some(14),
            departure_delta: None,
            departure_id: Some(5),
            departure_time: Some(FROM + 1_800),
            drive_up_capacity: None,
            capacity_report_updated_at: None,
            capacity_reporting_started_at: None,
            has_drive_up: None,
            has_reservations: None,
            is_cancelled: None,
            reservable_capacity: None,
            total_capacity: None,
            vessel_id: None,
            vessel_name: None,
        }]))
    }
}

struct HistoricalProjection;

impl PublicScheduleHistoricalProjectionDelegate for HistoricalProjection {
    type Error = Infallible;

    /// A null vessel ID does not probe the vessel cache.
    fn cached_historical_vessel(&mut self, _id: &str) -> Option<Vessel> {
        panic!("null vessel assignment must skip cache lookup")
    }

    /// Supply the source default-zone WUID from the held fixture.
    fn historical_wuid(&mut self, departure_seconds: f64) -> Result<String, Self::Error> {
        assert_eq!(departure_seconds, f64::from(FROM + 1_800));
        Ok("CCC-03-30".to_owned())
    }
}

/// Bind the exact passive SQL read and preserve observed SQL nulls through the final JSON.
#[test]
fn passive_history_uses_bound_rows_without_laundering_sql_nulls() {
    let cache = WsfPublicScheduleCache::default();
    let service = PublicScheduleService::default();
    let mut driver = InertDriver::default();
    let mut projection = HistoricalProjection;
    let result = {
        let mut ports = WsfPublicScheduleRead {
            cache: &cache,
            clock: Clock,
            effects: (),
            history: PublicScheduleHistoricalPostgres::new(&mut driver, &mut projection),
            named_zones: ReviewedPublicForecastNamedZones,
        };
        let mut read = std::pin::pin!(service.get_public_ssr_schedule(
            PublicScheduleInput {
                arriving_id: "+14",
                departing_id: "005",
                date: "2026-11-20",
            },
            &mut ports,
        ));
        let mut context = Context::from_waker(Waker::noop());
        // the driver is inert but still uses the complete awaited read path
        match read.as_mut().poll(&mut context) {
            Poll::Ready(result) => result.expect("typed query and projection succeed"),
            Poll::Pending => panic!("inert read must be ready"),
        }
    };
    let PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Historical(schedule),
        timestamp,
    } = result
    else {
        panic!("a historical hit must be available");
    };
    assert_eq!(timestamp, NOW_MILLIS / 1_000.0);
    assert_eq!(schedule.key, "005-+14-2026-11-20");
    let statement = driver.statement.expect("one prepared historical statement");
    assert_eq!(
        statement.binds,
        [
            ForecastPostgresBind::Text("+14".to_owned()),
            ForecastPostgresBind::Text("005".to_owned()),
            ForecastPostgresBind::Int4(FROM),
            ForecastPostgresBind::Int4(TO),
        ]
    );
    assert!(statement.sql.ends_with(
        "(\"Crossing\".\"departureTime\" >= $3::int4 AND \"Crossing\".\"departureTime\" < $4::int4) ORDER BY \"Crossing\".\"departureTime\" ASC"
    ));
    let wire = String::from_utf8(encode_public_historical_schedule(&schedule).unwrap()).unwrap();
    assert!(wire.contains(
        "\"driveUpCapacity\":null,\"hasDriveUp\":null,\"hasReservations\":null,\"isCancelled\":null,\"reservableCapacity\":null,\"totalCapacity\":null"
    ));
    assert!(wire.contains("\"vehicleCapacity\":null"));
    assert!(wire.contains("\"arrivalId\":\"14\""));
    assert!(wire.contains("\"departureId\":\"5\""));
    assert!(wire.contains("\"wuid\":\"CCC-03-30\""));
}
