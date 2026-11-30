//! preserve the direct weather-calibration command and its diagnostic helpers over held effects

use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    future::Future,
};

use super::{
    forecast_historical_numeric_pipeline::js_round,
    forecast_local_calendar::{
        ForecastCalendarEvidenceError, ForecastLocalCalendarAuthority, ForecastServerLocalZone,
    },
    forecast_weather_capacity_adjustment::{
        GLOBAL_MAX_WEATHER_ADJUSTMENT_SPACES, HeldWeatherConditions, MIN_ADJUSTMENT_SAMPLE_SIZE,
        weather_buckets,
    },
};

pub const MIN_WEATHER_EFFECT_SPACES: f64 = 3.0;

/// retain the canonical single-statement database calculation and upsert
pub const WEATHER_ADJUSTMENT_CALCULATION_SQL: &str = r#"
      WITH route_baselines AS (
        SELECT
          "departureId",
          "arrivalId",
          ROUND(AVG(COALESCE("driveUpCapacity", 0))) AS "baselineDriveUpCapacity",
          ROUND(AVG(COALESCE("reservableCapacity", 0))) AS "baselineReservableCapacity"
        FROM "Crossings"
        WHERE "isCancelled" = false
        GROUP BY "departureId", "arrivalId"
      ), samples AS (
        SELECT
          c."departureId",
          c."arrivalId",
          COALESCE(c."driveUpCapacity", 0) - b."baselineDriveUpCapacity" AS "driveUpResidual",
          COALESCE(c."reservableCapacity", 0) - b."baselineReservableCapacity" AS "reservableResidual",
          o."cloudCoverPercent",
          o."precipitationMm",
          o."temperatureC",
          o."windGustKmh",
          o."windSpeedKmh"
        FROM "Crossings" c
        INNER JOIN route_baselines b
          ON b."departureId" = c."departureId"
          AND b."arrivalId" = c."arrivalId"
        INNER JOIN "WeatherObservations" o
          ON o."terminalId" = c."departureId"::text
          AND o."observedAt" = (FLOOR(c."departureTime" / 3600.0) * 3600)::integer
        WHERE c."isCancelled" = false
      ), bucketed AS (
        SELECT
          samples."departureId",
          samples."arrivalId",
          buckets."weatherBucket",
          capacity."capacityType",
          capacity."residual"
        FROM samples
        CROSS JOIN LATERAL (
          VALUES
            (CASE
              WHEN samples."precipitationMm" IS NULL THEN 'precipitation:unknown'
              WHEN samples."precipitationMm" <= 0 THEN 'precipitation:none'
              WHEN samples."precipitationMm" < 2.5 THEN 'precipitation:light'
              ELSE 'precipitation:moderate-heavy'
            END),
            (CASE
              WHEN samples."windSpeedKmh" IS NULL THEN 'wind:unknown'
              WHEN samples."windSpeedKmh" < 15 THEN 'wind:calm'
              WHEN samples."windSpeedKmh" < 35 THEN 'wind:breezy'
              ELSE 'wind:windy'
            END),
            (CASE
              WHEN samples."windGustKmh" IS NULL THEN 'gust:unknown'
              WHEN samples."windGustKmh" < 25 THEN 'gust:calm'
              WHEN samples."windGustKmh" < 50 THEN 'gust:breezy'
              ELSE 'gust:windy'
            END),
            (CASE
              WHEN samples."cloudCoverPercent" IS NULL THEN 'cloud:unknown'
              WHEN samples."cloudCoverPercent" < 25 THEN 'cloud:clear'
              WHEN samples."cloudCoverPercent" < 75 THEN 'cloud:mixed'
              ELSE 'cloud:overcast'
            END),
            (CASE
              WHEN samples."temperatureC" IS NULL THEN 'temperature:unknown'
              WHEN samples."temperatureC" < 8 THEN 'temperature:cold'
              WHEN samples."temperatureC" < 22 THEN 'temperature:mild'
              ELSE 'temperature:warm'
            END)
        ) AS buckets("weatherBucket")
        CROSS JOIN LATERAL (
          VALUES
            ('driveUp', samples."driveUpResidual"),
            ('reservable', samples."reservableResidual")
        ) AS capacity("capacityType", "residual")
      ), aggregated AS (
        SELECT
          "departureId",
          "arrivalId",
          "weatherBucket",
          "capacityType",
          ROUND(AVG("residual")) AS "adjustmentSpaces",
          ROUND(AVG(ABS("residual"))::numeric, 2)::float AS "effectSize",
          COUNT(*)::integer AS "sampleSize"
        FROM bucketed
        GROUP BY "departureId", "arrivalId", "weatherBucket", "capacityType"
      ), calculated AS (
        SELECT
          "departureId",
          "arrivalId",
          "weatherBucket",
          "capacityType",
          "adjustmentSpaces",
          "effectSize",
          "sampleSize",
          LEAST(
            GREATEST(ABS("adjustmentSpaces"), $1::integer),
            $2::integer
          ) AS "maxAdjustmentSpaces",
          "sampleSize" >= $3::integer
            AND ABS("adjustmentSpaces") >= $1::integer AS "isEnabled"
        FROM aggregated
      ), inserted AS (
        INSERT INTO "WeatherCapacityAdjustments" (
          "departureId",
          "arrivalId",
          "weatherBucket",
          "capacityType",
          "adjustmentSpaces",
          "sampleSize",
          "effectSize",
          "maxAdjustmentSpaces",
          "isEnabled",
          "calculatedAt",
          "createdAt",
          "updatedAt"
        )
        SELECT
          "departureId",
          "arrivalId",
          "weatherBucket",
          "capacityType",
          "adjustmentSpaces",
          "sampleSize",
          "effectSize",
          "maxAdjustmentSpaces",
          "isEnabled",
          EXTRACT(EPOCH FROM NOW())::integer,
          NOW(),
          NOW()
        FROM calculated
        ON CONFLICT ("departureId", "arrivalId", "weatherBucket", "capacityType")
        DO UPDATE SET
          "adjustmentSpaces" = EXCLUDED."adjustmentSpaces",
          "sampleSize" = EXCLUDED."sampleSize",
          "effectSize" = EXCLUDED."effectSize",
          "maxAdjustmentSpaces" = EXCLUDED."maxAdjustmentSpaces",
          "isEnabled" = EXCLUDED."isEnabled",
          "calculatedAt" = EXCLUDED."calculatedAt",
          "updatedAt" = EXCLUDED."updatedAt"
        RETURNING 1
      )
      SELECT COUNT(*)::integer AS "rowsWritten" FROM inserted;
