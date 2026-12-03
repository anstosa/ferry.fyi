use std::{
    convert::Infallible,
    future::Future,
    task::{Context, Poll, Waker},
};

use crate::{
    api::{
        public_schedule_route_wire::read_cached_public_schedule_route,
        public_schedule_service::{
            PublicScheduleInput, PublicSchedulePayload, PublicScheduleService,
            PublicScheduleServiceResult,
        },
        public_schedule_wire::{PublicScheduleLiveWire, encode_public_live_schedule},
    },
    contract::{Crossing, Vessel, WsfStatus},
    jobs::{
        forecast_public_named_zone::{PublicForecastNamedZoneError, PublicForecastNamedZones},
        public_schedule_historical_read::{
            PublicHistoricalCrossing, PublicScheduleHistoricalPort, PublicScheduleHistoricalQuery,
        },
        wsf_public_schedule_cache::WsfPublicScheduleCache,
        wsf_schedule_pair_refresh::{
            ReadyWsfSchedulePair, WsfScheduleCrossingEvent, WsfScheduleCrossingToken,
            WsfScheduleLoadingRule, WsfSchedulePairData, WsfSchedulePairEffects,
            WsfSchedulePairSlot, WsfSchedulePairStart, WsfSchedulePairValidRange,
            WsfScheduleResponse, WsfScheduleTime, WsfTerminalSchedule, start_wsf_schedule_pair,
        },
    },
};

use super::{WsfPublicScheduleRead, WsfPublicScheduleReadClock};

const DATE: &str = "2026-11-24";
const KEY: &str = "5-14-2026-11-24";
const FIRST_DEPARTURE_SECONDS: f64 = 1_795_525_200.0;
const SECOND_DEPARTURE_SECONDS: f64 = 1_795_528_800.0;
const FIRST_SOURCE_SECONDS: f64 = 1_795_521_600.0;
const SECOND_SOURCE_SECONDS: f64 = 1_795_521_601.0;
const FIRST_PAYLOAD: &str = r#"{"date":"2026-11-24","key":"5-14-2026-11-24","mateId":"14","slots":[{"allowsPassengers":true,"allowsVehicles":true,"hasPassed":false,"mateId":"14","time":1795525200,"vessel":{"abbreviation":"Vessel 144","id":"144","info":{},"name":"Vessel 144","speed":0,"tallVehicleCapacity":0,"vesselWatchUrl":"","vehicleCapacity":0},"wuid":"CCC-05-00","arrivalTime":1795527300,"vesselPosition":1.25},{"allowsPassengers":true,"allowsVehicles":true,"hasPassed":false,"mateId":"14","time":1795528800,"vessel":{"abbreviation":"W. Café","id":"148","info":{},"name":"W. Café","speed":0,"tallVehicleCapacity":0,"vesselWatchUrl":"","vehicleCapacity":0},"wuid":"CCC-06-00","arrivalTime":1795530900,"vesselPosition":2.5}],"terminalId":"5","validRange":{"from":1795478400,"to":1795564800},"sourceUpdatedAt":1795521600}"#;
const CURRENT_PAYLOAD: &str = r#"{"date":"2026-11-24","key":"5-14-2026-11-24","mateId":"14","slots":[{"allowsPassengers":true,"allowsVehicles":true,"hasPassed":false,"mateId":"14","time":1795525200,"vessel":{"abbreviation":"Replacement","id":"149","info":{},"name":"Replacement","speed":0,"tallVehicleCapacity":0,"vesselWatchUrl":"","vehicleCapacity":0},"wuid":"CCC-05-00","arrivalTime":1795527300}],"terminalId":"5","validRange":{"from":1795478400,"to":1795564800},"sourceUpdatedAt":1795521601}"#;
const POST_ENVELOPE: &str = r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"schedule":{"date":"2026-11-24","key":"5-14-2026-11-24","mateId":"14","slots":[{"allowsPassengers":true,"allowsVehicles":true,"hasPassed":false,"mateId":"14","time":1795525200,"vessel":{"abbreviation":"Replacement","id":"149","info":{},"name":"Replacement","speed":0,"tallVehicleCapacity":0,"vesselWatchUrl":"","vehicleCapacity":0},"wuid":"CCC-05-00","arrivalTime":1795527300}],"terminalId":"5","validRange":{"from":1795478400,"to":1795564800},"sourceUpdatedAt":1795521601},"timestamp":1795521601}}"#;

