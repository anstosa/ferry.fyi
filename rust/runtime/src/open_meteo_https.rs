//! Exercise the typed Open-Meteo projection over one verified local HTTPS fixture.

use super::fixture_https::{Authority, FixtureHttpsError, HttpsClient};
use ferry_application::jobs::open_meteo_weather::{
    ModernPacificTimestampParser, OpenMeteoEndpoint, OpenMeteoHourlyPayload,
    OpenMeteoHourlyResponse, OpenMeteoNormalizeError, OpenMeteoPacificOffsetGuess,
    OpenMeteoRequest, OpenMeteoRequestInput, build_open_meteo_request,
    normalize_open_meteo_for_weather_refresh,
};
use hyper::{StatusCode, Uri};
use rustls::RootCertStore;
use serde::Deserialize;
use std::{net::SocketAddr, time::Duration};
use tokio::time::Instant;

const HOST: &str = "api.open-meteo.com";
const MAX_BODY: usize = 1024 * 1024;

/// Build the fixed-authority production client after release startup loaded system roots.
pub(super) fn production_client(roots: RootCertStore) -> Result<HttpsClient, OpenMeteoHttpError> {
    HttpsClient::production_provider(roots, Authority::OpenMeteoForecast)
        .map_err(OpenMeteoHttpError::Transport)
}

/// Preserve the terminal transport or source-projection phase without payload diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum OpenMeteoHttpError {
    Transport(FixtureHttpsError),
    HttpStatus(u16),
    Decode,
    Shape(OpenMeteoNormalizeError),
    Verification,
}

#[derive(Deserialize)]
struct WireHourly {
    cloud_cover: Option<Vec<Option<f64>>>,
    precipitation: Option<Vec<Option<f64>>>,
    temperature_2m: Option<Vec<Option<f64>>>,
    time: Option<Vec<String>>,
    wind_gusts_10m: Option<Vec<Option<f64>>>,
    wind_speed_10m: Option<Vec<Option<f64>>>,
}

#[derive(Deserialize)]
struct WireResponse {
    hourly: Option<WireHourly>,
    latitude: f64,
    longitude: f64,
    timezone: Option<String>,
}

impl From<WireResponse> for OpenMeteoHourlyResponse {
    /// Transfer only the fields consumed by the reviewed source normalizer.
    fn from(response: WireResponse) -> Self {
        Self {
            hourly: response.hourly.map(|hourly| OpenMeteoHourlyPayload {
                cloud_cover: hourly.cloud_cover,
                precipitation: hourly.precipitation,
                temperature_2m: hourly.temperature_2m,
                time: hourly.time,
                wind_gusts_10m: hourly.wind_gusts_10m,
                wind_speed_10m: hourly.wind_speed_10m,
            }),
            latitude: response.latitude,
            longitude: response.longitude,
            timezone: response.timezone,
        }
    }
}

