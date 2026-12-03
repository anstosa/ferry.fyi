//! Held prepared SQL ownership for the anonymous feature find-or-create path.

use std::future::Future;

use super::keyed_find_or_create::{
    KeyedFindOrCreateError, KeyedFindOrCreatePort, KeyedReadScope, keyed_find_or_create,
};
use crate::api::{
    public_content_read::StartedPublicRead,
    public_feature_read::PublicFeatureReadEffects,
    public_features::{
        FeatureFlagName, FeatureFlagReadRequest, FeatureFlagRow, PUBLIC_FEATURE_READS,
    },
};

/// Preserve the installed FeatureFlag model primary-key read with a bound name.
pub const PUBLIC_FEATURE_SELECT_SQL: &str = r#"SELECT "enabled", "killSwitch", "name", "serverPolicyGeneration", "createdAt", "updatedAt" FROM "FeatureFlags" AS "FeatureFlag" WHERE "FeatureFlag"."name" = $1;"#;

/// Bind name, enabled, kill switch, generation and one model-managed timestamp.
pub const PUBLIC_FEATURE_CREATE_SQL: &str = r#"INSERT INTO "FeatureFlags" ("name", "enabled", "killSwitch", "serverPolicyGeneration", "createdAt", "updatedAt") VALUES ($1, $2, $3, $4, $5, $5) ON CONFLICT ("name") DO NOTHING RETURNING "enabled", "killSwitch", "name", "serverPolicyGeneration", "createdAt", "updatedAt";"#;

/// Retain the exact source defaults and one creation clock sample.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicFeatureCreateBind {
    pub request: FeatureFlagReadRequest,
    pub created_updated_at_millis: i64,
}

/// Preserve invalid caller requests and real source failures as separate outcomes.
#[derive(Debug, Eq, PartialEq)]
pub enum PublicFeatureSqlError<E> {
    NoncanonicalRequest,
    Keyed(KeyedFindOrCreateError<E>),
    ExecutionUnavailable,
}

/// The future PostgreSQL adapter owns transaction and row decoding, never private allowlists.
pub trait PublicFeatureSqlTransport: Send {
    type Error: Send + 'static;
    type Transaction: Send + 'static;

    /// Acquire the internal transaction used by ordinary feature getFlag.
    fn begin_feature_flag(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// Return at most one exact model row, projecting only public flag booleans.
    fn select_feature_flag<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        request: FeatureFlagReadRequest,
    ) -> impl Future<Output = Result<Option<FeatureFlagRow>, Self::Error>> + Send + 'a;

    /// Sample the source creation time only when no primary-key row exists.
    fn sample_feature_flag_create_millis(&mut self) -> i64;

    /// Return the created row or None only for the exact name conflict.
    fn insert_feature_flag<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: PublicFeatureCreateBind,
    ) -> impl Future<Output = Result<Option<FeatureFlagRow>, Self::Error>> + Send + 'a;

    /// Observe the internal transaction final commit even after a body failure.
    fn commit_feature_flag(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

struct FeatureFlagPort<'a, T>(&'a mut T);

impl<T: PublicFeatureSqlTransport> KeyedFindOrCreatePort for FeatureFlagPort<'_, T> {
    type Request = FeatureFlagReadRequest;
    type Row = FeatureFlagRow;
    type Error = T::Error;
    type Transaction = T::Transaction;

    /// Use the actual feature transaction owner.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.0.begin_feature_flag()
    }

    /// Preserve the same initial or outside scope from the keyed owner.
    fn select<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        request: Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        self.0
            .select_feature_flag(scope, PUBLIC_FEATURE_SELECT_SQL, request)
    }

    /// Bind the canonical feature defaults and one clock sample on the creation branch.
    fn create<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        request: Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        let bind = PublicFeatureCreateBind {
            request,
            created_updated_at_millis: self.0.sample_feature_flag_create_millis(),
        };
        self.0
            .insert_feature_flag(transaction, PUBLIC_FEATURE_CREATE_SQL, bind)
    }

    /// Close the same transaction through the shared source finally semantics.
    fn commit(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0.commit_feature_flag(transaction)
    }
}

/// Read exactly one canonical public flag under the shared keyed transaction owner.
pub async fn load_public_feature_flag<T: PublicFeatureSqlTransport>(
    transport: &mut T,
    request: FeatureFlagReadRequest,
) -> Result<FeatureFlagRow, PublicFeatureSqlError<T::Error>> {
    // no mismatched default fields or other names can reach a database effect
    if !PUBLIC_FEATURE_READS.contains(&request) {
        return Err(PublicFeatureSqlError::NoncanonicalRequest);
    }
    keyed_find_or_create(&mut FeatureFlagPort(transport), request)
        .await
        .map_err(PublicFeatureSqlError::Keyed)
}

/// Runtime owner contract: each issued operation outlives a dropped waiter receipt.
pub trait PublicFeatureSqlTaskOwner {
    type Transport: PublicFeatureSqlTransport + 'static;
    type Read: StartedPublicRead<
            Output = FeatureFlagRow,
            Error = PublicFeatureSqlError<<Self::Transport as PublicFeatureSqlTransport>::Error>,
        >;

    /// Retain a separate driver capability without checking out a connection yet.
    fn transport(&mut self, name: FeatureFlagName) -> Self::Transport;

    /// Admit the actual owned SQL future before exposing a noncanceling receipt.
    fn issue(
        &mut self,
        operation: impl Future<
            Output = Result<
                FeatureFlagRow,
                PublicFeatureSqlError<<Self::Transport as PublicFeatureSqlTransport>::Error>,
            >,
        > + Send
        + 'static,
    ) -> Self::Read;
}

/// Connect the anonymous read service directly to its actual held SQL owner.
pub struct PublicFeatureSqlEffects<O> {
    owner: O,
}

impl<O> PublicFeatureSqlEffects<O> {
    /// Retain the executor capability without selecting a runtime or driver.
    pub fn new(owner: O) -> Self {
        Self { owner }
    }
}

impl<O: PublicFeatureSqlTaskOwner> PublicFeatureReadEffects for PublicFeatureSqlEffects<O> {
    type Error = PublicFeatureSqlError<<O::Transport as PublicFeatureSqlTransport>::Error>;
    type Read = O::Read;

    /// Start the exact source flag owner under detached custody.
    fn start_public_flag(&mut self, request: FeatureFlagReadRequest) -> Self::Read {
        // reject altered defaults before obtaining even a transport capability
        if !PUBLIC_FEATURE_READS.contains(&request) {
            return self.owner.issue(std::future::ready(Err(
                PublicFeatureSqlError::NoncanonicalRequest,
            )));
        }
        let mut transport = self.owner.transport(request.name);
        self.owner
            .issue(async move { load_public_feature_flag(&mut transport, request).await })
    }
}

#[cfg(test)]
#[path = "public_feature_sql_tests.rs"]
pub(crate) mod tests;
