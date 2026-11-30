//! WSF vessel-status response lifecycle and failure-isolated history pruning.

/// Preserve the final prune outcome without exposing its dependency error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfVesselHistoryPruneOutcome {
    Completed,
    Failed,
}

/// Report one per-vessel public-cache decision and any initiated correction task.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfVesselStatusMutation<T> {
    SkippedMissingMetadata,
    Updated {
        at_dock: bool,
        corrected_departure: Option<T>,
    },
}

/// Keep provider, cache, corrected-departure, and snapshot effects independently injectable.
pub trait WsfVesselStatusEffects {
    type CorrectedDeparture;
    type Error;
    type Location;
    type Schedules;
    type Terminals;

    /// Fetch the complete WSF vessel-location response before reading the receive clock.
    fn fetch_locations(&mut self) -> Result<Option<Vec<Self::Location>>, Self::Error>;

    /// Read the exact server receive time immediately after the provider settles.
    fn now_ms(&mut self) -> i64;

    /// Record skipped snapshot health synchronously for an absent provider response.
    fn record_skipped_refresh(&mut self, received_at_ms: i64);

    /// Load the current schedule cache before loading terminal context.
    fn load_schedules(&mut self) -> Result<Self::Schedules, Self::Error>;

    /// Load the current terminal cache after schedules and before vessel processing.
    fn load_terminals(&mut self) -> Result<Self::Terminals, Self::Error>;

    /// Refresh one public vessel and initiate its optional corrected-departure promise.
    fn process_location(
        &mut self,
        location: &Self::Location,
        schedules: &Self::Schedules,
        terminals: &Self::Terminals,
        received_at_ms: i64,
    ) -> Result<WsfVesselStatusMutation<Self::CorrectedDeparture>, Self::Error>;

    /// Join every already-initiated corrected-departure promise as one barrier.
    fn await_corrected_departures(
        &mut self,
        tasks: Vec<Self::CorrectedDeparture>,
    ) -> Result<(), Self::Error>;

    /// Ingest the complete original provider batch after correction tasks fulfill.
    fn ingest_snapshot_batch(
        &mut self,
        locations: &[Self::Location],
        received_at_ms: i64,
    ) -> Result<(), Self::Error>;

    /// Prune retained history using the same receive time as the batch.
    fn prune_history(&mut self, received_at_ms: i64) -> Result<(), Self::Error>;
}

/// Preserve only aggregate public-cache counts from a complete batch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfVesselStatusCounts {
    pub at_dock: usize,
    pub received_vessels: usize,
    pub skipped_vessels: usize,
    pub underway: usize,
    pub updated_vessels: usize,
}

impl WsfVesselStatusCounts {
    /// Construct counts before any provider batch is available.
    const fn empty() -> Self {
        Self {
            at_dock: 0,
            received_vessels: 0,
            skipped_vessels: 0,
            underway: 0,
            updated_vessels: 0,
        }
    }

    /// Project completed counters into the exact underway subtraction.
    const fn completed(
        received_vessels: usize,
        skipped_vessels: usize,
        updated_vessels: usize,
        at_dock: usize,
    ) -> Self {
        Self {
            at_dock,
            received_vessels,
            skipped_vessels,
            underway: updated_vessels - at_dock,
            updated_vessels,
        }
    }
}

/// Expose fixed skip/refresh results and the isolated prune outcome.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfVesselStatusResult {
    SkippedNoResponse {
        prune: WsfVesselHistoryPruneOutcome,
    },
    Refreshed {
        counts: WsfVesselStatusCounts,
        prune: WsfVesselHistoryPruneOutcome,
    },
}

/// Name every failure that rejects the outer short refresh.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfVesselStatusPhase {
    FetchLocations,
    LoadSchedules,
    LoadTerminals,
    ProcessLocation,
    AwaitCorrectedDepartures,
    IngestSnapshotBatch,
}

/// Preserve the dependency error plus only aggregate completed work.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfVesselStatusError<E> {
    pub counts: WsfVesselStatusCounts,
    pub phase: WsfVesselStatusPhase,
    pub source: E,
}

/// Strip the dependency error before telemetry leaves the job boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfVesselStatusFailureTelemetry {
    pub counts: WsfVesselStatusCounts,
    pub phase: WsfVesselStatusPhase,
}

impl<E> WsfVesselStatusError<E> {
    /// Project fixed failure fields without provider, vessel, or persistence details.
    pub const fn telemetry(&self) -> WsfVesselStatusFailureTelemetry {
        WsfVesselStatusFailureTelemetry {
            counts: self.counts,
            phase: self.phase,
        }
    }
}

