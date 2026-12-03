//! Prepared SQL and detached effect custody for owner leaderboard moderation.

use std::future::Future;

use crate::api::{
    admin_leaderboard_moderation::AdminLeaderboardEntityKind,
    admin_leaderboard_moderation_service::{
        AdminLeaderboardCheckinCountQuery, AdminLeaderboardCheckinDestroy,
        AdminLeaderboardCheckinsQuery, AdminLeaderboardModerationServiceEffects,
        AdminLeaderboardPresenceDestroy, AdminLeaderboardPresencesQuery,
        AdminLeaderboardProfileByPkQuery, AdminLeaderboardProfileCountQuery,
        AdminLeaderboardProfileFindOrCreate, AdminLeaderboardProfileUpdate,
        AdminLeaderboardStoredCheckin, AdminLeaderboardStoredPresence,
        AdminLeaderboardStoredProfile,
    },
};

/// Read only the owner-visible profile fields used by the moderation response.
pub const ADMIN_LEADERBOARD_PROFILE_BY_PK_SQL: &str = r#"SELECT "displayName", "notificationsEnabled", "optedOut", "subject", "useFullName", "verboseNotificationsEnabled" FROM "LeaderboardProfiles" WHERE "subject" = $1;"#;

/// Count all retained check-ins for one exact subject.
pub const ADMIN_LEADERBOARD_CHECKIN_COUNT_SUBJECT_SQL: &str =
    r#"SELECT COUNT(*) AS "count" FROM "LeaderboardCheckins" WHERE "subject" = $1;"#;

/// Read one deterministic owner check-in page.
pub const ADMIN_LEADERBOARD_CHECKINS_SQL: &str = r#"SELECT "id", "entityId", "kind", "occurredAt", "sailingId" FROM "LeaderboardCheckins" WHERE "subject" = $1 ORDER BY "occurredAt" DESC, "id" DESC LIMIT $2 OFFSET $3;"#;

/// Read current terminal-presence chronology in terminal order.
pub const ADMIN_LEADERBOARD_PRESENCES_SQL: &str = r#"SELECT "terminalId", "lastCreditedAt", "exitedAt" FROM "LeaderboardTerminalPresences" WHERE "subject" = $1 ORDER BY "terminalId" ASC;"#;

/// Count retained check-ins for one closed entity kind.
pub const ADMIN_LEADERBOARD_CHECKIN_COUNT_KIND_SQL: &str =
    r#"SELECT COUNT(*) AS "count" FROM "LeaderboardCheckins" WHERE "kind" = $1;"#;

/// Count distinct non-null participants exactly like Sequelize distinct count.
pub const ADMIN_LEADERBOARD_PARTICIPANT_COUNT_SQL: &str =
    r#"SELECT COUNT(DISTINCT("subject")) AS "count" FROM "LeaderboardCheckins";"#;

/// Count profiles currently excluded from public leaderboards.
pub const ADMIN_LEADERBOARD_OPTED_OUT_COUNT_SQL: &str =
    r#"SELECT COUNT(*) AS "count" FROM "LeaderboardProfiles" WHERE "optedOut" = $1;"#;

/// Verify the canonical aggregate by counting only nonempty subjects.
pub const ADMIN_LEADERBOARD_NONEMPTY_COUNT_SQL: &str =
    r#"SELECT COUNT(*) AS "count" FROM "LeaderboardCheckins" WHERE "subject" != $1;"#;

/// Select the loaded profile state needed by find-or-create and dirty update.
pub const ADMIN_LEADERBOARD_PROFILE_SELECT_SQL: &str = r#"SELECT "displayName", "notificationsEnabled", "optedOut", "subject", "useFullName", "verboseNotificationsEnabled" FROM "LeaderboardProfiles" WHERE "subject" = $1;"#;

