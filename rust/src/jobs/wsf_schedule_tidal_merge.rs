//! Typed WSF tidal-cancellation projection into directed schedule slots.

use std::{
    cmp::Ordering,
    collections::{HashMap, hash_map::Entry},
};

use crate::contract::{Crossing, Vessel};

use super::{
    wsf_owned_schedule_crossing::WsfOwnedScheduleCrossing,
    wsf_schedule_pair_refresh::{
        WsfScheduleCancellationReason, WsfSchedulePairSlot, WsfScheduleSlotVessel,
    },
};

/// Carry one parsed tidal cancellation without widening its source fields.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfTidalCancellation {
    pub arrival_id: String,
    pub departure_id: String,
    pub departure_time: f64,
    pub vessel_id: Option<String>,
    pub vessel_name: Option<String>,
    pub vessel_position: Option<f64>,
}

/// Delegate current vessel-cache order and local-time projections to the runtime adapter.
pub trait WsfScheduleTidalMergePort {
    /// Resolve the current cached vessel by its source string ID.
    fn cached_vessel_by_id(&mut self, vessel_id: &str) -> Option<Vessel>;

    /// Return cached vessels in the same order as `values(Vessel.getAll())`.
    fn cached_vessels_in_value_order(&mut self) -> Vec<Vessel>;

    /// Resolve the first matching route's truthy crossing time in minutes.
    fn route_crossing_time_minutes(&mut self, terminal_id: &str, mate_id: &str) -> Option<f64>;

    /// Observe local epoch seconds at the inserted slot's passage check.
    fn local_now_seconds(&mut self) -> f64;

    /// Format the source's server-local weekly sailing identifier.
    fn format_wuid(&mut self, departure_time: f64) -> String;
}

/// Retain the canonical-only fixtures for SameValueZero keys and stable time order.
#[cfg(test)]
pub fn merge_wsf_schedule_tidal_cancellations<P: WsfScheduleTidalMergePort>(
    slots: Vec<WsfSchedulePairSlot<Crossing, Vessel>>,
    cancellations: &[WsfTidalCancellation],
    terminal_id: &str,
    mate_id: &str,
    port: &mut P,
) -> Vec<WsfSchedulePairSlot<Crossing, Vessel>> {
    merge_wsf_schedule_tidal_cancellations_with(
        slots,
        cancellations,
        terminal_id,
        mate_id,
        port,
        cancelled_crossing,
    )
}

/// Merge tidal cancellations while retaining every provider crossing's private observation.
pub fn merge_wsf_owned_schedule_tidal_cancellations<P: WsfScheduleTidalMergePort>(
    slots: Vec<WsfSchedulePairSlot<WsfOwnedScheduleCrossing, Vessel>>,
    cancellations: &[WsfTidalCancellation],
    terminal_id: &str,
    mate_id: &str,
    port: &mut P,
) -> Vec<WsfSchedulePairSlot<WsfOwnedScheduleCrossing, Vessel>> {
    merge_wsf_schedule_tidal_cancellations_with(
        slots,
        cancellations,
        terminal_id,
        mate_id,
        port,
        |cancellation, total_capacity| {
            WsfOwnedScheduleCrossing::from_unsaved_tidal(cancelled_crossing(
                cancellation,
                total_capacity,
            ))
        },
    )
}

