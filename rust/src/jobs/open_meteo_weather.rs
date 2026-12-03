//! Pure Open-Meteo request construction and hourly response normalization.

use super::weather_forecast_refresh::WeatherForecastRecord;

pub const OPEN_METEO_ARCHIVE_URL: &str = "https://archive-api.open-meteo.com/v1/archive";
pub const OPEN_METEO_FORECAST_URL: &str = "https://api.open-meteo.com/v1/forecast";
pub const OPEN_METEO_PROVIDER: &str = "open-meteo";
pub const OPEN_METEO_TIMEOUT_MS: u64 = 10_000;
pub const OPEN_METEO_TIMEZONE: &str = "America/Los_Angeles";
pub const OPEN_METEO_MODERN_PACIFIC_START_YEAR: i32 = 2007;
pub const OPEN_METEO_MODERN_PACIFIC_END_YEAR: i32 = 2037;
pub const OPEN_METEO_HOURLY_VARIABLES: [&str; 5] = [
    "temperature_2m",
    "cloud_cover",
    "wind_speed_10m",
    "wind_gusts_10m",
    "precipitation",
];

/// Select the same archive or forecast provider endpoint as the TypeScript adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenMeteoEndpoint {
    Archive,
    Forecast,
}

impl OpenMeteoEndpoint {
    /// Return the exact endpoint URL without performing I/O.
    pub const fn base_url(self) -> &'static str {
        match self {
            Self::Archive => OPEN_METEO_ARCHIVE_URL,
            Self::Forecast => OPEN_METEO_FORECAST_URL,
        }
    }
}

/// Carry inputs accepted by the current provider URL builder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenMeteoRequestInput<'a> {
    pub end_date: &'a str,
    pub latitude: f64,
    pub longitude: f64,
    pub start_date: &'a str,
    pub timeout_ms: Option<u64>,
}

/// Carry the inert URL and timeout needed by a future HTTP adapter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenMeteoRequest {
    pub timeout_ms: u64,
    pub url: String,
}

/// Build the ordered URLSearchParams-equivalent Open-Meteo request without fetching it.
pub fn build_open_meteo_request(
    endpoint: OpenMeteoEndpoint,
    input: OpenMeteoRequestInput<'_>,
) -> OpenMeteoRequest {
    let hourly = OPEN_METEO_HOURLY_VARIABLES.join(",");
    let latitude = javascript_coordinate_string(input.latitude);
    let longitude = javascript_coordinate_string(input.longitude);
    let parameters = [
        ("latitude", latitude.as_str()),
        ("longitude", longitude.as_str()),
        ("start_date", input.start_date),
        ("end_date", input.end_date),
        ("hourly", hourly.as_str()),
        ("timezone", OPEN_METEO_TIMEZONE),
        ("temperature_unit", "celsius"),
        ("wind_speed_unit", "kmh"),
        ("precipitation_unit", "mm"),
    ];
    let mut url = String::from(endpoint.base_url());
    url.push('?');
    // preserve URLSearchParams insertion order used by the source adapter
    for (index, (key, value)) in parameters.into_iter().enumerate() {
        // every parameter after the first is separated by an ampersand
        if index > 0 {
            url.push('&');
        }
        url.push_str(&encode_form_component(key));
        url.push('=');
        url.push_str(&encode_form_component(value));
    }
    OpenMeteoRequest {
        timeout_ms: input.timeout_ms.unwrap_or(OPEN_METEO_TIMEOUT_MS),
        url,
    }
}

