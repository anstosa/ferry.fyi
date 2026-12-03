//! Bind Washington holiday year buckets to fixed, verified, bounded Nager HTTPS.

use super::fixture_https::{Authority, HttpsClient};
use ferry_application::jobs::{
    forecast_holiday_acquisition::{
        ForecastHolidayFetchFailure, ForecastHolidayFetchRequest, ForecastHolidayFetchSettlement,
        ForecastHolidayPending, ForecastHolidayReadPort, decode_forecast_holiday_http,
    },
    forecast_holiday_provider_response::{
        ForecastHolidayJsonValue, normalize_forecast_holiday_provider_response,
    },
    forecast_holiday_years::ForecastHolidayYear,
};
use futures_util::{StreamExt, stream::FuturesUnordered};
use hyper::Uri;
use rustls::RootCertStore;
use serde_json::Value;
use std::{fmt, io, net::SocketAddr, time::Duration};
use tokio::{
    sync::{Mutex, oneshot},
    time::Instant,
};

const ORIGIN: &str = "https://date.nager.at";
const RESOURCE: &str = "/api/v3/PublicHolidays";
const TIME_LIMIT: Duration = Duration::from_secs(10);
const BODY_LIMIT: usize = 512 * 1024;

#[derive(Clone, Copy, Debug)]
pub(super) enum Error {
    Scope,
    Transport,
    Decode,
    Retired,
}

impl fmt::Display for Error {
    /// Never include the provider URL, body, credential or TLS diagnostic.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Scope => "Holiday request outside its authorized scope",
            Self::Transport => "Holiday request failed",
            Self::Decode => "Holiday response could not be decoded",
            Self::Retired => "Holiday request was retired",
        })
    }
}

type Response = Result<ForecastHolidayJsonValue, ForecastHolidayFetchFailure<Error>>;
pub(super) type Pending = Mutex<oneshot::Receiver<Response>>;

#[derive(Clone)]
pub(super) struct Transport(HttpsClient);

impl Transport {
    /// Connect only to the TypeScript source's Nager holiday origin.
    pub(super) fn production(roots: RootCertStore) -> io::Result<Self> {
        HttpsClient::production_holidays(roots)
            .map(Self)
            .map_err(|_| invalid_configuration())
    }

    /// Pin the original hostname to a separately configured loopback fixture.
    pub(super) fn fixture(roots: RootCertStore, endpoint: SocketAddr) -> io::Result<Self> {
        HttpsClient::new(endpoint, roots, Authority::NagerHolidays)
            .map(Self)
            .map_err(|_| invalid_configuration())
    }
}

impl ForecastHolidayReadPort for Transport {
    type Error = Error;
    type Pending = Pending;

    /// Retain each admitted miss independently until the source observes its first settle.
    fn start_holiday_fetch(&mut self, request: ForecastHolidayFetchRequest) -> Pending {
        let (send, receive) = oneshot::channel();
        let source = self.0.clone();
        tokio::spawn(async move {
            let _ = send.send(read(&source, request).await);
        });
        Mutex::new(receive)
    }

    /// Select only a response that actually became ready without restarting unrelated work.
    async fn observe_first_holiday_fetch<'a>(
        &'a mut self,
        pending: &'a [ForecastHolidayPending<'a, Pending>],
    ) -> ForecastHolidayFetchSettlement<Error> {
        let mut replies: FuturesUnordered<_> = pending
            .iter()
            .enumerate()
            .map(|(pending_index, cell)| async move {
                let mut receiver = cell.handle.lock().await;
                let response = (&mut *receiver)
                    .await
                    .unwrap_or(Err(ForecastHolidayFetchFailure::Transport(Error::Retired)));
                ForecastHolidayFetchSettlement {
                    pending_index,
                    response,
                }
            })
            .collect();
        replies
            .next()
            .await
            .unwrap_or(ForecastHolidayFetchSettlement {
                pending_index: 0,
                response: Err(ForecastHolidayFetchFailure::Transport(Error::Retired)),
            })
    }

    /// Keep the original warning scope and a sanitized failure category.
    fn warn_holiday_fetch_failure(
        &mut self,
        year: ForecastHolidayYear,
        error: &ForecastHolidayFetchFailure<Error>,
    ) {
        eprintln!(
            "Washington forecast holidays unavailable ({year:?}): {}",
            error.source_message()
        );
    }
}

