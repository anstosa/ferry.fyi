use super::*;
use std::{
    collections::VecDeque,
    future::ready,
    task::{Context, Poll, Waker},
};
const NOW: i64 = 1_795_608_000_000;

/// Poll the in-memory port.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture unexpectedly suspended"),
    }
}

/// Build a raw policy entry.
fn scope(environment: &str, project: &str, authorized: AuthorityJson) -> AuthorityJson {
    AuthorityJson::Object(vec![
        (
            "environment".into(),
            AuthorityJson::String(environment.into()),
        ),
        (
            "providerProjectKey".into(),
            AuthorityJson::String(project.into()),
        ),
        ("runtimeAuthorized".into(), authorized),
    ])
}

/// Build a policy at the selected revision.
fn policy(generation: i64, authority_set: AuthorityJson) -> AuthorityPolicy {
    AuthorityPolicy {
        generation,
        authority_set,
    }
}

#[derive(Default)]
struct Port {
    customer: Option<RuntimeCustomer>,
    policies: VecDeque<Option<AuthorityPolicy>>,
    sandbox: bool,
    allowed: bool,
    parsed: Option<AuthorityJson>,
    entitlements: Vec<RuntimeEntitlement>,
    subscriptions: Vec<RuntimeSubscription>,
    calls: Vec<String>,
    fail_subscriptions: bool,
}

