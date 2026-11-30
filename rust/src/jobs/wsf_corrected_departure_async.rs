//! Concurrent custody for every corrected-departure receipt and inner update task.

use std::{
    collections::VecDeque,
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};

use super::{
    wsf_corrected_departure::{
        CorrectedDepartureError, CorrectedDeparturePhase, CorrectedDepartureSummary,
    },
    wsf_vessel_status_projection::{WsfCorrectedDepartureFailure, WsfCorrectedDepartureReceipt},
};

/// Preserve one fulfilled receipt summary at its source position.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfIndexedCorrectedDepartureSummary {
    pub source_index: usize,
    pub summary: CorrectedDepartureSummary,
}

/// Preserve the first chronologically settled rejection and its source position.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfIndexedCorrectedDepartureFailure<E> {
    pub source_index: usize,
    pub failure: WsfCorrectedDepartureFailure<E>,
}

/// Aggregate only non-identifying work counts known after complete attachment.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WsfCorrectedDepartureAggregateSummary {
    pub receipts_attached: usize,
    pub started_receipts: usize,
    pub deferred_rejections: usize,
    pub invalid_timestamp_rejections: usize,
    pub port_rejections: usize,
    pub schedules_examined: usize,
    pub terminal_matches: usize,
    pub unchanged_crossings: usize,
    pub unique_crossings: usize,
    pub updates_started: usize,
}

impl WsfCorrectedDepartureAggregateSummary {
    /// Record one discovered summary without retaining identifiers.
    fn add_summary(&mut self, summary: CorrectedDepartureSummary) {
        self.schedules_examined += summary.schedules_examined;
        self.terminal_matches += summary.terminal_matches;
        self.unchanged_crossings += summary.unchanged_crossings;
        self.unique_crossings += summary.unique_crossings;
        self.updates_started += summary.updates_started;
    }
}

/// Retain one unresolved attached future after rejection or cancellation.
#[must_use = "unresolved corrected-departure task custody must be drained or intentionally dropped"]
pub struct WsfCorrectedDepartureTaskCustody<F> {
    future: Pin<Box<F>>,
    source_index: usize,
    task_index: usize,
    wake: Arc<ChildWake>,
}

impl<F> WsfCorrectedDepartureTaskCustody<F> {
    /// Return the source receipt position.
    pub const fn source_index(&self) -> usize {
        self.source_index
    }

    /// Return the task position inside its source receipt.
    pub const fn task_index(&self) -> usize {
        self.task_index
    }

    /// Transfer the still-pinned future to a caller-owned drain barrier.
    pub fn into_future(self) -> Pin<Box<F>> {
        self.future
    }
}

/// Report full success, first rejection, or explicit caller cancellation.
#[must_use = "corrected-departure settlement may retain unresolved task custody"]
pub enum WsfCorrectedDepartureAsyncOutcome<F, E> {
    Fulfilled {
        aggregate: WsfCorrectedDepartureAggregateSummary,
        summaries: Vec<WsfIndexedCorrectedDepartureSummary>,
    },
    Rejected {
        aggregate: WsfCorrectedDepartureAggregateSummary,
        first_failure: WsfIndexedCorrectedDepartureFailure<E>,
        fulfilled_before_failure: Vec<WsfIndexedCorrectedDepartureSummary>,
        deferred_rejections: Vec<WsfIndexedCorrectedDepartureFailure<E>>,
        remaining_custody: Vec<WsfCorrectedDepartureTaskCustody<F>>,
    },
    Cancelled {
        aggregate: WsfCorrectedDepartureAggregateSummary,
        fulfilled_before_cancel: Vec<WsfIndexedCorrectedDepartureSummary>,
        deferred_rejections: Vec<WsfIndexedCorrectedDepartureFailure<E>>,
        remaining_custody: Vec<WsfCorrectedDepartureTaskCustody<F>>,
    },
}

struct ReceiptProgress {
    pending_tasks: usize,
    summary: CorrectedDepartureSummary,
}

struct ReadyQueue {
    indexes: Mutex<VecDeque<usize>>,
    parent: Mutex<Option<Waker>>,
}

struct ChildWake {
    index: usize,
    queued: AtomicBool,
    queue: Weak<ReadyQueue>,
}