/// Share Map replacement and inserted-slot ordering across both crossing representations.
fn merge_wsf_schedule_tidal_cancellations_with<C, P, F>(
    slots: Vec<WsfSchedulePairSlot<C, Vessel>>,
    cancellations: &[WsfTidalCancellation],
    terminal_id: &str,
    mate_id: &str,
    port: &mut P,
    mut build_crossing: F,
) -> Vec<WsfSchedulePairSlot<C, Vessel>>
where
    P: WsfScheduleTidalMergePort,
    F: FnMut(&WsfTidalCancellation, f64) -> C,
{
    let capacity = slots.len() + cancellations.len();
    let mut slots_by_time = Vec::with_capacity(capacity);
    let mut positions = HashMap::with_capacity(capacity);
    // Map construction keeps the first key position while the last duplicate supplies its value
    for slot in slots {
        // SameValueZero makes all NaNs equal and collapses signed zero
        match positions.entry(time_key(slot.time)) {
            Entry::Occupied(entry) => slots_by_time[*entry.get()] = slot,
            Entry::Vacant(entry) => {
                entry.insert(slots_by_time.len());
                slots_by_time.push(slot);
            }
        }
    }
    // source cancellations are applied serially in provider order
    for cancellation in cancellations {
        let vessel = cancellation_vessel(cancellation, port);
        let crossing = build_crossing(cancellation, vessel_vehicle_capacity(&vessel));
        // an existing slot changes only the three fields mutated by the TypeScript source
        let key = time_key(cancellation.departure_time);
        if let Some(&index) = positions.get(&key) {
            let existing = &mut slots_by_time[index];
            existing.cancellation_reason = Some(WsfScheduleCancellationReason::Tidal);
            existing.crossing = Some(crossing);
            existing.vessel = vessel;
            continue;
        }
        let arrival_time = estimated_scheduled_arrival_time(
            cancellation.departure_time,
            terminal_id,
            mate_id,
            port,
        );
        let has_passed = cancellation.departure_time < port.local_now_seconds();
        let wuid = port.format_wuid(cancellation.departure_time);
        positions.insert(key, slots_by_time.len());
        slots_by_time.push(WsfSchedulePairSlot {
            allows_passengers: true,
            allows_vehicles: true,
            arrival_time,
            cancellation_reason: Some(WsfScheduleCancellationReason::Tidal),
            crossing: Some(crossing),
            has_passed,
            mate_id: mate_id.to_owned(),
            time: cancellation.departure_time,
            vessel,
            vessel_position: cancellation.vessel_position,
            wuid,
        });
    }
    // JavaScript's numeric comparator treats NaN differences as equal and its sort is stable
    slots_by_time.sort_by(|left, right| numeric_sort_order(left.time, right.time));
    slots_by_time
}

/// Encode exactly the binary64 equivalence classes used by JavaScript Map keys.
fn time_key(time: f64) -> u64 {
    // signed zero has one key and all NaNs share one key
    if time == 0.0 {
        0
    } else if time.is_nan() {
        f64::NAN.to_bits()
    } else {
        time.to_bits()
    }
}

