//! Exercise exact scheduled forecast mode, carry, and publication ordering.

#![allow(dead_code)]
#![forbid(unsafe_code)]

mod forecast_schedule_slot_mode;

use forecast_schedule_slot_mode::*;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    future::{Future, Ready, ready},
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

#[derive(Debug, Eq, PartialEq)]
struct Token(&'static str);
struct Slot(&'static str);

enum Reply {
    Missing,
    Value {
        estimate: &'static str,
        rollover: &'static str,
    },
    Failed(&'static str),
}

struct RecordingBuilder {
    calls: usize,
    name: &'static str,
    replies: VecDeque<Reply>,
    trace: Rc<RefCell<Vec<String>>>,
}

impl RecordingBuilder {
    /// Construct one ordered asynchronous held-build fixture.
    fn new(
        name: &'static str,
        replies: impl IntoIterator<Item = Reply>,
        trace: Rc<RefCell<Vec<String>>>,
    ) -> Self {
        Self {
            calls: 0,
            name,
            replies: replies.into_iter().collect(),
            trace,
        }
    }
}

impl ForecastScheduleSlotBuildPort<Slot, Token, Token, Token> for RecordingBuilder {
    type Error = &'static str;
    type BuildFuture<'a>
        = Ready<Result<Option<ForecastScheduleSlotBuild<Token, Token>>, Self::Error>>
    where
        Self: 'a,
        Slot: 'a,
        Token: 'a;

    /// Start one future and record its immutable slot-state capture.
    fn build<'a>(
        &'a mut self,
        capture: ForecastScheduleSlotBuildCapture<'a, Slot, Token, Token>,
    ) -> Self::BuildFuture<'a>
    where
        Slot: 'a,
        Token: 'a,
    {
        self.calls += 1;
        let labels = capture
            .cancelled_run_labels()
            .iter()
            .map(|label| label.0)
            .collect::<Vec<_>>()
            .join(",");
        self.trace.borrow_mut().push(format!(
            "{}:{}:roll={}:labels={labels}",
            self.name,
            capture.slot().0,
            capture.rollover_demand().0,
        ));
        ready(
            match self.replies.pop_front().expect("configured build reply") {
                Reply::Missing => Ok(None),
                Reply::Value { estimate, rollover } => Ok(Some(ForecastScheduleSlotBuild::new(
                    Token(estimate),
                    Token(rollover),
                ))),
                Reply::Failed(error) => Err(error),
            },
        )
    }
}

struct RecordingTelemetry {
    calls: usize,
    failure: Option<&'static str>,
    trace: Rc<RefCell<Vec<String>>>,
}

impl RecordingTelemetry {
    /// Construct one pre-publication candidate observer.
    fn new(failure: Option<&'static str>, trace: Rc<RefCell<Vec<String>>>) -> Self {
        Self {
            calls: 0,
            failure,
            trace,
        }
    }
}

impl ForecastScheduleCandidateTelemetry<Token, Token> for RecordingTelemetry {
    type Error = &'static str;

    /// Record candidate values before optionally rejecting publication.
    fn record_candidate(
        &mut self,
        candidate: &ForecastScheduleSlotBuild<Token, Token>,
    ) -> Result<(), Self::Error> {
        self.calls += 1;
        self.trace.borrow_mut().push(format!(
            "telemetry:estimate={}:roll={}",
            candidate.estimate().0,
            candidate.next_rollover_demand().0,
        ));
        self.failure.map_or(Ok(()), Err)
    }
}

/// Poll one dependency-free future to completion.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut context = Context::from_waker(Waker::noop());
    let mut future = pin!(future);
    // ready fixtures complete immediately while preserving a correct poll loop
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// Construct one state with distinct baseline, candidate, and label markers.
fn state() -> ForecastScheduleSlotModeState<Token, Token> {
    ForecastScheduleSlotModeState::new(
        Token("baseline-0"),
        Token("candidate-0"),
        vec![Token("prior-cancel")],
    )
}

/// Assert carry and labels without requiring Clone on any value.
fn assert_state(
    state: &ForecastScheduleSlotModeState<Token, Token>,
    baseline: &str,
    candidate: &str,
    labels: &[&str],
) {
    assert_eq!(state.baseline_rollover_demand().0, baseline);
    assert_eq!(state.candidate_rollover_demand().0, candidate);
    assert_eq!(
        state
            .cancelled_run_labels()
            .iter()
            .map(|label| label.0)
            .collect::<Vec<_>>(),
        labels
    );
}

/// Consume one published outcome into its discriminator and move-only estimate.
fn published(
    outcome: ForecastScheduleSlotModeOutcome<Token>,
) -> (ForecastScheduleSlotSelection, Token) {
    match outcome {
        ForecastScheduleSlotModeOutcome::Published {
            estimate,
            selection,
        } => (selection, estimate),
        ForecastScheduleSlotModeOutcome::SkippedMissingBaseline => {
            panic!("expected published slot")
        }
    }
}

/// An absent baseline changes nothing and never constructs the candidate future.
#[test]
fn missing_baseline_short_circuits_every_later_phase() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut baseline = RecordingBuilder::new("baseline", [Reply::Missing], Rc::clone(&trace));
    let mut candidate = RecordingBuilder::new(
        "candidate",
        [Reply::Value {
            estimate: "candidate",
            rollover: "candidate-1",
        }],
        Rc::clone(&trace),
    );
    let mut telemetry = RecordingTelemetry::new(None, Rc::clone(&trace));
    let mut state = state();
    let label_calls = Cell::new(0);
    let slot_estimate = Token("prior-estimate");
    let result = block_on(run_forecast_schedule_slot_mode(
        &mut state,
        ForecastScheduleDemandShockMode::On,
        &Slot("missing"),
        || {
            label_calls.set(label_calls.get() + 1);
            Some(Token("current-cancel"))
        },
        &mut baseline,
        &mut candidate,
        &mut telemetry,
    ));
    assert_eq!(
        result,
        Ok(ForecastScheduleSlotModeOutcome::SkippedMissingBaseline)
    );
    assert_eq!(candidate.calls, 0);
    assert_eq!(telemetry.calls, 0);
    assert_eq!(label_calls.get(), 0);
    assert_eq!(slot_estimate.0, "prior-estimate");
    assert_state(&state, "baseline-0", "candidate-0", &["prior-cancel"]);
    assert_eq!(
        *trace.borrow(),
        ["baseline:missing:roll=baseline-0:labels=prior-cancel"]
    );
}

/// A rejected baseline preserves every field and never constructs a candidate.
#[test]
fn baseline_rejection_preserves_all_state() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut baseline = RecordingBuilder::new(
        "baseline",
        [Reply::Failed("baseline failed")],
        Rc::clone(&trace),
    );
    let mut candidate = RecordingBuilder::new("candidate", [], Rc::clone(&trace));
    let mut telemetry = RecordingTelemetry::new(None, Rc::clone(&trace));
    let mut state = state();
    let label_calls = Cell::new(0);
    let slot_estimate = Token("prior-estimate");
    let result = block_on(run_forecast_schedule_slot_mode(
        &mut state,
        ForecastScheduleDemandShockMode::Shadow,
        &Slot("failure"),
        || {
            label_calls.set(label_calls.get() + 1);
            Some(Token("current-cancel"))
        },
        &mut baseline,
        &mut candidate,
        &mut telemetry,
    ));
    assert_eq!(
        result,
        Err(ForecastScheduleSlotModeError::Baseline("baseline failed"))
    );
    assert_eq!(candidate.calls, 0);
    assert_eq!(label_calls.get(), 0);
    assert_eq!(slot_estimate.0, "prior-estimate");
    assert_state(&state, "baseline-0", "candidate-0", &["prior-cancel"]);
}

