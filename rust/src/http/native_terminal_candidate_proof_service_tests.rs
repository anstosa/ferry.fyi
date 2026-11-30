//! Join the exact historical read to terminal proof and pending write effects.

use std::{borrow::Cow, cell::Cell};

use super::*;
use crate::{
    native_candidate_semantics::NativeCandidateBase,
    native_checkin_policy::{AUTOMATIC_CHECKIN_SCHEMA_VERSION, AutomaticCheckinOutcome as Outcome},
    native_configuration::{NativeConfigurationPorts, ParsedNativeConfigurationUrl},
    native_terminal_config_loader::{
        DecodedStoredTerminalRegion, NativeTerminalConfigLoadPolicy,
        StoredNativeTerminalConfigGeneration, StoredNativeTerminalConfigRow,
        StoredTerminalRegionJsonPort, load_native_terminal_config_generation,
    },
    native_terminal_config_sql_adapter::{
        NativeTerminalConfigSqlAdapter, NativeTerminalConfigSqlDriver,
    },
    native_terminal_presence_lock_adapter::{
        NativeTerminalPresenceLockAdapter, NativeTerminalPresenceLockModelClock,
        NativeTerminalPresenceLockSqlDriver,
    },
    native_terminal_proof_effects::{
        NativeTerminalEntryChanges, NativeTerminalExitChanges, NewNativeTerminalCheckin,
    },
    native_terminal_proof_write_sql_adapter::{
        NativeTerminalProofWriteModelClock, NativeTerminalProofWriteSqlAdapter,
        NativeTerminalProofWriteSqlAdapterError, NativeTerminalProofWriteSqlDriver,
    },
    persistence::{
        native_enrollment_sql::NativeEnrollmentModelClock,
        native_terminal_config_read_sql::{
            NativeTerminalConfigReadBind, NativeTerminalConfigReadPlan,
            NativeTerminalConfigReadScope,
        },
        native_terminal_presence_lock_sql::{
            NativeTerminalPresenceLockBind, NativeTerminalPresenceLockPlan,
            NativeTerminalPresenceLockScope, NativeTerminalPresenceRowId,
            StoredNativeTerminalPresenceRow,
        },
        native_terminal_proof_write_sql::{
            NativeTerminalProofWriteBind, NativeTerminalProofWritePlan,
            NativeTerminalProofWriteScope,
        },
    },
};

const REGION_JSON: &str =
    r#"[{"latitudeE7":0,"longitudeE7":0,"radiusMillimeters":304800,"terminalId":"1"}]"#;

const GUARDED_JSON: &str =
    r#"[{"latitudeE7":0,"longitudeE7":0,"radiusMillimeters":304800,"terminalId":"5"}]"#;

struct Geometry {
    terminal_id: &'static str,
    json: &'static str,
}

impl NativeConfigurationPorts for Geometry {
    type DigestError = ();

    /// Historical region load must not parse any endpoint.
    fn parse_url(&self, _: &str) -> Option<ParsedNativeConfigurationUrl> {
        panic!("not a URL load")
    }

    /// Compare the exact hashed bytes at the synthetic immutable store boundary.
    fn sha256(&self, bytes: &[u8]) -> Result<[u8; 32], ()> {
        assert_eq!(bytes, self.json.as_bytes());
        Ok([4; 32])
    }
}

impl StoredTerminalRegionJsonPort for Geometry {
    type Error = ();

    /// Decode only the exact four known fields from this closed fixture.
    fn parse_stored_terminal_regions(
        &self,
        json: &str,
    ) -> Result<Vec<DecodedStoredTerminalRegion>, ()> {
        assert_eq!(json, self.json);
        Ok(vec![DecodedStoredTerminalRegion {
            latitude_e7: 0.0,
            longitude_e7: 0.0,
            radius_millimeters: 304_800.0,
            terminal_id: self.terminal_id.into(),
        }])
    }
}

