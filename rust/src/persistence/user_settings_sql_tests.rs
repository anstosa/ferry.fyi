use super::*;
use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

#[derive(Clone, Copy)]
enum FindPlan {
    Existing,
    Missing,
    Race,
    Mismatch,
}

#[derive(Debug, Eq, PartialEq)]
struct CapturedUpdate {
    sql: &'static str,
    binds: Vec<String>,
}

struct Transport {
    plan: FindPlan,
    trace: Vec<&'static str>,
    create_bind: Option<UserSettingsCreateBind>,
    updates: Vec<CapturedUpdate>,
    fail_update: bool,
    clocks: usize,
}

impl Transport {
    /// build one inert exact-subject persistence transport.
    fn new(plan: FindPlan) -> Self {
        Self {
            plan,
            trace: Vec::new(),
            create_bind: None,
            updates: Vec::new(),
            fail_update: false,
            clocks: 0,
        }
    }
}

impl UserSettingsSqlTransport for Transport {
    type Error = &'static str;
    type Transaction = u8;

    /// record the source internal transaction start.
    fn begin_user_settings(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.trace.push("begin");
        ready(Ok(9))
    }

    /// return one deterministic row in the exact requested scope.
    fn select_user_settings<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<UserSettingsSqlRow>, Self::Error>> + Send + 'a {
        assert_eq!(sql, USER_SETTINGS_SELECT_SQL);
        assert_eq!(subject, "auth0|subject");
        ready(match scope {
            KeyedReadScope::Inside(transaction) => {
                assert_eq!(*transaction, 9);
                self.trace.push("inside-read");
                match self.plan {
                    FindPlan::Existing => Ok(Some(row("auth0|subject"))),
                    FindPlan::Mismatch => Ok(Some(row("auth0|other"))),
                    FindPlan::Missing | FindPlan::Race => Ok(None),
                }
            }
            KeyedReadScope::Outside => {
                self.trace.push("outside-read");
                assert!(matches!(self.plan, FindPlan::Race));
                Ok(Some(row("auth0|subject")))
            }
        })
    }

    /// return the one fixed create clock after an absent lookup.
    fn sample_create_timestamp(&mut self) -> UserSettingsSqlTimestamp {
        self.trace.push("create-clock");
        UserSettingsSqlTimestamp { unix_micros: 111 }
    }

    /// capture exact source defaults and model insert SQL.
    fn insert_user_settings<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: UserSettingsCreateBind,
    ) -> impl Future<Output = Result<Option<UserSettingsSqlRow>, Self::Error>> + Send + 'a {
        assert_eq!(*transaction, 9);
        assert_eq!(sql, USER_SETTINGS_CREATE_SQL);
        self.trace.push("insert");
        self.create_bind = Some(bind);
        ready(match self.plan {
            FindPlan::Missing => Ok(Some(row("auth0|subject"))),
            FindPlan::Race => Ok(None),
            FindPlan::Existing | FindPlan::Mismatch => panic!("unexpected insert"),
        })
    }

    /// record the installed finally commit.
    fn commit_user_settings(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(transaction, 9);
        self.trace.push("commit");
        ready(Ok(()))
    }

    /// count only clocks attached to dirty statements.
    fn sample_update_timestamp(&mut self) -> UserSettingsSqlTimestamp {
        self.trace.push("update-clock");
        self.clocks += 1;
        UserSettingsSqlTimestamp { unix_micros: 222 }
    }

    /// retain non-sensitive typed bind projections and optionally reject the write.
    fn execute_user_settings_update<'a>(
        &'a mut self,
        statement: &'a UserSettingsUpdateStatement<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        self.trace.push("update");
        let binds = statement
            .binds
            .iter()
            .map(|bind| match bind {
                UserSettingsSqlBind::AppMetadata(metadata) => format!(
                    "jsonb:{}",
                    crate::jobs::alert_metadata_normalization::stringify_app_metadata(metadata)
                        .expect("finite fixture")
                ),
                UserSettingsSqlBind::FavoriteRouteIds(routes) => {
                    format!("routes:{}", routes.join(","))
                }
                UserSettingsSqlBind::Timestamp(timestamp) => {
                    format!("timestamp:{}", timestamp.unix_micros)
                }
                UserSettingsSqlBind::Subject(subject) => format!("subject:{subject}"),
            })
            .collect();
        self.updates.push(CapturedUpdate {
            sql: statement.sql,
            binds,
        });
        ready(if self.fail_update {
            Err("update")
        } else {
            Ok(())
        })
    }
}

