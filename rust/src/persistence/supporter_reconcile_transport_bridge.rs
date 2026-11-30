//! Direct reconcile transport composition over the accepted supporter status bridge.

use std::marker::PhantomData;

use super::{
    supporter_customer_admission::SupporterCustomerAdmissionTaskOwner,
    supporter_reconcile_application::SupporterReconcileTransport,
    supporter_reconcile_lease::{
        LeaseBind, LeaseUpdate, ReconcileLease, ReconcileLeaseKey, ReconcileLeaseRow,
        ReconcileLeaseStore, ReconcileLeaseTransaction, ReconcileRunStore,
    },
    supporter_reconcile_request::{
        SupporterReconcileCreateBind, SupporterReconcileFindOrCreate,
        SupporterReconcileRequestDatabase, SupporterReconcileRequestTransaction,
        SupporterReconcileScope, SupporterReconcileUpdate, SupporterReconcileWork,
    },
    supporter_status_read_bridge::{
        AdmissionDatabaseError, SupporterStatusDataRead, SupporterStatusReadBridge,
        SupporterStatusReadBridgeError,
    },
};
use crate::contract::generated_supporter::SupporterEnvironment;

/// Supply physical reconcile request and run owners beside the accepted status reads.
pub trait SupporterReconcileDataWrite: SupporterStatusDataRead {
    type RequestDatabase: SupporterReconcileRequestDatabase<Error = Self::Error>;
    type RunStore: ReconcileRunStore<Error = Self::Error>;

    /// Supply the direct request database for one authorized scope.
    fn request_database(&mut self, scope: &SupporterReconcileScope) -> Self::RequestDatabase;

    /// Supply the direct lease, provider, and fenced-commit owner for one requested scope.
    fn run_store(&mut self, key: &ReconcileLeaseKey) -> Self::RunStore;
}

type BridgeError<A, E> = SupporterStatusReadBridgeError<A, E>;

/// Lift one physical request transaction into the status bridge error boundary.
pub struct SupporterReconcileRequestTransactionBridge<T, A> {
    transaction: T,
    admission_error: PhantomData<fn() -> A>,
}

impl<T, A> SupporterReconcileRequestTransactionBridge<T, A> {
    /// Wrap one retained physical transaction without starting or replaying it.
    fn new(transaction: T) -> Self {
        Self {
            transaction,
            admission_error: PhantomData,
        }
    }
}

impl<T, A> SupporterReconcileRequestTransaction for SupporterReconcileRequestTransactionBridge<T, A>
where
    T: SupporterReconcileRequestTransaction,
    A: Send,
{
    type Error = BridgeError<A, T::Error>;

    /// Preserve discovery, insertion, and the nested unique-conflict error exactly.
    async fn find_or_create(
        &mut self,
        find_sql: &'static str,
        insert_sql: &'static str,
        bind: SupporterReconcileCreateBind,
    ) -> Result<SupporterReconcileFindOrCreate<Self::Error>, Self::Error> {
        self.transaction
            .find_or_create(find_sql, insert_sql, bind)
            .await
            // retain each source result while lifting only a nested conflict
            .map(|result| match result {
                SupporterReconcileFindOrCreate::Found => SupporterReconcileFindOrCreate::Found,
                SupporterReconcileFindOrCreate::Inserted => {
                    SupporterReconcileFindOrCreate::Inserted
                }
                SupporterReconcileFindOrCreate::KeyConflict(error) => {
                    SupporterReconcileFindOrCreate::KeyConflict(BridgeError::Runtime(error))
                }
            })
            .map_err(BridgeError::Runtime)
    }

    /// Lift the physical conflict-recovery read without changing its result.
    async fn read_after_key_conflict<'a>(
        &'a mut self,
        sql: &'static str,
        scope: &'a SupporterReconcileScope,
    ) -> Result<bool, Self::Error> {
        self.transaction
            .read_after_key_conflict(sql, scope)
            .await
            .map_err(BridgeError::Runtime)
    }

    /// Lift the exact locked work read without replacing the returned row.
    async fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        scope: &'a SupporterReconcileScope,
    ) -> Result<Option<SupporterReconcileWork>, Self::Error> {
        self.transaction
            .lock_work(sql, scope)
            .await
            .map_err(BridgeError::Runtime)
    }

    /// Sample the physical request clock at its original call site.
    fn source_now_millis(&mut self) -> i64 {
        self.transaction.source_now_millis()
    }

    /// Sample the physical model clock at its original call site.
    fn model_timestamp_millis(&mut self) -> i64 {
        self.transaction.model_timestamp_millis()
    }

    /// Lift one direct dirty-field update without replay.
    async fn update_work(&mut self, update: SupporterReconcileUpdate) -> Result<(), Self::Error> {
        self.transaction
            .update_work(update)
            .await
            .map_err(BridgeError::Runtime)
    }

    /// Lift the physical commit result without retrying it.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .commit()
            .await
            .map_err(BridgeError::Runtime)
    }

    /// Lift retirement after an ambiguous physical commit.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .discard_failed_commit()
            .await
            .map_err(BridgeError::Runtime)
    }

    /// Lift the physical rollback result without replacing its custody evidence.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .rollback()
            .await
            .map_err(BridgeError::Runtime)
    }

    /// Lift retirement after a failed physical rollback.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .discard_failed_rollback()
            .await
            .map_err(BridgeError::Runtime)
    }
}

