//! WSF capacity branch orchestration through committed group publication.

use std::collections::HashMap;

/// Preserve one WSF arrival-space allocation group.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfCapacitySpace {
    pub arrival_terminal_ids: Vec<i64>,
    pub display_drive_up_space: bool,
    pub display_reservable_space: bool,
    pub drive_up_space_count: Option<f64>,
    pub max_space_count: f64,
    pub reservable_space_count: Option<f64>,
}

/// Preserve one departure and its physical capacity groups.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfCapacityDeparture {
    pub departure: String,
    pub is_cancelled: bool,
    pub spaces: Vec<WsfCapacitySpace>,
    pub vessel_id: i64,
}

/// Preserve one terminal's departure records in provider order.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfCapacityTerminal {
    pub departures: Vec<WsfCapacityDeparture>,
    pub terminal_id: i64,
}

/// Preserve the current four reporting-state classifications.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityReportingState {
    Hidden,
    Unknown,
    Active,
    InactiveAllOpen,
}

/// Carry one immutable physical group into the transaction adapter.
#[derive(Clone, Debug, PartialEq)]
pub struct CapacityGroupInput {
    pub allocation_group_id: String,
    pub arrival_ids: Vec<String>,
    pub departure_id: String,
    pub departure_time: i64,
    pub is_cancelled: bool,
    pub poll_id: String,
    pub received_at: i64,
    pub reported_available: Option<f64>,
    pub space: WsfCapacitySpace,
    pub vessel_id: Option<String>,
}

/// Preserve the transaction-local counters published only after commit.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CapacityGroupStats {
    pub created_crossings: usize,
    pub marked_previous_full: usize,
    pub missing_schedule_links: usize,
    pub updated_crossings: usize,
}

/// Pair committed crossing state with the cached schedule linkage decision.
#[derive(Clone, Debug)]
pub struct CapacityCommittedLink<S, C> {
    pub crossing: C,
    pub schedule: Option<S>,
    pub slot_present: bool,
}

/// Publish only state returned by the committed physical-group transaction.
#[derive(Clone, Debug)]
pub struct CapacityGroupCommit<S, C> {
    pub links: Vec<CapacityCommittedLink<S, C>>,
    pub repaired_crossings: Vec<C>,
    pub stats: CapacityGroupStats,
}

/// Keep provider, transaction, cache, and fanout-boundary effects injected.
pub trait WsfCapacityRefreshEffects {
    type Crossing;
    type Error;
    type Schedule: Clone;
    type Vessel;

    /// Fetch terminal sailing-space data from the current WSF endpoint.
    fn fetch_capacity(&mut self) -> Result<Option<Vec<WsfCapacityTerminal>>, Self::Error>;

    /// Read the source clock in milliseconds after a present response.
    fn now_ms(&mut self) -> i64;

    /// Generate poll and allocation UUIDs in source order.
    fn next_uuid(&mut self) -> String;

    /// Read the cached vessel even when the provider ID is falsey.
    fn find_vessel(&mut self, provider_vessel_id: &str) -> Option<Self::Vessel>;

    /// Parse one WSF departure timestamp to epoch seconds.
    fn parse_departure_time(&mut self, departure: &str) -> i64;

    /// Execute one retryable physical-group transaction with stable identities.
    fn execute_group_transaction(
        &mut self,
        input: CapacityGroupInput,
        vessel: Option<&Self::Vessel>,
    ) -> Result<CapacityGroupCommit<Self::Schedule, Self::Crossing>, Self::Error>;

    /// Publish one predecessor repair only after the group commits.
    fn publish_repaired_crossing(
        &mut self,
        crossing: &mut Self::Crossing,
    ) -> Result<(), Self::Error>;

    /// Read the stable key used by the affected-schedule map.
    fn schedule_key(&mut self, schedule: &Self::Schedule) -> String;

    /// Link committed crossing and optional capacity vessel into an existing slot.
    fn link_committed_slot(
        &mut self,
        schedule: &mut Self::Schedule,
        crossing: &Self::Crossing,
        vessel: Option<&Self::Vessel>,
    ) -> Result<(), Self::Error>;
}

