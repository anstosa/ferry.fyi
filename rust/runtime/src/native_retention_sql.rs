//! Execute automatic leaderboard retention under the existing global policy lock order.

use super::*;
use ferry_application::{
    jobs::automatic_leaderboard_cleanup::{
        AutomaticLeaderboardCleanupEffects, AutomaticLeaderboardCleanupResult,
        run_automatic_leaderboard_cleanup,
    },
    persistence::automatic_enrollment_cleanup::{
        AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS, AutomaticEnrollmentCleanupDatabase,
        EnrollmentCleanupCandidate, EnrollmentCleanupDiscovery, EnrollmentCleanupReceiptOrder,
        LockedEnrollmentCleanupRow, cleanup_automatic_enrollments,
    },
};
use std::sync::atomic::{AtomicBool, Ordering};

const FIND: &str = r#"SELECT "enrollmentId","subject" FROM "LeaderboardAutomaticEnrollments" WHERE "revokedAt" <= $1 OR ("revokedAt" IS NULL AND "tokenExpiresAt" <= $1) ORDER BY "subject" ASC, "enrollmentId" ASC"#;
const LOCK: &str = r#"SELECT "enrollmentId","revokedAt","tokenExpiresAt" FROM "LeaderboardAutomaticEnrollments" WHERE "subject"=$1 AND "enrollmentId"=$2 ORDER BY "enrollmentId" ASC FOR UPDATE"#;
const RECEIPTS: &str = r#"SELECT "id" FROM "LeaderboardAutomaticCandidateReceipts" WHERE "enrollmentId"=$1 ORDER BY "id" ASC FOR UPDATE"#;
const DELETE_ENROLLMENT: &str =
    r#"DELETE FROM "LeaderboardAutomaticEnrollments" WHERE "enrollmentId"=$1"#;
const PRUNE_RECEIPTS: &str =
    r#"DELETE FROM "LeaderboardAutomaticCandidateReceipts" WHERE "expiresAt" <= CURRENT_TIMESTAMP"#;
const CONFIG_LOCK: &str = r#"LOCK TABLE "LeaderboardAutomaticTerminalConfigs" IN EXCLUSIVE MODE"#;
const CONFIG_CURRENT: &str = r#"SELECT "configGeneration" FROM "LeaderboardAutomaticTerminalConfigs" ORDER BY "configGeneration" DESC LIMIT 1"#;
const PRUNE_CONFIG: &str = r#"DELETE FROM "LeaderboardAutomaticTerminalConfigs" WHERE "configGeneration" < $1 AND "retainUntil" <= $2"#;

/// Own one bounded retention pool independent of native HTTP credentials
#[derive(Clone)]
pub(crate) struct CleanupDatabase(Arc<Pool>);

impl CleanupDatabase {
    /// share only the configured PostgreSQL connection policy
    pub(crate) fn new(database: &ReadinessDatabase) -> Self {
        Self(Arc::new(database.pool(1)))
    }

    /// run the sequential isolated cleanup steps on an independently owned blocking task
    pub(crate) async fn run(
        &self,
        fence: Arc<AtomicBool>,
    ) -> io::Result<AutomaticLeaderboardCleanupResult> {
        let pool = Arc::clone(&self.0);
        let runtime = Handle::current();
        tokio::task::spawn_blocking(move || {
            let mut effects = Cleanup {
                transaction: Transaction::new(pool, runtime),
                fence,
            };
            run_automatic_leaderboard_cleanup(&mut effects)
        })
        .await
        .map_err(|_| io::Error::other("native retention worker failed"))
    }

    /// retire the standalone pool after the scheduler has settled its effects
    pub(crate) async fn close(&self) {
        self.0.close().await;
    }
}

struct Cleanup {
    transaction: Transaction<()>,
    fence: Arc<AtomicBool>,
}

impl Cleanup {
    /// fence each next owned callback or mutation
    fn check_fence(&self) -> Result<(), PgError> {
        self.fence
            .load(Ordering::Acquire)
            .then_some(())
            .ok_or(PgError::Unavailable)
    }

    /// run one SQL unit across a checked commit or an explicit rollback
    fn transaction(
        &mut self,
        unit: impl FnOnce(&mut Self) -> Result<u64, PgError>,
    ) -> Result<u64, PgError> {
        self.begin_policy_transaction()?;
        match unit(self).and_then(|value| {
            self.check_fence()?;
            Ok(value)
        }) {
            Ok(value) => self.commit().map(|()| value),
            Err(error) => {
                let _ = self.rollback();
                Err(error)
            }
        }
    }
}

impl AutomaticLeaderboardCleanupEffects for Cleanup {
    type Error = PgError;

    /// prune elapsed receipts using the single transaction-stable database clock
    fn cleanup_receipts(&mut self) -> Result<u64, PgError> {
        self.transaction(|work| work.transaction.execute(PRUNE_RECEIPTS, &[]))
    }

    /// preserve discovery order and the exact dependency cutoff of each settled enrollment
    fn cleanup_enrollments(&mut self) -> Result<u64, PgError> {
        cleanup_automatic_enrollments(
            self,
            current_time()?,
            AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
        )
        .map_err(|_| PgError::Unavailable)
    }

