//! Read-only supporter authority and projection owner; the driver remains a held port.

use crate::contract::generated_supporter::{
    SupporterAccessState, SupporterEnvironment, SupporterLifecycleState, SupporterPlanInterval,
    SupporterSource, SupporterStore, SupporterSummary,
};
use crate::ssr::snapshot_scalars::ecmascript_iso;
use std::future::Future;

#[path = "../../spikes/js_whitespace.rs"]
mod js_whitespace;

/// Apply the shared source environment-switch coercion.
pub(super) fn switch_enabled(value: &str) -> bool {
    value
        .trim_matches(js_whitespace::is_js_whitespace)
        .eq_ignore_ascii_case("true")
}

pub const AUTHORITY_POLICY_ID: &str = "supporter-runtime-v1";
pub const SANDBOX_ALLOWLIST: &str = "supporter-sandbox-authority";

/// Read the complete source model rows without adding a sort or limit.
pub const CUSTOMER_SQL: &str = r#"SELECT "adsEnabled", "detachedAt", "id", "runtimeProjectionGeneration", "subject", "createdAt", "updatedAt" FROM "SupporterCustomers" AS "SupporterCustomer" WHERE "SupporterCustomer"."subject" = $1;"#;
pub const POLICY_SQL: &str = r#"SELECT "authorityDigest", "authoritySet", "generation", "id", "registryRevision", "createdAt", "updatedAt" FROM "SupporterAuthorityPolicies" AS "SupporterAuthorityPolicy" WHERE "SupporterAuthorityPolicy"."id" = $1;"#;
pub const ALLOWLIST_SQL: &str = r#"SELECT "name", "subject", "createdAt", "updatedAt" FROM "FeatureFlagAllowlists" AS "FeatureFlagAllowlist" WHERE "FeatureFlagAllowlist"."name" = $1 AND "FeatureFlagAllowlist"."subject" = $2;"#;

const ENTITLEMENT_SELECT: &str = r#"SELECT "accessState", "activeUntil", "customerId", "entitlementIdentifier", "environment", "lastProviderEventAt", "lastReconciledAt", "lastVerifiedAt", "lifecycleState", "primaryStore", "providerProjectKey", "reconcileGeneration", "sourceCount", "createdAt", "updatedAt" FROM "SupporterEntitlements" AS "SupporterEntitlement" WHERE "#;
const SUBSCRIPTION_SELECT: &str = r#"SELECT "billingIssueAt", "currentPeriodEndsAt", "customerId", "environment", "lifecycleState", "planInterval", "productIdentifier", "providerProjectKey", "providerSubscriptionId", "providerUpdatedAt", "refundedAt", "revokedAt", "startsAt", "store", "willRenew", "createdAt", "updatedAt" FROM "SupporterSubscriptions" AS "SupporterSubscription" WHERE "#;

/// The transport executes a closed statement with all values bound separately.
#[derive(Debug, Eq, PartialEq)]
pub struct ScopedRead {
    pub sql: String,
    pub values: Vec<String>,
}

/// Render only static model identifiers; do not interpolate policy text into SQL.
fn scoped_read(customer_id: &str, scopes: &[RuntimeScope], entitlement: bool) -> ScopedRead {
    use std::fmt::Write;
    let (select, model) = if entitlement {
        (ENTITLEMENT_SELECT, "SupporterEntitlement")
    } else {
        (SUBSCRIPTION_SELECT, "SupporterSubscription")
    };
    let mut sql = String::from(select);
    let mut values = Vec::new();
    sql.push('(');
    // retain exact scope order, including duplicate predicates
    for (index, scope) in scopes.iter().enumerate() {
        // append another OR only after the first operand
        if index != 0 {
            sql.push_str(" OR ");
        }
        let parameter = values.len() + 1;
        write!(
            sql,
            r#"("{model}"."environment" = ${parameter} AND "{model}"."providerProjectKey" = ${})"#,
            parameter + 1
        )
        .expect("writing to String");
        values.push(scope.environment.as_str().into());
        values.push(scope.provider_project_key.clone());
    }
    write!(
        sql,
        r#") AND "{model}"."customerId" = ${}"#,
        values.len() + 1
    )
    .expect("writing to String");
    values.push(customer_id.into());
    // the entitlement predicate does not appear in the subscription query
    if entitlement {
        write!(
            sql,
            r#" AND "{model}"."entitlementIdentifier" = ${}"#,
            values.len() + 1
        )
        .expect("writing to String");
        values.push(crate::contract::generated_supporter::SUPPORTER_ENTITLEMENT_IDENTIFIER.into());
    }
    sql.push(';');
    ScopedRead { sql, values }
}

/// Preserve JSON scalar types before checking the stored policy predicates.
#[derive(Clone, Debug, PartialEq)]
pub enum AuthorityJson {
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
    Array(Vec<AuthorityJson>),
    Object(Vec<(String, AuthorityJson)>),
}

