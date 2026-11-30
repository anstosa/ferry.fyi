use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};

use super::{PublicForecastSignal, PublicForecastWaitOutcome};

/// Count executor notifications without running an executor.
#[derive(Default)]
struct WakeCounter {
    wakes: AtomicUsize,
}

impl Wake for WakeCounter {
    /// Count an owned wake notification.
    fn wake(self: Arc<Self>) {
        self.wakes.fetch_add(1, Ordering::SeqCst);
    }

    /// Count a borrowed wake notification.
    fn wake_by_ref(self: &Arc<Self>) {
        self.wakes.fetch_add(1, Ordering::SeqCst);
    }
}

/// Poll one waiter with a retained observable waker.
fn poll_waiter<F: Future + Unpin>(
    future: &mut F,
    wake_counter: &Arc<WakeCounter>,
) -> Poll<F::Output> {
    let waker: Waker = Waker::from(Arc::clone(wake_counter));
    let mut context = Context::from_waker(&waker);
    Pin::new(future).poll(&mut context)
}

/// Preserve `.then(true)` when completion arrived before the timeout but polling was delayed.
#[test]
fn completion_notification_wins_before_delayed_first_poll() {
    let (signal, notifier) = PublicForecastSignal::channel();
    let (mut waiter, timeout) = signal.observe();
    let wake_counter = Arc::new(WakeCounter::default());

    notifier.mark_finished();
    timeout.report_elapsed();

    assert_eq!(
        poll_waiter(&mut waiter, &wake_counter),
        Poll::Ready(PublicForecastWaitOutcome::Finished)
    );
    assert_eq!(wake_counter.wakes.load(Ordering::SeqCst), 0);
}

/// Preserve `.then(false)` when the independent timer callback arrived first.
#[test]
fn timeout_notification_wins_before_delayed_poll() {
    let (signal, notifier) = PublicForecastSignal::channel();
    let (mut waiter, timeout) = signal.observe();
    let wake_counter = Arc::new(WakeCounter::default());

    timeout.report_elapsed();
    notifier.mark_finished();
    notifier.mark_finished();

    assert_eq!(
        poll_waiter(&mut waiter, &wake_counter),
        Poll::Ready(PublicForecastWaitOutcome::TimedOut)
    );
    let (mut late_waiter, late_timeout) = signal.observe();
    late_timeout.report_elapsed();
    assert_eq!(
        poll_waiter(&mut late_waiter, &wake_counter),
        Poll::Ready(PublicForecastWaitOutcome::Finished)
    );
}

/// Wake every joined request once and retain completion for late observers.
#[test]
fn completion_notifies_multiple_and_late_observers_once() {
    let (signal, notifier) = PublicForecastSignal::channel();
    let (mut first, first_timeout) = signal.observe();
    let (mut second, second_timeout) = signal.observe();
    let first_wakes = Arc::new(WakeCounter::default());
    let second_wakes = Arc::new(WakeCounter::default());

    assert_eq!(poll_waiter(&mut first, &first_wakes), Poll::Pending);
    assert_eq!(poll_waiter(&mut second, &second_wakes), Poll::Pending);
    notifier.mark_finished();
    notifier.mark_finished();
    first_timeout.report_elapsed();
    second_timeout.report_elapsed();

    assert_eq!(first_wakes.wakes.load(Ordering::SeqCst), 1);
    assert_eq!(second_wakes.wakes.load(Ordering::SeqCst), 1);
    assert_eq!(
        poll_waiter(&mut first, &first_wakes),
        Poll::Ready(PublicForecastWaitOutcome::Finished)
    );
    assert_eq!(
        poll_waiter(&mut second, &second_wakes),
        Poll::Ready(PublicForecastWaitOutcome::Finished)
    );

    let (mut late, late_timeout) = signal.observe();
    late_timeout.report_elapsed();
    assert_eq!(
        poll_waiter(&mut late, &first_wakes),
        Poll::Ready(PublicForecastWaitOutcome::Finished)
    );
}

/// Dropping a request removes its registration, waker, and timer settlement target.
#[test]
fn dropped_waiter_unregisters_without_settling_worker() {
    let (signal, notifier) = PublicForecastSignal::channel();
    let (mut waiter, timeout) = signal.observe();
    let wake_counter = Arc::new(WakeCounter::default());

    assert_eq!(poll_waiter(&mut waiter, &wake_counter), Poll::Pending);
    assert_eq!(Arc::strong_count(&wake_counter), 2);
    drop(waiter);
    assert_eq!(Arc::strong_count(&wake_counter), 1);

    timeout.report_elapsed();
    assert_eq!(wake_counter.wakes.load(Ordering::SeqCst), 0);

    let (mut still_waiting, _) = signal.observe();
    assert_eq!(
        poll_waiter(&mut still_waiting, &wake_counter),
        Poll::Pending
    );
    notifier.mark_finished();
    assert_eq!(wake_counter.wakes.load(Ordering::SeqCst), 1);
    assert_eq!(
        poll_waiter(&mut still_waiting, &wake_counter),
        Poll::Ready(PublicForecastWaitOutcome::Finished)
    );
}

/// Re-polling replaces a stale task without retaining or waking it.
#[test]
fn repoll_replaces_stale_waker_without_leaking_it() {
    let (signal, notifier) = PublicForecastSignal::channel();
    let (mut waiter, _) = signal.observe();
    let stale = Arc::new(WakeCounter::default());
    let current = Arc::new(WakeCounter::default());

    assert_eq!(poll_waiter(&mut waiter, &stale), Poll::Pending);
    assert_eq!(Arc::strong_count(&stale), 2);
    assert_eq!(poll_waiter(&mut waiter, &current), Poll::Pending);
    assert_eq!(Arc::strong_count(&stale), 1);
    assert_eq!(Arc::strong_count(&current), 2);

    notifier.mark_finished();
    assert_eq!(stale.wakes.load(Ordering::SeqCst), 0);
    assert_eq!(current.wakes.load(Ordering::SeqCst), 1);
}

/// Emit the two event orders compared with the extracted TypeScript promise race.
#[test]
fn source_race_protocol() {
    let (completion_first_signal, completion_first_notifier) = PublicForecastSignal::channel();
    let (mut completion_first, completion_first_timeout) = completion_first_signal.observe();
    let (timeout_first_signal, timeout_first_notifier) = PublicForecastSignal::channel();
    let (mut timeout_first, timeout_first_callback) = timeout_first_signal.observe();
    let wake_counter = Arc::new(WakeCounter::default());

    completion_first_notifier.mark_finished();
    completion_first_timeout.report_elapsed();
    timeout_first_callback.report_elapsed();
    timeout_first_notifier.mark_finished();

    let Poll::Ready(completion_first) = poll_waiter(&mut completion_first, &wake_counter) else {
        panic!("completion-first race remained pending");
    };
    let Poll::Ready(timeout_first) = poll_waiter(&mut timeout_first, &wake_counter) else {
        panic!("timeout-first race remained pending");
    };
    println!(
        "forecast public wait oracle begin\ncompletion-before-timeout={completion_first:?}\n\
         timeout-before-completion={timeout_first:?}\nforecast public wait oracle end"
    );
}