    /// preserve the latest generation and every generation in its retention window
    fn cleanup_configs(&mut self) -> Result<u64, PgError> {
        let now = timestamp(current_time()?)?;
        self.transaction(|work| {
            work.transaction.execute(CONFIG_LOCK, &[])?;
            let current = work.transaction.query(CONFIG_CURRENT, &[])?;
            let Some(row) = current.first() else {
                return Ok(0);
            };
            let generation = get::<i64>(row, 0)?;
            // do not silently round a generation that the source couldn't parse
            if !(1..=9_007_199_254_740_991).contains(&generation) {
                return Err(PgError::Projection);
            }
            work.check_fence()?;
            work.transaction.execute(PRUNE_CONFIG, &[&generation, &now])
        })
    }
}

impl AutomaticEnrollmentCleanupDatabase for Cleanup {
    type Error = PgError;

    /// stream one closed ordered candidate query under an initial bounded lease
    fn discover_candidates(
        &mut self,
        discovery: EnrollmentCleanupDiscovery,
    ) -> Result<Vec<EnrollmentCleanupCandidate>, PgError> {
        self.check_fence()?;
        let cutoff = timestamp(discovery.cutoff)?;
        let rows = self.transaction.runtime.block_on(async {
            let deadline = Instant::now() + OPERATION_LIMIT;
            let pool = &self.transaction.pool;
            let lease = timeout_at(deadline, pool.checkout())
                .await
                .ok()
                .flatten()
                .ok_or(PgError::Unavailable)?;
            let rows = lease
                .bounded(deadline, lease.client().query(FIND, &[&cutoff]))
                .await
                .map_err(|_| PgError::Unavailable)?;
            pool.release(lease);
            Ok(rows)
        })?;
        rows.iter()
            .map(|row| {
                Ok(EnrollmentCleanupCandidate {
                    enrollment_id: get::<Uuid>(row, 0)?.text(),
                    subject: get(row, 1)?,
                })
            })
            .collect()
    }

    /// take no transaction lease after scheduler loss
    fn begin_policy_transaction(&mut self) -> Result<(), PgError> {
        self.check_fence()?;
        self.transaction.begin()
    }

    /// lock the parent flag before child or subject state
    fn lock_parent_flag(&mut self) -> Result<(), PgError> {
        self.transaction.flag(PARENT).map(|_| ())
    }

    /// lock the automatic policy after its parent
    fn lock_automatic_flag(&mut self) -> Result<(), PgError> {
        self.transaction.automatic().map(|_| ())
    }

    /// preserve the existing global policy read sequence
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, PgError> {
        self.transaction.allowed(PARENT, subject)
    }

    /// preserve the child allowlist read under both feature locks
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, PgError> {
        self.transaction.allowed(AUTOMATIC, subject)
    }

    /// lock the existing exact profile without creating one
    fn lock_profile(&mut self, subject: &str) -> Result<bool, PgError> {
        self.transaction
            .profile(subject)
            .map(|value| value.is_some())
    }

    /// inspect the candidate identity only after policy custody
    fn lock_enrollments(
        &mut self,
        subject: &str,
        enrollment: &str,
        _: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedEnrollmentCleanupRow>, PgError> {
        self.transaction
            .query(LOCK, &[&subject, &Uuid::parse(enrollment)?])?
            .iter()
            .map(|row| {
                Ok(LockedEnrollmentCleanupRow {
                    enrollment_id: get::<Uuid>(row, 0)?.text(),
                    revoked_at: optional_time(get(row, 1)?)?,
                    token_expires_at: time(get(row, 2)?)?,
                })
            })
            .collect()
    }

    /// lock dependent receipts after the enrollment row, in ascending order
    fn lock_receipts(
        &mut self,
        enrollments: &[String],
        _: EnrollmentCleanupReceiptOrder,
    ) -> Result<u64, PgError> {
        match enrollments {
            [] => Ok(0),
            [enrollment] => self
                .transaction
                .query(RECEIPTS, &[&Uuid::parse(enrollment)?])
                .map(|rows| rows.len() as u64),
            _ => Err(PgError::Projection),
        }
    }

    /// delete exactly the already-locked and rechecked enrollment
    fn delete_locked_enrollment(&mut self, enrollment: &str) -> Result<(), PgError> {
        self.check_fence()?;
        let rows = self
            .transaction
            .execute(DELETE_ENROLLMENT, &[&Uuid::parse(enrollment)?])?;
        (rows == 1).then_some(()).ok_or(PgError::Projection)
    }

    /// roll back if ownership was lost before final commit
    fn commit(&mut self) -> Result<(), PgError> {
        // no stale transaction can finish in the known lost state
        if let Err(error) = self.check_fence() {
            let _ = self.transaction.rollback();
            return Err(error);
        }
        self.transaction.commit()
    }

    /// settle the original attempt before retry
    fn rollback(&mut self) -> Result<(), PgError> {
        self.transaction.rollback()
    }

    /// retry only transaction errors proving the attempted effects rolled back
    fn is_retryable_transaction_error(error: &PgError) -> bool {
        matches!(error, PgError::Rollback)
    }
}
