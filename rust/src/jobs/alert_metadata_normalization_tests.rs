use super::*;

/// Build one owned JSON string fixture.
fn string(value: &str) -> AlertMetadataJsonValue {
    AlertMetadataJsonValue::String(value.to_owned())
}

/// Build one owned JSON number fixture.
fn number(value: f64) -> AlertMetadataJsonValue {
    AlertMetadataJsonValue::Number(value)
}

/// Build one dense JSON array fixture.
fn array(values: Vec<AlertMetadataJsonValue>) -> AlertMetadataJsonValue {
    AlertMetadataJsonValue::Array(values)
}

/// Build one JavaScript-ordered JSON object fixture.
fn object(entries: Vec<(&str, AlertMetadataJsonValue)>) -> AlertMetadataJsonObject {
    AlertMetadataJsonObject::new(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// Wrap one object for a nested JSON field.
fn object_value(entries: Vec<(&str, AlertMetadataJsonValue)>) -> AlertMetadataJsonValue {
    AlertMetadataJsonValue::Object(object(entries))
}

/// Return the real current wsf-core route terminal groups in source order.
fn route_groups() -> Vec<Vec<String>> {
    [
        &["16", "21"][..],
        &["4", "7"],
        &["3", "7"],
        &["12", "8"],
        &["14", "5"],
        &["11", "17"],
        &["1", "10", "13", "15", "18"],
        &["20", "9"],
        &["22", "9"],
        &["20", "22"],
    ]
    .into_iter()
    .map(|group| group.iter().map(|id| (*id).to_owned()).collect())
    .collect()
}

/// Build the actual source-oracle one-time rule with indexed and unknown fields.
fn indexed_unknown_rule(id: &str) -> AlertMetadataJsonValue {
    object_value(vec![
        ("2", string("second")),
        (
            "extra",
            object_value(vec![
                ("z", number(1.0)),
                ("a", AlertMetadataJsonValue::Null),
            ]),
        ),
        ("nickname", string("  fixture ride  ")),
        (
            "channels",
            array(vec![string("delays"), string("invalid"), string("delays")]),
        ),
        ("id", string(id)),
        ("routeKey", string("21:16")),
        ("date", string("2026-11-24")),
        ("daysOfWeek", array(vec![number(2.0), number(2.0)])),
        ("startTime", string("13:00")),
        ("endTime", string("13:00")),
        (
            "terminalIds",
            array(vec![string("16"), string("16"), string("unrelated")]),
        ),
        ("1", string("first")),
    ])
}

/// Build one valid recurring rule with optional unknown evidence.
fn recurring_rule(id: &str, channel: &str, unknown: &str) -> AlertMetadataJsonValue {
    object_value(vec![
        ("unknown", string(unknown)),
        ("channels", array(vec![string(channel)])),
        ("daysOfWeek", array(vec![number(1.0), number(2.0)])),
        ("endTime", string("24:00")),
        ("id", string(id)),
        ("routeKey", string("16:21")),
        ("startTime", string("00:00")),
        ("terminalIds", array(vec![string("16")])),
    ])
}

/// Indexed keys, unknown fields, compatibility channels, and nickname movement match source.
#[test]
fn normalizes_indexed_unknown_one_time_rule_in_javascript_order() {
    let input = object(vec![
        ("alertRules", array(vec![indexed_unknown_rule("ride")])),
        ("fcmToken", string("fixture-token")),
    ]);
    let normalized = normalize_app_metadata(&input, &route_groups()).unwrap();
    assert_eq!(
        stringify_app_metadata(normalized.raw()).unwrap(),
        r#"{"alertRules":[{"1":"first","2":"second","extra":{"z":1,"a":null},"channels":["delays","cancellations","sailing-updates"],"id":"ride","routeKey":"16:21","date":"2026-11-24","daysOfWeek":[2],"startTime":"13:00","endTime":"13:00","terminalIds":["16"],"nickname":"fixture ride"}],"fcmToken":"fixture-token"}"#
    );
    assert_eq!(
        normalized.fcm_token(),
        AlertMetadataFcmToken::String("fixture-token")
    );
    assert_eq!(normalized.typed_alert_rules().unwrap().len(), 1);
    assert!(has_app_metadata_changed(&input, normalized.raw()).unwrap());
    let repeated = normalize_app_metadata(normalized.raw(), &route_groups()).unwrap();
    assert!(!has_app_metadata_changed(normalized.raw(), repeated.raw()).unwrap());
}

/// Legacy route and terminal settings retain source order and filter ticket members.
#[test]
fn converts_legacy_route_and_terminal_settings_in_source_order() {
    let input = object(vec![
        (
            "alertSubscriptions",
            object_value(vec![
                ("16:21", array(vec![string("delays"), string("delays")])),
                ("__proto__", array(vec![string("cancellations")])),
            ]),
        ),
        ("subscribedTerminals", array(vec![string("16")])),
        (
            "tickets",
            array(vec![string("ticket-fixture"), number(2.0)]),
        ),
    ]);
    let normalized = normalize_app_metadata(&input, &route_groups()).unwrap();
    assert_eq!(
        stringify_app_metadata(normalized.raw()).unwrap(),
        r#"{"alertRules":[{"channels":["delays"],"daysOfWeek":[1,2,3,4,5,6,7],"endTime":"24:00","id":"route-alert:16:21","routeKey":"16:21","startTime":"00:00","terminalIds":["16","21"]},{"channels":["delays","cancellations","sailing-updates","wait-times","service-alerts"],"daysOfWeek":[1,2,3,4,5,6,7],"endTime":"24:00","id":"terminal-alert:16:16:21","routeKey":"16:21","startTime":"00:00","terminalIds":["16"]}],"tickets":["ticket-fixture"]}"#
    );
    assert_eq!(normalized.fcm_token(), AlertMetadataFcmToken::Missing);
}

/// Actual multi-terminal groups expand in mate order and unknown terminals remain singleton.
#[test]
fn expands_real_route_groups_and_preserves_unknown_terminal_fallback() {
    let input = object(vec![
        (
            "subscribedTerminals",
            array(vec![string("1"), string("unmapped")]),
        ),
        ("fcmToken", AlertMetadataJsonValue::Null),
        ("unknown", number(7.0)),
    ]);
    let normalized = normalize_app_metadata(&input, &route_groups()).unwrap();
    let ids = normalized
        .typed_alert_rules()
        .unwrap()
        .iter()
        .map(|rule| rule.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        [
            "terminal-alert:1:1:10",
            "terminal-alert:1:1:13",
            "terminal-alert:1:1:15",
            "terminal-alert:1:1:18",
            "terminal-alert:unmapped:unmapped",
        ]
    );
    assert_eq!(normalized.fcm_token(), AlertMetadataFcmToken::Null);
    assert!(normalized.raw().get("unknown").is_none());
}

/// Signature duplicates are skipped before a later distinct rule replaces the same ID.
#[test]
fn merges_duplicate_signatures_before_replacing_duplicate_ids() {
    let input = object(vec![(
        "alertRules",
        array(vec![
            recurring_rule("shared", "delays", "first"),
            recurring_rule("other", "delays", "duplicate-signature"),
            recurring_rule("shared", "cancellations", "replacement"),
        ]),
    )]);
    let normalized = normalize_app_metadata(&input, &route_groups()).unwrap();
    let rules = normalized.alert_rules().unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].rule().id, "shared");
    assert_eq!(
        rules[0].rule().channels,
        [AlertSubscriptionChannel::Cancellations]
    );
    let AlertMetadataJsonValue::Object(raw) = rules[0].raw() else {
        panic!("normalized rule must remain an object")
    };
    assert_eq!(raw.get("unknown"), Some(&string("replacement")));
}