struct HistoricalStore {
    generation: u64,
    activated_at: i64,
    json: &'static str,
}
pub(crate) struct ProofTransaction {
    reads: u64,
    active: bool,
    event: i64,
    terminal_id: &'static str,
    trace: Vec<&'static str>,
    held_presence: bool,
    staged_presence: bool,
    committed_presence: bool,
    staged_checkin: bool,
    committed_checkin: bool,
    write_scenario: NativeTerminalProofWriteFixtureScenario,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NativeTerminalProofWriteFixtureScenario {
    Success,
    EntryMissing,
}

impl ProofTransaction {
    /// Construct one inert handle that becomes usable only after the receipt transaction begins.
    pub(crate) fn new(
        write_scenario: NativeTerminalProofWriteFixtureScenario,
        terminal_id: &'static str,
        event: i64,
    ) -> Self {
        Self {
            reads: 0,
            active: false,
            event,
            terminal_id,
            trace: vec![],
            held_presence: false,
            staged_presence: false,
            committed_presence: false,
            staged_checkin: false,
            committed_checkin: false,
            write_scenario,
        }
    }

    /// Mark this exact handle as owned by the managed receipt transaction.
    pub(crate) fn begin(&mut self) {
        assert!(!self.active);
        self.active = true;
    }

    /// Close this exact handle after its managed receipt commit.
    pub(crate) fn commit(&mut self) {
        assert!(self.active);
        // the guarded success may publish only under its exact presence lock and staged SQL row
        if self.terminal_id == "5"
            && self.write_scenario == NativeTerminalProofWriteFixtureScenario::Success
        {
            assert!(self.held_presence);
            assert!(self.staged_checkin);
        }
        self.committed_checkin = self.staged_checkin;
        self.committed_presence = self.staged_presence;
        self.held_presence = false;
        self.staged_presence = false;
        self.staged_checkin = false;
        self.active = false;
    }

    /// Close this synthetic handle when the managed receipt transaction rolls back.
    pub(crate) fn rollback(&mut self) {
        assert!(self.active);
        self.held_presence = false;
        self.staged_presence = false;
        self.staged_checkin = false;
        self.active = false;
    }

    /// Retire an ambiguous connection without claiming either commit or rollback.
    pub(crate) fn discard_failed_commit(&mut self) {
        assert!(self.active);
        // an ambiguous remote outcome is deliberately not represented as committed
        self.held_presence = false;
        self.staged_presence = false;
        self.staged_checkin = false;
        self.active = false;
    }

    /// Report whether the fake connection still holds an uncommitted check-in.
    pub(crate) const fn has_staged_checkin(&self) -> bool {
        self.staged_checkin
    }

    /// Report only a check-in known to have crossed the synthetic commit boundary.
    pub(crate) const fn has_committed_checkin(&self) -> bool {
        self.committed_checkin
    }

    /// Report whether this transaction currently owns the exact presence lock.
    pub(crate) const fn has_held_presence(&self) -> bool {
        self.held_presence
    }

    /// Report only a locally created presence known to cross the commit boundary.
    pub(crate) const fn has_committed_presence(&self) -> bool {
        self.committed_presence
    }

    /// Drain only the proof operations so the outer receipt fixture can preserve global order.
    pub(crate) fn take_trace(&mut self) -> Vec<&'static str> {
        core::mem::take(&mut self.trace)
    }
}

type WriteAdapterError = NativeTerminalProofWriteSqlAdapterError<(), ()>;
type TestStoreError = ();

/// Select one observable candidate-presence materialization outcome.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NativeTerminalPresenceFixtureScenario {
    Inserted,
    ConflictRecovered,
    ConflictAbsent,
    LockMissing,
    LockAmbiguous,
    LockFailure,
}

struct PresenceDriver {
    lookup_count: u8,
    scenario: NativeTerminalPresenceFixtureScenario,
}

impl NativeTerminalPresenceLockSqlDriver for PresenceDriver {
    type Error = ();
    type Transaction = ProofTransaction;