"#;

/// bind only the three fixed source thresholds as PostgreSQL int4 parameters
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WeatherAdjustmentCalculationQuery {
    pub sql: &'static str,
    pub int4_binds: [i32; 3],
}

/// return the actual source statement rather than emulating SQL rounding in Rust
pub const fn weather_adjustment_calculation_query() -> WeatherAdjustmentCalculationQuery {
    WeatherAdjustmentCalculationQuery {
        sql: WEATHER_ADJUSTMENT_CALCULATION_SQL,
        int4_binds: [
            MIN_WEATHER_EFFECT_SPACES as i32,
            GLOBAL_MAX_WEATHER_ADJUSTMENT_SPACES as i32,
            MIN_ADJUSTMENT_SAMPLE_SIZE as i32,
        ],
    }
}

/// hold the one returned SELECT row from the source SQL insert count
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WeatherAdjustmentCountRow {
    pub rows_written: Option<i32>,
}

/// preserve the two original summary fields
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WeatherAdjustmentCalculationReport {
    pub rows_calculated: i32,
    pub rows_written: i32,
}

/// supply source direct command effects without selecting a real database or console
pub trait WeatherAdjustmentCalculationEffects {
    type Error;

    /// await the source database startup promise before the direct query
    fn database_ready(&mut self) -> impl Future<Output = Result<(), Self::Error>>;

    /// run the exact source CTE and observe its first count row
    fn calculate_and_persist(
        &mut self,
        query: WeatherAdjustmentCalculationQuery,
    ) -> impl Future<Output = Result<Option<WeatherAdjustmentCountRow>, Self::Error>>;

    /// preserve the source calculation info message before the command summary
    fn info(&mut self, message: &str) -> Result<(), Self::Error>;

    /// emit the pretty JSON command report and its console newline
    fn emit_report(&mut self, bytes: &[u8]) -> Result<(), Self::Error>;
}

/// distinguish readiness, raw statement and output failures
#[derive(Debug, PartialEq)]
pub enum WeatherAdjustmentCalculationError<E> {
    DatabaseReady(E),
    Query(E),
    Log(E),
    Output(E),
}

