use super::*;

use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

use crate::jobs::forecast_public_wait::PublicForecastWaitOutcome;

/// Poll one owner-loop waiter without installing an executor.
fn poll_once(
    waiter: &mut (impl Future<Output = PublicForecastWaitOutcome> + Unpin),
) -> Poll<PublicForecastWaitOutcome> {
    Pin::new(waiter).poll(&mut Context::from_waker(Waker::noop()))
}

/// Extract one started token and its request-observer signal.
fn started(claim: PublicLiveScheduleClaim) -> (PublicForecastSignal, PublicLiveScheduleWork) {
    match claim {
        PublicLiveScheduleClaim::Start { signal, work } => (signal, work),
        PublicLiveScheduleClaim::Joined(_) => panic!("fresh key unexpectedly joined"),
    }
}

#[test]
/// Share one exact key while allowing a different route to refresh independently.
fn same_key_joins_while_distinct_keys_start_independently() {
    let mut refreshes = PublicLiveScheduleRefreshes::default();
    let (first_signal, first_work) = started(refreshes.claim("date:1:2".to_owned()));
    let joined_signal = match refreshes.claim("date:1:2".to_owned()) {
        PublicLiveScheduleClaim::Joined(signal) => signal,
        PublicLiveScheduleClaim::Start { .. } => panic!("same key started duplicate work"),
    };
    let (_distinct_signal, distinct_work) = started(refreshes.claim("date:2:1".to_owned()));

    assert_eq!(first_work.key(), "date:1:2");
    assert_eq!(distinct_work.key(), "date:2:1");
    assert!(refreshes.is_active("date:1:2"));
    assert!(refreshes.is_active("date:2:1"));

    let (mut first_waiter, _) = first_signal.observe();
    let (mut joined_waiter, _) = joined_signal.observe();
    assert_eq!(poll_once(&mut first_waiter), Poll::Pending);
    assert_eq!(poll_once(&mut joined_waiter), Poll::Pending);

    assert!(refreshes.owns(&first_work));
    let finished = match refreshes.retire(first_work) {
        Ok(finished) => finished,
        Err(_) => panic!("matching first work was rejected"),
    };
    assert!(!refreshes.is_active("date:1:2"));
    assert!(refreshes.is_active("date:2:1"));
    assert_eq!(poll_once(&mut first_waiter), Poll::Pending);
    assert_eq!(poll_once(&mut joined_waiter), Poll::Pending);
    finished.notify();
    assert_eq!(
        poll_once(&mut first_waiter),
        Poll::Ready(PublicForecastWaitOutcome::Finished)
    );
    assert_eq!(
        poll_once(&mut joined_waiter),
        Poll::Ready(PublicForecastWaitOutcome::Finished)
    );
    assert!(refreshes.finish(distinct_work).is_ok());
}

#[test]
/// Keep worker ownership active after a request-local 800 ms observation wins.
fn request_timeout_never_releases_the_detached_refresh() {
    let mut refreshes = PublicLiveScheduleRefreshes::default();
    let (signal, work) = started(refreshes.claim("future:7:8".to_owned()));
    let (mut waiter, timeout) = signal.observe();

    assert_eq!(poll_once(&mut waiter), Poll::Pending);
    timeout.report_elapsed();
    assert_eq!(
        poll_once(&mut waiter),
        Poll::Ready(PublicForecastWaitOutcome::TimedOut)
    );
    assert!(refreshes.is_active("future:7:8"));
    assert!(matches!(
        refreshes.claim("future:7:8".to_owned()),
        PublicLiveScheduleClaim::Joined(_)
    ));

    assert!(refreshes.finish(work).is_ok());
    assert!(!refreshes.is_active("future:7:8"));
}

#[test]
/// Return every rejected token without touching a different active generation.
fn foreign_and_stale_work_is_retained_without_releasing_current_generation() {
    let mut original = PublicLiveScheduleRefreshes::default();
    let mut foreign = PublicLiveScheduleRefreshes::default();
    let (_, original_work) = started(original.claim("same:key".to_owned()));
    let (_, current_work) = started(foreign.claim("same:key".to_owned()));

    let rejected = foreign
        .finish(original_work)
        .expect_err("foreign same-key generation must be rejected");
    assert_eq!(
        rejected.reason,
        PublicLiveScheduleFinishError::WrongGeneration
    );
    assert!(foreign.is_active("same:key"));
    assert!(original.finish(rejected.work).is_ok());

    assert!(foreign.finish(current_work).is_ok());
    assert!(!foreign.is_active("same:key"));
    let (_, stale_work) = started(foreign.claim("same:key".to_owned()));
    let rejected = original
        .finish(stale_work)
        .expect_err("missing original key preserves incoming work");
    assert_eq!(rejected.reason, PublicLiveScheduleFinishError::NoActiveKey);
    assert!(foreign.is_active("same:key"));
    assert!(foreign.finish(rejected.work).is_ok());
}
