//! Bind normalized Open-Meteo weather forecasts to the installed Sequelize table shape.

use super::{
    forecast_sql_scalar::sequelize_integer_seconds,
    postgres::{Pool, ReadinessDatabase},
};
use ferry_application::jobs::weather_forecast_refresh::{
    WEATHER_FORECAST_UPSERT_POLICY, WeatherForecastRecord, WeatherForecastUpsertPolicy,
    WeatherForecastWrite, weather_forecast_writes,
};
use std::time::{Duration, SystemTime};
use tokio::time::{Instant, timeout_at};

const OPERATION_LIMIT: Duration = Duration::from_secs(3);
const UPSERT_SQL: &str = r#"INSERT INTO "WeatherForecasts" ("terminalId", "forecastFor", "fetchedAt", "latitude", "longitude", "temperatureC", "cloudCoverPercent", "windSpeedKmh", "windGustKmh", "precipitationMm", "provider", "timezone", "createdAt", "updatedAt")
SELECT $1, "forecastFor", "fetchedAt", "latitude", "longitude", "temperatureC", "cloudCoverPercent", "windSpeedKmh", "windGustKmh", "precipitationMm", "provider", "timezone", $13, $13
FROM UNNEST($2::integer[], $3::integer[], $4::double precision[], $5::double precision[], $6::double precision[], $7::double precision[], $8::double precision[], $9::double precision[], $10::double precision[], $11::text[], $12::text[])
AS batch("forecastFor", "fetchedAt", "latitude", "longitude", "temperatureC", "cloudCoverPercent", "windSpeedKmh", "windGustKmh", "precipitationMm", "provider", "timezone")
ON CONFLICT ("terminalId", "forecastFor", "provider") DO UPDATE SET "cloudCoverPercent"=EXCLUDED."cloudCoverPercent", "fetchedAt"=EXCLUDED."fetchedAt", "latitude"=EXCLUDED."latitude", "longitude"=EXCLUDED."longitude", "precipitationMm"=EXCLUDED."precipitationMm", "temperatureC"=EXCLUDED."temperatureC", "timezone"=EXCLUDED."timezone", "windGustKmh"=EXCLUDED."windGustKmh", "windSpeedKmh"=EXCLUDED."windSpeedKmh", "updatedAt"=EXCLUDED."updatedAt";"#;

/// Name storage failures without carrying SQL or provider values into diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DatabaseError {
    Policy,
    Projection,
    Unavailable,
}

/// Own the bounded physical sessions used by one weather-store adapter.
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
        records: &[WeatherForecastWrite],
        policy: WeatherForecastUpsertPolicy,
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
                        &batch.forecast_times,
                        &batch.fetch_times,
                        &batch.latitudes,
                        &batch.longitudes,
                        &batch.temperatures,
                        &batch.cloud_covers,
                        &batch.wind_speeds,
                        &batch.wind_gusts,
                        &batch.precipitations,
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
    cloud_covers: Vec<Option<f64>>,
    fetch_times: Vec<i32>,
    forecast_times: Vec<i32>,
    latitudes: Vec<f64>,
    longitudes: Vec<f64>,
    precipitations: Vec<Option<f64>>,
    providers: Vec<&'a str>,
    temperatures: Vec<Option<f64>>,
    timezones: Vec<Option<&'a str>>,
    wind_gusts: Vec<Option<f64>>,
    wind_speeds: Vec<Option<f64>>,
}

/// Require the exact source conflict and replacement fields before opening storage.
fn require_policy(policy: WeatherForecastUpsertPolicy) -> Result<(), DatabaseError> {
    (policy.conflict_fields == WEATHER_FORECAST_UPSERT_POLICY.conflict_fields
        && policy.update_on_duplicate == WEATHER_FORECAST_UPSERT_POLICY.update_on_duplicate)
        .then_some(())
        .ok_or(DatabaseError::Policy)
}