/// execute the direct calculation through the held statements in original order
pub async fn run_weather_adjustment_calculation<E: WeatherAdjustmentCalculationEffects>(
    effects: &mut E,
) -> Result<WeatherAdjustmentCalculationReport, WeatherAdjustmentCalculationError<E::Error>> {
    effects
        .database_ready()
        .await
        .map_err(WeatherAdjustmentCalculationError::DatabaseReady)?;
    let result = effects
        .calculate_and_persist(weather_adjustment_calculation_query())
        .await
        .map_err(WeatherAdjustmentCalculationError::Query)?;
    // the source's optional first row and nullable count both map to zero
    let rows_written = result.and_then(|row| row.rows_written).unwrap_or(0);
    effects
        .info(&format!(
            "Calculated {rows_written} weather capacity adjustment rows"
        ))
        .map_err(WeatherAdjustmentCalculationError::Log)?;
    let report = WeatherAdjustmentCalculationReport {
        rows_calculated: rows_written,
        rows_written,
    };
    let output = format!(
        "{{\n  \"rowsCalculated\": {rows_written},\n  \"rowsWritten\": {rows_written}\n}}\n"
    );
    effects
        .emit_report(output.as_bytes())
        .map_err(WeatherAdjustmentCalculationError::Output)?;
    Ok(report)
}

/// retain one historical sample from the original diagnostic helper
#[derive(Clone, Debug, PartialEq)]
pub struct HistoricalWeatherSample {
    pub arrival_id: String,
    pub baseline_drive_up_capacity: f64,
    pub baseline_reservable_capacity: f64,
    pub departure_id: String,
    pub drive_up_capacity: f64,
    pub reservable_capacity: f64,
    pub weather: HeldWeatherConditions,
}

/// preserve the source row fields for the legacy diagnostic bulk-create helper
#[derive(Clone, Debug, PartialEq)]
pub struct CalculatedWeatherAdjustment {
    pub departure_id: String,
    pub arrival_id: String,
    pub weather_bucket: String,
    pub capacity_type: String,
    pub adjustment_spaces: f64,
    pub effect_size: f64,
    pub is_enabled: bool,
    pub max_adjustment_spaces: f64,
    pub sample_size: usize,
}

/// accumulate each residual once in source order without retaining its full array
#[derive(Default)]
struct WeatherResiduals {
    sum: f64,
    abs_sum: f64,
    count: usize,
}

impl WeatherResiduals {
    /// preserve the exact order of both source reductions
    fn add(&mut self, value: f64) {
        self.sum += value;
        self.abs_sum += value.abs();
        self.count += 1;
    }
}

/// calculate the original TS diagnostic rows using stable first-key insertion order
pub fn calculate_weather_adjustment_rows(
    samples: &[HistoricalWeatherSample],
) -> Vec<CalculatedWeatherAdjustment> {
    let mut positions = HashMap::<String, usize>::new();
    let mut groups = Vec::<(String, WeatherResiduals)>::new();
    // add the same drive-up then reservable residual for each of the five source buckets
    for sample in samples {
        for bucket in weather_buckets(sample.weather) {
            for (capacity_type, residual) in [
                (
                    "driveUp",
                    sample.drive_up_capacity - sample.baseline_drive_up_capacity,
                ),
                (
                    "reservable",
                    sample.reservable_capacity - sample.baseline_reservable_capacity,
                ),
            ] {
                let key = format!(
                    "{}::{}::{bucket}::{capacity_type}",
                    sample.departure_id, sample.arrival_id
                );
                let position = match positions.entry(key) {
                    Entry::Occupied(entry) => *entry.get(),
                    Entry::Vacant(entry) => {
                        let index = groups.len();
                        groups.push((entry.key().clone(), WeatherResiduals::default()));
                        entry.insert(index);
                        index
                    }
                };
                groups[position].1.add(residual);
            }
        }
    }
    groups
        .into_iter()
        .map(|(key, residuals)| {
            let mut parts = key.split("::");
            // the constructed key always contains at least four components, as in the source split
            let departure_id = parts.next().expect("constructed departure").to_owned();
            let arrival_id = parts.next().expect("constructed arrival").to_owned();
            let weather_bucket = parts.next().expect("constructed bucket").to_owned();
            let capacity_type = parts.next().expect("constructed capacity").to_owned();
            let adjustment_spaces = js_round(residuals.sum / residuals.count as f64, 0);
            let effect_size = js_round(residuals.abs_sum / residuals.count as f64, 2);
            // JavaScript Math.max/min propagate a nonfinite NaN rather than choosing the cap
            let max_adjustment_spaces = adjustment_spaces.abs().clamp(
                MIN_WEATHER_EFFECT_SPACES,
                GLOBAL_MAX_WEATHER_ADJUSTMENT_SPACES,
            );
            CalculatedWeatherAdjustment {
                departure_id,
                arrival_id,
                weather_bucket,
                capacity_type,
                adjustment_spaces,
                effect_size,
                is_enabled: residuals.count as f64 >= MIN_ADJUSTMENT_SAMPLE_SIZE
                    && adjustment_spaces.abs() >= MIN_WEATHER_EFFECT_SPACES,
                max_adjustment_spaces,
                sample_size: residuals.count,
            }
        })
        .collect()
}

