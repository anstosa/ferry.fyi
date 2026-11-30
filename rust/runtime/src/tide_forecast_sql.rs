//! Bind normalized NOAA tide forecasts to the installed Sequelize table shape.

use super::{
    forecast_sql_scalar::sequelize_integer_seconds,
    postgres::{Pool, ReadinessDatabase},
};
use ferry_application::jobs::tide_forecast_refresh::{
    TIDE_FORECAST_UPSERT_POLICY, TideForecastRecord, TideForecastUpsertPolicy, TideForecastWrite,
    tide_forecast_writes,
};
use std::time::{Duration, SystemTime};
use tokio::time::{Instant, timeout_at};

const OPERATION_LIMIT: Duration = Duration::from_secs(3);
const UPSERT_SQL: &str = r#"INSERT INTO "TideForecasts" ("terminalId", "stationId", "forecastFor", "fetchedAt", "waterLevelM", "datum", "provider", "timezone", "createdAt", "updatedAt")
SELECT $1, "stationId", "forecastFor", "fetchedAt", "waterLevelM", "datum", "provider", "timezone", $9, $9
FROM UNNEST($2::text[], $3::integer[], $4::integer[], $5::double precision[], $6::text[], $7::text[], $8::text[])
AS batch("stationId", "forecastFor", "fetchedAt", "waterLevelM", "datum", "provider", "timezone")
ON CONFLICT ("terminalId", "forecastFor", "provider") DO UPDATE SET "datum"=EXCLUDED."datum", "fetchedAt"=EXCLUDED."fetchedAt", "stationId"=EXCLUDED."stationId", "timezone"=EXCLUDED."timezone", "waterLevelM"=EXCLUDED."waterLevelM", "updatedAt"=EXCLUDED."updatedAt";"#;

/// Name storage failures without carrying SQL or provider values into diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DatabaseError {
    Policy,
    Projection,
    Unavailable,
}

/// Own the bounded physical sessions used by one tide-store adapter.
pub(super) struct Database {
    pool: Pool,
}

impl Database {
    /// Allocate an inert store over an already-vetted local database endpoint.
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self {
            pool: database.pool(1),
        }
    }

    /// Close every reusable session after all one-shot writes have settled.
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }

    /// Atomically upsert one terminal's already-normalized and deduplicated rows.
    pub(super) async fn upsert(
        &self,
        terminal_id: &str,
        records: &[TideForecastWrite],
        policy: TideForecastUpsertPolicy,
    ) -> Result<usize, DatabaseError> {
        require_policy(policy)?;
        // the source skips bulkCreate entirely for an empty provider result
        if records.is_empty() {
            return Ok(0);
        }
        let mut batch = ProjectedBatch::default();
        // each array has the same cardinality because they grow in one loop
        for record in records {
            batch.append(terminal_id, record)?;
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = timeout_at(deadline, self.pool.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(DatabaseError::Unavailable)?;
        // one atomic statement preserves bulk behavior and never replays uncertain writes
        let model_timestamp = SystemTime::now();
        let affected = lease
            .bounded(
                deadline,
                lease.client().execute(
                    UPSERT_SQL,
                    &[
                        &terminal_id,
                        &batch.station_ids,
                        &batch.forecast_times,
                        &batch.fetch_times,
                        &batch.water_levels,
                        &batch.datums,
                        &batch.providers,
                        &batch.timezones,
                        &model_timestamp,
                    ],
                ),
            )
            .await
            .map_err(|_| DatabaseError::Unavailable)?;
        self.pool.release(lease);
        (affected == records.len() as u64)
            .then_some(records.len())
            .ok_or(DatabaseError::Projection)
    }
}

#[derive(Default)]
struct ProjectedBatch<'a> {
    datums: Vec<&'a str>,
    fetch_times: Vec<i32>,
    forecast_times: Vec<i32>,
    providers: Vec<&'a str>,
    station_ids: Vec<&'a str>,
    timezones: Vec<&'a str>,
    water_levels: Vec<Option<f64>>,
}

