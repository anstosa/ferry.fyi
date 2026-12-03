//! Serialize the actual public schedule allow-list without constructing a JSON tree.

use std::rc::Rc;

use crate::{
    contract::{Schedule, Slot, ValidRange},
    jobs::{
        public_schedule_historical_read::{PublicHistoricalSchedule, PublicHistoricalVessel},
        wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
        wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
    },
};

use super::{
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
    public_schedule_service::PublicSchedulePayload,
    public_schedule_wire_slot::{
        PublicScheduleSlotView, write_public_historical_schedule_slot,
        write_public_live_schedule_slot, write_public_schedule_slot,
    },
    public_schedule_wire_vessel::{PublicPartialVessel, PublicScheduleVesselView},
};

/// Permit either fully materialized slots or explicit partial-vessel views.
#[derive(Clone, Copy)]
pub enum PublicLiveScheduleSlots<'a> {
    Canonical(&'a [Slot]),
    Views(&'a [PublicScheduleSlotView<'a>]),
    Produced(&'a [WsfPublicScheduleSlot]),
}

/// Retain source field presence without inventing data for partial vessels.
#[derive(Clone, Copy)]
pub struct PublicLiveScheduleWireInput<'a> {
    pub date: &'a str,
    pub key: &'a str,
    pub mate_id: &'a str,
    pub terminal_id: &'a str,
    pub valid_range: Option<&'a ValidRange>,
    pub source_updated_at: Option<Option<f64>>,
    pub slots: PublicLiveScheduleSlots<'a>,
}

impl<'a> From<&'a Schedule> for PublicLiveScheduleWireInput<'a> {
    /// Borrow the generated contract directly for schedules with complete vessels.
    fn from(schedule: &'a Schedule) -> Self {
        Self {
            date: &schedule.date,
            key: &schedule.key,
            mate_id: &schedule.mate_id,
            terminal_id: &schedule.terminal_id,
            valid_range: schedule.valid_range.as_ref(),
            source_updated_at: schedule.source_updated_at,
            slots: PublicLiveScheduleSlots::Canonical(&schedule.slots),
        }
    }
}

/// Allow the read service's live snapshot to supply an already-materialized wire view.
pub trait PublicScheduleLiveWire {
    /// Borrow the actual public fields without copying the snapshot into another object tree.
    fn public_wire_input(&self) -> PublicLiveScheduleWireInput<'_>;
}

impl PublicScheduleLiveWire for Schedule {
    /// Expose complete generated slots.
    fn public_wire_input(&self) -> PublicLiveScheduleWireInput<'_> {
        self.into()
    }
}

impl PublicScheduleLiveWire for Rc<WsfPublicScheduleRecord> {
    /// Borrow the exact newly published schedule without manufacturing complete vessels.
    fn public_wire_input(&self) -> PublicLiveScheduleWireInput<'_> {
        PublicLiveScheduleWireInput {
            date: &self.date,
            key: &self.key,
            mate_id: &self.mate_id,
            terminal_id: &self.terminal_id,
            valid_range: self.valid_range.as_ref(),
            source_updated_at: self.source_updated_at,
            slots: PublicLiveScheduleSlots::Produced(&self.slots),
        }
    }
}

impl PublicScheduleLiveWire for PublicLiveScheduleWireInput<'_> {
    /// Retain the caller's exact partial-vessel view where applicable.
    fn public_wire_input(&self) -> PublicLiveScheduleWireInput<'_> {
        *self
    }
}

/// Provide one unwrapped live schedule representation for API or SSR composition.
pub fn encode_public_live_schedule(
    input: PublicLiveScheduleWireInput<'_>,
) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    write_live_schedule(&mut writer, input)?;
    Ok(writer.finish())
}

/// Provide one unwrapped historical representation without adding source freshness.
pub fn encode_public_historical_schedule(
    schedule: &PublicHistoricalSchedule,
) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    write_historical_schedule(&mut writer, schedule)?;
    Ok(writer.finish())
}

/// Write the appropriate live or historical shape into the enclosing response buffer.
pub(super) fn write_public_schedule_payload(
    writer: &mut ScheduleJsonWriter,
    schedule: &PublicSchedulePayload<impl PublicScheduleLiveWire>,
) -> Result<(), ScheduleWireError> {
    match schedule {
        PublicSchedulePayload::Live(live) => write_live_schedule(writer, live.public_wire_input()),
        PublicSchedulePayload::Historical(historical) => {
            write_historical_schedule(writer, historical)
        }
    }
}

