//! Per-pipeline scheduled OpenAI camera singleflight completion sharing.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use super::openai_camera_scheduled_driver::{
    OpenaiCameraScheduledDriverError, OpenaiCameraScheduledDriverOutcome,
};

/// Bind the generic join to the verified scheduled lifecycle result.
pub type OpenaiCameraScheduledLifecycleJoin<E> = OpenaiCameraScheduledJoin<
    OpenaiCameraScheduledDriverOutcome,
    OpenaiCameraScheduledDriverError<E>,
>;

/// Share one concrete scheduled lifecycle driver result through the local join scope.
pub fn run_openai_camera_scheduled_joined<E, F>(
    join: &OpenaiCameraScheduledLifecycleJoin<E>,
    lifecycle: F,
) -> Result<
    Arc<Result<OpenaiCameraScheduledDriverOutcome, OpenaiCameraScheduledDriverError<E>>>,
    OpenaiCameraScheduledJoinError,
>
where
    F: FnOnce() -> Result<OpenaiCameraScheduledDriverOutcome, OpenaiCameraScheduledDriverError<E>>,
{
    join.run_shared(lifecycle)
}

/// Report bounded arithmetic, leader unwind, or poisoned synchronization failures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraScheduledJoinError {
    FollowerCountOverflow,
    GenerationLost,
    GenerationOverflow,
    LeaderPanicked,
    Poisoned,
}

/// Track one active lifecycle and its already-admitted followers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ActiveGeneration {
    followers: usize,
    generation: u64,
}

/// Preserve either an ordinary shared result or an explicit leader-unwind terminal.
enum SettledGeneration<O, E> {
    LeaderPanicked,
    Outcome(Arc<Result<O, E>>),
}

/// Retain one settlement until every admitted follower receives it.
struct CompletedGeneration<O, E> {
    remaining_followers: usize,
    settlement: SettledGeneration<O, E>,
}

/// Keep active and completed generations local to one pipeline instance.
struct OpenaiCameraScheduledJoinInner<O, E> {
    active: Option<ActiveGeneration>,
    completed: HashMap<u64, CompletedGeneration<O, E>>,
    next_generation: u64,
}

/// Run exactly one scheduled lifecycle while concurrent callers join its outcome.
pub struct OpenaiCameraScheduledJoin<O, E> {
    changed: Condvar,
    inner: Mutex<OpenaiCameraScheduledJoinInner<O, E>>,
}

/// Publish a terminal settlement if the active leader unwinds unexpectedly.
struct LeaderUnwindGuard<'a, O, E> {
    armed: bool,
    generation: u64,
    join: &'a OpenaiCameraScheduledJoin<O, E>,
}

impl<'a, O, E> LeaderUnwindGuard<'a, O, E> {
    /// Arm cleanup for one newly admitted leader generation.
    fn new(join: &'a OpenaiCameraScheduledJoin<O, E>, generation: u64) -> Self {
        Self {
            armed: true,
            generation,
            join,
        }
    }

    /// Disarm only after the ordinary outcome is safely published.
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl<O, E> Drop for LeaderUnwindGuard<'_, O, E> {
    /// Wake admitted followers without intercepting the original unwind.
    fn drop(&mut self) {
        // ordinary completion has already published its exact shared result
        if !self.armed {
            return;
        }
        self.join.publish_leader_panic(self.generation);
    }
}

impl<O, E> OpenaiCameraScheduledJoin<O, E> {
    /// Construct one idle per-pipeline singleflight scope.
    pub fn new() -> Self {
        Self {
            changed: Condvar::new(),
            inner: Mutex::new(OpenaiCameraScheduledJoinInner {
                active: None,
                completed: HashMap::new(),
                next_generation: 1,
            }),
        }
    }

    /// Run one leader closure or wait for the exact active generation's shared result.
    pub fn run_shared<F>(
        &self,
        lifecycle: F,
    ) -> Result<Arc<Result<O, E>>, OpenaiCameraScheduledJoinError>
    where
        F: FnOnce() -> Result<O, E>,
    {
        let mut inner = self.lock_inner()?;
        // concurrent callers capture the current generation before waiting
        if let Some(active) = inner.active {
            let followers = active
                .followers
                .checked_add(1)
                .ok_or(OpenaiCameraScheduledJoinError::FollowerCountOverflow)?;
            inner.active = Some(ActiveGeneration {
                followers,
                generation: active.generation,
            });
            return self.wait_for_generation(inner, active.generation);
        }
        let generation = inner.next_generation;
        inner.next_generation = generation
            .checked_add(1)
            .ok_or(OpenaiCameraScheduledJoinError::GenerationOverflow)?;
        inner.active = Some(ActiveGeneration {
            followers: 0,
            generation,
        });
        drop(inner);

        let mut unwind_guard = LeaderUnwindGuard::new(self, generation);
        let outcome = Arc::new(lifecycle());
        let mut inner = self.lock_inner()?;
        let active = inner
            .active
            .take()
            .filter(|active| active.generation == generation)
            .ok_or(OpenaiCameraScheduledJoinError::GenerationLost)?;
        // retain settled output only while admitted followers still need it
        if active.followers > 0 {
            inner.completed.insert(
                generation,
                CompletedGeneration {
                    remaining_followers: active.followers,
                    settlement: SettledGeneration::Outcome(Arc::clone(&outcome)),
                },
            );
        }
        unwind_guard.disarm();
        drop(inner);
        self.changed.notify_all();
        Ok(outcome)
    }

