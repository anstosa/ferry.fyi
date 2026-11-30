//! apply held weather rules without loading forecasts, terminals, or adjustments

use std::collections::{HashMap, hash_map::Entry};

use super::forecast_capacity_blend::{ForecastCapacityPair, round_forecast_capacity};

pub const GLOBAL_MAX_WEATHER_ADJUSTMENT_SPACES: f64 = 75.0;
pub const MIN_ADJUSTMENT_SAMPLE_SIZE: f64 = 8.0;

/// retain one already-returned adjustment row
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldWeatherAdjustmentRule<'a> {
    pub adjustment_spaces: f64,
    pub capacity_type: &'a str,
    pub is_enabled: bool,
    pub max_adjustment_spaces: f64,
    pub sample_size: f64,
    pub weather_bucket: &'a str,
}

/// retain nullable weather observations
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldWeatherConditions {
    pub cloud_cover_percent: Option<f64>,
    pub precipitation_mm: Option<f64>,
    pub temperature_c: Option<f64>,
    pub wind_gust_kmh: Option<f64>,
    pub wind_speed_kmh: Option<f64>,
}

/// retain one already-returned forecast row
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldWeatherForecastRow {
    pub forecast_for_seconds: f64,
    pub weather: HeldWeatherConditions,
}

/// Preserve JavaScript numeric Map key equality.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct WeatherHourKey(u64);

impl WeatherHourKey {
    /// Normalize every NaN and use the same key for either zero.
    fn new(hour: f64) -> Self {
        // JavaScript Map treats different NaN payloads as one key
        if hour.is_nan() {
            return Self(f64::NAN.to_bits());
        }
        // JavaScript Map treats negative and positive zero as one key
        if hour == 0.0 {
            return Self(0);
        }
        Self(hour.to_bits())
    }
}

/// Keep adjusted totals distinct from a weather hour with no matching rules.
#[derive(Clone, Copy, Debug)]
struct WeatherAdjustmentTotals {
    drive_up: f64,
    reservable: f64,
}

/// Retain the winning original weather value and its schedule-scoped arithmetic.
#[derive(Clone, Copy, Debug)]
struct WeatherHour {
    weather: HeldWeatherConditions,
    totals: Option<WeatherAdjustmentTotals>,
}

/// Index each selected hour once and pre-fold rules without changing binary64 order.
#[derive(Debug)]
pub struct ForecastWeatherAdjustmentIndex {
    hour_indices: HashMap<WeatherHourKey, usize>,
    ordered_hours: Vec<WeatherHour>,
}

impl ForecastWeatherAdjustmentIndex {
    /// Build from already-held query results with Map.set replacement semantics.
    pub fn new(
        forecasts: &[HeldWeatherForecastRow],
        rules: &[HeldWeatherAdjustmentRule<'_>],
    ) -> Self {
        let mut hour_indices = HashMap::with_capacity(forecasts.len());
        let mut ordered_hours: Vec<WeatherHour> = Vec::with_capacity(forecasts.len());
        // deduplicate first so replaced rows cannot influence the hour or schedule high
        for row in forecasts {
            let hour = WeatherHour {
                weather: row.weather,
                totals: None,
            };
            match hour_indices.entry(WeatherHourKey::new(row.forecast_for_seconds)) {
                Entry::Occupied(entry) => ordered_hours[*entry.get()] = hour,
                Entry::Vacant(entry) => {
                    entry.insert(ordered_hours.len());
                    ordered_hours.push(hour);
                }
            }
        }
        // disabled or unmatched rules are distinguished by the presence of rows
        if !ordered_hours.is_empty() && !rules.is_empty() {
            let mut by_bucket: HashMap<&str, Vec<RuleContribution>> = HashMap::new();
            // preserve original query order within every bucket
            for rule in rules {
                by_bucket
                    .entry(rule.weather_bucket)
                    .or_default()
                    .push(RuleContribution {
                        drive_up: rule.capacity_type == "driveUp",
                        spaces: rule_adjustment(*rule),
                    });
            }
            // fold shared rule totals once per winning hour, not once per slot or mode
            for hour in &mut ordered_hours {
                hour.totals = fold_weather_rules(hour.weather, &by_bucket);
            }
        }
        Self {
            hour_indices,
            ordered_hours,
        }
    }

    /// Borrow winning weather values in stable first-key insertion order.
    pub fn forecasts(&self) -> impl ExactSizeIterator<Item = HeldWeatherConditions> + '_ {
        self.ordered_hours.iter().map(|hour| hour.weather)
    }