/// Validate the redundant requested URL against the same exact source year before HTTPS.
async fn read(source: &HttpsClient, request: ForecastHolidayFetchRequest) -> Response {
    let year = match request.year {
        ForecastHolidayYear::Calendar(value) => value.to_string(),
        ForecastHolidayYear::Invalid => "NaN".to_owned(),
    };
    let target = format!("{RESOURCE}/{year}/US");
    if request.url != format!("{ORIGIN}{target}") {
        return Err(ForecastHolidayFetchFailure::Transport(Error::Scope));
    }
    let target = target
        .parse::<Uri>()
        .map_err(|_| ForecastHolidayFetchFailure::Transport(Error::Scope))?;
    let deadline = Instant::now() + TIME_LIMIT;
    let response = source
        .get(target, "application/json", deadline)
        .await
        .map_err(|_| ForecastHolidayFetchFailure::Transport(Error::Transport))?;
    decode_forecast_holiday_http(response.status().as_u16(), || async {
        let body = response
            .body(BODY_LIMIT, deadline)
            .await
            .map_err(|_| Error::Decode)?;
        serde_json::from_slice(&body)
            .map(source_json)
            .map_err(|_| Error::Decode)
    })
    .await
}

/// Convert the verified response to inert source JSON before checking holiday rules.
fn source_json(json: Value) -> ForecastHolidayJsonValue {
    match json {
        Value::Null => ForecastHolidayJsonValue::Null,
        Value::Bool(value) => ForecastHolidayJsonValue::Bool(value),
        Value::Number(value) => {
            ForecastHolidayJsonValue::Number(value.as_f64().unwrap_or(f64::NAN))
        }
        Value::String(value) => ForecastHolidayJsonValue::String(value),
        Value::Array(values) => {
            ForecastHolidayJsonValue::Array(values.into_iter().map(source_json).collect())
        }
        Value::Object(fields) => ForecastHolidayJsonValue::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key, source_json(value)))
                .collect(),
        ),
    }
}

/// Check actual TLS acquisition and the existing holiday semantic projector together.
pub(super) async fn verify(transport: Transport) -> io::Result<()> {
    let scope = |year| ForecastHolidayFetchRequest {
        year: ForecastHolidayYear::Calendar(year),
        url: format!("{ORIGIN}{RESOURCE}/{year}/US"),
    };
    let response = read(&transport.0, scope(2026))
        .await
        .map_err(|_| invalid_configuration())?;
    let dates =
        normalize_forecast_holiday_provider_response(ForecastHolidayYear::Calendar(2026), response)
            .map_err(|_| invalid_configuration())?;
    let mut dates: Vec<_> = dates
        .into_iter()
        .map(|date| (date.year(), date.month(), date.day()))
        .collect();
    dates.sort_unstable();
    if dates != [(2026, 7, 3), (2026, 7, 4), (2026, 8, 1)]
        || !matches!(
            read(&transport.0, scope(2027)).await,
            Err(ForecastHolidayFetchFailure::HttpStatus(429))
        )
        || !matches!(
            read(
                &transport.0,
                ForecastHolidayFetchRequest {
                    year: ForecastHolidayYear::Calendar(2026),
                    url: "https://other.invalid/".to_owned(),
                }
            )
            .await,
            Err(ForecastHolidayFetchFailure::Transport(Error::Scope))
        )
    {
        return Err(io::Error::other(
            "disposable forecast holiday evidence mismatch",
        ));
    }
    Ok(())
}

/// Keep initialization errors free of network addresses and secrets.
fn invalid_configuration() -> io::Error {
    io::Error::other("invalid forecast holiday transport configuration")
}