impl Wake for ChildWake {
    /// Queue one child in wake order and notify the outer barrier.
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    /// Avoid duplicate queue entries while one readiness observation is pending.
    fn wake_by_ref(self: &Arc<Self>) {
        // only the first outstanding wake owns a queue position
        if self.queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let Some(queue) = self.queue.upgrade() else {
            return;
        };
        queue
            .indexes
            .lock()
            .expect("corrected-departure ready queue")
            .push_back(self.index);
        let parent = queue
            .parent
            .lock()
            .expect("corrected-departure parent waker")
            .clone();
        // notify without retaining the parent-waker lock across executor code
        if let Some(parent) = parent {
            parent.wake();
        }
    }
}

/// Poll every attached update concurrently without dropping sibling custody.
#[must_use = "the corrected-departure barrier must be awaited or explicitly cancelled"]
pub struct WsfCorrectedDepartureAsync<F, E> {
    aggregate: WsfCorrectedDepartureAggregateSummary,
    deferred_rejections: Vec<Option<WsfIndexedCorrectedDepartureFailure<E>>>,
    fulfilled: Vec<WsfIndexedCorrectedDepartureSummary>,
    initial_poll_pending: bool,
    queue: Arc<ReadyQueue>,
    receipts: Vec<Option<ReceiptProgress>>,
    tasks: Vec<Option<WsfCorrectedDepartureTaskCustody<F>>>,
    terminal: bool,
}

impl<F, E> Unpin for WsfCorrectedDepartureAsync<F, E> {}

impl<F, E> WsfCorrectedDepartureAsync<F, E> {
    /// Cancel observation while returning every unresolved future and deferred failure.
    pub fn cancel(mut self) -> WsfCorrectedDepartureAsyncOutcome<F, E> {
        self.terminal = true;
        // partial summaries retain original receipt order
        self.fulfilled
            .sort_unstable_by_key(|item| item.source_index);
        WsfCorrectedDepartureAsyncOutcome::Cancelled {
            aggregate: self.aggregate,
            fulfilled_before_cancel: self.fulfilled,
            deferred_rejections: take_deferred_rejections(&mut self.deferred_rejections),
            remaining_custody: take_remaining_tasks(&mut self.tasks),
        }
    }

    /// Cancel a conventionally boxed future while preserving unresolved custody.
    pub fn cancel_pinned(self: Pin<Box<Self>>) -> WsfCorrectedDepartureAsyncOutcome<F, E> {
        Pin::into_inner(self).cancel()
    }

    /// Convert one settled task into receipt progress or the first typed failure.
    fn observe_task(
        &mut self,
        source_index: usize,
        outcome: Result<(), E>,
    ) -> Option<WsfIndexedCorrectedDepartureFailure<E>> {
        let progress = self.receipts[source_index]
            .as_mut()
            .expect("attached task must retain receipt progress");
        // a failed inner update rejects its receipt-level Promise-all immediately
        if let Err(source) = outcome {
            let summary = progress.summary;
            self.receipts[source_index] = None;
            return Some(WsfIndexedCorrectedDepartureFailure {
                source_index,
                failure: WsfCorrectedDepartureFailure::Port(CorrectedDepartureError {
                    phase: CorrectedDeparturePhase::AwaitUpdates,
                    summary,
                    source,
                }),
            });
        }
        progress.pending_tasks -= 1;
        // publish a receipt summary only after all of its inner tasks fulfill
        if progress.pending_tasks == 0 {
            let summary = progress.summary;
            self.receipts[source_index] = None;
            self.fulfilled.push(WsfIndexedCorrectedDepartureSummary {
                source_index,
                summary,
            });
        }
        None
    }

    /// Finish the outer barrier on the first observed rejection.
    fn reject(
        &mut self,
        first_failure: WsfIndexedCorrectedDepartureFailure<E>,
    ) -> WsfCorrectedDepartureAsyncOutcome<F, E> {
        self.terminal = true;
        // partial summaries retain original receipt order
        self.fulfilled
            .sort_unstable_by_key(|item| item.source_index);
        WsfCorrectedDepartureAsyncOutcome::Rejected {
            aggregate: self.aggregate,
            first_failure,
            fulfilled_before_failure: std::mem::take(&mut self.fulfilled),
            deferred_rejections: take_deferred_rejections(&mut self.deferred_rejections),
            remaining_custody: take_remaining_tasks(&mut self.tasks),
        }
    }
}