/// Reproduce the nested transaction boundary installed find-or-create opens.
pub const ADMIN_LEADERBOARD_PROFILE_SAVEPOINT_SQL: &str =
    r#"SAVEPOINT "ferry_admin_leaderboard_profile";"#;

/// Insert exact installed profile defaults without aborting on a key race.
pub const ADMIN_LEADERBOARD_PROFILE_INSERT_SQL: &str = r#"INSERT INTO "LeaderboardProfiles" ("automaticCheckinsEnabled", "displayName", "notificationsEnabled", "optedOut", "supporterBadgePreferenceSet", "supporterBadgeVisible", "subject", "useFullName", "verboseNotificationsEnabled", "createdAt", "updatedAt") VALUES (FALSE, '', TRUE, FALSE, FALSE, TRUE, $1, FALSE, FALSE, $2, $2) ON CONFLICT ("subject") DO NOTHING RETURNING "displayName", "notificationsEnabled", "optedOut", "subject", "useFullName", "verboseNotificationsEnabled";"#;

/// Persist only a dirty opt-out value and its model-managed timestamp.
pub const ADMIN_LEADERBOARD_PROFILE_UPDATE_SQL: &str =
    r#"UPDATE "LeaderboardProfiles" SET "optedOut" = $1, "updatedAt" = $2 WHERE "subject" = $3;"#;

/// Delete all derived score inputs for one exact subject.
pub const ADMIN_LEADERBOARD_CHECKINS_DELETE_SUBJECT_SQL: &str =
    r#"DELETE FROM "LeaderboardCheckins" WHERE "subject" = $1;"#;

/// Delete the subject's live terminal-eligibility state.
pub const ADMIN_LEADERBOARD_PRESENCES_DELETE_SUBJECT_SQL: &str =
    r#"DELETE FROM "LeaderboardTerminalPresences" WHERE "subject" = $1;"#;

/// Delete one exact check-in repeat-safely.
pub const ADMIN_LEADERBOARD_CHECKIN_DELETE_ID_SQL: &str =
    r#"DELETE FROM "LeaderboardCheckins" WHERE "id" = $1;"#;

/// Name every independently issued read without exposing its diagnostic publicly.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminLeaderboardSqlReadKind {
    ProfileByPk,
    SubjectCount,
    Checkins,
    Presences,
    TerminalCount,
    VesselCount,
    ParticipantCount,
    OptedOutCount,
    RebuildCount,
}

/// Select one independently owned transport capability for each read or mutation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminLeaderboardSqlTransportKind {
    Read(AdminLeaderboardSqlReadKind),
    Mutation,
}

/// Preserve typed bind values without admitting arbitrary SQL identifiers.
#[derive(Clone, Debug, PartialEq)]
pub enum AdminLeaderboardSqlBind {
    Boolean(bool),
    Text(String),
}

/// Bind one deterministic check-in page.
#[derive(Clone, Debug, PartialEq)]
pub struct AdminLeaderboardCheckinsBind {
    pub limit: f64,
    pub offset: f64,
    pub subject: String,
}

/// Bind exact installed defaults and one model-managed creation clock.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardProfileInsertBind {
    pub subject: String,
    pub created_updated_at_millis: i64,
}

/// Bind one dirty loaded-profile update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardProfileUpdateBind {
    pub opted_out: bool,
    pub subject: String,
    pub updated_at_millis: i64,
}

/// Identify the exact mutation that failed without returning database details.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminLeaderboardSqlMutationKind {
    BeginProfileSavepoint,
    FindProfile,
    CreateProfile,
    UpdateProfile,
    DeleteCheckin,
    DeleteSubjectCheckins,
    DeleteSubjectPresences,
}

/// Preserve each persistence failure phase and reject missing conflict rows.
#[derive(Debug, PartialEq)]
pub enum AdminLeaderboardSqlError<E> {
    NoncanonicalRequest,
    Read {
        kind: AdminLeaderboardSqlReadKind,
        source: E,
    },
    Begin(E),
    Mutation {
        kind: AdminLeaderboardSqlMutationKind,
        source: E,
    },
    ConflictMissing,
    Commit(E),
}