/// Match JavaScript String conversion for ordinary coordinates and special values.
fn javascript_coordinate_string(value: f64) -> String {
    // JavaScript stringifies every signed zero as an unsigned zero
    if value == 0.0 {
        return "0".to_owned();
    }
    // preserve JavaScript's spelling for non-finite numeric inputs
    if value.is_nan() {
        return "NaN".to_owned();
    }
    // preserve JavaScript's signed infinity spelling
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-Infinity".to_owned()
        } else {
            "Infinity".to_owned()
        };
    }
    let negative = value.is_sign_negative();
    let absolute = value.abs();
    let decimal = absolute.to_string();
    // ECMAScript switches to exponential notation below 1e-6
    if absolute < 1e-6 {
        let first_digit = decimal
            .bytes()
            .position(|byte| matches!(byte, b'1'..=b'9'))
            .expect("nonzero finite decimal has a significant digit");
        let digits = decimal[first_digit..].trim_end_matches('0');
        let exponent = i32::try_from(first_digit).expect("coordinate decimal length fits i32") - 1;
        return scientific_number_string(negative, digits, -exponent);
    }
    // ECMAScript switches to exponential notation at 1e21
    if absolute >= 1e21 {
        let digits = decimal.trim_end_matches('0');
        let exponent =
            i32::try_from(decimal.len()).expect("coordinate decimal length fits i32") - 1;
        return scientific_number_string(negative, digits, exponent);
    }
    value.to_string()
}

/// Format expanded shortest digits using ECMAScript exponent spelling.
fn scientific_number_string(negative: bool, digits: &str, exponent: i32) -> String {
    let mut number = String::new();
    // retain the original numeric sign
    if negative {
        number.push('-');
    }
    let (first, rest) = digits.split_at(1);
    number.push_str(first);
    // omit a decimal point for a single significant digit
    if !rest.is_empty() {
        number.push('.');
        number.push_str(rest);
    }
    number.push('e');
    // positive exponents include the explicit plus sign in JavaScript
    if exponent >= 0 {
        number.push('+');
    }
    number.push_str(&exponent.to_string());
    number
}

/// Encode the ASCII provider query values like URLSearchParams form encoding.
fn encode_form_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    // encode the UTF-8 bytes independently as URLSearchParams does
    for byte in value.bytes() {
        // retain the application/x-www-form-urlencoded safe byte set
        if byte.is_ascii_alphanumeric() || matches!(byte, b'*' | b'-' | b'.' | b'_') {
            encoded.push(char::from(byte));
            continue;
        }
        // form encoding represents spaces with plus signs
        if byte == b' ' {
            encoded.push('+');
            continue;
        }
        encoded.push('%');
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    encoded
}

/// Carry the optional hourly arrays returned by Open-Meteo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenMeteoHourlyPayload {
    pub cloud_cover: Option<Vec<Option<f64>>>,
    pub precipitation: Option<Vec<Option<f64>>>,
    pub temperature_2m: Option<Vec<Option<f64>>>,
    pub time: Option<Vec<String>>,
    pub wind_gusts_10m: Option<Vec<Option<f64>>>,
    pub wind_speed_10m: Option<Vec<Option<f64>>>,
}

/// Carry the response fields consumed by the current normalizer.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenMeteoHourlyResponse {
    pub hourly: Option<OpenMeteoHourlyPayload>,
    pub latitude: f64,
    pub longitude: f64,
    pub timezone: Option<String>,
}

/// Preserve the source record shape before the integer persistence boundary.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenMeteoWeatherRecord {
    pub cloud_cover_percent: Option<f64>,
    pub latitude: f64,
    pub longitude: f64,
    pub precipitation_mm: Option<f64>,
    pub provider: &'static str,
    pub temperature_c: Option<f64>,
    pub time: f64,
    pub timezone: Option<String>,
    pub wind_gust_kmh: Option<f64>,
    pub wind_speed_kmh: Option<f64>,
}

/// Identify the same required-array failures plus the Rust integer-time boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenMeteoNormalizeError {
    MissingHourlyTime,
    MissingHourlyVariable(&'static str),
    InvalidPipelineTime { index: usize },
    UnsupportedLocalTime { index: usize },
}

/// Preserve valid, invalid, and unsupported-zone timestamp outcomes distinctly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OpenMeteoTimestampParse {
    EpochSeconds(f64),
    Invalid,
    UnsupportedLocalTime,
}

/// Resolve provider timestamps through an explicit caller-owned timezone source.
pub trait OpenMeteoTimestampParser {
    /// Parse one provider timestamp without consulting implicit process time.
    fn parse_timestamp(&self, value: &str) -> OpenMeteoTimestampParse;
}