/// Run accepted, HTTP, shape, header, body, and size cases without contacting Open-Meteo.
pub(super) async fn verify_fixture(
    endpoint: SocketAddr,
    roots: RootCertStore,
) -> Result<(), OpenMeteoHttpError> {
    let client = HttpsClient::new(endpoint, roots, Authority::OpenMeteoForecast)
        .map_err(OpenMeteoHttpError::Transport)?;
    let cases = [
        ("2026-01-15", Expected::Records),
        (
            "2026-01-16",
            Expected::Error(OpenMeteoHttpError::HttpStatus(503)),
        ),
        (
            "2026-01-17",
            Expected::Error(OpenMeteoHttpError::Shape(
                OpenMeteoNormalizeError::MissingHourlyVariable("precipitation"),
            )),
        ),
        (
            "2026-01-18",
            Expected::Error(OpenMeteoHttpError::Transport(
                FixtureHttpsError::HeaderTimeout,
            )),
        ),
        (
            "2026-01-19",
            Expected::Error(OpenMeteoHttpError::Transport(
                FixtureHttpsError::BodyTimeout,
            )),
        ),
        (
            "2026-01-20",
            Expected::Error(OpenMeteoHttpError::Transport(FixtureHttpsError::BodyLimit)),
        ),
    ];
    // keep fixture requests serialized so observed order is the provider call order
    for (date, expected) in cases {
        // shorten only intentional timeout cases
        let timeout_ms = if matches!(date, "2026-01-18" | "2026-01-19") {
            300
        } else {
            1_500
        };
        let request = build_open_meteo_request(
            OpenMeteoEndpoint::Forecast,
            OpenMeteoRequestInput {
                end_date: date,
                latitude: 47.6,
                longitude: -122.3,
                start_date: date,
                timeout_ms: Some(timeout_ms),
            },
        );
        let result = fetch(&client, request).await;
        match expected {
            Expected::Records => verify_records(result?)?,
            Expected::Error(error) if result.err() == Some(error) => {}
            Expected::Error(_) => return Err(OpenMeteoHttpError::Verification),
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Expected {
    Records,
    Error(OpenMeteoHttpError),
}

/// Execute one fixed-origin forecast under the typed request's single absolute deadline.
pub(super) async fn fetch(
    client: &HttpsClient,
    request: OpenMeteoRequest,
) -> Result<
    Vec<ferry_application::jobs::weather_forecast_refresh::WeatherForecastRecord>,
    OpenMeteoHttpError,
> {
    fetch_with_offset_guess(client, request, OpenMeteoPacificOffsetGuess::Standard).await
}

/// Execute one production forecast with the current Pacific offset ambiguity hint.
pub(super) async fn fetch_with_offset_guess(
    client: &HttpsClient,
    request: OpenMeteoRequest,
    offset_guess: OpenMeteoPacificOffsetGuess,
) -> Result<
    Vec<ferry_application::jobs::weather_forecast_refresh::WeatherForecastRecord>,
    OpenMeteoHttpError,
> {
    let deadline = Instant::now() + Duration::from_millis(request.timeout_ms);
    let configuration = || OpenMeteoHttpError::Transport(FixtureHttpsError::Configuration);
    let absolute = request.url.parse::<Uri>().map_err(|_| configuration())?;
    // reject all other authority or endpoint selections before touching the network
    if absolute.scheme_str() != Some("https")
        || absolute.authority().map(|value| value.as_str()) != Some(HOST)
        || absolute.path() != "/v1/forecast"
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
        .map_err(OpenMeteoHttpError::Transport)?;
    // surface the actual failed HTTP status without projecting an error page as weather
    if response.status() != StatusCode::OK {
        return Err(OpenMeteoHttpError::HttpStatus(response.status().as_u16()));
    }
    let bytes = response
        .body(MAX_BODY, deadline)
        .await
        .map_err(OpenMeteoHttpError::Transport)?;
    let wire: WireResponse =
        serde_json::from_slice(&bytes).map_err(|_| OpenMeteoHttpError::Decode)?;
    normalize_open_meteo_for_weather_refresh(
        wire.into(),
        &ModernPacificTimestampParser {
            current_offset_guess: offset_guess,
        },
    )
    .map_err(OpenMeteoHttpError::Shape)
}

/// Confirm exact normalized projection, including sparse-array null behavior.
fn verify_records(
    records: Vec<ferry_application::jobs::weather_forecast_refresh::WeatherForecastRecord>,
) -> Result<(), OpenMeteoHttpError> {
    // projection parity guard
    if records.len() != 2
        || records[0].time != 1_768_507_200
        || records[1].time != 1_768_510_800
        || records[0].temperature_c != Some(8.5)
        || records[1].temperature_c.is_some()
        || records[0].cloud_cover_percent != Some(40.0)
        || records[1].cloud_cover_percent.is_some()
        || records[1].precipitation_mm != Some(0.5)
        || records[0].provider != "open-meteo"
        || records[0].timezone.as_deref() != Some("America/Los_Angeles")
    {
        return Err(OpenMeteoHttpError::Verification);
    }
    Ok(())
}
