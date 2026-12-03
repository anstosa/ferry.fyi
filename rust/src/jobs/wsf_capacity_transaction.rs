//! WSF capacity physical-group preparation and transaction decisions.

use std::convert::Infallible;

use super::wsf_capacity_refresh::{
    CapacityCommittedLink, CapacityGroupCommit, CapacityGroupInput, CapacityGroupStats,
    CapacityReportingState, capacity_reporting_started_at, capacity_reporting_state,
    normalize_raw_capacity_count,
};

pub const CAPACITY_EARLY_DEPARTURE_TOLERANCE_SECONDS: f64 = 5.0 * 60.0;
pub const CAPACITY_INPUT_SCHEMA_VERSION: &str = "capacity-input-v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityObservationSourceKind {
    WsfDirect,
    RepairDerived,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityObservationRepairReason {
    DelayedPredecessorMissing,
}

/// Carry one complete immutable capacity observation row.
#[derive(Clone, Debug, PartialEq)]
pub struct CapacityObservation {
    pub allocation_group_id: Option<String>,
    pub arrival_id: String,
    pub departure_estimate_drive_up_spaces: Option<f64>,
    pub departure_id: String,
    pub departure_time: i64,
    pub drive_up_displayed: bool,
    pub drive_up_spaces: Option<f64>,
    pub forecast_full_probability: Option<f64>,
    pub forecast_full_risk: Option<String>,
    pub forecast_source: Option<String>,
    pub is_cancelled: bool,
    pub max_space_count: Option<f64>,
    pub model_input_schema_version: String,
    pub poll_id: String,
    pub projected_departure_at: f64,
    pub provider_reported_at: Option<i64>,
    pub received_at: i64,
    pub repair_reason: Option<CapacityObservationRepairReason>,
    pub reporting_started_at_receipt: Option<f64>,
    pub reporting_state_at_receipt: CapacityReportingState,
    pub reservable_displayed: bool,
    pub reservable_spaces: Option<f64>,
    pub source_kind: CapacityObservationSourceKind,
    pub trigger_allocation_group_id: Option<String>,
    pub trigger_poll_id: Option<String>,
    pub usable_for_fill_label: bool,
    pub vessel_id: Option<String>,
}

/// Snapshot the causal forecast fields visible on one schedule slot.
#[derive(Clone, Debug, PartialEq)]
pub struct CapacitySlotReceipt {
    pub crossing_reporting_started_at: Option<f64>,
    pub estimate_drive_up_capacity: Option<f64>,
    pub forecast_full_probability: Option<f64>,
    pub forecast_full_risk: Option<String>,
    pub forecast_source: Option<String>,
    pub projected_departure_at: f64,
}

#[derive(Clone, Debug)]
pub struct CapacityScheduleReceipt<S> {
    pub schedule: S,
    pub slot: Option<CapacitySlotReceipt>,
}

#[derive(Clone, Debug)]
pub struct PreparedCapacityArrival<S> {
    pub arrival_id: String,
    pub direct_observation: CapacityObservation,
    pub schedule: Option<S>,
    pub slot_present: bool,
}

#[derive(Clone, Debug)]
pub struct PreparedCapacityGroup<S> {
    pub arrivals: Vec<PreparedCapacityArrival<S>>,
    pub input: CapacityGroupInput,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CapacityVesselSnapshot {
    pub departed_time: Option<f64>,
    pub departing_terminal_id: Option<String>,
    pub name: String,
    pub scheduled_departure_time: Option<f64>,
}

/// Preserve one latest-state crossing write.
#[derive(Clone, Debug, PartialEq)]
pub struct CapacityCrossingMutation {
    pub arrival_id: String,
    pub capacity_report_updated_at: i64,
    pub capacity_reporting_started_at: Option<f64>,
    pub departure_delta: Option<f64>,
    pub departure_id: String,
    pub departure_time: i64,
    pub drive_up_capacity: Option<f64>,
    pub has_drive_up: bool,
    pub has_reservations: bool,
    pub is_cancelled: bool,
    pub reservable_capacity: Option<f64>,
    pub total_capacity: f64,
    pub vessel_id: Option<String>,
    pub vessel_name: Option<String>,
}

/// Snapshot existing and predecessor facts used by transaction decisions.
#[derive(Clone, Debug, PartialEq)]
pub struct CapacityCrossingState {
    pub arrival_id: String,
    pub capacity_reporting_started_at: Option<f64>,
    pub departure_delta: Option<f64>,
    pub departure_id: String,
    pub departure_time: i64,
    pub has_drive_up: bool,
    pub has_passed: bool,
    pub has_reservations: bool,
    pub is_cancelled: bool,
    pub is_empty: bool,
    pub is_full: bool,
    pub total_capacity: f64,
    pub vessel_id: Option<String>,
}

/// Preserve nullable stored repair inputs without manufacturing model defaults.
pub(crate) struct CapacityRepairObservationState {
    pub arrival_id: String,
    pub capacity_reporting_started_at: Option<f64>,
    pub departure_delta: Option<f64>,
    pub departure_id: String,
    pub departure_time: i64,
    pub has_drive_up: bool,
    pub has_reservations: bool,
    pub is_cancelled: bool,
    pub max_space_count: Option<f64>,
    pub vessel_id: Option<String>,
}

pub trait CapacityArrivalPreparationEffects {
    type Schedule: Clone;

