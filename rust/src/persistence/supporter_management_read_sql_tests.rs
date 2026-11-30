//! Closed management-read composition tests with no database or provider effects.

use super::*;
use crate::persistence::supporter_runtime_read::{
    AuthorityJson, AuthorityPolicy, RuntimeCustomer, RuntimeEntitlement, RuntimeSubscription,
    ScopedRead, SupporterRuntimeReadError,
};
use std::{
    collections::VecDeque,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

const SUBJECT: &str = "fixture-subject";
const CUSTOMER_ID: &str = "00000000-0000-4000-8000-000000000007";
const NOW: i64 = 1_795_608_000_000;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Call {
    label: &'static str,
    sql: String,
    binds: Vec<SupporterManagementReadBind>,
}

struct Driver {
    customer: Option<RuntimeCustomer>,
    policy: Option<AuthorityPolicy>,
    parsed: Option<AuthorityJson>,
    rows: Vec<SupporterManagementSubscriptionRow>,
    calls: Vec<Call>,
    trace: Vec<&'static str>,
    clocks: VecDeque<i64>,
    fail: Option<&'static str>,
}

impl Default for Driver {
    /// Build one successful source-shaped read fixture.
    fn default() -> Self {
        Self {
            customer: Some(RuntimeCustomer {
                id: CUSTOMER_ID.into(),
                ads_enabled: false,
                generation: 1,
            }),
            policy: Some(AuthorityPolicy {
                generation: 3,
                authority_set: AuthorityJson::String("fixture-serialized".into()),
            }),
            parsed: Some(AuthorityJson::Array(vec![
                authority_entry("production", "scope-alpha", true),
                authority_entry("production", "excluded", false),
                authority_entry("sandbox", "scope'quoted", true),
            ])),
            rows: vec![
                subscription(
                    SupporterManagementEnvironment::Production,
                    "scope-alpha",
                    SupporterManagementLifecycleState::Active,
                    Some(NOW),
                    "expired",
                ),
                subscription(
                    SupporterManagementEnvironment::Sandbox,
                    "scope'quoted",
                    SupporterManagementLifecycleState::Grace,
                    None,
                    "null-period",
                ),
                subscription(
                    SupporterManagementEnvironment::Production,
                    "scope-alpha",
                    SupporterManagementLifecycleState::BillingIssue,
                    Some(NOW + 1),
                    "future",
                ),
            ],
            calls: Vec::new(),
            trace: Vec::new(),
            clocks: [NOW, NOW + 1].into(),
            fail: None,
        }
    }
}

/// Build one raw JSON policy object in stored field order.
fn authority_entry(environment: &str, project: &str, authorized: bool) -> AuthorityJson {
    AuthorityJson::Object(vec![
        (
            "environment".into(),
            AuthorityJson::String(environment.into()),
        ),
        (
            "providerProjectKey".into(),
            AuthorityJson::String(project.into()),
        ),
        (
            "runtimeAuthorized".into(),
            AuthorityJson::Boolean(authorized),
        ),
    ])
}

/// Build one complete management row returned by the held SQL driver.
fn subscription(
    environment: SupporterManagementEnvironment,
    project: &str,
    lifecycle_state: SupporterManagementLifecycleState,
    current_period_ends_at_ms: Option<i64>,
    provider_subscription_id: &str,
) -> SupporterManagementSubscriptionRow {
    SupporterManagementSubscriptionRow {
        current_period_ends_at_ms,
        customer_id: CUSTOMER_ID.into(),
        environment,
        lifecycle_state,
        provider_project_key: project.into(),
        provider_subscription_id: provider_subscription_id.into(),
        store: SupporterManagementStore::RevenueCatBilling,
    }
}

/// Build the exact query emitted by accepted management preparation.
fn query() -> SupporterManagementSubscriptionQuery {
    SupporterManagementSubscriptionQuery {
        customer_id: CUSTOMER_ID.into(),
        scopes: vec![
            crate::api::supporter_management::SupporterManagementAuthorityScope {
                environment: SupporterManagementEnvironment::Production,
                provider_project_key: "scope-alpha".into(),
            },
            crate::api::supporter_management::SupporterManagementAuthorityScope {
                environment: SupporterManagementEnvironment::Sandbox,
                provider_project_key: "scope'quoted".into(),
            },
        ],
        lifecycle_states: [
            SupporterManagementLifecycleState::Active,
            SupporterManagementLifecycleState::BillingIssue,
            SupporterManagementLifecycleState::CancelledActive,
            SupporterManagementLifecycleState::Grace,
        ],
        store: SupporterManagementStore::RevenueCatBilling,
        current_period_ends_at_desc_with_database_null_order: true,
    }
}

impl SupporterRuntimeRead for Driver {
    type Error = &'static str;

    /// Capture the canonical complete customer read.
    fn customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send + 'a {
        self.calls.push(Call {
            label: "customer",
            sql: sql.into(),
            binds: vec![SupporterManagementReadBind::Text(subject.into())],
        });
        ready(if self.fail == Some("customer") {
            Err("customer")
        } else {
            Ok(self.customer.take())
        })
    }

    /// Capture the canonical singleton authority-policy read.
    fn authority_policy(
        &mut self,
        sql: &'static str,
        id: &'static str,
    ) -> impl Future<Output = Result<Option<AuthorityPolicy>, Self::Error>> + Send {
        self.calls.push(Call {
            label: "policy",
            sql: sql.into(),
            binds: vec![SupporterManagementReadBind::Text(id.into())],
        });
        ready(if self.fail == Some("policy") {
            Err("policy")
        } else {
            Ok(self.policy.take())
        })
    }

    /// Record the raw environment lookup without interpreting it in the adapter.
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        self.trace.push("switch");
        Some("false".into())
    }

    /// Capture the canonical subject allowlist read.
    fn sandbox_allowlist<'a>(
        &'a mut self,
        sql: &'static str,
        name: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        self.calls.push(Call {
            label: "allowlist",
            sql: sql.into(),
            binds: vec![
                SupporterManagementReadBind::Text(name.into()),
                SupporterManagementReadBind::Text(subject.into()),
            ],
        });
        ready(if self.fail == Some("allowlist") {
            Err("allowlist")
        } else {
            Ok(true)
        })
    }

    /// Return the canonical parser fixture only for the expected serialized value.
    fn parse_serialized_authority(&mut self, text: &str) -> Option<AuthorityJson> {
        self.trace.push("parse");
        // a different serialized value is intentionally treated as malformed JSON
        if text != "fixture-serialized" {
            return None;
        }
        self.parsed.take()
    }

    /// Return source clock samples in their exact call order.
    fn now_millis(&mut self) -> i64 {
        self.trace.push("clock");
        self.clocks.pop_front().expect("unexpected source clock")
    }

    /// Fail closed if management accidentally crosses into entitlement projection reads.
    fn entitlements<'a>(
        &'a mut self,
        _query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeEntitlement>, Self::Error>> + Send + 'a {
        ready(Err("unexpected entitlement read"))
    }

    /// Fail closed if management accidentally crosses into projection subscription reads.
    fn subscriptions<'a>(
        &'a mut self,
        _query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeSubscription>, Self::Error>> + Send + 'a {
        ready(Err("unexpected runtime subscription read"))
    }
}

