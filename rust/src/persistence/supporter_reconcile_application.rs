//! Exact authenticated supporter reconcile coordination; provider effects remain held.

use crate::contract::generated_supporter::SupporterStatus;
use crate::persistence::supporter_reconcile_lease::{
    ReconcileLeaseKey, ReconcileRunError, ReconcileRunStore, run_supporter_reconcile,
};
use crate::persistence::supporter_reconcile_request::{
    SupporterReconcileRequestDatabase, SupporterReconcileRequestError, SupporterReconcileScope,
    request_supporter_reconcile,
};
use crate::persistence::supporter_runtime_read::{SupporterRuntimeReadError, runtime_authority};
use crate::persistence::supporter_status_application::{
    CustomerAdmissionError, SupporterStatusRead, SupporterStatusReadError, supporter_status,
};
use std::future::Future;

/// Supply the existing durable work and provider operation owners without selecting a runtime.
pub trait SupporterReconcileTransport: SupporterStatusRead {
    type RequestDatabase: SupporterReconcileRequestDatabase<Error = Self::Error> + 'static;
    type RunStore: ReconcileRunStore<Error = Self::Error> + 'static;

    /// Supply one non-retrying request database for this exact scope.
    fn request_database(&mut self, scope: &SupporterReconcileScope) -> Self::RequestDatabase;

    /// Supply one held provider/lease store for this exact requested scope.
    fn run_store(&mut self, key: &ReconcileLeaseKey) -> Self::RunStore;
}

#[derive(Debug, PartialEq)]
pub enum SupporterReconcileFailure<E> {
    Admission(CustomerAdmissionError<E>),
    Authority(SupporterRuntimeReadError<E>),
    Request {
        index: usize,
        error: SupporterReconcileRequestError<E>,
    },
    Run {
        index: usize,
        error: ReconcileRunError<E>,
    },
    Status(SupporterStatusReadError<E>),
}

/// Request then run every authorized scope in source order, retaining repeated scopes.
pub async fn reconcile_supporter_subject<T: SupporterReconcileTransport>(
    transport: &mut T,
    subject: &str,
    issued_at_seconds: f64,
) -> Result<SupporterStatus, SupporterReconcileFailure<T::Error>> {
    let customer = transport
        .admitted_customer(subject, issued_at_seconds)
        .await
        .map_err(SupporterReconcileFailure::Admission)?;
    let authority = runtime_authority(transport, Some(subject))
        .await
        .map_err(SupporterReconcileFailure::Authority)?;
    // the source awaits each request and run before advancing the next scope
    for (index, scope) in authority.scopes.iter().enumerate() {
        let request_scope = SupporterReconcileScope {
            customer_id: customer.id.clone(),
            environment: scope.environment,
            provider_project_key: scope.provider_project_key.clone(),
        };
        let mut request_database = transport.request_database(&request_scope);
        request_supporter_reconcile(&mut request_database, &request_scope)
            .await
            .map_err(|error| SupporterReconcileFailure::Request { index, error })?;
        let key = ReconcileLeaseKey {
            customer_id: customer.id.clone(),
            environment: scope.environment,
            provider_project_key: scope.provider_project_key.clone(),
        };
        let mut run_store = transport.run_store(&key);
        // false is the source's stale/completed lease outcome, not a coordinator failure
        run_supporter_reconcile(&mut run_store, &key)
            .await
            .map_err(|error| SupporterReconcileFailure::Run { index, error })?;
    }
    // always perform the complete fresh status read, even for empty authority
    supporter_status(transport, subject, issued_at_seconds)
        .await
        .map_err(SupporterReconcileFailure::Status)
}

pub trait SupporterReconcileTerminal<E>: Send {
    /// Retain completed or failed stage evidence independently of the route response.
    fn retain_terminal(&mut self, result: &Result<SupporterStatus, SupporterReconcileFailure<E>>);
}

/// Hold an authenticated reconcile task until all admitted effects settle.
pub trait SupporterReconcileTaskOwner {
    type Transport: SupporterReconcileTransport + 'static;
    type Terminal: SupporterReconcileTerminal<
            <Self::Transport as crate::persistence::supporter_runtime_read::SupporterRuntimeRead>::Error,
        > + 'static;
    type Receipt: Future<
            Output = Result<
                SupporterStatus,
                SupporterReconcileFailure<
                    <Self::Transport as crate::persistence::supporter_runtime_read::SupporterRuntimeRead>::Error,
                >,
            >,
        > + Send;

    /// Obtain a held operation transport before starting effects.
    fn transport(&self) -> Self::Transport;
    /// Reserve independent terminal evidence.
    fn terminal(&self, subject: &str) -> Self::Terminal;
    /// Admit the task without cancellation or replay on observer drop.
    fn issue(
        &self,
        operation: impl Future<
                Output = Result<
                    SupporterStatus,
                    SupporterReconcileFailure<
                        <Self::Transport as crate::persistence::supporter_runtime_read::SupporterRuntimeRead>::Error,
                    >,
                >,
            > + Send
            + 'static,
    ) -> Self::Receipt;
}

/// Transfer one verified source request into owner custody.
pub fn start_supporter_reconcile<O: SupporterReconcileTaskOwner>(
    owner: &O,
    subject: String,
    issued_at_seconds: f64,
) -> O::Receipt {
    let mut transport = owner.transport();
    let mut terminal = owner.terminal(&subject);
    owner.issue(async move {
        let result = reconcile_supporter_subject(&mut transport, &subject, issued_at_seconds).await;
        terminal.retain_terminal(&result);
        result
    })
}

#[cfg(test)]
#[path = "supporter_reconcile_application_tests.rs"]
mod tests;