    /// Resolve one cached schedule and its exact departure slot receipt.
    fn schedule_receipt(
        &mut self,
        departure_id: &str,
        arrival_id: &str,
        departure_time: i64,
    ) -> Option<CapacityScheduleReceipt<Self::Schedule>>;
}

pub trait CapacityGroupTransactionStore {
    type Crossing;
    type Error;
    type Schedule: Clone;

    /// Insert every direct observation before mutable crossing work.
    fn insert_observations(
        &mut self,
        observations: &[CapacityObservation],
    ) -> Result<(), Self::Error>;

    /// find or create one latest-state crossing with complete defaults
    fn find_or_create_crossing(
        &mut self,
        mutation: &CapacityCrossingMutation,
    ) -> Result<(Self::Crossing, bool), Self::Error>;

    /// read current transaction-local crossing facts
    fn crossing_state(&mut self, crossing: &Self::Crossing) -> CapacityCrossingState;

    /// update one existing crossing inside the callback attempt
    fn update_crossing(
        &mut self,
        crossing: &mut Self::Crossing,
        mutation: &CapacityCrossingMutation,
    ) -> Result<(), Self::Error>;

    /// find the prior crossing only when a cached schedule exists
    fn previous_crossing(
        &mut self,
        departure_id: &str,
        arrival_id: &str,
        departure_time: i64,
    ) -> Result<Option<Self::Crossing>, Self::Error>;

