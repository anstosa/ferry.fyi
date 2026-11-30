//! Pure NOAA CO-OPS tide request and decoded-response normalization.

use super::tide_forecast_refresh::TideForecastRecord;

#[path = "../../spikes/js_string_number.rs"]
mod js_string_number;

pub const NOAA_TIDE_URL: &str = "https://api.tidesandcurrents.noaa.gov/api/prod/datagetter";
pub const NOAA_TIDE_PROVIDER: &str = "noaa-coops";
pub const NOAA_TIDE_DATUM: &str = "MLLW";
pub const NOAA_TIDE_TIMEZONE: &str = "America/Los_Angeles";
pub const NOAA_TIDE_TIMEZONE_QUERY: &str = "lst_ldt";
pub const NOAA_TIDE_TIMEOUT_MS: u64 = 10_000;
pub const NOAA_TIDE_DEFAULT_APPLICATION: &str = "ferry_fyi";

/// Carry the explicit request inputs used by the current forecast caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NoaaTideRequestInput<'a> {
    pub application: &'a str,
    pub end_date: &'a str,
    pub start_date: &'a str,
    pub station_id: &'a str,
    pub timeout_ms: Option<u64>,
}

/// Carry the inert URL and timeout needed by a future HTTP adapter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NoaaTideRequest {
    pub timeout_ms: u64,
    pub url: String,
}

/// Identify invalid service dates before any provider request starts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoaaTideRequestError {
    InvalidEndDate,
    InvalidStartDate,
}

/// Build the exact ordered NOAA query for canonical ISO service dates.
pub fn build_noaa_tide_request(
    input: NoaaTideRequestInput<'_>,
) -> Result<NoaaTideRequest, NoaaTideRequestError> {
    let begin_date =
        format_noaa_date(input.start_date).ok_or(NoaaTideRequestError::InvalidStartDate)?;
    let end_date = format_noaa_date(input.end_date).ok_or(NoaaTideRequestError::InvalidEndDate)?;
    let parameters = [
        ("begin_date", begin_date.as_str()),
        ("end_date", end_date.as_str()),
        ("station", input.station_id),
        ("product", "predictions"),
        ("datum", NOAA_TIDE_DATUM),
        ("time_zone", NOAA_TIDE_TIMEZONE_QUERY),
        ("interval", "h"),
        ("units", "metric"),
        ("format", "json"),
        ("application", input.application),
    ];
    let mut url = String::from(NOAA_TIDE_URL);
    url.push('?');
    // preserve URLSearchParams insertion order from the TypeScript adapter
    for (index, (key, value)) in parameters.into_iter().enumerate() {
        // separate every query parameter after the first
        if index > 0 {
            url.push('&');
        }
        url.push_str(&encode_form_component(key));
        url.push('=');
        url.push_str(&encode_form_component(value));
    }
    Ok(NoaaTideRequest {
        timeout_ms: input.timeout_ms.unwrap_or(NOAA_TIDE_TIMEOUT_MS),
        url,
    })
}

/// Convert the canonical forecast service date to NOAA's compact format.
fn format_noaa_date(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    // forecast callers provide an exact YYYY-MM-DD service date
    if bytes.len() != 10 || bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return None;
    }
    let year: i32 = value.get(0..4)?.parse().ok()?;
    let month: u32 = value.get(5..7)?.parse().ok()?;
    let day: u32 = value.get(8..10)?.parse().ok()?;
    // reject impossible dates instead of emitting Luxon's invalid placeholder
    if !valid_date(year, month, day) {
        return None;
    }
    Some(format!("{year:04}{month:02}{day:02}"))
}

/// Validate one Gregorian service date.
fn valid_date(year: i32, month: u32, day: u32) -> bool {
    // months and days must start at one
    if !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    let month_days = match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    day <= month_days
}

/// Encode query values using URLSearchParams form rules.
fn encode_form_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    // encode each UTF-8 byte independently
    for byte in value.bytes() {
        // retain the form-safe byte set
        if byte.is_ascii_alphanumeric() || matches!(byte, b'*' | b'-' | b'.' | b'_') {
            encoded.push(char::from(byte));
            continue;
        }
        // URLSearchParams represents spaces with plus signs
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

/// Carry one decoded NOAA prediction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NoaaTidePrediction {
    pub time: String,
    pub value: String,
}

