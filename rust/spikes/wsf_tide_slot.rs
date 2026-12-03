//! Project the tidal merge's field values from inert ordered snapshots.

use ospi_school_window::{DATE_CLIP_MS, OffsetSource, Zone};
use wsf_tide_schedule::{Origin, plan_merge};

const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Copy, Debug)]
pub struct Vessel<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub vehicle_capacity: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Route<'a> {
    pub terminal_ids: &'a [&'a str],
    pub crossing_minutes: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
pub struct Cancellation<'a> {
    pub time: f64,
    pub departure_id: &'a str,
    pub arrival_id: &'a str,
    pub vessel_id: Option<&'a str>,
    pub vessel_name: Option<&'a str>,
    pub position: Option<f64>,
}

// registry records are already in the source model's effective enumeration order
pub struct Input<'a> {
    pub zone: Zone<'a>,
    pub terminal_id: &'a str,
    pub mate_id: &'a str,
    pub vessels: &'a [Vessel<'a>],
    pub routes: &'a [Route<'a>],
    pub slots: &'a [f64],
    pub cancellations: &'a [Cancellation<'a>],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Limit,
    Allocation,
    Time,
    MissingOffset,
    InvalidOffset,
    Plan(wsf_tide_schedule::Error),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VesselChoice<'a> {
    Registry(usize),
    Synthetic {
        id: &'a str,
        name: &'a str,
        abbreviation: &'a str,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Crossing<'a> {
    pub departure_id: &'a str,
    pub arrival_id: &'a str,
    pub time: f64,
    pub departure_delta: u8,
    pub drive_up_capacity: u8,
    pub reservable_capacity: u8,
    pub total_capacity: f64,
    pub has_drive_up: bool,
    pub has_reservations: bool,
    pub is_cancelled: bool,
}

#[derive(Debug)]
pub struct Action<'a> {
    pub cancellation: usize,
    pub vessel: VesselChoice<'a>,
    pub crossing: Crossing<'a>,
    pub reason: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct Insert<'a> {
    pub arrival_time: Option<f64>,
    pub has_passed: bool,
    pub mate_id: &'a str,
    pub position: Option<f64>,
    pub wuid: [u8; 9],
    pub allows_passengers: bool,
    pub allows_vehicles: bool,
}

#[derive(Debug)]
pub struct Slot<'a> {
    pub origin: Origin,
    pub last_cancellation: Option<usize>,
    pub metadata: Option<Insert<'a>>,
}

#[derive(Debug)]
pub struct Projection<'a> {
    pub actions: Vec<Action<'a>>,
    pub slots: Vec<Slot<'a>>,
}

// validate all scanned collections before creating a materialization plan
fn admit(input: &Input<'_>, limit: usize) -> Result<(), Error> {
    let mut remaining = limit;
    // count supplied source records, not only surviving rows
    for count in [
        input.slots.len(),
        input.cancellations.len(),
        input.vessels.len(),
        input.routes.len(),
    ] {
        remaining = remaining.checked_sub(count).ok_or(Error::Limit)?;
    }
    // include every terminal membership examined by ordered route scans
    for route in input.routes {
        remaining = remaining
            .checked_sub(route.terminal_ids.len())
            .ok_or(Error::Limit)?;
    }
    Ok(())
}

// resolve by a truthy identifier, then the first exact name, then nullish defaults
fn vessel<'a>(input: &Input<'a>, cancellation: Cancellation<'a>) -> (VesselChoice<'a>, f64) {
    // an empty identifier does not enter the id lookup
    if let Some(id) = cancellation.vessel_id.filter(|id| !id.is_empty())
        && let Some(index) = input.vessels.iter().position(|record| record.id == id)
    {
        return (
            VesselChoice::Registry(index),
            input.vessels[index].vehicle_capacity,
        );
    }
    // the supplied ordered snapshot retains the reference's first name match
    if let Some(name) = cancellation.vessel_name
        && let Some(index) = input.vessels.iter().position(|record| record.name == name)
    {
        return (
            VesselChoice::Registry(index),
            input.vessels[index].vehicle_capacity,
        );
    }
    (
        VesselChoice::Synthetic {
            id: cancellation.vessel_id.unwrap_or("cancelled"),
            name: cancellation.vessel_name.unwrap_or("Cancelled sailing"),
            abbreviation: cancellation.vessel_name.unwrap_or("Cancelled"),
        },
        0.0,
    )
}

// use only the first route selected by the terminal and mate guards
fn estimated_minutes(input: &Input<'_>) -> Option<f64> {
    input
        .routes
        .iter()
        .find(|route| {
            route.terminal_ids.contains(&input.terminal_id)
                && route.terminal_ids.contains(&input.mate_id)
        })
        .and_then(|route| route.crossing_minutes)
        .filter(|minutes| *minutes != 0.0 && !minutes.is_nan())
}

