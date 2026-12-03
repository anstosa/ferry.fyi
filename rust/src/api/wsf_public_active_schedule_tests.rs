use std::{
    cell::{Cell, RefCell},
    convert::Infallible,
    future::Future,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use crate::{
    api::public_schedule_route_wire::{PublicScheduleRouteErrorPort, read_public_schedule_route},
    api::public_schedule_service::{
        PublicScheduleInput, PublicSchedulePayload, PublicScheduleRefreshInput,
        PublicScheduleService, PublicScheduleServiceResult,
    },
    contract::{Vessel, WsfStatus},
    http::api_policy::{ChallengeHint, ErrorHints},
    jobs::{
        forecast_public_background_refresh::PublicForecastWorkerStart,
        forecast_public_named_zone::{PublicForecastNamedZoneError, PublicForecastNamedZones},
        forecast_public_request::PublicForecastTimerPort,
        forecast_public_wait::{PUBLIC_FORECAST_WAIT_MILLIS, PublicForecastTimeout},
        forecast_worker_input::{
            ForecastWorkerCrossingIdentity, ForecastWorkerPrivateCrossingObservation,
            ForecastWorkerPrivateCrossingPort,
        },
        public_schedule_historical_read::{
            PublicHistoricalCrossing, PublicScheduleHistoricalPort, PublicScheduleHistoricalQuery,
        },
        public_schedule_live_refresh::PublicLiveScheduleWork,
        wsf_public_schedule_cache::WsfPublicScheduleCache,
        wsf_schedule_pair_refresh::{
            WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel,
        },
    },
};

use super::{WsfPublicScheduleActiveEffects, WsfPublicScheduleRead, WsfPublicScheduleReadClock};

const DATE: &str = "2026-11-25";
const KEY: &str = "5-14-2026-11-25";
const NOW_MILLISECONDS: f64 = 1_795_521_600_000.0;

/// Hold observable detached launches outside the request future's mutable port borrow.
struct ActiveHandles {
    forecast_launches: Cell<usize>,
    timer_delay: Cell<Option<u64>>,
    timeout: RefCell<Option<PublicForecastTimeout>>,
    worker: RefCell<Option<PublicForecastWorkerStart>>,
}

impl ActiveHandles {
    /// Create one empty active-effect observation set.
    fn new() -> Self {
        Self {
            forecast_launches: Cell::new(0),
            timer_delay: Cell::new(None),
            timeout: RefCell::new(None),
            worker: RefCell::new(None),
        }
    }
}

/// Delegate actual active port operations while tests retain only observation handles.
struct ActiveEffects {
    handles: Rc<ActiveHandles>,
}

/// Retain the timer lifetime independently from its one-shot callback.
struct ActiveTimer;

impl PublicForecastTimerPort for ActiveEffects {
    type Handle = ActiveTimer;

    /// Capture the real service deadline and its request-local callback.
    fn start_public_forecast_timer(
        &mut self,
        delay_milliseconds: u64,
        notify: PublicForecastTimeout,
    ) -> Self::Handle {
        assert!(
            self.handles
                .timer_delay
                .replace(Some(delay_milliseconds))
                .is_none()
        );
        assert!(self.handles.timeout.borrow_mut().replace(notify).is_none());
        ActiveTimer
    }
}

impl ForecastWorkerPrivateCrossingPort for ActiveEffects {
    /// Prove the crossing-free provider publication performs no private database read.
    fn observe_private_crossing(
        &mut self,
        _identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        panic!("crossing-free publication cannot request private fields")
    }
}

impl WsfPublicScheduleActiveEffects for ActiveEffects {
    /// Prove a typed cache hit never launches another provider refresh.
    fn launch_live_refresh(
        &mut self,
        _raw: PublicScheduleRefreshInput,
        _work: PublicLiveScheduleWork,
    ) {
        panic!("cache hit cannot launch live refresh")
    }

    /// Retain the one exact worker start for authoritative exit settlement.
    fn launch_schedule_forecast(&mut self, worker: PublicForecastWorkerStart) {
        self.handles
            .forecast_launches
            .set(self.handles.forecast_launches.get() + 1);
        assert!(self.handles.worker.borrow_mut().replace(worker).is_none());
    }
}

impl PublicScheduleRouteErrorPort<Infallible> for ActiveEffects {
    /// Preserve this fixture's known plain internal error without hiding custom metadata.
    fn schedule_error_hints<'a>(
        &self,
        _error: &'a crate::api::public_schedule_service::PublicScheduleServiceError<Infallible>,
    ) -> ErrorHints<'a> {
        ErrorHints {
            status: None,
            status_code: None,
            canonical_challenge: ChallengeHint::Nullish,
            lowercase_challenge: ChallengeHint::Nullish,
        }
    }
}

