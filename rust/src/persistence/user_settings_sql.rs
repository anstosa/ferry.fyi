//! actual authenticated user-settings persistence over prepared PostgreSQL statements.

use std::{future::Future, marker::PhantomData};

use super::keyed_find_or_create::{
    KeyedFindOrCreateError, KeyedFindOrCreatePort, KeyedReadScope, keyed_find_or_create,
};
use crate::{
    api::{user_read, user_update},
    jobs::{
        alert_metadata_normalization::{
            AlertMetadataJsonObject, AlertMetadataJsonValue, AlertMetadataNormalizationError,
            has_app_metadata_changed, normalize_app_metadata,
        },
        alert_subscription_rules::{AlertRule, AlertSubscriptionChannel},
    },
};

/// match the installed primary-key lookup while binding the authenticated subject.
pub const USER_SETTINGS_SELECT_SQL: &str = r#"SELECT "appMetadata", "favoriteRouteIds", "subject", "createdAt", "updatedAt" FROM "UserSettings" AS "UserSettings" WHERE "UserSettings"."subject" = $1;"#;
/// insert the exact empty source defaults under the shared keyed conflict sequence.
pub const USER_SETTINGS_CREATE_SQL: &str = r#"INSERT INTO "UserSettings" ("appMetadata","favoriteRouteIds","subject","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$4) ON CONFLICT ("subject") DO NOTHING RETURNING "appMetadata","favoriteRouteIds","subject","createdAt","updatedAt";"#;
/// persist only changed metadata plus Sequelize's managed update timestamp.
pub const USER_SETTINGS_UPDATE_METADATA_SQL: &str =
    r#"UPDATE "UserSettings" SET "appMetadata"=$1,"updatedAt"=$2 WHERE "subject" = $3"#;
/// persist only changed favorites plus Sequelize's managed update timestamp.
pub const USER_SETTINGS_UPDATE_FAVORITES_SQL: &str =
    r#"UPDATE "UserSettings" SET "favoriteRouteIds"=$1,"updatedAt"=$2 WHERE "subject" = $3"#;
/// persist both changed JSONB fields in the actual request-object property order.
pub const USER_SETTINGS_UPDATE_BOTH_SQL: &str = r#"UPDATE "UserSettings" SET "appMetadata"=$1,"favoriteRouteIds"=$2,"updatedAt"=$3 WHERE "subject" = $4"#;

/// carry one driver-neutral PostgreSQL timestamp.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserSettingsSqlTimestamp {
    pub unix_micros: i64,
}

/// preserve every installed model column returned from a read or insert.
#[derive(Clone, Debug, PartialEq)]
pub struct UserSettingsSqlRow {
    pub app_metadata: AlertMetadataJsonObject,
    pub favorite_route_ids: Vec<String>,
    pub subject: String,
    pub created_at: UserSettingsSqlTimestamp,
    pub updated_at: UserSettingsSqlTimestamp,
}

/// bind the exact empty defaults and one shared Sequelize creation clock.
#[derive(Clone, Debug, PartialEq)]
pub struct UserSettingsCreateBind {
    pub app_metadata: AlertMetadataJsonObject,
    pub favorite_route_ids: Vec<String>,
    pub subject: String,
    pub created_updated_at: UserSettingsSqlTimestamp,
}

/// preserve typed JSONB values instead of serializing account data into diagnostics.
pub enum UserSettingsSqlBind<'a> {
    AppMetadata(&'a AlertMetadataJsonObject),
    FavoriteRouteIds(&'a [String]),
    Timestamp(UserSettingsSqlTimestamp),
    Subject(&'a str),
}

/// borrow one complete prepared update and its positional values.
pub struct UserSettingsUpdateStatement<'a> {
    pub sql: &'static str,
    pub binds: Vec<UserSettingsSqlBind<'a>>,
    pub legacy_ticket_write: bool,
    pub previous_metadata: Option<&'a AlertMetadataJsonObject>,
}

/// distinguish source transaction failures, malformed scope, and metadata projection.
#[derive(Debug, PartialEq)]
pub enum UserSettingsSqlError<E> {
    FindOrCreate(KeyedFindOrCreateError<E>),
    IncoherentMetadataCarrier,
    IncoherentSubject,
    Metadata(AlertMetadataNormalizationError),
    NonfiniteJsonNumber,
    Update(E),
}

/// report whether Sequelize would send an instance update and which fields changed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UserSettingsSaveOutcome {
    Noop,
    Metadata,
    Favorites,
    MetadataAndFavorites,
}

