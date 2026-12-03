//! Composed WSF provider reconciliation into the owned public schedule cache.

use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use crate::{
    contract::Vessel,
    jobs::{
        forecast_live_crossing::LiveCrossingValue,
        forecast_postgres_crossing::ForecastPostgresCrossingRow,
        forecast_postgres_query::ForecastPostgresBind,
        forecast_worker_input::{
            ForecastCapacityReportingStartedAtObservation,
            ForecastWorkerPrivateCrossingObservation, ForecastWorkerRawRouteId,
        },
        wsf_owned_schedule_crossing::WsfOwnedScheduleCrossing,
        wsf_schedule_pair_refresh::{
            WsfScheduleCrossingEvent, WsfScheduleCrossingToken, WsfScheduleLoadingRule,
            WsfSchedulePairData, WsfSchedulePairEffects, WsfSchedulePairSlot, WsfSchedulePairStart,
            WsfScheduleResponse, WsfScheduleTime, WsfTerminalSchedule, start_wsf_schedule_pair,
        },
        wsf_schedule_provider_postgres::{
            WsfScheduleProviderPostgresError, WsfScheduleProviderPostgresQuery,
            WsfScheduleProviderPostgresStart, WsfScheduleProviderPostgresTransport,
            finish_wsf_schedule_provider_postgres_lookup,
            start_wsf_schedule_provider_postgres_lookup,
        },
        wsf_schedule_tidal_merge::{
            WsfScheduleTidalMergePort, WsfTidalCancellation,
            merge_wsf_owned_schedule_tidal_cancellations,
        },
    },
};

use super::WsfPublicScheduleCache;

#[derive(Default)]
struct Effects {
    clock_samples: usize,
    response: Option<WsfScheduleResponse>,
    starts: Vec<WsfScheduleProviderPostgresStart<usize, &'static str>>,
    transport: Transport,
}

#[derive(Default)]
struct Transport {
    queries: Vec<WsfScheduleProviderPostgresQuery>,
    reject_starts: bool,
    replies: Vec<Option<Result<Option<ForecastPostgresCrossingRow>, &'static str>>>,
}

impl WsfScheduleProviderPostgresTransport for Transport {
    type Pending = usize;
    type Error = &'static str;

    /// Retain each query and identify its independently finishable response.
    fn start_wsf_schedule_crossing(
        &mut self,
        query: WsfScheduleProviderPostgresQuery,
    ) -> Result<Self::Pending, Self::Error> {
        // represent a synchronous driver submission failure as this token's rejection
        if self.reject_starts {
            return Err("start rejected");
        }
        let handle = self.queries.len();
        self.queries.push(query);
        Ok(handle)
    }

    /// Complete exactly the requested inert handle without contacting PostgreSQL.
    fn finish_wsf_schedule_crossing<'a>(
        &'a mut self,
        pending: Self::Pending,
    ) -> impl Future<Output = Result<Option<ForecastPostgresCrossingRow>, Self::Error>> + 'a
    where
        Self::Pending: 'a,
    {
        ready(
            self.replies[pending]
                .take()
                .expect("each fixture lookup completes once"),
        )
    }
}

/// Poll one immediately-ready fixture without adding an executor dependency.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    // the inert transport has no pending external state
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("inert WSF PostgreSQL fixture cannot suspend"),
    }
}

impl WsfSchedulePairEffects for Effects {
    type Crossing = WsfOwnedScheduleCrossing;
    type Error = WsfScheduleProviderPostgresError<&'static str>;
    type Schedule = ();
    type Vessel = Vessel;

    /// Return the single inert provider response owned by this fixture.
    fn fetch_schedule(
        &mut self,
        _terminal_id: &str,
        _mate_id: &str,
        _date: &str,
    ) -> Result<Option<WsfScheduleResponse>, Self::Error> {
        Ok(self.response.take())
    }