/// A started read whose execution custody is independent of its observer.
pub trait StartedAdminLeaderboardSqlRead {
    type Output;
    type Error;

    /// Observe the already-issued operation without making its lifetime cancellable.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send;
}

/// Execute prepared reads and mutations without selecting a PostgreSQL crate.
pub trait AdminLeaderboardSqlTransport: Send + 'static {
    type Error: Send + 'static;
    type Transaction: Send;

    /// Read one profile by its exact primary key.
    fn select_profile_by_pk(
        &mut self,
        sql: &'static str,
        subject: String,
    ) -> impl Future<Output = Result<Option<AdminLeaderboardStoredProfile>, Self::Error>> + Send;

    /// Count rows with one exact prepared statement and ordered bind list.
    fn select_count(
        &mut self,
        sql: &'static str,
        bind: Option<AdminLeaderboardSqlBind>,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send;

    /// Read one owner check-in page and convert database dates to ISO strings.
    fn select_checkins(
        &mut self,
        sql: &'static str,
        bind: AdminLeaderboardCheckinsBind,
    ) -> impl Future<Output = Result<Vec<AdminLeaderboardStoredCheckin>, Self::Error>> + Send;

    /// Read one subject's ordered terminal-presence projection.
    fn select_presences(
        &mut self,
        sql: &'static str,
        subject: String,
    ) -> impl Future<Output = Result<Vec<AdminLeaderboardStoredPresence>, Self::Error>> + Send;

    /// Begin one outer transaction owned by the source callback.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// Open the installed nested find-or-create savepoint inside the outer transaction.
    fn begin_find_or_create_savepoint<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a;

    /// Read the loaded profile inside the outer transaction.
    fn select_profile_for_mutation<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<AdminLeaderboardStoredProfile>, Self::Error>> + Send + 'a;

    /// Insert exact defaults or return None only for the primary-key race.
    fn insert_profile<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: AdminLeaderboardProfileInsertBind,
    ) -> impl Future<Output = Result<Option<AdminLeaderboardStoredProfile>, Self::Error>> + Send + 'a;

    /// Sample a model-managed timestamp only for a create or dirty update.
    fn sample_model_timestamp_millis(&mut self) -> i64;

    /// Update the loaded profile and return the actual projected instance.
    fn update_profile<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: AdminLeaderboardProfileUpdateBind,
        projected: AdminLeaderboardStoredProfile,
    ) -> impl Future<Output = Result<AdminLeaderboardStoredProfile, Self::Error>> + Send + 'a;

    /// Delete rows through one scoped prepared statement.
    fn delete_rows<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: AdminLeaderboardSqlBind,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send + 'a;

    /// Commit a complete outer transaction callback.
    fn commit(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Roll back a failed callback without replacing its original error.
    fn rollback(&mut self, transaction: Self::Transaction) -> impl Future<Output = ()> + Send;
}

/// Own independently issued reads and one transport per outer transaction.
pub trait AdminLeaderboardSqlTaskOwner: Send {
    type Error: Send + 'static;
    type Transport: AdminLeaderboardSqlTransport<Error = Self::Error>;
    type Read<T: Send + 'static>: StartedAdminLeaderboardSqlRead<Output = T, Error = Self::Error>
        + Send;

    /// Obtain an isolated transport before an operation is issued.
    fn transport(&self, kind: AdminLeaderboardSqlTransportKind) -> Self::Transport;

    /// Transfer an operation to detached custody before returning its observer.
    fn issue<T: Send + 'static>(
        &self,
        operation: impl Future<Output = Result<T, Self::Error>> + Send + 'static,
    ) -> Self::Read<T>;
}