/// settle only intentionally ready inert futures.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert fixture must settle"),
    }
}

/// build one exact model row with stable timestamps.
fn row(subject: &str) -> UserSettingsSqlRow {
    UserSettingsSqlRow {
        app_metadata: object(vec![]),
        favorite_route_ids: Vec::new(),
        subject: subject.to_owned(),
        created_at: UserSettingsSqlTimestamp { unix_micros: 1 },
        updated_at: UserSettingsSqlTimestamp { unix_micros: 1 },
    }
}

/// construct an ordered JSON object from borrowed fixture keys.
fn object(entries: Vec<(&str, AlertMetadataJsonValue)>) -> AlertMetadataJsonObject {
    AlertMetadataJsonObject::new(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// construct one ordered string-array JSON value.
fn strings(values: &[&str]) -> AlertMetadataJsonValue {
    AlertMetadataJsonValue::Array(
        values
            .iter()
            .map(|value| AlertMetadataJsonValue::String((*value).to_owned()))
            .collect(),
    )
}

/// build one valid persisted rule carrying nested source-owned fields.
fn valid_rule_with_extra() -> AlertMetadataJsonValue {
    AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::Object(object(vec![
        (
            "unknownFirst",
            AlertMetadataJsonValue::String("first".to_owned()),
        ),
        ("channels", strings(&["delays"])),
        (
            "unknownBetween",
            AlertMetadataJsonValue::String("between".to_owned()),
        ),
        (
            "daysOfWeek",
            AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::Number(1.0)]),
        ),
        (
            "endTime",
            AlertMetadataJsonValue::String("07:30".to_owned()),
        ),
        ("id", AlertMetadataJsonValue::String("rule-1".to_owned())),
        (
            "nickname",
            AlertMetadataJsonValue::String("  Harbor  ".to_owned()),
        ),
        (
            "routeKey",
            AlertMetadataJsonValue::String("14:5".to_owned()),
        ),
        (
            "startTime",
            AlertMetadataJsonValue::String("06:00".to_owned()),
        ),
        ("terminalIds", strings(&["14"])),
        (
            "nestedExtra",
            AlertMetadataJsonValue::Object(object(vec![
                ("z", AlertMetadataJsonValue::Number(1.0)),
                ("10", AlertMetadataJsonValue::String("ten".to_owned())),
                ("2", AlertMetadataJsonValue::String("two".to_owned())),
                ("a", AlertMetadataJsonValue::Number(2.0)),
            ])),
        ),
    ]))])
}

/// prove shared missing and conflict paths bind only empty source defaults.
#[test]
fn keyed_find_or_create_uses_actual_defaults_and_conflict_sequence() {
    let mut missing = Transport::new(FindPlan::Missing);
    let loaded =
        settle(find_or_create_user_settings(&mut missing, "auth0|subject")).expect("inserted row");
    assert_eq!(loaded.subject, "auth0|subject");
    assert_eq!(
        missing.trace,
        ["begin", "inside-read", "create-clock", "insert", "commit"]
    );
    assert_eq!(
        missing.create_bind,
        Some(UserSettingsCreateBind {
            app_metadata: AlertMetadataJsonObject::default(),
            favorite_route_ids: Vec::new(),
            subject: "auth0|subject".to_owned(),
            created_updated_at: UserSettingsSqlTimestamp { unix_micros: 111 },
        })
    );
    let mut race = Transport::new(FindPlan::Race);
    settle(find_or_create_user_settings(&mut race, "auth0|subject")).expect("conflict reread");
    assert_eq!(
        race.trace,
        [
            "begin",
            "inside-read",
            "create-clock",
            "insert",
            "outside-read",
            "commit"
        ]
    );
}