    /// Retain every lookup token so callbacks can settle out of provider order.
    fn start_crossing_lookup(
        &mut self,
        _time_index: usize,
        terminal_id: &str,
        mate_id: &str,
        departure_time: f64,
        token: WsfScheduleCrossingToken,
    ) {
        self.starts
            .push(start_wsf_schedule_provider_postgres_lookup(
                &mut self.transport,
                terminal_id,
                mate_id,
                departure_time,
                token,
            ));
    }

    /// Read the nullable vessel identity from the public half of the same row.
    fn crossing_vessel_id<'a>(&mut self, crossing: &'a Self::Crossing) -> Option<&'a str> {
        crossing
            .public()
            .vessel_id
            .as_ref()
            .and_then(Option::as_deref)
    }

    /// Read the nullable vessel name from the public half of the same row.
    fn crossing_vessel_name<'a>(&mut self, crossing: &'a Self::Crossing) -> Option<&'a str> {
        crossing
            .public()
            .vessel_name
            .as_ref()
            .and_then(Option::as_deref)
    }

    /// Leave this fixture on the provider's partial-vessel fallback path.
    fn cached_vessel(&mut self, _vessel_id: &str) -> Option<Self::Vessel> {
        None
    }

    /// Supply the arrival fallback without contacting route configuration.
    fn route_crossing_time_minutes(&mut self, _terminal_id: &str, _mate_id: &str) -> Option<f64> {
        Some(35.0)
    }

    /// Count each source-clock sample and return a distinguishable value.
    fn local_now_seconds(&mut self) -> f64 {
        self.clock_samples += 1;
        1_000.0 + self.clock_samples as f64
    }

    /// Format a deterministic weekly sailing identifier for each provider time.
    fn format_wuid(&mut self, departure_time: f64) -> String {
        format!("wuid-{departure_time:.0}")
    }

    /// Apply the production typed tidal merge before owned cache publication.
    fn merge_tidal_cancellations(
        &mut self,
        _date: &str,
        terminal_id: &str,
        mate_id: &str,
        slots: Vec<WsfSchedulePairSlot<Self::Crossing, Self::Vessel>>,
    ) -> Vec<WsfSchedulePairSlot<Self::Crossing, Self::Vessel>> {
        merge_wsf_owned_schedule_tidal_cancellations(
            slots,
            &[tidal_cancellation()],
            terminal_id,
            mate_id,
            self,
        )
    }

    /// Keep legacy persistence outside this ready-cache fixture.
    fn get_or_create_schedule(
        &mut self,
        _key: &str,
        _data: &WsfSchedulePairData<Self::Crossing, Self::Vessel>,
    ) -> Result<(Self::Schedule, bool), Self::Error> {
        panic!("owned ready publication must not call legacy get-or-create")
    }

    /// Keep legacy update outside this ready-cache fixture.
    fn update_existing_schedule(
        &mut self,
        _schedule: &mut Self::Schedule,
        _data: &WsfSchedulePairData<Self::Crossing, Self::Vessel>,
    ) -> Result<(), Self::Error> {
        panic!("owned ready publication must not call legacy update")
    }

    /// Keep legacy save outside this ready-cache fixture.
    fn save_schedule(&mut self, _schedule: &mut Self::Schedule) -> Result<(), Self::Error> {
        panic!("owned ready publication must not call legacy save")
    }
}

impl WsfScheduleTidalMergePort for Effects {
    /// Keep tidal vessel ID lookup on the partial fallback path.
    fn cached_vessel_by_id(&mut self, _vessel_id: &str) -> Option<Vessel> {
        None
    }

    /// Return no name-matched tidal vessels for this fixture.
    fn cached_vessels_in_value_order(&mut self) -> Vec<Vessel> {
        Vec::new()
    }

    /// Reuse the exact route fallback configured for provider slots.
    fn route_crossing_time_minutes(&mut self, terminal_id: &str, mate_id: &str) -> Option<f64> {
        WsfSchedulePairEffects::route_crossing_time_minutes(self, terminal_id, mate_id)
    }