/// Refresh public vessel status, then snapshot ingest and best-effort prune in source order.
pub fn refresh_wsf_vessel_status<E: WsfVesselStatusEffects>(
    effects: &mut E,
) -> Result<WsfVesselStatusResult, WsfVesselStatusError<E::Error>> {
    let locations = effects
        .fetch_locations()
        .map_err(|source| WsfVesselStatusError {
            counts: WsfVesselStatusCounts::empty(),
            phase: WsfVesselStatusPhase::FetchLocations,
            source,
        })?;
    let received_at_ms = effects.now_ms();
    // only null or undefined provider responses take the early skip path
    let Some(locations) = locations else {
        effects.record_skipped_refresh(received_at_ms);
        let prune = prune_best_effort(effects, received_at_ms);
        return Ok(WsfVesselStatusResult::SkippedNoResponse { prune });
    };
    let received_vessels = locations.len();
    let partial_counts = WsfVesselStatusCounts {
        received_vessels,
        ..WsfVesselStatusCounts::empty()
    };
    let schedules = effects
        .load_schedules()
        .map_err(|source| WsfVesselStatusError {
            counts: partial_counts,
            phase: WsfVesselStatusPhase::LoadSchedules,
            source,
        })?;
    let terminals = effects
        .load_terminals()
        .map_err(|source| WsfVesselStatusError {
            counts: partial_counts,
            phase: WsfVesselStatusPhase::LoadTerminals,
            source,
        })?;
    let mut corrected_departures = Vec::new();
    let mut skipped_vessels = 0;
    let mut updated_vessels = 0;
    let mut vessels_at_dock = 0;
    // preserve synchronous forEach ordering before joining correction promises
    for location in &locations {
        let counts = WsfVesselStatusCounts::completed(
            received_vessels,
            skipped_vessels,
            updated_vessels,
            vessels_at_dock,
        );
        let mutation = effects
            .process_location(location, &schedules, &terminals, received_at_ms)
            .map_err(|source| WsfVesselStatusError {
                counts,
                phase: WsfVesselStatusPhase::ProcessLocation,
                source,
            })?;
        // missing metadata increments only the skipped counter
        match mutation {
            WsfVesselStatusMutation::SkippedMissingMetadata => skipped_vessels += 1,
            WsfVesselStatusMutation::Updated {
                at_dock,
                corrected_departure,
            } => {
                updated_vessels += 1;
                // at-dock aggregation follows the public cache update
                if at_dock {
                    vessels_at_dock += 1;
                }
                // persistCorrectedDeparture starts during the vessel loop
                if let Some(task) = corrected_departure {
                    corrected_departures.push(task);
                }
            }
        }
    }
    let counts = WsfVesselStatusCounts::completed(
        received_vessels,
        skipped_vessels,
        updated_vessels,
        vessels_at_dock,
    );
    effects
        .await_corrected_departures(corrected_departures)
        .map_err(|source| WsfVesselStatusError {
            counts,
            phase: WsfVesselStatusPhase::AwaitCorrectedDepartures,
            source,
        })?;
    effects
        .ingest_snapshot_batch(&locations, received_at_ms)
        .map_err(|source| WsfVesselStatusError {
            counts,
            phase: WsfVesselStatusPhase::IngestSnapshotBatch,
            source,
        })?;
    let prune = prune_best_effort(effects, received_at_ms);
    Ok(WsfVesselStatusResult::Refreshed { counts, prune })
}

