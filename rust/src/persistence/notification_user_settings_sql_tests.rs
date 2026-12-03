use std::{future::Future, task::Poll};

use super::*;

/// Drive one immediately ready injected transport future without a runtime dependency.
fn block_on_ready<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    // injected persistence futures must never require an executor wakeup
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture future unexpectedly pending"),
    }
}

/// Build one decoded object while retaining the caller's established property order.
fn object(entries: Vec<(&str, AlertMetadataJsonValue)>) -> AlertMetadataJsonObject {
    AlertMetadataJsonObject::new(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// Construct one complete selected row without making unused columns affect decoding.
fn row(subject: &str, app_metadata: AlertMetadataJsonValue) -> NotificationUserSettingsSqlRow {
    NotificationUserSettingsSqlRow {
        app_metadata,
        favorite_route_ids: AlertMetadataJsonValue::Array(Vec::new()),
        subject: subject.to_owned(),
        created_at: NotificationUserSettingsTimestamp { unix_micros: 10 },
        updated_at: NotificationUserSettingsTimestamp { unix_micros: 20 },
    }
}

/// Retain the observable update statement without borrowing the adapter's stack.
struct ObservedUpdate {
    sql: &'static str,
    app_metadata: String,
    updated_at: NotificationUserSettingsTimestamp,
    subject: String,
    bind_kinds: [&'static str; 3],
}

/// Inject ordered query results, a managed timestamp, and typed failures.
struct Transport {
    load_result: Option<Result<Vec<NotificationUserSettingsSqlRow>, &'static str>>,
    find_result: Option<Result<Option<NotificationUserSettingsSqlRow>, &'static str>>,
    update_result: Result<(), &'static str>,
    updated_at: NotificationUserSettingsTimestamp,
    events: Vec<&'static str>,
    load_sql: Option<&'static str>,
    find_sql: Option<&'static str>,
    find_subject: Option<String>,
    update: Option<ObservedUpdate>,
}

impl Transport {
    /// Construct one successful transport with a deterministic managed timestamp.
    fn with_rows(rows: Vec<NotificationUserSettingsSqlRow>) -> Self {
        Self {
            load_result: Some(Ok(rows)),
            find_result: Some(Ok(None)),
            update_result: Ok(()),
            updated_at: NotificationUserSettingsTimestamp { unix_micros: 30 },
            events: Vec::new(),
            load_sql: None,
            find_sql: None,
            find_subject: None,
            update: None,
        }
    }
}

impl NotificationUserSettingsSqlTransport for Transport {
    type Error = &'static str;
    type LoadFuture<'a> =
        std::future::Ready<Result<Vec<NotificationUserSettingsSqlRow>, Self::Error>>;
    type UpdateFuture<'a> = std::future::Ready<Result<(), Self::Error>>;
    type FindFuture<'a> =
        std::future::Ready<Result<Option<NotificationUserSettingsSqlRow>, Self::Error>>;

    /// Capture the exact scan SQL and return its one-shot result.
    fn load_user_settings<'a>(&'a mut self, sql: &'static str) -> Self::LoadFuture<'a> {
        self.events.push("load");
        self.load_sql = Some(sql);
        std::future::ready(self.load_result.take().expect("one load result"))
    }

    /// Capture the bound primary-key lookup without interpolating its subject.
    fn find_user_settings_by_subject<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> Self::FindFuture<'a> {
        self.events.push("find");
        self.find_sql = Some(sql);
        self.find_subject = Some(subject.to_owned());
        std::future::ready(self.find_result.take().expect("one find result"))
    }

    /// Record the clock sample preceding an instance update.
    fn updated_at_now(&mut self) -> NotificationUserSettingsTimestamp {
        self.events.push("clock");
        self.updated_at
    }

    /// Copy positional values for assertions without retaining borrowed metadata.
    fn update_app_metadata<'a>(
        &'a mut self,
        statement: &'a NotificationUserSettingsUpdateStatement<'a>,
    ) -> Self::UpdateFuture<'a> {
        self.events.push("update");
        let [
            NotificationUserSettingsSqlBind::Jsonb(app_metadata),
            NotificationUserSettingsSqlBind::Timestamp(updated_at),
            NotificationUserSettingsSqlBind::Text(subject),
        ] = &statement.binds
        else {
            panic!("update binds must retain JSONB, timestamp, subject order");
        };
        self.update = Some(ObservedUpdate {
            sql: statement.sql,
            app_metadata: (*app_metadata).to_owned(),
            updated_at: *updated_at,
            subject: (*subject).to_owned(),
            bind_kinds: ["jsonb", "timestamp", "subject"],
        });
        std::future::ready(self.update_result)
    }
}