/// Off, shadow, then on preserve independent carry and pre-label captures.
#[test]
fn mixed_slot_sequence_matches_mode_and_carry_publication() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut baseline = RecordingBuilder::new(
        "baseline",
        [
            Reply::Value {
                estimate: "baseline-first",
                rollover: "baseline-1",
            },
            Reply::Value {
                estimate: "baseline-shadow",
                rollover: "baseline-2",
            },
            Reply::Value {
                estimate: "baseline-on",
                rollover: "baseline-3",
            },
        ],
        Rc::clone(&trace),
    );
    let mut candidate = RecordingBuilder::new(
        "candidate",
        [
            Reply::Value {
                estimate: "candidate-shadow",
                rollover: "candidate-1",
            },
            Reply::Value {
                estimate: "candidate-on",
                rollover: "candidate-2",
            },
        ],
        Rc::clone(&trace),
    );
    let mut telemetry = RecordingTelemetry::new(None, Rc::clone(&trace));
    let mut state =
        ForecastScheduleSlotModeState::new(Token("baseline-0"), Token("candidate-0"), Vec::new());
    let label_calls = Cell::new(0);
    let off = block_on(run_forecast_schedule_slot_mode(
        &mut state,
        ForecastScheduleDemandShockMode::Off,
        &Slot("first"),
        || {
            label_calls.set(label_calls.get() + 1);
            Some(Token("cancel-first"))
        },
        &mut baseline,
        &mut candidate,
        &mut telemetry,
    ))
    .expect("off slot should publish");
    let (selection, estimate) = published(off);
    assert_eq!(selection, ForecastScheduleSlotSelection::Baseline);
    assert_eq!(estimate.0, "baseline-first");
    assert_state(&state, "baseline-1", "candidate-0", &["cancel-first"]);
    let shadow = block_on(run_forecast_schedule_slot_mode(
        &mut state,
        ForecastScheduleDemandShockMode::Shadow,
        &Slot("shadow"),
        || {
            label_calls.set(label_calls.get() + 1);
            None
        },
        &mut baseline,
        &mut candidate,
        &mut telemetry,
    ))
    .expect("shadow slot should publish");
    let (selection, estimate) = published(shadow);
    assert_eq!(selection, ForecastScheduleSlotSelection::Baseline);
    assert_eq!(estimate.0, "baseline-shadow");
    assert_state(&state, "baseline-2", "candidate-1", &["cancel-first"]);
    let on = block_on(run_forecast_schedule_slot_mode(
        &mut state,
        ForecastScheduleDemandShockMode::On,
        &Slot("on"),
        || {
            label_calls.set(label_calls.get() + 1);
            Some(Token("cancel-on"))
        },
        &mut baseline,
        &mut candidate,
        &mut telemetry,
    ))
    .expect("on slot should publish");
    let (selection, estimate) = published(on);
    assert_eq!(selection, ForecastScheduleSlotSelection::Candidate);
    assert_eq!(estimate.0, "candidate-on");
    assert_state(
        &state,
        "baseline-3",
        "candidate-2",
        &["cancel-first", "cancel-on"],
    );
    assert_eq!(label_calls.get(), 3);
    assert_eq!(candidate.calls, 2);
    assert_eq!(telemetry.calls, 2);
    assert_eq!(
        *trace.borrow(),
        [
            "baseline:first:roll=baseline-0:labels=",
            "baseline:shadow:roll=baseline-1:labels=cancel-first",
            "candidate:shadow:roll=candidate-0:labels=cancel-first",
            "telemetry:estimate=candidate-shadow:roll=candidate-1",
            "baseline:on:roll=baseline-2:labels=cancel-first",
            "candidate:on:roll=candidate-1:labels=cancel-first",
            "telemetry:estimate=candidate-on:roll=candidate-2",
        ]
    );
}