/// Select the current Pacific offset Luxon uses to resolve repeated fall hours.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenMeteoPacificOffsetGuess {
    Daylight,
    Standard,
}

impl OpenMeteoPacificOffsetGuess {
    /// Return the selected current Pacific offset in seconds.
    const fn seconds(self) -> i32 {
        match self {
            Self::Daylight => -7 * 3_600,
            Self::Standard => -8 * 3_600,
        }
    }
}

/// Parse the explicit modern Pacific subset used by current forecast ingestion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModernPacificTimestampParser {
    pub current_offset_guess: OpenMeteoPacificOffsetGuess,
}

impl OpenMeteoTimestampParser for ModernPacificTimestampParser {
    /// Parse with an injected Luxon-compatible current-offset guess.
    fn parse_timestamp(&self, value: &str) -> OpenMeteoTimestampParse {
        parse_open_meteo_time(value, self.current_offset_guess)
    }
}

/// Normalize a decoded Open-Meteo response with source-equivalent sparse-array handling.
pub fn normalize_open_meteo_response<T: OpenMeteoTimestampParser + ?Sized>(
    response: OpenMeteoHourlyResponse,
    timestamp_parser: &T,
) -> Result<Vec<OpenMeteoWeatherRecord>, OpenMeteoNormalizeError> {
    let hourly = response
        .hourly
        .as_ref()
        .ok_or(OpenMeteoNormalizeError::MissingHourlyTime)?;
    let times = hourly
        .time
        .as_ref()
        .ok_or(OpenMeteoNormalizeError::MissingHourlyTime)?;
    require_hourly_array(&hourly.temperature_2m, "temperature_2m")?;
    require_hourly_array(&hourly.cloud_cover, "cloud_cover")?;
    require_hourly_array(&hourly.wind_speed_10m, "wind_speed_10m")?;
    require_hourly_array(&hourly.wind_gusts_10m, "wind_gusts_10m")?;
    require_hourly_array(&hourly.precipitation, "precipitation")?;

    let mut records = Vec::with_capacity(times.len());
    // the source maps only the time array and reads missing value indexes as null
    for (index, time) in times.iter().enumerate() {
        let parsed_time = match timestamp_parser.parse_timestamp(time) {
            OpenMeteoTimestampParse::EpochSeconds(seconds) => seconds,
            OpenMeteoTimestampParse::Invalid => f64::NAN,
            OpenMeteoTimestampParse::UnsupportedLocalTime => {
                return Err(OpenMeteoNormalizeError::UnsupportedLocalTime { index });
            }
        };
        records.push(OpenMeteoWeatherRecord {
            cloud_cover_percent: read_nullable_number(&hourly.cloud_cover, index),
            latitude: response.latitude,
            longitude: response.longitude,
            precipitation_mm: read_nullable_number(&hourly.precipitation, index),
            provider: OPEN_METEO_PROVIDER,
            temperature_c: read_nullable_number(&hourly.temperature_2m, index),
            time: parsed_time,
            timezone: response.timezone.clone(),
            wind_gust_kmh: read_nullable_number(&hourly.wind_gusts_10m, index),
            wind_speed_kmh: read_nullable_number(&hourly.wind_speed_10m, index),
        });
    }
    Ok(records)
}

/// Require each provider value array even when the time array is empty.
fn require_hourly_array(
    values: &Option<Vec<Option<f64>>>,
    name: &'static str,
) -> Result<(), OpenMeteoNormalizeError> {
    // the TypeScript guard rejects absent arrays before mapping any time values
    if values.is_none() {
        return Err(OpenMeteoNormalizeError::MissingHourlyVariable(name));
    }
    Ok(())
}

/// Return null for absent or short provider value arrays.
fn read_nullable_number(values: &Option<Vec<Option<f64>>>, index: usize) -> Option<f64> {
    values
        .as_ref()
        .and_then(|entries| entries.get(index))
        .copied()
        .flatten()
}

