//! Through-sailing corrected-departure discovery and update barrier.

/// Carry the exact correction inputs already resolved by vessel-status processing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CorrectedDepartureInput {
    pub departed_time_seconds: i64,
    pub departure_terminal_id: String,
    pub departure_time_seconds: i64,
    pub vessel_id: String,
}

/// Apply the exact truthy and corrected-slot guard from `updateVesselStatus`.
pub fn corrected_departure_input(
    observed_departed_time_seconds: Option<i64>,
    departure_terminal_id: String,
    departure_time_seconds: i64,
    reported_departure_time_seconds: i64,
    vessel_id: String,
) -> Option<CorrectedDepartureInput> {
    let observed_departed_time_seconds = observed_departed_time_seconds?;
    // JavaScript numeric truthiness rejects zero but preserves negative values
    if departure_time_seconds == 0
        || observed_departed_time_seconds == 0
        || reported_departure_time_seconds == 0
        || departure_time_seconds == reported_departure_time_seconds
    {
        return None;
    }
    Some(CorrectedDepartureInput {
        departed_time_seconds: observed_departed_time_seconds,
        departure_terminal_id,
        departure_time_seconds,
        vessel_id,
    })
}

/// Adapt the optional assigned vessel and crossing from one corrected schedule slot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CorrectedDepartureSlot<C> {
    pub assigned_vessel_id: Option<String>,
    pub crossing: Option<C>,
}

/// Keep schedule inspection, object identity, update initiation, and joining injectable.
pub trait CorrectedDepartureEffects {
    type Crossing;
    type CrossingObjectIdentity: Eq;
    type Error;
    type Schedule;
    /// Hold one already-started update whose underlying operation survives handle drop.
    type UpdateTask;

    /// Read the exact public departure-terminal string from one cached schedule.
    fn schedule_terminal_id<'a>(&mut self, schedule: &'a Self::Schedule) -> &'a str;

    /// Resolve the exact departure-time slot from one matching schedule.
    fn corrected_slot(
        &mut self,
        schedule: &Self::Schedule,
        departure_time_seconds: i64,
    ) -> Option<CorrectedDepartureSlot<Self::Crossing>>;

    /// Return reference identity for the crossing object, never a route or database key.
    fn crossing_object_identity(
        &mut self,
        crossing: &Self::Crossing,
    ) -> Self::CrossingObjectIdentity;

    /// Read the crossing's currently persisted departure delta.
    fn crossing_departure_delta(&mut self, crossing: &Self::Crossing) -> Option<i64>;

    /// Invoke `crossing.update` immediately and return its unsettled task.
    fn start_crossing_update(
        &mut self,
        crossing: Self::Crossing,
        departure_delta_seconds: i64,
    ) -> Result<Self::UpdateTask, Self::Error>;

    /// Join all update tasks with Promise-all ordering and failure behavior.
    fn await_crossing_updates(&mut self, tasks: Vec<Self::UpdateTask>) -> Result<(), Self::Error>;
}

/// Expose aggregate discovery and initiation counts without crossing identifiers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CorrectedDepartureSummary {
    pub schedules_examined: usize,
    pub terminal_matches: usize,
    pub unchanged_crossings: usize,
    pub unique_crossings: usize,
    pub updates_started: usize,
}

/// Name synchronous update launch separately from the asynchronous barrier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CorrectedDeparturePhase {
    StartUpdate,
    AwaitUpdates,
}

/// Preserve the original failure with only aggregate initiated-work evidence.
#[derive(Debug, Eq, PartialEq)]
pub struct CorrectedDepartureError<E> {
    pub phase: CorrectedDeparturePhase,
    pub summary: CorrectedDepartureSummary,
    pub source: E,
}

/// Own already-launched crossing updates until the inner Promise-all is joined.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "started corrected-departure updates must be joined or transferred"]
pub struct StartedCorrectedDeparture<T> {
    summary: CorrectedDepartureSummary,
    tasks: Vec<T>,
}

impl<T> StartedCorrectedDeparture<T> {
    /// Expose only aggregate counts before the update barrier settles.
    pub const fn summary(&self) -> CorrectedDepartureSummary {
        self.summary
    }

    /// Transfer every already-started update into an outer concurrent barrier.
    pub fn into_parts(self) -> (CorrectedDepartureSummary, Vec<T>) {
        (self.summary, self.tasks)
    }