    /// Execute source-ordered presence phases against the active receipt transaction.
    fn execute(
        &mut self,
        transaction: &mut ProofTransaction,
        plan: NativeTerminalPresenceLockPlan<'_>,
    ) -> Result<Vec<StoredNativeTerminalPresenceRow>, ()> {
        assert!(transaction.active);
        assert_eq!(
            plan.scope(),
            NativeTerminalPresenceLockScope::CallerHeldReceiptTransaction
        );
        let expected_subject = "fixture-subject";
        let expected_terminal = transaction.terminal_id;
        // preserve distinct lookup, insert and final-lock effects in one ordered fixture
        match plan {
            NativeTerminalPresenceLockPlan::Lookup { .. } => {
                assert_eq!(
                    plan.binds(),
                    [
                        Some(NativeTerminalPresenceLockBind::Subject(expected_subject)),
                        Some(NativeTerminalPresenceLockBind::TerminalId(
                            expected_terminal
                        )),
                        None,
                    ]
                );
                // distinguish the initial blind read from conflict recovery without another API
                let step = match self.lookup_count {
                    0 => "presence-lookup",
                    1 => "presence-conflict-lookup",
                    _ => panic!("unexpected extra presence lookup"),
                };
                self.lookup_count += 1;
                transaction.trace.push(step);
                // only an insert conflict may make the exact scoped row visible on reread
                // only conflict recovery can expose a row on the second scoped lookup
                Ok(match (self.lookup_count, self.scenario) {
                    (2, NativeTerminalPresenceFixtureScenario::ConflictRecovered) => {
                        vec![stored_presence(expected_subject, expected_terminal)]
                    }
                    (2, NativeTerminalPresenceFixtureScenario::ConflictAbsent) => vec![],
                    (1, _) => vec![],
                    _ => panic!("unexpected presence conflict lookup"),
                })
            }
            NativeTerminalPresenceLockPlan::Insert { .. } => {
                assert_eq!(
                    plan.binds(),
                    [
                        Some(NativeTerminalPresenceLockBind::Subject(expected_subject)),
                        Some(NativeTerminalPresenceLockBind::TerminalId(
                            expected_terminal
                        )),
                        Some(NativeTerminalPresenceLockBind::ModelTimestampMilliseconds(
                            transaction.event + 20,
                        )),
                    ]
                );
                transaction.trace.push("presence-insert");
                // targetless conflicts return no row and require the exact scoped reread
                if matches!(
                    self.scenario,
                    NativeTerminalPresenceFixtureScenario::ConflictRecovered
                        | NativeTerminalPresenceFixtureScenario::ConflictAbsent
                ) {
                    return Ok(vec![]);
                }
                transaction.staged_presence = true;
                Ok(vec![stored_presence(expected_subject, expected_terminal)])
            }
            NativeTerminalPresenceLockPlan::Lock { .. } => {
                assert_eq!(
                    plan.binds(),
                    [
                        Some(NativeTerminalPresenceLockBind::RowId(29)),
                        Some(NativeTerminalPresenceLockBind::Subject(expected_subject)),
                        Some(NativeTerminalPresenceLockBind::TerminalId(
                            expected_terminal
                        )),
                    ]
                );
                transaction.trace.push("presence-lock");
                // the mandatory exact reload cannot be replaced by pre-lock evidence
                // inject each mandatory-lock result without changing its prior selected row
                match self.scenario {
                    NativeTerminalPresenceFixtureScenario::LockMissing => Ok(vec![]),
                    NativeTerminalPresenceFixtureScenario::LockAmbiguous => Ok(vec![
                        stored_presence(expected_subject, expected_terminal),
                        stored_presence(expected_subject, expected_terminal),
                    ]),
                    NativeTerminalPresenceFixtureScenario::LockFailure => Err(()),
                    _ => {
                        transaction.held_presence = true;
                        Ok(vec![stored_presence(expected_subject, expected_terminal)])
                    }
                }
            }
        }
    }
}

struct PresenceClock {
    event: i64,
}

impl NativeTerminalPresenceLockModelClock for PresenceClock {
    type Error = ();

    /// Sample one insert timestamp separately from the captured candidate event.
    fn sample_model_clock(&mut self) -> Result<NativeEnrollmentModelClock, ()> {
        Ok(NativeEnrollmentModelClock::new(
            Time::new(self.event + 20).unwrap(),
        ))
    }
}

/// Return one row for the exact candidate scope with initially null chronology.
fn stored_presence(subject: &str, terminal_id: &str) -> StoredNativeTerminalPresenceRow {
    StoredNativeTerminalPresenceRow {
        id: NativeTerminalPresenceRowId::new(29),
        subject: subject.into(),
        terminal_id: terminal_id.into(),
        exited_at: None,
        last_credited_at: None,
        last_observed_at: None,
    }
}

