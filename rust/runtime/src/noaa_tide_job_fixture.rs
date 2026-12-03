//! Exercise the real tide state machine with a physical provider and store in isolation.

use super::{
    fixture_https::{Authority, HttpsClient},
    noaa_tide_https,
    postgres::ReadinessDatabase,
    tide_forecast_sql::Database,
};
use ferry_application::jobs::{
    admin_operation::LeaseOutcome,
    admin_operation_run::AdminOperationRun,
    admitted_tide_forecast_refresh::{
        AdmittedManualTideForecastRefreshSelection, AdmittedTideStationCallback, AdmittedTideStep,
        AdmittedTideTerminalTransition, AdmittedTideWriteCallback,
        CompletedAdmittedTideForecastRefresh, select_admitted_manual_tide_forecast_refresh,
    },
    noaa_tide_provider::{NoaaTideRequestInput, build_noaa_tide_request},
    ownership::SchedulerOwnership,
    tide_forecast_refresh::{
        TideForecastDateRange, TideForecastFailureReason, TideForecastRefreshEffects,
        TideForecastRefreshOptions, TideForecastRefreshProgress, TideForecastRefreshReport,
        TideForecastRefreshStart, TideForecastRefreshState, TideForecastStationToken,
        TideForecastUpsertPolicy, TideForecastWrite, TideForecastWriteToken,
        start_tide_forecast_refresh,
    },
};
use rustls::RootCertStore;
use std::net::SocketAddr;

#[derive(Default)]
struct Effects {
    requests: Vec<Station>,
    upserts: Vec<Write>,
    success: bool,
    failure: bool,
    date_reads: usize,
}

struct Station {
    station: String,
    range: TideForecastDateRange,
    token: TideForecastStationToken,
}

struct Write {
    terminal: String,
    rows: Vec<TideForecastWrite>,
    policy: TideForecastUpsertPolicy,
    token: TideForecastWriteToken,
}

impl TideForecastRefreshEffects for Effects {
    type Error = ();

    /// Fix the same Pacific source clock for both attempts.
    fn now_epoch_seconds(&mut self) -> f64 {
        1_768_507_200.0
    }

    /// Hold the fixture's 16-day inclusive January Pacific date range.
    fn forecast_date_range(&mut self, _: f64, days: u8) -> TideForecastDateRange {
        self.date_reads += 1;
        assert_eq!(days, 16);
        TideForecastDateRange {
            start_date: "2026-01-15".to_owned(),
            end_date: "2026-01-30".to_owned(),
        }
    }

