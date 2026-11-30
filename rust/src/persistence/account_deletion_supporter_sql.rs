//! Held billing acknowledgement and customer detachment in the caller's account transaction.

use std::future::Future;

/// Lock the existing unique subject mapping without creating billing identity.
pub const ACCOUNT_BILLING_CUSTOMER_LOCK_SQL: &str = r#"SELECT "adsEnabled", "detachedAt", "id", "runtimeProjectionGeneration", "subject", "createdAt", "updatedAt" FROM "SupporterCustomers" AS "SupporterCustomer" WHERE "SupporterCustomer"."subject" = $1 FOR UPDATE;"#;
/// Lock all reconciliation work in the source's project/environment order.
pub const ACCOUNT_BILLING_WORK_LOCK_SQL: &str = r#"SELECT "attemptCount", "claimedGeneration", "completedAt", "completedGeneration", "customerId", "environment", "errorCode", "leaseExpiresAt", "leaseToken", "nextAttemptAt", "providerProjectKey", "requestedAt", "requestedGeneration", "startedAt", "state", "createdAt", "updatedAt" FROM "SupporterReconcileWorks" AS "SupporterReconcileWork" WHERE "SupporterReconcileWork"."customerId" = $1 ORDER BY "SupporterReconcileWork"."providerProjectKey" ASC, "SupporterReconcileWork"."environment" ASC FOR UPDATE;"#;
/// Lock all subscription rows in the source's project/subscription order.
pub const ACCOUNT_BILLING_SUBSCRIPTION_LOCK_SQL: &str = r#"SELECT "billingIssueAt", "currentPeriodEndsAt", "customerId", "environment", "lifecycleState", "planInterval", "productIdentifier", "providerProjectKey", "providerSubscriptionId", "providerUpdatedAt", "refundedAt", "revokedAt", "startsAt", "store", "willRenew", "createdAt", "updatedAt" FROM "SupporterSubscriptions" AS "SupporterSubscription" WHERE "SupporterSubscription"."customerId" = $1 ORDER BY "SupporterSubscription"."providerProjectKey" ASC, "SupporterSubscription"."providerSubscriptionId" ASC FOR UPDATE;"#;
/// Detach only the locked customer row, advancing its exact PostgreSQL BIGINT generation.
pub const ACCOUNT_BILLING_DETACH_SQL: &str = r#"UPDATE "SupporterCustomers" SET "detachedAt"=$1,"runtimeProjectionGeneration"=$2,"subject"=$3,"updatedAt"=$4 WHERE "id" = $5"#;

/// The actual linked customer identity and precise BIGINT projection.
pub struct AccountBillingCustomer {
    pub id: String,
    pub subject: Option<String>,
    pub detached_at_millis: Option<i64>,
    pub runtime_projection_generation: i64,
}

/// Retain the work state without narrowing the source non-idle predicate.
pub struct AccountBillingWork {
    pub customer_id: String,
    pub state: String,
}

/// Retain only the subscription facts read by the acknowledgement guard.
pub struct AccountBillingSubscription {
    pub customer_id: String,
    pub lifecycle_state: String,
    pub current_period_ends_at_millis: Option<i64>,
}

/// Bind the actual dirty model fields, including explicit null and separate model time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountBillingDetachBind {
    pub detached_at_millis: i64,
    pub runtime_projection_generation: i64,
    pub subject: Option<String>,
    pub updated_at_millis: i64,
    pub customer_id: String,
}

/// The account transaction owns all three row locks and the subsequent detachment.
pub trait AccountDeletionSupporterSqlTransport: Send {
    type Error: Send;

    /// Lock the exact current subject mapping on the caller's transaction.
    fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<AccountBillingCustomer>, Self::Error>> + Send + 'a;

    /// Return ordered work rows with their actual typed customer identity.
    fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        customer_id: &'a str,
    ) -> impl Future<Output = Result<Vec<AccountBillingWork>, Self::Error>> + Send + 'a;

    /// Return ordered subscription facts in the same transaction.
    fn lock_subscriptions<'a>(
        &'a mut self,
        sql: &'static str,
        customer_id: &'a str,
    ) -> impl Future<Output = Result<Vec<AccountBillingSubscription>, Self::Error>> + Send + 'a;

    /// Sample the source new Date() at the precise predicate or detach point.
    fn source_now_millis(&mut self) -> i64;

    /// Sample the model-managed updatedAt only for the mutation.
    fn model_timestamp_millis(&mut self) -> i64;

    /// Update the same row under its existing lock; require exactly one affected row.
    fn detach_customer<'a>(
        &'a mut self,
        sql: &'static str,
        bind: AccountBillingDetachBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a;
}