/// retain only the exact confirmed crossing attributes selected by the diagnostic helper
#[derive(Clone, Debug, PartialEq)]
pub struct HistoricalWeatherCrossing {
    pub arrival_id: String,
    pub departure_id: String,
    pub departure_time: f64,
    pub drive_up_capacity: f64,
    pub reservable_capacity: Option<f64>,
}

/// retain the exact historical observation attributes, including nullable fields
#[derive(Clone, Debug, PartialEq)]
pub struct HistoricalWeatherObservation {
    pub terminal_id: String,
    pub observed_at: f64,
    pub weather: HeldWeatherConditions,
}

pub const HISTORICAL_WEATHER_CROSSING_ATTRIBUTES: [&str; 5] = [
    "arrivalId",
    "departureId",
    "departureTime",
    "driveUpCapacity",
    "reservableCapacity",
];
pub const HISTORICAL_WEATHER_OBSERVATION_ATTRIBUTES: [&str; 7] = [
    "cloudCoverPercent",
    "observedAt",
    "precipitationMm",
    "temperatureC",
    "terminalId",
    "windGustKmh",
    "windSpeedKmh",
];

/// keep the source exact observation query with first-occurrence IN list order
#[derive(Clone, Debug, PartialEq)]
pub struct HistoricalWeatherObservationRead {
    pub attributes: [&'static str; 7],
    pub terminal_ids: Vec<String>,
    pub observed_hours: Vec<f64>,
    pub raw: bool,
}

/// keep the independent source query and bulk write paths outside the pure calculation
pub trait HistoricalWeatherAdjustmentEffects {
    type Error;