/// reject a transport row that crosses the authenticated subject boundary.
#[test]
fn subject_scope_mismatch_fails_closed_after_transaction_completion() {
    let mut transport = Transport::new(FindPlan::Mismatch);
    assert_eq!(
        settle(find_or_create_user_settings(
            &mut transport,
            "auth0|subject"
        )),
        Err(UserSettingsSqlError::IncoherentSubject)
    );
    assert_eq!(transport.trace, ["begin", "inside-read", "commit"]);
}

/// project legacy metadata through the accepted normalization owner for both APIs.
#[test]
fn read_and_update_projections_preserve_ordered_normalized_metadata() {
    let mut stored = row("auth0|subject");
    stored.favorite_route_ids = vec!["route-b".to_owned(), "route-a".to_owned()];
    stored.app_metadata = object(vec![
        ("unknown", AlertMetadataJsonValue::Bool(true)),
        ("tickets", strings(&["saved-1", "saved-2"])),
        (
            "fcmToken",
            AlertMetadataJsonValue::String("private-token".to_owned()),
        ),
    ]);
    let read = project_user_settings_read(&stored, &[]).expect("read projection");
    assert!(read.app_metadata_changed);
    assert_eq!(read.subject, "auth0|subject");
    assert_eq!(read.favorite_route_ids, ["route-b", "route-a"]);
    assert_eq!(
        read.normalized_app_metadata.known().tickets,
        Some(vec!["saved-1".to_owned(), "saved-2".to_owned()])
    );
    assert_eq!(
        read.normalized_app_metadata.known().fcm_token,
        Some(Some("private-token".to_owned()))
    );
    let update = project_user_settings_update(&stored, &[]).expect("update projection");
    assert_eq!(update.subject, "auth0|subject");
    assert_eq!(
        update.app_metadata.known().tickets,
        read.normalized_app_metadata.known().tickets
    );
    assert_eq!(update.app_metadata.known().alert_subscriptions, None);
    assert_eq!(update.app_metadata.known().subscribed_terminals, None);
    let mut read_transport = Transport::new(FindPlan::Existing);
    let mut read_row = stored.clone();
    assert_eq!(
        settle(save_user_read_metadata(
            &mut read_transport,
            &mut read_row,
            &read.normalized_app_metadata,
        )),
        Ok(UserSettingsSaveOutcome::Metadata)
    );
    assert_eq!(read_transport.updates.len(), 1);
    assert!(read_row.app_metadata.get("unknown").is_none());
    let update =
        project_user_settings_update(&read_row, &[]).expect("normalized update projection");
    let mut update_transport = Transport::new(FindPlan::Existing);
    assert_eq!(
        settle(save_user_update_settings(
            &mut update_transport,
            &mut read_row,
            &update.app_metadata,
            Some(&["route-c".to_owned()]),
        )),
        Ok(UserSettingsSaveOutcome::Favorites)
    );
    assert_eq!(read_row.favorite_route_ids, ["route-c"]);

    let mut source_row = row("auth0|subject");
    source_row.app_metadata = object(vec![("alertRules", valid_rule_with_extra())]);
    let source_read = project_user_settings_read(&source_row, &[]).expect("ordered read carrier");
    assert!(source_read.app_metadata_changed);
    let user_read::UserReadJson::Object(root) = source_read.normalized_app_metadata.raw() else {
        panic!("normalized read root must be an object");
    };
    let user_read::UserReadJson::Array(rules) = &root[0].1 else {
        panic!("normalized read rules must be an array");
    };
    let user_read::UserReadJson::Object(rule) = &rules[0] else {
        panic!("normalized read rule must be an object");
    };
    assert_eq!(
        rule.iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        [
            "unknownFirst",
            "channels",
            "unknownBetween",
            "daysOfWeek",
            "endTime",
            "id",
            "routeKey",
            "startTime",
            "terminalIds",
            "nestedExtra",
            "nickname",
        ]
    );
    let user_read::UserReadJson::Object(nested) = rule
        .iter()
        .find_map(|(name, value)| (name == "nestedExtra").then_some(value))
        .expect("nested extension")
    else {
        panic!("nested extension must be an object");
    };
    assert_eq!(
        nested
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["2", "10", "z", "a"]
    );
    let mut source_transport = Transport::new(FindPlan::Existing);
    assert_eq!(
        settle(save_user_read_metadata(
            &mut source_transport,
            &mut source_row,
            &source_read.normalized_app_metadata,
        )),
        Ok(UserSettingsSaveOutcome::Metadata)
    );
    let persisted_read = project_user_settings_read(&source_row, &[]).expect("persisted read");
    assert!(!persisted_read.app_metadata_changed);
    assert_eq!(
        persisted_read.normalized_app_metadata.raw(),
        source_read.normalized_app_metadata.raw()
    );
    let persisted_update =
        project_user_settings_update(&source_row, &[]).expect("persisted update carrier");
    let mut persisted_transport = Transport::new(FindPlan::Existing);
    assert_eq!(
        settle(save_user_update_settings(
            &mut persisted_transport,
            &mut source_row,
            &persisted_update.app_metadata,
            None,
        )),
        Ok(UserSettingsSaveOutcome::Noop)
    );
    assert_eq!(persisted_transport.clocks, 0);
    assert!(persisted_transport.updates.is_empty());

    let AlertMetadataJsonValue::Array(source_rules) = valid_rule_with_extra() else {
        unreachable!("valid rule fixture is an array");
    };
    let submitted = normalize_user_update_metadata(
        &user_update::UserUpdateJson::Object(vec![(
            "alertRules".to_owned(),
            user_update::UserUpdateJson::Array(vec![update_ordered_json_value(&source_rules[0])]),
        )]),
        &[],
    )
    .expect("submitted normalization")
    .expect("object-shaped submitted metadata");
    assert_eq!(submitted.raw(), persisted_update.app_metadata.raw());
    assert_eq!(submitted.known(), persisted_update.app_metadata.known());
    let invalid_tickets = normalize_user_update_metadata(
        &user_update::UserUpdateJson::Object(vec![(
            "tickets".to_owned(),
            user_update::UserUpdateJson::Array(vec![
                user_update::UserUpdateJson::String("saved".to_owned()),
                user_update::UserUpdateJson::Number(2.0),
            ]),
        )]),
        &[],
    )
    .expect("invalid ticket normalization")
    .expect("object-shaped invalid tickets");
    assert_eq!(invalid_tickets.known().tickets, None);
    assert_eq!(
        invalid_tickets.raw(),
        &user_update::UserUpdateJson::Object(Vec::new())
    );
}