/// Isolate every prune failure after skipped or ingested refresh health is recorded.
fn prune_best_effort<E: WsfVesselStatusEffects>(
    effects: &mut E,
    received_at_ms: i64,
) -> WsfVesselHistoryPruneOutcome {
    // the source helper catches and sanitizes every prune rejection
    match effects.prune_history(received_at_ms) {
        Ok(()) => WsfVesselHistoryPruneOutcome::Completed,
        Err(_) => WsfVesselHistoryPruneOutcome::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE_SOURCE: &str = include_str!("../../../server/lib/wsf/updateVessels.ts");
    const NODE_TEST: &str = include_str!("../../../tests/server/update-vessels.test.ts");
    const SHORT_SOURCE: &str = include_str!("../../../server/lib/wsf/index.ts");

    // prove an absent response records skipped health before isolated pruning
    #[test]
    fn absent_response_records_skip_then_isolates_prune_failure() {
        let mut effects = FakeEffects::no_response();
        effects.fail = Some(Call::Prune(1_000));
        assert_eq!(
            refresh_wsf_vessel_status(&mut effects).unwrap(),
            WsfVesselStatusResult::SkippedNoResponse {
                prune: WsfVesselHistoryPruneOutcome::Failed,
            }
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Fetch,
                Call::Clock,
                Call::RecordSkipped(1_000),
                Call::Prune(1_000)
            ]
        );
        assert!(NODE_SOURCE.contains("recordSkippedLeaderboardVesselStatusRefresh(receivedAtMs);"));
        assert!(NODE_TEST.contains("records skipped vessel status refreshes"));
    }

    // prove an empty array follows the full ingest branch because it is truthy in Node
    #[test]
    fn empty_response_loads_context_joins_ingests_and_prunes() {
        let mut effects = FakeEffects::with_locations(Vec::new());
        assert_eq!(
            refresh_wsf_vessel_status(&mut effects).unwrap(),
            WsfVesselStatusResult::Refreshed {
                counts: WsfVesselStatusCounts::empty(),
                prune: WsfVesselHistoryPruneOutcome::Completed,
            }
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Fetch,
                Call::Clock,
                Call::LoadSchedules,
                Call::LoadTerminals,
                Call::AwaitCorrections(Vec::new()),
                Call::Ingest(0, 1_000),
                Call::Prune(1_000),
            ]
        );
        assert!(NODE_SOURCE.contains("if (!vessels)"));
    }

    // prove public updates complete before correction join, ingest, and prune
    #[test]
    fn complete_batch_preserves_processing_and_history_order() {
        let mut effects = FakeEffects::with_locations(vec![1, 2, 3]);
        effects.mutations = vec![
            Ok(WsfVesselStatusMutation::Updated {
                at_dock: true,
                corrected_departure: Some(11),
            }),
            Ok(WsfVesselStatusMutation::SkippedMissingMetadata),
            Ok(WsfVesselStatusMutation::Updated {
                at_dock: false,
                corrected_departure: None,
            }),
        ];
        assert_eq!(
            refresh_wsf_vessel_status(&mut effects).unwrap(),
            WsfVesselStatusResult::Refreshed {
                counts: WsfVesselStatusCounts {
                    at_dock: 1,
                    received_vessels: 3,
                    skipped_vessels: 1,
                    underway: 1,
                    updated_vessels: 2,
                },
                prune: WsfVesselHistoryPruneOutcome::Completed,
            }
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Fetch,
                Call::Clock,
                Call::LoadSchedules,
                Call::LoadTerminals,
                Call::Process(1, 1_000),
                Call::Process(2, 1_000),
                Call::Process(3, 1_000),
                Call::AwaitCorrections(vec![11]),
                Call::Ingest(3, 1_000),
                Call::Prune(1_000),
            ]
        );
        assert!(NODE_SOURCE.contains("await Promise.all(correctedCrossingUpdates);"));
        assert!(
            NODE_SOURCE
                .contains("await ingestLeaderboardVesselStatusRefresh(vessels, { receivedAtMs });")
        );
        assert!(SHORT_SOURCE.contains("await updateVesselStatus();"));
    }

    // prove correction failure rejects before snapshot ingest and pruning
    #[test]
    fn correction_failure_blocks_ingest_and_prune() {
        let mut effects = FakeEffects::with_locations(vec![1]);
        effects.mutations = vec![Ok(WsfVesselStatusMutation::Updated {
            at_dock: false,
            corrected_departure: Some(10),
        })];
        effects.fail = Some(Call::AwaitCorrections(vec![10]));
        let error = refresh_wsf_vessel_status(&mut effects).unwrap_err();
        assert_eq!(error.phase, WsfVesselStatusPhase::AwaitCorrectedDepartures);
        assert_eq!(error.counts.updated_vessels, 1);
        assert_eq!(error.telemetry().counts.received_vessels, 1);
        assert!(
            !effects
                .calls
                .iter()
                .any(|call| matches!(call, Call::Ingest(_, _) | Call::Prune(_)))
        );
    }

    // prove ingest failure rejects before the otherwise best-effort prune helper
    #[test]
    fn ingest_failure_blocks_prune() {
        let mut effects = FakeEffects::with_locations(vec![1]);
        effects.mutations = vec![Ok(WsfVesselStatusMutation::SkippedMissingMetadata)];
        effects.fail = Some(Call::Ingest(1, 1_000));
        let error = refresh_wsf_vessel_status(&mut effects).unwrap_err();
        assert_eq!(error.phase, WsfVesselStatusPhase::IngestSnapshotBatch);
        assert_eq!(error.counts.skipped_vessels, 1);
        assert!(!effects.calls.contains(&Call::Prune(1_000)));
    }

    // prove synchronous vessel failure abandons prior correction tasks before their join
    #[test]
    fn process_failure_stops_iteration_without_joining_started_corrections() {
        let mut effects = FakeEffects::with_locations(vec![1, 2, 3]);
        effects.mutations = vec![
            Ok(WsfVesselStatusMutation::Updated {
                at_dock: true,
                corrected_departure: Some(10),
            }),
            Err("process failed"),
        ];
        let error = refresh_wsf_vessel_status(&mut effects).unwrap_err();
        assert_eq!(error.phase, WsfVesselStatusPhase::ProcessLocation);
        assert_eq!(error.counts.updated_vessels, 1);
        assert_eq!(error.counts.at_dock, 1);
        assert_eq!(
            effects.calls,
            vec![
                Call::Fetch,
                Call::Clock,
                Call::LoadSchedules,
                Call::LoadTerminals,
                Call::Process(1, 1_000),
                Call::Process(2, 1_000),
            ]
        );
    }

    // prove provider failure occurs before the exact receive-time clock read
    #[test]
    fn provider_failure_reads_no_clock_or_downstream_state() {
        let mut effects = FakeEffects::with_locations(vec![1]);
        effects.fail = Some(Call::Fetch);
        let error = refresh_wsf_vessel_status(&mut effects).unwrap_err();
        assert_eq!(error.phase, WsfVesselStatusPhase::FetchLocations);
        assert_eq!(effects.calls, vec![Call::Fetch]);
        assert!(NODE_SOURCE.contains("const receivedAtMs = Date.now();"));
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        AwaitCorrections(Vec<u8>),
        Clock,
        Fetch,
        Ingest(usize, i64),
        LoadSchedules,
        LoadTerminals,
        Process(u8, i64),
        Prune(i64),
        RecordSkipped(i64),
    }

    struct FakeEffects {
        calls: Vec<Call>,
        fail: Option<Call>,
        locations: Option<Vec<u8>>,
        mutations: Vec<Result<WsfVesselStatusMutation<u8>, &'static str>>,
    }

    impl FakeEffects {
        /// Construct the absent provider response fixture.
        fn no_response() -> Self {
            Self {
                calls: Vec::new(),
                fail: None,
                locations: None,
                mutations: Vec::new(),
            }
        }

        /// Construct one present provider response fixture.
        fn with_locations(locations: Vec<u8>) -> Self {
            Self {
                calls: Vec::new(),
                fail: None,
                locations: Some(locations),
                mutations: Vec::new(),
            }
        }

        /// Record one effect and fail only its exact selected call.
        fn record(&mut self, call: Call) -> Result<(), &'static str> {
            self.calls.push(call.clone());
            // deterministic injection keeps every failure boundary explicit
            if self.fail.as_ref() == Some(&call) {
                return Err("fixture failure");
            }
            Ok(())
        }
    }

    impl WsfVesselStatusEffects for FakeEffects {
        type CorrectedDeparture = u8;
        type Error = &'static str;
        type Location = u8;
        type Schedules = ();
        type Terminals = ();

        /// Return the scripted provider response.
        fn fetch_locations(&mut self) -> Result<Option<Vec<Self::Location>>, Self::Error> {
            self.record(Call::Fetch)?;
            Ok(self.locations.take())
        }

        /// Return the stable fixture receive time.
        fn now_ms(&mut self) -> i64 {
            self.calls.push(Call::Clock);
            1_000
        }

        /// Record skipped snapshot health.
        fn record_skipped_refresh(&mut self, received_at_ms: i64) {
            self.calls.push(Call::RecordSkipped(received_at_ms));
        }

        /// Load fixture schedules.
        fn load_schedules(&mut self) -> Result<Self::Schedules, Self::Error> {
            self.record(Call::LoadSchedules)
        }

        /// Load fixture terminals.
        fn load_terminals(&mut self) -> Result<Self::Terminals, Self::Error> {
            self.record(Call::LoadTerminals)
        }

        /// Return the next scripted vessel mutation.
        fn process_location(
            &mut self,
            location: &Self::Location,
            _schedules: &Self::Schedules,
            _terminals: &Self::Terminals,
            received_at_ms: i64,
        ) -> Result<WsfVesselStatusMutation<Self::CorrectedDeparture>, Self::Error> {
            self.record(Call::Process(*location, received_at_ms))?;
            self.mutations.remove(0)
        }

        /// Join the exact correction handles in insertion order.
        fn await_corrected_departures(
            &mut self,
            tasks: Vec<Self::CorrectedDeparture>,
        ) -> Result<(), Self::Error> {
            self.record(Call::AwaitCorrections(tasks))
        }

        /// Record original batch length and receive time.
        fn ingest_snapshot_batch(
            &mut self,
            locations: &[Self::Location],
            received_at_ms: i64,
        ) -> Result<(), Self::Error> {
            self.record(Call::Ingest(locations.len(), received_at_ms))
        }

        /// Record pruning with the shared receive time.
        fn prune_history(&mut self, received_at_ms: i64) -> Result<(), Self::Error> {
            self.record(Call::Prune(received_at_ms))
        }
    }
}