    /// Reuse the source clock if an inserted tidal slot requires it.
    fn local_now_seconds(&mut self) -> f64 {
        WsfSchedulePairEffects::local_now_seconds(self)
    }

    /// Reuse provider WUID formatting if an inserted tidal slot requires it.
    fn format_wuid(&mut self, departure_time: f64) -> String {
        WsfSchedulePairEffects::format_wuid(self, departure_time)
    }
}

/// Build two provider sailings whose callbacks can settle out of order.
fn response() -> WsfScheduleResponse {
    WsfScheduleResponse {
        terminal_combos: vec![WsfTerminalSchedule {
            times: vec![
                WsfScheduleTime {
                    arriving_time: None,
                    departing_time: "/Date(100000-0000)/".to_owned(),
                    loading_rule: WsfScheduleLoadingRule::Both,
                    vessel_id: 1,
                    vessel_name: Some("True row".to_owned()),
                    vessel_position: Some(1.0),
                },
                WsfScheduleTime {
                    arriving_time: None,
                    departing_time: "/Date(200000-0000)/".to_owned(),
                    loading_rule: WsfScheduleLoadingRule::Both,
                    vessel_id: 2,
                    vessel_name: Some("Tidal target".to_owned()),
                    vessel_position: Some(2.0),
                },
            ],
        }],
    }
}

/// Build one bounded PostgreSQL row returned by the inert transport.
fn crossing_row(departure_time: i32, reporting_started_at: i32) -> ForecastPostgresCrossingRow {
    ForecastPostgresCrossingRow {
        id: departure_time,
        arrival_id: Some(11),
        departure_delta: None,
        departure_id: Some(17),
        departure_time: Some(departure_time),
        drive_up_capacity: Some(10),
        capacity_report_updated_at: None,
        capacity_reporting_started_at: Some(reporting_started_at),
        has_drive_up: Some(true),
        has_reservations: Some(false),
        is_cancelled: Some(false),
        reservable_capacity: Some(0),
        total_capacity: Some(100),
        vessel_id: None,
        vessel_name: None,
    }
}

/// Author the existing-time cancellation applied by the production tidal merge.
fn tidal_cancellation() -> WsfTidalCancellation {
    WsfTidalCancellation {
        arrival_id: "11".to_owned(),
        departure_id: "17".to_owned(),
        departure_time: 200.0,
        vessel_id: None,
        vessel_name: None,
        vessel_position: None,
    }
}