impl<F, E> Future for WsfCorrectedDepartureAsync<F, E>
where
    F: Future<Output = Result<(), E>>,
{
    type Output = WsfCorrectedDepartureAsyncOutcome<F, E>;

    /// Poll woken children in settlement order after one complete initial attachment pass.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        assert!(
            !this.terminal,
            "completed corrected-departure barrier polled again"
        );
        *this.queue.parent.lock().expect("parent waker") = Some(context.waker().clone());
        // deferred receipt rejections settle only after every receipt and task was attached
        if let Some(position) = this.deferred_rejections.iter().position(Option::is_some) {
            let first_failure = this.deferred_rejections[position]
                .take()
                .expect("located deferred rejection");
            return Poll::Ready(this.reject(first_failure));
        }
        // every child receives its initial poll before later wake-driven polls
        if this.initial_poll_pending {
            this.initial_poll_pending = false;
            for task_index in 0..this.tasks.len() {
                if let Some(outcome) = poll_task(&mut this.tasks, task_index) {
                    let source_index = outcome.0;
                    // the first task rejection ends observation but returns all siblings
                    if let Some(first_failure) = this.observe_task(source_index, outcome.1) {
                        return Poll::Ready(this.reject(first_failure));
                    }
                }
            }
        }
        let ready_count = this.queue.indexes.lock().expect("ready queue").len();
        // process one wake snapshot so self-waking pending tasks yield to the executor
        for _ in 0..ready_count {
            let task_index = this.queue.indexes.lock().expect("ready queue").pop_front();
            let Some(task_index) = task_index else {
                break;
            };
            // stale wake entries belong to already-settled tasks
            if this.tasks.get(task_index).is_none_or(Option::is_none) {
                continue;
            }
            if let Some(outcome) = poll_task(&mut this.tasks, task_index) {
                let source_index = outcome.0;
                // the first wake-ordered rejection ends observation
                if let Some(first_failure) = this.observe_task(source_index, outcome.1) {
                    return Poll::Ready(this.reject(first_failure));
                }
            }
        }
        // no remaining tasks means every started receipt has fulfilled
        if this.tasks.iter().all(Option::is_none) {
            this.terminal = true;
            let mut summaries = std::mem::take(&mut this.fulfilled);
            summaries.sort_unstable_by_key(|item| item.source_index);
            return Poll::Ready(WsfCorrectedDepartureAsyncOutcome::Fulfilled {
                aggregate: this.aggregate,
                summaries,
            });
        }
        Poll::Pending
    }
}

/// Attach every initiated inner task before returning the outer future.
pub fn await_all_corrected_departures<T, E, F>(
    receipts: Vec<WsfCorrectedDepartureReceipt<T, E>>,
    mut attach: impl FnMut(usize, usize, T) -> F,
) -> WsfCorrectedDepartureAsync<F, E>
where
    F: Future<Output = Result<(), E>>,
{
    let queue = Arc::new(ReadyQueue {
        indexes: Mutex::new(VecDeque::new()),
        parent: Mutex::new(None),
    });
    let receipt_count = receipts.len();
    let mut aggregate = WsfCorrectedDepartureAggregateSummary::default();
    let mut deferred_rejections = Vec::new();
    let mut fulfilled = Vec::new();
    let mut receipt_progress = (0..receipt_count).map(|_| None).collect::<Vec<_>>();
    let mut tasks = Vec::new();
    // extract and attach the complete receipt vector before any future can be polled
    for (source_index, receipt) in receipts.into_iter().enumerate() {
        aggregate.receipts_attached += 1;
        match receipt {
            WsfCorrectedDepartureReceipt::Started(started) => {
                aggregate.started_receipts += 1;
                let (summary, started_tasks) = started.into_parts();
                aggregate.add_summary(summary);
                let pending_tasks = started_tasks.len();
                // empty Promise-all receipts fulfill without creating task custody
                if pending_tasks == 0 {
                    fulfilled.push(WsfIndexedCorrectedDepartureSummary {
                        source_index,
                        summary,
                    });
                    continue;
                }
                receipt_progress[source_index] = Some(ReceiptProgress {
                    pending_tasks,
                    summary,
                });
                // preserve source task order while initiating every future
                for (task_index, task) in started_tasks.into_iter().enumerate() {
                    let index = tasks.len();
                    let wake = Arc::new(ChildWake {
                        index,
                        queued: AtomicBool::new(false),
                        queue: Arc::downgrade(&queue),
                    });
                    tasks.push(Some(WsfCorrectedDepartureTaskCustody {
                        future: Box::pin(attach(source_index, task_index, task)),
                        source_index,
                        task_index,
                        wake,
                    }));
                }
            }
            WsfCorrectedDepartureReceipt::Rejected(failure) => {
                aggregate.deferred_rejections += 1;
                // retain aggregate work from a correction port that failed during launch
                match &failure {
                    WsfCorrectedDepartureFailure::InvalidTimestampDomain { .. } => {
                        aggregate.invalid_timestamp_rejections += 1;
                    }
                    WsfCorrectedDepartureFailure::Port(error) => {
                        aggregate.port_rejections += 1;
                        aggregate.add_summary(error.summary);
                    }
                }
                deferred_rejections.push(Some(WsfIndexedCorrectedDepartureFailure {
                    source_index,
                    failure,
                }));
            }
        }
    }
    WsfCorrectedDepartureAsync {
        aggregate,
        deferred_rejections,
        fulfilled,
        initial_poll_pending: true,
        queue,
        receipts: receipt_progress,
        tasks,
        terminal: false,
    }
}

