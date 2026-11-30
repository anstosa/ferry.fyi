use super::*;

#[derive(Clone, Debug, PartialEq)]
enum Call {
    Project(u64),
    Local,
}

struct Clock {
    calls: Vec<Call>,
    fail_at: Option<u64>,
    local_time: Option<AlertRuleSourceTime>,
    now: f64,
    projections: Vec<(u64, Option<AlertRulePacificTime>)>,
}

impl Clock {
    /// Construct one deterministic Pacific projection authority.
    fn new(now: f64) -> Self {
        Self {
            calls: Vec::new(),
            fail_at: None,
            local_time: None,
            now,
            projections: Vec::new(),
        }
    }

    /// Assign one Pacific civil projection to an epoch instant.
    fn with_time(mut self, epoch_seconds: f64, time: AlertRulePacificTime) -> Self {
        self.projections.push((epoch_seconds.to_bits(), Some(time)));
        self
    }

    /// Reject one timezone projection through the typed authority error.
    fn with_failure(mut self, epoch_seconds: f64) -> Self {
        self.fail_at = Some(epoch_seconds.to_bits());
        self
    }

    /// Assign the distinct runtime-local `DateTime.local()` projection.
    fn with_local_time(mut self, time: AlertRuleSourceTime) -> Self {
        self.local_time = Some(time);
        self
    }
}

impl AlertRulePacificClock for Clock {
    type Error = &'static str;

