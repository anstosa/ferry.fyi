//! Exercise the typed NOAA tide projection over one verified local HTTPS fixture.

use super::fixture_https::{Authority, FixtureHttpsError, HttpsClient};
use ferry_application::jobs::{
    noaa_tide_provider::{
        NoaaTideNormalizeError, NoaaTidePrediction, NoaaTideProviderError, NoaaTideRequest,
        NoaaTideRequestInput, NoaaTideResponse, NoaaTideTimestampParse, NoaaTideTimestampParser,
        build_noaa_tide_request, normalize_noaa_tide_for_refresh,
    },
    open_meteo_weather::{
        ModernPacificTimestampParser, OpenMeteoPacificOffsetGuess, OpenMeteoTimestampParse,
        OpenMeteoTimestampParser,
    },
    tide_forecast_refresh::TideForecastRecord,
};
use hyper::{StatusCode, Uri};
use rustls::RootCertStore;
use serde::Deserialize;
use std::{net::SocketAddr, time::Duration};
use tokio::time::Instant;

const HOST: &str = "api.tidesandcurrents.noaa.gov";
const MAX_BODY: usize = 256 * 1024;

/// Build the fixed-authority production client after release startup loaded system roots.
pub(super) fn production_client(roots: RootCertStore) -> Result<HttpsClient, NoaaTideHttpError> {
    HttpsClient::production_provider(roots, Authority::NoaaCoops)
        .map_err(NoaaTideHttpError::Transport)
}

/// Preserve transport and projection phases without provider payload diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum NoaaTideHttpError {
    Transport(FixtureHttpsError),
    HttpStatus(u16),
    Decode,
    Projection(NoaaTideProjectionError),
    Verification,
}

/// Preserve only non-sensitive typed projection failure kinds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum NoaaTideProjectionError {
    InvalidPipelineTime,
    MissingPredictions,
    Provider,
    UnsupportedTimestamp,
}

#[derive(Deserialize)]
struct WirePrediction {
    #[serde(rename = "t")]
    time: String,
    #[serde(rename = "v")]
    value: String,
}

#[derive(Deserialize)]
struct WireProviderError {
    message: Option<String>,
}

#[derive(Deserialize)]
struct WireResponse {
    error: Option<WireProviderError>,
    predictions: Option<Vec<WirePrediction>>,
}

impl From<WireResponse> for NoaaTideResponse {
    /// Transfer only fields consumed by the reviewed typed normalizer.
    fn from(response: WireResponse) -> Self {
        Self {
            error: response.error.map(|error| NoaaTideProviderError {
                message: error.message,
            }),
            predictions: response.predictions.map(|predictions| {
                predictions
                    .into_iter()
                    .map(|prediction| NoaaTidePrediction {
                        time: prediction.time,
                        value: prediction.value,
                    })
                    .collect()
            }),
        }
    }
}