impl SupporterRuntimeRead for Port {
    type Error = &'static str;
    // move the selected row
    fn customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send {
        assert_eq!(sql, CUSTOMER_SQL);
        self.calls.push(format!("customer:{subject}"));
        ready(Ok(self.customer.take()))
    }
    // return each independently observed policy
    fn authority_policy(
        &mut self,
        sql: &'static str,
        id: &'static str,
    ) -> impl Future<Output = Result<Option<AuthorityPolicy>, Self::Error>> + Send {
        assert_eq!(sql, POLICY_SQL);
        self.calls.push(format!("policy:{id}"));
        ready(Ok(self
            .policies
            .pop_front()
            .expect("unexpected policy read")))
    }
    // record switch timing
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        self.calls.push("switch".into());
        self.sandbox.then(|| " \u{FEFF}TrUE ".into())
    }
    // record the admission predicate
    fn sandbox_allowlist<'a>(
        &'a mut self,
        sql: &'static str,
        name: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(sql, ALLOWLIST_SQL);
        self.calls.push(format!("allowlist:{name}:{subject}"));
        ready(Ok(self.allowed))
    }
    // observe single legacy decode
    fn parse_serialized_authority(&mut self, text: &str) -> Option<AuthorityJson> {
        self.calls.push(format!("parse:{text}"));
        self.parsed.take()
    }
    // freeze the default date
    fn now_millis(&mut self) -> i64 {
        self.calls.push("clock".into());
        NOW
    }
    // preserve scoped query operands
    fn entitlements(
        &mut self,
        query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeEntitlement>, Self::Error>> + Send {
        self.calls.push(format!("entitlements:{query:?}"));
        ready(Ok(std::mem::take(&mut self.entitlements)))
    }
    // preserve the second query snapshot
    fn subscriptions(
        &mut self,
        query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeSubscription>, Self::Error>> + Send {
        self.calls.push(format!("subscriptions:{query:?}"));
        ready(if self.fail_subscriptions {
            Err("subscription")
        } else {
            Ok(std::mem::take(&mut self.subscriptions))
        })
    }
}

/// Construct the compact account.
fn customer() -> RuntimeCustomer {
    RuntimeCustomer {
        id: "id".into(),
        ads_enabled: true,
        generation: 9_007_199_254_740_993,
    }
}

/// Construct one entitlement.
fn entitlement(
    active: bool,
    until: Option<i64>,
    state: SupporterLifecycleState,
) -> RuntimeEntitlement {
    RuntimeEntitlement {
        access_state: if active {
            SupporterAccessState::Active
        } else {
            SupporterAccessState::Inactive
        },
        active_until_millis: until,
        lifecycle_state: state,
    }
}

/// Construct one private subscription.
fn subscription(
    until: Option<i64>,
    state: SupporterLifecycleState,
    product: &str,
) -> RuntimeSubscription {
    RuntimeSubscription {
        period_ends_at_millis: until,
        lifecycle_state: state,
        plan_interval: SupporterPlanInterval::Month,
        product_identifier: product.into(),
        store: SupporterStore::Unknown,
        will_renew: true,
    }
}

#[test]
fn unmapped_missing_authority_never_reads_switch_or_clock() {
    let mut port = Port {
        policies: [None].into(),
        ..Default::default()
    };
    let summary = run(supporter_summary(&mut port, "subject")).unwrap();
    assert_eq!(summary.revision, "v1:0:1");
    assert!(!summary.active && !summary.ads_enabled && summary.resolved);
    assert_eq!(
        port.calls,
        ["customer:subject", "policy:supporter-runtime-v1"]
    );
}

#[test]
fn authority_preserves_strict_types_and_order_and_legacy_decode() {
    let mut port = Port {
        policies: [Some(policy(
            9_007_199_254_740_995,
            AuthorityJson::String("legacy".into()),
        ))]
        .into(),
        parsed: Some(AuthorityJson::Array(vec![
            scope("sandbox", "sandbox", AuthorityJson::Boolean(true)),
            scope("production", "first", AuthorityJson::Boolean(true)),
            scope("production", "wrong", AuthorityJson::String("true".into())),
            scope("invalid", "wrong", AuthorityJson::Boolean(true)),
            AuthorityJson::Null,
            scope("production", "first", AuthorityJson::Boolean(true)),
        ])),
        ..Default::default()
    };
    let result = run(runtime_authority(&mut port, Some("subject"))).unwrap();
    assert_eq!(result.generation, 9_007_199_254_740_995);
    assert_eq!(
        result.scopes,
        vec![
            RuntimeScope {
                environment: SupporterEnvironment::Production,
                provider_project_key: "first".into()
            };
            2
        ]
    );
    assert_eq!(
        port.calls,
        [
            "policy:supporter-runtime-v1",
            "switch",
            "allowlist:supporter-sandbox-authority:subject",
            "parse:legacy"
        ]
    );
}

#[test]
fn projection_uses_fresh_authority_strict_expiry_first_row_and_max_date() {
    use SupporterLifecycleState::{
        Active, BillingIssue, CancelledActive, Expired, Grace, Refunded,
    };
    let first = policy(9, AuthorityJson::Array(vec![]));
    let second = policy(
        10,
        AuthorityJson::Array(vec![scope(
            "sandbox",
            "admitted",
            AuthorityJson::Boolean(true),
        )]),
    );
    let mut port = Port {
        customer: Some(customer()),
        policies: [Some(first), Some(second)].into(),
        allowed: true,
        entitlements: vec![
            entitlement(true, Some(NOW), Expired),
            entitlement(true, None, Grace),
            entitlement(true, Some(NOW + 500), Active),
            entitlement(false, Some(NOW + 900), Active),
        ],
        subscriptions: vec![
            subscription(Some(NOW), Active, "expired"),
            subscription(None, CancelledActive, "retained"),
            subscription(Some(NOW + 100), BillingIssue, "also"),
            subscription(None, Refunded, "inactive"),
        ],
        ..Default::default()
    };
    let summary = run(supporter_summary(&mut port, "subject")).unwrap();
    assert_eq!(summary.revision, "v1:9007199254740993:9");
    assert_eq!(summary.lifecycle_state, Grace);
    assert_eq!(
        summary.active_until.as_deref(),
        Some("2026-11-25T12:00:00.500Z")
    );
    assert!(summary.active && summary.ads_enabled);
    assert_eq!(
        &port.calls[..7],
        [
            "customer:subject",
            "policy:supporter-runtime-v1",
            "switch",
            "allowlist:supporter-sandbox-authority:subject",
            "clock",
            "policy:supporter-runtime-v1",
            "switch"
        ]
    );
    assert!(port.calls[8].contains("admitted") && port.calls[9].contains("admitted"));
}

#[test]
fn no_scopes_and_environment_short_circuit() {
    let mut port = Port {
        policies: [Some(policy(2, AuthorityJson::String("invalid".into())))].into(),
        sandbox: true,
        ..Default::default()
    };
    let (generation, projection) =
        run(load_runtime_projection(&mut port, "subject", &customer())).unwrap();
    assert_eq!(generation, 2);
    assert!(!projection.active && projection.sources.is_empty());
    assert_eq!(
        port.calls,
        [
            "clock",
            "policy:supporter-runtime-v1",
            "switch",
            "parse:invalid"
        ]
    );
}

#[test]
fn inactive_entitlement_uses_first_row_and_sources_remain_independent() {
    use SupporterLifecycleState::{Active, Expired, Grace, Refunded};
    let mut port = Port {
        policies: [Some(policy(
            3,
            AuthorityJson::Array(vec![scope(
                "production",
                "scope",
                AuthorityJson::Boolean(true),
            )]),
        ))]
        .into(),
        entitlements: vec![
            entitlement(false, None, Refunded),
            entitlement(true, Some(NOW), Expired),
        ],
        subscriptions: vec![
            subscription(None, Grace, "one"),
            subscription(Some(NOW + 100), Active, "two"),
            subscription(Some(NOW), Active, "excluded"),
        ],
        ..Default::default()
    };
    let (_, projection) = run(load_runtime_projection(&mut port, "subject", &customer())).unwrap();
    assert_eq!(projection.lifecycle_state, Refunded);
    assert!(!projection.active);
    assert_eq!(projection.active_until_millis, None);
    assert_eq!(
        projection
            .sources
            .iter()
            .map(|source| source.product_identifier.as_str())
            .collect::<Vec<_>>(),
        ["one", "two"]
    );
}

#[test]
fn subscription_failure_is_not_hidden_by_compact_summary() {
    let make_policy = || {
        Some(policy(
            3,
            AuthorityJson::Array(vec![scope(
                "production",
                "scope",
                AuthorityJson::Boolean(true),
            )]),
        ))
    };
    let mut port = Port {
        customer: Some(customer()),
        policies: [make_policy(), make_policy()].into(),
        fail_subscriptions: true,
        ..Default::default()
    };
    assert_eq!(
        run(supporter_summary(&mut port, "subject")),
        Err(SupporterRuntimeReadError::Subscriptions("subscription"))
    );
}

// Emit the exact prepared SQL and logical operands for the installed source oracle.
#[test]
fn installed_statements() {
    let subject = "fixture-subject";
    let id = "00000000-0000-4000-8000-000000000007";
    let scopes = [RuntimeScope {
        environment: SupporterEnvironment::Production,
        provider_project_key: "scope".into(),
    }];
    let entitlements = scoped_read(id, &scopes, true);
    let subscriptions = scoped_read(id, &scopes, false);
    assert_eq!(
        entitlements.values,
        ["production", "scope", id, "ferry_fyi_supporter"]
    );
    assert_eq!(subscriptions.values, ["production", "scope", id]);
    println!("SUPPORTER_RUNTIME_SQL\tSupporterCustomer\t{CUSTOMER_SQL}\t{subject}");
    println!(
        "SUPPORTER_RUNTIME_SQL\tSupporterAuthorityPolicy\t{POLICY_SQL}\t{AUTHORITY_POLICY_ID}"
    );
    println!(
        "SUPPORTER_RUNTIME_SQL\tFeatureFlagAllowlist\t{ALLOWLIST_SQL}\t{SANDBOX_ALLOWLIST},{subject}"
    );
    println!(
        "SUPPORTER_RUNTIME_SQL\tSupporterEntitlement\t{}\t{}",
        entitlements.sql,
        entitlements.values.join(",")
    );
    println!(
        "SUPPORTER_RUNTIME_SQL\tSupporterSubscription\t{}\t{}",
        subscriptions.sql,
        subscriptions.values.join(",")
    );
    let quoted_key = "project'quoted";
    let multi = scoped_read(
        id,
        &[
            scopes[0].clone(),
            RuntimeScope {
                environment: SupporterEnvironment::Sandbox,
                provider_project_key: quoted_key.into(),
            },
        ],
        false,
    );
    assert!(!multi.sql.contains(quoted_key));
    assert_eq!(
        multi.values,
        ["production", "scope", "sandbox", quoted_key, id]
    );
    assert!(multi.sql.contains(" OR "));
    println!(
        "SUPPORTER_RUNTIME_SQL\tSupporterSubscriptionMulti\t{}\t{}",
        multi.sql,
        multi.values.join(",")
    );
}