/// Lift one direct request database into the accepted status bridge error boundary.
pub struct SupporterReconcileRequestDatabaseBridge<D, A> {
    database: D,
    admission_error: PhantomData<fn() -> A>,
}

impl<D, A> SupporterReconcileRequestDatabaseBridge<D, A> {
    /// Wrap one inert physical database without opening a transaction.
    fn new(database: D) -> Self {
        Self {
            database,
            admission_error: PhantomData,
        }
    }
}

impl<D, A> SupporterReconcileRequestDatabase for SupporterReconcileRequestDatabaseBridge<D, A>
where
    D: SupporterReconcileRequestDatabase,
    A: Send,
{
    type Error = BridgeError<A, D::Error>;
    type Transaction = SupporterReconcileRequestTransactionBridge<D::Transaction, A>;

    /// Begin the direct physical transaction and lift only its error type.
    async fn begin(&mut self) -> Result<Self::Transaction, Self::Error> {
        self.database
            .begin()
            .await
            .map(SupporterReconcileRequestTransactionBridge::new)
            .map_err(BridgeError::Runtime)
    }

    /// Lift retirement after a failed direct begin.
    async fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        self.database
            .discard_failed_begin()
            .await
            .map_err(BridgeError::Runtime)
    }
}

/// Lift one physical reconcile lease transaction into the status bridge error boundary.
pub struct SupporterReconcileLeaseTransactionBridge<T, A> {
    transaction: T,
    admission_error: PhantomData<fn() -> A>,
}

impl<T, A> SupporterReconcileLeaseTransactionBridge<T, A> {
    /// Wrap one retained lease transaction without opening or settling it.
    fn new(transaction: T) -> Self {
        Self {
            transaction,
            admission_error: PhantomData,
        }
    }
}

impl<T, A> ReconcileLeaseTransaction for SupporterReconcileLeaseTransactionBridge<T, A>
where
    T: ReconcileLeaseTransaction,
    A: Send,
{
    type Error = BridgeError<A, T::Error>;

    /// Lift the exact physical lease row read.
    async fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        key: &'a ReconcileLeaseKey,
    ) -> Result<Option<ReconcileLeaseRow>, Self::Error> {
        self.transaction
            .lock_work(sql, key)
            .await
            .map_err(BridgeError::Runtime)
    }

    /// Sample the physical lease clock without caching it.
    fn now_millis(&mut self) -> i64 {
        self.transaction.now_millis()
    }

    /// Lift the physical UUID result without replacing the token.
    fn random_uuid_v4(&mut self) -> Result<String, Self::Error> {
        self.transaction
            .random_uuid_v4()
            .map_err(BridgeError::Runtime)
    }

    /// Sample the physical lease model timestamp without caching it.
    fn model_timestamp_millis(&mut self) -> i64 {
        self.transaction.model_timestamp_millis()
    }

    /// Lift one exact physical lease update.
    async fn update_work(&mut self, update: LeaseUpdate) -> Result<(), Self::Error> {
        self.transaction
            .update_work(update)
            .await
            .map_err(BridgeError::Runtime)
    }

    /// Lift the physical lease commit without retrying it.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .commit()
            .await
            .map_err(BridgeError::Runtime)
    }

    /// Lift retirement after an ambiguous physical lease commit.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .discard_failed_commit()
            .await
            .map_err(BridgeError::Runtime)
    }

    /// Lift the physical lease rollback without replacing its evidence.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .rollback()
            .await
            .map_err(BridgeError::Runtime)
    }

    /// Lift retirement after a failed physical lease rollback.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        self.transaction
            .discard_failed_rollback()
            .await
            .map_err(BridgeError::Runtime)
    }
}

