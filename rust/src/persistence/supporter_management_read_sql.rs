//! Actual Supporter management reads over the accepted runtime-authority transport.

use std::{fmt::Write, future::Future};

use crate::{
    api::supporter_management::{
        SupporterManagementAuthorityEntry, SupporterManagementAuthorityEnvironment,
        SupporterManagementAuthorityPolicy, SupporterManagementAuthoritySet,
        SupporterManagementEnvironment, SupporterManagementLifecycleState,
        SupporterManagementReadPort, SupporterManagementStore, SupporterManagementSubscription,
        SupporterManagementSubscriptionQuery,
    },
    contract::generated_supporter::SupporterEnvironment,
    persistence::supporter_runtime_read::{
        CUSTOMER_SQL, SupporterRuntimeRead, SupporterRuntimeReadError, runtime_authority,
    },
};

const MANAGEMENT_SUBSCRIPTION_SELECT: &str = r#"SELECT "billingIssueAt", "currentPeriodEndsAt", "customerId", "environment", "lifecycleState", "planInterval", "productIdentifier", "providerProjectKey", "providerSubscriptionId", "providerUpdatedAt", "refundedAt", "revokedAt", "startsAt", "store", "willRenew", "createdAt", "updatedAt" FROM "SupporterSubscriptions" AS "SupporterSubscription" WHERE "#;

/// Carry one PostgreSQL text bind without interpolating source or policy values.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SupporterManagementReadBind {
    Text(String),
}

/// Transfer one complete statement and its ordered binds to the held SQL driver.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterManagementPreparedRead {
    pub sql: String,
    pub binds: Vec<SupporterManagementReadBind>,
}

/// Retain every source predicate needed to reject an incoherent driver row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterManagementSubscriptionRow {
    pub current_period_ends_at_ms: Option<i64>,
    pub customer_id: String,
    pub environment: SupporterManagementEnvironment,
    pub lifecycle_state: SupporterManagementLifecycleState,
    pub provider_project_key: String,
    pub provider_subscription_id: String,
    pub store: SupporterManagementStore,
}

/// Execute only the management subscription statement; authority reads stay canonical.
pub trait SupporterManagementSubscriptionSqlTransport: SupporterRuntimeRead {
    /// Return rows in the exact database order established by the prepared statement.
    fn management_subscriptions(
        &mut self,
        read: SupporterManagementPreparedRead,
    ) -> impl Future<Output = Result<Vec<SupporterManagementSubscriptionRow>, Self::Error>> + Send;
}

/// Fail closed on driver errors, non-source queries, or rows outside their predicates.
#[derive(Debug, PartialEq)]
pub enum SupporterManagementReadSqlError<E> {
    Driver(E),
    Authority(SupporterRuntimeReadError<E>),
    MissingSubject,
    UnexpectedAuthorityReplay,
    UnsupportedQuery,
    IncoherentSubscription,
}

/// Adapt the accepted runtime read owner to the management preparation boundary.
pub struct SupporterManagementReadSql<'a, T> {
    transport: &'a mut T,
    subject: Option<String>,
}

impl<'a, T> SupporterManagementReadSql<'a, T> {
    /// Borrow one caller-owned read transport without selecting a physical driver.
    pub const fn new(transport: &'a mut T) -> Self {
        Self {
            transport,
            subject: None,
        }
    }
}

/// Return the exact source literal for one authorized environment.
const fn environment_literal(environment: SupporterManagementEnvironment) -> &'static str {
    match environment {
        SupporterManagementEnvironment::Production => "production",
        SupporterManagementEnvironment::Sandbox => "sandbox",
    }
}

/// Return the exact source literal for one management lifecycle predicate.
const fn lifecycle_literal(state: SupporterManagementLifecycleState) -> &'static str {
    match state {
        SupporterManagementLifecycleState::Active => "active",
        SupporterManagementLifecycleState::BillingIssue => "billing-issue",
        SupporterManagementLifecycleState::CancelledActive => "cancelled-active",
        SupporterManagementLifecycleState::Grace => "grace",
    }
}

/// Confirm that preparation retained the source's fixed non-scope predicates.
fn source_query(query: &SupporterManagementSubscriptionQuery) -> bool {
    query.lifecycle_states
        == [
            SupporterManagementLifecycleState::Active,
            SupporterManagementLifecycleState::BillingIssue,
            SupporterManagementLifecycleState::CancelledActive,
            SupporterManagementLifecycleState::Grace,
        ]
        && query.store == SupporterManagementStore::RevenueCatBilling
        && query.current_period_ends_at_desc_with_database_null_order
        && !query.scopes.is_empty()
}

