//! Inert exact billing guard and customer-detachment SQL tests.

use super::*;
use std::{
    collections::VecDeque,
    future::ready,
    pin::pin,
    task::{Context, Poll, Waker},
};

const SUBJECT: &str = "fixture-subject";
const ID: &str = "00000000-0000-4000-8000-000000000007";
const NOW: i64 = 1_795_608_000_000;
const MODEL_NOW: i64 = 1_795_610_096_789;
const GENERATION: i64 = 9_007_199_254_740_993;

/// Construct one linked row allowed by the installed migration constraints.
fn customer(generation: i64) -> AccountBillingCustomer {
    AccountBillingCustomer {
        id: ID.into(),
        subject: Some(SUBJECT.into()),
        detached_at_millis: None,
        runtime_projection_generation: generation,
    }
}

/// Construct one source work fact.
fn work(state: &str) -> AccountBillingWork {
    AccountBillingWork {
        customer_id: ID.into(),
        state: state.into(),
    }
}

/// Construct one subscription fact with source Date millisecond precision.
fn subscription(state: &str, end: Option<i64>) -> AccountBillingSubscription {
    AccountBillingSubscription {
        customer_id: ID.into(),
        lifecycle_state: state.into(),
        current_period_ends_at_millis: end,
    }
}

#[derive(Debug, PartialEq)]
enum Bind {
    Text(String),
    DateMillis(i64),
    BigInt(i64),
    Null,
}

struct Driver {
    customer_rows: VecDeque<Option<AccountBillingCustomer>>,
    works: Vec<AccountBillingWork>,
    subscriptions: Vec<AccountBillingSubscription>,
    calls: Vec<(&'static str, Vec<Bind>)>,
    source_clocks: usize,
    model_clocks: usize,
    fail: Option<&'static str>,
}

impl Driver {
    /// Construct one closed transaction fixture with ordered reads.
    fn new(rows: Vec<Option<AccountBillingCustomer>>) -> Self {
        Self {
            customer_rows: rows.into(),
            works: vec![work("idle")],
            subscriptions: Vec::new(),
            calls: Vec::new(),
            source_clocks: 0,
            model_clocks: 0,
            fail: None,
        }
    }
}

impl AccountDeletionSupporterSqlTransport for Driver {
    type Error = &'static str;

    /// Record the exact current subject lock.
    fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<AccountBillingCustomer>, Self::Error>> + Send + 'a {
        assert_eq!(sql, ACCOUNT_BILLING_CUSTOMER_LOCK_SQL);
        self.calls.push((sql, vec![Bind::Text(subject.into())]));
        ready(if self.fail == Some("customer") {
            Err("customer")
        } else {
            Ok(self.customer_rows.pop_front().expect("scripted customer"))
        })
    }

    /// Record the actual ordered work lock and return only fixture rows.
    fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        customer_id: &'a str,
    ) -> impl Future<Output = Result<Vec<AccountBillingWork>, Self::Error>> + Send + 'a {
        assert_eq!(sql, ACCOUNT_BILLING_WORK_LOCK_SQL);
        self.calls.push((sql, vec![Bind::Text(customer_id.into())]));
        ready(if self.fail == Some("work") {
            Err("work")
        } else {
            Ok(std::mem::take(&mut self.works))
        })
    }

    /// Record the actual subscription lock, even when work is non-idle.
    fn lock_subscriptions<'a>(
        &'a mut self,
        sql: &'static str,
        customer_id: &'a str,
    ) -> impl Future<Output = Result<Vec<AccountBillingSubscription>, Self::Error>> + Send + 'a
    {
        assert_eq!(sql, ACCOUNT_BILLING_SUBSCRIPTION_LOCK_SQL);
        self.calls.push((sql, vec![Bind::Text(customer_id.into())]));
        ready(if self.fail == Some("subscriptions") {
            Err("subscriptions")
        } else {
            Ok(std::mem::take(&mut self.subscriptions))
        })
    }

    /// Sample one source Date.now per exact predicate or detachment.
    fn source_now_millis(&mut self) -> i64 {
        self.source_clocks += 1;
        NOW
    }

    /// Sample one model-managed update time.
    fn model_timestamp_millis(&mut self) -> i64 {
        self.model_clocks += 1;
        MODEL_NOW
    }

    /// Capture all exact dirty binds; the production driver owns affected-row proof.
    fn detach_customer<'a>(
        &'a mut self,
        sql: &'static str,
        bind: AccountBillingDetachBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        assert_eq!(sql, ACCOUNT_BILLING_DETACH_SQL);
        assert_eq!(bind.subject, None);
        self.calls.push((
            sql,
            vec![
                Bind::DateMillis(bind.detached_at_millis),
                Bind::BigInt(bind.runtime_projection_generation),
                Bind::Null,
                Bind::DateMillis(bind.updated_at_millis),
                Bind::Text(bind.customer_id),
            ],
        ));
        ready(if self.fail == Some("detach") {
            Err("detach")
        } else {
            Ok(())
        })
    }
}

/// Run only immediately settled fixture effects.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture remained pending"),
    }
}