/// Carry the optional NOAA error object.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NoaaTideProviderError {
    pub message: Option<String>,
}

/// Carry the decoded fields consumed by the current source normalizer.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NoaaTideResponse {
    pub error: Option<NoaaTideProviderError>,
    pub predictions: Option<Vec<NoaaTidePrediction>>,
}

/// Preserve the provider record before the integer persistence boundary.
#[derive(Clone, Debug, PartialEq)]
pub struct NoaaTideRecord {
    pub datum: &'static str,
    pub provider: &'static str,
    pub station_id: String,
    pub time: f64,
    pub timezone: &'static str,
    pub water_level_m: Option<f64>,
}

/// Preserve exact parser outcomes without ambient timezone ownership.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoaaTideTimestampParse {
    EpochSeconds(f64),
    Invalid,
    Unsupported,
}

/// Resolve NOAA local wall times through a caller-owned exact timezone source.
pub trait NoaaTideTimestampParser {
    /// Parse one `yyyy-MM-dd HH:mm` local provider time.
    fn parse_timestamp(&self, value: &str) -> NoaaTideTimestampParse;
}

/// Identify source provider failures and typed Rust boundary failures.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NoaaTideNormalizeError {
    InvalidPipelineTime { index: usize },
    MissingPredictions,
    Provider(String),
    UnsupportedTimestamp { index: usize },
}

/// Normalize a decoded NOAA response through an explicit timezone parser.
pub fn normalize_noaa_tide_response<T: NoaaTideTimestampParser + ?Sized>(
    station_id: &str,
    response: NoaaTideResponse,
    timestamp_parser: &T,
) -> Result<Vec<NoaaTideRecord>, NoaaTideNormalizeError> {
    // a nonempty provider error message wins before prediction validation
    if let Some(message) = response
        .error
        .and_then(|error| error.message)
        .filter(|message| !message.is_empty())
    {
        return Err(NoaaTideNormalizeError::Provider(message));
    }
    let predictions = response
        .predictions
        .ok_or(NoaaTideNormalizeError::MissingPredictions)?;
    let mut records = Vec::with_capacity(predictions.len());
    // preserve provider prediction order and parse each local timestamp explicitly
    for (index, prediction) in predictions.into_iter().enumerate() {
        let time = match timestamp_parser.parse_timestamp(&prediction.time) {
            NoaaTideTimestampParse::EpochSeconds(seconds) => seconds,
            NoaaTideTimestampParse::Invalid => f64::NAN,
            NoaaTideTimestampParse::Unsupported => {
                return Err(NoaaTideNormalizeError::UnsupportedTimestamp { index });
            }
        };
        records.push(NoaaTideRecord {
            datum: NOAA_TIDE_DATUM,
            provider: NOAA_TIDE_PROVIDER,
            station_id: station_id.to_owned(),
            time,
            timezone: NOAA_TIDE_TIMEZONE,
            water_level_m: parse_water_level(&prediction.value),
        });
    }
    Ok(records)
}

/// Project one normalized record into the existing integer tide-refresh port.
pub fn project_noaa_tide_record(
    record: NoaaTideRecord,
    index: usize,
) -> Result<TideForecastRecord, NoaaTideNormalizeError> {
    // the existing model and Rust refresh port require integral finite epoch seconds
    if !record.time.is_finite()
        || record.time.fract() != 0.0
        || record.time < i64::MIN as f64
        || record.time > i64::MAX as f64
    {
        return Err(NoaaTideNormalizeError::InvalidPipelineTime { index });
    }
    Ok(TideForecastRecord {
        datum: record.datum.to_owned(),
        provider: record.provider.to_owned(),
        station_id: record.station_id,
        time: record.time as i64,
        timezone: record.timezone.to_owned(),
        water_level_m: record.water_level_m,
    })
}