/// Keep the source schedule property order while sharing the slot writers.
fn write_live_schedule(
    writer: &mut ScheduleJsonWriter,
    input: PublicLiveScheduleWireInput<'_>,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("date", input.date)?;
        object.string("key", input.key)?;
        object.string("mateId", input.mate_id)?;
        object.field("slots", |writer| match input.slots {
            PublicLiveScheduleSlots::Canonical(slots) => writer.array(slots, |writer, slot| {
                write_public_schedule_slot(writer, slot.into())
            }),
            PublicLiveScheduleSlots::Views(slots) => writer.array(slots, |writer, slot| {
                write_public_schedule_slot(writer, *slot)
            }),
            PublicLiveScheduleSlots::Produced(slots) => writer.array(slots, |writer, slot| {
                write_public_live_schedule_slot(writer, produced_slot(slot), slot.crossing.as_ref())
            }),
        })?;
        object.string("terminalId", input.terminal_id)?;
        object.field("validRange", |writer| {
            write_valid_range(writer, input.valid_range)
        })?;
        // source freshness distinguishes an explicit null from missing and nonfinite data
        match input.source_updated_at {
            None => Ok(()),
            Some(None) => object.null("sourceUpdatedAt"),
            Some(Some(value)) => object.finite_number("sourceUpdatedAt", Some(value)),
        }
    })
}

/// Project a definite producer slot directly, retaining its actual vessel variant.
fn produced_slot(slot: &WsfPublicScheduleSlot) -> PublicScheduleSlotView<'_> {
    let vessel = match &slot.vessel {
        WsfScheduleSlotVessel::Cached(vessel) => PublicScheduleVesselView::Complete(vessel),
        WsfScheduleSlotVessel::Fallback {
            abbreviation,
            id,
            name,
            speed,
            tall_vehicle_capacity,
            vehicle_capacity,
            vessel_watch_url,
        } => PublicScheduleVesselView::Partial(PublicPartialVessel {
            abbreviation,
            id,
            name,
            speed: *speed,
            tall_vehicle_capacity: *tall_vehicle_capacity,
            vehicle_capacity: Some(*vehicle_capacity),
            vessel_watch_url,
        }),
    };
    PublicScheduleSlotView {
        allows_passengers: slot.allows_passengers,
        allows_vehicles: slot.allows_vehicles,
        arrival_time: slot.arrival_time,
        cancellation_reason: slot.cancellation_reason.map(|reason| reason.as_str()),
        crossing: None,
        estimate: slot.estimate.as_ref(),
        estimate_capacity: slot.estimate_capacity.as_ref(),
        has_passed: slot.has_passed,
        mate_id: &slot.mate_id,
        time: slot.time,
        vessel,
        vessel_position: slot.vessel_position,
        tide: slot.tide.as_ref(),
        weather: slot.weather.as_ref(),
        wuid: &slot.wuid,
    }
}

/// Project the vessel fallback exactly while reusing the ordinary slot allow-list.
fn write_historical_schedule(
    writer: &mut ScheduleJsonWriter,
    schedule: &PublicHistoricalSchedule,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("date", &schedule.date)?;
        object.string("key", &schedule.key)?;
        object.string("mateId", &schedule.mate_id)?;
        object.field("slots", |writer| {
            writer.array(&schedule.slots, |writer, slot| {
                let vessel = match &slot.vessel {
                    PublicHistoricalVessel::Cached(vessel) => {
                        PublicScheduleVesselView::Complete(vessel)
                    }
                    PublicHistoricalVessel::Unknown(vessel) => {
                        PublicScheduleVesselView::Partial(PublicPartialVessel {
                            abbreviation: &vessel.abbreviation,
                            id: &vessel.id,
                            name: &vessel.name,
                            speed: vessel.speed,
                            tall_vehicle_capacity: vessel.tall_vehicle_capacity,
                            vehicle_capacity: vessel.vehicle_capacity,
                            vessel_watch_url: &vessel.vessel_watch_url,
                        })
                    }
                };
                write_public_historical_schedule_slot(
                    writer,
                    PublicScheduleSlotView {
                        allows_passengers: slot.allows_passengers,
                        allows_vehicles: slot.allows_vehicles,
                        arrival_time: None,
                        cancellation_reason: None,
                        crossing: None,
                        estimate: None,
                        estimate_capacity: None,
                        has_passed: slot.has_passed,
                        mate_id: &slot.mate_id,
                        time: slot.time,
                        vessel,
                        vessel_position: None,
                        tide: None,
                        weather: None,
                        wuid: &slot.wuid,
                    },
                    &slot.crossing,
                )
            })
        })?;
        object.string("terminalId", &schedule.terminal_id)?;
        object.field("validRange", |writer| {
            write_valid_range(writer, schedule.valid_range.as_ref())
        })
    })
}

/// Serialize the required valid range as either the exact source pair or null.
fn write_valid_range(
    writer: &mut ScheduleJsonWriter,
    range: Option<&ValidRange>,
) -> Result<(), ScheduleWireError> {
    // the source always retains the validRange property
    if let Some(range) = range {
        writer.object(|object| {
            object.number("from", range.from)?;
            object.number("to", range.to)
        })
    } else {
        writer.null()
    }
}

#[cfg(test)]
#[path = "public_schedule_wire_tests.rs"]
mod tests;