impl AuthorityJson {
    /// Read the final own value of a decoded JSON property.
    fn field(&self, name: &str) -> Option<&Self> {
        match self {
            Self::Object(fields) => fields
                .iter()
                .rev()
                .find_map(|(key, value)| (key == name).then_some(value)),
            _ => None,
        }
    }
}

/// A database policy retains the precise bigint generation.
pub struct AuthorityPolicy {
    pub generation: i64,
    pub authority_set: AuthorityJson,
}

/// Ordered scope operands for the source OR predicate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuntimeScope {
    pub environment: SupporterEnvironment,
    pub provider_project_key: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuntimeAuthority {
    pub generation: i64,
    pub scopes: Vec<RuntimeScope>,
}

pub struct RuntimeCustomer {
    pub id: String,
    pub ads_enabled: bool,
    pub generation: i64,
}

pub struct RuntimeEntitlement {
    pub access_state: SupporterAccessState,
    pub active_until_millis: Option<i64>,
    pub lifecycle_state: SupporterLifecycleState,
}

pub struct RuntimeSubscription {
    pub period_ends_at_millis: Option<i64>,
    pub lifecycle_state: SupporterLifecycleState,
    pub plan_interval: SupporterPlanInterval,
    pub product_identifier: String,
    pub store: SupporterStore,
    pub will_renew: bool,
}

#[derive(Debug, PartialEq)]
pub struct RuntimeProjection {
    pub active: bool,
    pub active_until_millis: Option<i64>,
    pub lifecycle_state: SupporterLifecycleState,
    pub sources: Vec<SupporterSource>,
}

/// All storage reads preserve model row order, including repeated policy reads.
pub trait SupporterRuntimeRead: Send {
    type Error: Send;

    /// Read the unique customer by the exact account subject without allocation.
    fn customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send + 'a;

    /// Read the deployment policy row by primary key.
    fn authority_policy(
        &mut self,
        sql: &'static str,
        id: &'static str,
    ) -> impl Future<Output = Result<Option<AuthorityPolicy>, Self::Error>> + Send;

    /// Sample the environment switch at each source authority read.
    fn sandbox_runtime_switch(&mut self) -> Option<String>;

    /// Read an exact account-specific allowlist entry.
    fn sandbox_allowlist<'a>(
        &'a mut self,
        sql: &'static str,
        name: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a;

    /// Decode a legacy serialized JSON policy once using the runtime JSON authority.
    fn parse_serialized_authority(&mut self, text: &str) -> Option<AuthorityJson>;

    /// Sample the projection's default Date before performing the second policy read.
    fn now_millis(&mut self) -> i64;

    /// Read matching entitlement rows using the exact ordered scope predicates.
    fn entitlements<'a>(
        &'a mut self,
        query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeEntitlement>, Self::Error>> + Send + 'a;

    /// Read matching subscription rows using the same authority snapshot.
    fn subscriptions<'a>(
        &'a mut self,
        query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeSubscription>, Self::Error>> + Send + 'a;
}

#[derive(Debug, PartialEq)]
pub enum SupporterRuntimeReadError<E> {
    Customer(E),
    Policy(E),
    Allowlist(E),
    Entitlements(E),
    Subscriptions(E),
    InvalidDate,
}

/// Read the source's strict policy array, retaining order and duplicated scopes.
pub async fn runtime_authority<T: SupporterRuntimeRead>(
    transport: &mut T,
    subject: Option<&str>,
) -> Result<RuntimeAuthority, SupporterRuntimeReadError<T::Error>> {
    // missing policy does not read the environment or allowlist
    let Some(policy) = transport
        .authority_policy(POLICY_SQL, AUTHORITY_POLICY_ID)
        .await
        .map_err(SupporterRuntimeReadError::Policy)?
    else {
        return Ok(RuntimeAuthority {
            generation: 1,
            scopes: Vec::new(),
        });
    };
    let sandbox_allowed = transport
        .sandbox_runtime_switch()
        .is_some_and(|value| switch_enabled(&value));
    // the source short-circuits both the switch and an empty or absent subject
    let sandbox_allowed = if sandbox_allowed {
        true
    } else if let Some(subject) = subject.filter(|subject| !subject.is_empty()) {
        transport
            .sandbox_allowlist(ALLOWLIST_SQL, SANDBOX_ALLOWLIST, subject)
            .await
            .map_err(SupporterRuntimeReadError::Allowlist)?
    } else {
        false
    };
    let input = match policy.authority_set {
        AuthorityJson::String(text) => transport.parse_serialized_authority(&text),
        value => Some(value),
    };
    let scopes = match input {
        Some(AuthorityJson::Array(entries)) => entries
            .iter()
            .filter_map(|entry| {
                // only exact boolean true grants runtime authority
                if entry.field("runtimeAuthorized") != Some(&AuthorityJson::Boolean(true)) {
                    return None;
                }
                let Some(AuthorityJson::String(environment)) = entry.field("environment") else {
                    return None;
                };
                let environment = SupporterEnvironment::parse(environment)?;
                // reject a sandbox scope unless admitted by the source switch or allowlist
                if environment == SupporterEnvironment::Sandbox && !sandbox_allowed {
                    return None;
                }
                let Some(AuthorityJson::String(key)) = entry.field("providerProjectKey") else {
                    return None;
                };
                Some(RuntimeScope {
                    environment,
                    provider_project_key: key.clone(),
                })
            })
            .collect(),
        _ => Vec::new(),
    };
    Ok(RuntimeAuthority {
        generation: policy.generation,
        scopes,
    })
}

