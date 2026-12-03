//! Actual owner feature policy reads and generation-linearized prepared mutations.

use std::future::Future;

use super::{
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    native_enrollment_revocation::NativePolicyGeneration,
    native_enrollment_sql::{
        NativeEnrollmentModelClock, NativeEnrollmentSqlPlan,
        advance_automatic_policy_generation_plan,
    },
    native_subject_policy_transaction::{
        ManagedNativePolicyError, NativeManagedPolicyDatabase, run_managed_native_policy,
    },
    public_feature_sql::{
        PUBLIC_FEATURE_CREATE_SQL, PUBLIC_FEATURE_SELECT_SQL, PublicFeatureCreateBind,
        PublicFeatureSqlError, PublicFeatureSqlTransport, load_public_feature_flag,
    },
};
use crate::api::{
    admin_feature_policy::{AdminFeaturePolicyState, AdminFeaturePolicyUpdate},
    public_content_read::{StartedPublicRead, join_started_reads},
    public_features::{
        FeatureFlagName, FeatureFlagReadRequest, FeatureFlagRow, PUBLIC_FEATURE_READS,
    },
};

#[path = "../../spikes/js_whitespace.rs"]
mod js_whitespace;

/// Preserve the exact subject-only projection and source ordering.
pub const ADMIN_FEATURE_ALLOWLIST_READ_SQL: &str = r#"SELECT "subject" FROM "FeatureFlagAllowlists" AS "FeatureFlagAllowlist" WHERE "FeatureFlagAllowlist"."name" = $1 ORDER BY "FeatureFlagAllowlist"."subject" ASC;"#;
/// The enclosing managed policy transaction owns a nested find-or-create savepoint.
pub const ADMIN_FEATURE_PARENT_SAVEPOINT_SQL: &str = "SAVEPOINT admin_feature_parent;";
pub const ADMIN_FEATURE_AUTOMATIC_SAVEPOINT_SQL: &str = "SAVEPOINT admin_feature_automatic;";
/// Reload each row under its canonical primary-key lock after find-or-create.
pub const ADMIN_FEATURE_LOCK_SQL: &str = r#"SELECT "enabled", "killSwitch", "name", "serverPolicyGeneration", "createdAt", "updatedAt" FROM "FeatureFlags" AS "FeatureFlag" WHERE "FeatureFlag"."name" = $1 FOR UPDATE;"#;
/// Preserve the loaded-instance dirty field masks rather than overwriting untouched booleans.
pub const ADMIN_FEATURE_UPDATE_ENABLED_SQL: &str =
    r#"UPDATE "FeatureFlags" SET "enabled"=$1,"updatedAt"=$2 WHERE "name" = $3"#;
pub const ADMIN_FEATURE_UPDATE_KILL_SQL: &str =
    r#"UPDATE "FeatureFlags" SET "killSwitch"=$1,"updatedAt"=$2 WHERE "name" = $3"#;
/// Replace only the selected policy's allowlist inside the global locks.
pub const ADMIN_FEATURE_DELETE_ALLOWLIST_SQL: &str =
    r#"DELETE FROM "FeatureFlagAllowlists" WHERE "name" = $1"#;
/// Parameterize the already normalized ordered subject array without per-subject SQL text.
pub const ADMIN_FEATURE_INSERT_ALLOWLIST_SQL: &str = r#"INSERT INTO "FeatureFlagAllowlists" ("name","subject","createdAt","updatedAt") SELECT $1, subject, $3, $3 FROM UNNEST($2::text[]) AS input(subject)"#;

/// Keep the two independent owner reads under detached task custody.
#[derive(Debug, PartialEq)]
pub enum AdminFeatureReadError<E> {
    Flag(PublicFeatureSqlError<E>),
    Allowlist(E),
}

/// The same installed flag owner plus the private subject projection.
pub trait AdminFeatureReadTransport: PublicFeatureSqlTransport {
    /// Read the exact ordered private allowlist for one named feature.
    fn read_allowlist(
        &mut self,
        sql: &'static str,
        feature: FeatureFlagName,
    ) -> impl Future<Output = Result<Vec<String>, Self::Error>> + Send;
}

/// Retain both already-started reads independently of a dropped admin observer.
pub trait AdminFeatureReadTaskOwner {
    type Transport: AdminFeatureReadTransport + 'static;
    type Read<T: Send + 'static>: StartedPublicRead<
            Output = T,
            Error = AdminFeatureReadError<<Self::Transport as PublicFeatureSqlTransport>::Error>,
        > + Send;