/// supply exact transaction, row-decoding, timestamp, and instance-update operations.
pub trait UserSettingsSqlTransport: Send {
    type Error: Send;
    type Transaction: Send;

    /// begin the internal transaction owned by installed `findOrCreate`.
    fn begin_user_settings(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// return the exact subject row in the requested transaction scope.
    fn select_user_settings<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<UserSettingsSqlRow>, Self::Error>> + Send + 'a;

    /// sample one clock only after the initial subject lookup is absent.
    fn sample_create_timestamp(&mut self) -> UserSettingsSqlTimestamp;

    /// return the inserted row or `None` only after the exact subject conflict.
    fn insert_user_settings<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: UserSettingsCreateBind,
    ) -> impl Future<Output = Result<Option<UserSettingsSqlRow>, Self::Error>> + Send + 'a;

    /// observe the internal transaction final commit even after a body failure.
    fn commit_user_settings(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// sample the managed update clock only for a statement with dirty fields.
    fn sample_update_timestamp(&mut self) -> UserSettingsSqlTimestamp;

    /// map native driver wallet conflicts to the application boundary
    fn is_ticket_wallet_conflict(_error: &Self::Error) -> bool {
        false
    }

    /// execute one exact installed instance update.
    fn execute_user_settings_update<'a>(
        &'a mut self,
        statement: &'a UserSettingsUpdateStatement<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a;
}

struct UserSettingsPort<'transport, 'subject, T> {
    transport: &'transport mut T,
    subject: PhantomData<&'subject str>,
}

impl<'subject, T: UserSettingsSqlTransport> KeyedFindOrCreatePort
    for UserSettingsPort<'_, 'subject, T>
{
    type Request = &'subject str;
    type Row = UserSettingsSqlRow;
    type Error = T::Error;
    type Transaction = T::Transaction;

    /// delegate the exact internal transaction start.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.transport.begin_user_settings()
    }

    /// preserve the initial or conflict-reread scope selected by the shared owner.
    fn select<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        subject: Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        self.transport
            .select_user_settings(scope, USER_SETTINGS_SELECT_SQL, subject)
    }

    /// bind empty JSONB defaults and one source creation timestamp.
    fn create<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        subject: Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        let bind = UserSettingsCreateBind {
            app_metadata: AlertMetadataJsonObject::default(),
            favorite_route_ids: Vec::new(),
            subject: subject.to_owned(),
            created_updated_at: self.transport.sample_create_timestamp(),
        };
        self.transport
            .insert_user_settings(transaction, USER_SETTINGS_CREATE_SQL, bind)
    }

    /// close the same transaction through the shared finally precedence.
    fn commit(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.transport.commit_user_settings(transaction)
    }
}

/// find or create only the authenticated subject with the source empty defaults.
pub async fn find_or_create_user_settings<T: UserSettingsSqlTransport>(
    transport: &mut T,
    subject: &str,
) -> Result<UserSettingsSqlRow, UserSettingsSqlError<T::Error>> {
    let mut port = UserSettingsPort {
        transport,
        subject: PhantomData,
    };
    let row = keyed_find_or_create(&mut port, subject)
        .await
        .map_err(UserSettingsSqlError::FindOrCreate)?;
    // the primary-key adapter must never cross the authenticated account scope
    if row.subject != subject {
        return Err(UserSettingsSqlError::IncoherentSubject);
    }
    Ok(row)
}

/// normalize one loaded row into the existing authenticated read effect projection.
pub fn project_user_settings_read(
    row: &UserSettingsSqlRow,
    route_terminal_groups: &[Vec<String>],
) -> Result<user_read::UserSettingsProjection, UserSettingsSqlError<core::convert::Infallible>> {
    let normalized = normalize_app_metadata(&row.app_metadata, route_terminal_groups)
        .map_err(UserSettingsSqlError::Metadata)?;
    let changed = has_app_metadata_changed(&row.app_metadata, normalized.raw())
        .map_err(UserSettingsSqlError::Metadata)?;
    Ok(user_read::UserSettingsProjection {
        app_metadata_changed: changed,
        favorite_route_ids: row.favorite_route_ids.clone(),
        normalized_app_metadata: user_read::UserReadNormalizedMetadata::from_parts(
            read_app_metadata(normalized.raw(), normalized.typed_alert_rules()),
            read_ordered_json_object(normalized.raw()),
        ),
        subject: row.subject.clone(),
    })
}

