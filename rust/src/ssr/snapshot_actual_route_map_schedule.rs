//! Borrow only actual schedule identity and assigned vessel IDs for route-map loading.

use std::rc::Rc;

use crate::{
    api::public_schedule_service::{PublicSchedulePayload, PublicScheduleServiceResult},
    jobs::{
        public_schedule_historical_read::{PublicHistoricalSchedule, PublicHistoricalVessel},
        wsf_public_schedule_record::WsfPublicScheduleRecord,
        wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
    },
};

use super::snapshot_route_map_loader::{RouteMapScheduleHeader, RouteMapScheduleRead};

/// Borrow one lightweight map header without projecting unrelated schedule children.
pub fn with_actual_route_map_schedule<T>(
    result: &PublicScheduleServiceResult<Rc<WsfPublicScheduleRecord>>,
    use_read: impl FnOnce(RouteMapScheduleRead<'_>) -> T,
) -> T {
    match result {
        PublicScheduleServiceResult::Available {
            schedule: PublicSchedulePayload::Live(schedule),
            ..
        } => with_live_header(schedule, use_read),
        PublicScheduleServiceResult::Available {
            schedule: PublicSchedulePayload::Historical(schedule),
            ..
        } => with_historical_header(schedule, use_read),
        PublicScheduleServiceResult::NotFound => use_read(RouteMapScheduleRead::NotFound),
        PublicScheduleServiceResult::Refreshing => use_read(RouteMapScheduleRead::Refreshing),
        PublicScheduleServiceResult::Warming => use_read(RouteMapScheduleRead::Warming),
    }
}

/// Scan only live vessel assignments while retaining their source slot order.
fn with_live_header<T>(
    schedule: &WsfPublicScheduleRecord,
    use_read: impl FnOnce(RouteMapScheduleRead<'_>) -> T,
) -> T {
    let mut assigned_vessel_ids = Vec::with_capacity(schedule.slots.len());
    // retain first assignment order while matching the source Set semantics
    for slot in &schedule.slots {
        let id = match &slot.vessel {
            WsfScheduleSlotVessel::Cached(vessel) => vessel.id.as_str(),
            WsfScheduleSlotVessel::Fallback { id, .. } => id.as_str(),
        };
        push_assigned_id(&mut assigned_vessel_ids, id);
    }
    use_read(RouteMapScheduleRead::Available(RouteMapScheduleHeader {
        assigned_vessel_ids: &assigned_vessel_ids,
        date: &schedule.date,
        mate_id: &schedule.mate_id,
        terminal_id: &schedule.terminal_id,
    }))
}

/// Scan only historical vessel assignments while retaining query slot order.
fn with_historical_header<T>(
    schedule: &PublicHistoricalSchedule,
    use_read: impl FnOnce(RouteMapScheduleRead<'_>) -> T,
) -> T {
    let mut assigned_vessel_ids = Vec::with_capacity(schedule.slots.len());
    // retain first query order while matching the source Set semantics
    for slot in &schedule.slots {
        let id = match &slot.vessel {
            PublicHistoricalVessel::Cached(vessel) => vessel.id.as_str(),
            PublicHistoricalVessel::Unknown(vessel) => vessel.id.as_str(),
        };
        push_assigned_id(&mut assigned_vessel_ids, id);
    }
    use_read(RouteMapScheduleRead::Available(RouteMapScheduleHeader {
        assigned_vessel_ids: &assigned_vessel_ids,
        date: &schedule.date,
        mate_id: &schedule.mate_id,
        terminal_id: &schedule.terminal_id,
    }))
}

/// Retain one truthy vessel ID once without reading any other slot field.
fn push_assigned_id<'a>(assigned_vessel_ids: &mut Vec<&'a str>, id: &'a str) {
    // JavaScript Set insertion keeps the first nonempty assignment only
    if !id.is_empty() && !assigned_vessel_ids.contains(&id) {
        assigned_vessel_ids.push(id);
    }
}

#[cfg(test)]
#[path = "snapshot_actual_route_map_schedule_tests.rs"]
mod tests;