    /// Obtain one separate SQL driver capability per independent source branch.
    fn transport(&mut self, feature: FeatureFlagName) -> Self::Transport;

    /// Transfer the actual task to retained execution custody before returning its observer.
    fn issue<T: Send + 'static>(
        &mut self,
        operation: impl Future<
            Output = Result<
                T,
                AdminFeatureReadError<<Self::Transport as PublicFeatureSqlTransport>::Error>,
            >,
        > + Send
        + 'static,
    ) -> Self::Read<T>;
}

/// Read the actual owner state with source-equivalent independent flag and allowlist starts.
pub async fn read_admin_feature_state<O: AdminFeatureReadTaskOwner>(
    owner: &mut O,
    feature: FeatureFlagName,
) -> Result<
    AdminFeaturePolicyState,
    AdminFeatureReadError<<O::Transport as PublicFeatureSqlTransport>::Error>,
> {
    let request = flag_request(feature);
    let mut flag_transport = owner.transport(feature);
    let flag = owner.issue(async move {
        load_public_feature_flag(&mut flag_transport, request)
            .await
            .map_err(AdminFeatureReadError::Flag)
    });
    let mut allowlist_transport = owner.transport(feature);
    let allowlist = owner.issue(async move {
        allowlist_transport
            .read_allowlist(ADMIN_FEATURE_ALLOWLIST_READ_SQL, feature)
            .await
            .map_err(AdminFeatureReadError::Allowlist)
    });
    let (flag, subjects) = join_started_reads(flag.settle(), allowlist.settle()).await?;
    Ok(AdminFeaturePolicyState {
        name: feature,
        enabled: flag.enabled,
        kill_switch: flag.kill_switch,
        subjects,
    })
}

/// A loaded locked flag keeps invalid generation state until the mutation needs it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminFeatureLockedRow {
    pub name: FeatureFlagName,
    pub enabled: bool,
    pub kill_switch: bool,
    pub generation: Option<NativePolicyGeneration>,
}

/// Bind only the booleans that Sequelize's loaded instance considers dirty.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminFeatureDirtyBind {
    pub name: FeatureFlagName,
    pub enabled: Option<bool>,
    pub kill_switch: Option<bool>,
    pub updated_at_millis: i64,
}

/// Bind one normalized subject array and one model bulk-create clock.
pub struct AdminFeatureAllowlistInsert<'a> {
    pub name: FeatureFlagName,
    pub subjects: &'a [String],
    pub created_updated_at_millis: i64,
}

/// Keep source mutation failures private and separate from retryable driver errors.
#[derive(Debug, PartialEq)]
pub enum AdminFeatureMutationFailure<E> {
    Driver(E),
    MissingConflictRow,
    IncoherentLockedRow,
    InvalidGeneration,
    GenerationExhausted,
    InvalidModelTimestamp,
}