/// Pin installed Sequelize statement shapes while retaining bound lookup values.
#[test]
fn statements_match_installed_model_query_shape() {
    assert_eq!(
        NOTIFICATION_USER_SETTINGS_SCAN_SQL,
        r#"SELECT "appMetadata", "favoriteRouteIds", "subject", "createdAt", "updatedAt" FROM "UserSettings" AS "UserSettings";"#
    );
    assert!(!NOTIFICATION_USER_SETTINGS_SCAN_SQL.contains("ORDER BY"));
    assert_eq!(
        NOTIFICATION_USER_SETTINGS_FIND_BY_SUBJECT_SQL,
        r#"SELECT "appMetadata", "favoriteRouteIds", "subject", "createdAt", "updatedAt" FROM "UserSettings" AS "UserSettings" WHERE "UserSettings"."subject" = $1;"#
    );
    assert_eq!(
        NOTIFICATION_USER_SETTINGS_UPDATE_SQL,
        r#"UPDATE "UserSettings" SET "appMetadata"=$1,"updatedAt"=$2 WHERE "subject" = $3"#
    );
    assert!(!NOTIFICATION_USER_SETTINGS_UPDATE_SQL.contains("RETURNING"));
}

/// Preserve physical scan order, nullish metadata, and ordered unknown object fields.
#[test]
fn scan_preserves_driver_order_and_ordered_metadata() {
    let metadata = object(vec![
        (
            "unknown",
            AlertMetadataJsonValue::Object(object(vec![
                ("b", AlertMetadataJsonValue::Bool(true)),
                ("a", AlertMetadataJsonValue::Number(1.0)),
            ])),
        ),
        (
            "fcmToken",
            AlertMetadataJsonValue::String("synthetic-token".to_owned()),
        ),
    ]);
    let mut transport = Transport::with_rows(vec![
        row("second-from-store", AlertMetadataJsonValue::Null),
        row("first-by-name", AlertMetadataJsonValue::Object(metadata)),
    ]);

    let settings = block_on_ready(load_notification_user_settings(&mut transport))
        .expect("valid settings scan");

    assert_eq!(transport.events, ["load"]);
    assert_eq!(
        transport.load_sql,
        Some(NOTIFICATION_USER_SETTINGS_SCAN_SQL)
    );
    assert_eq!(settings.len(), 2);
    assert_eq!(settings[0].subject, "second-from-store");
    assert!(settings[0].app_metadata.is_none());
    assert_eq!(settings[1].subject, "first-by-name");
    let keys = settings[1]
        .app_metadata
        .as_ref()
        .expect("object metadata")
        .entries()
        .iter()
        .map(|(key, _)| key.as_str())
        .collect::<Vec<_>>();
    assert_eq!(keys, ["unknown", "fcmToken"]);
}

/// Reject a non-object root at its exact source row without scanning past it.
#[test]
fn scan_rejects_non_object_metadata_with_row_index_only() {
    let mut transport = Transport::with_rows(vec![
        row("valid", AlertMetadataJsonValue::Null),
        row(
            "invalid",
            AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::String(
                "not metadata".to_owned(),
            )]),
        ),
    ]);

    let Err(error) = block_on_ready(load_notification_user_settings(&mut transport)) else {
        panic!("array metadata must fail strict decoding");
    };

    assert_eq!(
        error,
        NotificationUserSettingsSqlError::Decode {
            row_index: 1,
            source: NotificationUserSettingsDecodeError::AppMetadataExpectedObjectOrNull,
        }
    );
}