/// Run accepted, HTTP, provider, sparse, invalid-time, and transport cases locally.
pub(super) async fn verify_fixture(
    endpoint: SocketAddr,
    roots: RootCertStore,
) -> Result<(), NoaaTideHttpError> {
    let client = HttpsClient::new(endpoint, roots, Authority::NoaaCoops)
        .map_err(NoaaTideHttpError::Transport)?;
    let cases = [
        ("2026-01-15", Expected::Records),
        (
            "2026-01-16",
            Expected::Error(NoaaTideHttpError::HttpStatus(503)),
        ),
        (
            "2026-01-17",
            Expected::Error(NoaaTideHttpError::Projection(
                NoaaTideProjectionError::Provider,
            )),
        ),
        (
            "2026-01-18",
            Expected::Error(NoaaTideHttpError::Projection(
                NoaaTideProjectionError::MissingPredictions,
            )),
        ),
        (
            "2026-01-19",
            Expected::Error(NoaaTideHttpError::Projection(
                NoaaTideProjectionError::InvalidPipelineTime,
            )),
        ),
        (
            "2026-01-20",
            Expected::Error(NoaaTideHttpError::Transport(
                FixtureHttpsError::HeaderTimeout,
            )),
        ),
    ];
    // preserve physical request order for exact fixture observation
    for (date, expected) in cases {
        // shorten only the deliberate header-timeout case
        let timeout_ms = if date == "2026-01-20" { 300 } else { 1_500 };
        let request = build_noaa_tide_request(NoaaTideRequestInput {
            application: "ferry fyi/test",
            end_date: date,
            start_date: date,
            station_id: "9447130",
            timeout_ms: Some(timeout_ms),
        })
        .map_err(|_| NoaaTideHttpError::Verification)?;
        let result = fetch(&client, "9447130", request).await;
        // require the exact expected terminal for every fixture request
        match expected {
            Expected::Records => verify_records(result?)?,
            Expected::Error(error) if result.err() == Some(error) => {}
            Expected::Error(_) => return Err(NoaaTideHttpError::Verification),
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Expected {
    Records,
    Error(NoaaTideHttpError),
}

/// Execute one fixed-origin request under its single absolute deadline.
pub(super) async fn fetch(
    client: &HttpsClient,
    station_id: &str,
    request: NoaaTideRequest,
) -> Result<Vec<TideForecastRecord>, NoaaTideHttpError> {
    fetch_with_offset_guess(
        client,
        station_id,
        request,
        OpenMeteoPacificOffsetGuess::Standard,
    )
    .await
}

/// Execute one production tide request with the current Pacific offset ambiguity hint.
pub(super) async fn fetch_with_offset_guess(
    client: &HttpsClient,
    station_id: &str,
    request: NoaaTideRequest,
    offset_guess: OpenMeteoPacificOffsetGuess,
) -> Result<Vec<TideForecastRecord>, NoaaTideHttpError> {
    let deadline = Instant::now() + Duration::from_millis(request.timeout_ms);
    let configuration = || NoaaTideHttpError::Transport(FixtureHttpsError::Configuration);
    let absolute = request.url.parse::<Uri>().map_err(|_| configuration())?;
    // forbid alternate schemes, authorities, and provider paths before I/O
    if absolute.scheme_str() != Some("https")
        || absolute.authority().map(|value| value.as_str()) != Some(HOST)
        || absolute.path() != "/api/prod/datagetter"
    {
        return Err(configuration());
    }
    let target = absolute
        .path_and_query()
        .ok_or_else(configuration)?
        .as_str()
        .parse::<Uri>()
        .map_err(|_| configuration())?;
    let response = client
        .get(target, "application/json", deadline)
        .await
        .map_err(NoaaTideHttpError::Transport)?;
    // never decode an HTTP error page as provider data
    if response.status() != StatusCode::OK {
        return Err(NoaaTideHttpError::HttpStatus(response.status().as_u16()));
    }
    let bytes = response
        .body(MAX_BODY, deadline)
        .await
        .map_err(NoaaTideHttpError::Transport)?;
    let wire: WireResponse =
        serde_json::from_slice(&bytes).map_err(|_| NoaaTideHttpError::Decode)?;
    normalize_noaa_tide_for_refresh(station_id, wire.into(), &PacificParser(offset_guess))
        .map_err(project_error)
}

/// Remove provider text and record indexes from runtime diagnostics.
fn project_error(error: NoaaTideNormalizeError) -> NoaaTideHttpError {
    let kind = match error {
        NoaaTideNormalizeError::InvalidPipelineTime { .. } => {
            NoaaTideProjectionError::InvalidPipelineTime
        }
        NoaaTideNormalizeError::MissingPredictions => NoaaTideProjectionError::MissingPredictions,
        NoaaTideNormalizeError::Provider(_) => NoaaTideProjectionError::Provider,
        NoaaTideNormalizeError::UnsupportedTimestamp { .. } => {
            NoaaTideProjectionError::UnsupportedTimestamp
        }
    };
    NoaaTideHttpError::Projection(kind)
}

struct PacificParser(OpenMeteoPacificOffsetGuess);

impl NoaaTideTimestampParser for PacificParser {
    /// Adapt NOAA's exact local-hour format to the reviewed Pacific parser.
    fn parse_timestamp(&self, value: &str) -> NoaaTideTimestampParse {
        // Luxon's reviewed format accepts exactly yyyy-MM-dd HH:mm
        if value.len() != 16 || value.as_bytes().get(10) != Some(&b' ') {
            return NoaaTideTimestampParse::Invalid;
        }
        let mut iso = value.to_owned();
        iso.replace_range(10..11, "T");
        let parser = ModernPacificTimestampParser {
            current_offset_guess: self.0,
        };
        // retain all typed parser outcomes at the NOAA boundary
        match parser.parse_timestamp(&iso) {
            OpenMeteoTimestampParse::EpochSeconds(seconds) => {
                NoaaTideTimestampParse::EpochSeconds(seconds)
            }
            OpenMeteoTimestampParse::Invalid => NoaaTideTimestampParse::Invalid,
            OpenMeteoTimestampParse::UnsupportedLocalTime => NoaaTideTimestampParse::Unsupported,
        }
    }
}

/// Confirm exact normalized metadata, timestamps, and nullable level behavior.
fn verify_records(records: Vec<TideForecastRecord>) -> Result<(), NoaaTideHttpError> {
    // compare every source-owned field used by persistence
    if records.len() != 2
        || records[0].datum != "MLLW"
        || records[0].provider != "noaa-coops"
        || records[0].station_id != "9447130"
        || records[0].time != 1_768_507_200
        || records[0].timezone != "America/Los_Angeles"
        || records[0].water_level_m != Some(1.25)
        || records[1].time != 1_768_510_800
        || records[1].water_level_m.is_some()
    {
        return Err(NoaaTideHttpError::Verification);
    }
    Ok(())
}
