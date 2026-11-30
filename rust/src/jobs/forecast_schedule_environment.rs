//! Build one held schedule's weather and tide projections from already-fetched rows.

use std::collections::{HashMap, HashSet};

use crate::{
    contract::{SlotTide, SlotWeather},
    jobs::{
        forecast_slot_context::{
            ForecastSlotTide, ForecastSlotWeather, ForecastTideConditions,
            ForecastWeatherConditions, get_high_temperature_c, get_slot_tide, get_slot_weather,
        },
        forecast_weather_capacity_adjustment::{
            ForecastWeatherAdjustmentIndex, HeldWeatherAdjustmentRule, HeldWeatherConditions,
            HeldWeatherForecastRow,
        },
    },
};

/// Borrow one row returned by an original per-terminal tide query.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldTideForecastRow<'a> {
    pub forecast_for_seconds: f64,
    pub station_id: &'a str,
    pub terminal_id: &'a str,
    pub water_level_m: Option<f64>,
}

/// Borrow exact query results after provider, database, and hour filtering settle.
pub struct HeldScheduleEnvironmentInput<'rows, 'text> {
    pub slot_hour_seconds: &'rows [f64],
    pub terminal_present: bool,
    pub tide_forecast_rows: &'rows [HeldTideForecastRow<'text>],
    pub tide_terminal_ids: &'rows [&'text str],
    pub weather_forecast_rows: &'rows [HeldWeatherForecastRow],
    pub weather_rule_rows: &'rows [HeldWeatherAdjustmentRule<'text>],
}

/// Own map projections while retaining borrowed station text.
pub struct HeldScheduleEnvironment<'a> {
    high_temperature_c: Option<f64>,
    tide_by_terminal_hour: HashMap<&'a str, HashMap<SameValueZeroKey, HeldTideForecastRow<'a>>>,
    weather: Option<ForecastWeatherAdjustmentIndex>,
}

/// Return the generated fields assigned before one slot's estimate is built.
#[derive(Clone, Debug, PartialEq)]
pub struct HeldSlotEnvironmentProjection {
    pub tide: Option<SlotTide>,
    pub weather: Option<SlotWeather>,
}

impl HeldScheduleEnvironment<'_> {
    /// Borrow the schedule-scoped index for every baseline and candidate.
    pub const fn weather_adjustment_index(&self) -> Option<&ForecastWeatherAdjustmentIndex> {
        self.weather.as_ref()
    }

    /// Return the schedule high computed once after map replacement.
    pub const fn high_temperature_c(&self) -> Option<f64> {
        self.high_temperature_c
    }

    /// Project one slot from its departure, arrival, and hourly map keys.
    pub fn project_slot(
        &self,
        departure_terminal_id: &str,
        arrival_terminal_id: &str,
        slot_hour_seconds: f64,
    ) -> HeldSlotEnvironmentProjection {
        let weather = self
            .weather
            .as_ref()
            .and_then(|index| index.weather(slot_hour_seconds))
            .map(weather_conditions);
        let weather =
            get_slot_weather(weather.as_ref(), self.high_temperature_c).map(generated_weather);
        let departure_tide = find_tide(
            &self.tide_by_terminal_hour,
            departure_terminal_id,
            slot_hour_seconds,
        );
        let arrival_tide = find_tide(
            &self.tide_by_terminal_hour,
            arrival_terminal_id,
            slot_hour_seconds,
        );
        let departure = departure_tide.map(tide_conditions);
        let arrival = arrival_tide.map(tide_conditions);
        let tide = get_slot_tide(departure.as_ref(), arrival.as_ref()).map(generated_tide);
        HeldSlotEnvironmentProjection { tide, weather }
    }
}

