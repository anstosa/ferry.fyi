//! Connect the actual retained customer admission and status reads to the preference mutation owner.

use super::{
    supporter_customer_admission::SupporterCustomerAdmissionTaskOwner,
    supporter_preference_application::{
        PreferenceUpdate, SupporterPreferenceReadWrite, SupporterPreferenceTransaction,
    },
    supporter_runtime_read::RuntimeCustomer,
    supporter_status_read_bridge::{
        AdmissionDatabaseError, SupporterStatusDataRead, SupporterStatusReadBridge,
        SupporterStatusReadBridgeError,
    },
};
use std::{future::Future, marker::PhantomData};

/// The same physical status reader supplies the separate preference transaction capability.
pub trait SupporterPreferenceDataWrite: SupporterStatusDataRead {
    type Transaction: SupporterPreferenceTransaction<Error = Self::Error>;

    /// Start exactly one preference transaction; retire failed begin state before rejection.
    fn begin_preference(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;
}

/// Widen only the held transaction error into the existing admission/runtime error boundary.
pub struct SupporterPreferenceBridgeTransaction<T, A> {
    transaction: T,
    admission_error: PhantomData<fn() -> A>,
}

impl<T: SupporterPreferenceTransaction, A: Send> SupporterPreferenceTransaction
    for SupporterPreferenceBridgeTransaction<T, A>
{
    type Error = SupporterStatusReadBridgeError<A, T::Error>;

    /// Read the exact current locked mapping on the independent preference transaction.
    async fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> Result<Option<RuntimeCustomer>, Self::Error> {
        self.transaction
            .lock_customer(sql, subject)
            .await
            .map_err(SupporterStatusReadBridgeError::Runtime)
    }

    /// Sample the model clock only where the accepted mutation owner requires it.
    fn model_timestamp_millis(&mut self) -> i64 {
        self.transaction.model_timestamp_millis()
    }

    /// Forward the source's exact prepared fields and current locked customer ID.
    async fn update(
        &mut self,
        sql: &'static str,
        bind: PreferenceUpdate,
    ) -> Result<(), Self::Error> {
        self.transaction
            .update(sql, bind)
            .await
            .map_err(SupporterStatusReadBridgeError::Runtime)
    }

    /// Settle the same source transaction without replay.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .commit()
            .await
            .map_err(SupporterStatusReadBridgeError::Runtime)
    }

    /// Retire an ambiguous failed commit on its original transport.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .discard_failed_commit()
            .await
            .map_err(SupporterStatusReadBridgeError::Runtime)
    }

    /// Roll back the original failed source callback exactly once.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .rollback()
            .await
            .map_err(SupporterStatusReadBridgeError::Runtime)
    }

    /// Retire the same uncertain rollback state.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .discard_failed_rollback()
            .await
            .map_err(SupporterStatusReadBridgeError::Runtime)
    }
}

impl<O, R> SupporterPreferenceReadWrite for SupporterStatusReadBridge<O, R>
where
    O: SupporterCustomerAdmissionTaskOwner + Send,
    R: SupporterPreferenceDataWrite,
{
    type Transaction =
        SupporterPreferenceBridgeTransaction<R::Transaction, AdmissionDatabaseError<O>>;

    /// Use the same admitted status owner before and after this distinct source transaction.
    async fn begin_preference(&mut self) -> Result<Self::Transaction, Self::Error> {
        let transaction = self
            .runtime_mut()
            .begin_preference()
            .await
            .map_err(SupporterStatusReadBridgeError::Runtime)?;
        Ok(SupporterPreferenceBridgeTransaction {
            transaction,
            admission_error: PhantomData,
        })
    }
}
