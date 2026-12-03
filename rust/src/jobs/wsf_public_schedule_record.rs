//! Lossless owned projection from WSF pair results into public schedule data.

#[cfg(test)]
use crate::contract::Crossing;
use crate::contract::{
    CancellationReason, CrossingEstimate, SlotTide, SlotWeather, ValidRange, Vessel,
};

use super::forecast_live_crossing::{ForecastEstimateCapacity, ForecastLiveCrossing};
use super::wsf_schedule_pair_refresh::{
    WsfScheduleCancellationReason, WsfSchedulePairData, WsfSchedulePairSlot,
    WsfSchedulePairValidRange, WsfScheduleSlotVessel,
};

/// Preserve the complete or provider-fallback vessel shape for one public slot.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfPublicScheduleSlot {
    pub allows_passengers: bool,
    pub allows_vehicles: bool,
    pub arrival_time: Option<f64>,
    pub cancellation_reason: Option<CancellationReason>,
    pub crossing: Option<ForecastLiveCrossing>,
    pub estimate: Option<CrossingEstimate>,
    pub estimate_capacity: Option<ForecastEstimateCapacity>,
    pub has_passed: bool,
    pub mate_id: String,
    pub time: f64,
    pub vessel: WsfScheduleSlotVessel<Vessel>,
    pub vessel_position: Option<f64>,
    pub tide: Option<SlotTide>,
    pub weather: Option<SlotWeather>,
    pub wuid: String,
}

/// Own the exact public schedule fields emitted by one real WSF pair refresh.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfPublicScheduleRecord {
    pub date: String,
    pub key: String,
    pub mate_id: String,
    pub terminal_id: String,
    pub slots: Vec<WsfPublicScheduleSlot>,
    pub source_updated_at: Option<Option<f64>>,
    pub forecast_source_updated_at: Option<Option<f64>>,
    pub valid_range: Option<ValidRange>,
}

impl From<WsfScheduleCancellationReason> for CancellationReason {
    /// Project the provider-owned reason into the canonical public literal.
    fn from(reason: WsfScheduleCancellationReason) -> Self {
        // preserve the exact source cancellation reason
        match reason {
            WsfScheduleCancellationReason::Tidal => Self::Tidal,
        }
    }
}

impl From<WsfSchedulePairValidRange> for ValidRange {
    /// Preserve both endpoints of the pair refresh range.
    fn from(range: WsfSchedulePairValidRange) -> Self {
        Self {
            from: range.from,
            to: range.to,
        }
    }
}

impl WsfPublicScheduleSlot {
    /// Preserve source fields while making absent forecast enrichments explicit.
    fn from_pair_slot<C>(
        slot: WsfSchedulePairSlot<C, Vessel>,
        convert_crossing: impl FnOnce(C) -> ForecastLiveCrossing,
    ) -> Self {
        Self {
            allows_passengers: slot.allows_passengers,
            allows_vehicles: slot.allows_vehicles,
            arrival_time: slot.arrival_time,
            // translate only the provider-owned cancellation literal
            cancellation_reason: slot.cancellation_reason.map(CancellationReason::from),
            crossing: slot.crossing.map(convert_crossing),
            estimate: None,
            estimate_capacity: None,
            has_passed: slot.has_passed,
            mate_id: slot.mate_id,
            time: slot.time,
            vessel: slot.vessel,
            // match the canonical typescript number representation
            vessel_position: slot.vessel_position,
            tide: None,
            weather: None,
            wuid: slot.wuid,
        }
    }
}

#[cfg(test)]
impl From<WsfSchedulePairData<Crossing, Vessel>> for WsfPublicScheduleRecord {
    /// Preserve the canonical-only pair projection used by wire fixtures.
    fn from(data: WsfSchedulePairData<Crossing, Vessel>) -> Self {
        Self::from_pair_data(data, |_, crossing| crossing.into())
    }
}

