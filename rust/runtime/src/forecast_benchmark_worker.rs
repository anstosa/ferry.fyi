//! Drive the production forecast worker with fixed, disposable benchmark inputs.

use super::{
    forecast_compute_fixture, forecast_holiday_https, forecast_runtime, postgres::ReadinessDatabase,
};
use ferry_application::{
    contract::{Crossing, Schedule, Slot},
    jobs::{
        forecast_capacity_reporting::CapacityReportingGate,
        forecast_estimate_async_custody::{
            ForecastEstimateAsyncClock, ForecastEstimateAsyncState, ForecastEstimateAsyncTerminal,
        },
        forecast_exact_async_custody::{
            ExactForecastAsyncObservation, ExactForecastLiveSchedule,
            ExactForecastLiveScheduleHandle,
        },
        forecast_historical_sample_weight::ForecastWeightTerminalLocation,
        forecast_postgres_exact_admission::{
            ExactPostgresForecastAdmission, ExactPostgresForecastDetail,
            admit_exact_postgres_forecast, finish_exact_postgres_forecast,
        },
        forecast_schedule_slot_mode::ForecastScheduleDemandShockMode,
        forecast_worker_input::{
            ForecastCapacityReportingStartedAtObservation, ForecastWorkerCrossingIdentity,
            ForecastWorkerPrivateCrossingObservation, ForecastWorkerPrivateCrossingPort,
            ForecastWorkerRawRouteId,
        },
    },
};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    time::Instant,
};

const AS_OF: f64 = 1_794_859_200.0;
const FIRST_SAILING: f64 = 1_794_920_400.0;
const ROUTES: [(i32, i32); 4] = [(5, 14), (14, 5), (1, 10), (10, 1)];
const SAILINGS: usize = 12;

struct Inputs;

impl ForecastEstimateAsyncClock for Inputs {
    /// Set both workers' forecast clock to the same fixture time.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        (AS_OF * 1000.0) as i64
    }
}

impl ForecastWorkerPrivateCrossingPort for Inputs {
    /// Match the Node fixture's numeric live ids and reporting start.
    fn observe_private_crossing(
        &mut self,
        identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        let (departure, arrival) = ROUTES[identity.schedule_index];
        ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(arrival),
            departure_id: ForecastWorkerRawRouteId::Int4(departure),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Number(
                AS_OF - 7200.0,
            ),
        }
    }
}

/// Build a detached copy of each route's 12 future sailings.
fn schedules() -> Vec<ExactForecastLiveScheduleHandle> {
    ROUTES
        .iter()
        .enumerate()
        .map(|(route, &(departure, arrival))| {
            let departure = departure.to_string();
            let arrival = arrival.to_string();
            let slots = (0..SAILINGS)
                .map(|index| {
                    let time = FIRST_SAILING + index as f64 * 5400.0 + route as f64 * 600.0;
                    Slot {
                        time,
                        allows_passengers: true,
                        allows_vehicles: true,
                        arrival_time: None,
                        cancellation_reason: None,
                        estimate: None,
                        has_passed: false,
                        mate_id: arrival.clone(),
                        vessel: forecast_compute_fixture::vessel(),
                        vessel_position: None,
                        tide: None,
                        weather: None,
                        wuid: format!("{route}-{index}"),
                        crossing: Some(Crossing {
                            arrival_id: arrival.clone(),
                            departure_id: departure.clone(),
                            departure_time: time,
                            departure_delta: None,
                            drive_up_capacity: 50.0,
                            reservable_capacity: 20.0,
                            total_capacity: 100.0,
                            has_drive_up: true,
                            has_reservations: true,
                            is_cancelled: false,
                            capacity_report_updated_at: Some(Some(AS_OF - 600.0)),
                            vessel_id: None,
                            vessel_name: None,
                        }),
                    }
                })
                .collect();
            ExactForecastLiveScheduleHandle::new(ExactForecastLiveSchedule {
                schedule: Schedule {
                    date: "2026-11-17".to_owned(),
                    key: format!("{departure}-{arrival}"),
                    valid_range: None,
                    slots,
                    terminal_id: departure,
                    mate_id: arrival,
                    source_updated_at: Some(Some(AS_OF)),
                },
                forecast_source_updated_at: None,
            })
        })
        .collect()
}

