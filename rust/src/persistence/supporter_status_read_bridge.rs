//! Direct composition of retained supporter customer admission and status reads.

use std::future::Future;

use super::{
    supporter_customer_admission::{
        SupporterCustomerAdmissionApplication, SupporterCustomerAdmissionDatabase,
        SupporterCustomerAdmissionError, SupporterCustomerAdmissionFailure,
        SupporterCustomerAdmissionTaskOwner, SupporterCustomerTransactionTerminal,
    },
    supporter_runtime_read::{
        AuthorityJson, AuthorityPolicy, RuntimeCustomer, RuntimeEntitlement, RuntimeSubscription,
        ScopedRead, SupporterRuntimeRead,
    },
    supporter_status_application::{
        BadgeProfile, CustomerAdmissionError, LatestEntitlement, SupporterStatusRead,
    },
};

/// The exact database failure retained by an admission task owner.
pub type AdmissionDatabaseError<O> = <<O as SupporterCustomerAdmissionTaskOwner>::Database as SupporterCustomerAdmissionDatabase>::Error;

/// Keep admission transaction evidence separate from ordinary status read failures.
#[derive(Debug, PartialEq)]
pub enum SupporterStatusReadBridgeError<A, R> {
    Admission(SupporterCustomerAdmissionError<A>),
    Runtime(R),
}

/// The physical status reads that follow one successfully retained admission.
pub trait SupporterStatusDataRead: SupporterRuntimeRead {
    /// Read the latest provider verification across every provider scope.
    fn last_entitlement<'a>(
        &'a mut self,
        sql: &'static str,
        customer_id: &'a str,
    ) -> impl Future<Output = Result<Option<LatestEntitlement>, Self::Error>> + Send + 'a;

    /// Read only the admitted subject's current badge preferences.
    fn badge_profile<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<BadgeProfile>, Self::Error>> + Send + 'a;

    /// Sample one checkout environment switch at its source call site.
    fn checkout_switch(&mut self, name: &'static str) -> Option<String>;
}

/// One retained admission owner joined to the canonical runtime and status read ports.
pub struct SupporterStatusReadBridge<O, R> {
    admission: SupporterCustomerAdmissionApplication<O>,
    runtime: R,
}

impl<O: SupporterCustomerAdmissionTaskOwner, R> SupporterStatusReadBridge<O, R> {
    /// Compose inert owners without starting a transaction or sampling a read.
    pub fn new(owner: O, runtime: R) -> Self {
        Self {
            admission: SupporterCustomerAdmissionApplication::new(owner),
            runtime,
        }
    }

    /// Borrow the same physical read owner for adjacent supporter operations.
    pub fn runtime_mut(&mut self) -> &mut R {
        &mut self.runtime
    }

    /// Return both owners without opening or cancelling any work.
    pub fn into_parts(self) -> (SupporterCustomerAdmissionApplication<O>, R) {
        (self.admission, self.runtime)
    }
}

impl<O, R> SupporterRuntimeRead for SupporterStatusReadBridge<O, R>
where
    O: SupporterCustomerAdmissionTaskOwner + Send,
    R: SupporterStatusDataRead,
{
    type Error = SupporterStatusReadBridgeError<AdmissionDatabaseError<O>, R::Error>;

    /// Delegate the canonical subject lookup without adding allocation or caching.
    async fn customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> Result<Option<RuntimeCustomer>, Self::Error> {
        self.runtime
            .customer(sql, subject)
            .await
            .map_err(SupporterStatusReadBridgeError::Runtime)
    }

    /// Delegate every authority policy read at its original application call site.
    async fn authority_policy(
        &mut self,
        sql: &'static str,
        id: &'static str,
    ) -> Result<Option<AuthorityPolicy>, Self::Error> {
        self.runtime
            .authority_policy(sql, id)
            .await
            .map_err(SupporterStatusReadBridgeError::Runtime)
    }

    /// Sample the canonical sandbox switch without memoizing it in the bridge.
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        self.runtime.sandbox_runtime_switch()
    }

    /// Delegate the exact subject-scoped sandbox allowlist read.
    async fn sandbox_allowlist<'a>(
        &'a mut self,
        sql: &'static str,
        name: &'static str,
        subject: &'a str,
    ) -> Result<bool, Self::Error> {
        self.runtime
            .sandbox_allowlist(sql, name, subject)
            .await
            .map_err(SupporterStatusReadBridgeError::Runtime)
    }

    /// Decode serialized authority through the canonical runtime authority owner.
    fn parse_serialized_authority(&mut self, text: &str) -> Option<AuthorityJson> {
        self.runtime.parse_serialized_authority(text)
    }

    /// Sample projection time at the exact source position.
    fn now_millis(&mut self) -> i64 {
        self.runtime.now_millis()
    }

    /// Execute the canonical ordered entitlement read without changing its operands.
    async fn entitlements(
        &mut self,
        query: ScopedRead,
    ) -> Result<Vec<RuntimeEntitlement>, Self::Error> {
        self.runtime
            .entitlements(query)
            .await
            .map_err(SupporterStatusReadBridgeError::Runtime)
    }

    /// Execute the canonical ordered subscription read without changing its operands.
    async fn subscriptions(
        &mut self,
        query: ScopedRead,
    ) -> Result<Vec<RuntimeSubscription>, Self::Error> {
        self.runtime
            .subscriptions(query)
            .await
            .map_err(SupporterStatusReadBridgeError::Runtime)
    }
}

impl<O, R> SupporterStatusRead for SupporterStatusReadBridge<O, R>
where
    O: SupporterCustomerAdmissionTaskOwner + Send,
    R: SupporterStatusDataRead,
{
    /// Start a fresh retained source transaction for every status request.
    fn admitted_customer<'a>(
        &'a mut self,
        subject: &'a str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<RuntimeCustomer, CustomerAdmissionError<Self::Error>>> + Send + 'a
    {
        let receipt = self.admission.start(subject.to_owned(), issued_at_seconds);
        async move {
            // the accepted task owner retains the complete result before this receipt resolves
            match receipt.await {
                Ok(customer) => Ok(customer),
                Err(error) => {
                    // expose source Unauthorized only when its rollback reached a certain terminal
                    if matches!(
                        (&error.failure, &error.terminal),
                        (
                            SupporterCustomerAdmissionFailure::Unauthorized,
                            SupporterCustomerTransactionTerminal::RolledBack
                        )
                    ) {
                        Err(CustomerAdmissionError::Unauthorized)
                    } else {
                        Err(CustomerAdmissionError::Failed(
                            SupporterStatusReadBridgeError::Admission(error),
                        ))
                    }
                }
            }
        }
    }

    /// Delegate the exact latest-entitlement statement after runtime projection.
    async fn last_entitlement<'a>(
        &'a mut self,
        sql: &'static str,
        customer_id: &'a str,
    ) -> Result<Option<LatestEntitlement>, Self::Error> {
        self.runtime
            .last_entitlement(sql, customer_id)
            .await
            .map_err(SupporterStatusReadBridgeError::Runtime)
    }

    /// Delegate the exact authenticated profile statement after entitlement history.
    async fn badge_profile<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> Result<Option<BadgeProfile>, Self::Error> {
        self.runtime
            .badge_profile(sql, subject)
            .await
            .map_err(SupporterStatusReadBridgeError::Runtime)
    }

    /// Sample each checkout switch directly from its physical status owner.
    fn checkout_switch(&mut self, name: &'static str) -> Option<String> {
        self.runtime.checkout_switch(name)
    }
}

#[cfg(test)]
#[path = "supporter_status_read_bridge_tests.rs"]
mod tests;