impl WsfPublicScheduleRecord {
    /// Convert each crossing at its final slot index without canonicalizing fallback vessels.
    pub(crate) fn from_pair_data<C>(
        data: WsfSchedulePairData<C, Vessel>,
        mut convert_crossing: impl FnMut(usize, C) -> ForecastLiveCrossing,
    ) -> Self {
        Self {
            date: data.date,
            key: data.key,
            mate_id: data.mate_id,
            terminal_id: data.terminal_id,
            // preserve provider slot order
            slots: data
                .slots
                .into_iter()
                .enumerate()
                .map(|(index, slot)| {
                    WsfPublicScheduleSlot::from_pair_slot(slot, |crossing| {
                        convert_crossing(index, crossing)
                    })
                })
                .collect(),
            source_updated_at: Some(Some(data.source_updated_at)),
            // the pair refresh explicitly writes its nullable forecast stamp
            forecast_source_updated_at: Some(data.forecast_source_updated_at),
            valid_range: data.valid_range.map(ValidRange::from),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::contract::VesselInfo;

    use super::*;

    /// Build one complete vessel with distinguishable canonical fields.
    fn cached_vessel() -> Vessel {
        Vessel {
            abbreviation: "TOK".to_owned(),
            arriving_terminal_id: Some(11.0),
            departing_terminal_id: Some(17.0),
            beam: "78 feet".to_owned(),
            class_id: "144".to_owned(),
            departed_time: Some(100.0),
            departure_delta: Some(-30.0),
            scheduled_departure_time: Some(130.0),
            gps_delay: None,
            docked_time: Some(90.0),
            estimated_arrival_time: Some(200.0),
            has_car_deck_restroom: true,
            has_elevator: true,
            has_galley: false,
            has_restroom: true,
            has_wi_fi: false,
            heading: Some(270.0),
            horsepower: 16_000.0,
            id: "18".to_owned(),
            in_maintenance: false,
            in_service: true,
            info: VesselInfo {
                ada: Some("accessible".to_owned()),
                crossing: Some("route notes".to_owned()),
            },
            is_ada_accessible: true,
            is_at_dock: Some(false),
            length: Some("460 feet".to_owned()),
            location: None,
            max_clearance: 15.5,
            mmsi: Some(366772750.0),
            name: "Tokitae".to_owned(),
            passenger_capacity: 1_500.0,
            speed: 17.0,
            tall_vehicle_capacity: 40.0,
            vessel_watch_url: "https://example.test/vessels/18".to_owned(),
            vehicle_capacity: 144.0,
            weight: 4_320.0,
            year_built: 2014.0,
            year_rebuilt: None,
        }
    }

    /// Build one pair publication with both supported vessel representations.
    fn pair_data(forecast_source_updated_at: Option<f64>) -> WsfSchedulePairData<Crossing, Vessel> {
        WsfSchedulePairData {
            date: "2026-06-27".to_owned(),
            forecast_source_updated_at,
            key: "17-11-2026-06-27".to_owned(),
            mate_id: "11".to_owned(),
            slots: vec![
                WsfSchedulePairSlot {
                    allows_passengers: true,
                    allows_vehicles: false,
                    arrival_time: None,
                    cancellation_reason: Some(WsfScheduleCancellationReason::Tidal),
                    crossing: None,
                    has_passed: false,
                    mate_id: "11".to_owned(),
                    time: 1_782_072_000.0,
                    vessel: WsfScheduleSlotVessel::Fallback {
                        abbreviation: "Suquamish".to_owned(),
                        id: "75".to_owned(),
                        name: "Suquamish".to_owned(),
                        speed: 0.0,
                        tall_vehicle_capacity: 0.0,
                        vehicle_capacity: 0.0,
                        vessel_watch_url: String::new(),
                    },
                    vessel_position: Some(-3.0),
                    wuid: "2026-06-27-1200".to_owned(),
                },
                WsfSchedulePairSlot {
                    allows_passengers: true,
                    allows_vehicles: true,
                    arrival_time: Some(1_782_074_100.0),
                    cancellation_reason: None,
                    crossing: Some(Crossing {
                        arrival_id: "11".to_owned(),
                        departure_delta: Some(60.0),
                        departure_id: "17".to_owned(),
                        departure_time: 1_782_075_600.0,
                        drive_up_capacity: 100.0,
                        capacity_report_updated_at: Some(None),
                        has_drive_up: true,
                        has_reservations: false,
                        is_cancelled: false,
                        reservable_capacity: 0.0,
                        total_capacity: 144.0,
                        vessel_id: Some(Some("18".to_owned())),
                        vessel_name: Some(Some("Tokitae".to_owned())),
                    }),
                    has_passed: true,
                    mate_id: "11".to_owned(),
                    time: 1_782_075_600.0,
                    vessel: WsfScheduleSlotVessel::Cached(cached_vessel()),
                    vessel_position: None,
                    wuid: "2026-06-27-1300".to_owned(),
                },
            ],
            source_updated_at: f64::INFINITY,
            terminal_id: "17".to_owned(),
            valid_range: Some(WsfSchedulePairValidRange { from: 1.0, to: 2.0 }),
        }
    }

    /// Preserve pair metadata, slot order, canonical reasons, and both vessel shapes.
    #[test]
    fn pair_projection_is_lossless_for_owned_source_fields() {
        let expected_vessel = cached_vessel();
        let record = WsfPublicScheduleRecord::from(pair_data(Some(42.0)));

        assert_eq!(record.date, "2026-06-27");
        assert_eq!(record.key, "17-11-2026-06-27");
        assert_eq!(record.mate_id, "11");
        assert_eq!(record.terminal_id, "17");
        assert_eq!(record.source_updated_at, Some(Some(f64::INFINITY)));
        assert_eq!(record.forecast_source_updated_at, Some(Some(42.0)));
        assert_eq!(record.valid_range, Some(ValidRange { from: 1.0, to: 2.0 }));
        assert_eq!(record.slots.len(), 2);
        assert_eq!(
            record.slots[0].cancellation_reason,
            Some(CancellationReason::Tidal)
        );
        assert_eq!(record.slots[0].vessel_position, Some(-3.0));
        assert_eq!(
            record.slots[0].vessel,
            WsfScheduleSlotVessel::Fallback {
                abbreviation: "Suquamish".to_owned(),
                id: "75".to_owned(),
                name: "Suquamish".to_owned(),
                speed: 0.0,
                tall_vehicle_capacity: 0.0,
                vehicle_capacity: 0.0,
                vessel_watch_url: String::new(),
            }
        );
        assert_eq!(
            record.slots[1].vessel,
            WsfScheduleSlotVessel::Cached(expected_vessel)
        );
        assert_eq!(
            record.slots[1].crossing.as_ref().unwrap().vessel_id,
            Some(Some("18".to_owned()))
        );
        assert_eq!(record.slots[1].estimate, None);
        assert_eq!(record.slots[1].tide, None);
        assert_eq!(record.slots[1].weather, None);
    }

    /// Distinguish an explicitly written null forecast stamp from an absent field.
    #[test]
    fn pair_projection_marks_null_forecast_stamp_present() {
        let record = WsfPublicScheduleRecord::from(pair_data(None));

        assert_eq!(record.forecast_source_updated_at, Some(None));
    }
}