/// reject every incoherent carrier before clocks, binds, or retained row mutation.
#[test]
fn incoherent_carriers_fail_before_any_effect() {
    let base = normalize_user_update_metadata(
        &user_update::UserUpdateJson::Object(vec![(
            "tickets".to_owned(),
            user_update::UserUpdateJson::Array(vec![user_update::UserUpdateJson::String(
                "saved".to_owned(),
            )]),
        )]),
        &[],
    )
    .expect("base normalization")
    .expect("base object");
    let AlertMetadataJsonValue::Array(source_rules) = valid_rule_with_extra() else {
        unreachable!("valid rule fixture is an array");
    };
    let rule_base = normalize_user_update_metadata(
        &user_update::UserUpdateJson::Object(vec![(
            "alertRules".to_owned(),
            user_update::UserUpdateJson::Array(vec![update_ordered_json_value(&source_rules[0])]),
        )]),
        &[],
    )
    .expect("rule normalization")
    .expect("rule object");
    let mut duplicate_rule_field_raw = rule_base.raw().clone();
    let user_update::UserUpdateJson::Object(root) = &mut duplicate_rule_field_raw else {
        unreachable!("normalized root is an object");
    };
    let user_update::UserUpdateJson::Array(rules) = &mut root[0].1 else {
        unreachable!("normalized alert rules are an array");
    };
    let user_update::UserUpdateJson::Object(rule) = &mut rules[0] else {
        unreachable!("normalized alert rule is an object");
    };
    rule.push((
        "id".to_owned(),
        user_update::UserUpdateJson::String("rule-1".to_owned()),
    ));
    let mut mismatched_rule_known = rule_base.known().clone();
    mismatched_rule_known
        .alert_rules
        .as_mut()
        .expect("typed rules")[0]
        .id = "unmatched-id".to_owned();
    let cases = vec![
        user_update::UserUpdateNormalizedMetadata::from_parts(
            base.known().clone(),
            user_update::UserUpdateJson::Object(vec![
                (
                    "tickets".to_owned(),
                    user_update::UserUpdateJson::Array(vec![]),
                ),
                (
                    "tickets".to_owned(),
                    user_update::UserUpdateJson::Array(vec![user_update::UserUpdateJson::String(
                        "saved".to_owned(),
                    )]),
                ),
            ]),
        ),
        user_update::UserUpdateNormalizedMetadata::from_parts(
            user_update::AppMetadata {
                tickets: Some(vec!["mismatch".to_owned()]),
                ..user_update::AppMetadata::default()
            },
            base.raw().clone(),
        ),
        user_update::UserUpdateNormalizedMetadata::from_parts(
            base.known().clone(),
            user_update::UserUpdateJson::Object(vec![
                (
                    "tickets".to_owned(),
                    user_update::UserUpdateJson::Array(vec![user_update::UserUpdateJson::String(
                        "saved".to_owned(),
                    )]),
                ),
                (
                    "unsupported".to_owned(),
                    user_update::UserUpdateJson::Boolean(true),
                ),
            ]),
        ),
        user_update::UserUpdateNormalizedMetadata::from_parts(
            rule_base.known().clone(),
            duplicate_rule_field_raw,
        ),
        user_update::UserUpdateNormalizedMetadata::from_parts(
            mismatched_rule_known,
            rule_base.raw().clone(),
        ),
    ];
    // each incoherent shape must stop before the first observable persistence effect
    for metadata in cases {
        let mut transport = Transport::new(FindPlan::Existing);
        let mut stored = row("auth0|subject");
        let original = stored.clone();
        assert_eq!(
            settle(save_user_update_settings(
                &mut transport,
                &mut stored,
                &metadata,
                Some(&["route-a".to_owned()]),
            )),
            Err(UserSettingsSqlError::IncoherentMetadataCarrier)
        );
        assert_eq!(stored, original);
        assert_eq!(transport.clocks, 0);
        assert!(transport.updates.is_empty());
    }

    let nonfinite = user_update::UserUpdateNormalizedMetadata::from_parts(
        user_update::AppMetadata::default(),
        user_update::UserUpdateJson::Object(vec![(
            "unsupported".to_owned(),
            user_update::UserUpdateJson::Number(f64::NAN),
        )]),
    );
    let mut transport = Transport::new(FindPlan::Existing);
    let mut stored = row("auth0|subject");
    assert_eq!(
        settle(save_user_update_settings(
            &mut transport,
            &mut stored,
            &nonfinite,
            None,
        )),
        Err(UserSettingsSqlError::NonfiniteJsonNumber)
    );
    assert_eq!(transport.clocks, 0);
    assert!(transport.updates.is_empty());

    let incoherent_read = user_read::UserReadNormalizedMetadata::from_parts(
        user_read::AppMetadata::default(),
        user_read::UserReadJson::Object(vec![(
            "unsupported".to_owned(),
            user_read::UserReadJson::Boolean(true),
        )]),
    );
    let mut read_transport = Transport::new(FindPlan::Existing);
    let mut read_row = row("auth0|subject");
    assert_eq!(
        settle(save_user_read_metadata(
            &mut read_transport,
            &mut read_row,
            &incoherent_read,
        )),
        Err(UserSettingsSqlError::IncoherentMetadataCarrier)
    );
    assert_eq!(read_transport.clocks, 0);
    assert!(read_transport.updates.is_empty());
}