/// Array-shaped subscriptions use index keys while invalid normalized rules leave an empty field.
#[test]
fn preserves_array_subscription_entries_and_empty_alert_rule_field() {
    let array_input = object(vec![(
        "alertSubscriptions",
        array(vec![array(vec![string("delays")])]),
    )]);
    let array_normalized = normalize_app_metadata(&array_input, &route_groups()).unwrap();
    assert_eq!(
        array_normalized.typed_alert_rules().unwrap()[0].id,
        "route-alert:0"
    );

    let invalid_terminal_rule = object_value(vec![
        ("channels", array(vec![string("delays")])),
        ("daysOfWeek", array(vec![number(1.0)])),
        ("endTime", string("24:00")),
        ("id", string("invalid-after-normalize")),
        ("routeKey", string("16:21")),
        ("startTime", string("00:00")),
        ("terminalIds", array(vec![string("99")])),
    ]);
    let invalid_input = object(vec![
        ("alertRules", array(vec![invalid_terminal_rule])),
        ("tickets", AlertMetadataJsonValue::Null),
        ("fcmToken", number(7.0)),
    ]);
    let invalid_normalized = normalize_app_metadata(&invalid_input, &route_groups()).unwrap();
    assert_eq!(
        stringify_app_metadata(invalid_normalized.raw()).unwrap(),
        r#"{"alertRules":[]}"#
    );
}

/// Rule replacement retains root order and exposes an explicitly empty typed slice.
#[test]
fn replaces_rules_without_moving_root_fields() {
    let input = object(vec![
        ("alertRules", array(vec![indexed_unknown_rule("ride")])),
        ("tickets", array(vec![string("ticket-fixture")])),
        ("fcmToken", string("fixture-token")),
    ]);
    let normalized = normalize_app_metadata(&input, &route_groups())
        .unwrap()
        .with_alert_rules(Vec::new());
    assert_eq!(normalized.typed_alert_rules(), Some([].as_slice()));
    assert_eq!(
        stringify_app_metadata(normalized.raw()).unwrap(),
        r#"{"alertRules":[],"tickets":["ticket-fixture"],"fcmToken":"fixture-token"}"#
    );
}

/// Change detection observes string-key order, omission, and JavaScript integer ordering.
#[test]
fn compares_exact_json_stringify_property_order() {
    let left = object(vec![("b", number(1.0)), ("a", number(2.0))]);
    let right = object(vec![("a", number(2.0)), ("b", number(1.0))]);
    assert!(has_app_metadata_changed(&left, &right).unwrap());

    let numeric_left = object(vec![("2", string("second")), ("1", string("first"))]);
    let numeric_right = object(vec![("1", string("first")), ("2", string("second"))]);
    assert!(!has_app_metadata_changed(&numeric_left, &numeric_right).unwrap());

    let omitted = AlertMetadataJsonObject::default();
    let explicit_null = object(vec![("fcmToken", AlertMetadataJsonValue::Null)]);
    assert!(has_app_metadata_changed(&omitted, &explicit_null).unwrap());
}