/// Read the source projection in database order without reusing the caller's authority snapshot.
pub async fn load_runtime_projection<T: SupporterRuntimeRead>(
    transport: &mut T,
    subject: &str,
    customer: &RuntimeCustomer,
) -> Result<(i64, RuntimeProjection), SupporterRuntimeReadError<T::Error>> {
    let now = transport.now_millis();
    let authority = runtime_authority(transport, Some(subject)).await?;
    // no effective scopes means neither model is queried
    let entitlements = if authority.scopes.is_empty() {
        Vec::new()
    } else {
        transport
            .entitlements(scoped_read(&customer.id, &authority.scopes, true))
            .await
            .map_err(SupporterRuntimeReadError::Entitlements)?
    };
    let active = |row: &&RuntimeEntitlement| {
        row.access_state == SupporterAccessState::Active
            && row.active_until_millis.is_none_or(|until| until > now)
    };
    let first_active = entitlements.iter().find(active);
    let active_until_millis = entitlements
        .iter()
        .filter(active)
        .filter_map(|row| row.active_until_millis)
        .max();
    let lifecycle_state = first_active
        .or(entitlements.first())
        .map_or(SupporterLifecycleState::None, |row| row.lifecycle_state);
    // subscriptions are read even when no entitlement is active
    let subscriptions = if authority.scopes.is_empty() {
        Vec::new()
    } else {
        transport
            .subscriptions(scoped_read(&customer.id, &authority.scopes, false))
            .await
            .map_err(SupporterRuntimeReadError::Subscriptions)?
    };
    let mut sources = Vec::new();
    // retain source row order and the strict expiry boundary
    for row in subscriptions {
        if matches!(
            row.lifecycle_state,
            SupporterLifecycleState::Active
                | SupporterLifecycleState::BillingIssue
                | SupporterLifecycleState::CancelledActive
                | SupporterLifecycleState::Grace
        ) && row.period_ends_at_millis.is_none_or(|until| until > now)
        {
            sources.push(SupporterSource {
                active_until: iso(row.period_ends_at_millis)?,
                lifecycle_state: row.lifecycle_state,
                plan_interval: row.plan_interval,
                product_identifier: row.product_identifier,
                store: row.store,
                will_renew: row.will_renew,
            });
        }
    }
    Ok((
        authority.generation,
        RuntimeProjection {
            active: first_active.is_some(),
            active_until_millis,
            lifecycle_state,
            sources,
        },
    ))
}

/// Match JavaScript Date serialization without masking unrepresentable dates.
fn iso<E>(millis: Option<i64>) -> Result<Option<String>, SupporterRuntimeReadError<E>> {
    millis
        .map(|value| ecmascript_iso(value).ok_or(SupporterRuntimeReadError::InvalidDate))
        .transpose()
}

/// Resolve compact supporter state without creating a billing identity.
pub async fn supporter_summary<T: SupporterRuntimeRead>(
    transport: &mut T,
    subject: &str,
) -> Result<SupporterSummary, SupporterRuntimeReadError<T::Error>> {
    let customer = transport
        .customer(CUSTOMER_SQL, subject)
        .await
        .map_err(SupporterRuntimeReadError::Customer)?;
    let authority = runtime_authority(transport, Some(subject)).await?;
    // the unmapped account never loads a projection or allocates a billing identity
    let Some(customer) = customer else {
        return Ok(SupporterSummary {
            active: false,
            active_until: None,
            ads_enabled: false,
            lifecycle_state: SupporterLifecycleState::None,
            resolved: true,
            revision: format!("v1:0:{}", authority.generation),
        });
    };
    let (_, projection) = load_runtime_projection(transport, subject, &customer).await?;
    Ok(SupporterSummary {
        active: projection.active,
        active_until: iso(projection.active_until_millis)?,
        ads_enabled: customer.ads_enabled,
        lifecycle_state: projection.lifecycle_state,
        resolved: true,
        // summary uses the FIRST authority generation despite the second projection read
        revision: format!("v1:{}:{}", customer.generation, authority.generation),
    })
}

#[cfg(test)]
#[path = "supporter_runtime_read_tests.rs"]
mod tests;
