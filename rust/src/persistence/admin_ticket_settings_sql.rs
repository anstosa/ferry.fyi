//! Held prepared SQL ownership for the singleton ticket lookup control.

use std::future::Future;

use super::keyed_find_or_create::{
    KeyedFindOrCreateError, KeyedFindOrCreatePort, KeyedReadScope, keyed_find_or_create,
};
use crate::api::admin_ticket_settings::{
    AdminTicketLookupSettings, TICKET_LOOKUP_USER_AGENT_PROFILES, TicketLookupUserAgentProfile,
    TicketLookupUserAgentProfileId,
};

/// Preserve the source singleton key.
pub const TICKET_LOOKUP_CONTROL_KEY: &str = "wave2go";
/// Preserve the source cache lifetime.
pub const TICKET_LOOKUP_CACHE_TTL_SECONDS: f64 = 30.0 * 60.0;
/// Read the installed model row by its exact primary key.
pub const ADMIN_TICKET_SETTINGS_SELECT_SQL: &str = r#"SELECT "key", "userAgentProfile", "createdAt", "updatedAt" FROM "TicketLookupControls" AS "TicketLookupControl" WHERE "TicketLookupControl"."key" = $1;"#;
/// Create only the absent singleton with the source default and one model clock.
pub const ADMIN_TICKET_SETTINGS_CREATE_SQL: &str = r#"INSERT INTO "TicketLookupControls" ("key", "userAgentProfile", "createdAt", "updatedAt") VALUES ($1, $2, $3, $3) ON CONFLICT ("key") DO NOTHING RETURNING "key", "userAgentProfile", "createdAt", "updatedAt";"#;
/// Update only a changed selected profile with one model clock.
pub const ADMIN_TICKET_SETTINGS_UPDATE_SQL: &str =
    r#"UPDATE "TicketLookupControls" SET "userAgentProfile"=$1,"updatedAt"=$2 WHERE "key" = $3;"#;

/// Retain the raw stored profile so corrupt rows project the source default but remain dirty.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TicketLookupControlRow {
    pub key: String,
    pub user_agent_profile: String,
}

/// Bind the exact singleton defaults and one creation clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminTicketSettingsCreateBind {
    pub created_updated_at_millis: i64,
}

/// Bind one validated changed profile and model update clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminTicketSettingsUpdateBind {
    pub profile: TicketLookupUserAgentProfileId,
    pub updated_at_millis: i64,
}

/// Keep source lookup, validation and persistence failures distinct.
#[derive(Debug, Eq, PartialEq)]
pub enum AdminTicketSettingsSqlError<E> {
    Keyed(KeyedFindOrCreateError<E>),
    IncoherentRow,
    Update(E),
}

/// Execute the installed singleton find-or-create and dirty update statements.
pub trait AdminTicketSettingsSqlTransport: Send {
    type Error: Send;
    type Transaction: Send;

    /// Begin the internal source find-or-create transaction.
    fn begin_control(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// Read the singleton from the requested find-or-create scope.
    fn select_control<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        key: &'static str,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a;

    /// Sample the model clock only on an absent-row creation path.
    fn sample_create_millis(&mut self) -> i64;

    /// Insert the singleton or return None for its exact primary-key race.
    fn insert_control<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        key: &'static str,
        bind: AdminTicketSettingsCreateBind,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a;

    /// Observe the internal find-or-create commit.
    fn commit_control(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Sample the model clock only when the stored raw value changes.
    fn sample_update_millis(&mut self) -> i64;

    /// Persist the dirty field on the already loaded singleton instance.
    fn update_control(
        &mut self,
        sql: &'static str,
        key: &'static str,
        bind: AdminTicketSettingsUpdateBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

struct TicketControlPort<'a, T>(&'a mut T);

impl<T: AdminTicketSettingsSqlTransport> KeyedFindOrCreatePort for TicketControlPort<'_, T> {
    type Request = ();
    type Row = TicketLookupControlRow;
    type Error = T::Error;
    type Transaction = T::Transaction;

    /// Begin the actual singleton transaction.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.0.begin_control()
    }

    /// Preserve the source inside and conflict-reread scopes.
    fn select<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        (): Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        self.0.select_control(
            scope,
            ADMIN_TICKET_SETTINGS_SELECT_SQL,
            TICKET_LOOKUP_CONTROL_KEY,
        )
    }

