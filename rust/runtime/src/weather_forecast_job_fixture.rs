//! Exercise the real weather refresh through paired loopback and PostgreSQL fixtures.

use super::{
    fixture_https::{Authority, HttpsClient},
    open_meteo_https,
    postgres::ReadinessDatabase,
    weather_forecast_sql::Database,
};
use ferry_application::jobs::{
    open_meteo_weather::{OpenMeteoEndpoint, OpenMeteoRequestInput, build_open_meteo_request},
    weather_forecast_refresh::{
        WeatherForecastDateRange, WeatherForecastFailureReason, WeatherForecastFetchToken,
        WeatherForecastRefreshEffects, WeatherForecastRefreshOptions,
        WeatherForecastRefreshProgress, WeatherForecastRefreshReport, WeatherForecastRefreshStart,
        WeatherForecastRefreshState, WeatherForecastTerminal, WeatherForecastUpsertPolicy,
        WeatherForecastWrite, WeatherForecastWriteToken, start_weather_forecast_refresh,
    },
};
use rustls::RootCertStore;
use std::net::SocketAddr;

#[derive(Default)]
struct Effects {
    fetch: Option<Fetch>,
    write: Option<Write>,
    reported_hours: Option<usize>,
    date_calls: usize,
    invalid: bool,
}

struct Fetch {
    terminal: WeatherForecastTerminal,
    range: WeatherForecastDateRange,
    token: WeatherForecastFetchToken,
}

struct Write {
    terminal: String,
    rows: Vec<WeatherForecastWrite>,
    policy: WeatherForecastUpsertPolicy,
    token: WeatherForecastWriteToken,
}

impl WeatherForecastRefreshEffects for Effects {
    type Error = ();

    /// Give both refresh attempts the same source epoch and therefore the same TTL window.
    fn now_epoch_seconds(&mut self) -> f64 {
        1_768_507_200.0
    }

    /// Capture the canonical inclusive 16-day Pacific fixture range.
    fn forecast_date_range(&mut self, _: f64, days: u8) -> WeatherForecastDateRange {
        self.invalid |= days != 16;
        self.date_calls += 1;
        WeatherForecastDateRange {
            start_date: "2026-01-15".to_owned(),
            end_date: "2026-01-30".to_owned(),
        }
    }

    /// Give the refresh one fixed terminal without touching live model state.
    fn terminals(&mut self) -> Vec<WeatherForecastTerminal> {
        vec![WeatherForecastTerminal {
            id: "7".to_owned(),
            latitude: 47.6,
            longitude: -122.3,
        }]
    }

    /// Capture exactly one typed provider callback and retain its generation token.
    fn start_terminal_fetch(
        &mut self,
        terminal: &WeatherForecastTerminal,
        range: &WeatherForecastDateRange,
        token: WeatherForecastFetchToken,
    ) {
        self.invalid |= self
            .fetch
            .replace(Fetch {
                terminal: terminal.clone(),
                range: range.clone(),
                token,
            })
            .is_some();
    }

    /// Hold the exact typed forecast rows until the physical store settles.
    fn start_terminal_write(
        &mut self,
        terminal: &str,
        rows: Vec<WeatherForecastWrite>,
        policy: WeatherForecastUpsertPolicy,
        token: WeatherForecastWriteToken,
    ) {
        self.invalid |= self
            .write
            .replace(Write {
                terminal: terminal.to_owned(),
                rows,
                policy,
                token,
            })
            .is_some();
    }

    /// Observe the same normalized hours that the source uses for diagnostics.
    fn report_terminal_success(&mut self, terminal: &str, hours: usize) {
        self.invalid |= terminal != "7" || self.reported_hours.replace(hours).is_some();
    }

    /// Mark any terminal failure without retaining provider or database payloads.
    fn report_terminal_failure(&mut self, _: &str, _: WeatherForecastFailureReason) {
        self.invalid = true;
    }
}

/// Settle one exact provider and SQL generation before proving the existing TTL skip.
async fn run(client: &HttpsClient, store: &Database) -> Result<(), ()> {
    let mut state = WeatherForecastRefreshState::default();
    let mut effects = Effects::default();
    let options = WeatherForecastRefreshOptions::default();
    let WeatherForecastRefreshStart::Running(mut job) =
        start_weather_forecast_refresh(&mut state, options, &mut effects)
    else {
        return Err(());
    };
    let fetch = effects.fetch.take().ok_or(())?;
    let request = build_open_meteo_request(
        OpenMeteoEndpoint::Forecast,
        OpenMeteoRequestInput {
            end_date: &fetch.range.end_date,
            latitude: fetch.terminal.latitude,
            longitude: fetch.terminal.longitude,
            start_date: &fetch.range.start_date,
            timeout_ms: Some(1_500),
        },
    );
    let records = open_meteo_https::fetch(client, request)
        .await
        .map_err(|_| ());
    // start a SQL write only after the typed provider callback accepts the result
    if job.complete_fetch(fetch.token, records, &mut state, &mut effects)
        != WeatherForecastRefreshProgress::Running
    {
        return Err(());
    }
    let write = effects.write.take().ok_or(())?;
    let outcome = store
        .upsert(&write.terminal, &write.rows, write.policy)
        .await
        .map(|_| ())
        .map_err(|_| ());
    let expected = WeatherForecastRefreshReport {
        records_written: 2,
        skipped: false,
    };
    // observe the physical result before checking the next refresh's admission
    if job.complete_write(write.token, outcome, &mut state, &mut effects)
        != WeatherForecastRefreshProgress::Completed(expected)
        || effects.reported_hours != Some(2)
    {
        return Err(());
    }
    let repeated = start_weather_forecast_refresh(&mut state, options, &mut effects);
    (matches!(
        repeated,
        WeatherForecastRefreshStart::Skipped(WeatherForecastRefreshReport {
            records_written: 0,
            skipped: true,
        })
    ) && effects.fetch.is_none()
        && effects.write.is_none()
        && effects.date_calls == 1
        && !effects.invalid)
        .then_some(())
        .ok_or(())
}

/// Prove weather persistence without registering a live scheduler or network authority.
pub(super) async fn verify(
    endpoint: SocketAddr,
    roots: RootCertStore,
    database: &ReadinessDatabase,
) -> Result<(), ()> {
    database.require_fixture().map_err(|_| ())?;
    let client = HttpsClient::new(endpoint, roots, Authority::OpenMeteoForecast).map_err(|_| ())?;
    let store = Database::new(database);
    let result = run(&client, &store).await;
    store.close().await;
    result
}