/// Exercise materialization and return its internal phase trace to the receipt fixture.
pub(crate) fn materialize_terminal_presence_fixture(
    transaction: &mut ProofTransaction,
    subject: &str,
    terminal_id: &str,
    scenario: NativeTerminalPresenceFixtureScenario,
) -> (Result<(), ()>, Vec<&'static str>) {
    assert!(transaction.active);
    assert_eq!(
        (subject, terminal_id),
        ("fixture-subject", transaction.terminal_id)
    );
    assert!(transaction.trace.is_empty());
    let result = NativeTerminalPresenceLockAdapter::new(
        PresenceDriver {
            lookup_count: 0,
            scenario,
        },
        PresenceClock {
            event: transaction.event,
        },
    )
    .materialize_and_lock(transaction, subject, terminal_id)
    .map(|locked| {
        assert_eq!(locked.id(), NativeTerminalPresenceRowId::new(29));
        assert_eq!(
            (locked.subject(), locked.terminal_id()),
            (subject, terminal_id)
        );
        assert_eq!(
            (
                locked.exited_at(),
                locked.last_credited_at(),
                locked.last_observed_at(),
            ),
            (None, None, None)
        );
    })
    .map_err(|_| ());
    (result, transaction.take_trace())
}

impl NativeTerminalConfigSqlDriver for HistoricalStore {
    type Error = ();
    type Transaction = ProofTransaction;

    /// A historical candidate must never substitute a current configuration lookup.
    fn current_rows(
        &mut self,
        _: NativeTerminalConfigReadPlan,
    ) -> Result<Vec<StoredNativeTerminalConfigRow>, ()> {
        panic!("no current-generation fallback")
    }

    /// Prove the selected generation is bound while the supplied transaction is held.
    fn historical_rows(
        &mut self,
        tx: &mut ProofTransaction,
        plan: NativeTerminalConfigReadPlan,
    ) -> Result<Vec<StoredNativeTerminalConfigRow>, ()> {
        assert!(tx.active);
        tx.reads += 1;
        assert_eq!(
            plan.scope,
            NativeTerminalConfigReadScope::CallerHeldReceiptTransaction
        );
        assert_eq!(
            plan.bind,
            NativeTerminalConfigReadBind::ConfigGeneration(self.generation as i64)
        );
        Ok(vec![StoredNativeTerminalConfigRow {
            activated_at: instant(self.activated_at),
            generated_at: instant(self.activated_at),
            retain_until: instant(5000),
            config_generation: StoredNativeTerminalConfigGeneration::Decimal(
                self.generation.to_string(),
            ),
            content_hash: "04".repeat(32),
            region_json: self.json.into(),
            schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
        }])
    }
}

struct WriteDriver;

impl NativeTerminalProofWriteSqlDriver for WriteDriver {
    type Error = ();
    type Transaction = ProofTransaction;