    /// Retrieve the actual weather observation through one indexed lookup.
    pub fn weather(&self, hour: f64) -> Option<HeldWeatherConditions> {
        self.hour(hour).map(|row| row.weather)
    }

    /// Borrow one winning hour with its already-folded capacity totals.
    fn hour(&self, hour: f64) -> Option<&WeatherHour> {
        self.hour_indices
            .get(&WeatherHourKey::new(hour))
            .map(|&index| &self.ordered_hours[index])
    }
}

/// Retain one already-capped adjustment without lending storage to the schedule index.
struct RuleContribution {
    drive_up: bool,
    spaces: f64,
}

/// Sum each bucket and row sequentially before applying the source-wide cap.
fn fold_weather_rules(
    weather: HeldWeatherConditions,
    by_bucket: &HashMap<&str, Vec<RuleContribution>>,
) -> Option<WeatherAdjustmentTotals> {
    let mut drive_up = 0.0;
    let mut reservable = 0.0;
    let mut matched_rule = false;
    // do not regroup sums by bucket because binary64 addition is not associative
    for bucket in weather_buckets(weather) {
        // absent buckets are distinct from an observed disabled rule
        if let Some(rules) = by_bucket.get(bucket) {
            matched_rule = true;
            // add each held contribution in its original per-bucket order
            for rule in rules {
                // only the exact drive-up discriminator uses the drive-up sum
                if rule.drive_up {
                    drive_up += rule.spaces;
                } else {
                    reservable += rule.spaces;
                }
            }
        }
    }
    matched_rule.then(|| WeatherAdjustmentTotals {
        drive_up: constrain(
            drive_up,
            -GLOBAL_MAX_WEATHER_ADJUSTMENT_SPACES,
            GLOBAL_MAX_WEATHER_ADJUSTMENT_SPACES,
        ),
        reservable: constrain(
            reservable,
            -GLOBAL_MAX_WEATHER_ADJUSTMENT_SPACES,
            GLOBAL_MAX_WEATHER_ADJUSTMENT_SPACES,
        ),
    })
}

/// carry one pure weather lookup attempt
#[derive(Clone, Copy, Debug)]
pub struct ForecastWeatherAdjustmentInput<'a> {
    pub capacity: &'a ForecastCapacityPair,
    pub context: Option<&'a ForecastWeatherAdjustmentIndex>,
    pub live_capacity: &'a ForecastCapacityPair,
    pub slot_hour_seconds: f64,
    pub terminal_present: bool,
}

/// preserve original pair custody across every missing-input guard
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ForecastWeatherAdjustment<'a> {
    Original(&'a ForecastCapacityPair),
    Adjusted(ForecastCapacityPair),
}

impl ForecastWeatherAdjustment<'_> {
    /// borrow either retained or adjusted capacity
    pub const fn pair(&self) -> &ForecastCapacityPair {
        match self {
            Self::Original(pair) => pair,
            Self::Adjusted(pair) => pair,
        }
    }
}

/// classify precipitation using the five-source bucket policy
pub fn precipitation_bucket(value: Option<f64>) -> &'static str {
    // missing precipitation has its own rule key
    let Some(value) = value else {
        return "precipitation:unknown";
    };
    // nonpositive precipitation is dry
    if value <= 0.0 {
        return "precipitation:none";
    }
    // the strict upper boundary retains light rain
    if value < 2.5 {
        return "precipitation:light";
    }
    "precipitation:moderate-heavy"
}

/// classify sustained wind
pub fn wind_bucket(value: Option<f64>) -> &'static str {
    // missing wind has its own rule key
    let Some(value) = value else {
        return "wind:unknown";
    };
    // the calm boundary is strict
    if value < 15.0 {
        return "wind:calm";
    }
    // the breezy boundary is strict
    if value < 35.0 {
        return "wind:breezy";
    }
    "wind:windy"
}

