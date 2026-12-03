//! Exact supporter ad-preference transaction and subsequent private status refresh.

use crate::contract::generated_supporter::SupporterStatus;
use crate::persistence::account_deletion_supporter_sql::ACCOUNT_BILLING_CUSTOMER_LOCK_SQL;
use crate::persistence::supporter_runtime_read::RuntimeCustomer;
use crate::persistence::supporter_status_application::{
    CustomerAdmissionError, SupporterStatusRead, SupporterStatusReadError, supporter_status,
};
use std::future::Future;

/// Update only the changed preference and exact next projection revision.
pub const SUPPORTER_PREFERENCE_UPDATE_SQL: &str = r#"UPDATE "SupporterCustomers" SET "adsEnabled"=$1,"runtimeProjectionGeneration"=$2,"updatedAt"=$3 WHERE "id" = $4"#;

#[derive(Debug, PartialEq)]
pub struct PreferenceUpdate {
    pub ads_enabled: bool,
    pub generation: i64,
    pub updated_at_millis: i64,
    pub customer_id: String,
}

/// Retain one managed preference transaction; do not replay on ambiguous failure.
pub trait SupporterPreferenceTransaction: Send {
    type Error: Send;

    /// Read the locked current mapping, not the earlier admission receipt.
    fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send + 'a;

    /// Sample the model timestamp only when the preference changes.
    fn model_timestamp_millis(&mut self) -> i64;

    /// Apply the exact dirty fields to the one locked row.
    fn update(
        &mut self,
        sql: &'static str,
        bind: PreferenceUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Commit once; no caller retries.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Retire ambiguous commit state without a blind rollback.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Roll back once on callback failure.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Retire the connection if rollback did not settle.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

pub trait SupporterPreferenceReadWrite: SupporterStatusRead {
    type Transaction: SupporterPreferenceTransaction<Error = Self::Error>;

    /// Begin the separate preference transaction after customer admission; retire failed begins.
    fn begin_preference(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;
}

#[derive(Debug, PartialEq)]
pub enum PreferenceCallbackFailure<E> {
    Lock(E),
    Unauthorized,
    GenerationExhausted,
    Update(E),
}

#[derive(Debug, PartialEq)]
pub enum PreferenceRollback<E> {
    RolledBack,
    Failed {
        rollback: E,
        retirement: Result<(), E>,
    },
}

#[derive(Debug, PartialEq)]
pub enum SupporterPreferenceFailure<E> {
    Admission(CustomerAdmissionError<E>),
    Begin(E),
    Callback {
        cause: PreferenceCallbackFailure<E>,
        terminal: PreferenceRollback<E>,
    },
    Commit {
        error: E,
        retirement: Result<(), E>,
    },
    /// Preference commit already succeeded; status refresh must not replay the write.
    StatusAfterCommit(SupporterStatusReadError<E>),
}

/// Apply the exact callback to the currently locked customer.
async fn apply_preference<T: SupporterPreferenceTransaction>(
    transaction: &mut T,
    subject: &str,
    ads_enabled: bool,
) -> Result<(), PreferenceCallbackFailure<T::Error>> {
    let customer = transaction
        .lock_customer(ACCOUNT_BILLING_CUSTOMER_LOCK_SQL, subject)
        .await
        .map_err(PreferenceCallbackFailure::Lock)?
        .ok_or(PreferenceCallbackFailure::Unauthorized)?;
    // unchanged settings do not sample model time or advance the revision
    if customer.ads_enabled != ads_enabled {
        let generation = customer
            .generation
            .checked_add(1)
            .ok_or(PreferenceCallbackFailure::GenerationExhausted)?;
        let bind = PreferenceUpdate {
            ads_enabled,
            generation,
            updated_at_millis: transaction.model_timestamp_millis(),
            customer_id: customer.id,
        };
        transaction
            .update(SUPPORTER_PREFERENCE_UPDATE_SQL, bind)
            .await
            .map_err(PreferenceCallbackFailure::Update)?;
    }
    Ok(())
}

/// Run both source admissions and one independent preference transaction.
pub async fn set_supporter_ads_enabled<T: SupporterPreferenceReadWrite>(
    transport: &mut T,
    subject: &str,
    issued_at_seconds: f64,
    ads_enabled: bool,
) -> Result<SupporterStatus, SupporterPreferenceFailure<T::Error>> {
    transport
        .admitted_customer(subject, issued_at_seconds)
        .await
        .map_err(SupporterPreferenceFailure::Admission)?;
    let mut transaction = transport
        .begin_preference()
        .await
        .map_err(SupporterPreferenceFailure::Begin)?;
    // preserve the failure terminal independently from the callback error
    if let Err(cause) = apply_preference(&mut transaction, subject, ads_enabled).await {
        let terminal = match transaction.rollback().await {
            Ok(()) => PreferenceRollback::RolledBack,
            Err(rollback) => PreferenceRollback::Failed {
                rollback,
                retirement: transaction.discard_failed_rollback().await,
            },
        };
        return Err(SupporterPreferenceFailure::Callback { cause, terminal });
    }
    // never assume a failed commit rolled back
    if let Err(error) = transaction.commit().await {
        let retirement = transaction.discard_failed_commit().await;
        return Err(SupporterPreferenceFailure::Commit { error, retirement });
    }
    drop(transaction);
    supporter_status(transport, subject, issued_at_seconds)
        .await
        .map_err(SupporterPreferenceFailure::StatusAfterCommit)
}

/// Retain the terminal result before allowing a request observer to disappear.
pub trait SupporterPreferenceTerminal<E>: Send {
    /// Observe the actual local terminal state; no external request is performed.
    fn retain_terminal(&mut self, result: &Result<SupporterStatus, SupporterPreferenceFailure<E>>);
}

/// Admit one owned preference task into runtime custody, not into the response future.
pub trait SupporterPreferenceTaskOwner {
    type Transport: SupporterPreferenceReadWrite + 'static;
    type Terminal: SupporterPreferenceTerminal<<Self::Transport as crate::persistence::supporter_runtime_read::SupporterRuntimeRead>::Error> + 'static;
    type Receipt: Future<Output = Result<SupporterStatus, SupporterPreferenceFailure<<Self::Transport as crate::persistence::supporter_runtime_read::SupporterRuntimeRead>::Error>>> + Send;

    /// Obtain the held transport without performing any effects.
    fn transport(&self) -> Self::Transport;

    /// Reserve a terminal sink independent of the response receipt.
    fn terminal(&self, subject: &str) -> Self::Terminal;

    /// Start and retain owned work until terminal even when its response observer is dropped.
    fn issue(
        &self,
        operation: impl Future<Output = Result<SupporterStatus, SupporterPreferenceFailure<<Self::Transport as crate::persistence::supporter_runtime_read::SupporterRuntimeRead>::Error>>> + Send + 'static,
    ) -> Self::Receipt;
}

/// Transfer a verified preference request into retained custody.
pub fn start_supporter_ads_preference<O: SupporterPreferenceTaskOwner>(
    owner: &O,
    subject: String,
    issued_at_seconds: f64,
    ads_enabled: bool,
) -> O::Receipt {
    let mut transport = owner.transport();
    let mut terminal = owner.terminal(&subject);
    owner.issue(async move {
        let result =
            set_supporter_ads_enabled(&mut transport, &subject, issued_at_seconds, ads_enabled)
                .await;
        terminal.retain_terminal(&result);
        result
    })
}

#[cfg(test)]
#[path = "supporter_preference_application_tests.rs"]
mod tests;