/// Execute actual prepared statements under the shared native managed policy transaction owner.
pub trait AdminFeatureMutationSqlTransport: NativeManagedPolicyDatabase {
    /// Begin the nested find-or-create savepoint for the exact policy row.
    fn begin_flag_savepoint(&mut self, sql: &'static str) -> Result<(), Self::Error>;

    /// Read the ordinary installed model within the current outer transaction.
    fn select_flag(
        &mut self,
        sql: &'static str,
        feature: FeatureFlagName,
    ) -> Result<Option<FeatureFlagRow>, Self::Error>;

    /// Insert canonical defaults or return absence only for the exact unique name conflict.
    fn insert_flag(
        &mut self,
        sql: &'static str,
        bind: PublicFeatureCreateBind,
    ) -> Result<Option<FeatureFlagRow>, Self::Error>;

    /// Reload the exact current row with its FOR UPDATE lock.
    fn lock_flag(
        &mut self,
        sql: &'static str,
        feature: FeatureFlagName,
    ) -> Result<AdminFeatureLockedRow, Self::Error>;

    /// Read the selected allowlist under both already-held feature locks.
    fn read_locked_allowlist(
        &mut self,
        sql: &'static str,
        feature: FeatureFlagName,
    ) -> Result<Vec<String>, Self::Error>;

    /// Sample the source model time for a real insert or dirty mutation.
    fn sample_model_timestamp_millis(&mut self) -> i64;

    /// Apply only dirty flag fields under the enclosing transaction.
    fn update_dirty_flag(
        &mut self,
        sql: &'static str,
        bind: AdminFeatureDirtyBind,
    ) -> Result<(), Self::Error>;

    /// Delete only the selected feature's old subject rows.
    fn delete_allowlist(
        &mut self,
        sql: &'static str,
        feature: FeatureFlagName,
    ) -> Result<(), Self::Error>;

    /// Insert the complete normalized subject replacement under the same locks.
    fn insert_allowlist(
        &mut self,
        sql: &'static str,
        bind: AdminFeatureAllowlistInsert<'_>,
    ) -> Result<(), Self::Error>;

    /// Apply exactly the guarded shared automatic generation step.
    fn advance_generation(
        &mut self,
        plan: NativeEnrollmentSqlPlan<'static, 4>,
    ) -> Result<(), Self::Error>;
}

/// Reuse the accepted transaction retries and global lock order for this owner mutation.
pub fn update_admin_feature_state<D: AdminFeatureMutationSqlTransport>(
    database: &mut D,
    feature: FeatureFlagName,
    update: &AdminFeaturePolicyUpdate,
) -> Result<
    AdminFeaturePolicyState,
    ManagedNativePolicyError<D::Error, AdminFeatureMutationFailure<D::Error>>,
> {
    run_managed_native_policy(
        database,
        |database| mutate_locked_policy(database, feature, update),
        |error| match error {
            AdminFeatureMutationFailure::Driver(error) => Some(error),
            _ => None,
        },
    )
}

/// Execute the actual source lock/read/dirty-write/replace/generation sequence within one attempt.
fn mutate_locked_policy<D: AdminFeatureMutationSqlTransport>(
    database: &mut D,
    feature: FeatureFlagName,
    update: &AdminFeaturePolicyUpdate,
) -> Result<AdminFeaturePolicyState, AdminFeatureMutationFailure<D::Error>> {
    let parent = lock_flag(
        database,
        FeatureFlagName::Leaderboards,
        ADMIN_FEATURE_PARENT_SAVEPOINT_SQL,
    )?;
    let automatic = lock_flag(
        database,
        FeatureFlagName::AutomaticLeaderboardCheckins,
        ADMIN_FEATURE_AUTOMATIC_SAVEPOINT_SQL,
    )?;
    let flag = match feature {
        FeatureFlagName::Leaderboards => parent,
        FeatureFlagName::AutomaticLeaderboardCheckins => automatic,
    };
    let current_subjects = database
        .read_locked_allowlist(ADMIN_FEATURE_ALLOWLIST_READ_SQL, feature)
        .map_err(AdminFeatureMutationFailure::Driver)?;
    let (enabled, kill_switch, subjects) = match update {
        // the legacy parent-only route retains the locked subject list and kill state
        AdminFeaturePolicyUpdate::EnabledOnly { enabled } => {
            (*enabled, flag.kill_switch, current_subjects.clone())
        }
        AdminFeaturePolicyUpdate::EnabledSubjects { enabled, subjects } => {
            (*enabled, flag.kill_switch, normalize_subjects(subjects))
        }
        AdminFeaturePolicyUpdate::KillSwitch { enabled } => {
            (flag.enabled, *enabled, current_subjects.clone())
        }
    };
    let enabled_dirty = (enabled != flag.enabled).then_some(enabled);
    let kill_dirty = (kill_switch != flag.kill_switch).then_some(kill_switch);
    // a true source no-op never advances generation or samples model time
    if enabled_dirty.is_none() && kill_dirty.is_none() && current_subjects == subjects {
        return Ok(AdminFeaturePolicyState {
            name: feature,
            enabled,
            kill_switch,
            subjects: current_subjects,
        });
    }
    let statement = enabled_dirty
        .map(|_| ADMIN_FEATURE_UPDATE_ENABLED_SQL)
        .or_else(|| kill_dirty.map(|_| ADMIN_FEATURE_UPDATE_KILL_SQL));
    // an allowlist-only change preserves the loaded flag's existing timestamp
    if let Some(statement) = statement {
        let updated_at_millis = database.sample_model_timestamp_millis();
        database
            .update_dirty_flag(
                statement,
                AdminFeatureDirtyBind {
                    name: feature,
                    enabled: enabled_dirty,
                    kill_switch: kill_dirty,
                    updated_at_millis,
                },
            )
            .map_err(AdminFeatureMutationFailure::Driver)?;
    }
    database
        .delete_allowlist(ADMIN_FEATURE_DELETE_ALLOWLIST_SQL, feature)
        .map_err(AdminFeatureMutationFailure::Driver)?;
    // the actual source replaces nonempty subjects even when only a boolean changed
    if !subjects.is_empty() {
        let created_updated_at_millis = database.sample_model_timestamp_millis();
        database
            .insert_allowlist(
                ADMIN_FEATURE_INSERT_ALLOWLIST_SQL,
                AdminFeatureAllowlistInsert {
                    name: feature,
                    subjects: &subjects,
                    created_updated_at_millis,
                },
            )
            .map_err(AdminFeatureMutationFailure::Driver)?;
    }
    // the source validates the generation only after all prior mutation effects
    let generation = automatic
        .generation
        .ok_or(AdminFeatureMutationFailure::InvalidGeneration)?;
    if generation
        .get()
        .checked_add(1)
        .and_then(NativePolicyGeneration::new)
        .is_none()
    {
        return Err(AdminFeatureMutationFailure::GenerationExhausted);
    }
    let clock = EnrollmentCleanupDateMilliseconds::new(database.sample_model_timestamp_millis())
        .ok_or(AdminFeatureMutationFailure::InvalidModelTimestamp)?;
    let plan = advance_automatic_policy_generation_plan(
        generation,
        NativeEnrollmentModelClock::new(clock),
    )
    .ok_or(AdminFeatureMutationFailure::GenerationExhausted)?;
    database
        .advance_generation(plan)
        .map_err(AdminFeatureMutationFailure::Driver)?;
    Ok(AdminFeaturePolicyState {
        name: feature,
        enabled,
        kill_switch,
        subjects,
    })
}

/// Preserve source find-or-create under the enclosing transaction before each row lock.
fn lock_flag<D: AdminFeatureMutationSqlTransport>(
    database: &mut D,
    feature: FeatureFlagName,
    savepoint: &'static str,
) -> Result<AdminFeatureLockedRow, AdminFeatureMutationFailure<D::Error>> {
    database
        .begin_flag_savepoint(savepoint)
        .map_err(AdminFeatureMutationFailure::Driver)?;
    let found = database
        .select_flag(PUBLIC_FEATURE_SELECT_SQL, feature)
        .map_err(AdminFeatureMutationFailure::Driver)?;
    // only a missing row samples creation time and performs the guarded insert
    if found.is_none() {
        let bind = PublicFeatureCreateBind {
            request: flag_request(feature),
            created_updated_at_millis: database.sample_model_timestamp_millis(),
        };
        let created = database
            .insert_flag(PUBLIC_FEATURE_CREATE_SQL, bind)
            .map_err(AdminFeatureMutationFailure::Driver)?;
        // an exact primary-key race rereads in the current outer transaction
        if created.is_none()
            && database
                .select_flag(PUBLIC_FEATURE_SELECT_SQL, feature)
                .map_err(AdminFeatureMutationFailure::Driver)?
                .is_none()
        {
            return Err(AdminFeatureMutationFailure::MissingConflictRow);
        }
    }
    let row = database
        .lock_flag(ADMIN_FEATURE_LOCK_SQL, feature)
        .map_err(AdminFeatureMutationFailure::Driver)?;
    // never carry a crossed row identity into the private policy mutation
    if row.name != feature {
        return Err(AdminFeatureMutationFailure::IncoherentLockedRow);
    }
    Ok(row)
}

/// Select the canonical installed defaults for the two supported policy keys.
fn flag_request(feature: FeatureFlagName) -> FeatureFlagReadRequest {
    match feature {
        FeatureFlagName::Leaderboards => PUBLIC_FEATURE_READS[0],
        FeatureFlagName::AutomaticLeaderboardCheckins => PUBLIC_FEATURE_READS[1],
    }
}

/// Apply exact ECMAScript trim, deduplication, and default UTF-16 lexical ordering.
fn normalize_subjects(source: &[String]) -> Vec<String> {
    let mut values = source
        .iter()
        .map(|value| value.trim_matches(js_whitespace::is_js_whitespace))
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    values.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    values.dedup();
    values
}

#[cfg(test)]
#[path = "admin_feature_policy_sql_tests.rs"]
mod tests;