/// normalize one loaded row into the existing authenticated update effect state.
pub fn project_user_settings_update(
    row: &UserSettingsSqlRow,
    route_terminal_groups: &[Vec<String>],
) -> Result<user_update::UserUpdateSettingsState, UserSettingsSqlError<core::convert::Infallible>> {
    let normalized = normalize_app_metadata(&row.app_metadata, route_terminal_groups)
        .map_err(UserSettingsSqlError::Metadata)?;
    Ok(user_update::UserUpdateSettingsState {
        app_metadata: user_update::UserUpdateNormalizedMetadata::from_parts(
            update_app_metadata(normalized.raw(), normalized.typed_alert_rules()),
            update_ordered_json_object(normalized.raw()),
        ),
        favorite_route_ids: row.favorite_route_ids.clone(),
        subject: row.subject.clone(),
    })
}

/// normalize submitted ordered metadata through the accepted source-policy owner.
pub fn normalize_user_update_metadata(
    input: &user_update::UserUpdateJson,
    route_terminal_groups: &[Vec<String>],
) -> Result<
    Option<user_update::UserUpdateNormalizedMetadata>,
    UserSettingsSqlError<core::convert::Infallible>,
> {
    let user_update::UserUpdateJson::Object(_) = input else {
        return Ok(None);
    };
    let mut source = update_json_object_to_metadata(input)?;
    // submitted ticket lists are all-or-nothing before persisted normalization
    if matches!(
        source.get("tickets"),
        Some(AlertMetadataJsonValue::Array(values))
            if values
                .iter()
                .any(|value| !matches!(value, AlertMetadataJsonValue::String(_)))
    ) {
        source.delete("tickets");
    }
    let normalized = normalize_app_metadata(&source, route_terminal_groups)
        .map_err(UserSettingsSqlError::Metadata)?;
    Ok(Some(user_update::UserUpdateNormalizedMetadata::from_parts(
        update_app_metadata(normalized.raw(), normalized.typed_alert_rules()),
        update_ordered_json_object(normalized.raw()),
    )))
}

/// persist normalized read metadata only after the read policy reported a change.
pub async fn save_user_read_metadata<T: UserSettingsSqlTransport>(
    transport: &mut T,
    row: &mut UserSettingsSqlRow,
    metadata: &user_read::UserReadNormalizedMetadata,
) -> Result<UserSettingsSaveOutcome, UserSettingsSqlError<T::Error>> {
    let next = read_json_object_to_metadata::<T::Error>(metadata.raw())?;
    let normalized = normalize_app_metadata(&next, &[]).map_err(UserSettingsSqlError::Metadata)?;
    // reject reordered, duplicate, unsupported, or mismatched raw and typed projections
    if read_ordered_json_object(normalized.raw()) != *metadata.raw()
        || read_app_metadata(normalized.raw(), normalized.typed_alert_rules()) != *metadata.known()
    {
        return Err(UserSettingsSqlError::IncoherentMetadataCarrier);
    }
    save_user_settings(transport, row, next, None, false).await
}

/// persist normalized update metadata and an optional validated favorites replacement.
pub async fn save_user_update_settings<T: UserSettingsSqlTransport>(
    transport: &mut T,
    row: &mut UserSettingsSqlRow,
    metadata: &user_update::UserUpdateNormalizedMetadata,
    favorite_route_ids: Option<&[String]>,
) -> Result<UserSettingsSaveOutcome, UserSettingsSqlError<T::Error>> {
    save_user_update_with_ticket_intent(transport, row, metadata, favorite_route_ids, false).await
}