    /// Execute every typed plan against the same active receipt transaction handle.
    fn execute(
        &mut self,
        transaction: &mut ProofTransaction,
        plan: NativeTerminalProofWritePlan<'_>,
    ) -> Result<Vec<i32>, ()> {
        assert!(transaction.active);
        assert_eq!(transaction.reads, 1);
        assert_eq!(
            plan.scope(),
            NativeTerminalProofWriteScope::CallerHeldReceiptTransaction
        );
        let expected_event = transaction.event;
        let expected_model_clock = expected_event + 10;
        let expected_terminal_id = transaction.terminal_id;
        let (step, expected_binds) = match plan {
            NativeTerminalProofWritePlan::Exit { .. } => (
                "exit",
                [
                    Some(NativeTerminalProofWriteBind::EventAtMilliseconds(
                        expected_event,
                    )),
                    Some(NativeTerminalProofWriteBind::EventAtMilliseconds(
                        expected_event,
                    )),
                    Some(NativeTerminalProofWriteBind::ModelUpdatedAtMilliseconds(
                        expected_model_clock,
                    )),
                    Some(NativeTerminalProofWriteBind::Subject("fixture-subject")),
                    Some(NativeTerminalProofWriteBind::TerminalId(
                        expected_terminal_id,
                    )),
                    None,
                ],
            ),
            NativeTerminalProofWritePlan::Checkin { .. } => (
                "checkin",
                [
                    Some(NativeTerminalProofWriteBind::Subject("fixture-subject")),
                    Some(NativeTerminalProofWriteBind::TerminalId(
                        expected_terminal_id,
                    )),
                    Some(NativeTerminalProofWriteBind::EventAtMilliseconds(
                        expected_event,
                    )),
                    Some(NativeTerminalProofWriteBind::ModelCreatedAtMilliseconds(
                        expected_model_clock,
                    )),
                    None,
                    None,
                ],
            ),
            NativeTerminalProofWritePlan::Entry { .. } => (
                "entry",
                [
                    Some(NativeTerminalProofWriteBind::NullableEventAtMilliseconds(
                        None,
                    )),
                    Some(NativeTerminalProofWriteBind::EventAtMilliseconds(
                        expected_event,
                    )),
                    Some(NativeTerminalProofWriteBind::EventAtMilliseconds(
                        expected_event,
                    )),
                    Some(NativeTerminalProofWriteBind::ModelUpdatedAtMilliseconds(
                        expected_model_clock,
                    )),
                    Some(NativeTerminalProofWriteBind::Subject("fixture-subject")),
                    Some(NativeTerminalProofWriteBind::TerminalId(
                        expected_terminal_id,
                    )),
                ],
            ),
        };
        assert_eq!(plan.binds(), expected_binds);
        transaction.trace.push(step);
        // the inserted row remains provisional until the managed receipt commits
        if step == "checkin" {
            assert!(!transaction.staged_checkin);
            transaction.staged_checkin = true;
        }
        // a missing late presence row must fail after the check-in was staged
        if step == "entry"
            && transaction.write_scenario == NativeTerminalProofWriteFixtureScenario::EntryMissing
        {
            return Ok(vec![]);
        }
        Ok(vec![19])
    }
}

struct WriteClock {
    event: i64,
}

impl NativeTerminalProofWriteModelClock for WriteClock {
    type Error = ();

    /// Model timestamps are separately sampled and remain distinct from captured event time.
    fn sample_model_clock(&mut self) -> Result<NativeEnrollmentModelClock, ()> {
        Ok(NativeEnrollmentModelClock::new(
            Time::new(self.event + 10).unwrap(),
        ))
    }
}

struct Store<'transaction> {
    scenario: &'static str,
    transaction: &'transaction mut ProofTransaction,
    activation: i64,
    event: i64,
    presence_reads: Cell<u8>,
    generation: u64,
    geometry: Geometry,
}

impl NativeTerminalProofWriteTransaction for Store<'_> {
    type Error = TestStoreError;

    /// Observe the same held presence on a definitive outside observation.
    fn update_terminal_exit(
        &mut self,
        subject: &str,
        id: &str,
        changes: NativeTerminalExitChanges,
    ) -> Result<(), Self::Error> {
        assert_eq!(
            (subject, id),
            ("fixture-subject", self.geometry.terminal_id)
        );
        assert_eq!(changes.exited_at.get(), self.event);
        let mut adapter = NativeTerminalProofWriteSqlAdapter::new(
            &mut *self.transaction,
            WriteDriver,
            WriteClock { event: self.event },
        );
        adapter
            .update_terminal_exit(subject, id, changes)
            .map_err(|_: WriteAdapterError| ())
    }

    /// Insert only an addressed, already eligible terminal check-in.
    fn insert_terminal_checkin(
        &mut self,
        input: NewNativeTerminalCheckin<'_>,
    ) -> Result<f64, Self::Error> {
        assert_eq!(
            (input.subject, input.terminal_id, input.occurred_at.get()),
            ("fixture-subject", self.geometry.terminal_id, self.event)
        );
        let mut adapter = NativeTerminalProofWriteSqlAdapter::new(
            &mut *self.transaction,
            WriteDriver,
            WriteClock { event: self.event },
        );
        adapter
            .insert_terminal_checkin(input)
            .map_err(|_: WriteAdapterError| ())
    }

    /// Stage chronology only after the verified insert ID.
    fn update_terminal_entry(
        &mut self,
        subject: &str,
        id: &str,
        changes: NativeTerminalEntryChanges,
    ) -> Result<(), Self::Error> {
        assert_eq!(
            (subject, id),
            ("fixture-subject", self.geometry.terminal_id)
        );
        assert_eq!(changes.last_credited_at.get(), self.event);
        assert_eq!(changes.last_observed_at.get(), self.event);
        assert_eq!(changes.exited_at, None);
        let mut adapter = NativeTerminalProofWriteSqlAdapter::new(
            &mut *self.transaction,
            WriteDriver,
            WriteClock { event: self.event },
        );
        adapter
            .update_terminal_entry(subject, id, changes)
            .map_err(|_: WriteAdapterError| ())
    }
}

