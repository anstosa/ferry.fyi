//! Retained source transaction for immutable supporter customer admission.

use std::future::Future;

use super::{
    account_deletion_supporter_sql::ACCOUNT_BILLING_CUSTOMER_LOCK_SQL,
    admin_session_revocation_sql::{
        ACQUIRE_SUBJECT_AUTHORIZATION_LOCK, READ_BY_SUBJECT_HASH_FOR_UPDATE,
    },
    supporter_runtime_read::RuntimeCustomer,
};
use crate::http::application_revocation::{
    RevocationReadEffects, RevocationScope, subject_authorization_lock_keys, token_is_revoked,
};

/// Insert the complete model defaults and one model-managed timestamp pair.
pub const SUPPORTER_CUSTOMER_INSERT_SQL: &str = r#"INSERT INTO "SupporterCustomers" ("adsEnabled","id","runtimeProjectionGeneration","subject","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6) RETURNING "adsEnabled","detachedAt","id","runtimeProjectionGeneration","subject","createdAt","updatedAt";"#;
/// The caller-transaction revocation scope selects the accepted locking read.
pub const SUPPORTER_CUSTOMER_REVOCATION_LOCK_SQL: &str = READ_BY_SUBJECT_HASH_FOR_UPDATE;

/// Exact typed values supplied to the new-customer insert.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterCustomerCreateBind {
    pub ads_enabled: bool,
    pub id: String,
    pub runtime_projection_generation: i64,
    pub subject: String,
    pub created_at_millis: i64,
    pub updated_at_millis: i64,
}

/// Full existing or returned customer projection required by source validation.
pub struct SupporterAdmissionCustomer {
    pub ads_enabled: bool,
    pub detached_at_millis: Option<i64>,
    pub id: String,
    pub runtime_projection_generation: i64,
    pub subject: Option<String>,
}

/// One managed transaction with the accepted revocation and customer SQL owners.
pub trait SupporterCustomerAdmissionTransaction:
    RevocationReadEffects<Error = Self::TransactionError> + Send
{
    type TransactionError: Send;

    /// Acquire the subject-scoped advisory lock before either revocation read.
    fn acquire_subject_lock(
        &mut self,
        sql: &'static str,
        first_key: i32,
        second_key: i32,
    ) -> impl Future<Output = Result<(), Self::TransactionError>> + Send;

    /// Sample each explicit source `new Date()` at its original call site.
    fn source_now_millis(&mut self) -> i64;

    /// Lock the unique current customer mapping without creating one.
    fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<SupporterAdmissionCustomer>, Self::TransactionError>>
    + Send
    + 'a;

    /// Generate the source-compatible random UUID before model timestamp allocation.
    fn random_uuid_v4(&mut self) -> String;

    /// Sample the one Sequelize model timestamp used by both timestamp columns.
    fn model_timestamp_millis(&mut self) -> i64;

    /// Insert one exact customer row and decode its returned model projection.
    fn insert_customer(
        &mut self,
        sql: &'static str,
        bind: SupporterCustomerCreateBind,
    ) -> impl Future<Output = Result<SupporterAdmissionCustomer, Self::TransactionError>> + Send;

    /// Commit the callback result exactly once.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::TransactionError>> + Send;

    /// Retire an ambiguous failed commit without issuing a blind rollback.
    fn discard_failed_commit(
        &mut self,
    ) -> impl Future<Output = Result<(), Self::TransactionError>> + Send;

    /// Roll back one failure before commit.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::TransactionError>> + Send;

    /// Retire unusable state after rollback itself fails.
    fn discard_failed_rollback(
        &mut self,
    ) -> impl Future<Output = Result<(), Self::TransactionError>> + Send;
}

/// Start one non-retrying managed transaction.
pub trait SupporterCustomerAdmissionDatabase: Send {
    type Error: Send;
    type Transaction: SupporterCustomerAdmissionTransaction<TransactionError = Self::Error>;