/// Poll one child using its queue-aware waker and consume only a settled future.
fn poll_task<F, E>(
    tasks: &mut [Option<WsfCorrectedDepartureTaskCustody<F>>],
    index: usize,
) -> Option<(usize, Result<(), E>)>
where
    F: Future<Output = Result<(), E>>,
{
    let task = tasks[index].as_mut().expect("pollable task custody");
    task.wake.queued.store(false, Ordering::Release);
    let waker = Waker::from(Arc::clone(&task.wake));
    let mut context = Context::from_waker(&waker);
    match task.future.as_mut().poll(&mut context) {
        Poll::Pending => None,
        Poll::Ready(outcome) => {
            let source_index = task.source_index;
            tasks[index] = None;
            Some((source_index, outcome))
        }
    }
}

/// Move every unobserved deferred rejection into a terminal outcome.
fn take_deferred_rejections<E>(
    deferred: &mut [Option<WsfIndexedCorrectedDepartureFailure<E>>],
) -> Vec<WsfIndexedCorrectedDepartureFailure<E>> {
    deferred.iter_mut().filter_map(Option::take).collect()
}

/// Move every unresolved future into a terminal outcome without cancelling it.
fn take_remaining_tasks<F>(
    tasks: &mut [Option<WsfCorrectedDepartureTaskCustody<F>>],
) -> Vec<WsfCorrectedDepartureTaskCustody<F>> {
    tasks.iter_mut().filter_map(Option::take).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::MutexGuard;

    use super::*;
    use crate::wsf_corrected_departure::{
        CorrectedDepartureEffects, CorrectedDepartureInput, CorrectedDepartureSlot,
        start_corrected_departure,
    };
    use crate::wsf_vessel_status_projection::WsfCorrectionTimestampField;

    struct ManualState {
        outcomes: Vec<Option<Result<(), &'static str>>>,
        wakers: Vec<Option<Waker>>,
    }

    struct ManualFuture {
        index: usize,
        state: Arc<Mutex<ManualState>>,
    }

    impl Future for ManualFuture {
        type Output = Result<(), &'static str>;

        /// Resolve only after the synthetic controller supplies an outcome.
        fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
            let mut state = self.state.lock().expect("manual future state");
            // consume an explicitly settled result exactly once
            if let Some(outcome) = state.outcomes[self.index].take() {
                return Poll::Ready(outcome);
            }
            state.wakers[self.index] = Some(context.waker().clone());
            Poll::Pending
        }
    }

    struct ManualController {
        state: Arc<Mutex<ManualState>>,
    }

    impl ManualController {
        /// Build a fixed number of independently settled futures.
        fn new(count: usize) -> Self {
            Self {
                state: Arc::new(Mutex::new(ManualState {
                    outcomes: (0..count).map(|_| None).collect(),
                    wakers: (0..count).map(|_| None).collect(),
                })),
            }
        }

        /// Create the future assigned to one accepted task ID.
        fn future(&self, index: usize) -> ManualFuture {
            ManualFuture {
                index,
                state: Arc::clone(&self.state),
            }
        }

        /// Settle and wake one future in deterministic chronological order.
        fn settle(&self, index: usize, outcome: Result<(), &'static str>) {
            let mut state = self.state.lock().expect("manual controller state");
            state.outcomes[index] = Some(outcome);
            let waker = state.wakers[index].take();
            drop(state);
            // wake only after publishing the synthetic result
            if let Some(waker) = waker {
                waker.wake();
            }
        }

        /// Borrow state only for test assertions.
        fn state(&self) -> MutexGuard<'_, ManualState> {
            self.state.lock().expect("manual state assertion")
        }
    }

    #[derive(Clone)]
    struct FakeSchedule(u8);

    struct FakeEffects;

    impl CorrectedDepartureEffects for FakeEffects {
        type Crossing = u8;
        type CrossingObjectIdentity = u8;
        type Error = &'static str;
        type Schedule = FakeSchedule;
        type UpdateTask = usize;

        /// Return the single fixture terminal.
        fn schedule_terminal_id<'a>(&mut self, _schedule: &'a Self::Schedule) -> &'a str {
            "1"
        }

        /// Resolve one task-bearing slot per fixture schedule.
        fn corrected_slot(
            &mut self,
            schedule: &Self::Schedule,
            _departure_time_seconds: i64,
        ) -> Option<CorrectedDepartureSlot<Self::Crossing>> {
            Some(CorrectedDepartureSlot {
                assigned_vessel_id: Some("74".to_owned()),
                crossing: Some(schedule.0),
            })
        }

        /// Use the fixture crossing as object identity.
        fn crossing_object_identity(
            &mut self,
            crossing: &Self::Crossing,
        ) -> Self::CrossingObjectIdentity {
            *crossing
        }

        /// Require every fixture crossing update.
        fn crossing_departure_delta(&mut self, _crossing: &Self::Crossing) -> Option<i64> {
            None
        }

        /// Convert the fixture ID into its manual future index.
        fn start_crossing_update(
            &mut self,
            crossing: Self::Crossing,
            _departure_delta_seconds: i64,
        ) -> Result<Self::UpdateTask, Self::Error> {
            Ok(usize::from(crossing))
        }

        /// The outer async barrier owns completion in these tests.
        fn await_crossing_updates(
            &mut self,
            _tasks: Vec<Self::UpdateTask>,
        ) -> Result<(), Self::Error> {
            unreachable!("outer async barrier owns tasks")
        }
    }

    /// Build one started receipt with the requested task IDs.
    fn started(ids: &[u8]) -> WsfCorrectedDepartureReceipt<usize, &'static str> {
        let input = CorrectedDepartureInput {
            departed_time_seconds: 2,
            departure_terminal_id: "1".to_owned(),
            departure_time_seconds: 1,
            vessel_id: "74".to_owned(),
        };
        let schedules = ids.iter().copied().map(FakeSchedule).collect::<Vec<_>>();
        WsfCorrectedDepartureReceipt::Started(
            start_corrected_departure(&input, &schedules, &mut FakeEffects)
                .expect("fixture correction start"),
        )
    }

    /// Build one immediately rejected receipt.
    fn rejected() -> WsfCorrectedDepartureReceipt<usize, &'static str> {
        WsfCorrectedDepartureReceipt::Rejected(
            WsfCorrectedDepartureFailure::InvalidTimestampDomain {
                field: WsfCorrectionTimestampField::Observed,
            },
        )
    }

    /// Poll one pinned barrier without an executor.
    fn poll_barrier<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
        future.poll(&mut Context::from_waker(Waker::noop()))
    }

    /// Later receipt fulfillment and earlier receipt rejection follow wake chronology.
    #[test]
    fn delayed_tasks_attach_all_and_preserve_first_failure_custody() {
        let controller = ManualController::new(3);
        let mut attachments = Vec::new();
        let mut barrier = Box::pin(await_all_corrected_departures(
            vec![started(&[0, 1]), started(&[2])],
            |source_index, task_index, task| {
                attachments.push((source_index, task_index, task));
                controller.future(task)
            },
        ));
        assert_eq!(attachments, vec![(0, 0, 0), (0, 1, 1), (1, 0, 2)]);
        assert!(poll_barrier(barrier.as_mut()).is_pending());
        assert!(controller.state().wakers.iter().all(Option::is_some));
        controller.settle(2, Ok(()));
        assert!(poll_barrier(barrier.as_mut()).is_pending());
        controller.settle(1, Err("late update failed"));
        let Poll::Ready(WsfCorrectedDepartureAsyncOutcome::Rejected {
            first_failure,
            fulfilled_before_failure,
            remaining_custody,
            ..
        }) = poll_barrier(barrier.as_mut())
        else {
            panic!("wake-ordered rejection must settle the barrier");
        };
        assert_eq!(first_failure.source_index, 0);
        assert!(matches!(
            first_failure.failure,
            WsfCorrectedDepartureFailure::Port(CorrectedDepartureError {
                phase: CorrectedDeparturePhase::AwaitUpdates,
                source: "late update failed",
                ..
            })
        ));
        assert_eq!(fulfilled_before_failure[0].source_index, 1);
        assert_eq!(remaining_custody.len(), 1);
        assert_eq!(remaining_custody[0].source_index(), 0);
        assert_eq!(remaining_custody[0].task_index(), 0);
    }

    /// Full success publishes summaries in source order despite reverse settlement.
    #[test]
    fn fulfilled_summaries_recover_source_order() {
        let controller = ManualController::new(2);
        let mut barrier = Box::pin(await_all_corrected_departures(
            vec![started(&[0]), started(&[1])],
            |_, _, task| controller.future(task),
        ));
        assert!(poll_barrier(barrier.as_mut()).is_pending());
        controller.settle(1, Ok(()));
        assert!(poll_barrier(barrier.as_mut()).is_pending());
        controller.settle(0, Ok(()));
        let Poll::Ready(WsfCorrectedDepartureAsyncOutcome::Fulfilled {
            aggregate,
            summaries,
        }) = poll_barrier(barrier.as_mut())
        else {
            panic!("all fulfilled tasks must settle the barrier");
        };
        assert_eq!(aggregate.receipts_attached, 2);
        assert_eq!(aggregate.started_receipts, 2);
        assert_eq!(aggregate.updates_started, 2);
        assert_eq!(
            summaries
                .iter()
                .map(|item| item.source_index)
                .collect::<Vec<_>>(),
            vec![0, 1]
        );
    }

    /// Deferred rejection remains unobserved until later receipt tasks are attached.
    #[test]
    fn deferred_rejection_keeps_all_started_siblings() {
        let controller = ManualController::new(2);
        let mut attachments = Vec::new();
        let mut barrier = Box::pin(await_all_corrected_departures(
            vec![rejected(), started(&[0, 1])],
            |source_index, task_index, task| {
                attachments.push((source_index, task_index, task));
                controller.future(task)
            },
        ));
        assert_eq!(attachments, vec![(1, 0, 0), (1, 1, 1)]);
        let Poll::Ready(WsfCorrectedDepartureAsyncOutcome::Rejected {
            first_failure,
            remaining_custody,
            ..
        }) = poll_barrier(barrier.as_mut())
        else {
            panic!("deferred failure must reject on first observation");
        };
        assert_eq!(first_failure.source_index, 0);
        assert_eq!(remaining_custody.len(), 2);
    }

    /// Explicit cancellation returns tasks and unobserved failures to the caller.
    #[test]
    fn cancellation_returns_every_unresolved_resource() {
        let controller = ManualController::new(1);
        let barrier =
            await_all_corrected_departures(vec![started(&[0]), rejected()], |_, _, task| {
                controller.future(task)
            });
        let WsfCorrectedDepartureAsyncOutcome::Cancelled {
            deferred_rejections,
            remaining_custody,
            ..
        } = barrier.cancel()
        else {
            panic!("explicit cancellation must retain custody");
        };
        assert_eq!(deferred_rejections.len(), 1);
        assert_eq!(deferred_rejections[0].source_index, 1);
        assert_eq!(remaining_custody.len(), 1);
        assert_eq!(remaining_custody[0].source_index(), 0);
    }
}
