use super::*;
use AuthorityJson::{Array, Boolean, Null, Number, Object, String as JString};

/// Construct an ordinary decoded provider object.
fn obj(values: Vec<(&str, AuthorityJson)>) -> AuthorityJson {
    Object(
        values
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    )
}
/// Construct a decoded provider string.
fn text(value: &str) -> AuthorityJson {
    JString(value.into())
}

/// Provide only fixture scalar authority with a trace of actual source invocation order.
#[derive(Default)]
struct Runtime {
    trace: Vec<String>,
    fail_object: bool,
}
impl RevenueCatScalarRuntime for Runtime {
    type Error = &'static str;
    // closed fixture implements the observed String coercion cases
    fn js_string(&mut self, value: Option<&AuthorityJson>) -> Result<String, Self::Error> {
        let result = match value {
            None => "undefined".into(),
            Some(Null) => "null".into(),
            Some(JString(value)) => value.clone(),
            Some(Boolean(value)) => value.to_string(),
            Some(Number(value)) => value.to_string(),
            Some(Array(values)) => values
                .iter()
                .map(|value| match value {
                    JString(value) => value.clone(),
                    Null => String::new(),
                    _ => panic!("fixture array scalar"),
                })
                .collect::<Vec<_>>()
                .join(","),
            Some(Object(_)) => {
                if self.fail_object {
                    return Err("coercion");
                }
                "[object Object]".into()
            }
        };
        self.trace.push(format!("string:{result}"));
        Ok(result)
    }
    // exact Date.parse fixture results rather than a substitute parser
    fn date_parse_millis(&mut self, value: &str) -> Option<i64> {
        self.trace.push(format!("date:{value}"));
        match value {
            "2026-01-01T00:00:00.000Z" => Some(1767225600000),
            _ => None,
        }
    }
}

/// Build a complete valid decoded row with caller-controlled test fields.
fn row(extra: Vec<(&str, AuthorityJson)>) -> AuthorityJson {
    let mut fields = vec![
        ("id", text("subscription")),
        ("product_id", text("provider-product")),
    ];
    fields.extend(extra);
    obj(fields)
}

#[test]
fn malformed_rows_and_utf16_identifier_width_do_not_coerce() {
    let mut runtime = Runtime::default();
    assert_eq!(
        normalize_revenuecat_subscription(&mut runtime, &Array(vec![])).unwrap(),
        None
    );
    let oversized = "😀".repeat(257);
    assert_eq!(
        normalize_revenuecat_subscription(
            &mut runtime,
            &obj(vec![("id", JString(oversized)), ("product_id", text("x"))])
        )
        .unwrap(),
        None
    );
    assert_eq!(
        normalize_revenuecat_subscription(
            &mut runtime,
            &obj(vec![("id", text("")), ("product_id", text("x"))])
        )
        .unwrap(),
        None
    );
    assert!(runtime.trace.is_empty());
}

#[test]
fn nested_active_storefront_product_and_utf16_entitlement_order() {
    let mut runtime = Runtime::default();
    let product = obj(vec![
        ("id", text("provider-product")),
        ("store_identifier", text("supporter-year-month")),
        ("subscription", obj(vec![("duration", Null)])),
    ]);
    let entitlements = obj(vec![(
        "items",
        Array(vec![
            obj(vec![
                ("lookup_key", text("😀")),
                ("products", obj(vec![("items", Array(vec![product]))])),
            ]),
            obj(vec![("lookup_key", text("\u{e000}"))]),
            obj(vec![("lookup_key", text(SUPPORTER_ID))]),
            obj(vec![("lookup_key", text(SUPPORTER_ID))]),
            obj(vec![("id", text("excluded")), ("state", Null)]),
            obj(vec![("lookup_key", text("")), ("id", text("not-fallback"))]),
        ]),
    )]);
    let result = normalize_revenuecat_subscription(
        &mut runtime,
        &row(vec![
            ("entitlements", entitlements),
            ("gives_access", Boolean(true)),
            ("auto_renewal_status", text("WILL_RENEW")),
            ("status", text("grace billing")),
            ("store", text("AppStore")),
            ("duration", text("p1m")),
            ("ends_at", Null),
            ("current_period_ends_at", text("12345")),
            ("updated_at", Number(12.9)),
            ("starts_at", Number(-12.9)),
        ]),
    )
    .unwrap()
    .unwrap();
    assert_eq!(result.product_identifier, "supporter-year-month");
    assert_eq!(result.plan_interval, SupporterPlanInterval::Year);
    assert_eq!(result.lifecycle_state, SupporterLifecycleState::Grace);
    assert_eq!(result.store, SupporterStore::AppStore);
    assert!(result.gives_access && result.will_renew);
    assert_eq!(
        result.entitlement_identifiers,
        [SUPPORTER_ID, "😀", "\u{e000}"]
    );
    assert_eq!(
        (
            result.active_until_ms,
            result.provider_updated_at_ms,
            result.starts_at_ms
        ),
        (Some(12345), Some(12), Some(-12))
    );
}