    /// Begin one new transaction; the owner must not retry a failed begin.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// Retire any connection state associated with a failed begin.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Name the original source failure independently of transaction cleanup state.
#[derive(Debug, PartialEq)]
pub enum SupporterCustomerAdmissionFailure<E> {
    Begin(E),
    SubjectDigest(E),
    UnconfiguredRevocation,
    SubjectLock(E),
    FirstRevocation(E),
    CustomerRead(E),
    CustomerInsert(E),
    IncoherentCustomer,
    Unauthorized,
    SecondRevocation(E),
    Commit(E),
}

/// Retain whether the transaction reached a certain terminal.
#[derive(Debug, PartialEq)]
pub enum SupporterCustomerTransactionTerminal<E> {
    StartFailed {
        retirement_error: Option<E>,
    },
    RolledBack,
    RollbackUncertain {
        rollback_error: E,
        retirement_error: Option<E>,
    },
    CommitUncertain {
        retirement_error: Option<E>,
    },
}

/// Preserve both the triggering failure and cleanup/retirement uncertainty.
#[derive(Debug, PartialEq)]
pub struct SupporterCustomerAdmissionError<E> {
    pub failure: SupporterCustomerAdmissionFailure<E>,
    pub terminal: SupporterCustomerTransactionTerminal<E>,
}

/// Validate the linked row before its private fields are narrowed for the API.
fn customer_projection(
    customer: SupporterAdmissionCustomer,
    subject: &str,
) -> Option<RuntimeCustomer> {
    // schema and source guarantees require one attached row for this subject
    if customer.subject.as_deref() != Some(subject)
        || customer.detached_at_millis.is_some()
        || customer.id.is_empty()
        || customer.runtime_projection_generation < 0
    {
        return None;
    }
    Some(RuntimeCustomer {
        id: customer.id,
        ads_enabled: customer.ads_enabled,
        generation: customer.runtime_projection_generation,
    })
}

/// Execute only the source callback body while leaving terminal ownership to the caller.
async fn admit_in_transaction<T: SupporterCustomerAdmissionTransaction>(
    transaction: &mut T,
    subject: &str,
    issued_at_seconds: f64,
) -> Result<RuntimeCustomer, SupporterCustomerAdmissionFailure<T::TransactionError>> {
    let digest = transaction
        .subject_digest(subject)
        .map_err(SupporterCustomerAdmissionFailure::SubjectDigest)?
        .ok_or(SupporterCustomerAdmissionFailure::UnconfiguredRevocation)?;
    let (first_key, second_key) = subject_authorization_lock_keys(&digest);
    transaction
        .acquire_subject_lock(ACQUIRE_SUBJECT_AUTHORIZATION_LOCK, first_key, second_key)
        .await
        .map_err(SupporterCustomerAdmissionFailure::SubjectLock)?;
    let first_now = transaction.source_now_millis();
    // the caller transaction suppresses cleanup and locks the revocation row
    if token_is_revoked(
        transaction,
        subject,
        issued_at_seconds,
        first_now,
        RevocationScope::CallerTransaction { lock: true },
    )
    .await
    .map_err(SupporterCustomerAdmissionFailure::FirstRevocation)?
    {
        return Err(SupporterCustomerAdmissionFailure::Unauthorized);
    }
    let customer = transaction
        .lock_customer(ACCOUNT_BILLING_CUSTOMER_LOCK_SQL, subject)
        .await
        .map_err(SupporterCustomerAdmissionFailure::CustomerRead)?;
    // allocate only when the locked unique lookup is absent
    let customer = match customer {
        Some(customer) => customer,
        None => {
            let id = transaction.random_uuid_v4();
            let model_timestamp_millis = transaction.model_timestamp_millis();
            let bind = SupporterCustomerCreateBind {
                ads_enabled: false,
                id,
                runtime_projection_generation: 0,
                subject: subject.to_owned(),
                created_at_millis: model_timestamp_millis,
                updated_at_millis: model_timestamp_millis,
            };
            let expected_id = bind.id.clone();
            let customer = transaction
                .insert_customer(SUPPORTER_CUSTOMER_INSERT_SQL, bind)
                .await
                .map_err(SupporterCustomerAdmissionFailure::CustomerInsert)?;
            // the returned instance must be the exact row just requested
            if customer.id != expected_id
                || customer.ads_enabled
                || customer.runtime_projection_generation != 0
            {
                return Err(SupporterCustomerAdmissionFailure::IncoherentCustomer);
            }
            customer
        }
    };
    let customer = customer_projection(customer, subject)
        .ok_or(SupporterCustomerAdmissionFailure::IncoherentCustomer)?;
    let second_now = transaction.source_now_millis();
    // the source repeats the locked revocation read after customer lookup or allocation
    if token_is_revoked(
        transaction,
        subject,
        issued_at_seconds,
        second_now,
        RevocationScope::CallerTransaction { lock: true },
    )
    .await
    .map_err(SupporterCustomerAdmissionFailure::SecondRevocation)?
    {
        return Err(SupporterCustomerAdmissionFailure::Unauthorized);
    }
    Ok(customer)
}

/// Run one admitted transaction with no automatic replay and explicit uncertain terminals.
pub async fn admit_supporter_customer<D: SupporterCustomerAdmissionDatabase>(
    database: &mut D,
    subject: &str,
    issued_at_seconds: f64,
) -> Result<RuntimeCustomer, SupporterCustomerAdmissionError<D::Error>> {
    // retain failed-begin retirement without starting another transaction
    let mut transaction = match database.begin().await {
        Ok(transaction) => transaction,
        Err(error) => {
            let retirement_error = database.discard_failed_begin().await.err();
            return Err(SupporterCustomerAdmissionError {
                failure: SupporterCustomerAdmissionFailure::Begin(error),
                terminal: SupporterCustomerTransactionTerminal::StartFailed { retirement_error },
            });
        }
    };
    // every callback failure reaches rollback before it becomes observable
    let customer = match admit_in_transaction(&mut transaction, subject, issued_at_seconds).await {
        Ok(customer) => customer,
        Err(failure) => {
            // distinguish a certain rollback from an unusable connection
            let terminal = match transaction.rollback().await {
                Ok(()) => SupporterCustomerTransactionTerminal::RolledBack,
                Err(rollback_error) => {
                    let retirement_error = transaction.discard_failed_rollback().await.err();
                    SupporterCustomerTransactionTerminal::RollbackUncertain {
                        rollback_error,
                        retirement_error,
                    }
                }
            };
            return Err(SupporterCustomerAdmissionError { failure, terminal });
        }
    };
    // a failed commit is ambiguous and must never be retried or blindly rolled back
    if let Err(error) = transaction.commit().await {
        let retirement_error = transaction.discard_failed_commit().await.err();
        return Err(SupporterCustomerAdmissionError {
            failure: SupporterCustomerAdmissionFailure::Commit(error),
            terminal: SupporterCustomerTransactionTerminal::CommitUncertain { retirement_error },
        });
    }
    Ok(customer)
}

/// Retain terminal transaction evidence independently from the response observer.
pub trait SupporterCustomerAdmissionTerminalSink<E>: Send + 'static {
    /// Publish the complete result before it becomes observable to a request.
    fn retain_terminal(
        &mut self,
        result: &Result<RuntimeCustomer, SupporterCustomerAdmissionError<E>>,
    );
}