/// Name every rejecting provider, transaction, or publication boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfCapacityRefreshPhase {
    FetchCapacity,
    ExecuteGroupTransaction,
    PublishRepairedCrossing,
    LinkCommittedSlot,
}

/// Report fixed committed progress without provider or entity identifiers.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfCapacityRefreshError<E> {
    pub committed_groups: usize,
    pub phase: WsfCapacityRefreshPhase,
    pub stats: CapacityGroupStats,
    pub source: E,
}

/// Return affected schedules for the existing forecast and notification fanout.
#[derive(Clone, Debug)]
pub enum WsfCapacityRefreshResult<S> {
    SkippedNoResponse,
    Refreshed {
        affected_schedules: Vec<S>,
        committed_groups: usize,
        linked_slots: usize,
        stats: CapacityGroupStats,
        terminals: usize,
    },
}

/// Retain only finite nonnegative provider counts for immutable evidence.
pub fn normalize_raw_capacity_count(count: Option<f64>) -> Option<f64> {
    count.filter(|count| count.is_finite() && *count >= 0.0)
}

/// Sum exactly the displayed provider components without inferring hidden values.
pub fn reported_available_capacity(space: &WsfCapacitySpace) -> Option<f64> {
    // no displayed component means there is no combined availability report
    if !space.display_drive_up_space && !space.display_reservable_space {
        return None;
    }
    let drive_up = reported_component(space.display_drive_up_space, space.drive_up_space_count);
    let reservable =
        reported_component(space.display_reservable_space, space.reservable_space_count);
    // one missing displayed component invalidates the combined report
    if drive_up.is_none() || reservable.is_none() {
        return None;
    }
    Some(drive_up.unwrap() + reservable.unwrap())
}

/// Preserve the first finite reporting timestamp or start on below-max evidence.
pub fn capacity_reporting_started_at(
    current: Option<f64>,
    observed_at: f64,
    reported_available: Option<f64>,
    total_capacity: f64,
) -> Option<f64> {
    // established finite state is monotonic
    if current.is_some_and(f64::is_finite) {
        return current;
    }
    // only valid positive-capacity movement starts reporting
    if total_capacity > 0.0
        && reported_available.is_some_and(|available| available < total_capacity)
    {
        return Some(observed_at);
    }
    None
}

/// Classify the WSF drive-up reporting state at observation receipt.
pub fn capacity_reporting_state(
    capacity_reporting_started_at: Option<f64>,
    reported_available: Option<f64>,
    space: &WsfCapacitySpace,
) -> CapacityReportingState {
    // hidden drive-up inventory remains intentionally hidden
    if !space.display_drive_up_space {
        return CapacityReportingState::Hidden;
    }
    // missing or invalid displayed drive-up count remains unknown
    if normalize_raw_capacity_count(space.drive_up_space_count).is_none() {
        return CapacityReportingState::Unknown;
    }
    // any started state or finite below-max combined report is active
    if capacity_reporting_started_at.is_some()
        || (reported_available.is_some_and(|available| {
            space.max_space_count.is_finite() && available < space.max_space_count
        }))
    {
        return CapacityReportingState::Active;
    }
    CapacityReportingState::InactiveAllOpen
}

