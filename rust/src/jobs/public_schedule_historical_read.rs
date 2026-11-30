//! Read persisted historical crossings without starting any upstream schedule work.

use std::future::Future;

use crate::contract::{Crossing, ValidRange, Vessel};

/// Name the exact directional, half-open PostgreSQL read used by the public service.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PublicScheduleHistoricalQuery<'a> {
    pub departing_id: &'a str,
    pub arriving_id: &'a str,
    pub from_seconds: f64,
    pub to_seconds: f64,
}

/// Preserve required-present SQL fields even when the source value is null.
#[derive(Clone, Debug, PartialEq)]
pub struct PublicHistoricalCrossing {
    pub arrival_id: String,
    pub departure_delta: Option<f64>,
    pub departure_id: String,
    pub departure_time: f64,
    pub drive_up_capacity: Option<f64>,
    pub capacity_report_updated_at: Option<Option<f64>>,
    pub has_drive_up: Option<bool>,
    pub has_reservations: Option<bool>,
    pub is_cancelled: Option<bool>,
    pub reservable_capacity: Option<f64>,
    pub total_capacity: Option<f64>,
    pub vessel_id: Option<Option<String>>,
    pub vessel_name: Option<Option<String>>,
}

impl From<Crossing> for PublicHistoricalCrossing {
    /// Retain every field of an already materialized crossing without introducing nulls.
    fn from(crossing: Crossing) -> Self {
        Self {
            arrival_id: crossing.arrival_id,
            departure_delta: crossing.departure_delta,
            departure_id: crossing.departure_id,
            departure_time: crossing.departure_time,
            drive_up_capacity: Some(crossing.drive_up_capacity),
            capacity_report_updated_at: crossing.capacity_report_updated_at,
            has_drive_up: Some(crossing.has_drive_up),
            has_reservations: Some(crossing.has_reservations),
            is_cancelled: Some(crossing.is_cancelled),
            reservable_capacity: Some(crossing.reservable_capacity),
            total_capacity: Some(crossing.total_capacity),
            vessel_id: crossing.vessel_id,
            vessel_name: crossing.vessel_name,
        }
    }
}

/// Retain only the fields emitted by the source's cast unknown-vessel object.
#[derive(Clone, Debug, PartialEq)]
pub struct PublicUnknownHistoricalVessel {
    pub abbreviation: String,
    pub id: String,
    pub name: String,
    pub speed: f64,
    pub tall_vehicle_capacity: f64,
    pub vehicle_capacity: Option<f64>,
    pub vessel_watch_url: String,
}

/// Keep a complete cached vessel distinct from the source's intentionally partial fallback.
#[derive(Clone, Debug, PartialEq)]
pub enum PublicHistoricalVessel {
    Cached(Box<Vessel>),
    Unknown(PublicUnknownHistoricalVessel),
}

/// Carry the exact fields projected for one persisted historical crossing.
#[derive(Clone, Debug, PartialEq)]
pub struct PublicHistoricalSlot {
    pub allows_passengers: bool,
    pub allows_vehicles: bool,
    pub crossing: PublicHistoricalCrossing,
    pub has_passed: bool,
    pub mate_id: String,
    pub time: f64,
    pub vessel: PublicHistoricalVessel,
    pub wuid: String,
}

/// Preserve the public schedule shape without inventing absent source freshness.
#[derive(Clone, Debug, PartialEq)]
pub struct PublicHistoricalSchedule {
    pub date: String,
    pub key: String,
    pub mate_id: String,
    pub slots: Vec<PublicHistoricalSlot>,
    pub terminal_id: String,
    pub valid_range: Option<ValidRange>,
}

/// Supply the ordered database read, explicit server-local WUID, and cached public vessels.
pub trait PublicScheduleHistoricalPort {
    type Error;

    /// Read the exact direction and `[from, to)` range in ascending departure order.
    fn read_ordered_public_crossings<'a>(
        &'a mut self,
        query: PublicScheduleHistoricalQuery<'a>,
    ) -> impl Future<Output = Result<Vec<PublicHistoricalCrossing>, Self::Error>> + 'a;

    /// Return the fully serialized cached vessel when its source assignment is still available.
    fn cached_historical_vessel(&mut self, id: &str) -> Option<Vessel>;

    /// Format the source's server-local `CCC-HH-mm` weekly sailing identifier.
    fn historical_wuid(&mut self, departure_seconds: f64) -> Result<String, Self::Error>;
}

/// Read and project one historical schedule without starting providers or mutating caches.
pub async fn read_public_historical_schedule<P: PublicScheduleHistoricalPort>(
    query: PublicScheduleHistoricalQuery<'_>,
    raw_date: &str,
    schedule_key: &str,
    port: &mut P,
) -> Result<Option<PublicHistoricalSchedule>, P::Error> {
    let crossings = port.read_ordered_public_crossings(query).await?;
    // an empty persisted day remains unavailable to the public status decision
    if crossings.is_empty() {
        return Ok(None);
    }
    let mut slots = Vec::with_capacity(crossings.len());
    // retain the database's ascending order while applying per-crossing cache lookups
    for crossing in crossings {
        let vessel = historical_vessel(port, &crossing);
        let wuid = port.historical_wuid(crossing.departure_time)?;
        let departure_time = crossing.departure_time;
        slots.push(PublicHistoricalSlot {
            allows_passengers: true,
            allows_vehicles: true,
            crossing,
            has_passed: true,
            mate_id: query.arriving_id.to_owned(),
            time: departure_time,
            vessel,
            wuid,
        });
    }
    Ok(Some(PublicHistoricalSchedule {
        date: raw_date.to_owned(),
        key: schedule_key.to_owned(),
        mate_id: query.arriving_id.to_owned(),
        slots,
        terminal_id: query.departing_id.to_owned(),
        valid_range: None,
    }))
}

/// Resolve a truthy historical vessel assignment or construct the exact partial fallback.
fn historical_vessel<P: PublicScheduleHistoricalPort>(
    port: &mut P,
    crossing: &PublicHistoricalCrossing,
) -> PublicHistoricalVessel {
    // the TypeScript truthiness check excludes absent, null, and empty vessel identifiers
    if let Some(id) = crossing
        .vessel_id
        .as_ref()
        .and_then(Option::as_ref)
        .filter(|id| !id.is_empty())
    {
        // a cache miss falls through to the unknown vessel rather than retaining a partial ID
        if let Some(vessel) = port.cached_historical_vessel(id) {
            return PublicHistoricalVessel::Cached(Box::new(vessel));
        }
    }
    PublicHistoricalVessel::Unknown(PublicUnknownHistoricalVessel {
        abbreviation: "Unknown".to_owned(),
        id: "historical".to_owned(),
        name: "Unknown vessel".to_owned(),
        speed: 0.0,
        tall_vehicle_capacity: 0.0,
        vehicle_capacity: crossing.total_capacity,
        vessel_watch_url: String::new(),
    })
}

#[cfg(test)]
#[path = "public_schedule_historical_read_tests.rs"]
mod tests;
