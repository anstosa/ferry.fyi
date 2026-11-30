//! Own one detached live-schedule refresh for each exact public request key.

use std::{collections::HashMap, sync::Arc};

use super::forecast_public_wait::{PublicForecastNotifier, PublicForecastSignal};

struct PublicLiveScheduleEntry {
    identity: Arc<()>,
    signal: PublicForecastSignal,
    notifier: PublicForecastNotifier,
}

/// Keep live-schedule refreshes keyed independently of HTTP request lifetimes.
#[derive(Default)]
pub struct PublicLiveScheduleRefreshes {
    active: HashMap<String, PublicLiveScheduleEntry>,
}

/// Start one detached refresh or join the signal for the matching exact key.
#[must_use = "a started live-schedule refresh must be handed to its worker"]
pub enum PublicLiveScheduleClaim {
    Joined(PublicForecastSignal),
    Start {
        signal: PublicForecastSignal,
        work: PublicLiveScheduleWork,
    },
}

/// Own the opaque generation needed to release one matching registry entry.
#[must_use = "dropping this token leaves the unknown live-schedule refresh active"]
pub struct PublicLiveScheduleWork {
    key: String,
    identity: Arc<()>,
}

/// Hold terminal notification after the registry entry has already been removed.
#[must_use = "notify joined requests after releasing the registry borrow"]
pub struct PublicLiveScheduleFinished {
    notifier: PublicForecastNotifier,
}

impl PublicLiveScheduleFinished {
    /// Wake all request observers only after service-owned registry access ended.
    pub fn notify(self) {
        self.notifier.mark_finished();
    }
}

impl PublicLiveScheduleWork {
    /// Name the exact source refresh key for worker routing and diagnostics.
    pub fn key(&self) -> &str {
        &self.key
    }
}

/// Distinguish a missing entry from a stale or foreign generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicLiveScheduleFinishError {
    NoActiveKey,
    WrongGeneration,
}

/// Preserve a rejected worker token so its actual registry may still settle it.
#[must_use = "the rejected worker may still own an active refresh elsewhere"]
pub struct RejectedPublicLiveScheduleWork {
    pub reason: PublicLiveScheduleFinishError,
    pub work: PublicLiveScheduleWork,
}

impl PublicLiveScheduleRefreshes {
    /// Report only whether an exact key still has detached worker ownership.
    pub fn is_active(&self, refresh_key: &str) -> bool {
        self.active.contains_key(refresh_key)
    }

    /// Verify that one opaque token owns the exact currently active generation.
    pub fn owns(&self, work: &PublicLiveScheduleWork) -> bool {
        self.active
            .get(&work.key)
            .is_some_and(|entry| Arc::ptr_eq(&entry.identity, &work.identity))
    }

    /// Join an active key or reserve one new opaque worker generation.
    pub fn claim(&mut self, refresh_key: String) -> PublicLiveScheduleClaim {
        // callers for an in-flight key observe its settlement without new work
        if let Some(entry) = self.active.get(&refresh_key) {
            return PublicLiveScheduleClaim::Joined(entry.signal.clone());
        }
        let identity = Arc::new(());
        let (signal, notifier) = PublicForecastSignal::channel();
        self.active.insert(
            refresh_key.clone(),
            PublicLiveScheduleEntry {
                identity: Arc::clone(&identity),
                signal: signal.clone(),
                notifier,
            },
        );
        PublicLiveScheduleClaim::Start {
            signal,
            work: PublicLiveScheduleWork {
                key: refresh_key,
                identity,
            },
        }
    }

    /// Release only the matching generation without waking under a registry borrow.
    pub fn retire(
        &mut self,
        work: PublicLiveScheduleWork,
    ) -> Result<PublicLiveScheduleFinished, RejectedPublicLiveScheduleWork> {
        // no missing key can validate or consume the incoming worker generation
        let Some(entry) = self.active.get(&work.key) else {
            return Err(RejectedPublicLiveScheduleWork {
                reason: PublicLiveScheduleFinishError::NoActiveKey,
                work,
            });
        };
        // a stale or foreign worker cannot remove the current same-key generation
        if !Arc::ptr_eq(&entry.identity, &work.identity) {
            return Err(RejectedPublicLiveScheduleWork {
                reason: PublicLiveScheduleFinishError::WrongGeneration,
                work,
            });
        }
        let finished = self
            .active
            .remove(&work.key)
            .expect("validated live-schedule entry remains until release");
        Ok(PublicLiveScheduleFinished {
            notifier: finished.notifier,
        })
    }

    /// Retire and notify when the caller holds no enclosing registry borrow.
    pub fn finish(
        &mut self,
        work: PublicLiveScheduleWork,
    ) -> Result<(), RejectedPublicLiveScheduleWork> {
        // this wrapper is only for callers that hold no outer registry borrow
        let finished = self.retire(work)?;
        finished.notify();
        Ok(())
    }
}

#[cfg(test)]
#[path = "public_schedule_live_refresh_tests.rs"]
mod tests;