/// Distinguish driver errors and impossible row/generation state before any detach.
#[derive(Debug, PartialEq)]
pub enum AccountDeletionBillingError<E> {
    Customer(E),
    Work(E),
    Subscriptions(E),
    Detach(E),
    IncoherentRow,
    GenerationExhausted,
}

/// Validate the migration's linked-customer identity invariant on the returned row.
fn valid_customer(row: &AccountBillingCustomer, subject: &str) -> bool {
    row.subject.as_deref() == Some(subject)
        && row.detached_at_millis.is_none()
        && !row.id.is_empty()
        && row.runtime_projection_generation >= 0
}

/// Read the exact current locked customer; the unmapped branch does not create rows.
async fn current_customer<T: AccountDeletionSupporterSqlTransport>(
    transport: &mut T,
    subject: &str,
) -> Result<Option<AccountBillingCustomer>, AccountDeletionBillingError<T::Error>> {
    let row = transport
        .lock_customer(ACCOUNT_BILLING_CUSTOMER_LOCK_SQL, subject)
        .await
        .map_err(AccountDeletionBillingError::Customer)?;
    // the actual unique subject predicate and schema constraints forbid an unrelated row
    if row
        .as_ref()
        .is_some_and(|row| !valid_customer(row, subject))
    {
        return Err(AccountDeletionBillingError::IncoherentRow);
    }
    Ok(row)
}

/// Evaluate the source continuing-billing acknowledgement under all ordered locks.
pub async fn requires_continuing_billing_acknowledgement<
    T: AccountDeletionSupporterSqlTransport,
>(
    transport: &mut T,
    subject: &str,
) -> Result<bool, AccountDeletionBillingError<T::Error>> {
    // an unmapped customer never reaches either dependent query
    let Some(customer) = current_customer(transport, subject).await? else {
        return Ok(false);
    };
    let works = transport
        .lock_work(ACCOUNT_BILLING_WORK_LOCK_SQL, &customer.id)
        .await
        .map_err(AccountDeletionBillingError::Work)?;
    let subscriptions = transport
        .lock_subscriptions(ACCOUNT_BILLING_SUBSCRIPTION_LOCK_SQL, &customer.id)
        .await
        .map_err(AccountDeletionBillingError::Subscriptions)?;
    // both locks are obtained before either predicate, even for non-idle work
    if works.iter().any(|row| row.customer_id != customer.id)
        || subscriptions
            .iter()
            .any(|row| row.customer_id != customer.id)
    {
        return Err(AccountDeletionBillingError::IncoherentRow);
    }
    // any non-idle work is continuing regardless of subscription state
    if works.iter().any(|row| row.state != "idle") {
        return Ok(true);
    }
    // the source samples a fresh Date only for each active subscription with a known end
    for subscription in subscriptions {
        if matches!(
            subscription.lifecycle_state.as_str(),
            "active" | "billing-issue" | "cancelled-active" | "grace"
        ) && subscription
            .current_period_ends_at_millis
            .is_none_or(|end| end > transport.source_now_millis())
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Re-read the linked customer after revocation, then detach without erasing billing history.
pub async fn detach_supporter_customer<T: AccountDeletionSupporterSqlTransport>(
    transport: &mut T,
    subject: &str,
) -> Result<(), AccountDeletionBillingError<T::Error>> {
    // the source repeats this locked lookup even if the billing guard ran earlier
    let Some(customer) = current_customer(transport, subject).await? else {
        return Ok(());
    };
    let detached_at_millis = transport.source_now_millis();
    let runtime_projection_generation = customer
        .runtime_projection_generation
        .checked_add(1)
        .ok_or(AccountDeletionBillingError::GenerationExhausted)?;
    let bind = AccountBillingDetachBind {
        detached_at_millis,
        runtime_projection_generation,
        subject: None,
        updated_at_millis: transport.model_timestamp_millis(),
        customer_id: customer.id,
    };
    transport
        .detach_customer(ACCOUNT_BILLING_DETACH_SQL, bind)
        .await
        .map_err(AccountDeletionBillingError::Detach)
}

#[cfg(test)]
#[path = "account_deletion_supporter_sql_tests.rs"]
mod tests;
