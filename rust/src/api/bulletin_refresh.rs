//! Public bulletin freshness and request-driven refresh with one detached flight.

use std::future::Future;

// both request-triggered routes share the same flight implementation
use super::request_refresh_flight::{
    FlightAdmission, RefreshFailure, RefreshSlot, RefreshTask, RefreshWait,
};

const FRESHNESS_WINDOW_SECONDS: f64 = 60.0;
pub const BULLETIN_FRESHNESS_FIELD: &str = "sourceUpdatedAt";
pub const BULLETIN_REFRESH_ERROR: &str = "Unable to refresh bulletins";

/// Nonblocking process-local marker and clock reads; neither may re-enter the gate.
pub trait BulletinFreshness {
    /// Read the asynchronous publisher's most recent fully published marker.
    fn bulletin_source_updated_at(&self) -> Option<f64>;

    /// Read UTC epoch milliseconds without rounding the seconds projection.
    fn now_ms(&self) -> i64;
}

/// Narrow job adapter shared with the existing terminal publication owner.
pub trait BulletinRefreshEffects: Sync {
    type Error;

    /// Complete the forced terminal refresh, including publication before success.
    fn refresh_terminals(
        &self,
        force_bulletins: bool,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Actor-local job adapter for the actual process-local WSF model owners.
pub trait LocalBulletinRefreshEffects {
    type Error;

    /// Complete the forced refresh on its owning runtime lane without requiring Send.
    fn refresh_terminals(
        &mut self,
        force_bulletins: bool,
    ) -> impl Future<Output = Result<(), Self::Error>>;
}

/// Input admitted only at the registered freshness GET or implicit HEAD.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BulletinReadMethod {
    Get,
    Head,
}

/// Domain output for the existing WSF envelope and no-store API policy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BulletinFreshnessReply {
    pub source_updated_at: Option<f64>,
    pub suppress_body: bool,
}

/// Preserve the read without consulting the clock or admitting new work.
pub fn read_bulletin_freshness(
    method: BulletinReadMethod,
    source: &impl BulletinFreshness,
) -> BulletinFreshnessReply {
    BulletinFreshnessReply {
        source_updated_at: source
            .bulletin_source_updated_at()
            .filter(|value| value.is_finite()),
        suppress_body: method == BulletinReadMethod::Head,
    }
}

/// Supervisor failure is not evidence of a rejected WSF refresh.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BulletinRefreshFailure {
    Rejected,
    WorkerStopped,
}

impl BulletinRefreshFailure {
    /// Preserve only the existing wire failure for a rejected service call.
    pub const fn route_error(self) -> Option<(u16, &'static str)> {
        match self {
            Self::Rejected => Some((502, BULLETIN_REFRESH_ERROR)),
            Self::WorkerStopped => None,
        }
    }
}

/// One owned bulletin refresh slot per public API runtime.
#[derive(Default)]
pub struct BulletinRefreshGate(RefreshSlot);

/// The runtime starts each task independently of the HTTP request lifetime.
pub enum BulletinRefreshAdmission {
    Fresh(BulletinFreshnessReply),
    Join(BulletinRefreshWait),
    Start {
        task: BulletinRefreshTask,
        wait: BulletinRefreshWait,
    },
}

impl BulletinRefreshGate {
    /// Re-read fresh data or join/claim one request-triggered forced refresh.
    pub fn admit(&self, source: &impl BulletinFreshness) -> BulletinRefreshAdmission {
        let admission = self.0.admit(|| {
            let now = source.now_ms() as f64 / 1_000.0;
            let published = source.bulletin_source_updated_at();
            // preserve the inclusive sixty-second edge and unordered timestamps
            let stale =
                published.is_none_or(|timestamp| now - timestamp > FRESHNESS_WINDOW_SECONDS);
            (!stale).then(|| read_bulletin_freshness(BulletinReadMethod::Get, source))
        });
        match admission {
            Err(fresh) => BulletinRefreshAdmission::Fresh(fresh),
            Ok(FlightAdmission::Join(wait)) => {
                BulletinRefreshAdmission::Join(BulletinRefreshWait(wait))
            }
            Ok(FlightAdmission::Start { task, wait }) => BulletinRefreshAdmission::Start {
                task: BulletinRefreshTask(task),
                wait: BulletinRefreshWait(wait),
            },
        }
    }
}

/// Unique authority to run and settle one forced bulletin refresh.
#[must_use = "start the detached work or hold it through the task guard"]
pub struct BulletinRefreshTask(RefreshTask);

impl BulletinRefreshTask {
    /// Run the canonical forced terminal refresh on the detached supervisor.
    pub async fn run(self, effects: &impl BulletinRefreshEffects) {
        self.0.complete(effects.refresh_terminals(true).await);
    }

    /// Run the same detached task authority on the process-local model owner.
    pub async fn run_local(self, effects: &mut impl LocalBulletinRefreshEffects) {
        self.0.complete(effects.refresh_terminals(true).await);
    }

    /// Settle one intentionally driven test worker.
    #[cfg(test)]
    fn complete<E>(self, upstream: Result<(), E>) {
        self.0.complete(upstream);
    }
}

/// Request lifetime handle that never owns the refresh effect.
#[must_use = "await the request outcome or drop the waiter on disconnect"]
pub struct BulletinRefreshWait(RefreshWait);

impl BulletinRefreshWait {
    /// Read current freshness independently for each successful waiter.
    pub async fn response(
        self,
        source: &impl BulletinFreshness,
    ) -> Result<BulletinFreshnessReply, BulletinRefreshFailure> {
        self.await?;
        Ok(read_bulletin_freshness(BulletinReadMethod::Get, source))
    }
}

impl Future for BulletinRefreshWait {
    type Output = Result<(), BulletinRefreshFailure>;

    /// Preserve the route-specific failure mapping without owning the shared task.
    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        std::pin::Pin::new(&mut self.get_mut().0)
            .poll(cx)
            .map(|result| {
                result.map_err(|cause| match cause {
                    RefreshFailure::Rejected => BulletinRefreshFailure::Rejected,
                    RefreshFailure::WorkerStopped => BulletinRefreshFailure::WorkerStopped,
                })
            })
    }
}

#[cfg(test)]
#[path = "bulletin_refresh_tests.rs"]
mod tests;
