//! Typed PostgreSQL persistence for source-ordered notification user settings scans.

use std::future::Future;

use crate::jobs::{
    alert_metadata_normalization::{
        AlertMetadataJsonObject, AlertMetadataJsonValue, AlertMetadataNormalizationError,
        stringify_app_metadata,
    },
    wsf_notification_recipients::WsfNotificationUserSettings,
};

/// Match the installed Sequelize `UserSettings.findAll()` projection and omit ordering.
pub const NOTIFICATION_USER_SETTINGS_SCAN_SQL: &str = r#"SELECT "appMetadata", "favoriteRouteIds", "subject", "createdAt", "updatedAt" FROM "UserSettings" AS "UserSettings";"#;

/// Bind the installed primary-key lookup rather than embedding its subject literal.
pub const NOTIFICATION_USER_SETTINGS_FIND_BY_SUBJECT_SQL: &str = r#"SELECT "appMetadata", "favoriteRouteIds", "subject", "createdAt", "updatedAt" FROM "UserSettings" AS "UserSettings" WHERE "UserSettings"."subject" = $1;"#;

/// Match one installed Sequelize instance update without returning or interpolating values.
pub const NOTIFICATION_USER_SETTINGS_UPDATE_SQL: &str =
    r#"UPDATE "UserSettings" SET "appMetadata"=$1,"updatedAt"=$2 WHERE "subject" = $3"#;

/// Carry a driver-decoded PostgreSQL timestamp without choosing a database crate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NotificationUserSettingsTimestamp {
    pub unix_micros: i64,
}

/// Preserve every column selected by the installed model while leaving unused values opaque.
pub struct NotificationUserSettingsSqlRow {
    pub app_metadata: AlertMetadataJsonValue,
    pub favorite_route_ids: AlertMetadataJsonValue,
    pub subject: String,
    pub created_at: NotificationUserSettingsTimestamp,
    pub updated_at: NotificationUserSettingsTimestamp,
}

/// Identify malformed decoded JSON without retaining metadata or token values in diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotificationUserSettingsDecodeError {
    AppMetadataExpectedObjectOrNull,
    AppMetadataContainedNonFiniteNumber,
}

/// Preserve exact instance-update bind order while keeping metadata out of debug output.
pub enum NotificationUserSettingsSqlBind<'a> {
    Jsonb(&'a str),
    Timestamp(NotificationUserSettingsTimestamp),
    Text(&'a str),
}

/// Borrow one closed SQL statement and its three positional instance-update binds.
pub struct NotificationUserSettingsUpdateStatement<'a> {
    pub sql: &'static str,
    pub binds: [NotificationUserSettingsSqlBind<'a>; 3],
}

/// Separate driver rejection from decoded-row and ordered-JSON serialization failures.
#[derive(Debug, PartialEq)]
pub enum NotificationUserSettingsSqlError<E> {
    Load(E),
    Find(E),
    Decode {
        row_index: usize,
        source: NotificationUserSettingsDecodeError,
    },
    Encode(AlertMetadataNormalizationError),
    Update(E),
}

/// Execute only the two installed model statements through an injected PostgreSQL driver.
pub trait NotificationUserSettingsSqlTransport {
    type Error;
    type LoadFuture<'a>: Future<Output = Result<Vec<NotificationUserSettingsSqlRow>, Self::Error>>
        + 'a
    where
        Self: 'a;
    type UpdateFuture<'a>: Future<Output = Result<(), Self::Error>> + 'a
    where
        Self: 'a;
    type FindFuture<'a>: Future<Output = Result<Option<NotificationUserSettingsSqlRow>, Self::Error>>
        + 'a
    where
        Self: 'a;

    /// Return rows in the driver's unchanged result order.
    fn load_user_settings<'a>(&'a mut self, sql: &'static str) -> Self::LoadFuture<'a>;

    /// Find the optional primary-key row through one bound subject parameter.
    fn find_user_settings_by_subject<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> Self::FindFuture<'a>;

    /// Sample the timestamp assigned by Sequelize immediately before its update query.
    fn updated_at_now(&mut self) -> NotificationUserSettingsTimestamp;

    /// Execute one subject-primary-key instance update with positional binds.
    fn update_app_metadata<'a>(
        &'a mut self,
        statement: &'a NotificationUserSettingsUpdateStatement<'a>,
    ) -> Self::UpdateFuture<'a>;
}