/// Match the ordering decisions from `(left.time - right.time)`.
fn numeric_sort_order(left: f64, right: f64) -> Ordering {
    let difference = left - right;
    // a NaN comparator result is treated as equality by JavaScript sort
    if difference.is_nan() || difference == 0.0 {
        Ordering::Equal
    } else if difference < 0.0 {
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

/// Resolve ID first, then the first cached name match, then the source's partial fallback.
fn cancellation_vessel<P: WsfScheduleTidalMergePort>(
    cancellation: &WsfTidalCancellation,
    port: &mut P,
) -> WsfScheduleSlotVessel<Vessel> {
    // JavaScript skips the ID lookup only when the optional string is falsey
    if let Some(vessel_id) = cancellation
        .vessel_id
        .as_deref()
        .filter(|id| !id.is_empty())
    {
        // an ID cache hit always wins over any supplied name
        if let Some(vessel) = port.cached_vessel_by_id(vessel_id) {
            return WsfScheduleSlotVessel::Cached(vessel);
        }
    }
    // values lookup selects the first exact cached name in source order
    if let Some(vessel_name) = cancellation.vessel_name.as_deref() {
        // stop at the first name match just like Array.find
        for vessel in port.cached_vessels_in_value_order() {
            // exact string identity preserves case and whitespace
            if vessel.name == vessel_name {
                return WsfScheduleSlotVessel::Cached(vessel);
            }
        }
    }
    WsfScheduleSlotVessel::Fallback {
        abbreviation: cancellation
            .vessel_name
            .clone()
            .unwrap_or_else(|| "Cancelled".to_owned()),
        id: cancellation
            .vessel_id
            .clone()
            .unwrap_or_else(|| "cancelled".to_owned()),
        name: cancellation
            .vessel_name
            .clone()
            .unwrap_or_else(|| "Cancelled sailing".to_owned()),
        speed: 0.0,
        tall_vehicle_capacity: 0.0,
        vehicle_capacity: 0.0,
        vessel_watch_url: String::new(),
    }
}

/// Read the cancelled crossing capacity from either cached or fallback vessel metadata.
fn vessel_vehicle_capacity(vessel: &WsfScheduleSlotVessel<Vessel>) -> f64 {
    match vessel {
        WsfScheduleSlotVessel::Cached(vessel) => vessel.vehicle_capacity,
        WsfScheduleSlotVessel::Fallback {
            vehicle_capacity, ..
        } => *vehicle_capacity,
    }
}

/// Build the exact cancelled crossing fields supplied to `Crossing.build`.
fn cancelled_crossing(cancellation: &WsfTidalCancellation, total_capacity: f64) -> Crossing {
    Crossing {
        arrival_id: cancellation.arrival_id.clone(),
        departure_delta: Some(0.0),
        departure_id: cancellation.departure_id.clone(),
        departure_time: cancellation.departure_time,
        drive_up_capacity: 0.0,
        capacity_report_updated_at: None,
        has_drive_up: false,
        has_reservations: false,
        is_cancelled: true,
        reservable_capacity: 0.0,
        total_capacity,
        vessel_id: None,
        vessel_name: None,
    }
}

/// Compute the source's route-time fallback for an inserted cancellation.
fn estimated_scheduled_arrival_time<P: WsfScheduleTidalMergePort>(
    departure_time: f64,
    terminal_id: &str,
    mate_id: &str,
    port: &mut P,
) -> Option<f64> {
    let crossing_time = port.route_crossing_time_minutes(terminal_id, mate_id)?;
    // JavaScript rejects zero and NaN because both are falsey
    if crossing_time == 0.0 || crossing_time.is_nan() {
        return None;
    }
    Some(departure_time + crossing_time * 60.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::VesselInfo;
    use crate::jobs::{
        forecast_live_crossing::{ForecastLiveCrossing, LiveCrossingValue},
        forecast_worker_input::{
            ForecastCapacityReportingStartedAtObservation,
            ForecastWorkerPrivateCrossingObservation, ForecastWorkerRawRouteId,
        },
    };

    /// Construct one generated vessel while retaining distinct identity and capacity.
    fn vessel(id: &str, name: &str, capacity: f64) -> Vessel {
        Vessel {
            abbreviation: name.to_owned(),
            arriving_terminal_id: None,
            departing_terminal_id: None,
            beam: String::new(),
            class_id: String::new(),
            departed_time: None,
            departure_delta: None,
            scheduled_departure_time: None,
            gps_delay: None,
            docked_time: None,
            estimated_arrival_time: None,
            has_car_deck_restroom: false,
            has_elevator: false,
            has_galley: false,
            has_restroom: false,
            has_wi_fi: false,
            heading: None,
            horsepower: 0.0,
            id: id.to_owned(),
            in_maintenance: false,
            in_service: true,
            info: VesselInfo {
                ada: None,
                crossing: None,
            },
            is_ada_accessible: false,
            is_at_dock: None,
            length: None,
            location: None,
            max_clearance: 0.0,
            mmsi: None,
            name: name.to_owned(),
            passenger_capacity: 0.0,
            speed: 0.0,
            tall_vehicle_capacity: 0.0,
            vessel_watch_url: String::new(),
            vehicle_capacity: capacity,
            weight: 0.0,
            year_built: 0.0,
            year_rebuilt: None,
        }
    }

    /// Construct one ordinary slot with observable fields that an update must retain.
    fn slot(time: f64, label: &str) -> WsfSchedulePairSlot<Crossing, Vessel> {
        WsfSchedulePairSlot {
            allows_passengers: false,
            allows_vehicles: false,
            arrival_time: Some(time + 1.0),
            cancellation_reason: None,
            crossing: None,
            has_passed: false,
            mate_id: "old-mate".to_owned(),
            time,
            vessel: WsfScheduleSlotVessel::Fallback {
                abbreviation: label.to_owned(),
                id: label.to_owned(),
                name: label.to_owned(),
                speed: 0.0,
                tall_vehicle_capacity: 0.0,
                vehicle_capacity: 0.0,
                vessel_watch_url: String::new(),
            },
            vessel_position: Some(99.0),
            wuid: label.to_owned(),
        }
    }

    /// Construct one owned provider crossing with distinguishable public and private values.
    fn owned_crossing(total_capacity: f64, reporting_started_at: f64) -> WsfOwnedScheduleCrossing {
        WsfOwnedScheduleCrossing::from_live(
            ForecastLiveCrossing {
                arrival_id: "11".to_owned(),
                departure_delta: None,
                departure_id: "17".to_owned(),
                departure_time: 200.0,
                drive_up_capacity: LiveCrossingValue::Value(10.0),
                capacity_report_updated_at: None,
                has_drive_up: LiveCrossingValue::Value(true),
                has_reservations: LiveCrossingValue::Value(false),
                is_cancelled: LiveCrossingValue::Value(false),
                reservable_capacity: LiveCrossingValue::Value(0.0),
                total_capacity: LiveCrossingValue::Value(total_capacity),
                vessel_id: None,
                vessel_name: None,
            },
            ForecastWorkerPrivateCrossingObservation {
                arrival_id: ForecastWorkerRawRouteId::Int4(11),
                capacity_reporting_started_at:
                    ForecastCapacityReportingStartedAtObservation::Number(reporting_started_at),
                departure_id: ForecastWorkerRawRouteId::Int4(17),
            },
        )
        .expect("fixture private IDs match its public crossing")
    }

    /// Construct one ordinary owned slot while retaining its provider crossing observation.
    fn owned_slot(
        time: f64,
        label: &str,
        crossing: Option<WsfOwnedScheduleCrossing>,
    ) -> WsfSchedulePairSlot<WsfOwnedScheduleCrossing, Vessel> {
        WsfSchedulePairSlot {
            allows_passengers: false,
            allows_vehicles: false,
            arrival_time: Some(time + 1.0),
            cancellation_reason: None,
            crossing,
            has_passed: false,
            mate_id: "old-mate".to_owned(),
            time,
            vessel: WsfScheduleSlotVessel::Fallback {
                abbreviation: label.to_owned(),
                id: label.to_owned(),
                name: label.to_owned(),
                speed: 0.0,
                tall_vehicle_capacity: 0.0,
                vehicle_capacity: 0.0,
                vessel_watch_url: String::new(),
            },
            vessel_position: Some(99.0),
            wuid: label.to_owned(),
        }
    }

    #[derive(Default)]
    struct Port {
        calls: Vec<String>,
        vessels: Vec<Vessel>,
    }

    impl WsfScheduleTidalMergePort for Port {
        /// Resolve a fixture vessel while exposing truthy ID lookup order.
        fn cached_vessel_by_id(&mut self, vessel_id: &str) -> Option<Vessel> {
            self.calls.push(format!("id:{vessel_id}"));
            self.vessels
                .iter()
                .find(|vessel| vessel.id == vessel_id)
                .cloned()
        }

        /// Clone fixture vessels in insertion order for exact first-name selection.
        fn cached_vessels_in_value_order(&mut self) -> Vec<Vessel> {
            self.calls.push("values".to_owned());
            self.vessels.clone()
        }

        /// Return a deterministic route time while recording exact route IDs.
        fn route_crossing_time_minutes(&mut self, terminal_id: &str, mate_id: &str) -> Option<f64> {
            self.calls.push(format!("route:{terminal_id}:{mate_id}"));
            Some(35.0)
        }

        /// Return the held local clock after route projection.
        fn local_now_seconds(&mut self) -> f64 {
            self.calls.push("clock".to_owned());
            250.0
        }

        /// Return a deterministic WUID after the passage check.
        fn format_wuid(&mut self, departure_time: f64) -> String {
            self.calls.push(format!("wuid:{departure_time}"));
            format!("wuid-{departure_time}")
        }
    }

    /// Prove duplicate Map keys retain first position, last value, and in-place tidal mutation.
    #[test]
    fn duplicate_slot_uses_last_value_without_reordering() {
        let mut port = Port {
            vessels: vec![vessel("7", "Salish", 64.0)],
            ..Port::default()
        };
        let slots = vec![
            slot(200.0, "first"),
            slot(100.0, "early"),
            slot(200.0, "last"),
        ];
        let cancellations = [WsfTidalCancellation {
            arrival_id: "11".to_owned(),
            departure_id: "17".to_owned(),
            departure_time: 200.0,
            vessel_id: Some("7".to_owned()),
            vessel_name: Some("wrong name".to_owned()),
            vessel_position: Some(1.0),
        }];

        let merged =
            merge_wsf_schedule_tidal_cancellations(slots, &cancellations, "17", "11", &mut port);

        assert_eq!(
            merged.iter().map(|slot| slot.time).collect::<Vec<_>>(),
            vec![100.0, 200.0]
        );
        let cancelled = &merged[1];
        assert_eq!(cancelled.arrival_time, Some(201.0));
        assert_eq!(cancelled.vessel_position, Some(99.0));
        assert_eq!(cancelled.wuid, "last");
        assert_eq!(
            cancelled.cancellation_reason,
            Some(WsfScheduleCancellationReason::Tidal)
        );
        assert_eq!(
            cancelled
                .crossing
                .as_ref()
                .map(|crossing| crossing.total_capacity),
            Some(64.0)
        );
        assert_eq!(port.calls, vec!["id:7"]);
    }

    /// Prove owned crossings survive duplicate replacement while tidal rows receive exact private shape.
    #[test]
    fn owned_merge_preserves_provider_private_rows_and_authors_tidal_private_shape() {
        let mut port = Port::default();
        let slots = vec![
            owned_slot(200.0, "first", Some(owned_crossing(10.0, 1.0))),
            owned_slot(100.0, "tidal target", Some(owned_crossing(15.0, 2.0))),
            owned_slot(200.0, "last", Some(owned_crossing(20.0, 3.0))),
        ];
        let cancellations = [WsfTidalCancellation {
            arrival_id: "11".to_owned(),
            departure_id: "17".to_owned(),
            departure_time: 100.0,
            vessel_id: None,
            vessel_name: None,
            vessel_position: None,
        }];

        let merged = merge_wsf_owned_schedule_tidal_cancellations(
            slots,
            &cancellations,
            "17",
            "11",
            &mut port,
        );

        assert_eq!(
            merged.iter().map(|slot| slot.time).collect::<Vec<_>>(),
            vec![100.0, 200.0]
        );
        let tidal = merged[0]
            .crossing
            .as_ref()
            .expect("tidal replacement owns its crossing");
        assert_eq!(tidal.public().is_cancelled, LiveCrossingValue::Value(true));
        assert_eq!(
            tidal.private(),
            &ForecastWorkerPrivateCrossingObservation {
                arrival_id: ForecastWorkerRawRouteId::Text("11".to_owned()),
                capacity_reporting_started_at:
                    ForecastCapacityReportingStartedAtObservation::Absent,
                departure_id: ForecastWorkerRawRouteId::Text("17".to_owned()),
            }
        );
        let retained = merged[1]
            .crossing
            .as_ref()
            .expect("last duplicate provider crossing is retained");
        assert_eq!(
            retained.public().total_capacity,
            LiveCrossingValue::Value(20.0)
        );
        assert_eq!(
            retained.private().capacity_reporting_started_at,
            ForecastCapacityReportingStartedAtObservation::Number(3.0)
        );
        assert_eq!(
            retained.private().arrival_id,
            ForecastWorkerRawRouteId::Int4(11)
        );
        assert_eq!(
            retained.private().departure_id,
            ForecastWorkerRawRouteId::Int4(17)
        );
    }

    /// Prove first-name selection, inserted-slot timing, cancelled fields, and source call order.
    #[test]
    fn inserted_slot_uses_first_name_match_and_source_fields() {
        let mut port = Port {
            vessels: vec![vessel("1", "Salish", 60.0), vessel("2", "Salish", 90.0)],
            ..Port::default()
        };
        let cancellations = [WsfTidalCancellation {
            arrival_id: "11".to_owned(),
            departure_id: "17".to_owned(),
            departure_time: 200.0,
            vessel_id: Some("missing".to_owned()),
            vessel_name: Some("Salish".to_owned()),
            vessel_position: Some(2.0),
        }];

        let merged = merge_wsf_schedule_tidal_cancellations(
            vec![slot(300.0, "later")],
            &cancellations,
            "17",
            "11",
            &mut port,
        );

        let cancelled = &merged[0];
        assert!(cancelled.allows_passengers);
        assert!(cancelled.allows_vehicles);
        assert_eq!(cancelled.arrival_time, Some(2_300.0));
        assert!(cancelled.has_passed);
        assert_eq!(cancelled.mate_id, "11");
        assert_eq!(cancelled.vessel_position, Some(2.0));
        assert_eq!(cancelled.wuid, "wuid-200");
        let crossing = cancelled
            .crossing
            .as_ref()
            .expect("inserted cancellation has crossing");
        assert_eq!(crossing.arrival_id, "11");
        assert_eq!(crossing.departure_id, "17");
        assert_eq!(crossing.departure_delta, Some(0.0));
        assert!(crossing.is_cancelled);
        assert!(!crossing.has_drive_up);
        assert!(!crossing.has_reservations);
        assert_eq!(crossing.drive_up_capacity, 0.0);
        assert_eq!(crossing.reservable_capacity, 0.0);
        assert_eq!(crossing.total_capacity, 60.0);
        assert_eq!(
            port.calls,
            vec!["id:missing", "values", "route:17:11", "clock", "wuid:200",]
        );
    }

    /// Prove falsey-ID lookup skipping, nullish fallback strings, zero capacity, and SameValueZero.
    #[test]
    fn fallback_preserves_empty_strings_and_collapses_nan_keys() {
        let mut port = Port::default();
        let cancellations = [WsfTidalCancellation {
            arrival_id: "11".to_owned(),
            departure_id: "17".to_owned(),
            departure_time: f64::NAN,
            vessel_id: Some(String::new()),
            vessel_name: Some(String::new()),
            vessel_position: None,
        }];

        let merged = merge_wsf_schedule_tidal_cancellations(
            vec![slot(f64::NAN, "first"), slot(f64::NAN, "last")],
            &cancellations,
            "17",
            "11",
            &mut port,
        );

        assert_eq!(merged.len(), 1);
        assert!(merged[0].time.is_nan());
        assert_eq!(merged[0].wuid, "last");
        assert_eq!(merged[0].vessel_position, Some(99.0));
        assert_eq!(
            merged[0]
                .crossing
                .as_ref()
                .map(|crossing| crossing.total_capacity),
            Some(0.0)
        );
        assert_eq!(
            merged[0].vessel,
            WsfScheduleSlotVessel::Fallback {
                abbreviation: String::new(),
                id: String::new(),
                name: String::new(),
                speed: 0.0,
                tall_vehicle_capacity: 0.0,
                vehicle_capacity: 0.0,
                vessel_watch_url: String::new(),
            }
        );
        assert_eq!(port.calls, vec!["values"]);
    }
}