/// Runtime custody for one source admission task.
pub trait SupporterCustomerAdmissionTaskOwner: Sync {
    type Database: SupporterCustomerAdmissionDatabase + 'static;
    type Receipt: Future<
            Output = Result<
                RuntimeCustomer,
                SupporterCustomerAdmissionError<
                    <Self::Database as SupporterCustomerAdmissionDatabase>::Error,
                >,
            >,
        > + Send;
    type TerminalSink: SupporterCustomerAdmissionTerminalSink<
        <Self::Database as SupporterCustomerAdmissionDatabase>::Error,
    >;

    /// Obtain an inert database capability before the task is admitted.
    fn database(&self) -> Self::Database;

    /// Reserve a terminal evidence owner for this exact subject.
    fn terminal_sink(&self, subject: &str) -> Self::TerminalSink;

    /// Admit owned work before returning its observer; dropping the observer cannot cancel it.
    fn issue(
        &self,
        task: impl Future<
            Output = Result<
                RuntimeCustomer,
                SupporterCustomerAdmissionError<
                    <Self::Database as SupporterCustomerAdmissionDatabase>::Error,
                >,
            >,
        > + Send
        + 'static,
    ) -> Self::Receipt;
}

/// Application owner that supplies the future private-status admission port.
pub struct SupporterCustomerAdmissionApplication<O> {
    owner: O,
}

impl<O: SupporterCustomerAdmissionTaskOwner> SupporterCustomerAdmissionApplication<O> {
    /// Hold one physical owner without opening a transaction.
    pub fn new(owner: O) -> Self {
        Self { owner }
    }

    /// Transfer the complete source transaction into retained runtime custody.
    pub fn start(&self, subject: String, issued_at_seconds: f64) -> O::Receipt {
        let mut database = self.owner.database();
        let mut terminal = self.owner.terminal_sink(&subject);
        self.owner.issue(async move {
            let result = admit_supporter_customer(&mut database, &subject, issued_at_seconds).await;
            // publish terminal evidence before resolving the response observer
            terminal.retain_terminal(&result);
            result
        })
    }
}

#[cfg(test)]
#[path = "supporter_customer_admission_tests.rs"]
mod tests;
