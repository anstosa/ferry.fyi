//! Actual account-data deletion source order over one retained managed transaction.

use std::{
    future::{Future, poll_fn},
    pin::Pin,
    task::Poll,
};

use super::{
    account_deletion_supporter_sql::{
        AccountDeletionBillingError, AccountDeletionSupporterSqlTransport,
        detach_supporter_customer, requires_continuing_billing_acknowledgement,
    },
    admin_session_revocation_sql::ACQUIRE_SUBJECT_AUTHORIZATION_LOCK,
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    native_enrollment_revocation::{NativeEnrollmentId, NativePolicyGeneration},
    native_enrollment_sql::{
        NativeEnrollmentModelClock, NativeEnrollmentSqlPlan,
        advance_automatic_policy_generation_plan,
    },
};
use crate::http::application_revocation::{
    RevocationWriteEffects, RevocationWriteError, RevocationWriteScope, revoke_tokens,
    subject_authorization_lock_keys,
};

/// Read the exact allowlist row under the two existing feature locks.
pub const ACCOUNT_DELETE_ALLOWLIST_LOCK_SQL: &str = r#"SELECT "name", "subject", "createdAt", "updatedAt" FROM "FeatureFlagAllowlists" AS "FeatureFlagAllowlist" WHERE "FeatureFlagAllowlist"."name" = $1 AND "FeatureFlagAllowlist"."subject" = $2;"#;
/// Lock the existing profile without creating one.
pub const ACCOUNT_DELETE_PROFILE_LOCK_SQL: &str = r#"SELECT "automaticCheckinsEnabled", "displayName", "notificationsEnabled", "optedOut", "supporterBadgePreferenceSet", "supporterBadgeVisible", "subject", "useFullName", "verboseNotificationsEnabled", "createdAt", "updatedAt" FROM "LeaderboardProfiles" AS "LeaderboardProfile" WHERE "LeaderboardProfile"."subject" = $1 FOR UPDATE;"#;
/// Lock all enrollment rows in canonical enrollment-ID order.
pub const ACCOUNT_DELETE_ENROLLMENTS_LOCK_SQL: &str = r#"SELECT "capabilityVersion", "currentTokenDigest", "detectorEnabled", "enrollmentId", "expiryObservedAt", "health", "healthUpdatedAt", "installationNonceHash", "platform", "predecessorAcknowledgedAt", "predecessorTokenDigest", "predecessorValidUntil", "revokedAt", "scopes", "subject", "tokenExpiresAt", "tokenIssuedAt", "tokenRotatedAt", "createdAt", "updatedAt" FROM "LeaderboardAutomaticEnrollments" AS "LeaderboardAutomaticEnrollment" WHERE "LeaderboardAutomaticEnrollment"."subject" = $1 ORDER BY "LeaderboardAutomaticEnrollment"."enrollmentId" ASC FOR UPDATE;"#;
/// Lock receipts only for enrollment IDs already locked by this transaction.
pub const ACCOUNT_DELETE_RECEIPTS_LOCK_SQL: &str = r#"SELECT "attemptCount", "candidateKey", "checkinId", "enrollmentId", "expiresAt", "id", "outcome", "payloadDigest", "serverPolicyGeneration", "state", "createdAt", "updatedAt" FROM "LeaderboardAutomaticCandidateReceipts" AS "LeaderboardAutomaticCandidateReceipt" WHERE "LeaderboardAutomaticCandidateReceipt"."enrollmentId" = ANY($1::uuid[]) ORDER BY "LeaderboardAutomaticCandidateReceipt"."id" ASC FOR UPDATE;"#;
/// Lock presence after receipts.
pub const ACCOUNT_DELETE_PRESENCES_LOCK_SQL: &str = r#"SELECT "id", "exitedAt", "lastCreditedAt", "lastObservedAt", "subject", "terminalId", "createdAt", "updatedAt" FROM "LeaderboardTerminalPresences" AS "LeaderboardTerminalPresence" WHERE "LeaderboardTerminalPresence"."subject" = $1 ORDER BY "LeaderboardTerminalPresence"."terminalId" ASC FOR UPDATE;"#;
/// Lock check-in uniqueness rows last.
pub const ACCOUNT_DELETE_CHECKINS_LOCK_SQL: &str = r#"SELECT "id", "entityId", "kind", "occurredAt", "sailingId", "subject", "createdAt", "updatedAt" FROM "LeaderboardCheckins" AS "LeaderboardCheckin" WHERE "LeaderboardCheckin"."subject" = $1 ORDER BY "LeaderboardCheckin"."id" ASC FOR UPDATE;"#;
/// Delete payload-bound receipts before the related enrollments.
pub const ACCOUNT_DELETE_RECEIPTS_SQL: &str =
    r#"DELETE FROM "LeaderboardAutomaticCandidateReceipts" WHERE "enrollmentId" = ANY($1::uuid[])"#;
