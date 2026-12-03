//! Verify tidal lookup and finite-time slot selection without model or storage effects.

use ospi_school_breaks::Date;
use ospi_school_window::{OffsetSource, Zone, Zoned, civil_date_at};
use std::collections::HashMap;
use std::collections::hash_map::Entry;

const PACIFIC: Zone<'static> = Zone::Named("America/Los_Angeles");

#[derive(Clone, Copy, Debug)]
pub struct Sailing<'a> {
    pub departure_id: &'a str,
    pub arrival_id: &'a str,
    pub epoch_seconds: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Limit,
    NonFiniteTime,
    TimestampOverflow,
    Time(ospi_school_window::Error),
    Allocation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    Existing(usize),
    Synthetic(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlannedSlot {
    pub origin: Origin,
    pub last_cancellation: Option<usize>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Operation {
    pub cancellation: usize,
    pub inserts: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub struct MergePlan {
    pub operations: Vec<Operation>,
    pub slots: Vec<PlannedSlot>,
}

// preserve the only two pairs that may consult the tidal cache
pub fn route_allowed(departure: &str, arrival: &str) -> bool {
    matches!((departure, arrival), ("11", "17") | ("17", "11"))
}

// recover the exact spelling emitted by the installed luxon yyyy-mm-dd format
fn canonical_day(spelling: &str) -> Option<Date> {
    // reject impossible date lengths before walking any query bytes
    if !(10..=13).contains(&spelling.len()) {
        return None;
    }
    let (year_month, day) = spelling.rsplit_once('-')?;
    let (year, month) = year_month.rsplit_once('-')?;
    let magnitude = year.strip_prefix('-').unwrap_or(year);
    // accept four padded digits or an unpadded longer year, with no positive sign
    if !(4..=6).contains(&magnitude.len())
        || !magnitude.bytes().all(|byte| byte.is_ascii_digit())
        || (magnitude.len() > 4 && magnitude.starts_with('0'))
        || month.len() != 2
        || day.len() != 2
        || !month.bytes().all(|byte| byte.is_ascii_digit())
        || !day.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let signed_year = year.parse::<i32>().ok()?;
    // a negative spelling cannot stand in for the emitted nonnegative year zero
    if signed_year == 0 && year.starts_with('-') {
        return None;
    }
    Date::new(signed_year, month.parse().ok()?, day.parse().ok()?)
}

// select original row identities without sorting, cloning or normalizing query strings
pub fn filter(
    source: &impl OffsetSource,
    date: &str,
    departure: &str,
    arrival: &str,
    rows: &[Sailing<'_>],
    limit: usize,
) -> Result<Vec<usize>, Error> {
    let mut selected = Vec::new();
    // unsupported pairs do not reach lookup or local offset validation
    if !route_allowed(departure, arrival) {
        return Ok(selected);
    }
    // bound scanned work even if most rows do not match
    if rows.len() > limit {
        return Err(Error::Limit);
    }
    let requested = canonical_day(date);
    // compare the service-date string only after the exact route direction matches
    for (index, row) in rows.iter().enumerate() {
        // timestamps of off-route rows do not participate
        if row.departure_id != departure || row.arrival_id != arrival {
            continue;
        }
        let millis = row
            .epoch_seconds
            .checked_mul(1000)
            .ok_or(Error::TimestampOverflow)?;
        let local = civil_date_at(
            source,
            Zoned {
                millis,
                zone: PACIFIC,
            },
        )
        .map_err(Error::Time)?;
        // a noncanonical spelling cannot equal any date produced by the reference
        if requested == Some(local) {
            selected.try_reserve(1).map_err(|_| Error::Allocation)?;
            selected.push(index);
        }
    }
    Ok(selected)
}

// preserve finite-number map identity, including javascript samevaluezero
fn time_key(value: f64) -> Result<u64, Error> {
    // this typed planning boundary does not support js sorting of nonfinite rows
    if !value.is_finite() {
        return Err(Error::NonFiniteTime);
    }
    Ok(if value == 0.0 { 0 } else { value.to_bits() })
}

// retain merge effect order and final output provenance without invoking the effects
pub fn plan_merge(slots: &[f64], cancellations: &[f64], limit: usize) -> Result<MergePlan, Error> {
    let input_count = slots
        .len()
        .checked_add(cancellations.len())
        .ok_or(Error::Limit)?;
    // the bound includes duplicates and discarded input, not only final survivors
    if input_count > limit {
        return Err(Error::Limit);
    }
    let mut by_time = HashMap::new();
    by_time
        .try_reserve(input_count)
        .map_err(|_| Error::Allocation)?;
    // original duplicates resolve to the last object at their numeric timestamp
    for (index, &time) in slots.iter().enumerate() {
        by_time.insert(
            time_key(time)?,
            PlannedSlot {
                origin: Origin::Existing(index),
                last_cancellation: None,
            },
        );
    }
    let mut operations = Vec::new();
    operations
        .try_reserve_exact(cancellations.len())
        .map_err(|_| Error::Allocation)?;
    // retain one effect step per cancellation in original input order
    for (index, &time) in cancellations.iter().enumerate() {
        let inserts = match by_time.entry(time_key(time)?) {
            Entry::Occupied(mut entry) => {
                entry.get_mut().last_cancellation = Some(index);
                false
            }
            Entry::Vacant(entry) => {
                entry.insert(PlannedSlot {
                    origin: Origin::Synthetic(index),
                    last_cancellation: Some(index),
                });
                true
            }
        };
        operations.push(Operation {
            cancellation: index,
            inserts,
        });
    }
    let mut ordered = Vec::new();
    ordered
        .try_reserve_exact(by_time.len())
        .map_err(|_| Error::Allocation)?;
    ordered.extend(by_time);
    // distinct finite timestamp keys have a unique ascending numeric order
    ordered.sort_unstable_by(|(left, _), (right, _)| {
        f64::from_bits(*left).total_cmp(&f64::from_bits(*right))
    });
    let mut slots = Vec::new();
    slots
        .try_reserve_exact(ordered.len())
        .map_err(|_| Error::Allocation)?;
    slots.extend(ordered.into_iter().map(|(_, slot)| slot));
    Ok(MergePlan { operations, slots })
}

#[cfg(test)]
#[path = "wsf_tide_schedule_tests.rs"]
mod tests;