/// Project one normalized provider record into the existing integer weather-refresh port.
pub fn project_open_meteo_record(
    record: OpenMeteoWeatherRecord,
    index: usize,
) -> Result<WeatherForecastRecord, OpenMeteoNormalizeError> {
    // PostgreSQL and the existing Rust port require a finite integral epoch second
    if !record.time.is_finite()
        || record.time.fract() != 0.0
        || record.time < i64::MIN as f64
        || record.time > i64::MAX as f64
    {
        return Err(OpenMeteoNormalizeError::InvalidPipelineTime { index });
    }
    Ok(WeatherForecastRecord {
        cloud_cover_percent: record.cloud_cover_percent,
        latitude: record.latitude,
        longitude: record.longitude,
        precipitation_mm: record.precipitation_mm,
        provider: record.provider.to_owned(),
        temperature_c: record.temperature_c,
        time: record.time as i64,
        timezone: record.timezone,
        wind_gust_kmh: record.wind_gust_kmh,
        wind_speed_kmh: record.wind_speed_kmh,
    })
}

/// Project a complete response into the existing weather-refresh provider result.
pub fn normalize_open_meteo_for_weather_refresh<T: OpenMeteoTimestampParser + ?Sized>(
    response: OpenMeteoHourlyResponse,
    timestamp_parser: &T,
) -> Result<Vec<WeatherForecastRecord>, OpenMeteoNormalizeError> {
    normalize_open_meteo_response(response, timestamp_parser)?
        .into_iter()
        .enumerate()
        .map(|(index, record)| project_open_meteo_record(record, index))
        .collect()
}

/// Estimate provider billing calls with the current fourteen-day rounding rule.
pub fn estimate_open_meteo_call_cost(days: i64) -> i64 {
    // Math.max keeps zero and negative date spans at one request
    if days <= 0 {
        return 1;
    }
    1.max((days + 13) / 14)
}

/// Parse provider ISO timestamps with explicit Los Angeles offset-guess semantics.
fn parse_open_meteo_time(
    value: &str,
    current_offset_guess: OpenMeteoPacificOffsetGuess,
) -> OpenMeteoTimestampParse {
    let bytes = value.as_bytes();
    // Open-Meteo hourly values require at least YYYY-MM-DDTHH:MM
    if bytes.len() < 16 || bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return OpenMeteoTimestampParse::Invalid;
    }
    // the provider currently separates its local date and hour with T
    if bytes.get(10) != Some(&b'T') || bytes.get(13) != Some(&b':') {
        return OpenMeteoTimestampParse::Invalid;
    }
    let Some(year) = parse_i32_digits(value, 0, 4) else {
        return OpenMeteoTimestampParse::Invalid;
    };
    let Some(month) = parse_u32_digits(value, 5, 7) else {
        return OpenMeteoTimestampParse::Invalid;
    };
    let Some(day) = parse_u32_digits(value, 8, 10) else {
        return OpenMeteoTimestampParse::Invalid;
    };
    let Some(hour) = parse_u32_digits(value, 11, 13) else {
        return OpenMeteoTimestampParse::Invalid;
    };
    let Some(minute) = parse_u32_digits(value, 14, 16) else {
        return OpenMeteoTimestampParse::Invalid;
    };
    let mut cursor = 16;
    let mut second = 0_u32;
    let mut fractional_second = 0.0;
    // seconds are optional in Open-Meteo and Luxon ISO inputs
    if bytes.get(cursor) == Some(&b':') {
        let Some(parsed_second) = parse_u32_digits(value, cursor + 1, cursor + 3) else {
            return OpenMeteoTimestampParse::Invalid;
        };
        second = parsed_second;
        cursor += 3;
        // retain fractional seconds when the provider supplies them
        if bytes.get(cursor) == Some(&b'.') {
            let fraction_start = cursor + 1;
            cursor = fraction_start;
            // consume every fractional digit before an offset marker
            while bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
                cursor += 1;
            }
            // an empty fractional component is invalid ISO input
            if cursor == fraction_start {
                return OpenMeteoTimestampParse::Invalid;
            }
            fractional_second = parse_fraction(&value[fraction_start..cursor]);
        }
    }
    // reject calendar and clock values Luxon also marks invalid
    if !valid_calendar_date(year, month, day) || hour > 23 || minute > 59 || second > 59 {
        return OpenMeteoTimestampParse::Invalid;
    }
    let offset_seconds = match parse_explicit_offset(value, cursor) {
        Some(Some(offset)) => offset,
        Some(None) => {
            let Some(offset) =
                pacific_offset_seconds(year, month, day, hour, current_offset_guess.seconds())
            else {
                return OpenMeteoTimestampParse::UnsupportedLocalTime;
            };
            offset
        }
        None => return OpenMeteoTimestampParse::Invalid,
    };
    let local_seconds = days_from_civil(year, month, day) as f64 * 86_400.0
        + f64::from(hour * 3_600 + minute * 60 + second)
        + fractional_second;
    OpenMeteoTimestampParse::EpochSeconds(local_seconds - f64::from(offset_seconds))
}