/// Match actual source query, clock and BigInt order through repeated customer locking.
#[test]
fn source_guard_and_detach() {
    let mut driver = Driver::new(vec![Some(customer(GENERATION)), Some(customer(GENERATION))]);
    driver.subscriptions = vec![
        subscription("expired", None),
        subscription("active", Some(NOW)),
        subscription("grace", Some(NOW + 1)),
    ];
    assert_eq!(
        settle(requires_continuing_billing_acknowledgement(
            &mut driver,
            SUBJECT
        )),
        Ok(true)
    );
    assert_eq!(driver.source_clocks, 2);
    assert_eq!(
        settle(detach_supporter_customer(&mut driver, SUBJECT)),
        Ok(())
    );
    assert_eq!(driver.source_clocks, 3);
    assert_eq!(driver.model_clocks, 1);
    let labels = [
        "customer",
        "works",
        "subscriptions",
        "detach-read",
        "detach-update",
    ];
    assert_eq!(driver.calls.len(), labels.len());
    for ((sql, binds), name) in driver.calls.iter().zip(labels) {
        println!("ACCOUNT_BILLING_SQL\t{name}\t{sql}\t{binds:?}");
    }
    assert_eq!(
        driver.calls[4].1,
        [
            Bind::DateMillis(NOW),
            Bind::BigInt(GENERATION + 1),
            Bind::Null,
            Bind::DateMillis(MODEL_NOW),
            Bind::Text(ID.into())
        ]
    );
}

/// Source works and subscriptions are both locked before checking non-idle state.
#[test]
fn nonidle_work_precedes_subscription_clock() {
    let mut driver = Driver::new(vec![Some(customer(0))]);
    driver.works = vec![work("failed")];
    driver.subscriptions = vec![subscription("active", Some(NOW))];
    assert_eq!(
        settle(requires_continuing_billing_acknowledgement(
            &mut driver,
            SUBJECT
        )),
        Ok(true)
    );
    assert_eq!(driver.calls.len(), 3);
    assert_eq!(driver.source_clocks, 0);
}

/// Strict expiry, null active periods, and non-active states match source predicates.
#[test]
fn strict_period_and_null_branches() {
    let mut driver = Driver::new(vec![Some(customer(0))]);
    driver.subscriptions = vec![
        subscription("cancelled-active", Some(NOW)),
        subscription("expired", None),
    ];
    assert_eq!(
        settle(requires_continuing_billing_acknowledgement(
            &mut driver,
            SUBJECT
        )),
        Ok(false)
    );
    assert_eq!(driver.source_clocks, 1);
    let mut driver = Driver::new(vec![Some(customer(0))]);
    driver.subscriptions = vec![subscription("billing-issue", None)];
    assert_eq!(
        settle(requires_continuing_billing_acknowledgement(
            &mut driver,
            SUBJECT
        )),
        Ok(true)
    );
    assert_eq!(driver.source_clocks, 0);
}

/// An unmapped identity is repeat-safe and never creates a billing customer.
#[test]
fn missing_customer_no_dependents_or_detach() {
    let mut driver = Driver::new(vec![None, None]);
    assert_eq!(
        settle(requires_continuing_billing_acknowledgement(
            &mut driver,
            SUBJECT
        )),
        Ok(false)
    );
    assert_eq!(
        settle(detach_supporter_customer(&mut driver, SUBJECT)),
        Ok(())
    );
    assert_eq!(driver.calls.len(), 2);
    assert!(
        driver
            .calls
            .iter()
            .all(|call| call.0 == ACCOUNT_BILLING_CUSTOMER_LOCK_SQL)
    );
    assert_eq!(driver.source_clocks, 0);
    assert_eq!(driver.model_clocks, 0);
}

/// Errors fail closed, including impossible cross-customer rows and exhausted BIGINTs.
#[test]
fn failures_never_forge_acknowledgement_or_detachment() {
    let mut driver = Driver::new(vec![Some(customer(0))]);
    driver.fail = Some("subscriptions");
    driver.works = vec![work("running")];
    assert_eq!(
        settle(requires_continuing_billing_acknowledgement(
            &mut driver,
            SUBJECT
        )),
        Err(AccountDeletionBillingError::Subscriptions("subscriptions"))
    );
    assert_eq!(driver.calls.len(), 3);
    let mut driver = Driver::new(vec![Some(customer(0))]);
    driver.works[0].customer_id = "foreign-fixture".into();
    assert_eq!(
        settle(requires_continuing_billing_acknowledgement(
            &mut driver,
            SUBJECT
        )),
        Err(AccountDeletionBillingError::IncoherentRow)
    );
    let mut invalid = customer(0);
    invalid.subject = Some("foreign-fixture".into());
    let mut driver = Driver::new(vec![Some(invalid)]);
    assert_eq!(
        settle(detach_supporter_customer(&mut driver, SUBJECT)),
        Err(AccountDeletionBillingError::IncoherentRow)
    );
    assert_eq!(driver.calls.len(), 1);
    let mut driver = Driver::new(vec![Some(customer(i64::MAX))]);
    assert_eq!(
        settle(detach_supporter_customer(&mut driver, SUBJECT)),
        Err(AccountDeletionBillingError::GenerationExhausted)
    );
    assert_eq!(driver.calls.len(), 1);
    assert_eq!(driver.model_clocks, 0);
    let mut driver = Driver::new(vec![Some(customer(0))]);
    driver.fail = Some("detach");
    assert_eq!(
        settle(detach_supporter_customer(&mut driver, SUBJECT)),
        Err(AccountDeletionBillingError::Detach("detach"))
    );
}