/// persist a validated user projection with explicit legacy ticket intent
pub async fn save_user_update_with_ticket_intent<T: UserSettingsSqlTransport>(
    transport: &mut T,
    row: &mut UserSettingsSqlRow,
    metadata: &user_update::UserUpdateNormalizedMetadata,
    favorite_route_ids: Option<&[String]>,
    legacy_ticket_write: bool,
) -> Result<UserSettingsSaveOutcome, UserSettingsSqlError<T::Error>> {
    let next = update_json_object_to_metadata::<T::Error>(metadata.raw())?;
    let normalized = normalize_app_metadata(&next, &[]).map_err(UserSettingsSqlError::Metadata)?;
    // validate the complete carrier before any update clock or driver bind
    if update_ordered_json_object(normalized.raw()) != *metadata.raw()
        || update_app_metadata(normalized.raw(), normalized.typed_alert_rules())
            != *metadata.known()
    {
        return Err(UserSettingsSqlError::IncoherentMetadataCarrier);
    }
    save_user_settings(
        transport,
        row,
        next,
        favorite_route_ids,
        legacy_ticket_write,
    )
    .await
}

/// apply Sequelize structural dirtiness and exact field-order statements.
async fn save_user_settings<T: UserSettingsSqlTransport>(
    transport: &mut T,
    row: &mut UserSettingsSqlRow,
    next_metadata: AlertMetadataJsonObject,
    favorite_route_ids: Option<&[String]>,
    legacy_ticket_write: bool,
) -> Result<UserSettingsSaveOutcome, UserSettingsSqlError<T::Error>> {
    let metadata_dirty = !json_object_equal(&row.app_metadata, &next_metadata);
    let favorites_dirty =
        favorite_route_ids.is_some_and(|favorites| favorites != row.favorite_route_ids.as_slice());
    let outcome = match (metadata_dirty, favorites_dirty) {
        (false, false) => return Ok(UserSettingsSaveOutcome::Noop),
        (true, false) => UserSettingsSaveOutcome::Metadata,
        (false, true) => UserSettingsSaveOutcome::Favorites,
        (true, true) => UserSettingsSaveOutcome::MetadataAndFavorites,
    };
    let timestamp = transport.sample_update_timestamp();
    let statement = match outcome {
        UserSettingsSaveOutcome::Metadata => UserSettingsUpdateStatement {
            legacy_ticket_write,
            previous_metadata: Some(&row.app_metadata),
            sql: USER_SETTINGS_UPDATE_METADATA_SQL,
            binds: vec![
                UserSettingsSqlBind::AppMetadata(&next_metadata),
                UserSettingsSqlBind::Timestamp(timestamp),
                UserSettingsSqlBind::Subject(&row.subject),
            ],
        },
        UserSettingsSaveOutcome::Favorites => UserSettingsUpdateStatement {
            legacy_ticket_write,
            previous_metadata: None,
            sql: USER_SETTINGS_UPDATE_FAVORITES_SQL,
            binds: vec![
                UserSettingsSqlBind::FavoriteRouteIds(
                    favorite_route_ids.expect("dirty favorites are present"),
                ),
                UserSettingsSqlBind::Timestamp(timestamp),
                UserSettingsSqlBind::Subject(&row.subject),
            ],
        },
        UserSettingsSaveOutcome::MetadataAndFavorites => UserSettingsUpdateStatement {
            legacy_ticket_write,
            previous_metadata: Some(&row.app_metadata),
            sql: USER_SETTINGS_UPDATE_BOTH_SQL,
            binds: vec![
                UserSettingsSqlBind::AppMetadata(&next_metadata),
                UserSettingsSqlBind::FavoriteRouteIds(
                    favorite_route_ids.expect("dirty favorites are present"),
                ),
                UserSettingsSqlBind::Timestamp(timestamp),
                UserSettingsSqlBind::Subject(&row.subject),
            ],
        },
        UserSettingsSaveOutcome::Noop => unreachable!("no-op returned before clock sampling"),
    };
    transport
        .execute_user_settings_update(&statement)
        .await
        .map_err(UserSettingsSqlError::Update)?;
    // mutate the retained instance only after the driver confirms the update
    if metadata_dirty {
        row.app_metadata = next_metadata;
    }
    // retain the submitted replacement only after the same confirmed update
    if let Some(favorites) = favorite_route_ids.filter(|_| favorites_dirty) {
        row.favorite_route_ids = favorites.to_vec();
    }
    row.updated_at = timestamp;
    Ok(outcome)
}