/// Build schedule maps with the original query guards and Map.set behavior.
pub fn build_held_schedule_environment<'text>(
    input: HeldScheduleEnvironmentInput<'_, 'text>,
) -> HeldScheduleEnvironment<'text> {
    let has_slots = !input.slot_hour_seconds.is_empty();
    // missing terminal stays null while a present terminal and no slots stays empty
    let weather = input.terminal_present.then(|| {
        // only a schedule with slots observes held query rows
        if has_slots {
            ForecastWeatherAdjustmentIndex::new(
                input.weather_forecast_rows,
                input.weather_rule_rows,
            )
        } else {
            ForecastWeatherAdjustmentIndex::new(&[], &[])
        }
    });
    let high_temperature_c = weather.as_ref().and_then(|index| {
        let rows: Vec<_> = index.forecasts().map(weather_conditions).collect();
        get_high_temperature_c(Some(&rows))
    });
    let mut tide_by_terminal_hour = HashMap::new();
    // empty schedules return null before each tide query
    if has_slots {
        let tide_terminal_ids = input
            .tide_terminal_ids
            .iter()
            .copied()
            .collect::<HashSet<_>>();
        // rows retain the original per-terminal query result ordering
        for row in input.tide_forecast_rows {
            // ignore rows outside the exact terminal contexts the caller queried
            if tide_terminal_ids.contains(row.terminal_id) {
                set_tide_map(&mut tide_by_terminal_hour, *row);
            }
        }
    }
    HeldScheduleEnvironment {
        high_temperature_c,
        tide_by_terminal_hour,
        weather,
    }
}

/// Canonicalize JavaScript SameValueZero numeric keys for hashing.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct SameValueZeroKey(u64);

impl SameValueZeroKey {
    /// Collapse both zeros and every NaN while retaining all other exact bits.
    fn new(value: f64) -> Self {
        // Map treats every NaN payload as the same key
        if value.is_nan() {
            return Self(f64::NAN.to_bits());
        }
        // Map treats positive and negative zero as the same key
        if value == 0.0 {
            return Self(0.0f64.to_bits());
        }
        Self(value.to_bits())
    }
}

/// Apply one per-terminal tide Map.set with exact numeric key equality.
fn set_tide_map<'a>(
    values: &mut HashMap<&'a str, HashMap<SameValueZeroKey, HeldTideForecastRow<'a>>>,
    row: HeldTideForecastRow<'a>,
) {
    // nested HashMap replacement matches each per-terminal Map.set
    values
        .entry(row.terminal_id)
        .or_default()
        .insert(SameValueZeroKey::new(row.forecast_for_seconds), row);
}

/// Look up one already-mapped tide row.
fn find_tide<'a>(
    values: &'a HashMap<&'a str, HashMap<SameValueZeroKey, HeldTideForecastRow<'a>>>,
    terminal_id: &str,
    hour: f64,
) -> Option<&'a HeldTideForecastRow<'a>> {
    values
        .get(terminal_id)
        .and_then(|context| context.get(&SameValueZeroKey::new(hour)))
}

/// Convert held weather into the accepted pure projection type.
const fn weather_conditions(value: HeldWeatherConditions) -> ForecastWeatherConditions {
    ForecastWeatherConditions {
        cloud_cover_percent: value.cloud_cover_percent,
        precipitation_mm: value.precipitation_mm,
        temperature_c: value.temperature_c,
        wind_gust_kmh: value.wind_gust_kmh,
        wind_speed_kmh: value.wind_speed_kmh,
    }
}

/// Borrow tide text and nullable level through the accepted pure type.
fn tide_conditions<'a>(value: &'a HeldTideForecastRow<'a>) -> ForecastTideConditions<'a> {
    ForecastTideConditions {
        station_id: value.station_id,
        water_level_m: value.water_level_m,
    }
}

/// Convert accepted weather output into the generated shared contract.
const fn generated_weather(value: ForecastSlotWeather) -> SlotWeather {
    SlotWeather {
        cloud_cover_percent: value.cloud_cover_percent,
        high_temperature_c: value.high_temperature_c,
        precipitation_mm: value.precipitation_mm,
        temperature_c: value.temperature_c,
        wind_gust_kmh: value.wind_gust_kmh,
        wind_speed_kmh: value.wind_speed_kmh,
    }
}

/// Convert accepted tide output while preserving optional and nullable fields.
fn generated_tide(value: ForecastSlotTide<'_>) -> SlotTide {
    SlotTide {
        arrival_station_id: value.arrival_station_id.map(str::to_owned),
        arrival_water_level_m: value.arrival_water_level_m,
        lowest_water_level_m: Some(value.lowest_water_level_m),
        station_id: value.station_id.to_owned(),
        water_level_m: value.water_level_m,
    }
}

#[cfg(test)]
#[path = "forecast_schedule_environment_tests.rs"]
mod tests;