/// Prove the real provider barrier publishes private observations in final tidal slot order.
#[test]
fn provider_rows_publish_their_same_row_private_observations() {
    let mut effects = Effects {
        response: Some(response()),
        transport: Transport {
            replies: vec![
                Some(Ok(Some(crossing_row(100, 11)))),
                Some(Ok(Some(crossing_row(200, 22)))),
            ],
            ..Transport::default()
        },
        ..Effects::default()
    };
    let WsfSchedulePairStart::Running(mut running) =
        start_wsf_schedule_pair("17", "11", "2026-11-24", None, &mut effects)
            .expect("infallible fixture starts")
    else {
        panic!("two provider times must start their crossing lookups")
    };
    assert_eq!(effects.transport.queries.len(), 2);
    assert_eq!(
        effects
            .transport
            .queries
            .iter()
            .map(|query| &query.binds)
            .collect::<Vec<_>>(),
        vec![
            &[
                ForecastPostgresBind::Text("17".to_owned()),
                ForecastPostgresBind::Text("11".to_owned()),
                ForecastPostgresBind::Int4(100),
            ],
            &[
                ForecastPostgresBind::Text("17".to_owned()),
                ForecastPostgresBind::Text("11".to_owned()),
                ForecastPostgresBind::Int4(200),
            ],
        ]
    );
    let mut starts = std::mem::take(&mut effects.starts);
    let second = starts.pop().expect("second lookup started");
    let first = starts.pop().expect("first lookup started");
    let second = block_on(finish_wsf_schedule_provider_postgres_lookup(
        &mut effects.transport,
        second,
    ));
    assert_eq!(
        running.complete_crossing(second.token, second.result, &mut effects),
        WsfScheduleCrossingEvent::Running
    );
    let first = block_on(finish_wsf_schedule_provider_postgres_lookup(
        &mut effects.transport,
        first,
    ));
    assert_eq!(
        running.complete_crossing(first.token, first.result, &mut effects),
        WsfScheduleCrossingEvent::Succeeded
    );
    let ready = running.into_ready().expect("both callbacks fulfilled");
    let publication = WsfPublicScheduleCache::default().publish_owned_ready(ready, &mut effects);

    publication
        .schedule
        .with_capacity_slot(100.0, |_, matched| {
            let (_, slot, private) = matched.expect("true provider row remains published");
            assert_eq!(
                slot.crossing
                    .as_ref()
                    .expect("true provider crossing remains public")
                    .drive_up_capacity,
                LiveCrossingValue::Value(10.0)
            );
            assert_eq!(
                private,
                Some(&ForecastWorkerPrivateCrossingObservation {
                    arrival_id: ForecastWorkerRawRouteId::Int4(11),
                    capacity_reporting_started_at:
                        ForecastCapacityReportingStartedAtObservation::Number(11.0),
                    departure_id: ForecastWorkerRawRouteId::Int4(17),
                })
            );
        });
    publication
        .schedule
        .with_capacity_slot(200.0, |_, matched| {
            let (_, slot, private) = matched.expect("tidal target remains published");
            assert_eq!(
                slot.crossing
                    .as_ref()
                    .expect("tidal crossing is public")
                    .is_cancelled,
                LiveCrossingValue::Value(true)
            );
            assert_eq!(
                private,
                Some(&ForecastWorkerPrivateCrossingObservation {
                    arrival_id: ForecastWorkerRawRouteId::Text("11".to_owned()),
                    capacity_reporting_started_at:
                        ForecastCapacityReportingStartedAtObservation::Absent,
                    departure_id: ForecastWorkerRawRouteId::Text("17".to_owned()),
                })
            );
        });
    assert_eq!(effects.clock_samples, 3);
}

/// Preserve each rejected submission's pair token until the barrier observes it.
#[test]
fn provider_start_rejections_settle_their_original_pair_tokens() {
    let mut effects = Effects {
        response: Some(response()),
        transport: Transport {
            reject_starts: true,
            ..Transport::default()
        },
        ..Effects::default()
    };
    let WsfSchedulePairStart::Running(mut running) =
        start_wsf_schedule_pair("17", "11", "2026-11-24", None, &mut effects)
            .expect("provider response starts")
    else {
        panic!("two provider times must retain rejected lookup tokens")
    };
    assert!(effects.transport.queries.is_empty());
    let mut starts = std::mem::take(&mut effects.starts).into_iter();
    let first = block_on(finish_wsf_schedule_provider_postgres_lookup(
        &mut effects.transport,
        starts.next().expect("first rejected start retained"),
    ));
    assert_eq!(
        running.complete_crossing(first.token, first.result, &mut effects),
        WsfScheduleCrossingEvent::Failure {
            background_settled: false,
            first: true,
            source: WsfScheduleProviderPostgresError::Driver("start rejected"),
        }
    );
    let second = block_on(finish_wsf_schedule_provider_postgres_lookup(
        &mut effects.transport,
        starts.next().expect("second rejected start retained"),
    ));
    assert_eq!(
        running.complete_crossing(second.token, second.result, &mut effects),
        WsfScheduleCrossingEvent::Failure {
            background_settled: true,
            first: false,
            source: WsfScheduleProviderPostgresError::Driver("start rejected"),
        }
    );
    assert!(running.background_settled());
    assert!(running.into_ready().is_none());
}