/// Hold the request before the service date and observe ordinary route status reads.
struct Clock {
    status_reads: Rc<Cell<usize>>,
}

impl WsfPublicScheduleReadClock for Clock {
    /// Return the fixed instant that makes the publication a future schedule.
    fn now_milliseconds(&mut self) -> f64 {
        NOW_MILLISECONDS
    }

    /// Return the ordinary route envelope only when the active sender finishes.
    fn wsf_status(&mut self) -> WsfStatus {
        self.status_reads.set(self.status_reads.get() + 1);
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// Reject every historical operation on a live cache hit.
struct PanicHistory;

impl PublicScheduleHistoricalPort for PanicHistory {
    type Error = Infallible;

    /// Prove a live hit never reads persisted crossings.
    async fn read_ordered_public_crossings<'a>(
        &'a mut self,
        _query: PublicScheduleHistoricalQuery<'a>,
    ) -> Result<Vec<PublicHistoricalCrossing>, Self::Error> {
        panic!("live cache hit cannot query history")
    }

    /// Prove a live hit never resolves a historical vessel.
    fn cached_historical_vessel(&mut self, _id: &str) -> Option<Vessel> {
        panic!("live cache hit cannot resolve historical vessels")
    }

    /// Prove a live hit never formats a historical WUID.
    fn historical_wuid(&mut self, _departure_seconds: f64) -> Result<String, Self::Error> {
        panic!("live cache hit cannot format historical WUIDs")
    }
}

/// Reject named-zone work on the passive cache-hit reread.
struct PanicNamedZones;

impl PublicForecastNamedZones for PanicNamedZones {
    /// Prove passive cache hits skip calendar classification.
    fn offset_seconds(
        &mut self,
        _name: &str,
        _utc_millis: i64,
    ) -> Result<Option<i32>, PublicForecastNamedZoneError> {
        panic!("passive cache hit cannot resolve named zones")
    }

    /// Prove passive cache hits skip named-zone bounds.
    fn offset_bounds_seconds(&self, _name: &str) -> (i32, i32) {
        panic!("passive cache hit cannot resolve named-zone bounds")
    }
}

/// Build one real provider publication containing only the fallback vessel fields.
fn partial_publication() -> WsfSchedulePairData<crate::contract::Crossing, Vessel> {
    WsfSchedulePairData {
        date: DATE.to_owned(),
        forecast_source_updated_at: None,
        key: KEY.to_owned(),
        mate_id: "14".to_owned(),
        slots: vec![WsfSchedulePairSlot {
            allows_passengers: true,
            allows_vehicles: true,
            arrival_time: Some(1_795_624_500.0),
            cancellation_reason: None,
            crossing: None,
            has_passed: false,
            mate_id: "14".to_owned(),
            time: 1_795_622_400.0,
            vessel: WsfScheduleSlotVessel::Fallback {
                abbreviation: "Partial".to_owned(),
                id: "144".to_owned(),
                name: "Partial Vessel".to_owned(),
                speed: 17.5,
                tall_vehicle_capacity: 44.0,
                vehicle_capacity: 144.0,
                vessel_watch_url: "https://example.test/partial".to_owned(),
            },
            vessel_position: Some(1.0),
            wuid: "CCC-08-00".to_owned(),
        }],
        source_updated_at: NOW_MILLISECONDS / 1_000.0,
        terminal_id: "5".to_owned(),
        valid_range: None,
    }
}

/// Poll one cache-hit future that cannot reach an asynchronous dependency.
fn resolve_cache_hit<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    // cache hits resolve without external work
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("passive cache hit cannot suspend"),
    }
}