const SUPPORTER_ID: &str = "ferry_fyi_supporter";

#[test]
fn source_status_priority_and_independent_timestamp_evaluation() {
    let mut runtime = Runtime::default();
    let result = normalize_revenuecat_subscription(
        &mut runtime,
        &row(vec![
            ("status", text("PAST_DUE")),
            ("updated_at", text("2026-01-01T00:00:00.000Z")),
            ("ends_at", Boolean(false)),
            ("current_period_ends_at", Number(100.0)),
            ("starts_at", text("invalid")),
            ("auto_renewal_status", Array(vec![text("will_renew")])),
            ("store", Array(vec![text("stripe")])),
            ("duration", Array(vec![text("P1M")])),
            ("gives_access", Boolean(true)),
        ]),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        result.lifecycle_state,
        SupporterLifecycleState::BillingIssue
    );
    assert_eq!(result.billing_issue_at_ms, Some(1767225600000));
    assert_eq!(result.provider_updated_at_ms, result.billing_issue_at_ms);
    assert_eq!(result.active_until_ms, None);
    assert_eq!(result.starts_at_ms, None);
    assert_eq!(result.plan_interval, SupporterPlanInterval::Month);
    assert_eq!(result.store, SupporterStore::RcBilling);
    assert_eq!(
        runtime.trace,
        [
            "string:will_renew",
            "string:PAST_DUE",
            "date:2026-01-01T00:00:00.000Z",
            "string:P1M",
            "date:2026-01-01T00:00:00.000Z",
            "date:invalid",
            "string:stripe"
        ]
    );
}

#[test]
fn exact_access_boolean_lifecycle_priority_and_time_clip() {
    for (status, access, renew, expected) in [
        (
            "refund revoked",
            true,
            true,
            SupporterLifecycleState::Revoked,
        ),
        (
            "refund grace",
            true,
            true,
            SupporterLifecycleState::Refunded,
        ),
        (
            "grace billing",
            false,
            false,
            SupporterLifecycleState::Grace,
        ),
        ("expired", true, true, SupporterLifecycleState::Active),
        (
            "anything",
            true,
            false,
            SupporterLifecycleState::CancelledActive,
        ),
        ("cancelled", false, false, SupporterLifecycleState::Expired),
        (
            "other",
            false,
            false,
            SupporterLifecycleState::UnknownInactive,
        ),
    ] {
        let mut runtime = Runtime::default();
        let result = normalize_revenuecat_subscription(
            &mut runtime,
            &row(vec![
                ("status", text(status)),
                ("gives_access", Boolean(access)),
                (
                    "auto_renewal_status",
                    text(if renew {
                        "has_already_renewed"
                    } else {
                        "will_not_renew"
                    }),
                ),
                ("updated_at", Number(99.0)),
                ("ends_at", Number(MAX_DATE + 1.0)),
            ]),
        )
        .unwrap()
        .unwrap();
        assert_eq!(result.lifecycle_state, expected);
        assert_eq!(result.active_until_ms, None);
        assert_eq!(
            result.refunded_at_ms,
            (expected == SupporterLifecycleState::Refunded).then_some(99)
        );
        assert_eq!(
            result.revoked_at_ms,
            (expected == SupporterLifecycleState::Revoked).then_some(99)
        );
    }
    let result = normalize_revenuecat_subscription(
        &mut Runtime::default(),
        &row(vec![("gives_access", text("true"))]),
    )
    .unwrap()
    .unwrap();
    assert!(!result.gives_access);
}

#[test]
fn coercion_error_propagates_without_a_fabricated_subscription() {
    let mut runtime = Runtime {
        fail_object: true,
        ..Default::default()
    };
    assert_eq!(
        normalize_revenuecat_subscription(
            &mut runtime,
            &row(vec![("status", obj(vec![("toString", Null)]))])
        ),
        Err("coercion")
    );
}