/// Load and decode every settings row without adding an order absent from `findAll()`.
pub async fn load_notification_user_settings<T>(
    transport: &mut T,
) -> Result<Vec<WsfNotificationUserSettings>, NotificationUserSettingsSqlError<T::Error>>
where
    T: NotificationUserSettingsSqlTransport,
{
    let rows = transport
        .load_user_settings(NOTIFICATION_USER_SETTINGS_SCAN_SQL)
        .await
        .map_err(NotificationUserSettingsSqlError::Load)?;
    let mut settings = Vec::with_capacity(rows.len());
    // preserve physical driver order because the source does not request an ORDER BY
    for (row_index, row) in rows.into_iter().enumerate() {
        let app_metadata = decode_app_metadata(row.app_metadata)
            .map_err(|source| NotificationUserSettingsSqlError::Decode { row_index, source })?;
        settings.push(WsfNotificationUserSettings {
            subject: row.subject,
            app_metadata,
        });
    }
    Ok(settings)
}

/// Persist one normalized ordered metadata object with Sequelize's managed update timestamp.
pub async fn update_notification_user_settings_metadata<T>(
    transport: &mut T,
    subject: &str,
    app_metadata: &AlertMetadataJsonObject,
) -> Result<(), NotificationUserSettingsSqlError<T::Error>>
where
    T: NotificationUserSettingsSqlTransport,
{
    let updated_at = transport.updated_at_now();
    let app_metadata =
        stringify_app_metadata(app_metadata).map_err(NotificationUserSettingsSqlError::Encode)?;
    let statement = NotificationUserSettingsUpdateStatement {
        sql: NOTIFICATION_USER_SETTINGS_UPDATE_SQL,
        binds: [
            NotificationUserSettingsSqlBind::Jsonb(&app_metadata),
            NotificationUserSettingsSqlBind::Timestamp(updated_at),
            NotificationUserSettingsSqlBind::Text(subject),
        ],
    };
    transport
        .update_app_metadata(&statement)
        .await
        .map_err(NotificationUserSettingsSqlError::Update)
}

/// Clear one permanently rejected token while preserving raw unknown metadata fields and order.
pub async fn clear_rejected_notification_token<T>(
    transport: &mut T,
    subject: &str,
) -> Result<bool, NotificationUserSettingsSqlError<T::Error>>
where
    T: NotificationUserSettingsSqlTransport,
{
    // source message data rejects a falsey user ID before loading the model
    if subject.is_empty() {
        return Ok(false);
    }
    let Some(row) = transport
        .find_user_settings_by_subject(NOTIFICATION_USER_SETTINGS_FIND_BY_SUBJECT_SQL, subject)
        .await
        .map_err(NotificationUserSettingsSqlError::Find)?
    else {
        return Ok(false);
    };
    let mut app_metadata = decode_app_metadata(row.app_metadata)
        .map_err(|source| NotificationUserSettingsSqlError::Decode {
            row_index: 0,
            source,
        })?
        .unwrap_or_default();
    app_metadata.set("fcmToken", AlertMetadataJsonValue::Null);
    update_notification_user_settings_metadata(transport, subject, &app_metadata).await?;
    Ok(true)
}

/// Accept only a decoded JSON object or the source's defensive null branch.
fn decode_app_metadata(
    value: AlertMetadataJsonValue,
) -> Result<Option<AlertMetadataJsonObject>, NotificationUserSettingsDecodeError> {
    match value {
        AlertMetadataJsonValue::Null => Ok(None),
        AlertMetadataJsonValue::Object(object) => {
            validate_finite_json_object(&object)?;
            Ok(Some(object))
        }
        _ => Err(NotificationUserSettingsDecodeError::AppMetadataExpectedObjectOrNull),
    }
}

/// Reject non-JSON numeric values before they enter the accepted ordered metadata model.
fn validate_finite_json_object(
    object: &AlertMetadataJsonObject,
) -> Result<(), NotificationUserSettingsDecodeError> {
    // validate every own value without exposing its key or contents in an error
    for (_, value) in object.entries() {
        validate_finite_json_value(value)?;
    }
    Ok(())
}

/// Recursively enforce the finite-number invariant of PostgreSQL JSONB values.
fn validate_finite_json_value(
    value: &AlertMetadataJsonValue,
) -> Result<(), NotificationUserSettingsDecodeError> {
    match value {
        AlertMetadataJsonValue::Number(value) if !value.is_finite() => {
            Err(NotificationUserSettingsDecodeError::AppMetadataContainedNonFiniteNumber)
        }
        AlertMetadataJsonValue::Array(values) => {
            // validate dense members in their decoded source order
            for value in values {
                validate_finite_json_value(value)?;
            }
            Ok(())
        }
        AlertMetadataJsonValue::Object(object) => validate_finite_json_object(object),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "notification_user_settings_sql_tests.rs"]
mod tests;
