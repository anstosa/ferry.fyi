use super::*;

use std::{
    convert::Infallible,
    future::{Future, ready},
    pin::Pin,
    task::{Context, Poll, Waker},
};

use crate::contract::{MapPoint, VesselInfo};

/// Drive one immediately ready fixture future without adding a runtime dependency.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    // every fixture port returns `ready`, so pending would expose an accidental async dependency
    match Pin::new(&mut future).poll(&mut context) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("historical fixture unexpectedly remained pending"),
    }
}

/// Build one generated crossing with every optional public field represented.
fn crossing(time: f64, vessel_id: Option<Option<&str>>, capacity: f64) -> PublicHistoricalCrossing {
    PublicHistoricalCrossing {
        arrival_id: "2".to_owned(),
        departure_delta: Some(0.0),
        departure_id: "1".to_owned(),
        departure_time: time,
        drive_up_capacity: Some(capacity),
        capacity_report_updated_at: Some(Some(time - 1.0)),
        has_drive_up: Some(true),
        has_reservations: Some(false),
        is_cancelled: Some(false),
        reservable_capacity: Some(0.0),
        total_capacity: Some(capacity),
        vessel_id: vessel_id.map(|value| value.map(str::to_owned)),
        vessel_name: Some(None),
    }
}

/// Build a complete cached public vessel for the assigned historical vessel branch.
fn cached_vessel() -> Vessel {
    Vessel {
        abbreviation: "Sal".to_owned(),
        arriving_terminal_id: None,
        departing_terminal_id: Some(1.0),
        beam: "64 ft".to_owned(),
        class_id: "Kwa-di Tabil".to_owned(),
        departed_time: None,
        departure_delta: None,
        scheduled_departure_time: None,
        gps_delay: None,
        docked_time: None,
        estimated_arrival_time: None,
        has_car_deck_restroom: false,
        has_elevator: true,
        has_galley: false,
        has_restroom: true,
        has_wi_fi: false,
        heading: None,
        horsepower: 6_000.0,
        id: "66".to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: None,
            crossing: None,
        },
        is_ada_accessible: true,
        is_at_dock: None,
        length: None,
        location: Some(MapPoint {
            latitude: 48.0,
            longitude: -122.0,
        }),
        max_clearance: 15.0,
        mmsi: None,
        name: "Salish".to_owned(),
        passenger_capacity: 750.0,
        speed: 17.0,
        tall_vehicle_capacity: 0.0,
        vessel_watch_url: "https://example.test/salish".to_owned(),
        vehicle_capacity: 64.0,
        weight: 0.0,
        year_built: 2011.0,
        year_rebuilt: None,
    }
}

#[derive(Default)]
struct Port {
    query: Option<(String, String, f64, f64)>,
    crossings: Vec<PublicHistoricalCrossing>,
    cached_ids: Vec<String>,
    wuid_times: Vec<f64>,
    events: Vec<String>,
}

impl PublicScheduleHistoricalPort for Port {
    type Error = Infallible;

    /// Capture the exact database descriptor before returning source-ordered rows.
    fn read_ordered_public_crossings<'a>(
        &'a mut self,
        query: PublicScheduleHistoricalQuery<'a>,
    ) -> impl Future<Output = Result<Vec<PublicHistoricalCrossing>, Self::Error>> + 'a {
        self.events.push("query".to_owned());
        self.query = Some((
            query.departing_id.to_owned(),
            query.arriving_id.to_owned(),
            query.from_seconds,
            query.to_seconds,
        ));
        ready(Ok(std::mem::take(&mut self.crossings)))
    }

    /// Return only the cached source assignment used by this fixture.
    fn cached_historical_vessel(&mut self, id: &str) -> Option<Vessel> {
        self.events.push(format!("vessel:{id}"));
        self.cached_ids.push(id.to_owned());
        // preserve cache misses for every identifier other than the fixture vessel
        if id == "66" {
            return Some(cached_vessel());
        }
        None
    }

    /// Format one deterministic server-local weekly identifier for ordering evidence.
    fn historical_wuid(&mut self, departure_seconds: f64) -> Result<String, Self::Error> {
        self.events.push(format!("wuid:{departure_seconds:.0}"));
        self.wuid_times.push(departure_seconds);
        Ok(format!("wuid-{departure_seconds:.0}"))
    }
}