/// Hold one provider response and the source clock without external effects.
struct PairEffects {
    now_seconds: f64,
    response: Option<WsfScheduleResponse>,
    tokens: Vec<WsfScheduleCrossingToken>,
}

impl PairEffects {
    /// Bind one controlled response to a fixed source observation.
    fn new(response: WsfScheduleResponse, now_seconds: f64) -> Self {
        Self {
            now_seconds,
            response: Some(response),
            tokens: Vec::new(),
        }
    }
}

impl WsfSchedulePairEffects for PairEffects {
    type Crossing = Crossing;
    type Error = Infallible;
    type Schedule = ();
    type Vessel = Vessel;

    /// Return the one controlled WSF response.
    fn fetch_schedule(
        &mut self,
        terminal_id: &str,
        mate_id: &str,
        date: &str,
    ) -> Result<Option<WsfScheduleResponse>, Self::Error> {
        assert_eq!((terminal_id, mate_id, date), ("5", "14", DATE));
        Ok(self.response.take())
    }

    /// Retain every real coordinator token for deterministic settlement.
    fn start_crossing_lookup(
        &mut self,
        _time_index: usize,
        _terminal_id: &str,
        _mate_id: &str,
        _departure_time: f64,
        token: WsfScheduleCrossingToken,
    ) {
        self.tokens.push(token);
    }

    /// Reject accidental crossing projection because every fixture crossing is absent.
    fn crossing_vessel_id<'a>(&mut self, _crossing: &'a Self::Crossing) -> Option<&'a str> {
        panic!("absent crossings cannot expose a vessel ID")
    }

    /// Reject accidental crossing projection because every fixture crossing is absent.
    fn crossing_vessel_name<'a>(&mut self, _crossing: &'a Self::Crossing) -> Option<&'a str> {
        panic!("absent crossings cannot expose a vessel name")
    }

    /// Force the real source fallback-vessel projection.
    fn cached_vessel(&mut self, _vessel_id: &str) -> Option<Self::Vessel> {
        None
    }

    /// Match the route's first 35-minute crossing fallback.
    fn route_crossing_time_minutes(&mut self, terminal_id: &str, mate_id: &str) -> Option<f64> {
        assert_eq!((terminal_id, mate_id), ("5", "14"));
        Some(35.0)
    }

    /// Return the fixed refresh clock for passage and publication observations.
    fn local_now_seconds(&mut self) -> f64 {
        self.now_seconds
    }

    /// Match the installed Luxon weekly identifier observations for this Pacific fixture.
    fn format_wuid(&mut self, departure_time: f64) -> String {
        match departure_time {
            FIRST_DEPARTURE_SECONDS => "CCC-05-00".to_owned(),
            SECOND_DEPARTURE_SECONDS => "CCC-06-00".to_owned(),
            other => panic!("unexpected departure for WUID: {other}"),
        }
    }

    /// Preserve source order with the fixture's empty tidal response.
    fn merge_tidal_cancellations(
        &mut self,
        date: &str,
        terminal_id: &str,
        mate_id: &str,
        slots: Vec<WsfSchedulePairSlot<Self::Crossing, Self::Vessel>>,
    ) -> Vec<WsfSchedulePairSlot<Self::Crossing, Self::Vessel>> {
        assert_eq!((date, terminal_id, mate_id), (DATE, "5", "14"));
        slots
    }

    /// Reject the unused legacy publication boundary.
    fn get_or_create_schedule(
        &mut self,
        _key: &str,
        _data: &WsfSchedulePairData<Self::Crossing, Self::Vessel>,
    ) -> Result<(Self::Schedule, bool), Self::Error> {
        panic!("cache publication must use WsfPublicScheduleCache")
    }

    /// Reject the unused legacy publication boundary.
    fn update_existing_schedule(
        &mut self,
        _schedule: &mut Self::Schedule,
        _data: &WsfSchedulePairData<Self::Crossing, Self::Vessel>,
    ) -> Result<(), Self::Error> {
        panic!("cache publication must use WsfPublicScheduleCache")
    }

    /// Reject the unused legacy publication boundary.
    fn save_schedule(&mut self, _schedule: &mut Self::Schedule) -> Result<(), Self::Error> {
        panic!("cache publication must use WsfPublicScheduleCache")
    }
}

/// Sample the manual cache route at the source's post-update instant.
struct RouteClock {
    status_reads: usize,
}

impl WsfPublicScheduleReadClock for RouteClock {
    /// Return the post-update response clock.
    fn now_milliseconds(&mut self) -> f64 {
        SECOND_SOURCE_SECONDS * 1_000.0
    }