// match the original timestamp envelope before reading the named zone
fn clip(millis: f64) -> Result<i64, Error> {
    // keep the original floating timestamp for comparison but clip local clock fields
    if !millis.is_finite() || millis.abs() > DATE_CLIP_MS as f64 {
        return Err(Error::Time);
    }
    Ok(millis as i64)
}

// obtain the current clock fields without a new formatter or weekday interpretation
fn wuid(source: &impl OffsetSource, zone: Zone<'_>, millis: f64) -> Result<[u8; 9], Error> {
    let instant = clip(millis)?;
    let offset = match zone {
        Zone::FixedSeconds(seconds) => seconds,
        Zone::Named(name) => source
            .offset_seconds(name, instant)
            .ok_or(Error::MissingOffset)?,
    };
    // accept only real single-day offsets in the fixture contract
    if offset.unsigned_abs() > 86_400 {
        return Err(Error::InvalidOffset);
    }
    let wall = clip(millis + f64::from(offset) * 1_000.0)?;
    let within_day = wall.rem_euclid(DAY_MS) / 60_000;
    let minute = (within_day % 60) as u8;
    let hour = (within_day / 60) as u8;
    // the pinned luxon formatter emits the unrecognized CCC token literally
    Ok([
        b'C',
        b'C',
        b'C',
        b'-',
        b'0' + hour / 10,
        b'0' + hour % 10,
        b'-',
        b'0' + minute / 10,
        b'0' + minute % 10,
    ])
}

// retain the canonical defaults passed to the crossing construction boundary
fn crossing(cancellation: Cancellation<'_>, capacity: f64) -> Crossing<'_> {
    Crossing {
        departure_id: cancellation.departure_id,
        arrival_id: cancellation.arrival_id,
        time: cancellation.time,
        departure_delta: 0,
        drive_up_capacity: 0,
        reservable_capacity: 0,
        total_capacity: capacity,
        has_drive_up: false,
        has_reservations: false,
        is_cancelled: true,
    }
}

// preserve one action per cancellation and insertion-only fields from their first origin
pub fn project<'a>(
    input: Input<'a>,
    source: &impl OffsetSource,
    mut now: impl FnMut() -> i64,
    limit: usize,
) -> Result<Projection<'a>, Error> {
    admit(&input, limit)?;
    let mut times = Vec::new();
    times
        .try_reserve_exact(input.cancellations.len())
        .map_err(|_| Error::Allocation)?;
    times.extend(input.cancellations.iter().map(|row| row.time));
    let merge = plan_merge(input.slots, &times, limit).map_err(Error::Plan)?;
    let mut route_minutes = None;
    let mut actions = Vec::new();
    let mut metadata = Vec::new();
    actions
        .try_reserve_exact(merge.operations.len())
        .map_err(|_| Error::Allocation)?;
    metadata
        .try_reserve_exact(merge.operations.len())
        .map_err(|_| Error::Allocation)?;
    // compute every effect payload in source order, even for superseded cancellations
    for operation in merge.operations {
        let cancellation = input.cancellations[operation.cancellation];
        let (vessel, capacity) = vessel(&input, cancellation);
        actions.push(Action {
            cancellation: operation.cancellation,
            vessel,
            crossing: crossing(cancellation, capacity),
            reason: "tidal",
        });
        // sample time and publish new slot metadata only on the original insertion
        let fields = if operation.inserts {
            let millis = cancellation.time * 1_000.0;
            let minutes = *route_minutes.get_or_insert_with(|| estimated_minutes(&input));
            let has_passed = millis < now() as f64;
            Some(Insert {
                arrival_time: minutes.map(|minutes| cancellation.time + minutes * 60.0),
                has_passed,
                mate_id: input.mate_id,
                position: cancellation.position,
                wuid: wuid(source, input.zone, millis)?,
                allows_passengers: true,
                allows_vehicles: true,
            })
        } else {
            None
        };
        metadata.push(fields);
    }
    let mut slots = Vec::new();
    slots
        .try_reserve_exact(merge.slots.len())
        .map_err(|_| Error::Allocation)?;
    slots.extend(merge.slots.into_iter().map(|row| Slot {
        origin: row.origin,
        last_cancellation: row.last_cancellation,
        metadata: match row.origin {
            Origin::Existing(_) => None,
            Origin::Synthetic(index) => metadata[index],
        },
    }));
    Ok(Projection { actions, slots })
}

#[cfg(test)]
#[path = "wsf_tide_slot_tests.rs"]
mod tests;