/// reproduce Lodash structural equality for JSONB objects without key-order sensitivity.
fn json_object_equal(left: &AlertMetadataJsonObject, right: &AlertMetadataJsonObject) -> bool {
    left.entries().len() == right.entries().len()
        && left.entries().iter().all(|(key, value)| {
            right
                .get(key)
                .is_some_and(|other| json_value_equal(value, other))
        })
}

/// compare JSON arrays by position and nested objects by property identity.
fn json_value_equal(left: &AlertMetadataJsonValue, right: &AlertMetadataJsonValue) -> bool {
    match (left, right) {
        (AlertMetadataJsonValue::Null, AlertMetadataJsonValue::Null) => true,
        (AlertMetadataJsonValue::Bool(left), AlertMetadataJsonValue::Bool(right)) => left == right,
        (AlertMetadataJsonValue::Number(left), AlertMetadataJsonValue::Number(right)) => {
            left == right || (left.is_nan() && right.is_nan())
        }
        (AlertMetadataJsonValue::String(left), AlertMetadataJsonValue::String(right)) => {
            left == right
        }
        (AlertMetadataJsonValue::Array(left), AlertMetadataJsonValue::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| json_value_equal(left, right))
        }
        (AlertMetadataJsonValue::Object(left), AlertMetadataJsonValue::Object(right)) => {
            json_object_equal(left, right)
        }
        _ => false,
    }
}

/// convert ordered normalized metadata to the lossless read carrier.
fn read_ordered_json_object(raw: &AlertMetadataJsonObject) -> user_read::UserReadJson {
    user_read::UserReadJson::Object(
        raw.entries()
            .iter()
            .map(|(name, value)| (name.clone(), read_ordered_json_value(value)))
            .collect(),
    )
}

/// convert one normalized value without changing any nested property order.
fn read_ordered_json_value(value: &AlertMetadataJsonValue) -> user_read::UserReadJson {
    match value {
        AlertMetadataJsonValue::Null => user_read::UserReadJson::Null,
        AlertMetadataJsonValue::Bool(value) => user_read::UserReadJson::Boolean(*value),
        AlertMetadataJsonValue::Number(value) => user_read::UserReadJson::Number(*value),
        AlertMetadataJsonValue::String(value) => user_read::UserReadJson::String(value.clone()),
        AlertMetadataJsonValue::Array(values) => {
            user_read::UserReadJson::Array(values.iter().map(read_ordered_json_value).collect())
        }
        AlertMetadataJsonValue::Object(value) => read_ordered_json_object(value),
    }
}

/// convert ordered normalized metadata to the lossless update carrier.
fn update_ordered_json_object(raw: &AlertMetadataJsonObject) -> user_update::UserUpdateJson {
    user_update::UserUpdateJson::Object(
        raw.entries()
            .iter()
            .map(|(name, value)| (name.clone(), update_ordered_json_value(value)))
            .collect(),
    )
}

/// convert one normalized value without changing any nested property order.
fn update_ordered_json_value(value: &AlertMetadataJsonValue) -> user_update::UserUpdateJson {
    match value {
        AlertMetadataJsonValue::Null => user_update::UserUpdateJson::Null,
        AlertMetadataJsonValue::Bool(value) => user_update::UserUpdateJson::Boolean(*value),
        AlertMetadataJsonValue::Number(value) => user_update::UserUpdateJson::Number(*value),
        AlertMetadataJsonValue::String(value) => user_update::UserUpdateJson::String(value.clone()),
        AlertMetadataJsonValue::Array(values) => user_update::UserUpdateJson::Array(
            values.iter().map(update_ordered_json_value).collect(),
        ),
        AlertMetadataJsonValue::Object(value) => update_ordered_json_object(value),
    }
}

/// decode one ordered read carrier while rejecting impossible JSON numbers.
fn read_json_object_to_metadata<E>(
    input: &user_read::UserReadJson,
) -> Result<AlertMetadataJsonObject, UserSettingsSqlError<E>> {
    let user_read::UserReadJson::Object(fields) = input else {
        return Err(UserSettingsSqlError::IncoherentMetadataCarrier);
    };
    fields
        .iter()
        .map(|(name, value)| Ok((name.clone(), read_json_to_metadata::<E>(value)?)))
        .collect::<Result<Vec<_>, _>>()
        .map(AlertMetadataJsonObject::new)
}