/// Run the real nested capacity branch through post-commit cache publication.
pub fn refresh_wsf_capacity<E: WsfCapacityRefreshEffects>(
    effects: &mut E,
) -> Result<WsfCapacityRefreshResult<E::Schedule>, WsfCapacityRefreshError<E::Error>> {
    // a missing response returns before clock or identity allocation
    let Some(terminals) = effects.fetch_capacity().map_err(|source| {
        capacity_error(
            WsfCapacityRefreshPhase::FetchCapacity,
            0,
            CapacityGroupStats::default(),
            source,
        )
    })?
    else {
        return Ok(WsfCapacityRefreshResult::SkippedNoResponse);
    };
    let received_at = effects.now_ms().div_euclid(1_000);
    let poll_id = effects.next_uuid();
    let terminal_count = terminals.len();
    let mut affected_schedule_indices = HashMap::new();
    let mut affected_schedules = Vec::new();
    let mut committed_groups = 0;
    let mut linked_slots = 0;
    let mut stats = CapacityGroupStats::default();
    // terminal records retain provider order
    for terminal in terminals {
        let departure_id = terminal.terminal_id.to_string();
        // departure records retain provider order
        for departure in terminal.departures {
            let provider_vessel_id = departure.vessel_id.to_string();
            let vessel = effects.find_vessel(&provider_vessel_id);
            let vessel_id = (departure.vessel_id != 0).then_some(provider_vessel_id);
            let departure_time = effects.parse_departure_time(&departure.departure);
            // every physical arrival group owns one stable transaction identity
            for space in departure.spaces {
                let input = CapacityGroupInput {
                    allocation_group_id: effects.next_uuid(),
                    arrival_ids: space
                        .arrival_terminal_ids
                        .iter()
                        .map(i64::to_string)
                        .collect(),
                    departure_id: departure_id.clone(),
                    departure_time,
                    is_cancelled: departure.is_cancelled,
                    poll_id: poll_id.clone(),
                    received_at,
                    reported_available: reported_available_capacity(&space),
                    space,
                    vessel_id: vessel_id.clone(),
                };
                let commit = effects
                    .execute_group_transaction(input, vessel.as_ref())
                    .map_err(|source| {
                        capacity_error(
                            WsfCapacityRefreshPhase::ExecuteGroupTransaction,
                            committed_groups,
                            stats,
                            source,
                        )
                    })?;
                committed_groups += 1;
                add_capacity_group_stats(&mut stats, commit.stats);
                // predecessor cache repairs publish before any schedule link
                for mut repaired_crossing in commit.repaired_crossings {
                    effects
                        .publish_repaired_crossing(&mut repaired_crossing)
                        .map_err(|source| {
                            capacity_error(
                                WsfCapacityRefreshPhase::PublishRepairedCrossing,
                                committed_groups,
                                stats,
                                source,
                            )
                        })?;
                }
                // schedule links publish only from the committed transaction result
                for link in commit.links {
                    let Some(mut schedule) = link.schedule else {
                        continue;
                    };
                    let schedule_key = effects.schedule_key(&schedule);
                    // only existing slots receive crossing and vessel assignments
                    if link.slot_present {
                        effects
                            .link_committed_slot(&mut schedule, &link.crossing, vessel.as_ref())
                            .map_err(|source| {
                                capacity_error(
                                    WsfCapacityRefreshPhase::LinkCommittedSlot,
                                    committed_groups,
                                    stats,
                                    source,
                                )
                            })?;
                        linked_slots += 1;
                    }
                    // Map.set retains key order while replacing an existing value
                    set_affected_schedule(
                        &mut affected_schedule_indices,
                        &mut affected_schedules,
                        schedule_key,
                        schedule,
                    );
                }
            }
        }
    }
    Ok(WsfCapacityRefreshResult::Refreshed {
        affected_schedules,
        committed_groups,
        linked_slots,
        stats,
        terminals: terminal_count,
    })
}

/// Normalize one displayed provider component for combined availability.
fn reported_component(displayed: bool, count: Option<f64>) -> Option<f64> {
    if !displayed {
        return Some(0.0);
    }
    count.filter(|count| count.is_finite())
}

/// Add committed group counters without publishing uncommitted work.
pub(crate) fn add_capacity_group_stats(total: &mut CapacityGroupStats, group: CapacityGroupStats) {
    total.created_crossings += group.created_crossings;
    total.marked_previous_full += group.marked_previous_full;
    total.missing_schedule_links += group.missing_schedule_links;
    total.updated_crossings += group.updated_crossings;
}

/// Preserve first key order while replacing the last detached schedule value.
pub(crate) fn set_affected_schedule<S>(
    indices: &mut HashMap<String, usize>,
    schedules: &mut Vec<S>,
    key: String,
    schedule: S,
) {
    // Map.set retains the first insertion position while replacing its value
    match indices.get(&key).copied() {
        Some(index) => schedules[index] = schedule,
        None => {
            indices.insert(key, schedules.len());
            schedules.push(schedule);
        }
    }
}