/// Delete only enrollments belonging to the authorized subject.
pub const ACCOUNT_DELETE_ENROLLMENTS_SQL: &str =
    r#"DELETE FROM "LeaderboardAutomaticEnrollments" WHERE "subject" = $1"#;
/// Keep scores while replacing their subject with the new anonymous identity.
pub const ACCOUNT_ANONYMIZE_CHECKINS_SQL: &str =
    r#"UPDATE "LeaderboardCheckins" SET "subject"=$1,"updatedAt"=$2 WHERE "subject" = $3"#;
/// Delete only subject-owned presence.
pub const ACCOUNT_DELETE_PRESENCES_SQL: &str =
    r#"DELETE FROM "LeaderboardTerminalPresences" WHERE "subject" = $1"#;
/// Delete only the subject's profile.
pub const ACCOUNT_DELETE_PROFILE_SQL: &str =
    r#"DELETE FROM "LeaderboardProfiles" WHERE "subject" = $1"#;
/// Remove app settings but retain unrelated billing history.
pub const ACCOUNT_DELETE_SETTINGS_SQL: &str = r#"DELETE FROM "UserSettings" WHERE "subject" = $1"#;
/// Remove all retained tickets for this subject alone.
pub const ACCOUNT_DELETE_TICKETS_SQL: &str = r#"DELETE FROM "UserTickets" WHERE "subject" = $1"#;
/// Remove the subject's feature allowlist links.
pub const ACCOUNT_DELETE_ALLOWLIST_SQL: &str =
    r#"DELETE FROM "FeatureFlagAllowlists" WHERE "subject" = $1"#;

/// Typed values; every dynamic identity is bound, never interpolated into statement text.
#[derive(Debug, PartialEq)]
pub enum AccountDeletionBind<'a> {
    Text(&'a str),
    UuidArray(&'a [String]),
    Int4(i32),
    DateMillis(i64),
}

/// Target the same two flags through the accepted shared flag-lock owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountDeletionPolicyFlag {
    Parent,
    Automatic,
}

impl AccountDeletionPolicyFlag {
    /// Preserve the exact canonical feature names in lock order.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Parent => "leaderboards",
            Self::Automatic => "automaticLeaderboardCheckins",
        }
    }
}

/// Only the enrollment identity and original subject are needed after the lock.
pub struct AccountDeletionEnrollment {
    pub enrollment_id: String,
    pub subject: String,
}

/// Named internal failure phase without private row or provider details.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountDeletionPhase {
    SubjectLock,
    ParentFlag,
    AutomaticFlag,
    ParentAllowlist,
    AutomaticAllowlist,
    ProfileLock,
    EnrollmentsLock,
    ReceiptsLock,
    PresenceLock,
    CheckinsLock,
    DeleteReceipts,
    DeleteEnrollments,
    AnonymizeCheckins,
    DeletePresence,
    DeleteProfile,
    AdvanceGeneration,
    DeleteSettings,
    DeleteTickets,
    DeleteAllowlist,
}

type DbError<T> = <T as AccountDeletionSupporterSqlTransport>::Error;

/// One actual retained transaction completion, numbered when settled by its owner.
pub struct AccountDeletionCleanupCompletion<E> {
    pub sequence: u64,
    pub outcome: Result<(), E>,
}

