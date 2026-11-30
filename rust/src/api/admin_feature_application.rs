//! Connect the owner feature policy routes to the existing retained SQL read and mutation owners.

use std::future::Future;

use crate::{
    http::{
        admin_typed_confirmation::AdminConfirmationComparison,
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
    },
    persistence::{
        admin_feature_policy_sql::{
            AdminFeatureMutationFailure, AdminFeatureMutationSqlTransport, AdminFeatureReadError,
            AdminFeatureReadTaskOwner, read_admin_feature_state, update_admin_feature_state,
        },
        native_subject_policy_transaction::{
            ManagedNativePolicyError, NativeManagedPolicyDatabase,
        },
        public_feature_sql::PublicFeatureSqlTransport,
    },
};

use super::{
    admin_feature_policy::{
        AdminFeaturePolicyEffects, AdminFeaturePolicyState, AdminFeaturePolicyUpdate,
    },
    public_features::FeatureFlagName,
};

type ReadDriverError<O> =
    <<O as AdminFeatureReadTaskOwner>::Transport as PublicFeatureSqlTransport>::Error;
type MutationDriverError<D> = <D as NativeManagedPolicyDatabase>::Error;

/// Retain actual source failure stages in the request-local application boundary.
#[derive(Debug)]
pub enum AdminFeatureApplicationError<R, D> {
    Read(AdminFeatureReadError<R>),
    Mutation(ManagedNativePolicyError<D, AdminFeatureMutationFailure<D>>),
}

/// The runtime owns one independent read custodian and a retained blocking transaction task.
pub trait AdminFeatureApplicationOwner {
    type ReadOwner: AdminFeatureReadTaskOwner + Send;
    type MutationDatabase: AdminFeatureMutationSqlTransport + Send + 'static;
    type MutationReceipt: Future<
            Output = Result<
                AdminFeaturePolicyState,
                ManagedNativePolicyError<
                    MutationDriverError<Self::MutationDatabase>,
                    AdminFeatureMutationFailure<MutationDriverError<Self::MutationDatabase>>,
                >,
            >,
        > + Send;

    /// Obtain one request-local read owner from the existing runtime.
    fn read_owner(&self) -> Self::ReadOwner;

    /// Obtain a held database capability for the exact scoped policy transaction.
    fn mutation_database(&self) -> Self::MutationDatabase;

    /// Retain the transaction operation after the response observer is dropped.
    fn issue_mutation(
        &self,
        operation: impl Future<
            Output = Result<
                AdminFeaturePolicyState,
                ManagedNativePolicyError<
                    MutationDriverError<Self::MutationDatabase>,
                    AdminFeatureMutationFailure<MutationDriverError<Self::MutationDatabase>>,
                >,
            >,
        > + Send
        + 'static,
    ) -> Self::MutationReceipt;
}

/// Bind verified identity/equality and the actual feature SQL owners without selecting a driver.
pub struct AdminFeatureApplication<I, O> {
    identity: I,
    owner: O,
}

impl<I, O> AdminFeatureApplication<I, O> {
    /// Retain the existing application effect capabilities.
    pub const fn new(identity: I, owner: O) -> Self {
        Self { identity, owner }
    }
}

impl<I: OwnerIdentityEffects, O> OwnerIdentityEffects for AdminFeatureApplication<I, O> {
    type Error = I::Error;

    /// Delegate the owner cache clock unchanged.
    fn now_ms(&self) -> u64 {
        self.identity.now_ms()
    }

    /// Delegate the actual verified token lookup.
    fn user_info<'a>(
        &'a self,
        token: &'a str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'a {
        self.identity.user_info(token)
    }

    /// Delegate the existing identity fallback.
    fn user_email<'a>(
        &'a self,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'a {
        self.identity.user_email(subject)
    }
}

impl<I: AdminConfirmationComparison, O> AdminConfirmationComparison
    for AdminFeatureApplication<I, O>
{
    /// Reuse only the already-held trusted comparison primitive.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.identity.timing_safe_equal(provided, expected)
    }
}

impl<I, O> AdminFeaturePolicyEffects for AdminFeatureApplication<I, O>
where
    I: OwnerIdentityEffects + AdminConfirmationComparison,
    O: AdminFeatureApplicationOwner,
    MutationDriverError<O::MutationDatabase>: Send + 'static,
{
    type FeatureError = AdminFeatureApplicationError<
        ReadDriverError<O::ReadOwner>,
        MutationDriverError<O::MutationDatabase>,
    >;

    /// Start the existing independent flag and allowlist SQL operations through their task owner.
    fn read_feature(
        &self,
        feature: FeatureFlagName,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        let mut owner = self.owner.read_owner();
        async move {
            read_admin_feature_state(&mut owner, feature)
                .await
                .map_err(AdminFeatureApplicationError::Read)
        }
    }

    /// Execute the existing generation-linearized SQL mutation under retained task custody.
    fn update_feature(
        &self,
        feature: FeatureFlagName,
        update: AdminFeaturePolicyUpdate,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        let mut database = self.owner.mutation_database();
        let receipt = self.owner.issue_mutation(async move {
            update_admin_feature_state(&mut database, feature, &update)
        });
        async move {
            receipt
                .await
                .map_err(AdminFeatureApplicationError::Mutation)
        }
    }
}