impl NativeTerminalProofTransaction for Store<'_> {
    /// Use the actual sealed history loader with the same fixture transaction.
    fn load_exact_terminal_config(
        &mut self,
        generation: u64,
    ) -> Result<LoadedNativeTerminalConfig, NativeTerminalConfigLoadError<Self::Error>> {
        self.transaction.trace.push("history");
        match self.scenario {
            "history-missing" => Err(NativeTerminalConfigLoadError::MissingDurableConfig),
            "history-fault" => Err(NativeTerminalConfigLoadError::Read(())),
            _ => load_native_terminal_config_generation(
                &mut NativeTerminalConfigSqlAdapter::new(HistoricalStore {
                    generation: self.generation,
                    activated_at: self.activation,
                    json: self.geometry.json,
                }),
                generation as f64,
                &mut *self.transaction,
                NativeTerminalConfigLoadPolicy::new(20, 20, &[self.geometry.terminal_id]).unwrap(),
                &self.geometry,
            )
            .map_err(|error| match error {
                NativeTerminalConfigLoadError::Read(_) => NativeTerminalConfigLoadError::Read(()),
                NativeTerminalConfigLoadError::MissingDurableConfig => {
                    NativeTerminalConfigLoadError::MissingDurableConfig
                }
                NativeTerminalConfigLoadError::InvalidGeneration => {
                    NativeTerminalConfigLoadError::InvalidGeneration
                }
                NativeTerminalConfigLoadError::StaleSchema => {
                    NativeTerminalConfigLoadError::StaleSchema
                }
                NativeTerminalConfigLoadError::NoncanonicalRegionJson => {
                    NativeTerminalConfigLoadError::NoncanonicalRegionJson
                }
                NativeTerminalConfigLoadError::OverPlatformBudget => {
                    NativeTerminalConfigLoadError::OverPlatformBudget
                }
                NativeTerminalConfigLoadError::DuplicateTerminal => {
                    NativeTerminalConfigLoadError::DuplicateTerminal
                }
                NativeTerminalConfigLoadError::InvalidCoordinate => {
                    NativeTerminalConfigLoadError::InvalidCoordinate
                }
                NativeTerminalConfigLoadError::InvalidRadius => {
                    NativeTerminalConfigLoadError::InvalidRadius
                }
                NativeTerminalConfigLoadError::IncompleteTerminalSet => {
                    NativeTerminalConfigLoadError::IncompleteTerminalSet
                }
                NativeTerminalConfigLoadError::DigestUnavailable => {
                    NativeTerminalConfigLoadError::DigestUnavailable
                }
                NativeTerminalConfigLoadError::HashMismatch => {
                    NativeTerminalConfigLoadError::HashMismatch
                }
            }),
        }
    }

    /// Lend only the existing locked chronology; never start a presence read.
    fn read_held_presence(
        &self,
        subject: &str,
        id: &str,
    ) -> Option<BoundNativeTerminalPresenceTimes> {
        assert_eq!(
            (subject, id),
            ("fixture-subject", self.geometry.terminal_id)
        );
        // the guarded receipt path may project chronology only from the exact held row
        if self.geometry.terminal_id == "5" {
            assert!(self.transaction.held_presence);
        }
        self.presence_reads.set(self.presence_reads.get() + 1);
        (self.scenario != "no-presence").then_some(BoundNativeTerminalPresenceTimes {
            exited_at: None,
            last_credited_at: None,
            last_observed_at: None,
        })
    }

    /// Read route durations only for a staged inside re-entry decision.
    fn read_crossing_durations(&mut self, id: &str) -> Result<Vec<f64>, Self::Error> {
        assert_eq!(id, self.geometry.terminal_id);
        self.transaction.trace.push("crossings");
        (self.scenario != "crossing-fault")
            .then_some(vec![30.0])
            .ok_or(())
    }
}