/// Lift one direct reconcile run store into the accepted status bridge error boundary.
pub struct SupporterReconcileRunStoreBridge<S, A> {
    store: S,
    admission_error: PhantomData<fn() -> A>,
}

impl<S, A> SupporterReconcileRunStoreBridge<S, A> {
    /// Wrap one direct store without claiming a lease or calling its provider.
    fn new(store: S) -> Self {
        Self {
            store,
            admission_error: PhantomData,
        }
    }
}

impl<S, A> ReconcileLeaseStore for SupporterReconcileRunStoreBridge<S, A>
where
    S: ReconcileRunStore,
    A: Send,
{
    type Error = BridgeError<A, S::Error>;
    type Transaction = SupporterReconcileLeaseTransactionBridge<S::Transaction, A>;

    /// Begin the direct physical lease transaction and lift only its error type.
    async fn begin_lease(&mut self) -> Result<Self::Transaction, Self::Error> {
        self.store
            .begin_lease()
            .await
            .map(SupporterReconcileLeaseTransactionBridge::new)
            .map_err(BridgeError::Runtime)
    }

    /// Sample the direct failure clock at its original source call site.
    fn failure_now_millis(&mut self) -> i64 {
        self.store.failure_now_millis()
    }

    /// Sample the direct failure model clock at its original source call site.
    fn failure_model_timestamp_millis(&mut self) -> i64 {
        self.store.failure_model_timestamp_millis()
    }

    /// Lift the exact direct failure update without replay.
    async fn fail_work(
        &mut self,
        sql: &'static str,
        binds: Vec<LeaseBind>,
    ) -> Result<(), Self::Error> {
        self.store
            .fail_work(sql, binds)
            .await
            .map_err(BridgeError::Runtime)
    }
}

impl<S, A> ReconcileRunStore for SupporterReconcileRunStoreBridge<S, A>
where
    S: ReconcileRunStore,
    A: Send,
{
    type Subscriptions = S::Subscriptions;

    /// Lift the direct provider read without changing its environment or payload.
    async fn list_subscriptions<'a>(
        &'a mut self,
        customer: &'a str,
        environment: SupporterEnvironment,
    ) -> Result<Self::Subscriptions, Self::Error> {
        self.store
            .list_subscriptions(customer, environment)
            .await
            .map_err(BridgeError::Runtime)
    }

    /// Lift the direct fenced commit without changing a stale false result.
    async fn commit_projection<'a>(
        &'a mut self,
        key: &'a ReconcileLeaseKey,
        lease: &'a ReconcileLease,
        subscriptions: Self::Subscriptions,
    ) -> Result<bool, Self::Error> {
        self.store
            .commit_projection(key, lease, subscriptions)
            .await
            .map_err(BridgeError::Runtime)
    }
}

impl<O, R> SupporterReconcileTransport for SupporterStatusReadBridge<O, R>
where
    O: SupporterCustomerAdmissionTaskOwner + Send,
    R: SupporterReconcileDataWrite,
    AdmissionDatabaseError<O>: 'static,
    R::RequestDatabase: 'static,
    R::RunStore: 'static,
{
    type RequestDatabase =
        SupporterReconcileRequestDatabaseBridge<R::RequestDatabase, AdmissionDatabaseError<O>>;
    type RunStore = SupporterReconcileRunStoreBridge<R::RunStore, AdmissionDatabaseError<O>>;

    /// Borrow the accepted runtime owner and return its direct request database.
    fn request_database(&mut self, scope: &SupporterReconcileScope) -> Self::RequestDatabase {
        SupporterReconcileRequestDatabaseBridge::new(self.runtime_mut().request_database(scope))
    }

    /// Borrow the accepted runtime owner and return its direct run store.
    fn run_store(&mut self, key: &ReconcileLeaseKey) -> Self::RunStore {
        SupporterReconcileRunStoreBridge::new(self.runtime_mut().run_store(key))
    }
}
