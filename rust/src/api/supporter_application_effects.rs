//! connect reviewed supporter source owners to the authenticated API effect traits.

use std::future::Future;

use super::{supporter_preferences, supporter_status_route};
use crate::{
    contract::generated_supporter as canonical,
    persistence::{
        supporter_preference_application::{
            PreferenceCallbackFailure, SupporterPreferenceFailure, SupporterPreferenceTaskOwner,
            start_supporter_ads_preference,
        },
        supporter_reconcile_application::{
            SupporterReconcileFailure, SupporterReconcileTaskOwner, start_supporter_reconcile,
        },
        supporter_runtime_read::SupporterRuntimeRead,
        supporter_status_application::{
            CustomerAdmissionError, SupporterStatusRead, SupporterStatusReadError, supporter_status,
        },
    },
};

type StatusReadError<O> = SupporterStatusReadError<
    <<O as SupporterStatusTaskOwner>::Transport as SupporterRuntimeRead>::Error,
>;

/// retain a private status terminal independently from the response observer.
pub trait SupporterStatusTerminal<E>: Send + 'static {
    /// record the actual source result before it becomes observable to HTTP.
    fn retain_terminal(
        &mut self,
        result: &Result<canonical::SupporterStatus, SupporterStatusReadError<E>>,
    );
}

/// runtime custody for one actual supporter status read.
pub trait SupporterStatusTaskOwner: Sync {
    type Transport: SupporterStatusRead + 'static;
    type Terminal: SupporterStatusTerminal<<Self::Transport as SupporterRuntimeRead>::Error>;
    type Receipt: Future<Output = Result<canonical::SupporterStatus, StatusReadError<Self>>> + Send;

    /// obtain a held source transport without opening a connection.
    fn transport(&self) -> Self::Transport;

    /// reserve terminal evidence before admitting work.
    fn terminal(&self, subject: &str) -> Self::Terminal;

    /// admit owned work that survives a dropped response observer.
    fn issue(
        &self,
        operation: impl Future<Output = Result<canonical::SupporterStatus, StatusReadError<Self>>>
        + Send
        + 'static,
    ) -> Self::Receipt;
}

/// one inert composition of all three actual supported application owners.
pub struct SupporterApplicationEffects<S, P, R> {
    status: S,
    preference: P,
    reconcile: R,
}

impl<S, P, R> SupporterApplicationEffects<S, P, R> {
    /// retain physical capabilities without performing any effect.
    pub const fn new(status: S, preference: P, reconcile: R) -> Self {
        Self {
            status,
            preference,
            reconcile,
        }
    }

    /// transfer one private status read into retained runtime custody.
    fn start_status(&self, subject: String, issued_at_seconds: f64) -> S::Receipt
    where
        S: SupporterStatusTaskOwner,
    {
        let mut transport = self.status.transport();
        let mut terminal = self.status.terminal(&subject);
        self.status.issue(async move {
            let result = supporter_status(&mut transport, &subject, issued_at_seconds).await;
            terminal.retain_terminal(&result);
            result
        })
    }
}

impl<S, P, R> supporter_status_route::SupporterStatusEffects
    for SupporterApplicationEffects<S, P, R>
where
    S: SupporterStatusTaskOwner,
    P: Sync,
    R: SupporterReconcileTaskOwner + Sync,
{
    /// read the actual source projection and classify only the source authorization error as 401.
    fn get_status<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = supporter_status_route::SupporterStatusEffectOutcome> + Send + 'effect
    {
        let receipt = self.start_status(subject.to_owned(), issued_at_seconds);
        async move {
            match receipt.await {
                Ok(status) => supporter_status_route::SupporterStatusEffectOutcome::Status(status),
                Err(error) if status_error_is_unauthorized(&error) => {
                    supporter_status_route::SupporterStatusEffectOutcome::Unauthorized
                }
                Err(_) => supporter_status_route::SupporterStatusEffectOutcome::Failed,
            }
        }
    }

    /// transfer the verified subject into the actual retained reconcile source.
    fn reconcile<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = supporter_status_route::SupporterStatusEffectOutcome> + Send + 'effect
    {
        let receipt =
            start_supporter_reconcile(&self.reconcile, subject.to_owned(), issued_at_seconds);
        async move {
            match receipt.await {
                Ok(status) => supporter_status_route::SupporterStatusEffectOutcome::Status(status),
                Err(error) if reconcile_error_is_unauthorized(&error) => {
                    supporter_status_route::SupporterStatusEffectOutcome::Unauthorized
                }
                Err(_) => supporter_status_route::SupporterStatusEffectOutcome::Failed,
            }
        }
    }
}

impl<S, P, R> supporter_preferences::SupporterPreferencesEffects
    for SupporterApplicationEffects<S, P, R>
where
    S: Sync,
    P: SupporterPreferenceTaskOwner + Sync,
    R: Sync,
{
    /// transfer one mutation into retained custody and preserve source authorization failures.
    fn set_ads_enabled<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
        ads_enabled: bool,
    ) -> impl Future<Output = supporter_preferences::SupporterPreferencesEffectOutcome> + Send + 'effect
    {
        let receipt = start_supporter_ads_preference(
            &self.preference,
            subject.to_owned(),
            issued_at_seconds,
            ads_enabled,
        );
        async move {
            match receipt.await {
                Ok(status) => {
                    supporter_preferences::SupporterPreferencesEffectOutcome::Updated(status)
                }
                Err(error) if preference_error_is_unauthorized(&error) => {
                    supporter_preferences::SupporterPreferencesEffectOutcome::Unauthorized
                }
                Err(_) => supporter_preferences::SupporterPreferencesEffectOutcome::Failed,
            }
        }
    }
}

/// recognize only the source's stale or detached identity result.
fn status_error_is_unauthorized<E>(error: &SupporterStatusReadError<E>) -> bool {
    matches!(
        error,
        SupporterStatusReadError::Admission(CustomerAdmissionError::Unauthorized)
    )
}

/// recognize authorization failure from either actual source admission.
fn reconcile_error_is_unauthorized<E>(error: &SupporterReconcileFailure<E>) -> bool {
    matches!(
        error,
        SupporterReconcileFailure::Admission(CustomerAdmissionError::Unauthorized)
            | SupporterReconcileFailure::Status(SupporterStatusReadError::Admission(
                CustomerAdmissionError::Unauthorized
            ))
    )
}

/// preserve every source path that throws `SupporterAuthorizationError` as route unauthorized.
fn preference_error_is_unauthorized<E>(error: &SupporterPreferenceFailure<E>) -> bool {
    matches!(
        error,
        SupporterPreferenceFailure::Admission(CustomerAdmissionError::Unauthorized)
            | SupporterPreferenceFailure::Callback {
                cause: PreferenceCallbackFailure::Unauthorized,
                terminal: crate::persistence::supporter_preference_application::PreferenceRollback::RolledBack,
            }
            | SupporterPreferenceFailure::StatusAfterCommit(SupporterStatusReadError::Admission(
                CustomerAdmissionError::Unauthorized
            ))
    )
}

#[cfg(test)]
#[path = "supporter_application_effects_tests.rs"]
mod tests;