/// Use the same canonical terminal metadata as the Node source owner.
fn locations() -> io::Result<Vec<(String, ForecastWeightTerminalLocation)>> {
    let seed: Value = serde_json::from_str(include_str!("../../../shared/data/wsf-core.json"))?;
    let overrides: Value =
        serde_json::from_str(include_str!("../../../shared/data/terminals.json"))?;
    [5, 14, 1, 10]
        .into_iter()
        .map(|id| {
            let id = id.to_string();
            let location = overrides[&id]
                .get("location")
                .unwrap_or(&seed["terminals"][&id]["location"]);
            let get = |key| {
                location[key]
                    .as_f64()
                    .ok_or_else(|| io::Error::other("fixture terminal location"))
            };
            Ok((
                id,
                ForecastWeightTerminalLocation {
                    latitude: get("latitude")?,
                    longitude: get("longitude")?,
                },
            ))
        })
        .collect()
}

/// Project observable forecasts outside the timed section for parity verification.
fn projection(live: &ExactForecastLiveScheduleHandle) -> io::Result<Vec<Value>> {
    live.read(|model| model.schedule.slots.iter().map(|slot| {
        let estimate = slot.estimate.as_ref().ok_or_else(|| io::Error::other("fixture estimate missing"))?;
        Ok(json!({
            "time": slot.time,
            "confidence": estimate.confidence.map(|value| value.as_str()),
            "driveUpCapacity": estimate.drive_up_capacity,
            "reservableCapacity": estimate.reservable_capacity,
            "fullProbability": estimate.full_probability,
            "fullRisk": estimate.full_risk.map(|value| value.as_str()),
            "routeClass": estimate.route_class.map(|value| value.as_str()),
            "sampleSize": estimate.sample_size,
            "source": estimate.source.map(|value| value.as_str()),
            "factors": estimate.factors.as_ref().map(|factors| factors.iter().map(|factor| {
                json!({"detail": factor.detail, "impact":factor.impact.as_str(), "label":factor.label})
            }).collect::<Vec<_>>()),
        }))
    }).collect())
}

/// Accept one bounded run command at a time using persistent, warm provider and database ports.
pub(super) async fn run(
    database: &ReadinessDatabase,
    holidays: forecast_holiday_https::Transport,
) -> io::Result<()> {
    database.verify_fixture().await?;
    let runtime = forecast_runtime::Runtime::with_transport(
        database,
        holidays,
        ForecastScheduleDemandShockMode::Shadow,
        CapacityReportingGate::On,
    );
    let terminals = locations()?;
    if !runtime.activate_admission() {
        return Err(io::Error::other("forecast benchmark activation"));
    }
    println!("ready");
    for (index, line) in io::stdin().lock().lines().enumerate() {
        let line = line?;
        if line != "run" || index >= 128 {
            return Err(io::Error::other("invalid forecast benchmark request"));
        }
        let live = schedules();
        let mut state = ForecastEstimateAsyncState::new();
        let ExactPostgresForecastAdmission::Held { work, owner, .. } =
            admit_exact_postgres_forecast(&mut state, &live, &mut Inputs, &mut Inputs)
        else {
            return Err(io::Error::other("forecast benchmark admission"));
        };
        let start = Instant::now();
        let completed = runtime
            .run_at(work, terminals.clone(), AS_OF * 1000.0)
            .await;
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let report = finish_exact_postgres_forecast(&mut state, owner, completed)
            .map_err(|_| io::Error::other("forecast benchmark completion"))?;
        if !matches!(
            report.observation,
            ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Completed {
                stamped_schedules: 4
            })
        ) {
            let reason = match report.detail {
                ExactPostgresForecastDetail::Telemetry(_) => {
                    "unexpected forecast receipt".to_owned()
                }
                ExactPostgresForecastDetail::WorkerError(error) => format!("{error:?}"),
            };
            return Err(io::Error::other(format!(
                "forecast benchmark failed: {reason}"
            )));
        }
        let outputs = live
            .iter()
            .map(projection)
            .collect::<io::Result<Vec<_>>>()?;
        println!("{}", json!({"ms": ms, "forecasts": outputs}));
        io::stdout().flush()?;
    }
    runtime.close().await;
    Ok(())
}
