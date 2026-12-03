//! Read native config with one database clock and two independently owned effects.

use std::{
    future::{Future, poll_fn},
    pin::pin,
    task::Poll,
};

use super::{
    native_access::{AuthorizedNativeAccess, NativeAccessOperation},
    native_config_task_receipt::StartedNativeConfigReceipt,
    native_policy_service_adapter::CommittedNativeBootstrapPolicy,
};
use crate::persistence::automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds;

/// The config wire clock must be nonnegative and representable by the source Date.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeConfigClock(EnrollmentCleanupDateMilliseconds);

impl NativeConfigClock {
    /// Admit only a database epoch-millisecond value that can be published.
    pub const fn from_epoch_ms(value: i64) -> Option<Self> {
        // database time feeds both safe unsigned wire output and a TypeScript Date
        if value < 0 {
            return None;
        }
        match EnrollmentCleanupDateMilliseconds::new(value) {
            Some(time) => Some(Self(time)),
            None => None,
        }
    }

    /// Borrow the clock for both the loader and the policy transaction.
    pub const fn time(self) -> EnrollmentCleanupDateMilliseconds {
        self.0
    }
}

/// Issued reads must remain owned by their executor after a response drops a receipt.
pub trait NativeConfigServiceReadEffects {
    type ImmutableConfig: Send + 'static;
    type Error: Send + 'static;

    /// Read the one source database clock before starting either sibling.
    fn read_database_now(
        &self,
    ) -> impl Future<Output = Result<NativeConfigClock, Self::Error>> + Send;

    /// Start the latest active immutable configuration lookup and return its receipt.
    fn start_terminal_config(
        &self,
        clock: NativeConfigClock,
    ) -> Result<StartedNativeConfigReceipt<Self::ImmutableConfig, Self::Error>, Self::Error>;

    /// Start the same-clock scoped policy transaction and keep its outcome owned.
    fn start_bootstrap_policy(
        &self,
        authorization: AuthorizedNativeAccess,
        clock: NativeConfigClock,
    ) -> Result<StartedNativeConfigReceipt<CommittedNativeBootstrapPolicy, Self::Error>, Self::Error>;
}

/// Keep the successful snapshot and the committed policy bound to the same time.
pub struct NativeConfigServiceReads<T> {
    pub server_clock: NativeConfigClock,
    pub config: T,
    pub policy: CommittedNativeBootstrapPolicy,
}

/// Expose only the failed phase, never provider or database diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeConfigServiceReadFailure {
    WrongOperation,
    DatabaseClock,
    TerminalConfig,
    BootstrapPolicy,
}

/// Start both exact config siblings after the clock and the authorized Config capability.
pub async fn read_native_config_service_inputs<F: NativeConfigServiceReadEffects>(
    effects: &F,
    authorization: AuthorizedNativeAccess,
) -> Result<NativeConfigServiceReads<F::ImmutableConfig>, NativeConfigServiceReadFailure> {
    // no other native capability may read a config clock or start either store
    if authorization.operation() != NativeAccessOperation::Config {
        return Err(NativeConfigServiceReadFailure::WrongOperation);
    }
    let clock = effects
        .read_database_now()
        .await
        .map_err(|_| NativeConfigServiceReadFailure::DatabaseClock)?;
    let terminal = effects.start_terminal_config(clock);
    let policy = effects.start_bootstrap_policy(authorization, clock);
    let (config, policy) = join_config_receipts(
        async { terminal.map_err(|_| ())?.await.map_err(|_| ()) },
        async { policy.map_err(|_| ())?.await.map_err(|_| ()) },
    )
    .await?;
    Ok(NativeConfigServiceReads {
        server_clock: clock,
        config,
        policy,
    })
}

/// Poll both started receipts; failures may release the HTTP waiter but not their owners.
async fn join_config_receipts<T, U, E>(
    terminal: impl Future<Output = Result<T, E>>,
    policy: impl Future<Output = Result<U, E>>,
) -> Result<(T, U), NativeConfigServiceReadFailure> {
    let mut terminal = pin!(terminal);
    let mut policy = pin!(policy);
    let mut terminal_value = None;
    let mut policy_value = None;
    poll_fn(|context| {
        let mut failure = None;
        // never poll a ready receipt again
        if terminal_value.is_none() {
            match terminal.as_mut().poll(context) {
                Poll::Ready(Ok(config)) => terminal_value = Some(config),
                Poll::Ready(Err(_)) => {
                    failure = Some(NativeConfigServiceReadFailure::TerminalConfig)
                }
                Poll::Pending => {}
            }
        }
        // even an already-failed terminal receipt cannot skip the policy poll
        if policy_value.is_none() {
            match policy.as_mut().poll(context) {
                Poll::Ready(Ok(config)) => policy_value = Some(config),
                Poll::Ready(Err(_)) => {
                    failure.get_or_insert(NativeConfigServiceReadFailure::BootstrapPolicy);
                }
                Poll::Pending => {}
            }
        }
        // a single failure rejects the source Promise.all immediately
        if let Some(failure) = failure {
            return Poll::Ready(Err(failure));
        }
        match (&mut terminal_value, &mut policy_value) {
            (terminal @ Some(_), policy @ Some(_)) => Poll::Ready(Ok((
                terminal.take().expect("ready terminal receipt has a value"),
                policy.take().expect("ready policy receipt has a value"),
            ))),
            _ => Poll::Pending,
        }
    })
    .await
}

#[cfg(test)]
#[path = "native_config_service_reads_tests.rs"]
mod tests;