/// Normalize a complete response into the existing tide-refresh provider result.
pub fn normalize_noaa_tide_for_refresh<T: NoaaTideTimestampParser + ?Sized>(
    station_id: &str,
    response: NoaaTideResponse,
    timestamp_parser: &T,
) -> Result<Vec<TideForecastRecord>, NoaaTideNormalizeError> {
    normalize_noaa_tide_response(station_id, response, timestamp_parser)?
        .into_iter()
        .enumerate()
        .map(|(index, record)| project_noaa_tide_record(record, index))
        .collect()
}

/// Match exact ECMAScript Number-plus-finite handling without an adapter cap.
fn parse_water_level(value: &str) -> Option<f64> {
    let parsed = js_string_number::coerce(value, value.len()).ok()?;
    // the source maps NaN and infinities to null
    if !parsed.is_finite() {
        return None;
    }
    Some(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE_SOURCE: &str = include_str!("../../../server/lib/tides/noaa.ts");
    const NODE_TEST_SOURCE: &str = include_str!("../../../tests/server/noaa-tides.test.ts");

    /// Prove exact query order, compact dates, application encoding, and timeout.
    #[test]
    fn request_matches_current_node_fixture() {
        let request = build_noaa_tide_request(NoaaTideRequestInput {
            application: "ferry fyi/test",
            end_date: "2026-06-02",
            start_date: "2026-06-01",
            station_id: "9447130",
            timeout_ms: Some(50),
        })
        .expect("canonical service dates");
        assert_eq!(request.timeout_ms, 50);
        assert_eq!(
            request.url,
            "https://api.tidesandcurrents.noaa.gov/api/prod/datagetter?begin_date=20260601&end_date=20260602&station=9447130&product=predictions&datum=MLLW&time_zone=lst_ldt&interval=h&units=metric&format=json&application=ferry+fyi%2Ftest"
        );
        assert_eq!(
            build_noaa_tide_request(NoaaTideRequestInput {
                application: NOAA_TIDE_DEFAULT_APPLICATION,
                end_date: "2026-02-30",
                start_date: "2026-06-01",
                station_id: "9447130",
                timeout_ms: None,
            }),
            Err(NoaaTideRequestError::InvalidEndDate)
        );
    }

    /// Prove decoded predictions feed the existing tide-refresh record exactly.
    #[test]
    fn response_normalization_matches_current_node_fixture() {
        let records = normalize_noaa_tide_for_refresh(
            "9447130",
            response(vec![prediction("2026-06-01 13:00", "1.234")]),
            &FixtureTimeParser,
        )
        .expect("valid provider fixture");
        assert_eq!(
            records,
            vec![TideForecastRecord {
                datum: "MLLW".to_owned(),
                provider: "noaa-coops".to_owned(),
                station_id: "9447130".to_owned(),
                time: 1_780_344_000,
                timezone: "America/Los_Angeles".to_owned(),
                water_level_m: Some(1.234),
            }]
        );
    }

    /// Prove provider errors win and missing predictions fail closed.
    #[test]
    fn provider_error_and_missing_predictions_match_source_order() {
        let provider_error = normalize_noaa_tide_response(
            "9447130",
            NoaaTideResponse {
                error: Some(NoaaTideProviderError {
                    message: Some("No Predictions data was found".to_owned()),
                }),
                predictions: None,
            },
            &FixtureTimeParser,
        );
        assert_eq!(
            provider_error,
            Err(NoaaTideNormalizeError::Provider(
                "No Predictions data was found".to_owned()
            ))
        );
        let empty_message = normalize_noaa_tide_response(
            "9447130",
            NoaaTideResponse {
                error: Some(NoaaTideProviderError {
                    message: Some(String::new()),
                }),
                predictions: None,
            },
            &FixtureTimeParser,
        );
        assert_eq!(
            empty_message,
            Err(NoaaTideNormalizeError::MissingPredictions)
        );
    }

    /// Prove exact ECMAScript coercion handles whitespace and integers beyond u128.
    #[test]
    fn water_level_mapping_reuses_exact_ecmascript_coercion() {
        assert_eq!(parse_water_level(" 1.234 "), Some(1.234));
        assert_eq!(parse_water_level(""), Some(0.0));
        assert_eq!(parse_water_level("0x10"), Some(16.0));
        assert_eq!(parse_water_level("\u{feff}\u{a0}1.5\u{3000}"), Some(1.5));
        assert_eq!(parse_water_level("\u{200b}1"), None);
        assert_eq!(
            parse_water_level("0x100000000000000000000000000000000"),
            Some(2.0_f64.powi(128))
        );
        assert_eq!(parse_water_level("NaN"), None);
        assert_eq!(parse_water_level("Infinity"), None);
        assert_eq!(parse_water_level("not-a-number"), None);
    }

    /// Prove invalid and unsupported timestamps remain distinct at the parser boundary.
    #[test]
    fn explicit_timestamp_port_rejects_unsafe_projection() {
        let invalid = normalize_noaa_tide_response(
            "9447130",
            response(vec![prediction("invalid", "1.0")]),
            &FixtureTimeParser,
        )
        .expect("source preserves invalid DateTime as NaN");
        assert!(invalid[0].time.is_nan());
        assert_eq!(
            project_noaa_tide_record(invalid.into_iter().next().expect("record"), 0),
            Err(NoaaTideNormalizeError::InvalidPipelineTime { index: 0 })
        );
        assert_eq!(
            normalize_noaa_tide_response(
                "9447130",
                response(vec![prediction("unsupported", "1.0")]),
                &FixtureTimeParser,
            ),
            Err(NoaaTideNormalizeError::UnsupportedTimestamp { index: 0 })
        );
    }

    /// Prove the local-time parser sees repeated-hour input without an ambient default.
    #[test]
    fn repeated_hour_fixture_is_owned_by_injected_parser() {
        let standard = FixedRepeatedHourParser {
            epoch_seconds: 1_793_523_600.0,
        };
        let daylight = FixedRepeatedHourParser {
            epoch_seconds: 1_793_520_000.0,
        };
        let response = response(vec![prediction("2026-11-01 01:00", "1.0")]);
        let standard_records = normalize_noaa_tide_response("9447130", response.clone(), &standard)
            .expect("standard fixture");
        let daylight_records =
            normalize_noaa_tide_response("9447130", response, &daylight).expect("daylight fixture");
        assert_eq!(standard_records[0].time, 1_793_523_600.0);
        assert_eq!(daylight_records[0].time, 1_793_520_000.0);
    }

    /// Prove constants and fixture text stay bound to the current TypeScript source.
    #[test]
    fn metadata_matches_current_source() {
        assert!(NODE_SOURCE.contains("const NOAA_TIDE_DATUM = \"MLLW\""));
        assert!(NODE_SOURCE.contains("url.searchParams.set(\"time_zone\", \"lst_ldt\")"));
        assert!(NODE_SOURCE.contains("DateTime.fromFormat(time, \"yyyy-MM-dd HH:mm\""));
        assert!(NODE_TEST_SOURCE.contains("2026-06-01 13:00"));
    }

    struct FixtureTimeParser;

    impl NoaaTideTimestampParser for FixtureTimeParser {
        /// Return exact locally verified Luxon fixture outcomes.
        fn parse_timestamp(&self, value: &str) -> NoaaTideTimestampParse {
            match value {
                "2026-06-01 13:00" => NoaaTideTimestampParse::EpochSeconds(1_780_344_000.0),
                "invalid" => NoaaTideTimestampParse::Invalid,
                "unsupported" => NoaaTideTimestampParse::Unsupported,
                _ => NoaaTideTimestampParse::Unsupported,
            }
        }
    }

    struct FixedRepeatedHourParser {
        epoch_seconds: f64,
    }

    impl NoaaTideTimestampParser for FixedRepeatedHourParser {
        /// Return the caller-selected exact repeated-hour instant.
        fn parse_timestamp(&self, value: &str) -> NoaaTideTimestampParse {
            assert_eq!(value, "2026-11-01 01:00");
            NoaaTideTimestampParse::EpochSeconds(self.epoch_seconds)
        }
    }

    /// Construct one decoded provider response.
    fn response(predictions: Vec<NoaaTidePrediction>) -> NoaaTideResponse {
        NoaaTideResponse {
            error: None,
            predictions: Some(predictions),
        }
    }

    /// Construct one decoded provider prediction.
    fn prediction(time: &str, value: &str) -> NoaaTidePrediction {
        NoaaTidePrediction {
            time: time.to_owned(),
            value: value.to_owned(),
        }
    }
}