/// A rollback-on-drop transaction retains the actual SQL and revocation owners.
pub trait AccountDeletionTransaction:
    AccountDeletionSupporterSqlTransport
    + RevocationWriteEffects<Error = <Self as AccountDeletionSupporterSqlTransport>::Error>
{
    type DeleteReceipt: Future<Output = AccountDeletionCleanupCompletion<DbError<Self>>> + Send;

    /// Run the already reviewed nested flag find-or-create and reload FOR UPDATE.
    /// Return the raw BIGINT without validating before the source generation-advance point.
    fn lock_policy_flag(
        &mut self,
        flag: AccountDeletionPolicyFlag,
    ) -> impl Future<Output = Result<i64, DbError<Self>>> + Send;

    /// Execute the supplied fixed SQL and typed binds on the same retained transaction.
    /// Read projections unused by deletion may be dropped by the driver after decoding.
    fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [AccountDeletionBind<'a>],
    ) -> impl Future<Output = Result<(), DbError<Self>>> + Send + 'a;

    /// Decode and retain exactly the source-ordered enrollment identities.
    fn lock_enrollments<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Vec<AccountDeletionEnrollment>, DbError<Self>>> + Send + 'a;

    /// Generate one source-compatible random UUID from the future crypto runtime.
    fn random_uuid_v4(&mut self) -> String;

    /// Apply the accepted guarded generation advance, requiring its exact one-row result.
    fn advance_generation(
        &mut self,
        plan: NativeEnrollmentSqlPlan<'static, 4>,
    ) -> impl Future<Output = Result<(), DbError<Self>>> + Send;

    /// Start one source cleanup effect on this same transaction before returning its receipt.
    /// Keep the operation in transaction custody even if an observer is dropped.
    /// Number each actual completion uniquely in settlement order for the group.
    fn issue_cleanup(&mut self, sql: &'static str, subject: String) -> Self::DeleteReceipt;

    /// Settle the transaction's commit; a failed commit must not be reported as success.
    fn commit(&mut self) -> impl Future<Output = Result<(), DbError<Self>>> + Send;

    /// Retire a failed/ambiguous commit without issuing an unsafe blind rollback.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), DbError<Self>>> + Send;

    /// Roll back all source writes on callback failure.
    fn rollback(&mut self) -> impl Future<Output = Result<(), DbError<Self>>> + Send;

    /// Retire unusable connection state after a rollback failure.
    fn discard_failed_rollback(&mut self)
    -> impl Future<Output = Result<(), DbError<Self>>> + Send;
}

/// Start one retained transaction. Failed begins are retired by the driver owner.
pub trait AccountDeletionDatabase: Send {
    type Transaction: AccountDeletionTransaction;

    /// Begin one new managed transaction; the source does not retry this callback.
    fn begin(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, DbError<Self::Transaction>>> + Send;
}

/// The existing authenticated Auth0 management deletion boundary, not a provider transport.
pub trait AccountDeletionIdentity: Send {
    type Error: Send;

    /// Delete the same verified identity; a source 2xx or 404 is success.
    fn delete_auth0_user<'a>(
        &'a mut self,
        subject: &'a str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a;
}

/// The route's verified authorization and typed confirmation select one source mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountDeletionMode {
    OwnerDataOnly,
    UserAccount {
        continuing_billing_acknowledged: bool,
    },
}

/// Preserve external identity uncertainty separately from the database terminal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountIdentityDeletion {
    NotAttempted,
    AttemptedUnconfirmed,
    Complete,
}

/// Actual source completion only after the managed transaction commits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AccountDeletionComplete {
    pub identity: AccountIdentityDeletion,
}

/// Keep the one failed phase internally; the route maps to its existing bounded response.
#[derive(Debug)]
pub enum AccountDeletionFailure<E, I> {
    Begin(E),
    UnconfiguredRevocation,
    SubjectDigest(E),
    Sql(AccountDeletionPhase, E),
    BillingAcknowledgementRequired,
    Billing(AccountDeletionBillingError<E>),
    Revocation(RevocationWriteError<E>),
    InvalidAnonymizedIdentity,
    IncoherentEnrollment,
    IncoherentCleanupOrder,
    InvalidGeneration,
    Identity(I),
    Commit(E),
}

/// Retain rollback or retirement failure and external-effect status, without replaying.
#[derive(Debug)]
pub struct AccountDeletionError<E, I> {
    pub failure: AccountDeletionFailure<E, I>,
    pub identity: AccountIdentityDeletion,
    pub rollback_failure: Option<E>,
    pub retirement_failure: Option<E>,
}

type DeleteResult<T, I, V> = Result<V, AccountDeletionFailure<DbError<T>, I>>;