/// Exercise the real typed cache through active timeout, exit settlement, and passive SSR.
#[test]
fn active_partial_wsf_schedule_launches_once_without_mutating_passive_cache() {
    let cache = WsfPublicScheduleCache::default();
    let publication = cache.publish(partial_publication());
    let original = publication.schedule.clone();
    let before = original.snapshot();
    let handles = Rc::new(ActiveHandles::new());
    let active_status_reads = Rc::new(Cell::new(0));
    let service = PublicScheduleService::default();
    let input = PublicScheduleInput {
        arriving_id: "14",
        date: DATE,
        departing_id: "5",
    };
    let mut ports = WsfPublicScheduleRead {
        cache: &cache,
        clock: Clock {
            status_reads: Rc::clone(&active_status_reads),
        },
        effects: ActiveEffects {
            handles: Rc::clone(&handles),
        },
        history: PanicHistory,
        named_zones: crate::jobs::forecast_public_named_zone::ReviewedPublicForecastNamedZones,
    };

    let mut active = Box::pin(read_public_schedule_route(&service, input, &mut ports));
    let mut context = Context::from_waker(Waker::noop());
    assert!(active.as_mut().poll(&mut context).is_pending());
    assert_eq!(handles.forecast_launches.get(), 1);
    assert_eq!(handles.timer_delay.get(), Some(PUBLIC_FORECAST_WAIT_MILLIS));
    handles
        .timeout
        .borrow_mut()
        .take()
        .expect("active read starts one actual deadline timer")
        .report_elapsed();
    // the reported deadline resolves through the real route sender
    let response = match active.as_mut().poll(&mut context) {
        Poll::Ready(Ok(response)) => response,
        Poll::Ready(Err(error)) => panic!("active route failed to encode: {error:?}"),
        Poll::Pending => panic!("reported deadline must finish the active route"),
    };
    assert_eq!(response.metadata.status, 503);
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("\"status\":\"refreshing\"")
    );
    assert_eq!(active_status_reads.get(), 1);
    drop(active);

    let PublicForecastWorkerStart {
        job,
        work,
        exit_receipt,
    } = handles
        .worker
        .borrow_mut()
        .take()
        .expect("future unready cache hit launches one forecast worker");
    drop(work);
    assert!(
        service
            .finish_forecast_exit(&job, exit_receipt.observe_terminal_exit(143))
            .is_ok()
    );
    assert_eq!(handles.forecast_launches.get(), 1);

    let cached = cache.get(KEY).expect("published schedule remains cached");
    assert!(cached.same_object(&original));
    let after = cached.snapshot();
    assert!(Rc::ptr_eq(&before, &after));
    assert_eq!(after.forecast_source_updated_at, Some(None));
    assert_eq!(after.slots[0].estimate, None);
    assert_eq!(after.slots[0].tide, None);
    assert_eq!(after.slots[0].weather, None);
    assert!(matches!(
        &after.slots[0].vessel,
        WsfScheduleSlotVessel::Fallback {
            abbreviation,
            id,
            name,
            speed: 17.5,
            tall_vehicle_capacity: 44.0,
            vehicle_capacity: 144.0,
            vessel_watch_url,
        } if abbreviation == "Partial"
            && id == "144"
            && name == "Partial Vessel"
            && vessel_watch_url == "https://example.test/partial"
    ));

    let passive_status_reads = Rc::new(Cell::new(0));
    let mut passive = WsfPublicScheduleRead {
        cache: &cache,
        clock: Clock {
            status_reads: Rc::clone(&passive_status_reads),
        },
        effects: (),
        history: PanicHistory,
        named_zones: PanicNamedZones,
    };
    let passive = resolve_cache_hit(service.get_public_ssr_schedule(input, &mut passive))
        .expect("passive SSR cache hit succeeds");
    // passive SSR returns only the held live revision
    let PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Live(passive),
        timestamp,
    } = passive
    else {
        panic!("passive SSR must return the same live publication");
    };
    assert_eq!(timestamp, NOW_MILLISECONDS / 1_000.0);
    assert!(Rc::ptr_eq(&after, &passive));
    assert_eq!(passive_status_reads.get(), 0);
}