/// decode one ordered read value while rejecting impossible JSON numbers.
fn read_json_to_metadata<E>(
    value: &user_read::UserReadJson,
) -> Result<AlertMetadataJsonValue, UserSettingsSqlError<E>> {
    Ok(match value {
        user_read::UserReadJson::Null => AlertMetadataJsonValue::Null,
        user_read::UserReadJson::Boolean(value) => AlertMetadataJsonValue::Bool(*value),
        user_read::UserReadJson::Number(value) => {
            // postgreSQL JSONB cannot represent nonfinite JSON numbers
            if !value.is_finite() {
                return Err(UserSettingsSqlError::NonfiniteJsonNumber);
            }
            AlertMetadataJsonValue::Number(*value)
        }
        user_read::UserReadJson::String(value) => AlertMetadataJsonValue::String(value.clone()),
        user_read::UserReadJson::Array(values) => AlertMetadataJsonValue::Array(
            values
                .iter()
                .map(read_json_to_metadata::<E>)
                .collect::<Result<_, _>>()?,
        ),
        user_read::UserReadJson::Object(fields) => {
            AlertMetadataJsonValue::Object(AlertMetadataJsonObject::new(
                fields
                    .iter()
                    .map(|(name, value)| Ok((name.clone(), read_json_to_metadata::<E>(value)?)))
                    .collect::<Result<_, UserSettingsSqlError<E>>>()?,
            ))
        }
    })
}

/// decode one ordered update carrier while rejecting impossible JSON numbers.
fn update_json_object_to_metadata<E>(
    input: &user_update::UserUpdateJson,
) -> Result<AlertMetadataJsonObject, UserSettingsSqlError<E>> {
    let user_update::UserUpdateJson::Object(fields) = input else {
        return Err(UserSettingsSqlError::IncoherentMetadataCarrier);
    };
    fields
        .iter()
        .map(|(name, value)| Ok((name.clone(), update_json_to_metadata::<E>(value)?)))
        .collect::<Result<Vec<_>, _>>()
        .map(AlertMetadataJsonObject::new)
}

/// decode one ordered update value while rejecting impossible JSON numbers.
fn update_json_to_metadata<E>(
    value: &user_update::UserUpdateJson,
) -> Result<AlertMetadataJsonValue, UserSettingsSqlError<E>> {
    Ok(match value {
        user_update::UserUpdateJson::Null => AlertMetadataJsonValue::Null,
        user_update::UserUpdateJson::Boolean(value) => AlertMetadataJsonValue::Bool(*value),
        user_update::UserUpdateJson::Number(value) => {
            // jSON request parsing cannot produce nonfinite values
            if !value.is_finite() {
                return Err(UserSettingsSqlError::NonfiniteJsonNumber);
            }
            AlertMetadataJsonValue::Number(*value)
        }
        user_update::UserUpdateJson::String(value) => AlertMetadataJsonValue::String(value.clone()),
        user_update::UserUpdateJson::Array(values) => AlertMetadataJsonValue::Array(
            values
                .iter()
                .map(update_json_to_metadata::<E>)
                .collect::<Result<_, _>>()?,
        ),
        user_update::UserUpdateJson::Object(fields) => {
            AlertMetadataJsonValue::Object(AlertMetadataJsonObject::new(
                fields
                    .iter()
                    .map(|(name, value)| Ok((name.clone(), update_json_to_metadata::<E>(value)?)))
                    .collect::<Result<_, UserSettingsSqlError<E>>>()?,
            ))
        }
    })
}

/// convert normalized raw metadata to the generated read contract.
fn read_app_metadata(
    raw: &AlertMetadataJsonObject,
    rules: Option<&[AlertRule]>,
) -> user_read::AppMetadata {
    user_read::AppMetadata {
        alert_rules: rules.map(|rules| rules.iter().map(read_rule).collect()),
        alert_subscriptions: None,
        tickets: string_array(raw.get("tickets")),
        email_imported_tickets: string_array(raw.get("emailImportedTickets")),
        subscribed_terminals: None,
        fcm_token: optional_token(raw.get("fcmToken")),
    }
}