/// classify wind gusts
pub fn gust_bucket(value: Option<f64>) -> &'static str {
    // missing gusts have their own rule key
    let Some(value) = value else {
        return "gust:unknown";
    };
    // the calm gust boundary is strict
    if value < 25.0 {
        return "gust:calm";
    }
    // the breezy gust boundary is strict
    if value < 50.0 {
        return "gust:breezy";
    }
    "gust:windy"
}

/// classify cloud cover
pub fn cloud_bucket(value: Option<f64>) -> &'static str {
    // missing cloud cover has its own rule key
    let Some(value) = value else {
        return "cloud:unknown";
    };
    // the clear boundary is strict
    if value < 25.0 {
        return "cloud:clear";
    }
    // the mixed boundary is strict
    if value < 75.0 {
        return "cloud:mixed";
    }
    "cloud:overcast"
}

/// classify temperature
pub fn temperature_bucket(value: Option<f64>) -> &'static str {
    // missing temperature has its own rule key
    let Some(value) = value else {
        return "temperature:unknown";
    };
    // the cold boundary is strict
    if value < 8.0 {
        return "temperature:cold";
    }
    // the mild boundary is strict
    if value < 22.0 {
        return "temperature:mild";
    }
    "temperature:warm"
}

/// return the exact fixed bucket order
pub fn weather_buckets(weather: HeldWeatherConditions) -> [&'static str; 5] {
    [
        precipitation_bucket(weather.precipitation_mm),
        wind_bucket(weather.wind_speed_kmh),
        gust_bucket(weather.wind_gust_kmh),
        cloud_bucket(weather.cloud_cover_percent),
        temperature_bucket(weather.temperature_c),
    ]
}

/// apply held weather context or retain the original pair
pub fn adjust_forecast_capacity_for_weather(
    input: ForecastWeatherAdjustmentInput<'_>,
) -> ForecastWeatherAdjustment<'_> {
    // terminal absence returns the original pair before context inspection
    if !input.terminal_present {
        return ForecastWeatherAdjustment::Original(input.capacity);
    }
    // absent held context returns the original pair
    let Some(context) = input.context else {
        return ForecastWeatherAdjustment::Original(input.capacity);
    };
    // no hour or selected rules retains the original pair without clamping
    let Some(totals) = context
        .hour(input.slot_hour_seconds)
        .and_then(|hour| hour.totals)
    else {
        return ForecastWeatherAdjustment::Original(input.capacity);
    };
    ForecastWeatherAdjustment::Adjusted(ForecastCapacityPair {
        drive_up_capacity: constrain(
            round_forecast_capacity(input.capacity.drive_up_capacity + totals.drive_up),
            0.0,
            input.live_capacity.drive_up_capacity,
        ),
        reservable_capacity: Some(constrain(
            round_forecast_capacity(
                input.capacity.reservable_capacity.unwrap_or(0.0) + totals.reservable,
            ),
            0.0,
            input.live_capacity.reservable_capacity.unwrap_or(0.0),
        )),
    })
}

/// select one enabled and sufficiently sampled rule value
fn rule_adjustment(rule: HeldWeatherAdjustmentRule<'_>) -> f64 {
    // disabled rules still count as present but contribute zero
    if !rule.is_enabled {
        return 0.0;
    }
    // weak samples still count as present but contribute zero
    if rule.sample_size < MIN_ADJUSTMENT_SAMPLE_SIZE {
        return 0.0;
    }
    let signal_cap = rule.max_adjustment_spaces.abs();
    let cap = javascript_min(signal_cap, GLOBAL_MAX_WEATHER_ADJUSTMENT_SPACES);
    constrain(rule.adjustment_spaces, -cap, cap)
}

/// reproduce JavaScript constrain
fn constrain(value: f64, minimum: f64, maximum: f64) -> f64 {
    javascript_min(javascript_max(value, minimum), maximum)
}

/// reproduce two-operand Math.min
fn javascript_min(left: f64, right: f64) -> f64 {
    // JavaScript propagates either unordered operand
    if left.is_nan() || right.is_nan() {
        return -f64::NAN;
    }
    // either negative zero wins a tied minimum
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_negative() || right.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    if left < right { left } else { right }
}

/// reproduce two-operand Math.max
fn javascript_max(left: f64, right: f64) -> f64 {
    // JavaScript propagates either unordered operand
    if left.is_nan() || right.is_nan() {
        return -f64::NAN;
    }
    // either positive zero wins a tied maximum
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    if left > right { left } else { right }
}
