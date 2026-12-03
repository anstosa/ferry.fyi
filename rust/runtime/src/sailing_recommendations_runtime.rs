//! Read causal schedule and capacity evidence for the accounted public recommendation routes.

use super::{
    google_places_https::AccountedPlaces,
    google_routes_https::{Effects, Transport},
    native_sql::Uuid,
    postgres::{Pool, ReadinessDatabase},
    terminal_actor::TerminalActor,
};
use ferry_application::{
    api::{
        fill_timing::FillTimingObservation,
        google_routes_provider::{
            GoogleRouteDestination, GoogleRouteRequest, GoogleRouteResult, get_google_route,
        },
        sailing_recommendations::SailingRecommendationRequest,
    },
    jobs::wsf_public_schedule_record::WsfPublicScheduleRecord,
    persistence::{
        admin_terminal_locations_sql::TERMINAL_LOCATION_READ_SQL,
        fill_timing_observation_read::{
            FILL_TIMING_OBSERVATION_READ_SQL, FILL_TIMING_OBSERVATION_READ_UNBOUNDED_SQL,
            FillTimingObservationReadInput, FillTimingObservationReadPlan,
            FillTimingObservationReadTransport, FillTimingObservationRow,
            read_fill_timing_observations,
        },
    },
};
use std::{io, sync::Arc, time::Duration};
use tokio::time::{Instant, timeout, timeout_at};
use tokio_postgres::{
    Row,
    types::{FromSql, ToSql},
};

const DATABASE_LIMIT: Duration = Duration::from_millis(2_500);

#[derive(Clone)]
pub(super) struct Runtime {
    database: Arc<Pool>,
    terminals: Arc<TerminalActor>,
    transport: Transport,
    api_key: Arc<str>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Error {
    Provider,
    Store,
    Schedule,
}

impl Runtime {
    /// Bind a configured provider to the same terminal and PostgreSQL request owners.
    pub(super) fn new(
        database: &ReadinessDatabase,
        terminals: Arc<TerminalActor>,
        transport: Transport,
        api_key: String,
    ) -> io::Result<Self> {
        // reject invalid credential headers before opening a paid owner
        if api_key.is_empty()
            || api_key.len() > 512
            || hyper::header::HeaderValue::from_str(&api_key).is_err()
        {
            return Err(io::Error::other("invalid routing configuration"));
        }
        Ok(Self {
            database: Arc::new(database.pool(4)),
            terminals,
            transport,
            api_key: Arc::from(api_key),
        })
    }

    /// Resolve only the configured booth for the exact terminal.
    pub(super) async fn destination(
        &self,
        terminal: &str,
    ) -> Result<Option<GoogleRouteDestination>, Error> {
        let rows = sql(&self.database, TERMINAL_LOCATION_READ_SQL, &[&terminal]).await?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let identity = get::<&str>(row, 0)?;
        let latitude = get::<Option<f64>>(row, 1)?;
        let longitude = get::<Option<f64>>(row, 2)?;
        Ok(match (latitude, longitude) {
            (Some(latitude), Some(longitude))
                if identity == terminal
                    && (-90.0..=90.0).contains(&latitude)
                    && (-180.0..=180.0).contains(&longitude) =>
            {
                Some(GoogleRouteDestination {
                    latitude,
                    longitude,
                })
            }
            _ => None,
        })
    }

    /// Inspect a detached typed record from the actual WSF schedule cache.
    pub(super) async fn schedule(
        &self,
        departure: &str,
        arrival: &str,
        date: &str,
    ) -> Result<Option<WsfPublicScheduleRecord>, Error> {
        timeout(
            DATABASE_LIMIT,
            self.terminals
                .recommendation_schedule(departure, arrival, date),
        )
        .await
        .map_err(|_| Error::Schedule)?
        .ok_or(Error::Schedule)
    }

    /// Open a counted attempt using the existing shared ledger before the provider send.
    pub(super) async fn route(
        &self,
        usage: &mut AccountedPlaces,
        request: &SailingRecommendationRequest,
        destination: GoogleRouteDestination,
    ) -> Result<GoogleRouteResult, Error> {
        get_google_route(
            &mut Effects {
                transport: &self.transport,
                usage,
            },
            &self.api_key,
            &GoogleRouteRequest {
                mode: request.mode,
                origin: request.origin.clone(),
            },
            destination,
        )
        .await
        .map_err(|_| Error::Provider)
    }

    /// Read causal capacity observations only after the source schedule has been frozen.
    pub(super) async fn observations(
        &self,
        input: FillTimingObservationReadInput<'_>,
    ) -> Result<Vec<FillTimingObservation>, Error> {
        read_fill_timing_observations(&mut Observations(&self.database), input)
            .await
            .map_err(|_| Error::Store)
    }

    /// Stop reusing sessions after the enclosing paid request owner has drained.
    pub(super) async fn close(&self) {
        self.database.close().await;
    }
}

struct Observations<'a>(&'a Pool);

impl FillTimingObservationReadTransport for Observations<'_> {
    type Error = Error;

    /// Run the exact typed capacity read and preserve SQL row ordering.
    async fn read<'a>(
        &'a mut self,
        statement: &'static str,
        plan: &'a FillTimingObservationReadPlan<'a>,
    ) -> Result<Vec<FillTimingObservationRow>, Error> {
        let mut args: Vec<&(dyn ToSql + Sync)> =
            vec![&plan.arrival_id, &plan.departure_id, &plan.departure_times];
        match (statement, &plan.as_of) {
            (FILL_TIMING_OBSERVATION_READ_SQL, Some(bound)) => args.push(bound),
            (FILL_TIMING_OBSERVATION_READ_UNBOUNDED_SQL, None) => {}
            _ => return Err(Error::Store),
        }
        sql(self.0, statement, &args)
            .await?
            .iter()
            .map(observation)
            .collect()
    }
}

/// Project exact raw cells before the application applies its own causal-safe number rules.
fn observation(row: &Row) -> Result<FillTimingObservationRow, Error> {
    Ok(FillTimingObservationRow {
        allocation_group_id: get::<Option<Uuid>>(row, 0)?.as_ref().map(Uuid::text),
        departure_time: get(row, 1)?,
        drive_up_displayed: get(row, 2)?,
        drive_up_spaces: get(row, 3)?,
        is_cancelled: get(row, 4)?,
        max_space_count: get(row, 5)?,
        poll_id: get::<Uuid>(row, 6)?.text(),
        received_at: get(row, 7)?,
        reporting_state_at_receipt: get(row, 8)?,
        source_kind: get(row, 9)?,
        usable_for_fill_label: get(row, 10)?,
        vessel_id: get(row, 11)?,
    })
}

/// Check out a bounded connection and keep cancellation with the exact read lease.
async fn sql(
    pool: &Pool,
    query: &'static str,
    args: &[&(dyn ToSql + Sync)],
) -> Result<Vec<Row>, Error> {
    let deadline = Instant::now() + DATABASE_LIMIT;
    let lease = timeout_at(deadline, pool.checkout())
        .await
        .ok()
        .flatten()
        .ok_or(Error::Store)?;
    let rows = lease
        .bounded(deadline, lease.client().query(query, args))
        .await
        .map_err(|_| Error::Store)?;
    pool.release(lease);
    Ok(rows)
}

/// Project a single driver column without returning its contents on failure.
fn get<'a, T: FromSql<'a>>(row: &'a Row, index: usize) -> Result<T, Error> {
    row.try_get(index).map_err(|_| Error::Store)
}
