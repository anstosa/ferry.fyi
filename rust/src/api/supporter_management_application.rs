//! Actual authenticated Supporter management application composition.

use crate::{
    api::supporter_management::{
        SupporterManagementCompletion, SupporterManagementDeliveryError,
        SupporterManagementPreparationFailure, SupporterManagementPreparationPorts,
        SupporterManagementProviderBody, SupporterManagementProviderDelivery,
        SupporterManagementProviderFailure, SupporterManagementProviderPort,
        SupporterManagementProviderReceipt, SupporterManagementService, SupporterManagementStart,
        SupporterManagementStartFailure,
    },
    contract::WsfStatus,
    http::application_auth::AuthorizedUser,
    persistence::{
        supporter_management_admission::{
            SupporterManagementAdmissionDatabase, SupporterManagementIpHasher,
            SupporterManagementIpSecretSource,
        },
        supporter_management_read_sql::{
            SupporterManagementReadSql, SupporterManagementReadSqlError,
            SupporterManagementSubscriptionSqlTransport,
        },
        supporter_runtime_read::SupporterRuntimeRead,
    },
};

/// Preserve every typed preparation and provider-start failure at the route owner.
pub type SupporterManagementApplicationFailure<T, D, H, P> = SupporterManagementStartFailure<
    SupporterManagementPreparationFailure<
        SupporterManagementReadSqlError<<T as SupporterRuntimeRead>::Error>,
        <D as SupporterManagementAdmissionDatabase>::Error,
        <H as SupporterManagementIpHasher>::Error,
    >,
    <P as SupporterManagementProviderPort>::Error,
>;

/// Return either the source wire response or one retained provider operation.
pub type SupporterManagementApplicationStart<T, D, H, P> =
    SupporterManagementStart<SupporterManagementApplicationFailure<T, D, H, P>>;

/// Borrow the concrete read, admission, cryptographic, and provider effect owners once.
pub struct SupporterManagementApplicationPorts<'a, T, D, S, H, P> {
    pub transport: &'a mut T,
    pub admission: &'a mut D,
    pub secrets: &'a mut S,
    pub hasher: &'a mut H,
    pub provider: &'a mut P,
}

/// Own admitted provider operations across authenticated route callbacks.
pub struct SupporterManagementApplication {
    service: SupporterManagementService,
}

impl SupporterManagementApplication {
    /// Construct one route owner with no admitted provider operations.
    pub fn new() -> Self {
        Self {
            service: SupporterManagementService::new(),
        }
    }

    /// Execute the concrete SQL read, durable admission, and provider handoff in source order.
    pub async fn start<T, D, S, H, P, Status>(
        &mut self,
        user: &AuthorizedUser<'_>,
        caller_ip: &str,
        ports: SupporterManagementApplicationPorts<'_, T, D, S, H, P>,
        status: Status,
    ) -> SupporterManagementApplicationStart<T, D, H, P>
    where
        T: SupporterManagementSubscriptionSqlTransport,
        T::Error: 'static,
        D: SupporterManagementAdmissionDatabase,
        S: SupporterManagementIpSecretSource,
        H: SupporterManagementIpHasher,
        P: SupporterManagementProviderPort,
        Status: FnOnce() -> WsfStatus,
    {
        let SupporterManagementApplicationPorts {
            transport,
            admission,
            secrets,
            hasher,
            provider,
        } = ports;
        let preparation = {
            let mut reads = SupporterManagementReadSql::new(transport);
            SupporterManagementService::prepare(
                user,
                Some(caller_ip),
                SupporterManagementPreparationPorts {
                    reads: &mut reads,
                    admission,
                    secrets,
                    hasher,
                },
            )
            .await
        };
        self.service.start_provider(preparation, provider, status)
    }

    /// Return the number of provider operations still retained by this route owner.
    pub fn pending_requests(&self) -> usize {
        self.service.pending_requests()
    }

    /// Validate an exact pending token and receipt without consuming deferred inputs.
    pub fn validate_delivery(
        &self,
        pending: &crate::api::supporter_management::SupporterManagementPending,
        receipt: &SupporterManagementProviderReceipt,
    ) -> Result<(), SupporterManagementDeliveryError> {
        self.service.validate_delivery(pending, receipt)
    }

    /// Finish one retained provider operation and return its exact source wire response.
    pub fn deliver<E, Body, Status>(
        &mut self,
        pending: &crate::api::supporter_management::SupporterManagementPending,
        receipt: &SupporterManagementProviderReceipt,
        delivery: SupporterManagementProviderDelivery<E>,
        body: Body,
        status: Status,
    ) -> Result<
        SupporterManagementCompletion<SupporterManagementProviderFailure<E>>,
        SupporterManagementDeliveryError,
    >
    where
        Body: FnOnce() -> Result<SupporterManagementProviderBody, E>,
        Status: FnOnce() -> WsfStatus,
    {
        self.service
            .deliver(pending, receipt, delivery, body, status)
    }
}

impl Default for SupporterManagementApplication {
    /// Construct one empty route owner.
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "supporter_management_application_tests.rs"]
mod tests;
