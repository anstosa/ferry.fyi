//! Execute bounded expired ad-exposure cleanup against physical PostgreSQL.

use super::postgres::{Pool, ReadinessDatabase};
use ferry_application::{
    jobs::ad_exposure_cleanup::{
        AdExposureCleanupResult, AdExposureCleanupStore, run_ad_exposure_cleanup,
    },
    persistence::ad_exposure_cleanup_sql::DELETE_EXPIRED_AD_EXPOSURES,
};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    runtime::Handle,
    time::{Instant, timeout_at},
};

const STATEMENT_DEADLINE: Duration = Duration::from_secs(5);

/// one independently bounded cleanup connection owner
#[derive(Clone)]
pub(super) struct Database(Arc<Pool>);

impl Database {
    /// bind cleanup to the same vetted PostgreSQL transport as readiness
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self(Arc::new(database.pool(1)))
    }

    /// execute the typed twenty-batch limit under one revocable owner fence
    pub(super) async fn run(&self, fence: Arc<AtomicBool>) -> io::Result<AdExposureCleanupResult> {
        let pool = Arc::clone(&self.0);
        let runtime = Handle::current();
        tokio::task::spawn_blocking(move || {
            run_ad_exposure_cleanup(&mut Store {
                pool,
                runtime,
                fence,
            })
            .map_err(|_| io::Error::other("ad exposure cleanup did not settle"))
        })
        .await
        .map_err(|_| io::Error::other("ad exposure cleanup worker failed"))?
    }

    /// close the cleanup pool only after admitted work has drained
    pub(super) async fn close(&self) {
        self.0.close().await;
    }
}

struct Store {
    pool: Arc<Pool>,
    runtime: Handle,
    fence: Arc<AtomicBool>,
}

impl AdExposureCleanupStore for Store {
    type Error = ();

    /// submit one canonical autocommit deletion and retain ambiguous fence loss
    fn delete_expired_batch(&mut self, limit: u32) -> Result<u32, Self::Error> {
        self.runtime.block_on(async {
            // a revoked callback cannot acquire a physical session
            if !self.fence.load(Ordering::Acquire) {
                return Err(());
            }
            let deadline = Instant::now() + STATEMENT_DEADLINE;
            let lease = timeout_at(deadline, self.pool.checkout())
                .await
                .ok()
                .flatten()
                .ok_or(())?;
            // revalidate immediately before the autocommit statement starts
            if !self.fence.load(Ordering::Acquire) {
                return Err(());
            }
            let rows = lease
                .bounded(
                    deadline,
                    lease
                        .client()
                        .query(DELETE_EXPIRED_AD_EXPOSURES.sql, &[&i64::from(limit)]),
                )
                .await
                .map_err(|_| ())?;
            let deleted = u32::try_from(rows.len()).map_err(|_| ())?;
            // only canonical row counts may return this session to the pool
            if deleted > limit {
                return Err(());
            }
            self.pool.release(lease);
            // loss after commit remains unknown and stops every successor batch
            if !self.fence.load(Ordering::Acquire) {
                return Err(());
            }
            Ok(deleted)
        })
    }
}