/// Prove no rows produce no schedule while preserving the exact query descriptor.
#[test]
fn empty_historical_day_remains_unavailable() {
    let mut port = Port::default();
    let query = PublicScheduleHistoricalQuery {
        departing_id: "1",
        arriving_id: "2",
        from_seconds: 100.0,
        to_seconds: 200.0,
    };
    let result = settle(read_public_historical_schedule(
        query,
        "2020-01-01",
        "1-2-2020-01-01",
        &mut port,
    ));
    assert_eq!(result, Ok(None));
    assert_eq!(
        port.query,
        Some(("1".to_owned(), "2".to_owned(), 100.0, 200.0))
    );
    assert!(port.cached_ids.is_empty());
    assert!(port.wuid_times.is_empty());
    assert_eq!(port.events, ["query"]);
}

/// Preserve ascending rows, cached assignments, and exact fallback fields in one schedule.
#[test]
fn historical_rows_keep_source_order_and_vessel_semantics() {
    let mut port = Port {
        crossings: vec![
            crossing(110.0, Some(Some("66")), 64.0),
            crossing(120.0, Some(Some("missing")), 100.0),
            crossing(130.0, Some(Some("")), 120.0),
            crossing(140.0, Some(None), 144.0),
        ],
        ..Port::default()
    };
    let query = PublicScheduleHistoricalQuery {
        departing_id: "1",
        arriving_id: "2",
        from_seconds: 100.0,
        to_seconds: 200.0,
    };
    let result = settle(read_public_historical_schedule(
        query,
        "2020-01-01",
        "1-2-2020-01-01",
        &mut port,
    ))
    .expect("fixture cannot fail")
    .expect("historical rows produce one schedule");
    assert_eq!(result.date, "2020-01-01");
    assert_eq!(result.key, "1-2-2020-01-01");
    assert_eq!(result.terminal_id, "1");
    assert_eq!(result.mate_id, "2");
    assert_eq!(result.valid_range, None);
    assert_eq!(
        result
            .slots
            .iter()
            .map(|slot| slot.time)
            .collect::<Vec<_>>(),
        vec![110.0, 120.0, 130.0, 140.0]
    );
    assert!(result.slots.iter().all(|slot| {
        slot.allows_passengers && slot.allows_vehicles && slot.has_passed && slot.mate_id == "2"
    }));
    assert_eq!(port.cached_ids, vec!["66", "missing"]);
    assert_eq!(port.wuid_times, vec![110.0, 120.0, 130.0, 140.0]);
    assert_eq!(
        port.events,
        [
            "query",
            "vessel:66",
            "wuid:110",
            "vessel:missing",
            "wuid:120",
            "wuid:130",
            "wuid:140",
        ]
    );
    assert!(matches!(
        &result.slots[0].vessel,
        PublicHistoricalVessel::Cached(vessel) if vessel.id == "66" && vessel.name == "Salish"
    ));
    // inspect every fallback without weakening the exact partial shape assertion
    for (index, capacity) in [(1, 100.0), (2, 120.0), (3, 144.0)] {
        // every absent or uncached assignment uses the source's exact partial fallback
        let PublicHistoricalVessel::Unknown(vessel) = &result.slots[index].vessel else {
            panic!("slot {index} unexpectedly retained a cached vessel");
        };
        assert_eq!(
            vessel,
            &PublicUnknownHistoricalVessel {
                abbreviation: "Unknown".to_owned(),
                id: "historical".to_owned(),
                name: "Unknown vessel".to_owned(),
                speed: 0.0,
                tall_vehicle_capacity: 0.0,
                vehicle_capacity: Some(capacity),
                vessel_watch_url: String::new(),
            }
        );
    }
}