impl<'a> ProjectedBatch<'a> {
    /// Bind one validated row as same-width values across typed arrays.
    fn append(
        &mut self,
        terminal_id: &str,
        record: &'a WeatherForecastWrite,
    ) -> Result<(), DatabaseError> {
        let fetched_at =
            sequelize_integer_seconds(record.fetched_at).ok_or(DatabaseError::Projection)?;
        let forecast_for =
            i32::try_from(record.forecast_for).map_err(|_| DatabaseError::Projection)?;
        // an admitted terminal write cannot relabel its own target row
        if terminal_id.is_empty()
            || record.terminal_id != terminal_id
            || record.provider.is_empty()
            || terminal_id.len() > 255
            || record.provider.len() > 255
            || record
                .timezone
                .as_ref()
                .is_some_and(|value| value.len() > 255)
            || !record.latitude.is_finite()
            || !record.longitude.is_finite()
            || record.temperature_c.is_some_and(|value| !value.is_finite())
            || record
                .cloud_cover_percent
                .is_some_and(|value| !value.is_finite())
            || record
                .wind_speed_kmh
                .is_some_and(|value| !value.is_finite())
            || record.wind_gust_kmh.is_some_and(|value| !value.is_finite())
            || record
                .precipitation_mm
                .is_some_and(|value| !value.is_finite())
        {
            return Err(DatabaseError::Projection);
        }
        self.cloud_covers.push(record.cloud_cover_percent);
        self.fetch_times.push(fetched_at);
        self.forecast_times.push(forecast_for);
        self.latitudes.push(record.latitude);
        self.longitudes.push(record.longitude);
        self.precipitations.push(record.precipitation_mm);
        self.providers.push(&record.provider);
        self.temperatures.push(record.temperature_c);
        self.timezones.push(record.timezone.as_deref());
        self.wind_gusts.push(record.wind_gust_kmh);
        self.wind_speeds.push(record.wind_speed_kmh);
        Ok(())
    }
}

/// Exercise source deduplication, nullable values, conflict updates, and local refusal.
pub(super) async fn verify_disposable(database: &ReadinessDatabase) -> Result<(), DatabaseError> {
    database
        .verify_fixture()
        .await
        .map_err(|_| DatabaseError::Unavailable)?;
    let store = Database::new(database);
    let initial = weather_forecast_writes(
        "7",
        1_800_000_100.5,
        vec![
            WeatherForecastRecord {
                cloud_cover_percent: Some(10.0),
                latitude: 47.6,
                longitude: -122.3,
                precipitation_mm: Some(0.1),
                provider: "open-meteo".to_owned(),
                temperature_c: Some(8.0),
                time: 1_800_000_000,
                timezone: Some("UTC".to_owned()),
                wind_gust_kmh: Some(20.0),
                wind_speed_kmh: Some(10.0),
            },
            // the source Map keeps this later value without moving its key
            WeatherForecastRecord {
                cloud_cover_percent: Some(20.0),
                latitude: 47.61,
                longitude: -122.31,
                precipitation_mm: Some(0.2),
                provider: "open-meteo".to_owned(),
                temperature_c: Some(9.0),
                time: 1_800_000_000,
                timezone: Some("America/Los_Angeles".to_owned()),
                wind_gust_kmh: Some(21.0),
                wind_speed_kmh: Some(11.0),
            },
            WeatherForecastRecord {
                cloud_cover_percent: None,
                latitude: 47.6,
                longitude: -122.3,
                precipitation_mm: None,
                provider: "open-meteo".to_owned(),
                temperature_c: None,
                time: 1_800_003_600,
                timezone: None,
                wind_gust_kmh: None,
                wind_speed_kmh: None,
            },
        ],
    );
    // require the source last-value dedupe before observing physical writes
    if initial.len() != 2
        || store
            .upsert("7", &initial, WEATHER_FORECAST_UPSERT_POLICY)
            .await?
            != 2
    {
        store.close().await;
        return Err(DatabaseError::Projection);
    }
    let replacement = weather_forecast_writes(
        "7",
        1_800_000_200.0,
        vec![WeatherForecastRecord {
            cloud_cover_percent: Some(99.0),
            latitude: 48.0,
            longitude: -123.0,
            precipitation_mm: None,
            provider: "open-meteo".to_owned(),
            temperature_c: None,
            time: 1_800_000_000,
            timezone: None,
            wind_gust_kmh: None,
            wind_speed_kmh: Some(22.0),
        }],
    );
    let result = store
        .upsert("7", &replacement, WEATHER_FORECAST_UPSERT_POLICY)
        .await;
    store.close().await;
    (result? == 1)
        .then_some(())
        .ok_or(DatabaseError::Projection)
}