    /// load all noncancelled crossings with the exact canonical attributes
    fn read_crossings(
        &mut self,
        attributes: [&'static str; 5],
        raw: bool,
        is_cancelled: bool,
    ) -> impl Future<Output = Result<Vec<HistoricalWeatherCrossing>, Self::Error>>;

    /// load historical observations using both original IN predicates
    fn read_observations(
        &mut self,
        request: &HistoricalWeatherObservationRead,
    ) -> impl Future<Output = Result<Vec<HistoricalWeatherObservation>, Self::Error>>;

    /// apply the source rows through the exact compound conflict/update metadata
    fn persist_rows(
        &mut self,
        rows: &[CalculatedWeatherAdjustment],
        calculated_at: f64,
        conflict: [&'static str; 4],
        update: [&'static str; 7],
    ) -> impl Future<Output = Result<(), Self::Error>>;
}

/// separate unsupported calendar evidence from the two independent database reads
#[derive(Debug, PartialEq)]
pub enum HistoricalWeatherSampleError<E> {
    Crossings(E),
    Calendar(ForecastCalendarEvidenceError),
    InvalidDepartureTime { index: usize },
    Number(js_number_text::Error),
    Observations(E),
}

/// retain each source route's two ordered capacity reductions
#[derive(Default)]
struct WeatherRouteBaseline {
    drive_up: f64,
    reservable: f64,
    count: usize,
}

/// encode the source join key using canonical Number-to-string behavior
fn observation_key(terminal_id: &str, observed_at: f64) -> Result<String, js_number_text::Error> {
    Ok(format!(
        "{terminal_id}::{}",
        js_number_text::number_to_string(observed_at)?.as_str()
    ))
}

/// build actual sample rows from exact held database reads and reviewed Pacific hour projection
pub async fn load_historical_weather_samples<E: HistoricalWeatherAdjustmentEffects>(
    effects: &mut E,
) -> Result<Vec<HistoricalWeatherSample>, HistoricalWeatherSampleError<E::Error>> {
    let crossings = effects
        .read_crossings(HISTORICAL_WEATHER_CROSSING_ATTRIBUTES, true, false)
        .await
        .map_err(HistoricalWeatherSampleError::Crossings)?;
    let mut baselines = HashMap::<String, WeatherRouteBaseline>::new();
    let calendar =
        ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif);
    let mut crossing_hours = Vec::with_capacity(crossings.len());
    let mut terminal_ids = Vec::new();
    let mut observed_hours = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut seen_hours = HashSet::new();
    // aggregate capacity and collect exact first-seen query keys in crossing order
    for (index, crossing) in crossings.iter().enumerate() {
        let key = format!("{}::{}", crossing.departure_id, crossing.arrival_id);
        let baseline = baselines.entry(key).or_default();
        baseline.drive_up += crossing.drive_up_capacity;
        baseline.reservable += crossing.reservable_capacity.unwrap_or(0.0);
        baseline.count += 1;
        let clock = calendar
            .project_held_slot_clock(crossing.departure_time)
            .map_err(HistoricalWeatherSampleError::Calendar)?
            .ok_or(HistoricalWeatherSampleError::InvalidDepartureTime { index })?;
        let hour = clock.hour_seconds;
        crossing_hours.push(hour);
        // source Set retains the first occurrence of each terminal and hour
        if seen_ids.insert(crossing.departure_id.as_str()) {
            terminal_ids.push(crossing.departure_id.clone());
        }
        if seen_hours.insert(if hour == 0.0 { 0 } else { hour.to_bits() }) {
            observed_hours.push(hour);
        }
    }
    // do not start the observation read for an empty source crossing result
    if terminal_ids.is_empty() || observed_hours.is_empty() {
        return Ok(Vec::new());
    }
    // finalize the source route means once before applying observation rows
    for baseline in baselines.values_mut() {
        baseline.drive_up = js_round(baseline.drive_up / baseline.count as f64, 0);
        baseline.reservable = js_round(baseline.reservable / baseline.count as f64, 0);
    }
    let observations = effects
        .read_observations(&HistoricalWeatherObservationRead {
            attributes: HISTORICAL_WEATHER_OBSERVATION_ATTRIBUTES,
            terminal_ids,
            observed_hours,
            raw: true,
        })
        .await
        .map_err(HistoricalWeatherSampleError::Observations)?;
    let mut by_key = HashMap::new();
    // the last source observation for a duplicate terminal/hour wins
    for observation in observations {
        let key = observation_key(&observation.terminal_id, observation.observed_at)
            .map_err(HistoricalWeatherSampleError::Number)?;
        by_key.insert(key, observation.weather);
    }
    drop(seen_ids);
    let mut samples = Vec::new();
    // preserve source crossing order and omit only rows without an observed weather hour
    for (crossing, hour) in crossings.into_iter().zip(crossing_hours) {
        let key = observation_key(&crossing.departure_id, hour)
            .map_err(HistoricalWeatherSampleError::Number)?;
        // the source omits a crossing without a matched weather observation
        let Some(weather) = by_key.get(&key) else {
            continue;
        };
        let route_key = format!("{}::{}", crossing.departure_id, crossing.arrival_id);
        // retain the source baseline-presence guard before constructing a sample
        let Some(baseline) = baselines.get(&route_key) else {
            continue;
        };
        samples.push(HistoricalWeatherSample {
            arrival_id: crossing.arrival_id,
            departure_id: crossing.departure_id,
            baseline_drive_up_capacity: baseline.drive_up,
            baseline_reservable_capacity: baseline.reservable,
            drive_up_capacity: crossing.drive_up_capacity,
            reservable_capacity: crossing.reservable_capacity.unwrap_or(0.0),
            weather: *weather,
        });
    }
    Ok(samples)
}

/// execute the original diagnostic bulk upsert without starting an empty write
pub async fn persist_weather_adjustment_rows<E: HistoricalWeatherAdjustmentEffects>(
    rows: &[CalculatedWeatherAdjustment],
    calculated_at: f64,
    effects: &mut E,
) -> Result<usize, E::Error> {
    // the source's empty-row guard performs no persistence
    if rows.is_empty() {
        return Ok(0);
    }
    effects
        .persist_rows(
            rows,
            calculated_at,
            ["departureId", "arrivalId", "weatherBucket", "capacityType"],
            [
                "adjustmentSpaces",
                "calculatedAt",
                "effectSize",
                "isEnabled",
                "maxAdjustmentSpaces",
                "sampleSize",
                "updatedAt",
            ],
        )
        .await?;
    Ok(rows.len())
}

#[cfg(test)]
#[path = "weather_adjustment_calculation_tests.rs"]
mod tests;