    /// Join all already-launched updates and preserve the first barrier failure.
    pub fn complete<E: CorrectedDepartureEffects<UpdateTask = T>>(
        self,
        effects: &mut E,
    ) -> Result<CorrectedDepartureSummary, CorrectedDepartureError<E::Error>> {
        effects
            .await_crossing_updates(self.tasks)
            .map_err(|source| CorrectedDepartureError {
                phase: CorrectedDeparturePhase::AwaitUpdates,
                summary: self.summary,
                source,
            })?;
        Ok(self.summary)
    }
}

/// Discover every through-sailing crossing and synchronously launch changed updates.
pub fn start_corrected_departure<E: CorrectedDepartureEffects>(
    input: &CorrectedDepartureInput,
    schedules: &[E::Schedule],
    effects: &mut E,
) -> Result<StartedCorrectedDeparture<E::UpdateTask>, CorrectedDepartureError<E::Error>> {
    let departure_delta_seconds = input.departed_time_seconds - input.departure_time_seconds;
    let mut seen_crossings = Vec::<E::CrossingObjectIdentity>::new();
    let mut summary = CorrectedDepartureSummary {
        schedules_examined: schedules.len(),
        terminal_matches: 0,
        unchanged_crossings: 0,
        unique_crossings: 0,
        updates_started: 0,
    };
    let mut tasks = Vec::new();
    // preserve cached schedule order for through-sailing discovery and launches
    for schedule in schedules {
        // only schedules from the original departure terminal can share this event
        if effects.schedule_terminal_id(schedule) != input.departure_terminal_id {
            continue;
        }
        summary.terminal_matches += 1;
        let Some(slot) = effects.corrected_slot(schedule, input.departure_time_seconds) else {
            continue;
        };
        // require the same assigned vessel before reading a crossing object
        if slot.assigned_vessel_id.as_deref() != Some(input.vessel_id.as_str()) {
            continue;
        }
        let Some(crossing) = slot.crossing else {
            continue;
        };
        let identity = effects.crossing_object_identity(&crossing);
        // the Node Set compares object references, not route or persistence keys
        if seen_crossings.iter().any(|seen| seen == &identity) {
            continue;
        }
        seen_crossings.push(identity);
        summary.unique_crossings += 1;
        // unchanged objects remain seen and cannot launch from a later schedule
        if effects.crossing_departure_delta(&crossing) == Some(departure_delta_seconds) {
            summary.unchanged_crossings += 1;
            continue;
        }
        let task = effects
            .start_crossing_update(crossing, departure_delta_seconds)
            .map_err(|source| CorrectedDepartureError {
                phase: CorrectedDeparturePhase::StartUpdate,
                summary,
                source,
            })?;
        tasks.push(task);
        summary.updates_started += 1;
    }
    Ok(StartedCorrectedDeparture { summary, tasks })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE_SOURCE: &str = include_str!("../../../server/lib/wsf/updateVessels.ts");
    const NODE_TEST: &str = include_str!("../../../tests/server/update-vessels.test.ts");

    // prove the outer status branch uses exact numeric truthiness and corrected-time inequality
    #[test]
    fn outer_branch_requires_all_truthy_times_and_a_corrected_departure() {
        assert_eq!(
            corrected_departure_input(Some(160), "1".to_owned(), 100, 120, "123".to_owned()),
            Some(input())
        );
        // cover every source guard independently
        for candidate in [
            corrected_departure_input(None, "1".to_owned(), 100, 120, "123".to_owned()),
            corrected_departure_input(Some(0), "1".to_owned(), 100, 120, "123".to_owned()),
            corrected_departure_input(Some(160), "1".to_owned(), 0, 120, "123".to_owned()),
            corrected_departure_input(Some(160), "1".to_owned(), 100, 0, "123".to_owned()),
            corrected_departure_input(Some(160), "1".to_owned(), 100, 100, "123".to_owned()),
        ] {
            assert_eq!(candidate, None);
        }
        assert!(NODE_SOURCE.contains("departureTime !== reportedDepartureTime"));
    }

    // prove terminal, slot, vessel, object-identity, unchanged, and through-sailing behavior
    #[test]
    fn discovery_updates_each_changed_crossing_once_in_schedule_order() {
        let schedules = vec![
            schedule("2", None),
            schedule("1", None),
            schedule("1", Some(slot(Some("999"), Some(crossing(1, 90, None))))),
            schedule("1", Some(slot(Some("123"), None))),
            schedule("1", Some(slot(Some("123"), Some(crossing(10, 50, None))))),
            // same object identity is deduplicated even through another destination
            schedule("1", Some(slot(Some("123"), Some(crossing(10, 50, None))))),
            // unchanged objects are marked seen before their value check
            schedule(
                "1",
                Some(slot(Some("123"), Some(crossing(11, 77, Some(60))))),
            ),
            schedule("1", Some(slot(Some("123"), Some(crossing(11, 77, None))))),
            // same business key but distinct object identity must still update
            schedule("1", Some(slot(Some("123"), Some(crossing(12, 77, None))))),
        ];
        let mut effects = FakeEffects::new();
        let started = start_corrected_departure(&input(), &schedules, &mut effects).unwrap();
        assert_eq!(
            started.summary(),
            CorrectedDepartureSummary {
                schedules_examined: 9,
                terminal_matches: 8,
                unchanged_crossings: 1,
                unique_crossings: 3,
                updates_started: 2,
            }
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Terminal("2"),
                Call::Terminal("1"),
                Call::Slot(100),
                Call::Terminal("1"),
                Call::Slot(100),
                Call::Terminal("1"),
                Call::Slot(100),
                Call::Terminal("1"),
                Call::Slot(100),
                Call::Identity(10),
                Call::Delta(10),
                Call::Start(10, 60),
                Call::Terminal("1"),
                Call::Slot(100),
                Call::Identity(10),
                Call::Terminal("1"),
                Call::Slot(100),
                Call::Identity(11),
                Call::Delta(11),
                Call::Terminal("1"),
                Call::Slot(100),
                Call::Identity(11),
                Call::Terminal("1"),
                Call::Slot(100),
                Call::Identity(12),
                Call::Delta(12),
                Call::Start(12, 60),
            ]
        );
        let summary = started.complete(&mut effects).unwrap();
        assert_eq!(summary.updates_started, 2);
        assert_eq!(effects.calls.last(), Some(&Call::Await(vec![10, 12])));
        assert!(NODE_SOURCE.contains("const seenCrossings = new Set<object>();"));
        assert!(NODE_SOURCE.contains("seenCrossings.has(correctedCrossing)"));
        assert!(NODE_TEST.contains("keeps a late through-sailing on its original slot"));
    }

    // prove launch failure drops prior handles without joining their detached operations
    #[test]
    fn launch_failure_stops_scan_without_joining_detached_prior_tasks() {
        let schedules = vec![
            schedule("1", Some(slot(Some("123"), Some(crossing(10, 1, None))))),
            schedule("1", Some(slot(Some("123"), Some(crossing(11, 2, None))))),
            schedule("1", Some(slot(Some("123"), Some(crossing(12, 3, None))))),
        ];
        let mut effects = FakeEffects::new();
        effects.fail_start_identity = Some(11);
        let error = start_corrected_departure(&input(), &schedules, &mut effects).unwrap_err();
        assert_eq!(error.phase, CorrectedDeparturePhase::StartUpdate);
        assert_eq!(error.summary.updates_started, 1);
        assert!(!effects.calls.contains(&Call::Identity(12)));
        assert!(
            !effects
                .calls
                .iter()
                .any(|call| matches!(call, Call::Await(_)))
        );
    }

    // prove asynchronous barrier rejection happens only after every update launch
    #[test]
    fn barrier_failure_follows_all_update_launches() {
        let schedules = vec![
            schedule("1", Some(slot(Some("123"), Some(crossing(10, 1, None))))),
            schedule("1", Some(slot(Some("123"), Some(crossing(11, 2, None))))),
        ];
        let mut effects = FakeEffects::new();
        effects.fail_await = true;
        let started = start_corrected_departure(&input(), &schedules, &mut effects).unwrap();
        let error = started.complete(&mut effects).unwrap_err();
        assert_eq!(error.phase, CorrectedDeparturePhase::AwaitUpdates);
        assert_eq!(error.summary.updates_started, 2);
        assert_eq!(effects.calls.last(), Some(&Call::Await(vec![10, 11])));
        assert!(NODE_SOURCE.contains("await Promise.all(crossingUpdates);"));
    }

    // prove even a no-op discovery reaches the empty Promise-all barrier
    #[test]
    fn no_changed_crossings_still_joins_empty_barrier() {
        let schedules = vec![schedule("2", None)];
        let mut effects = FakeEffects::new();
        let started = start_corrected_departure(&input(), &schedules, &mut effects).unwrap();
        assert_eq!(started.summary().updates_started, 0);
        started.complete(&mut effects).unwrap();
        assert_eq!(effects.calls.last(), Some(&Call::Await(Vec::new())));
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct FakeSchedule {
        slot: Option<CorrectedDepartureSlot<FakeCrossing>>,
        terminal_id: &'static str,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct FakeCrossing {
        business_key: u8,
        departure_delta: Option<i64>,
        identity: u8,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Await(Vec<u8>),
        Delta(u8),
        Identity(u8),
        Slot(i64),
        Start(u8, i64),
        Terminal(&'static str),
    }

    struct FakeEffects {
        calls: Vec<Call>,
        fail_await: bool,
        fail_start_identity: Option<u8>,
    }

    impl FakeEffects {
        /// Construct fully successful correction effects.
        const fn new() -> Self {
            Self {
                calls: Vec::new(),
                fail_await: false,
                fail_start_identity: None,
            }
        }
    }

    impl CorrectedDepartureEffects for FakeEffects {
        type Crossing = FakeCrossing;
        type CrossingObjectIdentity = u8;
        type Error = &'static str;
        type Schedule = FakeSchedule;
        type UpdateTask = u8;

        /// Return and record one schedule terminal.
        fn schedule_terminal_id<'a>(&mut self, schedule: &'a Self::Schedule) -> &'a str {
            self.calls.push(Call::Terminal(schedule.terminal_id));
            schedule.terminal_id
        }

        /// Return and record one exact departure slot.
        fn corrected_slot(
            &mut self,
            schedule: &Self::Schedule,
            departure_time_seconds: i64,
        ) -> Option<CorrectedDepartureSlot<Self::Crossing>> {
            self.calls.push(Call::Slot(departure_time_seconds));
            schedule.slot.clone()
        }

        /// Return and record reference identity rather than the fixture business key.
        fn crossing_object_identity(
            &mut self,
            crossing: &Self::Crossing,
        ) -> Self::CrossingObjectIdentity {
            self.calls.push(Call::Identity(crossing.identity));
            crossing.identity
        }

        /// Return and record the current departure delta.
        fn crossing_departure_delta(&mut self, crossing: &Self::Crossing) -> Option<i64> {
            self.calls.push(Call::Delta(crossing.identity));
            crossing.departure_delta
        }

        /// Start and record one crossing update.
        fn start_crossing_update(
            &mut self,
            crossing: Self::Crossing,
            departure_delta_seconds: i64,
        ) -> Result<Self::UpdateTask, Self::Error> {
            self.calls
                .push(Call::Start(crossing.identity, departure_delta_seconds));
            // deterministic launch failure preserves prior task ownership behavior
            if self.fail_start_identity == Some(crossing.identity) {
                return Err("start failed");
            }
            Ok(crossing.identity)
        }

        /// Join and record every update task in launch order.
        fn await_crossing_updates(
            &mut self,
            tasks: Vec<Self::UpdateTask>,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::Await(tasks));
            // deterministic barrier failure occurs after all launches
            if self.fail_await {
                return Err("await failed");
            }
            Ok(())
        }
    }

    /// Construct the exact correction input used by all fixtures.
    fn input() -> CorrectedDepartureInput {
        CorrectedDepartureInput {
            departed_time_seconds: 160,
            departure_terminal_id: "1".to_owned(),
            departure_time_seconds: 100,
            vessel_id: "123".to_owned(),
        }
    }

    /// Construct one cached schedule fixture.
    const fn schedule(
        terminal_id: &'static str,
        slot: Option<CorrectedDepartureSlot<FakeCrossing>>,
    ) -> FakeSchedule {
        FakeSchedule { slot, terminal_id }
    }

    /// Construct one optional-slot fixture.
    fn slot(
        assigned_vessel_id: Option<&str>,
        crossing: Option<FakeCrossing>,
    ) -> CorrectedDepartureSlot<FakeCrossing> {
        CorrectedDepartureSlot {
            assigned_vessel_id: assigned_vessel_id.map(str::to_owned),
            crossing,
        }
    }

    /// Construct a crossing whose business key is deliberately separate from identity.
    const fn crossing(
        identity: u8,
        business_key: u8,
        departure_delta: Option<i64>,
    ) -> FakeCrossing {
        FakeCrossing {
            business_key,
            departure_delta,
            identity,
        }
    }
}