/// Execute one scoped prepared SQL phase.
async fn execute<T: AccountDeletionTransaction, I>(
    transaction: &mut T,
    phase: AccountDeletionPhase,
    sql: &'static str,
    binds: &[AccountDeletionBind<'_>],
) -> DeleteResult<T, I, ()> {
    transaction
        .execute(sql, binds)
        .await
        .map_err(|error| AccountDeletionFailure::Sql(phase, error))
}

/// Lock all required subject policy rows in the actual global source order.
async fn lock_policy<T: AccountDeletionTransaction, I>(
    transaction: &mut T,
    subject: &str,
) -> DeleteResult<T, I, (i64, Vec<String>)> {
    transaction
        .lock_policy_flag(AccountDeletionPolicyFlag::Parent)
        .await
        .map_err(|error| AccountDeletionFailure::Sql(AccountDeletionPhase::ParentFlag, error))?;
    let generation = transaction
        .lock_policy_flag(AccountDeletionPolicyFlag::Automatic)
        .await
        .map_err(|error| AccountDeletionFailure::Sql(AccountDeletionPhase::AutomaticFlag, error))?;
    // the source optional subject locks are only requested for a truthy subject
    if subject.is_empty() {
        return Ok((generation, Vec::new()));
    }
    for (flag, phase) in [
        (
            AccountDeletionPolicyFlag::Parent,
            AccountDeletionPhase::ParentAllowlist,
        ),
        (
            AccountDeletionPolicyFlag::Automatic,
            AccountDeletionPhase::AutomaticAllowlist,
        ),
    ] {
        execute(
            transaction,
            phase,
            ACCOUNT_DELETE_ALLOWLIST_LOCK_SQL,
            &[
                AccountDeletionBind::Text(flag.as_str()),
                AccountDeletionBind::Text(subject),
            ],
        )
        .await?;
    }
    execute(
        transaction,
        AccountDeletionPhase::ProfileLock,
        ACCOUNT_DELETE_PROFILE_LOCK_SQL,
        &[AccountDeletionBind::Text(subject)],
    )
    .await?;
    let enrollments = transaction
        .lock_enrollments(ACCOUNT_DELETE_ENROLLMENTS_LOCK_SQL, subject)
        .await
        .map_err(|error| {
            AccountDeletionFailure::Sql(AccountDeletionPhase::EnrollmentsLock, error)
        })?;
    // every returned ID must be from the held subject query and unique in the locked rows
    let mut enrollment_ids = Vec::with_capacity(enrollments.len());
    for enrollment in enrollments {
        if enrollment.subject != subject
            || enrollment.enrollment_id.is_empty()
            || enrollment_ids.contains(&enrollment.enrollment_id)
        {
            return Err(AccountDeletionFailure::IncoherentEnrollment);
        }
        enrollment_ids.push(enrollment.enrollment_id);
    }
    // no receipt query exists when there is no addressable enrollment
    if !enrollment_ids.is_empty() {
        execute(
            transaction,
            AccountDeletionPhase::ReceiptsLock,
            ACCOUNT_DELETE_RECEIPTS_LOCK_SQL,
            &[AccountDeletionBind::UuidArray(&enrollment_ids)],
        )
        .await?;
    }
    execute(
        transaction,
        AccountDeletionPhase::PresenceLock,
        ACCOUNT_DELETE_PRESENCES_LOCK_SQL,
        &[AccountDeletionBind::Text(subject)],
    )
    .await?;
    execute(
        transaction,
        AccountDeletionPhase::CheckinsLock,
        ACCOUNT_DELETE_CHECKINS_LOCK_SQL,
        &[AccountDeletionBind::Text(subject)],
    )
    .await?;
    Ok((generation, enrollment_ids))
}

/// Remove native identity, retain anonymized scores, then advance the locked generation.
async fn anonymize<T: AccountDeletionTransaction, I>(
    transaction: &mut T,
    subject: &str,
    generation: i64,
    enrollment_ids: &[String],
) -> DeleteResult<T, I, ()> {
    let anonymous_uuid = transaction.random_uuid_v4();
    // randomUUID supplies a canonical lowercase v4 UUID; reject an incoherent authority result
    if NativeEnrollmentId::parse(&anonymous_uuid).is_none()
        || anonymous_uuid.as_bytes()[14] != b'4'
        || anonymous_uuid.bytes().any(|byte| byte.is_ascii_uppercase())
    {
        return Err(AccountDeletionFailure::InvalidAnonymizedIdentity);
    }
    let anonymous = format!("deleted:{anonymous_uuid}");
    // receipt removal precedes enrollment deletion and uses only locked enrollment identities
    if !enrollment_ids.is_empty() {
        execute(
            transaction,
            AccountDeletionPhase::DeleteReceipts,
            ACCOUNT_DELETE_RECEIPTS_SQL,
            &[AccountDeletionBind::UuidArray(enrollment_ids)],
        )
        .await?;
    }
    execute(
        transaction,
        AccountDeletionPhase::DeleteEnrollments,
        ACCOUNT_DELETE_ENROLLMENTS_SQL,
        &[AccountDeletionBind::Text(subject)],
    )
    .await?;
    let timestamp = transaction.model_timestamp_millis();
    execute(
        transaction,
        AccountDeletionPhase::AnonymizeCheckins,
        ACCOUNT_ANONYMIZE_CHECKINS_SQL,
        &[
            AccountDeletionBind::Text(&anonymous),
            AccountDeletionBind::DateMillis(timestamp),
            AccountDeletionBind::Text(subject),
        ],
    )
    .await?;
    execute(
        transaction,
        AccountDeletionPhase::DeletePresence,
        ACCOUNT_DELETE_PRESENCES_SQL,
        &[AccountDeletionBind::Text(subject)],
    )
    .await?;
    execute(
        transaction,
        AccountDeletionPhase::DeleteProfile,
        ACCOUNT_DELETE_PROFILE_SQL,
        &[AccountDeletionBind::Text(subject)],
    )
    .await?;
    // the source validates and advances generation after the prior writes, before committing
    let current = u64::try_from(generation)
        .ok()
        .and_then(NativePolicyGeneration::new)
        .ok_or(AccountDeletionFailure::InvalidGeneration)?;
    current
        .get()
        .checked_add(1)
        .and_then(NativePolicyGeneration::new)
        .ok_or(AccountDeletionFailure::InvalidGeneration)?;
    let clock = EnrollmentCleanupDateMilliseconds::new(transaction.model_timestamp_millis())
        .ok_or(AccountDeletionFailure::InvalidGeneration)?;
    let plan =
        advance_automatic_policy_generation_plan(current, NativeEnrollmentModelClock::new(clock))
            .ok_or(AccountDeletionFailure::InvalidGeneration)?;
    transaction.advance_generation(plan).await.map_err(|error| {
        AccountDeletionFailure::Sql(AccountDeletionPhase::AdvanceGeneration, error)
    })
}

/// Issue all three source cleanup effects before observing their first failure.
/// Drain the shared connection's issued work before rollback can safely retire it.
async fn cleanup<T: AccountDeletionTransaction, I>(
    transaction: &mut T,
    subject: &str,
) -> DeleteResult<T, I, ()> {
    let mut receipts = [
        Some(Box::pin(
            transaction.issue_cleanup(ACCOUNT_DELETE_SETTINGS_SQL, subject.into()),
        )),
        Some(Box::pin(
            transaction.issue_cleanup(ACCOUNT_DELETE_TICKETS_SQL, subject.into()),
        )),
        Some(Box::pin(
            transaction.issue_cleanup(ACCOUNT_DELETE_ALLOWLIST_SQL, subject.into()),
        )),
    ];
    let phases = [
        AccountDeletionPhase::DeleteSettings,
        AccountDeletionPhase::DeleteTickets,
        AccountDeletionPhase::DeleteAllowlist,
    ];
    let mut first_error = None;
    let mut sequences = [None; 3];
    let mut incoherent = false;
    poll_fn(|context| {
        // retain all already-issued transaction work through settlement, even after rejection
        for (index, receipt) in receipts.iter_mut().enumerate() {
            if let Some(future) = receipt
                && let Poll::Ready(completed) = Pin::as_mut(future).poll(context)
            {
                *receipt = None;
                // reject a broken owner sequence rather than pretending its poll order is source order
                if sequences.contains(&Some(completed.sequence)) {
                    incoherent = true;
                }
                sequences[index] = Some(completed.sequence);
                if let Err(error) = completed.outcome
                    && first_error
                        .as_ref()
                        .is_none_or(|(sequence, _)| completed.sequence < *sequence)
                {
                    first_error = Some((
                        completed.sequence,
                        AccountDeletionFailure::Sql(phases[index], error),
                    ));
                }
            }
        }
        // source residual work is consumed before commit/rollback or external identity deletion
        if receipts.iter().all(Option::is_none) {
            if incoherent {
                return Poll::Ready(Err(AccountDeletionFailure::IncoherentCleanupOrder));
            }
            Poll::Ready(first_error.take().map_or(Ok(()), |(_, error)| Err(error)))
        } else {
            Poll::Pending
        }
    })
    .await
}

/// Complete the shared identifying-data deletion within the caller's one transaction.
async fn delete_app_data<T: AccountDeletionTransaction, I>(
    transaction: &mut T,
    subject: &str,
    mode: AccountDeletionMode,
    configured_lifetime_seconds: Option<&str>,
) -> DeleteResult<T, I, ()> {
    let digest = transaction
        .subject_digest(subject)
        .map_err(AccountDeletionFailure::SubjectDigest)?
        .ok_or(AccountDeletionFailure::UnconfiguredRevocation)?;
    let (first, second) = subject_authorization_lock_keys(&digest);
    execute(
        transaction,
        AccountDeletionPhase::SubjectLock,
        ACQUIRE_SUBJECT_AUTHORIZATION_LOCK,
        &[
            AccountDeletionBind::Int4(first),
            AccountDeletionBind::Int4(second),
        ],
    )
    .await?;
    let (generation, enrollments) = lock_policy(transaction, subject).await?;
    // administrator data cleanup deliberately has no billing acknowledgement gate
    if matches!(
        mode,
        AccountDeletionMode::UserAccount {
            continuing_billing_acknowledged: false
        }
    ) && requires_continuing_billing_acknowledgement(transaction, subject)
        .await
        .map_err(AccountDeletionFailure::Billing)?
    {
        return Err(AccountDeletionFailure::BillingAcknowledgementRequired);
    }
    let now = transaction.source_now_millis();
    revoke_tokens(
        transaction,
        subject,
        now,
        configured_lifetime_seconds,
        RevocationWriteScope::CallerTransaction,
    )
    .await
    .map_err(AccountDeletionFailure::Revocation)?;
    detach_supporter_customer(transaction, subject)
        .await
        .map_err(AccountDeletionFailure::Billing)?;
    anonymize(transaction, subject, generation, &enrollments).await?;
    cleanup(transaction, subject).await
}

/// Run one source managed deletion after the existing route authorization/confirmation.
/// No automatic transaction or provider retry is introduced.
pub async fn delete_account<D: AccountDeletionDatabase, I: AccountDeletionIdentity>(
    database: &mut D,
    identity: &mut I,
    subject: &str,
    mode: AccountDeletionMode,
    configured_lifetime_seconds: Option<&str>,
) -> Result<AccountDeletionComplete, AccountDeletionError<DbError<D::Transaction>, I::Error>> {
    let mut effect = AccountIdentityDeletion::NotAttempted;
    let mut transaction = database
        .begin()
        .await
        .map_err(|error| AccountDeletionError {
            failure: AccountDeletionFailure::Begin(error),
            identity: effect,
            rollback_failure: None,
            retirement_failure: None,
        })?;
    let callback = async {
        delete_app_data(&mut transaction, subject, mode, configured_lifetime_seconds).await?;
        // only the verified self-deletion route removes Auth0 identity after all SQL effects
        if matches!(mode, AccountDeletionMode::UserAccount { .. }) {
            effect = AccountIdentityDeletion::AttemptedUnconfirmed;
            identity
                .delete_auth0_user(subject)
                .await
                .map_err(AccountDeletionFailure::Identity)?;
            effect = AccountIdentityDeletion::Complete;
        }
        Ok(())
    }
    .await;
    // a failed callback rolls back; a failed rollback retires connection custody
    if let Err(failure) = callback {
        let (rollback_failure, retirement_failure) =
            if let Err(error) = transaction.rollback().await {
                // retain both failures rather than treating a failed retirement as settled
                (
                    Some(error),
                    transaction.discard_failed_rollback().await.err(),
                )
            } else {
                (None, None)
            };
        return Err(AccountDeletionError {
            failure,
            identity: effect,
            rollback_failure,
            retirement_failure,
        });
    }
    // a failed commit is never blindly rolled back or retried after external identity deletion
    if let Err(error) = transaction.commit().await {
        let retirement_failure = transaction.discard_failed_commit().await.err();
        return Err(AccountDeletionError {
            failure: AccountDeletionFailure::Commit(error),
            identity: effect,
            rollback_failure: None,
            retirement_failure,
        });
    }
    Ok(AccountDeletionComplete { identity: effect })
}

#[cfg(test)]
#[path = "account_deletion_service_tests.rs"]
pub(crate) mod tests;