/// Provide exact representable locked Date values.
fn instant(ms: i64) -> NativeTerminalConfigInstant {
    NativeTerminalConfigInstant::new(ms).unwrap()
}

/// Evaluate the guarded request through an exact-generation fixture inside receipt custody.
pub(crate) fn guarded_terminal_proof_fixture(
    input: NativeCandidateProofInput<'_, '_>,
    transaction: &mut ProofTransaction,
) -> (
    Result<NativeCandidateProofResult, NativeTerminalProofExecutionError<TestStoreError>>,
    Vec<&'static str>,
) {
    assert!(transaction.active);
    assert_eq!((transaction.terminal_id, transaction.event), ("5", 1));
    assert!(transaction.trace.is_empty());
    let result = {
        let mut store = Store {
            scenario: "guarded-route",
            transaction,
            activation: 0,
            event: 1,
            presence_reads: Cell::new(0),
            generation: 5,
            geometry: Geometry {
                terminal_id: "5",
                json: GUARDED_JSON,
            },
        };
        evaluate_native_terminal_proof_in_receipt(
            &mut store,
            input,
            NativeTerminalProofPolicy::current(),
        )
    };
    (result, transaction.take_trace())
}

/// Compare the proof actor's effect traces without a real store.
#[test]
fn only_eligible_inside_proof_reads_crossings_and_credits() {
    // include source-fixed final and transient differences before any write
    for (scenario, outcome, steps) in [
        ("vessel", Outcome::HistoryUnavailable, &[][..]),
        ("poor-accuracy", Outcome::LocationAccuracyTooLow, &[][..]),
        (
            "history-missing",
            Outcome::TerminalConfigUnavailable,
            &["history"][..],
        ),
        (
            "history-fault",
            Outcome::TemporarilyUnavailable,
            &["history"][..],
        ),
        (
            "no-presence",
            Outcome::TemporarilyUnavailable,
            &["history"][..],
        ),
        (
            "outside",
            Outcome::OutsideTerminal,
            &["history", "exit"][..],
        ),
        (
            "crossing-fault",
            Outcome::TemporarilyUnavailable,
            &["history", "crossings"][..],
        ),
        (
            "inside",
            Outcome::Credited,
            &["history", "crossings", "checkin", "entry"][..],
        ),
    ] {
        let base = NativeCandidateBase {
            accuracy_millimeters: if scenario == "poor-accuracy" {
                100_001.0
            } else {
                0.0
            },
            candidate_id: Cow::Borrowed("fixture-candidate"),
            captured_at_ms: 1000.0,
            latitude_e7: if scenario == "outside" {
                1_000_000.0
            } else {
                0.0
            },
            longitude_e7: 0.0,
            schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
        };
        let candidate = match scenario {
            "vessel" => NativeCheckinCandidate::Vessel {
                base,
                sailing_id: Cow::Borrowed("fixture"),
                vessel_id: Cow::Borrowed("1"),
            },
            _ => NativeCheckinCandidate::Terminal {
                base,
                config_generation: 11.0,
                terminal_id: Cow::Borrowed("1"),
            },
        };
        let mut transaction =
            ProofTransaction::new(NativeTerminalProofWriteFixtureScenario::Success, "1", 1000);
        transaction.begin();
        let (proof, presence_reads) = {
            let mut store = Store {
                scenario,
                transaction: &mut transaction,
                activation: 900,
                event: 1000,
                presence_reads: Cell::new(0),
                generation: 11,
                geometry: Geometry {
                    terminal_id: "1",
                    json: REGION_JSON,
                },
            };
            let proof = evaluate_native_terminal_proof_in_receipt(
                &mut store,
                NativeCandidateProofInput {
                    candidate: &candidate,
                    subject: "fixture-subject",
                    enrollment_id: "fixture-enrollment",
                    db_now: Time::new(1100).unwrap(),
                },
                NativeTerminalProofPolicy::current(),
            )
            .unwrap();
            (proof, store.presence_reads.get())
        };
        assert_eq!(proof.outcome, outcome);
        assert_eq!(proof.checkin_id, (scenario == "inside").then_some(19.0));
        assert_eq!(transaction.take_trace(), steps);
        assert_eq!(
            presence_reads,
            u8::from(matches!(
                scenario,
                "outside" | "crossing-fault" | "inside" | "no-presence"
            ))
        );
    }
}
