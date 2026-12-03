//! Hold the source timestamp independently of HTTP reads or scheduler admission.

use ferry_application::api::bulletin_refresh::BulletinFreshness;
use std::{
    sync::atomic::{AtomicI64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) struct BulletinPublication(AtomicI64);

impl BulletinPublication {
    /// Start with no successful live bulletin observation.
    pub(super) const fn new() -> Self {
        Self(AtomicI64::new(i64::MIN))
    }

    /// Publish only the after-commit observation timestamp from the active WSF owner.
    pub(super) fn publish_now(&self) {
        let now = self.now_ms();
        // an unavailable wall clock cannot replace the last complete publication
        if now >= 0 {
            self.0.store(now, Ordering::Release);
        }
    }
}

impl BulletinFreshness for BulletinPublication {
    /// Expose the publisher's committed timestamp in the source seconds unit.
    fn bulletin_source_updated_at(&self) -> Option<f64> {
        let millis = self.0.load(Ordering::Acquire);
        (millis != i64::MIN).then_some(millis as f64 / 1_000.0)
    }

    /// Sample the independent wall clock only when requested by the refresh owner.
    fn now_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|time| i64::try_from(time.as_millis()).ok())
            .unwrap_or(-1)
    }
}
