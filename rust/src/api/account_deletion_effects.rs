//! Connect the authenticated account-deletion route to retained actual source work.

use std::future::Future;

use super::user_delete::{
    AccountDeletionResult, AccountDeletionStatus, UserDeleteEffectOutcome, UserDeleteEffects,
};
use crate::persistence::{
    account_deletion_service::{
        AccountDeletionComplete, AccountDeletionDatabase, AccountDeletionError,
        AccountDeletionFailure, AccountDeletionIdentity, AccountDeletionMode, delete_account,
    },
    account_deletion_supporter_sql::AccountDeletionSupporterSqlTransport,
};

type DatabaseError<D> =
    <<D as AccountDeletionDatabase>::Transaction as AccountDeletionSupporterSqlTransport>::Error;
type DeletionResult<O> = Result<
    AccountDeletionComplete,
    AccountDeletionError<
        DatabaseError<<O as AccountDeletionTaskOwner>::Database>,
        <<O as AccountDeletionTaskOwner>::Identity as AccountDeletionIdentity>::Error,
    >,
>;

/// Independent terminal evidence sink bound to the admitted operation, not its response.
pub trait AccountDeletionTerminalSink<D, I>: Send + 'static {
    /// Retain the terminal database/identity state and any cleanup/retirement uncertainty.
    /// Implementations must retain the private evidence under the admitted operation identity.
    fn retain_terminal(
        &mut self,
        result: &Result<AccountDeletionComplete, AccountDeletionError<D, I>>,
    );
}

/// Runtime ownership of one admitted account-deletion task, independent of HTTP cancellation.
pub trait AccountDeletionTaskOwner: Sync {
    type Database: AccountDeletionDatabase + 'static;
    type Identity: AccountDeletionIdentity + 'static;
    type Receipt: Future<Output = DeletionResult<Self>> + Send;
    type TerminalSink: AccountDeletionTerminalSink<
            DatabaseError<Self::Database>,
            <Self::Identity as AccountDeletionIdentity>::Error,
        >;

    /// Reserve an independent terminal evidence owner before the operation is admitted.
    fn terminal_sink(&self, subject: &str, mode: AccountDeletionMode) -> Self::TerminalSink;

    /// Obtain a driver capability without performing account effects yet.
    fn database(&self) -> Self::Database;

    /// Obtain the existing provider identity capability without issuing a request.
    fn identity(&self) -> Self::Identity;

    /// Read the process's configured token lifetime for the shared revocation owner.
    fn configured_lifetime_seconds(&self) -> Option<String>;

    /// Admit actual owned work before returning the observer.
    /// Retain the terminal database/identity outcome, including ambiguity, even if the
    /// response observer disappears. The held physical runtime must not cancel or replay it.
    fn issue(
        &self,
        operation: impl Future<Output = DeletionResult<Self>> + Send + 'static,
    ) -> Self::Receipt;
}

/// One application owner for self-deletion and separately authorized administrator data cleanup.
pub struct AccountDeletionApplication<O> {
    owner: O,
}

impl<O: AccountDeletionTaskOwner> AccountDeletionApplication<O> {
    /// Retain the actual task owner without selecting a physical runtime or provider.
    pub fn new(owner: O) -> Self {
        Self { owner }
    }

    /// Transfer one source-authorized operation into retained custody.
    fn start(&self, subject: String, mode: AccountDeletionMode) -> O::Receipt {
        let mut database = self.owner.database();
        let mut identity = self.owner.identity();
        let configured_lifetime_seconds = self.owner.configured_lifetime_seconds();
        let mut terminal = self.owner.terminal_sink(&subject, mode);
        self.owner.issue(async move {
            let result = delete_account(
                &mut database,
                &mut identity,
                &subject,
                mode,
                configured_lifetime_seconds.as_deref(),
            )
            .await;
            // publish terminal evidence before the result becomes observable to the route
            terminal.retain_terminal(&result);
            result
        })
    }

    /// Start owner-authorized, typed-confirmed data-only deletion, retaining Auth0.
    pub fn start_owner_data_delete(&self, subject: String) -> O::Receipt {
        self.start(subject, AccountDeletionMode::OwnerDataOnly)
    }
}

impl<O: AccountDeletionTaskOwner> UserDeleteEffects for AccountDeletionApplication<O> {
    /// Only the verified user from the existing confirmation route selects self deletion.
    fn delete_account<'effect>(
        &'effect self,
        subject: &'effect str,
        continuing_billing_acknowledged: bool,
    ) -> impl Future<Output = UserDeleteEffectOutcome> + Send + 'effect {
        let receipt = self.start(
            subject.to_owned(),
            AccountDeletionMode::UserAccount {
                continuing_billing_acknowledged,
            },
        );
        async move {
            match receipt.await {
                Ok(_) => UserDeleteEffectOutcome::Complete(AccountDeletionResult {
                    status: AccountDeletionStatus::Complete,
                }),
                Err(error)
                    if matches!(
                        error.failure,
                        AccountDeletionFailure::BillingAcknowledgementRequired
                    ) =>
                {
                    // internal cleanup and ambiguity evidence remains retained by the owner
                    UserDeleteEffectOutcome::ContinuingBillingAcknowledgementRequired
                }
                Err(_) => UserDeleteEffectOutcome::Failed,
            }
        }
    }
}

#[cfg(test)]
#[path = "account_deletion_effects_tests.rs"]
mod tests;