    /// Include one unmapped candidate and two terminals that share the same NOAA station.
    fn terminal_ids(&mut self) -> Vec<String> {
        ["7", "missing", "9"]
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    /// Retain the station token beside the closed provider request description.
    fn start_station_fetch(
        &mut self,
        station_id: &str,
        date_range: &TideForecastDateRange,
        token: TideForecastStationToken,
    ) {
        self.requests.push(Station {
            station: station_id.to_owned(),
            range: date_range.clone(),
            token,
        });
    }

    /// Hold all terminal callbacks before dispatching the independent SQL statements.
    fn start_terminal_write(
        &mut self,
        terminal_id: &str,
        rows: Vec<TideForecastWrite>,
        policy: TideForecastUpsertPolicy,
        token: TideForecastWriteToken,
    ) {
        self.upserts.push(Write {
            terminal: terminal_id.to_owned(),
            rows,
            policy,
            token,
        });
    }

    /// Retain only the grouped success invariant in fixture memory.
    fn report_station_success(
        &mut self,
        station_id: &str,
        terminal_ids: &[String],
        provider_hours: usize,
    ) {
        self.success = station_id == "9447130" && terminal_ids == ["7", "9"] && provider_hours == 2;
    }

    /// Fail the successful-path probe on any station-terminal failure.
    fn report_station_failure(&mut self, _: &str, _: &[String], _: TideForecastFailureReason) {
        self.failure = true;
    }
}

/// Drive a grouped station result into both terminal writes and verify an immediate TTL skip.
async fn run(client: &HttpsClient, store: &Database) -> Result<(), ()> {
    let mut state = TideForecastRefreshState::new();
    let mut effects = Effects::default();
    let options = TideForecastRefreshOptions::default();
    let TideForecastRefreshStart::Running(mut job) =
        start_tide_forecast_refresh(&mut state, options, &mut effects)
    else {
        return Err(());
    };
    let [station]: [Station; 1] = std::mem::take(&mut effects.requests)
        .try_into()
        .map_err(|_| ())?;
    let request = build_noaa_tide_request(NoaaTideRequestInput {
        application: "ferry fyi/test",
        start_date: &station.range.start_date,
        end_date: &station.range.end_date,
        station_id: &station.station,
        timeout_ms: Some(1_500),
    })
    .map_err(|_| ())?;
    let records = noaa_tide_https::fetch(client, &station.station, request)
        .await
        .map_err(|_| ());
    // physical provider settlement must mint exactly two same-generation terminal writes
    if job.complete_station(station.token, records, &mut state, &mut effects)
        != TideForecastRefreshProgress::Running
    {
        return Err(());
    }
    let writes = std::mem::take(&mut effects.upserts);
    let [first, second]: [Write; 2] = writes.try_into().map_err(|_| ())?;
    // overlap the two store promises without returning while either remains unobserved
    let results = futures_util::future::join(
        store.upsert(&first.terminal, &first.rows, first.policy),
        store.upsert(&second.terminal, &second.rows, second.policy),
    )
    .await;
    let first_result = results.0.map(|_| ()).map_err(|_| ());
    let second_result = results.1.map(|_| ()).map_err(|_| ());
    let earlier = job.complete_write(first.token, first_result, &mut state, &mut effects);
    let later = job.complete_write(second.token, second_result, &mut state, &mut effects);
    // both writes must settle before the station refresh can publish its completion
    if earlier != TideForecastRefreshProgress::Running
        || !matches!(
            later,
            TideForecastRefreshProgress::Completed {
                report: TideForecastRefreshReport {
                    records_written: 4,
                    skipped: false
                },
                ..
            }
        )
        || !effects.success
        || effects.failure
    {
        return Err(());
    }
    let repeated = start_tide_forecast_refresh(&mut state, options, &mut effects);
    // a TTL hit may not resample the date range or enqueue another effect
    (matches!(
        repeated,
        TideForecastRefreshStart::Skipped(TideForecastRefreshReport {
            records_written: 0,
            skipped: true,
        })
    ) && effects.date_reads == 1
        && effects.requests.is_empty()
        && effects.upserts.is_empty())
    .then_some(())
    .ok_or(())
}

/// Execute one admitted tide lease through the physical provider and both terminal writes.
pub(super) async fn run_admitted(
    client: &HttpsClient,
    store: &Database,
    scheduler: &SchedulerOwnership,
    run: AdminOperationRun,
) -> Result<CompletedAdmittedTideForecastRefresh, ()> {
    let selection = select_admitted_manual_tide_forecast_refresh(run);
    let AdmittedManualTideForecastRefreshSelection::Accepted(mut body) = selection else {
        return Err(());
    };
    let mut state = TideForecastRefreshState::new();
    let mut effects = Effects::default();
    // the admitted body must start exactly one provider generation
    if body.start(scheduler, &mut state, &mut effects) != AdmittedTideStep::Running {
        return Err(());
    }
    let [station]: [Station; 1] = std::mem::take(&mut effects.requests)
        .try_into()
        .map_err(|_| ())?;
    let request = build_noaa_tide_request(NoaaTideRequestInput {
        application: "ferry fyi/test",
        start_date: &station.range.start_date,
        end_date: &station.range.end_date,
        station_id: &station.station,
        timeout_ms: Some(1_500),
    })
    .map_err(|_| ())?;
    let records = noaa_tide_https::fetch(client, &station.station, request)
        .await
        .map_err(|_| ());
    // owner and lease admission are revalidated before any database write is started
    if !matches!(
        body.complete_station(scheduler, station.token, records, &mut state, &mut effects,),
        AdmittedTideStationCallback::Accepted(AdmittedTideStep::Running)
    ) {
        return Err(());
    }
    let writes = std::mem::take(&mut effects.upserts);
    let [first, second]: [Write; 2] = writes.try_into().map_err(|_| ())?;
    // the two already-admitted SQL operations may overlap but both results are observed once
    let results = futures_util::future::join(
        store.upsert(&first.terminal, &first.rows, first.policy),
        store.upsert(&second.terminal, &second.rows, second.policy),
    )
    .await;
    let first_result = results.0.map(|_| ()).map_err(|_| ());
    let second_result = results.1.map(|_| ()).map_err(|_| ());
    if !matches!(
        body.complete_write(
            scheduler,
            first.token,
            first_result,
            &mut state,
            &mut effects,
        ),
        AdmittedTideWriteCallback::Accepted(AdmittedTideStep::Running)
    ) {
        return Err(());
    }
    let expected = TideForecastRefreshReport {
        records_written: 4,
        skipped: false,
    };
    // the final write owns completion and closes all later effect admission
    if !matches!(
        body.complete_write(
            scheduler,
            second.token,
            second_result,
            &mut state,
            &mut effects,
        ),
        AdmittedTideWriteCallback::Accepted(AdmittedTideStep::Completed(report))
            if report == expected
    ) || !effects.success
        || effects.failure
        || effects.date_reads != 1
    {
        return Err(());
    }
    match body.into_terminal() {
        AdmittedTideTerminalTransition::Ready(completed)
            if completed.outcome() == LeaseOutcome::Succeeded
                && completed.report() == Some(expected) =>
        {
            Ok(completed)
        }
        _ => Err(()),
    }
}

/// Prove a previously admitted run cannot emit its first provider request after authority loss.
pub(super) fn reject_before_fetch(
    scheduler: &SchedulerOwnership,
    run: AdminOperationRun,
) -> Result<CompletedAdmittedTideForecastRefresh, ()> {
    let selection = select_admitted_manual_tide_forecast_refresh(run);
    let AdmittedManualTideForecastRefreshSelection::Accepted(mut body) = selection else {
        return Err(());
    };
    let mut state = TideForecastRefreshState::new();
    let mut effects = Effects::default();
    // closed owner or lease admission must fail before the source asks for a station fetch
    if !matches!(
        body.start(scheduler, &mut state, &mut effects),
        AdmittedTideStep::Failed(_)
    ) || !effects.requests.is_empty()
        || !effects.upserts.is_empty()
        || effects.date_reads != 0
    {
        return Err(());
    }
    match body.into_terminal() {
        AdmittedTideTerminalTransition::Ready(completed)
            if completed.outcome() == LeaseOutcome::Failed =>
        {
            Ok(completed)
        }
        _ => Err(()),
    }
}

/// Build the same verified loopback client and physical tide store for scheduler dispatch.
pub(super) fn admitted_ports(
    endpoint: SocketAddr,
    roots: RootCertStore,
    database: &ReadinessDatabase,
) -> Result<(HttpsClient, Database), ()> {
    database.require_fixture().map_err(|_| ())?;
    let client = HttpsClient::new(endpoint, roots, Authority::NoaaCoops).map_err(|_| ())?;
    Ok((client, Database::new(database)))
}

/// Restrict the one-shot adapter to verified loopback and the disposable schema marker.
pub(super) async fn verify(
    endpoint: SocketAddr,
    roots: RootCertStore,
    database: &ReadinessDatabase,
) -> Result<(), ()> {
    database.require_fixture().map_err(|_| ())?;
    let client = HttpsClient::new(endpoint, roots, Authority::NoaaCoops).map_err(|_| ())?;
    let store = Database::new(database);
    let result = run(&client, &store).await;
    store.close().await;
    result
}