/// convert normalized raw metadata to the generated update contract.
fn update_app_metadata(
    raw: &AlertMetadataJsonObject,
    rules: Option<&[AlertRule]>,
) -> user_update::AppMetadata {
    user_update::AppMetadata {
        alert_rules: rules.map(|rules| rules.iter().map(update_rule).collect()),
        alert_subscriptions: None,
        tickets: string_array(raw.get("tickets")),
        email_imported_tickets: string_array(raw.get("emailImportedTickets")),
        subscribed_terminals: None,
        fcm_token: optional_token(raw.get("fcmToken")),
    }
}

/// decode one normalized string array that was already validated by policy.
fn string_array(value: Option<&AlertMetadataJsonValue>) -> Option<Vec<String>> {
    let AlertMetadataJsonValue::Array(values) = value? else {
        return None;
    };
    Some(
        values
            .iter()
            .filter_map(|value| match value {
                AlertMetadataJsonValue::String(value) => Some(value.clone()),
                _ => None,
            })
            .collect(),
    )
}

/// preserve missing, explicit null, and string token states.
fn optional_token(value: Option<&AlertMetadataJsonValue>) -> Option<Option<String>> {
    match value {
        Some(AlertMetadataJsonValue::Null) => Some(None),
        Some(AlertMetadataJsonValue::String(value)) => Some(Some(value.clone())),
        _ => None,
    }
}

/// convert one matching-safe rule to the generated read contract.
fn read_rule(rule: &AlertRule) -> user_read::AlertRule {
    user_read::AlertRule {
        channels: rule.channels.iter().copied().map(read_channel).collect(),
        date: rule.date.clone(),
        days_of_week: rule.days_of_week.clone(),
        enabled: rule.enabled,
        end_time: rule.end_time.clone(),
        id: rule.id.clone(),
        nickname: rule.nickname.clone(),
        route_key: rule.route_key.clone(),
        start_time: rule.start_time.clone(),
        terminal_ids: rule.terminal_ids.clone(),
    }
}

/// convert one matching-safe rule to the generated update contract.
fn update_rule(rule: &AlertRule) -> user_update::AlertRule {
    user_update::AlertRule {
        channels: rule.channels.iter().copied().map(update_channel).collect(),
        date: rule.date.clone(),
        days_of_week: rule.days_of_week.clone(),
        enabled: rule.enabled,
        end_time: rule.end_time.clone(),
        id: rule.id.clone(),
        nickname: rule.nickname.clone(),
        route_key: rule.route_key.clone(),
        start_time: rule.start_time.clone(),
        terminal_ids: rule.terminal_ids.clone(),
    }
}

/// preserve exact channel identity in the read generated type.
const fn read_channel(channel: AlertSubscriptionChannel) -> user_read::AlertSubscriptionChannel {
    match channel {
        AlertSubscriptionChannel::Cancellations => {
            user_read::AlertSubscriptionChannel::Cancellations
        }
        AlertSubscriptionChannel::Delays => user_read::AlertSubscriptionChannel::Delays,
        AlertSubscriptionChannel::SailingUpdates => {
            user_read::AlertSubscriptionChannel::SailingUpdates
        }
        AlertSubscriptionChannel::ServiceAlerts => {
            user_read::AlertSubscriptionChannel::ServiceAlerts
        }
        AlertSubscriptionChannel::WaitTimes => user_read::AlertSubscriptionChannel::WaitTimes,
    }
}

/// preserve exact channel identity in the update generated type.
const fn update_channel(
    channel: AlertSubscriptionChannel,
) -> user_update::AlertSubscriptionChannel {
    match channel {
        AlertSubscriptionChannel::Cancellations => {
            user_update::AlertSubscriptionChannel::Cancellations
        }
        AlertSubscriptionChannel::Delays => user_update::AlertSubscriptionChannel::Delays,
        AlertSubscriptionChannel::SailingUpdates => {
            user_update::AlertSubscriptionChannel::SailingUpdates
        }
        AlertSubscriptionChannel::ServiceAlerts => {
            user_update::AlertSubscriptionChannel::ServiceAlerts
        }
        AlertSubscriptionChannel::WaitTimes => user_update::AlertSubscriptionChannel::WaitTimes,
    }
}

#[cfg(test)]
#[path = "user_settings_sql_tests.rs"]
mod tests;