    /// Return one configured Pacific projection without a runtime timezone.
    fn project_pacific_time(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Option<AlertRulePacificTime>, Self::Error> {
        self.calls.push(Call::Project(epoch_seconds.to_bits()));
        // retain a distinct runtime authority rejection
        if self.fail_at == Some(epoch_seconds.to_bits()) {
            return Err("timezone unavailable");
        }
        Ok(self
            .projections
            .iter()
            .find_map(|(instant, time)| (*instant == epoch_seconds.to_bits()).then(|| time.clone()))
            .flatten())
    }

    /// Return runtime-local civil fields through their distinct source path.
    fn current_local_time(&mut self) -> Result<Option<AlertRuleSourceTime>, Self::Error> {
        self.calls.push(Call::Local);
        // retain a distinct local-clock authority rejection
        if self.fail_at == Some(self.now.to_bits()) {
            return Err("timezone unavailable");
        }
        Ok(self.local_time.clone())
    }
}

/// Construct one admitted Pacific civil value.
fn pacific(date: &str, weekday: u8, hour: u8, minute: u8, second: u8) -> AlertRulePacificTime {
    AlertRulePacificTime::new(date.to_owned(), weekday, hour, minute, second)
        .expect("valid fixture time")
}

/// Construct one decoded string value.
fn string(value: &str) -> AlertRuleJsonValue {
    AlertRuleJsonValue::String(value.to_owned())
}

/// Construct one decoded number array.
fn numbers(values: &[f64]) -> AlertRuleJsonValue {
    AlertRuleJsonValue::Array(
        values
            .iter()
            .copied()
            .map(AlertRuleJsonValue::Number)
            .collect(),
    )
}

/// Construct one decoded string array.
fn strings(values: &[&str]) -> AlertRuleJsonValue {
    AlertRuleJsonValue::Array(values.iter().map(|value| string(value)).collect())
}

/// Construct one valid recurring raw rule with optional extra fields.
fn raw_rule(mut extras: Vec<(&str, AlertRuleJsonValue)>) -> AlertRuleJsonValue {
    let mut entries = vec![
        ("id", string("morning")),
        ("routeKey", string("14:5")),
        ("startTime", string("06:00")),
        ("endTime", string("07:30")),
        ("channels", strings(&["delays"])),
        ("daysOfWeek", numbers(&[1.0, 2.0, 3.0, 4.0, 5.0])),
        ("terminalIds", strings(&["14"])),
    ];
    entries.append(&mut extras);
    AlertRuleJsonValue::Object(AlertRuleJsonObject::new(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    ))
}

/// Construct one typed rule for matching fixtures.
fn typed_rule() -> AlertRule {
    AlertRule {
        channels: vec![AlertSubscriptionChannel::Delays],
        date: None,
        days_of_week: WEEKDAY_DAYS.to_vec(),
        enabled: None,
        end_time: "07:30".to_owned(),
        id: "morning".to_owned(),
        nickname: None,
        route_key: "14:5".to_owned(),
        start_time: "06:00".to_owned(),
        terminal_ids: vec!["14".to_owned()],
    }
}

#[test]
fn channels_times_dates_and_route_keys_preserve_source_compatibility() {
    let canonical_channel: crate::contract::generated_alert_subscriptions::AlertSubscriptionChannel =
        AlertSubscriptionChannel::Delays;
    let policy_channel: AlertSubscriptionChannel = canonical_channel;
    assert_eq!(policy_channel, AlertSubscriptionChannel::Delays);
    assert_eq!(
        ALERT_SUBSCRIPTION_CHANNELS[0],
        AlertSubscriptionChannel::Delays
    );
    assert_eq!(
        AlertSubscriptionChannel::Cancellations.as_str(),
        "cancellations"
    );
    assert_eq!(
        AlertSubscriptionChannel::SailingUpdates.label(),
        "Sailing updates"
    );
    assert_eq!(
        alert_subscription_channel("service-alerts"),
        Some(AlertSubscriptionChannel::ServiceAlerts)
    );
    assert_eq!(alert_subscription_channel("bad"), None);
    assert!(is_alert_rule_time("00:00"));
    assert!(is_alert_rule_time("24:00"));
    assert!(!is_alert_rule_time("24:01"));
    assert!(!is_alert_rule_time("9:00"));
    assert!(is_alert_rule_date("2026-99-99"));
    assert!(!is_alert_rule_date("2026-9-09"));
    assert_eq!(get_alert_rule_time_seconds("01:02"), 3_720);

    let supplementary = "\u{10000}".to_owned();
    let private = "\u{e000}".to_owned();
    assert_eq!(
        get_route_subscription_key(&[private, supplementary.clone(), supplementary]),
        "𐀀:𐀀:"
    );
    let subscriptions = vec![("14:5".to_owned(), vec![AlertSubscriptionChannel::Delays])];
    assert!(has_route_subscription(
        Some(&subscriptions),
        &["5".to_owned(), "14".to_owned()]
    ));
}

/// Reject impossible source projection dates without tightening raw rule compatibility.
#[test]
fn source_time_requires_a_real_gregorian_date() {
    assert!(AlertRuleSourceTime::new("2024-02-29".to_owned(), 4, 12, 0, 0).is_some());
    assert!(AlertRuleSourceTime::new("2000-02-29".to_owned(), 2, 12, 0, 0).is_some());
    assert!(AlertRuleSourceTime::new("1900-02-29".to_owned(), 4, 12, 0, 0).is_none());
    assert!(AlertRuleSourceTime::new("2026-02-30".to_owned(), 1, 12, 0, 0).is_none());
    assert!(AlertRuleSourceTime::new("2026-04-31".to_owned(), 5, 12, 0, 0).is_none());
    assert!(AlertRuleSourceTime::new("2026-13-01".to_owned(), 5, 12, 0, 0).is_none());
    assert!(is_alert_rule_date("2026-99-99"));
}

#[test]
fn ordered_json_applies_integer_keys_and_duplicate_overwrite_without_moving_strings() {
    let object = AlertRuleJsonObject::new(vec![
        ("10".to_owned(), string("ten")),
        ("name".to_owned(), string("first")),
        ("2".to_owned(), string("two")),
        ("name".to_owned(), string("second")),
        ("01".to_owned(), string("not-index")),
    ]);
    assert_eq!(
        object
            .entries()
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        vec!["2", "10", "name", "01"]
    );
    assert_eq!(object.get("name"), Some(&string("second")));
}

#[test]
fn raw_validation_allows_invalid_channel_neighbors_but_rejects_other_invalid_fields() {
    let mut valid = raw_rule(Vec::new());
    let AlertRuleJsonValue::Object(object) = &mut valid else {
        unreachable!();
    };
    object.set(
        "channels",
        strings(&["bad-channel", "delays", "bad-channel"]),
    );
    assert!(is_alert_rule(&valid));
    assert_eq!(
        normalize_alert_rule(&valid).unwrap().rule().channels,
        vec![AlertSubscriptionChannel::Delays]
    );

    let mut invalid = valid.clone();
    // mutate one field at a time so every invalid shape is independently observed
    if let AlertRuleJsonValue::Object(object) = &mut invalid {
        object.set("enabled", AlertRuleJsonValue::Null);
    }
    assert!(!is_alert_rule(&invalid));
    // restore the optional field before testing weekday validation
    if let AlertRuleJsonValue::Object(object) = &mut invalid {
        object.delete("enabled");
        object.set("daysOfWeek", numbers(&[1.5]));
    }
    assert!(!is_alert_rule(&invalid));
    // restore weekdays before testing the empty terminal list
    if let AlertRuleJsonValue::Object(object) = &mut invalid {
        object.set("daysOfWeek", numbers(&[1.0]));
        object.set("terminalIds", AlertRuleJsonValue::Array(Vec::new()));
    }
    assert!(!is_alert_rule(&invalid));
    // restore terminals before testing the inverted time range
    if let AlertRuleJsonValue::Object(object) = &mut invalid {
        object.set("terminalIds", strings(&["14"]));
        object.set("startTime", string("08:00"));
        object.set("endTime", string("07:00"));
    }
    assert!(!is_alert_rule(&invalid));
}

#[test]
fn normalization_preserves_unknowns_array_order_and_exact_nickname_key_movement() {
    let mut raw = raw_rule(vec![
        ("nickname", string("\u{feff} Morning commute \u{feff}")),
        ("extra", strings(&["kept", "ordered"])),
        ("date", string("2026-07-06")),
        ("2", string("integer-first")),
    ]);
    let AlertRuleJsonValue::Object(object) = &mut raw else {
        unreachable!();
    };
    object.set("channels", strings(&["delays", "bad", "delays"]));
    object.set("daysOfWeek", numbers(&[7.0, 1.0, 1.0]));
    object.set("routeKey", string(":𐀀"));
    object.set("terminalIds", strings(&["", "missing", "𐀀", ""]));
    object.set("startTime", string("06:45"));
    object.set("endTime", string("06:45"));

    let normalized = normalize_alert_rule(&raw).expect("valid normalized rule");
    assert_eq!(
        normalized.rule().channels,
        vec![
            AlertSubscriptionChannel::Delays,
            AlertSubscriptionChannel::Cancellations,
            AlertSubscriptionChannel::SailingUpdates,
        ]
    );
    assert_eq!(normalized.rule().days_of_week, vec![1.0, 7.0]);
    assert_eq!(normalized.rule().route_key, "𐀀:");
    assert_eq!(normalized.rule().terminal_ids, vec!["", "𐀀"]);
    assert_eq!(
        normalized.rule().nickname.as_deref(),
        Some("Morning commute")
    );
    assert!(is_alert_rule(normalized.raw()));
    let AlertRuleJsonValue::Object(object) = normalized.raw() else {
        unreachable!();
    };
    let keys = object
        .entries()
        .iter()
        .map(|(key, _)| key.as_str())
        .collect::<Vec<_>>();
    assert_eq!(keys.first(), Some(&"2"));
    assert_eq!(keys.last(), Some(&"nickname"));
    assert_eq!(object.get("extra"), Some(&strings(&["kept", "ordered"])));
}

#[test]
fn ecmascript_trim_preserves_nel_while_removing_bom() {
    let bom = normalize_typed_alert_rule(AlertRule {
        nickname: Some("\u{feff}name\u{feff}".to_owned()),
        ..typed_rule()
    });
    assert_eq!(bom.nickname.as_deref(), Some("name"));
    let nel = normalize_typed_alert_rule(AlertRule {
        nickname: Some("\u{0085}name\u{0085}".to_owned()),
        ..typed_rule()
    });
    assert_eq!(nel.nickname.as_deref(), Some("\u{0085}name\u{0085}"));
}

#[test]
fn matching_projects_all_departures_then_applies_route_direction_date_day_and_time() {
    let rule = typed_rule();
    let terminal_ids = vec!["5".to_owned(), "14".to_owned()];
    let departures = [100.0, 200.0];
    let mut clock = Clock::new(999.0)
        .with_time(100.0, pacific("2026-07-05", 7, 6, 45, 0))
        .with_time(200.0, pacific("2026-07-06", 1, 7, 30, 0));

    assert_eq!(
        has_alert_rule_subscription(
            Some(std::slice::from_ref(&rule)),
            AlertRuleMatchInput {
                channel: Some(AlertSubscriptionChannel::Delays),
                current_time: AlertRuleCurrentTime::Omitted,
                departure_terminal_id: Some("14"),
                departure_times: Some(&departures),
                one_time_only: false,
                terminal_ids: &terminal_ids,
            },
            &mut clock,
        ),
        Ok(true)
    );
    assert_eq!(
        clock.calls,
        vec![
            Call::Project(100.0_f64.to_bits()),
            Call::Project(200.0_f64.to_bits())
        ]
    );

    let mut dated = rule.clone();
    dated.date = Some("2026-07-13".to_owned());
    let mut clock = Clock::new(0.0).with_time(200.0, pacific("2026-07-06", 1, 7, 30, 0));
    assert!(
        !is_matching_alert_rule(
            &dated,
            AlertRuleMatchInput {
                channel: Some(AlertSubscriptionChannel::Delays),
                current_time: AlertRuleCurrentTime::Omitted,
                departure_terminal_id: Some("14"),
                departure_times: Some(&[200.0]),
                one_time_only: true,
                terminal_ids: &terminal_ids,
            },
            &mut clock,
        )
        .unwrap()
    );
}

#[test]
fn matching_short_circuits_guards_and_preserves_current_clock_errors() {
    let mut disabled = typed_rule();
    disabled.enabled = Some(false);
    let terminal_ids = vec!["14".to_owned(), "5".to_owned()];
    let mut clock = Clock::new(300.0).with_failure(300.0);
    assert_eq!(
        is_matching_alert_rule(
            &disabled,
            AlertRuleMatchInput {
                channel: Some(AlertSubscriptionChannel::Delays),
                current_time: AlertRuleCurrentTime::Omitted,
                departure_terminal_id: None,
                departure_times: None,
                one_time_only: false,
                terminal_ids: &terminal_ids,
            },
            &mut clock,
        ),
        Ok(false)
    );
    assert!(clock.calls.is_empty());

    let mut clock = Clock::new(300.0).with_failure(300.0);
    assert_eq!(
        is_matching_alert_rule(
            &typed_rule(),
            AlertRuleMatchInput {
                channel: Some(AlertSubscriptionChannel::Delays),
                current_time: AlertRuleCurrentTime::Omitted,
                departure_terminal_id: Some("14"),
                departure_times: None,
                one_time_only: false,
                terminal_ids: &terminal_ids,
            },
            &mut clock,
        ),
        Err(AlertRuleMatchError::DefaultCurrentTime(
            "timezone unavailable"
        ))
    );
    assert_eq!(clock.calls, vec![Call::Local]);
}

#[test]
fn builders_preserve_exact_raw_order_and_cleanup_predicate() {
    let full = create_full_day_alert_rule(
        vec![AlertSubscriptionChannel::Delays],
        "full".to_owned(),
        "14:5".to_owned(),
        vec!["14".to_owned()],
    );
    assert!(is_full_day_alert_rule(full.rule()));
    let AlertRuleJsonValue::Object(full_raw) = full.raw() else {
        unreachable!();
    };
    assert_eq!(
        full_raw
            .entries()
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        vec![
            "channels",
            "daysOfWeek",
            "endTime",
            "id",
            "routeKey",
            "startTime",
            "terminalIds",
        ]
    );

    let terminal_ids = vec!["14".to_owned()];
    let mut clock = Clock::new(0.0).with_time(100.0, pacific("2026-07-06", 1, 6, 45, 30));
    let sailing = create_one_time_sailing_alert_rule(
        SailingAlertRuleInput {
            channels: None,
            id: "sailing",
            route_key: "14:5",
            sailing_time_seconds: 100.0,
            terminal_ids: &terminal_ids,
        },
        &mut clock,
    )
    .unwrap()
    .unwrap();
    assert_eq!(sailing.rule().start_time, "06:45");
    assert_eq!(sailing.rule().channels, ONE_TIME_SAILING_ALERT_CHANNELS);

    let mut clock = Clock::new(0.0).with_time(100.0, pacific("2026-07-06", 1, 6, 45, 59));
    assert!(
        is_one_time_sailing_alert_rule_for_sailing(
            sailing.rule(),
            "14:5",
            100.0,
            "14",
            &mut clock,
        )
        .unwrap()
    );
    let mut clock = Clock::new(0.0).with_time(100.0, pacific("2026-07-06", 1, 6, 45, 0));
    assert!(
        !is_one_time_sailing_alert_rule_for_sailing(
            sailing.rule(),
            "5:14",
            100.0,
            "14",
            &mut clock,
        )
        .unwrap()
    );
}

#[test]
fn source_rule_time_zone_trace() {
    let instant = 1_795_568_400.0;
    let mut rule = typed_rule();
    rule.date = Some("2026-11-24".to_owned());
    rule.days_of_week = vec![3.0];
    rule.route_key = "16:21".to_owned();
    rule.start_time = "01:00".to_owned();
    rule.end_time = "01:00".to_owned();
    rule.terminal_ids = vec!["16".to_owned()];
    let terminal_ids = vec!["16".to_owned(), "21".to_owned()];
    let supplied_utc =
        AlertRuleSourceTime::new("2026-11-24".to_owned(), 3, 1, 0, 0).expect("UTC civil fixture");
    let supplied_pacific = AlertRuleSourceTime::new("2026-11-24".to_owned(), 2, 17, 0, 0)
        .expect("Pacific civil fixture");
    let input = |current_time, departure_times| AlertRuleMatchInput {
        channel: Some(AlertSubscriptionChannel::Delays),
        current_time,
        departure_terminal_id: Some("16"),
        departure_times,
        one_time_only: false,
        terminal_ids: &terminal_ids,
    };

    let mut clock = Clock::new(instant);
    let supplied_utc_match = is_matching_alert_rule(
        &rule,
        input(AlertRuleCurrentTime::SuppliedValid(&supplied_utc), None),
        &mut clock,
    )
    .unwrap();
    let mut clock = Clock::new(instant);
    let supplied_pacific_match = is_matching_alert_rule(
        &rule,
        input(AlertRuleCurrentTime::SuppliedValid(&supplied_pacific), None),
        &mut clock,
    )
    .unwrap();
    let departures = [instant];
    let mut clock = Clock::new(instant).with_time(instant, supplied_pacific.clone());
    let departure_pacific_match = is_matching_alert_rule(
        &rule,
        input(
            AlertRuleCurrentTime::SuppliedValid(&supplied_utc),
            Some(&departures),
        ),
        &mut clock,
    )
    .unwrap();
    let mut clock = Clock::new(instant).with_local_time(supplied_utc.clone());
    let default_local_match = is_matching_alert_rule(
        &rule,
        input(AlertRuleCurrentTime::Omitted, None),
        &mut clock,
    )
    .unwrap();
    let mut clock = Clock::new(instant).with_local_time(supplied_utc.clone());
    let supplied_invalid_match = is_matching_alert_rule(
        &rule,
        input(AlertRuleCurrentTime::SuppliedInvalid, None),
        &mut clock,
    )
    .unwrap();
    assert!(clock.calls.is_empty());
    let observed = [
        supplied_utc_match,
        supplied_pacific_match,
        departure_pacific_match,
        default_local_match,
        supplied_invalid_match,
    ];
    assert_eq!(observed, [true, false, false, true, false]);
    println!("\nTRACE [\"time-zones\",[true,false,false,true,false]]");
}

#[test]
fn invalid_pacific_projection_is_not_a_match_or_fabricated_rule() {
    let terminal_ids = vec!["14".to_owned(), "5".to_owned()];
    let mut clock = Clock::new(f64::NAN);
    assert!(
        !is_matching_alert_rule(
            &typed_rule(),
            AlertRuleMatchInput {
                channel: Some(AlertSubscriptionChannel::Delays),
                current_time: AlertRuleCurrentTime::Omitted,
                departure_terminal_id: Some("14"),
                departure_times: None,
                one_time_only: false,
                terminal_ids: &terminal_ids,
            },
            &mut clock,
        )
        .unwrap()
    );
    assert!(
        create_one_time_sailing_alert_rule(
            SailingAlertRuleInput {
                channels: None,
                id: "invalid",
                route_key: "14:5",
                sailing_time_seconds: 1.0,
                terminal_ids: &terminal_ids,
            },
            &mut clock,
        )
        .unwrap()
        .is_none()
    );
}