    /// set both previous crossing capacity components to zero
    fn mark_previous_crossing_full(&mut self, crossing: &Self::Crossing)
    -> Result<(), Self::Error>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityTransactionPhase {
    InsertDirectObservations,
    FindOrCreateCrossing,
    UpdateCrossing,
    FindPreviousCrossing,
    InsertRepairObservation,
    MarkPreviousCrossingFull,
}

#[derive(Debug, Eq, PartialEq)]
pub struct CapacityTransactionError<E> {
    pub phase: CapacityTransactionPhase,
    pub processed_arrivals: usize,
    pub source: E,
    pub staged_stats: CapacityGroupStats,
}

/// Name the generic callback result without hiding either committed handle type.
pub type CapacityTransactionResult<S, C, E> =
    Result<CapacityGroupCommit<S, C>, CapacityTransactionError<E>>;

/// Prepare immutable observations and cache handles before transaction retry.
pub fn prepare_capacity_group<E: CapacityArrivalPreparationEffects>(
    input: CapacityGroupInput,
    effects: &mut E,
) -> PreparedCapacityGroup<E::Schedule> {
    try_prepare_capacity_group(input, |departure, arrival, time| {
        Ok::<_, Infallible>(effects.schedule_receipt(departure, arrival, time))
    })
    .unwrap_or_else(|never| match never {})
}

/// Keep missing schedule observations distinct from receipt authority failures.
pub fn try_prepare_capacity_group<S, E>(
    input: CapacityGroupInput,
    mut schedule_receipt: impl FnMut(&str, &str, i64) -> Result<Option<CapacityScheduleReceipt<S>>, E>,
) -> Result<PreparedCapacityGroup<S>, E> {
    let mut arrivals = Vec::with_capacity(input.arrival_ids.len());
    // preparation occurs once so retries reuse the same causal receipt
    for arrival_id in &input.arrival_ids {
        let receipt = schedule_receipt(&input.departure_id, arrival_id, input.departure_time)?;
        let slot = receipt.as_ref().and_then(|receipt| receipt.slot.as_ref());
        let started_at = capacity_reporting_started_at(
            slot.and_then(|slot| slot.crossing_reporting_started_at),
            input.received_at as f64,
            input.reported_available,
            input.space.max_space_count,
        );
        let state = capacity_reporting_state(started_at, input.reported_available, &input.space);
        let drive_up_spaces = normalize_raw_capacity_count(input.space.drive_up_space_count);
        let direct_observation = CapacityObservation {
            allocation_group_id: Some(input.allocation_group_id.clone()),
            arrival_id: arrival_id.clone(),
            departure_estimate_drive_up_spaces: slot
                .and_then(|slot| normalize_raw_capacity_count(slot.estimate_drive_up_capacity)),
            departure_id: input.departure_id.clone(),
            departure_time: input.departure_time,
            drive_up_displayed: input.space.display_drive_up_space,
            drive_up_spaces,
            forecast_full_probability: slot
                .and_then(|slot| slot.forecast_full_probability)
                .filter(|probability| probability.is_finite()),
            forecast_full_risk: slot.and_then(|slot| slot.forecast_full_risk.clone()),
            forecast_source: slot.and_then(|slot| slot.forecast_source.clone()),
            is_cancelled: input.is_cancelled,
            max_space_count: normalize_raw_capacity_count(Some(input.space.max_space_count)),
            model_input_schema_version: CAPACITY_INPUT_SCHEMA_VERSION.to_owned(),
            poll_id: input.poll_id.clone(),
            projected_departure_at: slot.map_or(input.departure_time as f64, |slot| {
                slot.projected_departure_at.floor()
            }),
            provider_reported_at: None,
            received_at: input.received_at,
            repair_reason: None,
            reporting_started_at_receipt: started_at,
            reporting_state_at_receipt: state,
            reservable_displayed: input.space.display_reservable_space,
            reservable_spaces: normalize_raw_capacity_count(input.space.reservable_space_count),
            source_kind: CapacityObservationSourceKind::WsfDirect,
            trigger_allocation_group_id: None,
            trigger_poll_id: None,
            usable_for_fill_label: state == CapacityReportingState::Active
                && input.space.display_drive_up_space
                && drive_up_spaces.is_some()
                && !input.is_cancelled,
            vessel_id: input.vessel_id.clone(),
        };
        let slot_present = slot.is_some();
        arrivals.push(PreparedCapacityArrival {
            arrival_id: arrival_id.clone(),
            direct_observation,
            schedule: receipt.map(|receipt| receipt.schedule),
            slot_present,
        });
    }
    Ok(PreparedCapacityGroup { arrivals, input })
}

/// Execute one callback attempt; the caller owns commit, rollback, and retry.
pub fn execute_capacity_group_attempt<E: CapacityGroupTransactionStore>(
    prepared: &PreparedCapacityGroup<E::Schedule>,
    vessel: Option<&CapacityVesselSnapshot>,
    store: &mut E,
) -> CapacityTransactionResult<E::Schedule, E::Crossing, E::Error> {
    let direct_observations = prepared
        .arrivals
        .iter()
        .map(|arrival| arrival.direct_observation.clone())
        .collect::<Vec<_>>();
    let mut stats = CapacityGroupStats::default();
    store
        .insert_observations(&direct_observations)
        .map_err(|source| {
            transaction_error(
                CapacityTransactionPhase::InsertDirectObservations,
                0,
                stats,
                source,
            )
        })?;
    let departure_delta = crossing_departure_delta(
        vessel,
        prepared.input.departure_time,
        &prepared.input.departure_id,
        prepared.input.received_at,
    );
    let mut links = Vec::with_capacity(prepared.arrivals.len());
    let mut repaired_crossings = Vec::new();
    // arrivals mutate crossing and predecessor rows serially
    for arrival in &prepared.arrivals {
        let base = crossing_mutation(prepared, arrival, vessel, departure_delta);
        let (mut crossing, was_created) =
            store.find_or_create_crossing(&base).map_err(|source| {
                transaction_error(
                    CapacityTransactionPhase::FindOrCreateCrossing,
                    links.len(),
                    stats,
                    source,
                )
            })?;
        // created rows already have defaults; existing rows update in place
        if was_created {
            stats.created_crossings += 1;
        } else {
            let current = store.crossing_state(&crossing);
            let update = existing_crossing_mutation(base, &current, prepared, departure_delta);
            store
                .update_crossing(&mut crossing, &update)
                .map_err(|source| {
                    transaction_error(
                        CapacityTransactionPhase::UpdateCrossing,
                        links.len(),
                        stats,
                        source,
                    )
                })?;
            stats.updated_crossings += 1;
        }
        let current = store.crossing_state(&crossing);
        // missing schedules preserve database state but skip predecessor repair
        let previous = if arrival.schedule.is_none() {
            stats.missing_schedule_links += 1;
            None
        } else {
            store
                .previous_crossing(
                    &prepared.input.departure_id,
                    &arrival.arrival_id,
                    prepared.input.departure_time,
                )
                .map_err(|source| {
                    transaction_error(
                        CapacityTransactionPhase::FindPreviousCrossing,
                        links.len(),
                        stats,
                        source,
                    )
                })?
        };
        // repair only an unpassed non-full predecessor before a nonempty row
        if let Some(previous) = previous {
            let previous_state = store.crossing_state(&previous);
            // all source predicates gate repair evidence and mutation
            if !previous_state.has_passed && !previous_state.is_full && !current.is_empty {
                let repair = repair_observation(
                    &previous_state,
                    prepared.input.received_at,
                    &prepared.input.allocation_group_id,
                    &prepared.input.poll_id,
                );
                store.insert_observations(&[repair]).map_err(|source| {
                    transaction_error(
                        CapacityTransactionPhase::InsertRepairObservation,
                        links.len(),
                        stats,
                        source,
                    )
                })?;
                store
                    .mark_previous_crossing_full(&previous)
                    .map_err(|source| {
                        transaction_error(
                            CapacityTransactionPhase::MarkPreviousCrossingFull,
                            links.len(),
                            stats,
                            source,
                        )
                    })?;
                repaired_crossings.push(previous);
                stats.marked_previous_full += 1;
            }
        }
        links.push(CapacityCommittedLink {
            crossing,
            schedule: arrival.schedule.clone(),
            slot_present: arrival.slot_present,
        });
    }
    Ok(CapacityGroupCommit {
        links,
        repaired_crossings,
        stats,
    })
}

/// Build the complete latest-state mutation shared by sync and async transaction owners.
pub(crate) fn crossing_mutation<S>(
    prepared: &PreparedCapacityGroup<S>,
    arrival: &PreparedCapacityArrival<S>,
    vessel: Option<&CapacityVesselSnapshot>,
    departure_delta: Option<f64>,
) -> CapacityCrossingMutation {
    CapacityCrossingMutation {
        arrival_id: arrival.arrival_id.clone(),
        capacity_report_updated_at: prepared.input.received_at,
        capacity_reporting_started_at: arrival.direct_observation.reporting_started_at_receipt,
        departure_delta,
        departure_id: prepared.input.departure_id.clone(),
        departure_time: prepared.input.departure_time,
        drive_up_capacity: prepared.input.space.drive_up_space_count,
        has_drive_up: prepared.input.space.display_drive_up_space,
        has_reservations: prepared.input.space.display_reservable_space,
        is_cancelled: prepared.input.is_cancelled,
        reservable_capacity: prepared.input.space.reservable_space_count,
        total_capacity: prepared.input.space.max_space_count,
        vessel_id: prepared.input.vessel_id.clone(),
        vessel_name: vessel.map(|vessel| vessel.name.clone()),
    }
}

/// Apply the source's retained-delay and reporting-start decisions to an existing row.
pub(crate) fn existing_crossing_mutation<S>(
    mutation: CapacityCrossingMutation,
    current: &CapacityCrossingState,
    prepared: &PreparedCapacityGroup<S>,
    departure_delta: Option<f64>,
) -> CapacityCrossingMutation {
    existing_crossing_mutation_values(
        mutation,
        current.departure_delta,
        current.capacity_reporting_started_at,
        prepared,
        departure_delta,
    )
}

/// Apply existing nullable values without manufacturing the row's unrelated required fields.
pub(crate) fn existing_crossing_mutation_values<S>(
    mut mutation: CapacityCrossingMutation,
    current_departure_delta: Option<f64>,
    current_reporting_started_at: Option<f64>,
    prepared: &PreparedCapacityGroup<S>,
    departure_delta: Option<f64>,
) -> CapacityCrossingMutation {
    let previous_delta = retained_previous_departure_delta(
        current_departure_delta,
        prepared.input.departure_time,
        prepared.input.received_at,
    );
    mutation.departure_delta = departure_delta.or(previous_delta);
    mutation.capacity_reporting_started_at = capacity_reporting_started_at(
        current_reporting_started_at,
        prepared.input.received_at as f64,
        prepared.input.reported_available,
        prepared.input.space.max_space_count,
    );
    mutation
}

/// Derive delay only from the exact observed vessel departure event.
pub fn crossing_departure_delta(
    vessel: Option<&CapacityVesselSnapshot>,
    departure_time: i64,
    departure_id: &str,
    observed_at: i64,
) -> Option<f64> {
    let vessel = vessel?;
    let departed = vessel.departed_time?;
    let scheduled = vessel.scheduled_departure_time?;
    // all event identity and observation-window facts must match
    if !departed.is_finite()
        || departed <= 0.0
        || departed < departure_time as f64 - CAPACITY_EARLY_DEPARTURE_TOLERANCE_SECONDS
        || departed > observed_at as f64
        || !scheduled.is_finite()
        || scheduled != departure_time as f64
        || vessel.departing_terminal_id.as_deref() != Some(departure_id)
    {
        return None;
    }
    Some(departed - scheduled)
}

/// Retain only confirmed historical delay projections.
pub fn retained_previous_departure_delta(
    departure_delta: Option<f64>,
    departure_time: i64,
    observed_at: i64,
) -> Option<f64> {
    departure_delta.filter(|delta| {
        delta.is_finite()
            && *delta >= -CAPACITY_EARLY_DEPARTURE_TOLERANCE_SECONDS
            && departure_time as f64 + *delta <= observed_at as f64
    })
}

/// Build synthetic predecessor evidence without labeling it direct.
pub(crate) fn repair_observation(
    previous: &CapacityCrossingState,
    received_at: i64,
    trigger_allocation_group_id: &str,
    trigger_poll_id: &str,
) -> CapacityObservation {
    repair_observation_from_state(
        &CapacityRepairObservationState {
            arrival_id: previous.arrival_id.clone(),
            capacity_reporting_started_at: previous.capacity_reporting_started_at,
            departure_delta: previous.departure_delta,
            departure_id: previous.departure_id.clone(),
            departure_time: previous.departure_time,
            has_drive_up: previous.has_drive_up,
            has_reservations: previous.has_reservations,
            is_cancelled: previous.is_cancelled,
            max_space_count: Some(previous.total_capacity),
            vessel_id: previous.vessel_id.clone(),
        },
        received_at,
        trigger_allocation_group_id,
        trigger_poll_id,
    )
}

/// Build synthetic predecessor evidence while retaining a nullable stored total.
pub(crate) fn repair_observation_from_state(
    previous: &CapacityRepairObservationState,
    received_at: i64,
    trigger_allocation_group_id: &str,
    trigger_poll_id: &str,
) -> CapacityObservation {
    CapacityObservation {
        allocation_group_id: None,
        arrival_id: previous.arrival_id.clone(),
        departure_estimate_drive_up_spaces: None,
        departure_id: previous.departure_id.clone(),
        departure_time: previous.departure_time,
        drive_up_displayed: previous.has_drive_up,
        drive_up_spaces: Some(0.0),
        forecast_full_probability: None,
        forecast_full_risk: None,
        forecast_source: None,
        is_cancelled: previous.is_cancelled,
        max_space_count: normalize_raw_capacity_count(previous.max_space_count),
        model_input_schema_version: CAPACITY_INPUT_SCHEMA_VERSION.to_owned(),
        poll_id: trigger_poll_id.to_owned(),
        projected_departure_at: previous.departure_time as f64
            + previous
                .departure_delta
                .filter(|delta| delta.is_finite())
                .unwrap_or(0.0),
        provider_reported_at: None,
        received_at,
        repair_reason: Some(CapacityObservationRepairReason::DelayedPredecessorMissing),
        reporting_started_at_receipt: previous.capacity_reporting_started_at,
        reporting_state_at_receipt: CapacityReportingState::Unknown,
        reservable_displayed: previous.has_reservations,
        reservable_spaces: Some(0.0),
        source_kind: CapacityObservationSourceKind::RepairDerived,
        trigger_allocation_group_id: Some(trigger_allocation_group_id.to_owned()),
        trigger_poll_id: Some(trigger_poll_id.to_owned()),
        usable_for_fill_label: false,
        vessel_id: previous.vessel_id.clone(),
    }
}

/// construct one phase-tagged callback rejection
fn transaction_error<E>(
    phase: CapacityTransactionPhase,
    processed_arrivals: usize,
    staged_stats: CapacityGroupStats,
    source: E,
) -> CapacityTransactionError<E> {
    CapacityTransactionError {
        phase,
        processed_arrivals,
        source,
        staged_stats,
    }
}

#[cfg(test)]
mod tests {
    use super::super::wsf_capacity_refresh::WsfCapacitySpace;
    use super::*;

