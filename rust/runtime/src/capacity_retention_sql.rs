//! Delete only expired capacity observations in bounded committed PostgreSQL batches.

use super::postgres::{Pool, ReadinessDatabase};
use ferry_application::jobs::capacity_observation_retention::{
    CapacityObservationRetentionResult, CapacityObservationRetentionStore, RetentionBatch,
    RetentionLimits, purge_capacity_observations,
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

const SQL: &str = concat!(
    "WITH expired AS (SELECT \"id\" FROM \"CapacityObservations\" ",
    "WHERE \"receivedAt\" < $1 ORDER BY \"receivedAt\" ASC LIMIT $2 FOR UPDATE SKIP LOCKED) ",
    "DELETE FROM \"CapacityObservations\" AS target USING expired WHERE target.\"id\"=expired.\"id\"",
);
const BATCH_DEADLINE: Duration = Duration::from_secs(5);

/// Own a separate physical session budget for the retention operation.
#[derive(Clone)]
pub(super) struct Database(Arc<Pool>);

impl Database {
    /// Bind the same PostgreSQL connection policy as web readiness.
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self(Arc::new(database.pool(1)))
    }

    /// Bind the source retention kernel to the admitted and monitored owner fence.
    pub(super) async fn run(
        &self,
        as_of_seconds: i64,
        fence: Arc<AtomicBool>,
    ) -> io::Result<CapacityObservationRetentionResult> {
        let pool = Arc::clone(&self.0);
        let runtime = Handle::current();
        tokio::task::spawn_blocking(move || {
            purge_capacity_observations(
                &mut Store {
                    pool,
                    runtime,
                    fence,
                },
                as_of_seconds,
                RetentionLimits::current(),
            )
            .map_err(|_| io::Error::other("capacity retention did not settle"))
        })
        .await
        .map_err(|_| io::Error::other("capacity retention worker failed"))?
    }

    /// Close this pool only after all admitted work has settled.
    pub(super) async fn close(&self) {
        self.0.close().await;
    }
}

struct Store {
    pool: Arc<Pool>,
    runtime: Handle,
    fence: Arc<AtomicBool>,
}

impl CapacityObservationRetentionStore for Store {
    type Error = ();

    /// Lock and delete exactly the selected expired rows under one bounded transaction.
    fn delete_expired_batch(&mut self, batch: RetentionBatch) -> Result<u32, ()> {
        self.runtime.block_on(async {
            // no pool checkout for a revoked operation
            if !self.fence.load(Ordering::Acquire) {
                return Err(());
            }
            let deadline = Instant::now() + BATCH_DEADLINE;
            let lease = timeout_at(deadline, self.pool.checkout())
                .await
                .ok()
                .flatten()
                .ok_or(())?;
            let client = lease.client();
            lease
                .bounded(deadline, client.batch_execute("BEGIN"))
                .await
                .map_err(|_| ())?;
            // no new mutation may start after owner loss
            if !self.fence.load(Ordering::Acquire) {
                let _ = lease
                    .bounded(deadline, client.batch_execute("ROLLBACK"))
                    .await;
                return Err(());
            }
            let affected = lease
                .bounded(
                    deadline,
                    client.execute(SQL, &[&batch.cutoff_seconds, &i64::from(batch.limit)]),
                )
                .await
                .map_err(|_| ())?;
            let count = u32::try_from(affected).map_err(|_| ())?;
            // rollback any result observed only after the operation's fence closed
            if count > batch.limit || !self.fence.load(Ordering::Acquire) {
                let _ = lease
                    .bounded(deadline, client.batch_execute("ROLLBACK"))
                    .await;
                return Err(());
            }
            lease
                .bounded(deadline, client.batch_execute("COMMIT"))
                .await
                .map_err(|_| ())?;
            self.pool.release(lease);
            Ok(count)
        })
    }
}