/// match Lodash object equality while keeping array and favorites order significant.
#[test]
fn structural_json_equality_skips_key_reordering_without_sampling_a_clock() {
    let mut transport = Transport::new(FindPlan::Existing);
    let mut stored = row("auth0|subject");
    stored.app_metadata = object(vec![
        ("tickets", strings(&["saved"])),
        ("fcmToken", AlertMetadataJsonValue::Null),
    ]);
    let reordered = object(vec![
        ("fcmToken", AlertMetadataJsonValue::Null),
        ("tickets", strings(&["saved"])),
    ]);
    assert_eq!(
        settle(save_user_settings(
            &mut transport,
            &mut stored,
            reordered,
            Some(&[]),
            false,
        )),
        Ok(UserSettingsSaveOutcome::Noop)
    );
    assert_eq!(transport.clocks, 0);
    assert!(transport.updates.is_empty());
}

/// emit each exact dirty-field statement and bind order with one update clock.
#[test]
fn dirty_updates_match_actual_sql_and_bind_order() {
    let cases = [
        (
            "metadata",
            object(vec![("tickets", strings(&["new"]))]),
            None,
            UserSettingsSaveOutcome::Metadata,
        ),
        (
            "favorites",
            object(vec![]),
            Some(vec!["route-a".to_owned()]),
            UserSettingsSaveOutcome::Favorites,
        ),
        (
            "both",
            object(vec![("fcmToken", AlertMetadataJsonValue::Null)]),
            Some(vec!["route-a".to_owned(), "route-b".to_owned()]),
            UserSettingsSaveOutcome::MetadataAndFavorites,
        ),
    ];
    // execute independent source instances so prior dirtiness cannot affect later cases
    for (name, metadata, favorites, expected) in cases {
        let mut transport = Transport::new(FindPlan::Existing);
        let mut stored = row("auth0|subject");
        assert_eq!(
            settle(save_user_settings(
                &mut transport,
                &mut stored,
                metadata,
                favorites.as_deref(),
                name == "metadata",
            )),
            Ok(expected)
        );
        assert_eq!(transport.clocks, 1);
        assert_eq!(transport.updates.len(), 1);
        let update = &transport.updates[0];
        let expected_binds = match name {
            "metadata" => [
                "jsonb:{\"tickets\":[\"new\"]}",
                "timestamp:222",
                "subject:auth0|subject",
            ]
            .as_slice(),
            "favorites" => ["routes:route-a", "timestamp:222", "subject:auth0|subject"].as_slice(),
            "both" => [
                "jsonb:{\"fcmToken\":null}",
                "routes:route-a,route-b",
                "timestamp:222",
                "subject:auth0|subject",
            ]
            .as_slice(),
            _ => unreachable!("closed update case"),
        };
        assert_eq!(update.binds, expected_binds);
        let logical_binds = match name {
            "metadata" => "[\"jsonb-object\",\"timestamp\",\"auth0|subject\"]",
            "favorites" => "[\"jsonb-array\",\"timestamp\",\"auth0|subject\"]",
            "both" => "[\"jsonb-object\",\"jsonb-array\",\"timestamp\",\"auth0|subject\"]",
            _ => unreachable!("closed update case"),
        };
        println!(
            "USER_SETTINGS_SQL\t{name}\t{}\t{}",
            update.sql, logical_binds
        );
    }
    println!("USER_SETTINGS_SQL\tselect\t{USER_SETTINGS_SELECT_SQL}\t[\"auth0|subject\"]");
    println!(
        "USER_SETTINGS_SQL\tcreate\t{USER_SETTINGS_CREATE_SQL}\t[\"jsonb-object\",\"jsonb-array\",\"auth0|subject\",\"same-timestamp\"]"
    );
    let mut noop_transport = Transport::new(FindPlan::Existing);
    let mut noop_row = row("auth0|subject");
    assert_eq!(
        settle(save_user_settings(
            &mut noop_transport,
            &mut noop_row,
            AlertMetadataJsonObject::default(),
            None,
            false,
        )),
        Ok(UserSettingsSaveOutcome::Noop)
    );
    println!("USER_SETTINGS_SQL\tnoop\tno-query\tno-clock");
}

/// retain the old row when the driver rejects a dirty instance update.
#[test]
fn failed_update_does_not_publish_new_instance_state() {
    let mut transport = Transport::new(FindPlan::Existing);
    transport.fail_update = true;
    let mut stored = row("auth0|subject");
    let original = stored.clone();
    assert_eq!(
        settle(save_user_settings(
            &mut transport,
            &mut stored,
            object(vec![("tickets", strings(&["new"]))]),
            Some(&["route-a".to_owned()]),
            true,
        )),
        Err(UserSettingsSqlError::Update("update"))
    );
    assert_eq!(stored, original);
}
