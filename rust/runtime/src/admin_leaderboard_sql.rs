//! Bind owner leaderboard moderation to bounded physical PostgreSQL effects.

use super::postgres::{Lease, Pool, ReadinessDatabase};
use ferry_application::api::{
    admin_leaderboard_moderation::{
        AdminLeaderboardDeleteResult, AdminLeaderboardEntityKind, AdminLeaderboardHiddenResult,
        AdminLeaderboardMetrics, AdminLeaderboardModerationEffects, AdminLeaderboardResetResult,
        AdminLeaderboardSubjectRequest, AdminLeaderboardSubjectState,
    },
    admin_leaderboard_moderation_service::{
        AdminLeaderboardCheckinCountQuery, AdminLeaderboardCheckinDestroy,
        AdminLeaderboardCheckinsQuery, AdminLeaderboardModerationServiceEffects,
        AdminLeaderboardPresenceDestroy, AdminLeaderboardPresencesQuery,
        AdminLeaderboardProfileByPkQuery, AdminLeaderboardProfileCountQuery,
        AdminLeaderboardProfileFindOrCreate, AdminLeaderboardProfileUpdate,
        AdminLeaderboardStoredCheckin, AdminLeaderboardStoredPresence,
        AdminLeaderboardStoredProfile, delete_leaderboard_checkin, get_leaderboard_metrics,
        get_leaderboard_subject_state, reset_leaderboard_profile, set_leaderboard_profile_hidden,
    },
    admin_operations_route::{AdminOperationName, AdminOperationRunResult},
};
use std::{future::Future, time::Duration};
use tokio::time::Instant;

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);

/// one closed moderation persistence failure
#[derive(Clone, Copy, Debug)]
pub(super) struct DatabaseError;

/// retained physical moderation capacity
pub(super) struct AdminLeaderboardDatabase {
    pool: Pool,
}

impl AdminLeaderboardDatabase {
    /// construct independent moderation connections
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self {
            pool: database.pool(6),
        }
    }

    /// close every retained moderation session
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }
}

struct Service<'database> {
    database: &'database AdminLeaderboardDatabase,
}