impl SupporterManagementSubscriptionSqlTransport for Driver {
    /// Capture the complete prepared query and return only inert fixture rows.
    fn management_subscriptions(
        &mut self,
        read: SupporterManagementPreparedRead,
    ) -> impl Future<Output = Result<Vec<SupporterManagementSubscriptionRow>, Self::Error>> + Send
    {
        self.calls.push(Call {
            label: "subscriptions",
            sql: read.sql,
            binds: read.binds,
        });
        ready(if self.fail == Some("subscriptions") {
            Err("subscriptions")
        } else {
            Ok(std::mem::take(&mut self.rows))
        })
    }
}

/// Poll only fixture futures that deliberately settle synchronously.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture remained pending"),
    }
}

/// Match all installed reads, ordered binds, policy parsing, row order, and clock delegation.
#[test]
fn complete_actual_read_path() {
    let mut driver = Driver::default();
    {
        let mut reads = SupporterManagementReadSql::new(&mut driver);
        assert_eq!(
            settle(reads.find_customer_id(SUBJECT)),
            Ok(Some(CUSTOMER_ID.into()))
        );
        let policy = settle(reads.find_authority_policy())
            .expect("policy read")
            .expect("policy row");
        let SupporterManagementAuthoritySet::Entries(entries) = policy.authority_set else {
            panic!("unexpected invalid authority marker");
        };
        assert_eq!(entries.len(), 2);
        assert_eq!(reads.sandbox_runtime_enabled_value(), Some("true".into()));
        let rows = settle(reads.find_subscriptions(&query())).expect("subscription read");
        assert_eq!(
            rows.iter()
                .map(|row| row.provider_subscription_id.as_str())
                .collect::<Vec<_>>(),
            ["expired", "null-period", "future"]
        );
        assert_eq!(SupporterManagementReadPort::now_millis(&mut reads), NOW);
        assert_eq!(SupporterManagementReadPort::now_millis(&mut reads), NOW + 1);
    }
    assert_eq!(driver.trace, ["switch", "parse", "clock", "clock"]);
    assert_eq!(driver.calls.len(), 4);
    // expose every complete statement and ordered bind for oracle comparison
    for call in &driver.calls {
        println!(
            "SUPPORTER_MANAGEMENT_READ_SQL\t{}\t{}\t{:?}",
            call.label, call.sql, call.binds
        );
    }
}