/// Require the exact source conflict and replacement fields before opening storage.
fn require_policy(policy: TideForecastUpsertPolicy) -> Result<(), DatabaseError> {
    (policy.conflict_fields == TIDE_FORECAST_UPSERT_POLICY.conflict_fields
        && policy.update_on_duplicate == TIDE_FORECAST_UPSERT_POLICY.update_on_duplicate)
        .then_some(())
        .ok_or(DatabaseError::Policy)
}

impl<'a> ProjectedBatch<'a> {
    /// Bind one validated row as same-width values across typed arrays.
    fn append(
        &mut self,
        terminal_id: &str,
        record: &'a TideForecastWrite,
    ) -> Result<(), DatabaseError> {
        let fetched_at =
            sequelize_integer_seconds(record.fetched_at).ok_or(DatabaseError::Projection)?;
        let forecast_for =
            i32::try_from(record.forecast_for).map_err(|_| DatabaseError::Projection)?;
        // an admitted terminal write cannot relabel its own target row
        if terminal_id.is_empty()
            || record.terminal_id != terminal_id
            || record.station_id.is_empty()
            || record.datum.is_empty()
            || record.provider.is_empty()
            || record.timezone.is_empty()
            || [
                terminal_id,
                &record.station_id,
                &record.datum,
                &record.provider,
                &record.timezone,
            ]
            .iter()
            .any(|value| value.len() > 255)
            || record.water_level_m.is_some_and(|value| !value.is_finite())
        {
            return Err(DatabaseError::Projection);
        }
        self.datums.push(&record.datum);
        self.station_ids.push(&record.station_id);
        self.forecast_times.push(forecast_for);
        self.fetch_times.push(fetched_at);
        self.providers.push(&record.provider);
        self.timezones.push(&record.timezone);
        self.water_levels.push(record.water_level_m);
        Ok(())
    }
}

/// Exercise source deduplication, nullable values, conflict updates, and local refusal.
pub(super) async fn verify_disposable(database: &ReadinessDatabase) -> Result<(), DatabaseError> {
    database
        .require_fixture()
        .map_err(|_| DatabaseError::Unavailable)?;
    let store = Database::new(database);
    let initial = tide_forecast_writes(
        "7",
        1_800_000_100.4,
        vec![
            TideForecastRecord {
                datum: "MLLW".to_owned(),
                provider: "noaa-coops".to_owned(),
                station_id: "9447130".to_owned(),
                time: 1_800_000_000,
                timezone: "America/Los_Angeles".to_owned(),
                water_level_m: Some(1.25),
            },
            // the source Map keeps this later value without moving its key
            TideForecastRecord {
                datum: "MLLW".to_owned(),
                provider: "noaa-coops".to_owned(),
                station_id: "9447130".to_owned(),
                time: 1_800_000_000,
                timezone: "America/Los_Angeles".to_owned(),
                water_level_m: Some(1.5),
            },
            TideForecastRecord {
                datum: "MLLW".to_owned(),
                provider: "noaa-coops".to_owned(),
                station_id: "9447130".to_owned(),
                time: 1_800_003_600,
                timezone: "America/Los_Angeles".to_owned(),
                water_level_m: None,
            },
        ],
    );
    // require the source last-value dedupe before observing physical writes
    if initial.len() != 2
        || store
            .upsert("7", &initial, TIDE_FORECAST_UPSERT_POLICY)
            .await?
            != 2
    {
        store.close().await;
        return Err(DatabaseError::Projection);
    }
    let replacement = tide_forecast_writes(
        "7",
        1_800_000_200.75,
        vec![TideForecastRecord {
            datum: "MHHW".to_owned(),
            provider: "noaa-coops".to_owned(),
            station_id: "9444900".to_owned(),
            time: 1_800_000_000,
            timezone: "UTC".to_owned(),
            water_level_m: Some(2.5),
        }],
    );
    let result = store
        .upsert("7", &replacement, TIDE_FORECAST_UPSERT_POLICY)
        .await;
    store.close().await;
    (result? == 1)
        .then_some(())
        .ok_or(DatabaseError::Projection)
}