    const NODE_SOURCE: &str = include_str!("../../../server/lib/wsf/updateCapacity.ts");

    // prove schedule receipt fields and identities are fixed before retries
    #[test]
    fn preparation_projects_schedule_and_slot_receipt_fields() {
        let mut effects = PreparationEffects;
        let prepared = prepare_capacity_group(group_input(), &mut effects);
        assert_eq!(prepared.arrivals.len(), 2);
        let direct = &prepared.arrivals[0].direct_observation;
        assert_eq!(direct.allocation_group_id.as_deref(), Some("allocation-id"));
        assert_eq!(direct.poll_id, "poll-id");
        assert_eq!(direct.departure_estimate_drive_up_spaces, Some(42.0));
        assert_eq!(direct.forecast_full_probability, Some(0.8));
        assert_eq!(direct.projected_departure_at, 2_009.0);
        assert_eq!(direct.reporting_started_at_receipt, Some(3_000.0));
        assert_eq!(
            direct.reporting_state_at_receipt,
            CapacityReportingState::Active
        );
        assert!(direct.usable_for_fill_label);
        let missing = &prepared.arrivals[1].direct_observation;
        assert_eq!(missing.projected_departure_at, 2_000.0);
        assert_eq!(missing.departure_estimate_drive_up_spaces, None);
        assert_eq!(missing.allocation_group_id, direct.allocation_group_id);
        assert_eq!(missing.poll_id, direct.poll_id);
        assert!(NODE_SOURCE.contains("arrivalWork.map(({ directObservation })"));
    }