impl AdminLeaderboardModerationServiceEffects for Service<'_> {
    type Error = DatabaseError;
    type Transaction = Lease;

    /// read one exact subject profile
    fn find_profile_by_pk<'effect>(
        &'effect self,
        query: AdminLeaderboardProfileByPkQuery<'effect>,
    ) -> impl Future<Output = Result<Option<AdminLeaderboardStoredProfile>, Self::Error>> + Send + 'effect
    {
        Box::pin(async move {
            let deadline = Instant::now() + OPERATION_LIMIT;
            let lease = self.database.pool.checkout().await.ok_or(DatabaseError)?;
            let row = lease
                .bounded(
                    deadline,
                    lease.client().query_opt(
                        r#"SELECT "displayName","notificationsEnabled","optedOut","subject","useFullName","verboseNotificationsEnabled" FROM "LeaderboardProfiles" WHERE "subject"=$1"#,
                        &[&query.subject],
                    ),
                )
                .await
                .map_err(|_| DatabaseError)?;
            self.database.pool.release(lease);
            Ok(row.map(project_profile))
        })
    }

    /// count one closed check-in selector
    fn count_checkins<'effect>(
        &'effect self,
        query: AdminLeaderboardCheckinCountQuery<'effect>,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send + 'effect {
        Box::pin(async move {
            let deadline = Instant::now() + OPERATION_LIMIT;
            let lease = self.database.pool.checkout().await.ok_or(DatabaseError)?;
            let row = match query {
                AdminLeaderboardCheckinCountQuery::Kind(kind) => {
                    lease
                        .bounded(
                            deadline,
                            lease.client().query_one(
                                r#"SELECT COUNT(*)::bigint FROM "LeaderboardCheckins" WHERE "kind"=$1"#,
                                &[&kind.as_str()],
                            ),
                        )
                        .await
                }
                AdminLeaderboardCheckinCountQuery::Subject(subject) => lease
                    .bounded(
                        deadline,
                        lease.client().query_one(
                            r#"SELECT COUNT(*)::bigint FROM "LeaderboardCheckins" WHERE "subject"=$1"#,
                            &[&subject],
                        ),
                    )
                    .await,
                AdminLeaderboardCheckinCountQuery::DistinctSubject => lease
                    .bounded(
                        deadline,
                        lease.client().query_one(
                            r#"SELECT COUNT(DISTINCT "subject")::bigint FROM "LeaderboardCheckins""#,
                            &[],
                        ),
                    )
                    .await,
                AdminLeaderboardCheckinCountQuery::NonEmptySubject => lease
                    .bounded(
                        deadline,
                        lease.client().query_one(
                            r#"SELECT COUNT(*)::bigint FROM "LeaderboardCheckins" WHERE "subject"<>''"#,
                            &[],
                        ),
                    )
                    .await,
            }
            .map_err(|_| DatabaseError)?;
            self.database.pool.release(lease);
            let count: i64 = row.try_get(0).map_err(|_| DatabaseError)?;
            Ok(count as f64)
        })
    }

    /// read one deterministic subject check-in page
    fn find_checkins<'effect>(
        &'effect self,
        query: AdminLeaderboardCheckinsQuery<'effect>,
    ) -> impl Future<Output = Result<Vec<AdminLeaderboardStoredCheckin>, Self::Error>> + Send + 'effect
    {
        Box::pin(async move {
            let limit = exact_i64(query.limit)?;
            let offset = exact_i64(query.offset)?;
            let deadline = Instant::now() + OPERATION_LIMIT;
            let lease = self.database.pool.checkout().await.ok_or(DatabaseError)?;
            let rows = lease
                .bounded(
                    deadline,
                    lease.client().query(
                        r#"SELECT "id","entityId","kind",to_char("occurredAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),"sailingId" FROM "LeaderboardCheckins" WHERE "subject"=$1 ORDER BY "occurredAt" DESC,"id" DESC LIMIT $2 OFFSET $3"#,
                        &[&query.subject, &limit, &offset],
                    ),
                )
                .await
                .map_err(|_| DatabaseError)?;
            self.database.pool.release(lease);
            rows.into_iter().map(project_checkin).collect()
        })
    }

    /// read one subject's current terminal-presence chronology
    fn find_terminal_presences<'effect>(
        &'effect self,
        query: AdminLeaderboardPresencesQuery<'effect>,
    ) -> impl Future<Output = Result<Vec<AdminLeaderboardStoredPresence>, Self::Error>> + Send + 'effect
    {
        Box::pin(async move {
            let deadline = Instant::now() + OPERATION_LIMIT;
            let lease = self.database.pool.checkout().await.ok_or(DatabaseError)?;
            let rows = lease
                .bounded(
                    deadline,
                    lease.client().query(
                        r#"SELECT "terminalId",to_char("lastCreditedAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),to_char("exitedAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') FROM "LeaderboardTerminalPresences" WHERE "subject"=$1 ORDER BY "terminalId" ASC"#,
                        &[&query.subject],
                    ),
                )
                .await
                .map_err(|_| DatabaseError)?;
            self.database.pool.release(lease);
            Ok(rows
                .into_iter()
                .map(|row| AdminLeaderboardStoredPresence {
                    terminal_id: row.get(0),
                    last_credited_at_iso: row.get(1),
                    exited_at_iso: row.get(2),
                })
                .collect())
        })
    }

    /// count profiles by the exact opted-out flag
    fn count_profiles(
        &self,
        query: AdminLeaderboardProfileCountQuery,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send {
        Box::pin(async move {
            let deadline = Instant::now() + OPERATION_LIMIT;
            let lease = self.database.pool.checkout().await.ok_or(DatabaseError)?;
            let row = lease
                .bounded(
                    deadline,
                    lease.client().query_one(
                        r#"SELECT COUNT(*)::bigint FROM "LeaderboardProfiles" WHERE "optedOut"=$1"#,
                        &[&query.opted_out],
                    ),
                )
                .await
                .map_err(|_| DatabaseError)?;
            self.database.pool.release(lease);
            let count: i64 = row.try_get(0).map_err(|_| DatabaseError)?;
            Ok(count as f64)
        })
    }

    /// begin one rollback-on-drop moderation transaction
    async fn begin_leaderboard_transaction(&mut self) -> Result<Self::Transaction, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.database.pool.checkout().await.ok_or(DatabaseError)?;
        lease
            .bounded(deadline, lease.client().batch_execute("BEGIN"))
            .await
            .map_err(|_| DatabaseError)?;
        Ok(lease)
    }

    /// find or create exact installed profile defaults inside the transaction
    async fn find_or_create_profile<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        query: AdminLeaderboardProfileFindOrCreate<'effect>,
    ) -> Result<AdminLeaderboardStoredProfile, Self::Error> {
        if query.defaults_subject != query.where_subject {
            return Err(DatabaseError);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let existing = transaction
            .bounded(
                deadline,
                transaction.client().query_opt(
                    r#"SELECT "displayName","notificationsEnabled","optedOut","subject","useFullName","verboseNotificationsEnabled" FROM "LeaderboardProfiles" WHERE "subject"=$1"#,
                    &[&query.where_subject],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        // retain the loaded profile without a write
        if let Some(existing) = existing {
            return Ok(project_profile(existing));
        }
        transaction
            .bounded(
                deadline,
                transaction.client().execute(
                    r#"INSERT INTO "LeaderboardProfiles" ("automaticCheckinsEnabled","displayName","notificationsEnabled","optedOut","supporterBadgePreferenceSet","supporterBadgeVisible","subject","useFullName","verboseNotificationsEnabled","createdAt","updatedAt") VALUES (FALSE,'',TRUE,FALSE,FALSE,TRUE,$1,FALSE,FALSE,NOW(),NOW()) ON CONFLICT ("subject") DO NOTHING"#,
                    &[&query.where_subject],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        let row = transaction
            .bounded(
                deadline,
                transaction.client().query_one(
                    r#"SELECT "displayName","notificationsEnabled","optedOut","subject","useFullName","verboseNotificationsEnabled" FROM "LeaderboardProfiles" WHERE "subject"=$1"#,
                    &[&query.where_subject],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        Ok(project_profile(row))
    }

    /// persist only a dirty profile exclusion flag
    async fn update_profile<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        profile: &'effect mut AdminLeaderboardStoredProfile,
        update: AdminLeaderboardProfileUpdate,
    ) -> Result<(), Self::Error> {
        if profile.opted_out == update.opted_out {
            return Ok(());
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        transaction
            .bounded(
                deadline,
                transaction.client().execute(
                    r#"UPDATE "LeaderboardProfiles" SET "optedOut"=$1,"updatedAt"=NOW() WHERE "subject"=$2"#,
                    &[&update.opted_out, &profile.subject],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        profile.opted_out = update.opted_out;
        Ok(())
    }

    /// delete one exact check-in or one subject's full input set
    async fn destroy_checkins<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        selector: AdminLeaderboardCheckinDestroy<'effect>,
    ) -> Result<f64, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let deleted = match selector {
            AdminLeaderboardCheckinDestroy::Id(id) => {
                transaction
                    .bounded(
                        deadline,
                        transaction.client().execute(
                            r#"DELETE FROM "LeaderboardCheckins" WHERE "id"=$1::text::bigint"#,
                            &[&id],
                        ),
                    )
                    .await
            }
            AdminLeaderboardCheckinDestroy::Subject(subject) => {
                transaction
                    .bounded(
                        deadline,
                        transaction.client().execute(
                            r#"DELETE FROM "LeaderboardCheckins" WHERE "subject"=$1"#,
                            &[&subject],
                        ),
                    )
                    .await
            }
        }
        .map_err(|_| DatabaseError)?;
        Ok(deleted as f64)
    }

    /// delete one subject's terminal-presence state
    async fn destroy_terminal_presences<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        selector: AdminLeaderboardPresenceDestroy<'effect>,
    ) -> Result<f64, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let deleted = transaction
            .bounded(
                deadline,
                transaction.client().execute(
                    r#"DELETE FROM "LeaderboardTerminalPresences" WHERE "subject"=$1"#,
                    &[&selector.subject],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        Ok(deleted as f64)
    }

    /// commit and release one complete moderation transaction
    async fn commit_leaderboard_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> Result<(), Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        transaction
            .bounded(deadline, transaction.client().batch_execute("COMMIT"))
            .await
            .map_err(|_| DatabaseError)?;
        self.database.pool.release(transaction);
        Ok(())
    }

    /// roll back and retire only an unsuccessfully settled transaction
    async fn rollback_leaderboard_transaction(&mut self, transaction: Self::Transaction) {
        let deadline = Instant::now() + OPERATION_LIMIT;
        // reuse only a transaction whose rollback was acknowledged
        if transaction
            .bounded(deadline, transaction.client().batch_execute("ROLLBACK"))
            .await
            .is_ok()
        {
            self.database.pool.release(transaction);
        }
    }
}

impl AdminLeaderboardModerationEffects for super::admin_http::Effects<'_> {
    type ServiceError = DatabaseError;

    /// read current aggregate moderation counts
    async fn leaderboard_metrics(&self) -> Result<AdminLeaderboardMetrics, Self::ServiceError> {
        get_leaderboard_metrics(&Service {
            database: self.leaderboards,
        })
        .await
    }

    /// read one bounded subject support state
    async fn leaderboard_subject_state<'effect>(
        &'effect self,
        request: AdminLeaderboardSubjectRequest<'effect>,
    ) -> Result<AdminLeaderboardSubjectState, Self::ServiceError> {
        get_leaderboard_subject_state(
            request,
            &Service {
                database: self.leaderboards,
            },
        )
        .await
    }

    /// delete one exact confirmed check-in
    async fn delete_leaderboard_checkin<'effect>(
        &'effect self,
        id: &'effect str,
    ) -> Result<AdminLeaderboardDeleteResult, Self::ServiceError> {
        delete_leaderboard_checkin(
            id,
            &mut Service {
                database: self.leaderboards,
            },
        )
        .await
    }

    /// set one confirmed subject's public exclusion state
    async fn set_leaderboard_profile_hidden<'effect>(
        &'effect self,
        subject: &'effect str,
        hidden: bool,
    ) -> Result<AdminLeaderboardHiddenResult, Self::ServiceError> {
        set_leaderboard_profile_hidden(
            subject,
            hidden,
            &mut Service {
                database: self.leaderboards,
            },
        )
        .await
    }

    /// delete one confirmed subject's derived scoring inputs
    async fn reset_leaderboard_profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> Result<AdminLeaderboardResetResult, Self::ServiceError> {
        reset_leaderboard_profile(
            subject,
            &mut Service {
                database: self.leaderboards,
            },
        )
        .await
    }

    /// admit only the fixed registered leaderboard rebuild operation
    fn is_admin_operation_name(&self, operation: AdminOperationName) -> bool {
        operation == AdminOperationName::LeaderboardRebuild
    }

    /// retain the shared operation lease as the sole rebuild execution owner
    async fn run_admin_operation(
        &self,
        operation: AdminOperationName,
    ) -> Result<AdminOperationRunResult, Self::ServiceError> {
        let requests = self
            .operation_requests
            .filter(|_| super::live_scheduler::OperationRequests::supports(operation))
            .ok_or(DatabaseError)?;
        let started = requests.run(operation).await.map_err(|_| DatabaseError)?;
        let operation = self
            .operations
            .operation_states()
            .await
            .map_err(|_| DatabaseError)?
            .into_iter()
            .find(|state| state.operation == operation)
            .ok_or(DatabaseError)?;
        Ok(AdminOperationRunResult { operation, started })
    }
}

/// project one stored profile row
fn project_profile(row: tokio_postgres::Row) -> AdminLeaderboardStoredProfile {
    AdminLeaderboardStoredProfile {
        display_name: row.get(0),
        notifications_enabled: row.get(1),
        opted_out: row.get(2),
        subject: row.get(3),
        use_full_name: row.get(4),
        verbose_notifications_enabled: row.get(5),
    }
}

/// project one stored check-in row and reject unknown kinds
fn project_checkin(
    row: tokio_postgres::Row,
) -> Result<AdminLeaderboardStoredCheckin, DatabaseError> {
    let kind = match row.try_get::<_, &str>(2).map_err(|_| DatabaseError)? {
        "terminal" => AdminLeaderboardEntityKind::Terminal,
        "vessel" => AdminLeaderboardEntityKind::Vessel,
        _ => return Err(DatabaseError),
    };
    Ok(AdminLeaderboardStoredCheckin {
        entity_id: row.get(1),
        id: i64::from(row.get::<_, i32>(0)),
        kind,
        occurred_at_iso: row.get(3),
        sailing_id: row.get(4),
    })
}

/// require a finite exact integer admitted by the typed pagination owner
fn exact_i64(value: f64) -> Result<i64, DatabaseError> {
    if !value.is_finite() || value.fract() != 0.0 || value < 0.0 || value > i64::MAX as f64 {
        return Err(DatabaseError);
    }
    Ok(value as i64)
}
