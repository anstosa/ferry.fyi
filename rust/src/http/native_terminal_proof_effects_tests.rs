//! Verify exact write intents and failure custody under an existing transaction.

use super::*;

struct Store {
    trace: Vec<&'static str>,
    checkin_id: f64,
    fail_step: Option<&'static str>,
}

impl Store {
    /// Capture the attempted write without touching any durable state.
    fn stage(&mut self, step: &'static str) -> Result<(), &'static str> {
        self.trace.push(step);
        (self.fail_step != Some(step)).then_some(()).ok_or(step)
    }
}

impl NativeTerminalProofWriteTransaction for Store {
    type Error = &'static str;

    /// Match the exact subject-owned presence and shared exit timestamp.
    fn update_terminal_exit(
        &mut self,
        subject: &str,
        terminal_id: &str,
        changes: NativeTerminalExitChanges,
    ) -> Result<(), Self::Error> {
        assert_eq!((subject, terminal_id), ("fixture-subject", "1"));
        assert_eq!(changes.exited_at, event_at());
        assert_eq!(changes.last_observed_at, event_at());
        self.stage("exit")
    }

    /// Require the minimal terminal-only check-in before assigning a durable reference.
    fn insert_terminal_checkin(
        &mut self,
        input: NewNativeTerminalCheckin<'_>,
    ) -> Result<f64, Self::Error> {
        assert_eq!((input.subject, input.terminal_id), ("fixture-subject", "1"));
        assert_eq!(input.occurred_at, event_at());
        self.stage("checkin")?;
        Ok(self.checkin_id)
    }

    /// The same presence is updated only after the checked terminal insert.
    fn update_terminal_entry(
        &mut self,
        subject: &str,
        terminal_id: &str,
        changes: NativeTerminalEntryChanges,
    ) -> Result<(), Self::Error> {
        assert_eq!((subject, terminal_id), ("fixture-subject", "1"));
        assert_eq!(changes.exited_at, None);
        assert_eq!(changes.last_credited_at, event_at());
        assert_eq!(changes.last_observed_at, event_at());
        self.stage("entry")
    }
}

/// Provide a fixed event clock already proven by the candidate context.
fn event_at() -> Time {
    Time::new(1000).unwrap()
}

/// Reuse the same addressed observation in all test branches.
fn observation() -> LockedNativeTerminalObservation<'static> {
    LockedNativeTerminalObservation {
        subject: "fixture-subject",
        terminal_id: "1",
        event_at: event_at(),
    }
}

/// A definitive outside observation changes no credit or check-in.
#[test]
fn outside_updates_only_exit_and_observation_and_returns_final_denial() {
    let mut store = Store {
        trace: vec![],
        checkin_id: 9.0,
        fail_step: None,
    };
    let proof = record_native_terminal_exit(&mut store, observation()).unwrap();
    assert_eq!(proof.outcome, Outcome::OutsideTerminal);
    assert_eq!(proof.disposition, NativeCandidateDisposition::Final);
    assert!(!proof.credited);
    assert_eq!(proof.checkin_id, None);
    assert_eq!(store.trace, ["exit"]);
}

/// Preserve the verified check-in and presence order without owning commit.
#[test]
fn inside_inserts_checkin_before_advancing_presence() {
    let mut store = Store {
        trace: vec![],
        checkin_id: 17.0,
        fail_step: None,
    };
    let proof = record_eligible_native_terminal_entry(&mut store, observation()).unwrap();
    assert_eq!(proof.outcome, Outcome::Credited);
    assert!(proof.credited);
    assert_eq!(proof.checkin_id, Some(17.0));
    assert_eq!(store.trace, ["checkin", "entry"]);
}

/// Invalid references and storage failures cannot publish a successful proof.
#[test]
fn invalid_checkin_or_write_failure_is_owned_by_outer_rollback() {
    // unusable identities must never reach the presence update
    for checkin_id in [0.0, -1.0, 1.5, f64::NAN, 9_007_199_254_740_992.0] {
        let mut store = Store {
            trace: vec![],
            checkin_id,
            fail_step: None,
        };
        assert!(matches!(
            record_eligible_native_terminal_entry(&mut store, observation()),
            Err(NativeTerminalProofWriteError::InvalidCheckinId)
        ));
        assert_eq!(store.trace, ["checkin"]);
    }
    let mut store = Store {
        trace: vec![],
        checkin_id: 17.0,
        fail_step: Some("entry"),
    };
    assert!(matches!(
        record_eligible_native_terminal_entry(&mut store, observation()),
        Err(NativeTerminalProofWriteError::Entry("entry"))
    ));
    assert_eq!(store.trace, ["checkin", "entry"]);
    store.trace.clear();
    store.fail_step = Some("exit");
    assert!(matches!(
        record_native_terminal_exit(&mut store, observation()),
        Err(NativeTerminalProofWriteError::Exit("exit"))
    ));
    assert_eq!(store.trace, ["exit"]);
}