    // prove direct evidence precedes serial crossing and repair writes
    #[test]
    fn attempt_inserts_direct_evidence_before_crossing_and_repair_writes() {
        let mut preparation = PreparationEffects;
        let prepared = prepare_capacity_group(group_input(), &mut preparation);
        let mut store = Store::successful();
        let commit =
            execute_capacity_group_attempt(&prepared, Some(&matching_vessel()), &mut store)
                .unwrap();
        assert_eq!(
            commit.stats,
            CapacityGroupStats {
                created_crossings: 1,
                marked_previous_full: 1,
                missing_schedule_links: 1,
                updated_crossings: 1,
            }
        );
        assert_eq!(commit.links.len(), 2);
        assert_eq!(commit.repaired_crossings.len(), 1);
        assert_eq!(
            store.calls,
            vec![
                Call::Insert(vec![CapacityObservationSourceKind::WsfDirect; 2]),
                Call::FindOrCreate("14".to_owned(), Some(8)),
                Call::State("current-created"),
                Call::Previous("14".to_owned()),
                Call::State("previous"),
                Call::Insert(vec![CapacityObservationSourceKind::RepairDerived]),
                Call::MarkPrevious("previous"),
                Call::FindOrCreate("15".to_owned(), Some(8)),
                Call::State("current-existing"),
                Call::Update("current-existing", Some(8)),
                Call::State("current-existing"),
            ]
        );
        let repair = &store.inserted_batches[1][0];
        assert_eq!(
            repair.trigger_allocation_group_id.as_deref(),
            Some("allocation-id")
        );
        assert_eq!(repair.trigger_poll_id.as_deref(), Some("poll-id"));
        assert_eq!(repair.projected_departure_at, 1_580.0);
    }