/// Reject a nonfinite nested number without retaining its key, value, or subject in the error.
#[test]
fn scan_rejects_nonfinite_jsonb_impossibility() {
    let metadata = object(vec![(
        "private-field",
        AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::Number(f64::INFINITY)]),
    )]);
    let mut transport = Transport::with_rows(vec![row(
        "private-subject",
        AlertMetadataJsonValue::Object(metadata),
    )]);

    let Err(error) = block_on_ready(load_notification_user_settings(&mut transport)) else {
        panic!("JSONB cannot contain infinity");
    };

    assert_eq!(
        error,
        NotificationUserSettingsSqlError::Decode {
            row_index: 0,
            source: NotificationUserSettingsDecodeError::AppMetadataContainedNonFiniteNumber,
        }
    );
}

/// Bind exact ordered JSON, managed timestamp, and primary-key subject without interpolation.
#[test]
fn update_serializes_ordered_metadata_into_exact_positional_binds() {
    let metadata = object(vec![
        (
            "alertRules",
            AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::Object(object(vec![
                ("id", AlertMetadataJsonValue::String("rule-1".to_owned())),
                ("enabled", AlertMetadataJsonValue::Bool(true)),
            ]))]),
        ),
        (
            "fcmToken",
            AlertMetadataJsonValue::String("synthetic-token".to_owned()),
        ),
    ]);
    let mut transport = Transport::with_rows(Vec::new());

    block_on_ready(update_notification_user_settings_metadata(
        &mut transport,
        "auth0|fixture",
        &metadata,
    ))
    .expect("metadata update");

    assert_eq!(transport.events, ["clock", "update"]);
    let update = transport.update.as_ref().expect("captured update");
    assert_eq!(update.sql, NOTIFICATION_USER_SETTINGS_UPDATE_SQL);
    assert_eq!(
        update.app_metadata,
        r#"{"alertRules":[{"id":"rule-1","enabled":true}],"fcmToken":"synthetic-token"}"#
    );
    assert_eq!(
        update.updated_at,
        NotificationUserSettingsTimestamp { unix_micros: 30 }
    );
    assert_eq!(update.subject, "auth0|fixture");
}

/// Keep metadata and subject text outside the SQL string even for adversarial input.
#[test]
fn update_never_interpolates_metadata_or_subject() {
    let metadata = object(vec![(
        "fcmToken",
        AlertMetadataJsonValue::String("token'--".to_owned()),
    )]);
    let mut transport = Transport::with_rows(Vec::new());

    block_on_ready(update_notification_user_settings_metadata(
        &mut transport,
        "subject' OR TRUE --",
        &metadata,
    ))
    .expect("bound update");

    let update = transport.update.as_ref().expect("captured update");
    assert!(!update.sql.contains("token'--"));
    assert!(!update.sql.contains("subject' OR TRUE --"));
    assert_eq!(update.subject, "subject' OR TRUE --");
}

/// Emit the actual adapter statements and observed bind kinds for the source oracle.
#[test]
fn source_notification_user_settings_sql_trace() {
    let mut transport = Transport::with_rows(Vec::new());
    block_on_ready(update_notification_user_settings_metadata(
        &mut transport,
        "synthetic-subject",
        &AlertMetadataJsonObject::default(),
    ))
    .expect("trace update");
    let update = transport.update.as_ref().expect("captured update");

    println!(
        "TRACE [\"notification-user-settings-sql\",{{\"scan\":{:?},\"find\":{:?},\"update\":{:?},\"updateBinds\":[{:?},{:?},{:?}]}}]",
        NOTIFICATION_USER_SETTINGS_SCAN_SQL,
        NOTIFICATION_USER_SETTINGS_FIND_BY_SUBJECT_SQL,
        update.sql,
        update.bind_kinds[0],
        update.bind_kinds[1],
        update.bind_kinds[2],
    );
}