/// Construct one phase-tagged error with committed aggregate counts.
fn capacity_error<E>(
    phase: WsfCapacityRefreshPhase,
    committed_groups: usize,
    stats: CapacityGroupStats,
    source: E,
) -> WsfCapacityRefreshError<E> {
    WsfCapacityRefreshError {
        committed_groups,
        phase,
        stats,
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE_SOURCE: &str = include_str!("../../../server/lib/wsf/updateCapacity.ts");
    const NODE_TEST: &str = include_str!("../../../tests/server/wsf-capacity-reporting.test.ts");

    // prove displayed-component and raw evidence normalization stay distinct
    #[test]
    fn capacity_normalization_matches_current_truth_table() {
        let cases = [
            (space(true, Some(80.0), false, None), Some(80.0)),
            (space(true, Some(60.0), true, Some(20.0)), Some(80.0)),
            (space(false, None, true, Some(20.0)), Some(20.0)),
            (space(false, None, false, None), None),
            (space(true, None, false, None), None),
            (space(false, None, true, None), None),
            (space(true, Some(-1.0), false, None), Some(-1.0)),
        ];
        // each source truth-table row is evaluated independently
        for (space, expected) in cases {
            assert_eq!(reported_available_capacity(&space), expected);
        }
        assert_eq!(normalize_raw_capacity_count(Some(-1.0)), None);
        assert_eq!(normalize_raw_capacity_count(Some(f64::NAN)), None);
        assert_eq!(normalize_raw_capacity_count(Some(0.0)), Some(0.0));
        assert!(NODE_TEST.contains("normalize raw WSF optional components"));
    }

    // prove monotonic start state and receipt classification boundaries
    #[test]
    fn reporting_start_and_state_match_current_source() {
        let observed_at = 1_788_200_000.0;
        assert_eq!(
            capacity_reporting_started_at(None, observed_at, Some(119.0), 120.0),
            Some(observed_at)
        );
        assert_eq!(
            capacity_reporting_started_at(Some(123.0), observed_at, Some(120.0), 120.0),
            Some(123.0)
        );
        assert_eq!(
            capacity_reporting_started_at(Some(f64::NAN), observed_at, Some(120.0), 120.0),
            None
        );
        let hidden = space(false, Some(120.0), false, None);
        assert_eq!(
            capacity_reporting_state(None, None, &hidden),
            CapacityReportingState::Hidden
        );
        let unknown = space(true, None, false, None);
        assert_eq!(
            capacity_reporting_state(None, None, &unknown),
            CapacityReportingState::Unknown
        );
        let active = space(true, Some(80.0), false, None);
        assert_eq!(
            capacity_reporting_state(Some(observed_at), Some(80.0), &active),
            CapacityReportingState::Active
        );
        assert_eq!(
            capacity_reporting_state(Some(f64::NAN), Some(120.0), &active),
            CapacityReportingState::Active
        );
        let inactive = space(true, Some(120.0), false, None);
        assert_eq!(
            capacity_reporting_state(None, Some(120.0), &inactive),
            CapacityReportingState::InactiveAllOpen
        );
    }

    // prove absent responses return before clock, UUID, or cache effects
    #[test]
    fn missing_response_closes_all_downstream_effects() {
        let mut effects = Effects::missing();
        assert!(matches!(
            refresh_wsf_capacity(&mut effects).unwrap(),
            WsfCapacityRefreshResult::SkippedNoResponse
        ));
        assert_eq!(effects.calls, vec![Call::Fetch]);
        assert!(NODE_SOURCE.contains("if (!terminals)"));
    }

    // prove nested ordering, stable identities, commit counters, and fanout boundary
    #[test]
    fn committed_group_publishes_repairs_then_schedule_links() {
        let mut effects = Effects::present();
        let result = refresh_wsf_capacity(&mut effects).unwrap();
        let WsfCapacityRefreshResult::Refreshed {
            affected_schedules,
            committed_groups,
            linked_slots,
            stats,
            terminals,
        } = result
        else {
            panic!("expected refreshed capacity result");
        };
        assert_eq!(
            affected_schedules,
            vec![FakeSchedule {
                key: "schedule-a",
                version: 2,
            }]
        );
        assert_eq!(committed_groups, 1);
        assert_eq!(linked_slots, 1);
        assert_eq!(terminals, 1);
        assert_eq!(
            stats,
            CapacityGroupStats {
                created_crossings: 2,
                marked_previous_full: 1,
                missing_schedule_links: 1,
                updated_crossings: 1,
            }
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Fetch,
                Call::Clock(1_788_200_000_123),
                Call::Uuid("poll-id"),
                Call::Vessel("15".to_owned()),
                Call::Parse("/Date(0)/".to_owned()),
                Call::Uuid("allocation-id"),
                Call::Transaction,
                Call::Repair("previous"),
                Call::ScheduleKey("schedule-a"),
                Call::Link("schedule-a", "crossing-a", Some("Issaquah")),
                Call::ScheduleKey("schedule-a"),
            ]
        );
        let input = effects.group_input.unwrap();
        assert_eq!(input.poll_id, "poll-id");
        assert_eq!(input.allocation_group_id, "allocation-id");
        assert_eq!(input.arrival_ids, vec!["14", "15"]);
        assert_eq!(input.received_at, 1_788_200_000);
        assert_eq!(input.reported_available, Some(80.0));
        assert_eq!(input.vessel_id.as_deref(), Some("15"));
        assert!(NODE_SOURCE.contains("for (const repairedCrossing of repairedCrossings)"));
    }

    // prove transaction rejection publishes no cache state or aggregate counts
    #[test]
    fn transaction_failure_closes_post_commit_publication() {
        let mut effects = Effects::present();
        effects.fail_transaction = true;
        let error = refresh_wsf_capacity(&mut effects).unwrap_err();
        assert_eq!(
            error.phase,
            WsfCapacityRefreshPhase::ExecuteGroupTransaction
        );
        assert_eq!(error.committed_groups, 0);
        assert_eq!(error.stats, CapacityGroupStats::default());
        assert!(!effects.calls.iter().any(|call| matches!(
            call,
            Call::Repair(_) | Call::ScheduleKey(_) | Call::Link(_, _, _)
        )));
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Clock(i64),
        Fetch,
        Link(&'static str, &'static str, Option<&'static str>),
        Parse(String),
        Repair(&'static str),
        ScheduleKey(&'static str),
        Transaction,
        Uuid(&'static str),
        Vessel(String),
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct FakeCrossing {
        id: &'static str,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct FakeSchedule {
        key: &'static str,
        version: u8,
    }

    #[derive(Clone, Debug)]
    struct FakeVessel {
        name: &'static str,
    }

    struct Effects {
        calls: Vec<Call>,
        fail_transaction: bool,
        group_input: Option<CapacityGroupInput>,
        response: Option<Option<Vec<WsfCapacityTerminal>>>,
        uuids: Vec<&'static str>,
    }

    impl Effects {
        /// Construct an absent provider response.
        fn missing() -> Self {
            Self {
                calls: Vec::new(),
                fail_transaction: false,
                group_input: None,
                response: Some(None),
                uuids: Vec::new(),
            }
        }

        /// Construct one present physical capacity group.
        fn present() -> Self {
            Self {
                calls: Vec::new(),
                fail_transaction: false,
                group_input: None,
                response: Some(Some(vec![WsfCapacityTerminal {
                    departures: vec![WsfCapacityDeparture {
                        departure: "/Date(0)/".to_owned(),
                        is_cancelled: false,
                        spaces: vec![WsfCapacitySpace {
                            arrival_terminal_ids: vec![14, 15],
                            display_drive_up_space: true,
                            display_reservable_space: false,
                            drive_up_space_count: Some(80.0),
                            max_space_count: 120.0,
                            reservable_space_count: None,
                        }],
                        vessel_id: 15,
                    }],
                    terminal_id: 5,
                }])),
                uuids: vec!["allocation-id", "poll-id"],
            }
        }
    }

    impl WsfCapacityRefreshEffects for Effects {
        type Crossing = FakeCrossing;
        type Error = &'static str;
        type Schedule = FakeSchedule;
        type Vessel = FakeVessel;

        /// Return the scripted optional response once.
        fn fetch_capacity(&mut self) -> Result<Option<Vec<WsfCapacityTerminal>>, Self::Error> {
            self.calls.push(Call::Fetch);
            Ok(self.response.take().unwrap())
        }

        /// Return and record one millisecond clock.
        fn now_ms(&mut self) -> i64 {
            let value = 1_788_200_000_123;
            self.calls.push(Call::Clock(value));
            value
        }

        /// Return UUIDs in poll-then-allocation call order.
        fn next_uuid(&mut self) -> String {
            let value = self.uuids.pop().unwrap();
            self.calls.push(Call::Uuid(value));
            value.to_owned()
        }

        /// Return one cached capacity vessel.
        fn find_vessel(&mut self, provider_vessel_id: &str) -> Option<Self::Vessel> {
            self.calls.push(Call::Vessel(provider_vessel_id.to_owned()));
            Some(FakeVessel { name: "Issaquah" })
        }

        /// Return one scripted parsed departure time.
        fn parse_departure_time(&mut self, departure: &str) -> i64 {
            self.calls.push(Call::Parse(departure.to_owned()));
            1_788_203_600
        }

        /// Return a committed group or one transaction rejection.
        fn execute_group_transaction(
            &mut self,
            input: CapacityGroupInput,
            _vessel: Option<&Self::Vessel>,
        ) -> Result<CapacityGroupCommit<Self::Schedule, Self::Crossing>, Self::Error> {
            self.calls.push(Call::Transaction);
            self.group_input = Some(input);
            if self.fail_transaction {
                return Err("transaction failure");
            }
            Ok(CapacityGroupCommit {
                links: vec![
                    CapacityCommittedLink {
                        crossing: FakeCrossing { id: "crossing-a" },
                        schedule: Some(FakeSchedule {
                            key: "schedule-a",
                            version: 1,
                        }),
                        slot_present: true,
                    },
                    CapacityCommittedLink {
                        crossing: FakeCrossing { id: "crossing-b" },
                        schedule: Some(FakeSchedule {
                            key: "schedule-a",
                            version: 2,
                        }),
                        slot_present: false,
                    },
                    CapacityCommittedLink {
                        crossing: FakeCrossing { id: "crossing-c" },
                        schedule: None,
                        slot_present: false,
                    },
                ],
                repaired_crossings: vec![FakeCrossing { id: "previous" }],
                stats: CapacityGroupStats {
                    created_crossings: 2,
                    marked_previous_full: 1,
                    missing_schedule_links: 1,
                    updated_crossings: 1,
                },
            })
        }

        /// Record one post-commit predecessor repair.
        fn publish_repaired_crossing(
            &mut self,
            crossing: &mut Self::Crossing,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::Repair(crossing.id));
            Ok(())
        }

        /// Record and return one affected-schedule key.
        fn schedule_key(&mut self, schedule: &Self::Schedule) -> String {
            self.calls.push(Call::ScheduleKey(schedule.key));
            schedule.key.to_owned()
        }

        /// Record one committed slot linkage.
        fn link_committed_slot(
            &mut self,
            schedule: &mut Self::Schedule,
            crossing: &Self::Crossing,
            vessel: Option<&Self::Vessel>,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::Link(
                schedule.key,
                crossing.id,
                vessel.map(|vessel| vessel.name),
            ));
            Ok(())
        }
    }

    /// Construct one normalization fixture space.
    fn space(
        display_drive_up_space: bool,
        drive_up_space_count: Option<f64>,
        display_reservable_space: bool,
        reservable_space_count: Option<f64>,
    ) -> WsfCapacitySpace {
        WsfCapacitySpace {
            arrival_terminal_ids: Vec::new(),
            display_drive_up_space,
            display_reservable_space,
            drive_up_space_count,
            max_space_count: 120.0,
            reservable_space_count,
        }
    }
}