    /// Create the absent singleton with the source default.
    fn create<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        (): Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        let bind = AdminTicketSettingsCreateBind {
            created_updated_at_millis: self.0.sample_create_millis(),
        };
        self.0.insert_control(
            transaction,
            ADMIN_TICKET_SETTINGS_CREATE_SQL,
            TICKET_LOOKUP_CONTROL_KEY,
            bind,
        )
    }

    /// Commit through the shared source-compatible find-or-create owner.
    fn commit(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0.commit_control(transaction)
    }
}

/// Parse only one generated TypeScript profile identifier.
pub fn parse_ticket_profile(value: &str) -> Option<TicketLookupUserAgentProfileId> {
    TICKET_LOOKUP_USER_AGENT_PROFILES
        .iter()
        .find(|profile| profile.id.as_str() == value)
        .map(|profile| profile.id)
}

/// Build the exact public settings projection, defaulting only corrupt stored values.
pub fn project_ticket_settings(row: &TicketLookupControlRow) -> AdminTicketLookupSettings {
    let selected = parse_ticket_profile(&row.user_agent_profile)
        .unwrap_or(TicketLookupUserAgentProfileId::IdentifiedContact);
    AdminTicketLookupSettings::new(
        TICKET_LOOKUP_CACHE_TTL_SECONDS,
        selected,
        TICKET_LOOKUP_USER_AGENT_PROFILES
            .iter()
            .map(|profile| TicketLookupUserAgentProfile {
                id: profile.id,
                label: profile.label.into(),
                user_agent: profile.user_agent.into(),
            })
            .collect(),
    )
}

/// Load the singleton under the installed find-or-create ordering.
pub async fn load_ticket_control<T: AdminTicketSettingsSqlTransport>(
    transport: &mut T,
) -> Result<TicketLookupControlRow, AdminTicketSettingsSqlError<T::Error>> {
    let row = keyed_find_or_create(&mut TicketControlPort(transport), ())
        .await
        .map_err(AdminTicketSettingsSqlError::Keyed)?;
    // the exact singleton key cannot be substituted by the driver
    if row.key != TICKET_LOOKUP_CONTROL_KEY {
        return Err(AdminTicketSettingsSqlError::IncoherentRow);
    }
    Ok(row)
}

/// Read the projected source settings.
pub async fn read_ticket_settings<T: AdminTicketSettingsSqlTransport>(
    transport: &mut T,
) -> Result<AdminTicketLookupSettings, AdminTicketSettingsSqlError<T::Error>> {
    load_ticket_control(transport)
        .await
        .map(|row| project_ticket_settings(&row))
}

/// Read the selected generated outbound user agent.
pub async fn read_ticket_user_agent<T: AdminTicketSettingsSqlTransport>(
    transport: &mut T,
) -> Result<&'static str, AdminTicketSettingsSqlError<T::Error>> {
    let row = load_ticket_control(transport).await?;
    let selected = parse_ticket_profile(&row.user_agent_profile)
        .unwrap_or(TicketLookupUserAgentProfileId::IdentifiedContact);
    Ok(TICKET_LOOKUP_USER_AGENT_PROFILES
        .iter()
        .find(|profile| profile.id == selected)
        .map_or(TICKET_LOOKUP_USER_AGENT_PROFILES[0].user_agent, |profile| {
            profile.user_agent
        }))
}

/// Validate, find-or-create, update only dirty raw state, then project the actual row.
pub async fn save_ticket_settings<T: AdminTicketSettingsSqlTransport>(
    transport: &mut T,
    profile: TicketLookupUserAgentProfileId,
) -> Result<AdminTicketLookupSettings, AdminTicketSettingsSqlError<T::Error>> {
    let row = load_ticket_control(transport).await?;
    // Sequelize skips a save when the exact raw model field is already unchanged
    if row.user_agent_profile == profile.as_str() {
        return Ok(project_ticket_settings(&row));
    }
    let bind = AdminTicketSettingsUpdateBind {
        profile,
        updated_at_millis: transport.sample_update_millis(),
    };
    transport
        .update_control(
            ADMIN_TICKET_SETTINGS_UPDATE_SQL,
            TICKET_LOOKUP_CONTROL_KEY,
            bind,
        )
        .await
        .map_err(AdminTicketSettingsSqlError::Update)?;
    let updated = TicketLookupControlRow {
        key: row.key,
        user_agent_profile: profile.as_str().into(),
    };
    Ok(project_ticket_settings(&updated))
}

#[cfg(test)]
#[path = "admin_ticket_settings_sql_tests.rs"]
mod tests;