/// Preserve unknown raw metadata and key position while nulling a rejected token.
#[test]
fn rejected_token_clear_uses_bound_lookup_and_raw_metadata_merge() {
    let metadata = object(vec![
        (
            "unknown",
            AlertMetadataJsonValue::Object(object(vec![(
                "retained",
                AlertMetadataJsonValue::Bool(true),
            )])),
        ),
        (
            "fcmToken",
            AlertMetadataJsonValue::String("rejected-token".to_owned()),
        ),
        (
            "tickets",
            AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::String(
                "ticket-1".to_owned(),
            )]),
        ),
    ]);
    let mut transport = Transport::with_rows(Vec::new());
    transport.find_result = Some(Ok(Some(row(
        "auth0|owner",
        AlertMetadataJsonValue::Object(metadata),
    ))));

    let cleared = block_on_ready(clear_rejected_notification_token(
        &mut transport,
        "auth0|owner",
    ))
    .expect("rejected token clear");

    assert!(cleared);
    assert_eq!(transport.events, ["find", "clock", "update"]);
    assert_eq!(
        transport.find_sql,
        Some(NOTIFICATION_USER_SETTINGS_FIND_BY_SUBJECT_SQL)
    );
    assert_eq!(transport.find_subject.as_deref(), Some("auth0|owner"));
    let update = transport.update.as_ref().expect("captured update");
    assert_eq!(
        update.app_metadata,
        r#"{"unknown":{"retained":true},"fcmToken":null,"tickets":["ticket-1"]}"#
    );
}

/// Treat a missing rejected-token owner as a completed no-op without sampling a timestamp.
#[test]
fn rejected_token_clear_missing_row_skips_update() {
    let mut transport = Transport::with_rows(Vec::new());

    let cleared = block_on_ready(clear_rejected_notification_token(
        &mut transport,
        "missing-subject",
    ))
    .expect("missing token owner");

    assert!(!cleared);
    assert_eq!(transport.events, ["find"]);
    assert!(transport.update.is_none());
}

/// Preserve the source's falsey user-ID guard before any primary-key lookup.
#[test]
fn rejected_token_clear_empty_subject_skips_storage() {
    let mut transport = Transport::with_rows(Vec::new());

    let cleared = block_on_ready(clear_rejected_notification_token(&mut transport, ""))
        .expect("empty subject no-op");

    assert!(!cleared);
    assert!(transport.events.is_empty());
    assert!(transport.update.is_none());
}

/// Retain scan, lookup, and update transport failures as distinct persistence phases.
#[test]
fn transport_failures_remain_typed_by_phase() {
    let mut load_transport = Transport::with_rows(Vec::new());
    load_transport.load_result = Some(Err("load rejected"));
    assert!(matches!(
        block_on_ready(load_notification_user_settings(&mut load_transport)),
        Err(NotificationUserSettingsSqlError::Load("load rejected"))
    ));

    let mut find_transport = Transport::with_rows(Vec::new());
    find_transport.find_result = Some(Err("find rejected"));
    assert_eq!(
        block_on_ready(clear_rejected_notification_token(
            &mut find_transport,
            "subject",
        )),
        Err(NotificationUserSettingsSqlError::Find("find rejected"))
    );

    let mut update_transport = Transport::with_rows(Vec::new());
    update_transport.update_result = Err("update rejected");
    assert_eq!(
        block_on_ready(update_notification_user_settings_metadata(
            &mut update_transport,
            "subject",
            &AlertMetadataJsonObject::default(),
        )),
        Err(NotificationUserSettingsSqlError::Update("update rejected"))
    );
    assert_eq!(update_transport.events, ["clock", "update"]);
}