/// Render the installed Sequelize statement with policy values retained as binds.
fn prepare_subscription_read(
    query: &SupporterManagementSubscriptionQuery,
) -> Option<SupporterManagementPreparedRead> {
    // refuse any caller-created variant that is not the accepted source query
    if !source_query(query) {
        return None;
    }
    let mut sql = String::from(MANAGEMENT_SUBSCRIPTION_SELECT);
    let mut binds = Vec::with_capacity(query.scopes.len() * 2 + 6);
    sql.push('(');
    // retain source authority order and duplicate OR operands
    for (index, scope) in query.scopes.iter().enumerate() {
        // separate only subsequent scope operands
        if index != 0 {
            sql.push_str(" OR ");
        }
        let environment = binds.len() + 1;
        let project = environment + 1;
        write!(
            sql,
            r#"("SupporterSubscription"."environment" = ${environment} AND "SupporterSubscription"."providerProjectKey" = ${project})"#,
        )
        .expect("writing to String");
        binds.push(SupporterManagementReadBind::Text(
            environment_literal(scope.environment).into(),
        ));
        binds.push(SupporterManagementReadBind::Text(
            scope.provider_project_key.clone(),
        ));
    }
    let customer = binds.len() + 1;
    write!(
        sql,
        r#") AND "SupporterSubscription"."customerId" = ${customer} AND "SupporterSubscription"."lifecycleState" IN ("#,
    )
    .expect("writing to String");
    binds.push(SupporterManagementReadBind::Text(query.customer_id.clone()));
    // expand the source array into the installed dialect's ordered IN operands
    for (index, state) in query.lifecycle_states.iter().enumerate() {
        // separate only subsequent lifecycle operands
        if index != 0 {
            sql.push_str(", ");
        }
        write!(sql, "${}", binds.len() + 1).expect("writing to String");
        binds.push(SupporterManagementReadBind::Text(
            lifecycle_literal(*state).into(),
        ));
    }
    write!(
        sql,
        r#") AND "SupporterSubscription"."store" = ${} ORDER BY "SupporterSubscription"."currentPeriodEndsAt" DESC;"#,
        binds.len() + 1,
    )
    .expect("writing to String");
    binds.push(SupporterManagementReadBind::Text("rc_billing".into()));
    Some(SupporterManagementPreparedRead { sql, binds })
}

/// Check every returned predicate without altering the installed database order.
fn coherent_subscription(
    row: &SupporterManagementSubscriptionRow,
    query: &SupporterManagementSubscriptionQuery,
) -> bool {
    row.customer_id == query.customer_id
        && row.store == query.store
        && query.lifecycle_states.contains(&row.lifecycle_state)
        && query.scopes.iter().any(|scope| {
            scope.environment == row.environment
                && scope.provider_project_key == row.provider_project_key
        })
}

impl<T> SupporterManagementReadPort for SupporterManagementReadSql<'_, T>
where
    T: SupporterManagementSubscriptionSqlTransport,
    T::Error: 'static,
{
    type Error = SupporterManagementReadSqlError<T::Error>;

    /// Reuse the complete installed customer query from runtime projection reads.
    async fn find_customer_id<'a>(
        &'a mut self,
        subject: &'a str,
    ) -> Result<Option<String>, Self::Error> {
        self.subject = Some(subject.into());
        self.transport
            .customer(CUSTOMER_SQL, subject)
            .await
            .map(|customer| customer.map(|row| row.id))
            .map_err(SupporterManagementReadSqlError::Driver)
    }

    /// Resolve authority through its canonical policy, switch, allowlist, and parser owner.
    async fn find_authority_policy(
        &mut self,
    ) -> Result<Option<SupporterManagementAuthorityPolicy>, Self::Error> {
        let subject = self
            .subject
            .as_deref()
            .ok_or(SupporterManagementReadSqlError::MissingSubject)?;
        let authority = runtime_authority(self.transport, Some(subject))
            .await
            .map_err(SupporterManagementReadSqlError::Authority)?;
        let entries = authority
            .scopes
            .into_iter()
            .map(|scope| SupporterManagementAuthorityEntry {
                environment: match scope.environment {
                    SupporterEnvironment::Production => {
                        SupporterManagementAuthorityEnvironment::Production
                    }
                    SupporterEnvironment::Sandbox => {
                        SupporterManagementAuthorityEnvironment::Sandbox
                    }
                },
                provider_project_key: Some(scope.provider_project_key),
                runtime_authorized: true,
            })
            .collect();
        Ok(Some(SupporterManagementAuthorityPolicy {
            authority_set: SupporterManagementAuthoritySet::Entries(entries),
        }))
    }

    /// Mark already-resolved scopes as admitted so the decomposed API cannot replay authority I/O.
    fn sandbox_runtime_enabled_value(&mut self) -> Option<String> {
        // Compatibility bridge: `runtime_authority` already sampled the physical switch and
        // allowlist in source order; the focused tests prove this synthetic value causes no replay.
        Some("true".into())
    }

    /// Fail closed if a caller attempts to replay already-resolved allowlist authority.
    async fn sandbox_allowlisted<'a>(&'a mut self, _subject: &'a str) -> Result<bool, Self::Error> {
        Err(SupporterManagementReadSqlError::UnexpectedAuthorityReplay)
    }

    /// Execute only the exact source-shaped query and reject incoherent driver rows.
    async fn find_subscriptions<'a>(
        &'a mut self,
        query: &'a SupporterManagementSubscriptionQuery,
    ) -> Result<Vec<SupporterManagementSubscription>, Self::Error> {
        let read = prepare_subscription_read(query)
            .ok_or(SupporterManagementReadSqlError::UnsupportedQuery)?;
        let rows = self
            .transport
            .management_subscriptions(read)
            .await
            .map_err(SupporterManagementReadSqlError::Driver)?;
        // fail closed rather than silently accepting rows outside the source predicate
        if rows.iter().any(|row| !coherent_subscription(row, query)) {
            return Err(SupporterManagementReadSqlError::IncoherentSubscription);
        }
        Ok(rows
            .into_iter()
            .map(|row| SupporterManagementSubscription {
                current_period_ends_at_ms: row.current_period_ends_at_ms,
                provider_subscription_id: row.provider_subscription_id,
            })
            .collect())
    }

    /// Preserve every source `new Date()` sample at the accepted clock boundary.
    fn now_millis(&mut self) -> i64 {
        self.transport.now_millis()
    }
}

#[cfg(test)]
#[path = "supporter_management_read_sql_tests.rs"]
mod tests;