/// Retain the mutation transport across one complete service transaction.
pub struct AdminLeaderboardSqlTransaction<T: AdminLeaderboardSqlTransport> {
    transport: T,
    transaction: T::Transaction,
}

/// Connect the existing moderation service to one injected native task owner.
pub struct AdminLeaderboardSqlEffects<O> {
    owner: O,
}

impl<O> AdminLeaderboardSqlEffects<O> {
    /// Retain the task owner without opening a database or runtime.
    pub const fn new(owner: O) -> Self {
        Self { owner }
    }

    /// Return the inert owner after held validation or runtime composition.
    pub fn into_inner(self) -> O {
        self.owner
    }
}

impl<O: AdminLeaderboardSqlTaskOwner> AdminLeaderboardModerationServiceEffects
    for AdminLeaderboardSqlEffects<O>
{
    type Error = AdminLeaderboardSqlError<O::Error>;
    type Transaction = AdminLeaderboardSqlTransaction<O::Transport>;

    /// Issue the profile read immediately and retain its completion independently.
    fn find_profile_by_pk<'effect>(
        &'effect self,
        query: AdminLeaderboardProfileByPkQuery<'effect>,
    ) -> impl Future<Output = Result<Option<AdminLeaderboardStoredProfile>, Self::Error>> + Send + 'effect
    {
        let subject = query.subject.to_owned();
        let mut transport = self.owner.transport(AdminLeaderboardSqlTransportKind::Read(
            AdminLeaderboardSqlReadKind::ProfileByPk,
        ));
        let read = self.owner.issue(async move {
            transport
                .select_profile_by_pk(ADMIN_LEADERBOARD_PROFILE_BY_PK_SQL, subject)
                .await
        });
        async move {
            read.settle()
                .await
                .map_err(|source| AdminLeaderboardSqlError::Read {
                    kind: AdminLeaderboardSqlReadKind::ProfileByPk,
                    source,
                })
        }
    }

    /// Issue one exact count through the closed selector vocabulary.
    fn count_checkins<'effect>(
        &'effect self,
        query: AdminLeaderboardCheckinCountQuery<'effect>,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send + 'effect {
        let (kind, sql, bind) = match query {
            AdminLeaderboardCheckinCountQuery::Kind(AdminLeaderboardEntityKind::Terminal) => (
                AdminLeaderboardSqlReadKind::TerminalCount,
                ADMIN_LEADERBOARD_CHECKIN_COUNT_KIND_SQL,
                Some(AdminLeaderboardSqlBind::Text(String::from("terminal"))),
            ),
            AdminLeaderboardCheckinCountQuery::Kind(AdminLeaderboardEntityKind::Vessel) => (
                AdminLeaderboardSqlReadKind::VesselCount,
                ADMIN_LEADERBOARD_CHECKIN_COUNT_KIND_SQL,
                Some(AdminLeaderboardSqlBind::Text(String::from("vessel"))),
            ),
            AdminLeaderboardCheckinCountQuery::Subject(subject) => (
                AdminLeaderboardSqlReadKind::SubjectCount,
                ADMIN_LEADERBOARD_CHECKIN_COUNT_SUBJECT_SQL,
                Some(AdminLeaderboardSqlBind::Text(subject.to_owned())),
            ),
            AdminLeaderboardCheckinCountQuery::DistinctSubject => (
                AdminLeaderboardSqlReadKind::ParticipantCount,
                ADMIN_LEADERBOARD_PARTICIPANT_COUNT_SQL,
                None,
            ),
            AdminLeaderboardCheckinCountQuery::NonEmptySubject => (
                AdminLeaderboardSqlReadKind::RebuildCount,
                ADMIN_LEADERBOARD_NONEMPTY_COUNT_SQL,
                Some(AdminLeaderboardSqlBind::Text(String::new())),
            ),
        };
        let mut transport = self
            .owner
            .transport(AdminLeaderboardSqlTransportKind::Read(kind));
        let read = self
            .owner
            .issue(async move { transport.select_count(sql, bind).await });
        async move {
            read.settle()
                .await
                .map_err(|source| AdminLeaderboardSqlError::Read { kind, source })
        }
    }

    /// Issue one exact owner check-in page without borrowing the caller request.
    fn find_checkins<'effect>(
        &'effect self,
        query: AdminLeaderboardCheckinsQuery<'effect>,
    ) -> impl Future<Output = Result<Vec<AdminLeaderboardStoredCheckin>, Self::Error>> + Send + 'effect
    {
        let canonical = query.attributes
            == [
                crate::api::admin_leaderboard_moderation_service::AdminLeaderboardCheckinAttribute::Id,
                crate::api::admin_leaderboard_moderation_service::AdminLeaderboardCheckinAttribute::EntityId,
                crate::api::admin_leaderboard_moderation_service::AdminLeaderboardCheckinAttribute::Kind,
                crate::api::admin_leaderboard_moderation_service::AdminLeaderboardCheckinAttribute::OccurredAt,
                crate::api::admin_leaderboard_moderation_service::AdminLeaderboardCheckinAttribute::SailingId,
            ]
            && query.order
                == [
                    (
                        crate::api::admin_leaderboard_moderation_service::AdminLeaderboardCheckinOrderField::OccurredAt,
                        crate::api::admin_leaderboard_moderation_service::AdminLeaderboardOrderDirection::Descending,
                    ),
                    (
                        crate::api::admin_leaderboard_moderation_service::AdminLeaderboardCheckinOrderField::Id,
                        crate::api::admin_leaderboard_moderation_service::AdminLeaderboardOrderDirection::Descending,
                    ),
                ];
        let bind = AdminLeaderboardCheckinsBind {
            limit: query.limit,
            offset: query.offset,
            subject: query.subject.to_owned(),
        };
        let read = canonical.then(|| {
            let mut transport = self.owner.transport(AdminLeaderboardSqlTransportKind::Read(
                AdminLeaderboardSqlReadKind::Checkins,
            ));
            self.owner.issue(async move {
                transport
                    .select_checkins(ADMIN_LEADERBOARD_CHECKINS_SQL, bind)
                    .await
            })
        });
        async move {
            let Some(read) = read else {
                return Err(AdminLeaderboardSqlError::NoncanonicalRequest);
            };
            read.settle()
                .await
                .map_err(|source| AdminLeaderboardSqlError::Read {
                    kind: AdminLeaderboardSqlReadKind::Checkins,
                    source,
                })
        }
    }

    /// Issue one exact terminal-presence projection.
    fn find_terminal_presences<'effect>(
        &'effect self,
        query: AdminLeaderboardPresencesQuery<'effect>,
    ) -> impl Future<Output = Result<Vec<AdminLeaderboardStoredPresence>, Self::Error>> + Send + 'effect
    {
        let canonical = query.attributes
            == [
                crate::api::admin_leaderboard_moderation_service::AdminLeaderboardPresenceAttribute::TerminalId,
                crate::api::admin_leaderboard_moderation_service::AdminLeaderboardPresenceAttribute::LastCreditedAt,
                crate::api::admin_leaderboard_moderation_service::AdminLeaderboardPresenceAttribute::ExitedAt,
            ]
            && query.order
                == [(
                    crate::api::admin_leaderboard_moderation_service::AdminLeaderboardPresenceOrderField::TerminalId,
                    crate::api::admin_leaderboard_moderation_service::AdminLeaderboardOrderDirection::Ascending,
                )];
        let subject = query.subject.to_owned();
        let read = canonical.then(|| {
            let mut transport = self.owner.transport(AdminLeaderboardSqlTransportKind::Read(
                AdminLeaderboardSqlReadKind::Presences,
            ));
            self.owner.issue(async move {
                transport
                    .select_presences(ADMIN_LEADERBOARD_PRESENCES_SQL, subject)
                    .await
            })
        });
        async move {
            let Some(read) = read else {
                return Err(AdminLeaderboardSqlError::NoncanonicalRequest);
            };
            read.settle()
                .await
                .map_err(|source| AdminLeaderboardSqlError::Read {
                    kind: AdminLeaderboardSqlReadKind::Presences,
                    source,
                })
        }
    }

    /// Issue the exact opted-out profile count.
    fn count_profiles(
        &self,
        query: AdminLeaderboardProfileCountQuery,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send {
        let kind = AdminLeaderboardSqlReadKind::OptedOutCount;
        let bind = Some(AdminLeaderboardSqlBind::Boolean(query.opted_out));
        let mut transport = self
            .owner
            .transport(AdminLeaderboardSqlTransportKind::Read(kind));
        let read = self.owner.issue(async move {
            transport
                .select_count(ADMIN_LEADERBOARD_OPTED_OUT_COUNT_SQL, bind)
                .await
        });
        async move {
            read.settle()
                .await
                .map_err(|source| AdminLeaderboardSqlError::Read { kind, source })
        }
    }

    /// Begin one outer transaction with a dedicated transport capability.
    fn begin_leaderboard_transaction(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        let mut transport = self
            .owner
            .transport(AdminLeaderboardSqlTransportKind::Mutation);
        async move {
            let transaction = transport
                .begin()
                .await
                .map_err(AdminLeaderboardSqlError::Begin)?;
            Ok(AdminLeaderboardSqlTransaction {
                transport,
                transaction,
            })
        }
    }

    /// Reproduce source find-or-create inside the already-open outer transaction.
    async fn find_or_create_profile<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        query: AdminLeaderboardProfileFindOrCreate<'effect>,
    ) -> Result<AdminLeaderboardStoredProfile, Self::Error> {
        // reject mismatched source keys before opening profile state
        if query.defaults_subject != query.where_subject {
            return Err(AdminLeaderboardSqlError::NoncanonicalRequest);
        }
        transaction
            .transport
            .begin_find_or_create_savepoint(
                &mut transaction.transaction,
                ADMIN_LEADERBOARD_PROFILE_SAVEPOINT_SQL,
            )
            .await
            .map_err(|source| AdminLeaderboardSqlError::Mutation {
                kind: AdminLeaderboardSqlMutationKind::BeginProfileSavepoint,
                source,
            })?;
        let existing = transaction
            .transport
            .select_profile_for_mutation(
                &mut transaction.transaction,
                ADMIN_LEADERBOARD_PROFILE_SELECT_SQL,
                query.where_subject,
            )
            .await
            .map_err(|source| AdminLeaderboardSqlError::Mutation {
                kind: AdminLeaderboardSqlMutationKind::FindProfile,
                source,
            })?;
        // return the loaded instance without clock or insert work
        if let Some(profile) = existing {
            return Ok(profile);
        }
        let created_updated_at_millis = transaction.transport.sample_model_timestamp_millis();
        let created = transaction
            .transport
            .insert_profile(
                &mut transaction.transaction,
                ADMIN_LEADERBOARD_PROFILE_INSERT_SQL,
                AdminLeaderboardProfileInsertBind {
                    subject: query.where_subject.to_owned(),
                    created_updated_at_millis,
                },
            )
            .await
            .map_err(|source| AdminLeaderboardSqlError::Mutation {
                kind: AdminLeaderboardSqlMutationKind::CreateProfile,
                source,
            })?;
        // return the inserted instance before the conflict reread path
        if let Some(profile) = created {
            return Ok(profile);
        }
        transaction
            .transport
            .select_profile_for_mutation(
                &mut transaction.transaction,
                ADMIN_LEADERBOARD_PROFILE_SELECT_SQL,
                query.where_subject,
            )
            .await
            .map_err(|source| AdminLeaderboardSqlError::Mutation {
                kind: AdminLeaderboardSqlMutationKind::FindProfile,
                source,
            })?
            .ok_or(AdminLeaderboardSqlError::ConflictMissing)
    }

    /// Skip a true no-op and otherwise persist only opted-out plus updatedAt.
    async fn update_profile<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        profile: &'effect mut AdminLeaderboardStoredProfile,
        update: AdminLeaderboardProfileUpdate,
    ) -> Result<(), Self::Error> {
        // match loaded-instance update by skipping a clean value
        if profile.opted_out == update.opted_out {
            return Ok(());
        }
        let updated_at_millis = transaction.transport.sample_model_timestamp_millis();
        let mut projected = profile.clone();
        projected.opted_out = update.opted_out;
        let updated = transaction
            .transport
            .update_profile(
                &mut transaction.transaction,
                ADMIN_LEADERBOARD_PROFILE_UPDATE_SQL,
                AdminLeaderboardProfileUpdateBind {
                    opted_out: update.opted_out,
                    subject: profile.subject.clone(),
                    updated_at_millis,
                },
                projected,
            )
            .await
            .map_err(|source| AdminLeaderboardSqlError::Mutation {
                kind: AdminLeaderboardSqlMutationKind::UpdateProfile,
                source,
            })?;
        *profile = updated;
        Ok(())
    }

    /// Delete either one exact ID or all rows for one subject.
    fn destroy_checkins<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        selector: AdminLeaderboardCheckinDestroy<'effect>,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send + 'effect {
        let (sql, bind, kind) = match selector {
            AdminLeaderboardCheckinDestroy::Id(id) => (
                ADMIN_LEADERBOARD_CHECKIN_DELETE_ID_SQL,
                AdminLeaderboardSqlBind::Text(id.to_owned()),
                AdminLeaderboardSqlMutationKind::DeleteCheckin,
            ),
            AdminLeaderboardCheckinDestroy::Subject(subject) => (
                ADMIN_LEADERBOARD_CHECKINS_DELETE_SUBJECT_SQL,
                AdminLeaderboardSqlBind::Text(subject.to_owned()),
                AdminLeaderboardSqlMutationKind::DeleteSubjectCheckins,
            ),
        };
        async move {
            transaction
                .transport
                .delete_rows(&mut transaction.transaction, sql, bind)
                .await
                .map_err(|source| AdminLeaderboardSqlError::Mutation { kind, source })
        }
    }

    /// Delete only the exact subject's terminal-presence rows.
    fn destroy_terminal_presences<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        selector: AdminLeaderboardPresenceDestroy<'effect>,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send + 'effect {
        let bind = AdminLeaderboardSqlBind::Text(selector.subject.to_owned());
        async move {
            transaction
                .transport
                .delete_rows(
                    &mut transaction.transaction,
                    ADMIN_LEADERBOARD_PRESENCES_DELETE_SUBJECT_SQL,
                    bind,
                )
                .await
                .map_err(|source| AdminLeaderboardSqlError::Mutation {
                    kind: AdminLeaderboardSqlMutationKind::DeleteSubjectPresences,
                    source,
                })
        }
    }

    /// Commit the same dedicated mutation transport.
    async fn commit_leaderboard_transaction(
        &mut self,
        mut transaction: Self::Transaction,
    ) -> Result<(), Self::Error> {
        transaction
            .transport
            .commit(transaction.transaction)
            .await
            .map_err(AdminLeaderboardSqlError::Commit)
    }

    /// Roll back without replacing the callback failure already selected by the service.
    async fn rollback_leaderboard_transaction(&mut self, mut transaction: Self::Transaction) {
        transaction
            .transport
            .rollback(transaction.transaction)
            .await;
    }
}

#[cfg(test)]
#[path = "admin_leaderboard_moderation_sql_tests.rs"]
mod tests;