/// Missing and rejected candidates preserve only the advanced baseline carry.
#[test]
fn candidate_missing_and_rejection_preserve_unpublished_state() {
    // both failures occur after the baseline carry has advanced
    for reply in [Reply::Missing, Reply::Failed("candidate failed")] {
        let trace = Rc::new(RefCell::new(Vec::new()));
        let mut baseline = RecordingBuilder::new(
            "baseline",
            [Reply::Value {
                estimate: "baseline-new",
                rollover: "baseline-1",
            }],
            Rc::clone(&trace),
        );
        let mut candidate = RecordingBuilder::new("candidate", [reply], Rc::clone(&trace));
        let mut telemetry = RecordingTelemetry::new(None, Rc::clone(&trace));
        let mut state = state();
        let label_calls = Cell::new(0);
        let slot_estimate = Token("prior-estimate");
        let result = block_on(run_forecast_schedule_slot_mode(
            &mut state,
            ForecastScheduleDemandShockMode::Shadow,
            &Slot("candidate-failure"),
            || {
                label_calls.set(label_calls.get() + 1);
                Some(Token("current-cancel"))
            },
            &mut baseline,
            &mut candidate,
            &mut telemetry,
        ));
        assert!(matches!(
            result,
            Err(ForecastScheduleSlotModeError::CandidateMissing)
                | Err(ForecastScheduleSlotModeError::Candidate("candidate failed"))
        ));
        assert_eq!(candidate.calls, 1);
        assert_eq!(telemetry.calls, 0);
        assert_eq!(label_calls.get(), 0);
        assert_eq!(slot_estimate.0, "prior-estimate");
        assert_state(&state, "baseline-1", "candidate-0", &["prior-cancel"]);
    }
}

/// Telemetry failure occurs before candidate carry, labels, or estimate publication.
#[test]
fn telemetry_failure_preserves_unpublished_candidate_state() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut baseline = RecordingBuilder::new(
        "baseline",
        [Reply::Value {
            estimate: "baseline-new",
            rollover: "baseline-1",
        }],
        Rc::clone(&trace),
    );
    let mut candidate = RecordingBuilder::new(
        "candidate",
        [Reply::Value {
            estimate: "candidate-new",
            rollover: "candidate-1",
        }],
        Rc::clone(&trace),
    );
    let mut telemetry = RecordingTelemetry::new(Some("telemetry failed"), Rc::clone(&trace));
    let mut state = state();
    let label_calls = Cell::new(0);
    let slot_estimate = Token("prior-estimate");
    let result = block_on(run_forecast_schedule_slot_mode(
        &mut state,
        ForecastScheduleDemandShockMode::On,
        &Slot("telemetry-failure"),
        || {
            label_calls.set(label_calls.get() + 1);
            Some(Token("current-cancel"))
        },
        &mut baseline,
        &mut candidate,
        &mut telemetry,
    ));
    assert_eq!(
        result,
        Err(ForecastScheduleSlotModeError::CandidateTelemetry(
            "telemetry failed"
        ))
    );
    assert_eq!(label_calls.get(), 0);
    assert_eq!(slot_estimate.0, "prior-estimate");
    assert_state(&state, "baseline-1", "candidate-0", &["prior-cancel"]);
    assert_eq!(
        trace.borrow().last().map(String::as_str),
        Some("telemetry:estimate=candidate-new:roll=candidate-1")
    );
}

/// Keep the ordinary compile root separate from the test harness.
fn main() {}