    // prove unmatched live status retains only confirmed historical delay
    #[test]
    fn existing_crossing_retains_confirmed_delay_without_matching_vessel() {
        let mut preparation = PreparationEffects;
        let mut input = group_input();
        input.arrival_ids = vec!["15".to_owned()];
        let prepared = prepare_capacity_group(input, &mut preparation);
        let mut store = Store::successful();
        let unmatched = CapacityVesselSnapshot {
            scheduled_departure_time: Some(3_000.0),
            ..matching_vessel()
        };
        execute_capacity_group_attempt(&prepared, Some(&unmatched), &mut store).unwrap();
        assert!(
            store
                .calls
                .contains(&Call::Update("current-existing", Some(7)))
        );
        assert_eq!(
            retained_previous_departure_delta(Some(-301.0), 2_000, 3_000),
            None
        );
        assert_eq!(
            retained_previous_departure_delta(Some(7.0), 2_000, 2_006),
            None
        );
    }

    // prove callback retry reuses identical prepared identities and evidence
    #[test]
    fn failed_attempt_retries_serially_with_identical_prepared_evidence() {
        let mut preparation = PreparationEffects;
        let prepared = prepare_capacity_group(group_input(), &mut preparation);
        let vessel = matching_vessel();
        let mut failed = Store::successful();
        failed.fail_second_find = true;
        let error =
            execute_capacity_group_attempt(&prepared, Some(&vessel), &mut failed).unwrap_err();
        assert_eq!(error.phase, CapacityTransactionPhase::FindOrCreateCrossing);
        assert_eq!(error.processed_arrivals, 1);
        assert_eq!(error.staged_stats.marked_previous_full, 1);
        let failed_direct = failed.inserted_batches[0].clone();
        let mut retry = Store::successful();
        let commit = execute_capacity_group_attempt(&prepared, Some(&vessel), &mut retry).unwrap();
        assert_eq!(retry.inserted_batches[0], failed_direct);
        assert_eq!(commit.links.len(), 2);
        assert_eq!(
            retry.calls.first(),
            Some(&Call::Insert(vec![
                CapacityObservationSourceKind::WsfDirect;
                2
            ]))
        );
        assert_eq!(prepared.input.poll_id, "poll-id");
        assert_eq!(prepared.input.allocation_group_id, "allocation-id");
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        FindOrCreate(String, Option<i64>),
        Insert(Vec<CapacityObservationSourceKind>),
        MarkPrevious(&'static str),
        Previous(String),
        State(&'static str),
        Update(&'static str, Option<i64>),
    }

    #[derive(Clone, Debug)]
    struct FakeCrossing {
        id: &'static str,
        state: CapacityCrossingState,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct FakeSchedule;

    struct PreparationEffects;

    impl CapacityArrivalPreparationEffects for PreparationEffects {
        type Schedule = FakeSchedule;

        /// return a cached slot receipt only for the first arrival
        fn schedule_receipt(
            &mut self,
            _departure_id: &str,
            arrival_id: &str,
            _departure_time: i64,
        ) -> Option<CapacityScheduleReceipt<Self::Schedule>> {
            (arrival_id == "14").then(|| CapacityScheduleReceipt {
                schedule: FakeSchedule,
                slot: Some(CapacitySlotReceipt {
                    crossing_reporting_started_at: None,
                    estimate_drive_up_capacity: Some(42.0),
                    forecast_full_probability: Some(0.8),
                    forecast_full_risk: Some("likely".to_owned()),
                    forecast_source: Some("blended".to_owned()),
                    projected_departure_at: 2_009.8,
                }),
            })
        }
    }

    struct Store {
        calls: Vec<Call>,
        fail_second_find: bool,
        find_count: usize,
        inserted_batches: Vec<Vec<CapacityObservation>>,
    }

    impl Store {
        /// construct one isolated successful callback attempt
        fn successful() -> Self {
            Self {
                calls: Vec::new(),
                fail_second_find: false,
                find_count: 0,
                inserted_batches: Vec::new(),
            }
        }
    }

    impl CapacityGroupTransactionStore for Store {
        type Crossing = FakeCrossing;
        type Error = &'static str;
        type Schedule = FakeSchedule;

        /// record immutable observation batches in call order
        fn insert_observations(
            &mut self,
            observations: &[CapacityObservation],
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::Insert(
                observations.iter().map(|row| row.source_kind).collect(),
            ));
            self.inserted_batches.push(observations.to_vec());
            Ok(())
        }

        /// create the first arrival and return an existing second arrival
        fn find_or_create_crossing(
            &mut self,
            mutation: &CapacityCrossingMutation,
        ) -> Result<(Self::Crossing, bool), Self::Error> {
            self.find_count += 1;
            self.calls.push(Call::FindOrCreate(
                mutation.arrival_id.clone(),
                mutation.departure_delta.map(|delta| delta as i64),
            ));
            // reject only the second serial arrival in one attempt
            if self.fail_second_find && self.find_count == 2 {
                return Err("second arrival failed");
            }
            let created = mutation.arrival_id == "14";
            let id = if created {
                "current-created"
            } else {
                "current-existing"
            };
            Ok((
                FakeCrossing {
                    id,
                    state: CapacityCrossingState {
                        arrival_id: mutation.arrival_id.clone(),
                        capacity_reporting_started_at: None,
                        departure_delta: (!created).then_some(7.0),
                        departure_id: mutation.departure_id.clone(),
                        departure_time: mutation.departure_time,
                        has_drive_up: true,
                        has_passed: false,
                        has_reservations: false,
                        is_cancelled: false,
                        is_empty: false,
                        is_full: false,
                        total_capacity: 120.0,
                        vessel_id: mutation.vessel_id.clone(),
                    },
                },
                created,
            ))
        }

        /// read and record one transaction-local crossing snapshot
        fn crossing_state(&mut self, crossing: &Self::Crossing) -> CapacityCrossingState {
            self.calls.push(Call::State(crossing.id));
            crossing.state.clone()
        }

        /// apply and record one existing crossing mutation
        fn update_crossing(
            &mut self,
            crossing: &mut Self::Crossing,
            mutation: &CapacityCrossingMutation,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::Update(
                crossing.id,
                mutation.departure_delta.map(|delta| delta as i64),
            ));
            crossing.state.capacity_reporting_started_at = mutation.capacity_reporting_started_at;
            crossing.state.departure_delta = mutation.departure_delta;
            Ok(())
        }

        /// return one qualifying predecessor for the scheduled arrival
        fn previous_crossing(
            &mut self,
            _departure_id: &str,
            arrival_id: &str,
            _departure_time: i64,
        ) -> Result<Option<Self::Crossing>, Self::Error> {
            self.calls.push(Call::Previous(arrival_id.to_owned()));
            Ok((arrival_id == "14").then(|| FakeCrossing {
                id: "previous",
                state: CapacityCrossingState {
                    arrival_id: "14".to_owned(),
                    capacity_reporting_started_at: Some(1_000.0),
                    departure_delta: Some(80.0),
                    departure_id: "5".to_owned(),
                    departure_time: 1_500,
                    has_drive_up: true,
                    has_passed: false,
                    has_reservations: false,
                    is_cancelled: false,
                    is_empty: false,
                    is_full: false,
                    total_capacity: 120.0,
                    vessel_id: Some("15".to_owned()),
                },
            }))
        }

        /// record one predecessor latest-state update
        fn mark_previous_crossing_full(
            &mut self,
            crossing: &Self::Crossing,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::MarkPrevious(crossing.id));
            Ok(())
        }
    }

    /// construct one stable physical-group input
    fn group_input() -> CapacityGroupInput {
        CapacityGroupInput {
            allocation_group_id: "allocation-id".to_owned(),
            arrival_ids: vec!["14".to_owned(), "15".to_owned()],
            departure_id: "5".to_owned(),
            departure_time: 2_000,
            is_cancelled: false,
            poll_id: "poll-id".to_owned(),
            received_at: 3_000,
            reported_available: Some(80.0),
            space: WsfCapacitySpace {
                arrival_terminal_ids: vec![14, 15],
                display_drive_up_space: true,
                display_reservable_space: false,
                drive_up_space_count: Some(80.0),
                max_space_count: 120.0,
                reservable_space_count: None,
            },
            vessel_id: Some("15".to_owned()),
        }
    }

    /// construct one exact matching departure event
    fn matching_vessel() -> CapacityVesselSnapshot {
        CapacityVesselSnapshot {
            departed_time: Some(2_008.0),
            departing_terminal_id: Some("5".to_owned()),
            name: "Issaquah".to_owned(),
            scheduled_departure_time: Some(2_000.0),
        }
    }
}