    /// Clear one unwinding leader and publish a terminal to every admitted follower.
    fn publish_leader_panic(&self, generation: u64) {
        // a poisoned mutex already gives every awakened waiter a typed failure
        if let Ok(mut inner) = self.inner.lock() {
            // clear only the generation owned by this unwinding guard
            let active = match inner.active {
                Some(active) if active.generation == generation => {
                    inner.active = None;
                    Some(active)
                }
                _ => None,
            };
            // retain the explicit unwind terminal only for admitted followers
            if let Some(active) = active.filter(|active| active.followers > 0) {
                inner.completed.insert(
                    generation,
                    CompletedGeneration {
                        remaining_followers: active.followers,
                        settlement: SettledGeneration::LeaderPanicked,
                    },
                );
            }
        }
        self.changed.notify_all();
    }

    /// Lock the local singleflight state without recovering poisoned custody.
    fn lock_inner(
        &self,
    ) -> Result<MutexGuard<'_, OpenaiCameraScheduledJoinInner<O, E>>, OpenaiCameraScheduledJoinError>
    {
        self.inner
            .lock()
            .map_err(|_| OpenaiCameraScheduledJoinError::Poisoned)
    }

    /// Wait until one captured generation settles, then consume one follower share.
    fn wait_for_generation(
        &self,
        mut inner: MutexGuard<'_, OpenaiCameraScheduledJoinInner<O, E>>,
        generation: u64,
    ) -> Result<Arc<Result<O, E>>, OpenaiCameraScheduledJoinError> {
        // tolerate spurious wakeups without joining a later generation
        loop {
            let ready = inner.completed.get_mut(&generation).map(|completed| {
                completed.remaining_followers -= 1;
                // preserve ordinary allocation identity but type leader unwind separately
                let result = match &completed.settlement {
                    SettledGeneration::LeaderPanicked => {
                        Err(OpenaiCameraScheduledJoinError::LeaderPanicked)
                    }
                    SettledGeneration::Outcome(outcome) => Ok(Arc::clone(outcome)),
                };
                (result, completed.remaining_followers == 0)
            });
            // remove settled custody only after the final admitted follower receives it
            if let Some((result, remove)) = ready {
                if remove {
                    inner.completed.remove(&generation);
                }
                return result;
            }
            let still_active = inner
                .active
                .is_some_and(|active| active.generation == generation);
            // a generation cannot disappear before publishing every follower outcome
            if !still_active {
                return Err(OpenaiCameraScheduledJoinError::GenerationLost);
            }
            inner = self
                .changed
                .wait(inner)
                .map_err(|_| OpenaiCameraScheduledJoinError::Poisoned)?;
        }
    }

    /// Inspect the active follower count only in deterministic inert tests.
    #[cfg(test)]
    fn follower_count(&self) -> usize {
        self.inner
            .lock()
            .expect("test singleflight lock remains healthy")
            .active
            .map_or(0, |active| active.followers)
    }
}