    /// Return the ordinary full WSF status exactly once.
    fn wsf_status(&mut self) -> WsfStatus {
        self.status_reads += 1;
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// Expose only the response clock on the passive cache-hit path.
struct PassiveClock;

impl WsfPublicScheduleReadClock for PassiveClock {
    /// Return the post-update response clock.
    fn now_milliseconds(&mut self) -> f64 {
        SECOND_SOURCE_SECONDS * 1_000.0
    }

    /// Prove a cache hit never checks readiness status.
    fn wsf_status(&mut self) -> WsfStatus {
        panic!("passive cache hits cannot inspect readiness")
    }
}

/// Panic on every historical capability to prove the cache hit is passive.
struct PanicHistory;

impl PublicScheduleHistoricalPort for PanicHistory {
    type Error = Infallible;

    /// Prove a cache hit never queries persisted crossings.
    async fn read_ordered_public_crossings<'a>(
        &'a mut self,
        _query: PublicScheduleHistoricalQuery<'a>,
    ) -> Result<Vec<PublicHistoricalCrossing>, Self::Error> {
        panic!("passive cache hits cannot query historical crossings")
    }

    /// Prove a cache hit never resolves historical vessels.
    fn cached_historical_vessel(&mut self, _id: &str) -> Option<Vessel> {
        panic!("passive cache hits cannot resolve historical vessels")
    }

    /// Prove a cache hit never formats historical WUIDs.
    fn historical_wuid(&mut self, _departure_seconds: f64) -> Result<String, Self::Error> {
        panic!("passive cache hits cannot format historical WUIDs")
    }
}

/// Panic on every named-zone capability to prove the cache hit avoids calendar work.
struct PanicNamedZones;

impl PublicForecastNamedZones for PanicNamedZones {
    /// Prove a cache hit never resolves a named-zone offset.
    fn offset_seconds(
        &mut self,
        _name: &str,
        _utc_millis: i64,
    ) -> Result<Option<i32>, PublicForecastNamedZoneError> {
        panic!("passive cache hits cannot resolve named-zone offsets")
    }

    /// Prove a cache hit never asks for named-zone bounds.
    fn offset_bounds_seconds(&self, _name: &str) -> (i32, i32) {
        panic!("passive cache hits cannot resolve named-zone bounds")
    }
}

/// Build one source response while preserving provider field absence.
fn response(times: Vec<WsfScheduleTime>) -> WsfScheduleResponse {
    WsfScheduleResponse {
        terminal_combos: vec![WsfTerminalSchedule { times }],
    }
}

/// Build one provider sailing without an explicit arrival.
fn sailing(
    departing_milliseconds: i64,
    vessel_id: i64,
    vessel_name: Option<&str>,
    vessel_position: f64,
) -> WsfScheduleTime {
    WsfScheduleTime {
        arriving_time: None,
        departing_time: format!("/Date({departing_milliseconds}-0800)/"),
        loading_rule: WsfScheduleLoadingRule::Both,
        vessel_id,
        vessel_name: vessel_name.map(str::to_owned),
        vessel_position: Some(vessel_position),
    }
}

/// Settle every real crossing token with the fixture's absent crossing result.
fn settle_pair(effects: &mut PairEffects) -> ReadyWsfSchedulePair<Crossing, Vessel> {
    let mut running = match start_wsf_schedule_pair(
        "5",
        "14",
        DATE,
        Some(WsfSchedulePairValidRange {
            from: 1_795_478_400.0,
            to: 1_795_564_800.0,
        }),
        effects,
    ) {
        Ok(WsfSchedulePairStart::Running(running)) => running,
        Ok(_) => panic!("nonempty response must start crossing lookups"),
        Err(error) => panic!("controlled WSF response must start: {error:?}"),
    };
    let (last, pending) = effects
        .tokens
        .split_last()
        .expect("every fixture response has at least one sailing");
    let last = *last;
    let pending = pending.to_vec();
    // all callbacks before the last leave the real Promise-all barrier running
    for token in pending {
        assert_eq!(
            running.complete_crossing(token, Ok(None), effects),
            WsfScheduleCrossingEvent::Running
        );
    }
    assert_eq!(
        running.complete_crossing(last, Ok(None), effects),
        WsfScheduleCrossingEvent::Succeeded
    );
    running
        .into_ready()
        .expect("all crossings settled successfully")
}

/// Poll a cache-hit future that cannot reach any asynchronous dependency.
fn resolve_cache_hit<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("cache hit cannot suspend"),
    }
}

