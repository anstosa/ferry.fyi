//! Connect the actual lease runner to the actual provider list and fenced projection transaction.

use super::{
    revenuecat_subscriptions_source::{
        RevenueCatListError, RevenueCatSubscriptionSource, list_revenuecat_subscriptions,
    },
    supporter_reconcile_commit::{
        ReconcileCommitError, SupporterReconcileCommitStore, commit_supporter_reconcile,
    },
    supporter_reconcile_lease::{
        LeaseBind, LeaseUpdate, ReconcileLease, ReconcileLeaseKey, ReconcileLeaseRow,
        ReconcileLeaseStore, ReconcileLeaseTransaction, ReconcileRunStore,
    },
    supporter_reconcile_projection::ReconcileSubscription,
};
use crate::contract::generated_supporter::SupporterEnvironment;
use std::marker::PhantomData;

/// Preserve the exact nested source failure instead of converting provider or commit errors to false.
#[derive(Debug, PartialEq)]
pub enum ReconcileRunBridgeError<L, P, C> {
    Lease(L),
    Provider(RevenueCatListError<P>),
    Projection(ReconcileCommitError<C>),
}

/// Retain the three independent held transports without initiating any effects.
pub struct SupporterReconcileRunBridge<L, P, C> {
    lease: L,
    provider: P,
    commit: C,
}

impl<L, P, C> SupporterReconcileRunBridge<L, P, C> {
    /// Compose the source owners without acquiring a physical connection or credential.
    pub const fn new(lease: L, provider: P, commit: C) -> Self {
        Self {
            lease,
            provider,
            commit,
        }
    }

    /// Recover the explicitly held capabilities after source work settles.
    pub fn into_parts(self) -> (L, P, C) {
        (self.lease, self.provider, self.commit)
    }
}

/// Widen only the lease driver's error type; retain its exact transaction behavior.
pub struct ReconcileRunBridgeTransaction<T, P, C> {
    transaction: T,
    errors: PhantomData<fn() -> (P, C)>,
}

impl<T, P: Send, C: Send> ReconcileLeaseTransaction for ReconcileRunBridgeTransaction<T, P, C>
where
    T: ReconcileLeaseTransaction,
{
    type Error = ReconcileRunBridgeError<T::Error, P, C>;

    /// Forward the exact source locked work statement.
    async fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        key: &'a ReconcileLeaseKey,
    ) -> Result<Option<ReconcileLeaseRow>, Self::Error> {
        self.transaction
            .lock_work(sql, key)
            .await
            .map_err(ReconcileRunBridgeError::Lease)
    }
    /// Preserve the original transaction source clock.
    fn now_millis(&mut self) -> i64 {
        self.transaction.now_millis()
    }
    /// Preserve the held UUID source.
    fn random_uuid_v4(&mut self) -> Result<String, Self::Error> {
        self.transaction
            .random_uuid_v4()
            .map_err(ReconcileRunBridgeError::Lease)
    }
    /// Preserve the original model clock.
    fn model_timestamp_millis(&mut self) -> i64 {
        self.transaction.model_timestamp_millis()
    }
    /// Apply the exact prepared dirty model update.
    async fn update_work(&mut self, update: LeaseUpdate) -> Result<(), Self::Error> {
        self.transaction
            .update_work(update)
            .await
            .map_err(ReconcileRunBridgeError::Lease)
    }
    /// Settle the same claim transaction once.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .commit()
            .await
            .map_err(ReconcileRunBridgeError::Lease)
    }
    /// Retire the original ambiguous connection.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .discard_failed_commit()
            .await
            .map_err(ReconcileRunBridgeError::Lease)
    }
    /// Roll back the original failed callback.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .rollback()
            .await
            .map_err(ReconcileRunBridgeError::Lease)
    }
    /// Retire the same failed rollback state.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .discard_failed_rollback()
            .await
            .map_err(ReconcileRunBridgeError::Lease)
    }
}

impl<L, P, C> ReconcileLeaseStore for SupporterReconcileRunBridge<L, P, C>
where
    L: ReconcileLeaseStore,
    P: RevenueCatSubscriptionSource,
    C: SupporterReconcileCommitStore,
    P::Error: Send,
{
    type Error = ReconcileRunBridgeError<L::Error, P::Error, C::Error>;
    type Transaction = ReconcileRunBridgeTransaction<L::Transaction, P::Error, C::Error>;

    /// Acquire the original lease transaction, retaining its terminal retirement authority.
    async fn begin_lease(&mut self) -> Result<Self::Transaction, Self::Error> {
        let transaction = self
            .lease
            .begin_lease()
            .await
            .map_err(ReconcileRunBridgeError::Lease)?;
        Ok(ReconcileRunBridgeTransaction {
            transaction,
            errors: PhantomData,
        })
    }
    /// Sample the exact standalone source failure clock.
    fn failure_now_millis(&mut self) -> i64 {
        self.lease.failure_now_millis()
    }
    /// Preserve the standalone Sequelize bulk model timestamp.
    fn failure_model_timestamp_millis(&mut self) -> i64 {
        self.lease.failure_model_timestamp_millis()
    }
    /// Forward only the original scoped failure update and binds.
    async fn fail_work(
        &mut self,
        sql: &'static str,
        binds: Vec<LeaseBind>,
    ) -> Result<(), Self::Error> {
        self.lease
            .fail_work(sql, binds)
            .await
            .map_err(ReconcileRunBridgeError::Lease)
    }
}

impl<L, P, C> ReconcileRunStore for SupporterReconcileRunBridge<L, P, C>
where
    L: ReconcileLeaseStore,
    P: RevenueCatSubscriptionSource,
    C: SupporterReconcileCommitStore,
    P::Error: Send,
{
    type Subscriptions = Vec<ReconcileSubscription>;

    /// Directly execute the actual fixed-origin pagination and normalization source.
    async fn list_subscriptions<'a>(
        &'a mut self,
        customer: &'a str,
        environment: SupporterEnvironment,
    ) -> Result<Self::Subscriptions, Self::Error> {
        list_revenuecat_subscriptions(&mut self.provider, customer, environment)
            .await
            .map_err(ReconcileRunBridgeError::Provider)
    }

    /// Directly execute the actual scoped, lease-fenced commit source using the collected snapshot.
    async fn commit_projection<'a>(
        &'a mut self,
        key: &'a ReconcileLeaseKey,
        lease: &'a ReconcileLease,
        subscriptions: Self::Subscriptions,
    ) -> Result<bool, Self::Error> {
        commit_supporter_reconcile(&mut self.commit, key, lease, &subscriptions)
            .await
            .map_err(ReconcileRunBridgeError::Projection)
    }
}

#[cfg(test)]
#[path = "supporter_reconcile_run_bridge_tests.rs"]
mod tests;