/// Reject a preparation-created query variant before any physical subscription read.
#[test]
fn only_exact_source_query_is_executable() {
    let mut driver = Driver::default();
    let mut altered = query();
    altered.current_period_ends_at_desc_with_database_null_order = false;
    let mut reads = SupporterManagementReadSql::new(&mut driver);
    assert_eq!(
        settle(reads.find_subscriptions(&altered)),
        Err(SupporterManagementReadSqlError::UnsupportedQuery)
    );
    assert!(driver.calls.is_empty());
}

/// Reject a driver row outside its customer, scope, state, or store predicate.
#[test]
fn incoherent_subscription_fails_closed() {
    let mut driver = Driver::default();
    driver.rows[0].customer_id = "00000000-0000-4000-8000-000000000099".into();
    let mut reads = SupporterManagementReadSql::new(&mut driver);
    assert_eq!(
        settle(reads.find_subscriptions(&query())),
        Err(SupporterManagementReadSqlError::IncoherentSubscription)
    );
    assert_eq!(driver.calls.len(), 1);
}

/// Preserve the source's malformed-JSON result as an empty effective authority set.
#[test]
fn malformed_serialized_policy_has_no_entries() {
    let mut driver = Driver {
        policy: Some(AuthorityPolicy {
            generation: 3,
            authority_set: AuthorityJson::String("malformed".into()),
        }),
        ..Driver::default()
    };
    let mut reads = SupporterManagementReadSql::new(&mut driver);
    assert_eq!(
        settle(reads.find_customer_id(SUBJECT)),
        Ok(Some(CUSTOMER_ID.into()))
    );
    let policy = settle(reads.find_authority_policy())
        .expect("policy read")
        .expect("policy row");
    assert_eq!(
        policy.authority_set,
        SupporterManagementAuthoritySet::Entries(Vec::new())
    );
    assert_eq!(driver.trace, ["switch", "parse"]);
}

/// Keep physical read failures typed and prevent dependent reads after each failure.
#[test]
fn driver_failures_remain_distinct_from_coherence_failures() {
    let mut driver = Driver {
        fail: Some("customer"),
        ..Driver::default()
    };
    let mut reads = SupporterManagementReadSql::new(&mut driver);
    assert_eq!(
        settle(reads.find_customer_id(SUBJECT)),
        Err(SupporterManagementReadSqlError::Driver("customer"))
    );
    assert_eq!(driver.calls.len(), 1);
    let mut driver = Driver {
        fail: Some("policy"),
        ..Driver::default()
    };
    let mut reads = SupporterManagementReadSql::new(&mut driver);
    assert_eq!(
        settle(reads.find_customer_id(SUBJECT)),
        Ok(Some(CUSTOMER_ID.into()))
    );
    assert_eq!(
        settle(reads.find_authority_policy()),
        Err(SupporterManagementReadSqlError::Authority(
            SupporterRuntimeReadError::Policy("policy")
        ))
    );
    let mut driver = Driver {
        fail: Some("subscriptions"),
        ..Driver::default()
    };
    let mut reads = SupporterManagementReadSql::new(&mut driver);
    assert_eq!(
        settle(reads.find_subscriptions(&query())),
        Err(SupporterManagementReadSqlError::Driver("subscriptions"))
    );
}