/// Match the real producer, retained cache identity, manual route, and passive SSR bytes.
#[test]
fn published_wsf_schedule_matches_node_cache_and_ssr_oracle() {
    let cache = WsfPublicScheduleCache::default();
    let mut first_effects = PairEffects::new(
        response(vec![
            sailing(1_795_525_200_000, 144, None, 1.25),
            sailing(1_795_528_800_000, 148, Some("W. Café"), 2.5),
        ]),
        FIRST_SOURCE_SECONDS,
    );
    let first_publication =
        cache.publish_ready(settle_pair(&mut first_effects), &mut first_effects);
    assert!(first_publication.was_created);
    let held_first = first_publication.schedule.snapshot();
    assert_eq!(held_first.slots.len(), 2);
    assert_eq!(held_first.slots[0].vessel_position, Some(1.25));
    assert_eq!(held_first.slots[1].vessel_position, Some(2.5));
    assert_eq!(held_first.forecast_source_updated_at, Some(None));
    assert!(held_first.slots.iter().all(|slot| slot.tide.is_none()));
    let first = String::from_utf8(
        encode_public_live_schedule(held_first.public_wire_input())
            .expect("first publication must serialize"),
    )
    .expect("schedule serialization is UTF-8");
    assert_eq!(first, FIRST_PAYLOAD);

    let mut second_effects = PairEffects::new(
        response(vec![sailing(
            1_795_525_200_000,
            149,
            Some("Replacement"),
            f64::NAN,
        )]),
        SECOND_SOURCE_SECONDS,
    );
    let second_publication =
        cache.publish_ready(settle_pair(&mut second_effects), &mut second_effects);
    assert!(!second_publication.was_created);
    assert!(
        first_publication
            .schedule
            .same_object(&second_publication.schedule)
    );
    let cached = cache.get(KEY).expect("same-key publication remains cached");
    assert!(cached.same_object(&first_publication.schedule));
    let current = cached.snapshot();
    assert_eq!(held_first.slots.len(), 2);
    assert_eq!(current.slots.len(), 1);
    assert!(
        current.slots[0]
            .vessel_position
            .expect("replacement retains its source position")
            .is_nan()
    );
    assert_eq!(
        held_first.source_updated_at,
        Some(Some(FIRST_SOURCE_SECONDS))
    );
    assert_eq!(current.source_updated_at, Some(Some(SECOND_SOURCE_SECONDS)));
    assert_eq!(current.forecast_source_updated_at, Some(None));
    assert!(current.slots.iter().all(|slot| slot.tide.is_none()));

    let service = PublicScheduleService::default();
    let input = PublicScheduleInput {
        arriving_id: "14",
        date: DATE,
        departing_id: "5",
    };
    let mut route = WsfPublicScheduleRead {
        cache: &cache,
        clock: RouteClock { status_reads: 0 },
        effects: (),
        history: (),
        named_zones: (),
    };
    let post = read_cached_public_schedule_route(&service, input, &mut route)
        .expect("cache-only route must serialize");
    let post = std::str::from_utf8(post.representation()).expect("route bytes are UTF-8");
    assert_eq!(post, POST_ENVELOPE);
    assert_eq!(route.clock.status_reads, 1);
    assert!(!post.contains("\"beam\""));
    assert!(!post.contains("\"inService\""));

    let mut passive = WsfPublicScheduleRead {
        cache: &cache,
        clock: PassiveClock,
        effects: (),
        history: PanicHistory,
        named_zones: PanicNamedZones,
    };
    let passive_result = resolve_cache_hit(service.get_public_ssr_schedule(input, &mut passive))
        .expect("passive cache hit cannot fail");
    let ssr = match passive_result {
        PublicScheduleServiceResult::Available {
            schedule: PublicSchedulePayload::Live(schedule),
            timestamp,
        } => {
            assert_eq!(timestamp, SECOND_SOURCE_SECONDS);
            String::from_utf8(
                encode_public_live_schedule(schedule.public_wire_input())
                    .expect("SSR publication must serialize"),
            )
            .expect("SSR serialization is UTF-8")
        }
        _ => panic!("cache hit must return the current live schedule"),
    };
    assert_eq!(ssr, CURRENT_PAYLOAD);

    println!("wsf published schedule oracle begin");
    println!("case;first;{first}");
    println!("case;post-cache;{post}");
    println!("case;ssr-cache;{ssr}");
    println!("wsf published schedule oracle end");
}