impl<O, E> Default for OpenaiCameraScheduledJoin<O, E> {
    /// Preserve the same first generation as explicit construction.
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Barrier, mpsc};
    use std::thread;
    use std::time::Duration;

    use super::*;

    const PIPELINE_SOURCE: &str = include_str!("../../../server/lib/openaiCameraPipeline.ts");

    /// Wait until every inert follower has entered the active generation.
    fn wait_for_followers(join: &OpenaiCameraScheduledJoin<u32, &'static str>, expected: usize) {
        // bound cooperative scheduling instead of sleeping or timing out
        for _ in 0..100_000 {
            // stop as soon as every follower owns the shared generation
            if join.follower_count() == expected {
                return;
            }
            thread::yield_now();
        }
        panic!("followers did not enter the shared generation");
    }

    /// Bind shared promise identity and finally release to the current pipeline source.
    #[test]
    fn source_contract_returns_one_inflight_completion_and_clears_after_settlement() {
        assert!(PIPELINE_SOURCE.contains("if (this.inProgress)"));
        assert!(PIPELINE_SOURCE.contains("return this.inProgress"));
        assert!(PIPELINE_SOURCE.contains("this.runScheduledRound().finally(() =>"));
        assert!(PIPELINE_SOURCE.contains("this.inProgress = null"));
    }

    /// Run one lifecycle and share its exact success allocation with every follower.
    #[test]
    fn concurrent_callers_share_one_successful_lifecycle() {
        let join = Arc::new(OpenaiCameraScheduledJoin::<u32, &'static str>::new());
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let lifecycle_calls = Arc::new(AtomicUsize::new(0));

        let leader = {
            let join = Arc::clone(&join);
            let entered = Arc::clone(&entered);
            let release = Arc::clone(&release);
            let lifecycle_calls = Arc::clone(&lifecycle_calls);
            thread::spawn(move || {
                join.run_shared(|| {
                    lifecycle_calls.fetch_add(1, Ordering::SeqCst);
                    entered.wait();
                    release.wait();
                    Ok(42)
                })
                .unwrap()
            })
        };
        entered.wait();
        let followers = (0..3)
            .map(|_| {
                let join = Arc::clone(&join);
                let lifecycle_calls = Arc::clone(&lifecycle_calls);
                thread::spawn(move || {
                    join.run_shared(|| {
                        lifecycle_calls.fetch_add(1, Ordering::SeqCst);
                        Ok(999)
                    })
                    .unwrap()
                })
            })
            .collect::<Vec<_>>();
        wait_for_followers(&join, followers.len());
        release.wait();

        let leader_outcome = leader.join().unwrap();
        // every follower receives the leader's exact Arc allocation
        for follower in followers {
            let follower_outcome = follower.join().unwrap();
            assert!(Arc::ptr_eq(&leader_outcome, &follower_outcome));
            assert_eq!(*follower_outcome, Ok(42));
        }
        assert_eq!(lifecycle_calls.load(Ordering::SeqCst), 1);
    }

    /// Share one error, then let a later generation complete independently.
    #[test]
    fn shared_error_releases_scope_without_late_generation_overwrite() {
        let join = Arc::new(OpenaiCameraScheduledJoin::<u32, &'static str>::new());
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let lifecycle_calls = Arc::new(AtomicUsize::new(0));

        let leader = {
            let join = Arc::clone(&join);
            let entered = Arc::clone(&entered);
            let release = Arc::clone(&release);
            let lifecycle_calls = Arc::clone(&lifecycle_calls);
            thread::spawn(move || {
                join.run_shared(|| {
                    lifecycle_calls.fetch_add(1, Ordering::SeqCst);
                    entered.wait();
                    release.wait();
                    Err("first failed")
                })
                .unwrap()
            })
        };
        entered.wait();
        let follower = {
            let join = Arc::clone(&join);
            let lifecycle_calls = Arc::clone(&lifecycle_calls);
            thread::spawn(move || {
                join.run_shared(|| {
                    lifecycle_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(999)
                })
                .unwrap()
            })
        };
        wait_for_followers(&join, 1);
        release.wait();
        let first_leader = leader.join().unwrap();
        let first_follower = follower.join().unwrap();
        assert!(Arc::ptr_eq(&first_leader, &first_follower));
        assert_eq!(*first_leader, Err("first failed"));

        let second = join
            .run_shared(|| {
                lifecycle_calls.fetch_add(1, Ordering::SeqCst);
                Ok(7)
            })
            .unwrap();
        assert_eq!(*first_follower, Err("first failed"));
        assert_eq!(*second, Ok(7));
        assert!(!Arc::ptr_eq(&first_follower, &second));
        assert_eq!(lifecycle_calls.load(Ordering::SeqCst), 2);
    }

    /// Wake an admitted follower on leader unwind and admit one later generation.
    #[test]
    fn leader_panic_publishes_terminal_and_clears_generation() {
        let join = Arc::new(OpenaiCameraScheduledJoin::<u32, &'static str>::new());
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let lifecycle_calls = Arc::new(AtomicUsize::new(0));

        let leader = {
            let join = Arc::clone(&join);
            let entered = Arc::clone(&entered);
            let release = Arc::clone(&release);
            let lifecycle_calls = Arc::clone(&lifecycle_calls);
            thread::spawn(move || {
                join.run_shared(|| {
                    lifecycle_calls.fetch_add(1, Ordering::SeqCst);
                    entered.wait();
                    release.wait();
                    panic!("inert paid attempt panicked")
                })
            })
        };
        entered.wait();
        let (finished_tx, finished_rx) = mpsc::sync_channel(1);
        let follower = {
            let join = Arc::clone(&join);
            let lifecycle_calls = Arc::clone(&lifecycle_calls);
            thread::spawn(move || {
                let result = join.run_shared(|| {
                    lifecycle_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(999)
                });
                finished_tx.send(result).unwrap();
            })
        };
        wait_for_followers(&join, 1);
        release.wait();
        assert!(leader.join().is_err());
        assert_eq!(
            finished_rx
                .recv_timeout(Duration::from_secs(1))
                .expect("admitted follower must be awakened"),
            Err(OpenaiCameraScheduledJoinError::LeaderPanicked)
        );
        follower.join().unwrap();

        let next = join
            .run_shared(|| {
                lifecycle_calls.fetch_add(1, Ordering::SeqCst);
                Ok(7)
            })
            .unwrap();
        assert_eq!(*next, Ok(7));
        assert_eq!(lifecycle_calls.load(Ordering::SeqCst), 2);
    }
}