/// Parse a required unsigned ASCII digit range.
fn parse_u32_digits(value: &str, start: usize, end: usize) -> Option<u32> {
    value.get(start..end)?.parse().ok()
}

/// Parse a required signed-year-compatible ASCII digit range.
fn parse_i32_digits(value: &str, start: usize, end: usize) -> Option<i32> {
    value.get(start..end)?.parse().ok()
}

/// Convert an arbitrary decimal fraction to subsecond precision.
fn parse_fraction(digits: &str) -> f64 {
    let mut fraction = 0.0;
    let mut place = 0.1;
    // accumulate decimal places without integer overflow
    for byte in digits.bytes() {
        fraction += f64::from(byte - b'0') * place;
        place *= 0.1;
    }
    fraction
}

/// Parse Z, signed offsets, or the absence of an explicit offset.
fn parse_explicit_offset(value: &str, cursor: usize) -> Option<Option<i32>> {
    let suffix = value.get(cursor..)?;
    // no suffix selects the requested America/Los_Angeles zone
    if suffix.is_empty() {
        return Some(None);
    }
    // Z selects UTC before Luxon converts the display zone
    if suffix == "Z" || suffix == "z" {
        return Some(Some(0));
    }
    let bytes = suffix.as_bytes();
    // signed offsets use the source-supported HH:MM form
    if bytes.len() != 6 || bytes.get(3) != Some(&b':') {
        return None;
    }
    let sign = match bytes[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let hours: i32 = suffix.get(1..3)?.parse().ok()?;
    let minutes: i32 = suffix.get(4..6)?.parse().ok()?;
    // ISO offsets cannot exceed 23:59
    if hours > 23 || minutes > 59 {
        return None;
    }
    Some(Some(sign * (hours * 3_600 + minutes * 60)))
}

/// Validate the Gregorian date portion before epoch conversion.
fn valid_calendar_date(year: i32, month: u32, day: u32) -> bool {
    // Gregorian months are one through twelve
    if !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    day <= days_in_month(year, month)
}

/// Return the Gregorian month length.
fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 if is_leap_year(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Apply Gregorian leap-year rules.
fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Return the modern Los Angeles UTC offset for local provider wall time.
fn pacific_offset_seconds(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    current_offset_guess: i32,
) -> Option<i32> {
    // reject years outside the explicit modern rule instead of guessing timezone history
    if !(OPEN_METEO_MODERN_PACIFIC_START_YEAR..=OPEN_METEO_MODERN_PACIFIC_END_YEAR).contains(&year)
    {
        return None;
    }
    let start_day = nth_weekday_of_month(year, 3, 0, 2);
    let end_day = nth_weekday_of_month(year, 11, 0, 1);
    let date = (month, day);
    let start = (3, start_day);
    let end = (11, end_day);
    // Luxon resolves repeated 01:xx values from the caller's current-zone offset guess
    if date == end && hour == 1 {
        return Some(current_offset_guess);
    }
    let daylight =
        date > start && date < end || date == start && hour >= 3 || date == end && hour < 1;
    // the spring 02:xx gap uses standard offset and normalizes forward one hour
    if daylight {
        Some(-7 * 3_600)
    } else {
        Some(-8 * 3_600)
    }
}

/// Return one-based day for an nth weekday where Sunday is zero.
fn nth_weekday_of_month(year: i32, month: u32, weekday: u32, nth: u32) -> u32 {
    let first_weekday = weekday_for_date(year, month, 1);
    1 + (weekday + 7 - first_weekday) % 7 + (nth - 1) * 7
}

/// Return weekday with Sunday zero from a Gregorian date.
fn weekday_for_date(year: i32, month: u32, day: u32) -> u32 {
    (days_from_civil(year, month, day) + 4).rem_euclid(7) as u32
}

/// Convert a Gregorian date to days since the Unix epoch.
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let adjusted_year = year - i32::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    let shifted_month =
        i32::try_from(month).expect("Gregorian month fits i32") + if month > 2 { -3 } else { 9 };
    let day_of_year =
        (153 * shifted_month + 2) / 5 + i32::try_from(day).expect("Gregorian day fits i32") - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    i64::from(era * 146_097 + day_of_era - 719_468)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE_SOURCE: &str = include_str!("../../../server/lib/weather/openMeteo.ts");
    const NODE_TEST_SOURCE: &str = include_str!("../../../tests/server/open-meteo-weather.test.ts");

    /// Prove URL ordering, encoding, units, endpoints, and timeout defaults.
    #[test]
    fn request_matches_node_url_fixture() {
        let input = OpenMeteoRequestInput {
            end_date: "2026-06-02",
            latitude: 47.6,
            longitude: -122.3,
            start_date: "2026-06-01",
            timeout_ms: None,
        };
        let forecast = build_open_meteo_request(OpenMeteoEndpoint::Forecast, input);
        assert_eq!(forecast.timeout_ms, 10_000);
        assert_eq!(
            forecast.url,
            "https://api.open-meteo.com/v1/forecast?latitude=47.6&longitude=-122.3&start_date=2026-06-01&end_date=2026-06-02&hourly=temperature_2m%2Ccloud_cover%2Cwind_speed_10m%2Cwind_gusts_10m%2Cprecipitation&timezone=America%2FLos_Angeles&temperature_unit=celsius&wind_speed_unit=kmh&precipitation_unit=mm"
        );
        let archive = build_open_meteo_request(
            OpenMeteoEndpoint::Archive,
            OpenMeteoRequestInput {
                timeout_ms: Some(50),
                ..input
            },
        );
        assert!(archive.url.starts_with(OPEN_METEO_ARCHIVE_URL));
        assert_eq!(archive.timeout_ms, 50);
        assert_eq!(javascript_coordinate_string(-0.0), "0");
        assert_eq!(javascript_coordinate_string(1e-7), "1e-7");
        assert_eq!(javascript_coordinate_string(1e21), "1e+21");
        assert_eq!(javascript_coordinate_string(1.23e21), "1.23e+21");
        assert_eq!(javascript_coordinate_string(f64::INFINITY), "Infinity");
    }

    /// Prove exact Node fixture mapping and short-array null behavior.
    #[test]
    fn response_normalization_matches_node_fixture() {
        let response = response_with_times(vec![
            "2026-06-01T13:00".to_owned(),
            "2026-06-01T14:00".to_owned(),
        ]);
        let records =
            normalize_open_meteo_response(response, &winter_parser()).expect("valid fixture");
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].time, 1_780_344_000.0);
        assert_eq!(records[0].temperature_c, Some(12.5));
        assert_eq!(records[0].cloud_cover_percent, Some(90.0));
        assert_eq!(records[0].wind_speed_kmh, Some(22.0));
        assert_eq!(records[0].wind_gust_kmh, Some(35.0));
        assert_eq!(records[0].precipitation_mm, Some(1.2));
        assert_eq!(records[0].provider, "open-meteo");
        assert_eq!(records[0].timezone.as_deref(), Some(OPEN_METEO_TIMEZONE));
        assert_eq!(records[1].temperature_c, None);
        assert_eq!(records[1].wind_speed_kmh, None);

        let mut nullable = response_with_times(vec!["2026-06-01T13:00".to_owned()]);
        nullable.timezone = None;
        nullable
            .hourly
            .as_mut()
            .expect("fixture hourly payload")
            .temperature_2m = Some(vec![None]);
        let nullable_records =
            normalize_open_meteo_response(nullable, &winter_parser()).expect("nullable fixture");
        assert_eq!(nullable_records[0].temperature_c, None);
        assert_eq!(nullable_records[0].timezone, None);
    }

    /// Prove required arrays fail in the exact source validation order.
    #[test]
    fn missing_hourly_fields_fail_closed_in_source_order() {
        let missing_hourly = OpenMeteoHourlyResponse {
            hourly: None,
            latitude: 47.6,
            longitude: -122.3,
            timezone: None,
        };
        assert_eq!(
            normalize_open_meteo_response(missing_hourly, &winter_parser()),
            Err(OpenMeteoNormalizeError::MissingHourlyTime)
        );
        let mut payload = complete_payload(vec![]);
        payload.temperature_2m = None;
        payload.cloud_cover = None;
        assert_eq!(
            normalize_open_meteo_response(
                OpenMeteoHourlyResponse {
                    hourly: Some(payload),
                    latitude: 47.6,
                    longitude: -122.3,
                    timezone: None,
                },
                &winter_parser(),
            ),
            Err(OpenMeteoNormalizeError::MissingHourlyVariable(
                "temperature_2m"
            ))
        );
    }

    /// Prove current-offset injection controls only Luxon's repeated-hour choice.
    #[test]
    fn timestamp_fixtures_match_fixed_now_luxon_seconds() {
        let winter = winter_parser();
        let summer = summer_parser();
        assert_eq!(
            winter.parse_timestamp("2026-06-01T13:00"),
            OpenMeteoTimestampParse::EpochSeconds(1_780_344_000.0)
        );
        assert_eq!(
            summer.parse_timestamp("2026-01-01T13:00"),
            OpenMeteoTimestampParse::EpochSeconds(1_767_301_200.0)
        );
        assert_eq!(
            winter.parse_timestamp("2026-03-08T02:30"),
            OpenMeteoTimestampParse::EpochSeconds(1_772_965_800.0)
        );
        assert_eq!(
            winter.parse_timestamp("2026-11-01T01:30"),
            OpenMeteoTimestampParse::EpochSeconds(1_793_525_400.0)
        );
        assert_eq!(
            summer.parse_timestamp("2026-11-01T01:30"),
            OpenMeteoTimestampParse::EpochSeconds(1_793_521_800.0)
        );
        assert_eq!(
            winter.parse_timestamp("2026-06-01T13:00Z"),
            OpenMeteoTimestampParse::EpochSeconds(1_780_318_800.0)
        );
        assert_eq!(
            summer.parse_timestamp("2026-06-01T13:00:00.500-07:00"),
            OpenMeteoTimestampParse::EpochSeconds(1_780_344_000.5)
        );
        assert_eq!(
            winter.parse_timestamp("bad"),
            OpenMeteoTimestampParse::Invalid
        );
        assert_eq!(
            winter.parse_timestamp("2026-02-30T13:00"),
            OpenMeteoTimestampParse::Invalid
        );
        assert_eq!(
            winter.parse_timestamp("2006-11-01T01:30"),
            OpenMeteoTimestampParse::UnsupportedLocalTime
        );
        assert_eq!(
            winter.parse_timestamp("2038-06-01T13:00"),
            OpenMeteoTimestampParse::UnsupportedLocalTime
        );
        assert!(matches!(
            winter.parse_timestamp("2006-11-01T01:30-08:00"),
            OpenMeteoTimestampParse::EpochSeconds(_)
        ));
    }

    /// Prove only finite integral provider times cross the existing Rust port.
    #[test]
    fn refresh_projection_rejects_unrepresentable_source_times() {
        let pipeline = normalize_open_meteo_for_weather_refresh(
            response_with_times(vec!["2026-06-01T13:00".to_owned()]),
            &winter_parser(),
        )
        .expect("integral provider hour");
        assert_eq!(pipeline[0].time, 1_780_344_000);

        let invalid_response = response_with_times(vec!["not-an-iso-time".to_owned()]);
        let normalized_invalid =
            normalize_open_meteo_response(invalid_response.clone(), &winter_parser())
                .expect("typed payload");
        assert!(normalized_invalid[0].time.is_nan());
        let invalid = normalize_open_meteo_for_weather_refresh(invalid_response, &winter_parser());
        assert_eq!(
            invalid,
            Err(OpenMeteoNormalizeError::InvalidPipelineTime { index: 0 })
        );
        let fractional = normalize_open_meteo_for_weather_refresh(
            response_with_times(vec!["2026-06-01T13:00:00.500".to_owned()]),
            &winter_parser(),
        );
        assert_eq!(
            fractional,
            Err(OpenMeteoNormalizeError::InvalidPipelineTime { index: 0 })
        );
        let unsupported = normalize_open_meteo_response(
            response_with_times(vec!["2006-11-01T01:30".to_owned()]),
            &winter_parser(),
        );
        assert_eq!(
            unsupported,
            Err(OpenMeteoNormalizeError::UnsupportedLocalTime { index: 0 })
        );
    }

    /// Prove cost rounding and source constants remain bound to current TypeScript.
    #[test]
    fn metadata_and_cost_match_current_sources() {
        assert_eq!(estimate_open_meteo_call_cost(-1), 1);
        assert_eq!(estimate_open_meteo_call_cost(0), 1);
        assert_eq!(estimate_open_meteo_call_cost(1), 1);
        assert_eq!(estimate_open_meteo_call_cost(14), 1);
        assert_eq!(estimate_open_meteo_call_cost(15), 2);
        assert_eq!(estimate_open_meteo_call_cost(29), 3);
        assert!(NODE_SOURCE.contains("const OPEN_METEO_TIMEOUT_MS = 10_000"));
        assert!(NODE_SOURCE.contains("timezone\", \"America/Los_Angeles"));
        assert!(NODE_SOURCE.contains("Math.max(1, Math.ceil(days / 14))"));
        assert!(NODE_TEST_SOURCE.contains("2026-06-01T13:00"));
    }

    /// Construct a fully present hourly payload with intentionally short value arrays.
    fn complete_payload(times: Vec<String>) -> OpenMeteoHourlyPayload {
        OpenMeteoHourlyPayload {
            cloud_cover: Some(vec![Some(90.0)]),
            precipitation: Some(vec![Some(1.2)]),
            temperature_2m: Some(vec![Some(12.5)]),
            time: Some(times),
            wind_gusts_10m: Some(vec![Some(35.0)]),
            wind_speed_10m: Some(vec![Some(22.0)]),
        }
    }

    /// Construct one decoded provider response fixture.
    fn response_with_times(times: Vec<String>) -> OpenMeteoHourlyResponse {
        OpenMeteoHourlyResponse {
            hourly: Some(complete_payload(times)),
            latitude: 47.6,
            longitude: -122.3,
            timezone: Some(OPEN_METEO_TIMEZONE.to_owned()),
        }
    }

    /// Construct the standard-offset guess produced by a winter Settings.now.
    fn winter_parser() -> ModernPacificTimestampParser {
        ModernPacificTimestampParser {
            current_offset_guess: OpenMeteoPacificOffsetGuess::Standard,
        }
    }

    /// Construct the daylight-offset guess produced by a summer Settings.now.
    fn summer_parser() -> ModernPacificTimestampParser {
        ModernPacificTimestampParser {
            current_offset_guess: OpenMeteoPacificOffsetGuess::Daylight,
        }
    }
}
