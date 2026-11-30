//! Typed PostgreSQL persistence for active WSF bulletin lifecycle updates.

use std::{fmt::Write, future::Future};

/// Safely bind the installed primary-key lookup instead of embedding its literal.
pub const WSF_BULLETIN_FIND_SQL: &str = r#"SELECT "bodyHTML", "bodyText", "date", "firstSeenAt", "id", "ignoreAll", "inactiveAt", "lastSeenAt", "level", "rawTitle", "terminalId", "title", "url", "createdAt", "updatedAt" FROM "Bulletins" AS "Bulletin" WHERE "Bulletin"."id" = $1;"#;

/// Match the installed model create projection, timestamp fields, and returning list.
pub const WSF_BULLETIN_CREATE_SQL: &str = r#"INSERT INTO "Bulletins" ("bodyHTML","bodyText","date","firstSeenAt","id","ignoreAll","inactiveAt","lastSeenAt","level","rawTitle","terminalId","title","url","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15) RETURNING "bodyHTML","bodyText","date","firstSeenAt","id","ignoreAll","inactiveAt","lastSeenAt","level","rawTitle","terminalId","title","url","createdAt","updatedAt";"#;

/// Match the unique-insert race fallback while binding its primary-key predicate.
pub const WSF_BULLETIN_RACE_UPDATE_SQL: &str = r#"UPDATE "Bulletins" SET "bodyHTML"=$1,"bodyText"=$2,"date"=$3,"ignoreAll"=$4,"inactiveAt"=$5,"lastSeenAt"=$6,"level"=$7,"rawTitle"=$8,"terminalId"=$9,"title"=$10,"url"=$11,"updatedAt"=$12 WHERE "id" = $13"#;

/// Preserve the canonical TypeScript-derived bulletin level at the SQL boundary.
pub use crate::contract::Level as WsfBulletinPersistenceLevel;

/// Name each PostgreSQL `INTEGER` field accepted from a JavaScript number.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfBulletinIntegerField {
    Date,
    SeenAt,
    InactiveAt,
}

/// Reject nonfinite, fractional, and out-of-range model numbers before SQL custody.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WsfBulletinIntegerError {
    pub field: WsfBulletinIntegerField,
    pub value: f64,
}

/// Accept normalized Bulletin model fields before integer-domain validation.
#[derive(Clone, Copy)]
pub struct WsfBulletinModelInput<'a> {
    pub body_html: &'a str,
    pub body_text: &'a str,
    pub date: f64,
    pub id: &'a str,
    pub ignore_all: bool,
    pub level: WsfBulletinPersistenceLevel,
    pub raw_title: &'a str,
    pub seen_at: f64,
    pub terminal_id: &'a str,
    pub title: &'a str,
    pub url: Option<&'a str>,
}

/// Carry only values proven representable by the installed PostgreSQL schema.
#[derive(Clone, Copy)]
pub struct WsfBulletinAcceptedModel<'a> {
    pub body_html: &'a str,
    pub body_text: &'a str,
    pub date: i32,
    pub id: &'a str,
    pub ignore_all: bool,
    pub level: WsfBulletinPersistenceLevel,
    pub raw_title: &'a str,
    pub seen_at: i32,
    pub terminal_id: &'a str,
    pub title: &'a str,
    pub url: Option<&'a str>,
}

/// Validate date and observation time without JavaScript truncation.
pub fn prepare_wsf_bulletin_model(
    input: WsfBulletinModelInput<'_>,
) -> Result<WsfBulletinAcceptedModel<'_>, WsfBulletinIntegerError> {
    Ok(WsfBulletinAcceptedModel {
        body_html: input.body_html,
        body_text: input.body_text,
        date: exact_integer(WsfBulletinIntegerField::Date, input.date)?,
        id: input.id,
        ignore_all: input.ignore_all,
        level: input.level,
        raw_title: input.raw_title,
        seen_at: exact_integer(WsfBulletinIntegerField::SeenAt, input.seen_at)?,
        terminal_id: input.terminal_id,
        title: input.title,
        url: input.url,
    })
}

/// Carry one database timestamp without selecting a PostgreSQL driver representation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfBulletinTimestamp {
    pub unix_micros: i64,
}

/// Preserve every column selected by the installed `findByPk` model query.
pub struct WsfBulletinRow {
    pub body_html: String,
    pub body_text: String,
    pub date: i32,
    pub first_seen_at: i32,
    pub id: String,
    pub ignore_all: bool,
    pub inactive_at: Option<i32>,
    pub last_seen_at: i32,
    pub level: String,
    pub raw_title: String,
    pub terminal_id: String,
    pub title: String,
    pub url: Option<String>,
    pub created_at: WsfBulletinTimestamp,
    pub updated_at: WsfBulletinTimestamp,
}

/// Preserve typed positional values without exposing bulletin text through debug output.
pub enum WsfBulletinSqlBind<'a> {
    Text(&'a str),
    Integer(i32),
    NullableInteger(Option<i32>),
    NullableText(Option<&'a str>),
    Boolean(bool),
    Timestamp(WsfBulletinTimestamp),
}

/// Own closed SQL assembled only from installed model column identifiers.
pub struct WsfBulletinStatement<'a> {
    pub sql: String,
    pub binds: Vec<WsfBulletinSqlBind<'a>>,
}

/// Distinguish the one recoverable create race from every other driver failure.
#[derive(Debug, PartialEq)]
pub enum WsfBulletinInsertError<E> {
    UniqueConstraint(E),
    Other(E),
}

/// Name the exact persistence boundary that rejected.
#[derive(Debug, PartialEq)]
pub enum WsfBulletinSqlError<E> {
    Find(E),
    ExistingUpdate(E),
    Create(E),
    RaceUpdate(E),
}

/// Report which source branch completed without claiming affected-row cardinality.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfBulletinPersistOutcome {
    ExistingUnchanged,
    ExistingUpdated,
    Created,
    RaceUpdated,
}

/// Execute bulletin SQL through an injected driver with typed unique-error classification.
pub trait WsfBulletinSqlTransport {
    type Error;
    type FindFuture<'a>: Future<Output = Result<Option<WsfBulletinRow>, Self::Error>> + 'a
    where
        Self: 'a;
    type InsertFuture<'a>: Future<Output = Result<(), WsfBulletinInsertError<Self::Error>>> + 'a
    where
        Self: 'a;
    type UpdateFuture<'a>: Future<Output = Result<(), Self::Error>> + 'a
    where
        Self: 'a;

    /// Sample one Sequelize-managed wall-clock timestamp.
    fn timestamp_now(&mut self) -> WsfBulletinTimestamp;

    /// Execute the bound primary-key model lookup.
    fn find_bulletin<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::FindFuture<'a>;

    /// Execute the model create and classify only a real unique constraint separately.
    fn insert_bulletin<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::InsertFuture<'a>;

    /// Execute an existing-instance or static bulk model update.
    fn update_bulletins<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::UpdateFuture<'a>;
}

/// Persist one active bulletin with exact existing, create, and duplicate-race branches.
pub async fn persist_active_wsf_bulletin<T>(
    transport: &mut T,
    bulletin: &WsfBulletinAcceptedModel<'_>,
) -> Result<WsfBulletinPersistOutcome, WsfBulletinSqlError<T::Error>>
where
    T: WsfBulletinSqlTransport,
{
    let existing = find_active_wsf_bulletin(transport, bulletin.id).await?;
    persist_active_wsf_bulletin_after_find(transport, existing, bulletin).await
}

/// Complete only the source primary-key lookup before reading mutable model fields.
pub async fn find_active_wsf_bulletin<T>(
    transport: &mut T,
    bulletin_id: &str,
) -> Result<Option<WsfBulletinRow>, WsfBulletinSqlError<T::Error>>
where
    T: WsfBulletinSqlTransport,
{
    let find = WsfBulletinStatement {
        sql: WSF_BULLETIN_FIND_SQL.to_owned(),
        binds: vec![WsfBulletinSqlBind::Text(bulletin_id)],
    };
    transport
        .find_bulletin(&find)
        .await
        .map_err(WsfBulletinSqlError::Find)
}

/// Persist fields projected after `findByPk` through the unchanged source branches.
pub async fn persist_active_wsf_bulletin_after_find<T>(
    transport: &mut T,
    existing: Option<WsfBulletinRow>,
    bulletin: &WsfBulletinAcceptedModel<'_>,
) -> Result<WsfBulletinPersistOutcome, WsfBulletinSqlError<T::Error>>
where
    T: WsfBulletinSqlTransport,
{
    // instance update writes only changed fields and samples no timestamp for a no-op
    if let Some(existing) = existing {
        let Some(update) = existing_update_statement(transport, &existing, bulletin) else {
            return Ok(WsfBulletinPersistOutcome::ExistingUnchanged);
        };
        transport
            .update_bulletins(&update)
            .await
            .map_err(WsfBulletinSqlError::ExistingUpdate)?;
        return Ok(WsfBulletinPersistOutcome::ExistingUpdated);
    }

    let create_timestamp = transport.timestamp_now();
    let create = create_statement(bulletin, create_timestamp);
    match transport.insert_bulletin(&create).await {
        Ok(()) => Ok(WsfBulletinPersistOutcome::Created),
        Err(WsfBulletinInsertError::Other(error)) => Err(WsfBulletinSqlError::Create(error)),
        Err(WsfBulletinInsertError::UniqueConstraint(_)) => {
            let race_timestamp = transport.timestamp_now();
            let update = race_update_statement(bulletin, race_timestamp);
            transport
                .update_bulletins(&update)
                .await
                .map_err(WsfBulletinSqlError::RaceUpdate)?;
            Ok(WsfBulletinPersistOutcome::RaceUpdated)
        }
    }
}

/// Mark missing active bulletins inactive with a guarded optional `NOT IN` predicate.
pub async fn mark_inactive_wsf_bulletins_for_terminal<T>(
    transport: &mut T,
    terminal_id: &str,
    active_ids: &[String],
    inactive_at: f64,
) -> Result<(), WsfBulletinMarkInactiveError<T::Error>>
where
    T: WsfBulletinSqlTransport,
{
    let inactive_at = exact_integer(WsfBulletinIntegerField::InactiveAt, inactive_at)
        .map_err(WsfBulletinMarkInactiveError::Integer)?;
    let timestamp = transport.timestamp_now();
    let statement = mark_inactive_statement(terminal_id, active_ids, inactive_at, timestamp);
    transport
        .update_bulletins(&statement)
        .await
        .map_err(WsfBulletinMarkInactiveError::Update)
}

/// Keep invalid inactive timestamps separate from driver rejection.
#[derive(Debug, PartialEq)]
pub enum WsfBulletinMarkInactiveError<E> {
    Integer(WsfBulletinIntegerError),
    Update(E),
}

/// Reproduce an existing instance's changed-field set in source object order.
fn existing_update_statement<'a, T>(
    transport: &mut T,
    existing: &'a WsfBulletinRow,
    bulletin: &'a WsfBulletinAcceptedModel<'a>,
) -> Option<WsfBulletinStatement<'a>>
where
    T: WsfBulletinSqlTransport,
{
    let mut assignments = Vec::new();
    // compare every assigned model field in the source data object's insertion order
    if existing.body_html != bulletin.body_html {
        assignments.push(("bodyHTML", WsfBulletinSqlBind::Text(bulletin.body_html)));
    }
    if existing.body_text != bulletin.body_text {
        assignments.push(("bodyText", WsfBulletinSqlBind::Text(bulletin.body_text)));
    }
    if existing.date != bulletin.date {
        assignments.push(("date", WsfBulletinSqlBind::Integer(bulletin.date)));
    }
    if existing.ignore_all != bulletin.ignore_all {
        assignments.push((
            "ignoreAll",
            WsfBulletinSqlBind::Boolean(bulletin.ignore_all),
        ));
    }
    if existing.inactive_at.is_some() {
        assignments.push(("inactiveAt", WsfBulletinSqlBind::NullableInteger(None)));
    }
    if existing.last_seen_at != bulletin.seen_at {
        assignments.push(("lastSeenAt", WsfBulletinSqlBind::Integer(bulletin.seen_at)));
    }
    if existing.level != bulletin.level.as_str() {
        assignments.push(("level", WsfBulletinSqlBind::Text(bulletin.level.as_str())));
    }
    if existing.raw_title != bulletin.raw_title {
        assignments.push(("rawTitle", WsfBulletinSqlBind::Text(bulletin.raw_title)));
    }
    if existing.terminal_id != bulletin.terminal_id {
        assignments.push(("terminalId", WsfBulletinSqlBind::Text(bulletin.terminal_id)));
    }
    if existing.title != bulletin.title {
        assignments.push(("title", WsfBulletinSqlBind::Text(bulletin.title)));
    }
    if existing.url.as_deref() != bulletin.url {
        assignments.push(("url", WsfBulletinSqlBind::NullableText(bulletin.url)));
    }
    // Sequelize returns the unchanged instance without sampling updatedAt
    if assignments.is_empty() {
        return None;
    }
    assignments.push((
        "updatedAt",
        WsfBulletinSqlBind::Timestamp(transport.timestamp_now()),
    ));
    let mut statement = assignment_statement(assignments);
    let id_position = statement.binds.len() + 1;
    write!(statement.sql, " WHERE \"id\" = ${id_position}").expect("writing to String cannot fail");
    statement
        .binds
        .push(WsfBulletinSqlBind::Text(existing.id.as_str()));
    Some(statement)
}

/// Build the exact fifteen-field model create with one shared managed timestamp.
fn create_statement<'a>(
    bulletin: &'a WsfBulletinAcceptedModel<'a>,
    timestamp: WsfBulletinTimestamp,
) -> WsfBulletinStatement<'a> {
    WsfBulletinStatement {
        sql: WSF_BULLETIN_CREATE_SQL.to_owned(),
        binds: vec![
            WsfBulletinSqlBind::Text(bulletin.body_html),
            WsfBulletinSqlBind::Text(bulletin.body_text),
            WsfBulletinSqlBind::Integer(bulletin.date),
            WsfBulletinSqlBind::Integer(bulletin.seen_at),
            WsfBulletinSqlBind::Text(bulletin.id),
            WsfBulletinSqlBind::Boolean(bulletin.ignore_all),
            WsfBulletinSqlBind::NullableInteger(None),
            WsfBulletinSqlBind::Integer(bulletin.seen_at),
            WsfBulletinSqlBind::Text(bulletin.level.as_str()),
            WsfBulletinSqlBind::Text(bulletin.raw_title),
            WsfBulletinSqlBind::Text(bulletin.terminal_id),
            WsfBulletinSqlBind::Text(bulletin.title),
            WsfBulletinSqlBind::NullableText(bulletin.url),
            WsfBulletinSqlBind::Timestamp(timestamp),
            WsfBulletinSqlBind::Timestamp(timestamp),
        ],
    }
}

/// Build the static all-data race update without mutating firstSeenAt.
fn race_update_statement<'a>(
    bulletin: &'a WsfBulletinAcceptedModel<'a>,
    timestamp: WsfBulletinTimestamp,
) -> WsfBulletinStatement<'a> {
    WsfBulletinStatement {
        sql: WSF_BULLETIN_RACE_UPDATE_SQL.to_owned(),
        binds: vec![
            WsfBulletinSqlBind::Text(bulletin.body_html),
            WsfBulletinSqlBind::Text(bulletin.body_text),
            WsfBulletinSqlBind::Integer(bulletin.date),
            WsfBulletinSqlBind::Boolean(bulletin.ignore_all),
            WsfBulletinSqlBind::NullableInteger(None),
            WsfBulletinSqlBind::Integer(bulletin.seen_at),
            WsfBulletinSqlBind::Text(bulletin.level.as_str()),
            WsfBulletinSqlBind::Text(bulletin.raw_title),
            WsfBulletinSqlBind::Text(bulletin.terminal_id),
            WsfBulletinSqlBind::Text(bulletin.title),
            WsfBulletinSqlBind::NullableText(bulletin.url),
            WsfBulletinSqlBind::Timestamp(timestamp),
            WsfBulletinSqlBind::Text(bulletin.id),
        ],
    }
}

/// Build active-row deactivation with `NOT IN` only for a nonempty source list.
fn mark_inactive_statement<'a>(
    terminal_id: &'a str,
    active_ids: &'a [String],
    inactive_at: i32,
    timestamp: WsfBulletinTimestamp,
) -> WsfBulletinStatement<'a> {
    let mut sql =
        String::from("UPDATE \"Bulletins\" SET \"inactiveAt\"=$1,\"updatedAt\"=$2 WHERE ");
    let mut binds = vec![
        WsfBulletinSqlBind::Integer(inactive_at),
        WsfBulletinSqlBind::Timestamp(timestamp),
    ];
    // the source omits the complete NOT IN predicate for an empty active list
    if !active_ids.is_empty() {
        sql.push_str("\"id\" NOT IN (");
        // preserve source ID order and duplicate membership values
        for (index, id) in active_ids.iter().enumerate() {
            if index > 0 {
                sql.push(',');
            }
            let position = binds.len() + 1;
            write!(sql, "${position}").expect("writing to String cannot fail");
            binds.push(WsfBulletinSqlBind::Text(id));
        }
        sql.push_str(") AND ");
    }
    let terminal_position = binds.len() + 1;
    write!(
        sql,
        "\"inactiveAt\" IS NULL AND \"terminalId\" = ${terminal_position}"
    )
    .expect("writing to String cannot fail");
    binds.push(WsfBulletinSqlBind::Text(terminal_id));
    WsfBulletinStatement { sql, binds }
}

/// Assemble a closed changed-field update with one-based positional placeholders.
fn assignment_statement<'a>(
    assignments: Vec<(&'static str, WsfBulletinSqlBind<'a>)>,
) -> WsfBulletinStatement<'a> {
    let mut sql = String::from("UPDATE \"Bulletins\" SET ");
    let mut binds = Vec::with_capacity(assignments.len() + 1);
    // preserve changed fields in the source model object's insertion order
    for (index, (column, bind)) in assignments.into_iter().enumerate() {
        if index > 0 {
            sql.push(',');
        }
        let position = binds.len() + 1;
        write!(sql, "\"{column}\"=${position}").expect("writing to String cannot fail");
        binds.push(bind);
    }
    WsfBulletinStatement { sql, binds }
}

/// Convert a JavaScript number to an exact PostgreSQL `INTEGER` value.
fn exact_integer(
    field: WsfBulletinIntegerField,
    value: f64,
) -> Result<i32, WsfBulletinIntegerError> {
    // PostgreSQL INTEGER accepts only finite integral values in its signed domain
    if !value.is_finite()
        || value.fract() != 0.0
        || value < f64::from(i32::MIN)
        || value > f64::from(i32::MAX)
    {
        return Err(WsfBulletinIntegerError { field, value });
    }
    Ok(value as i32)
}

#[cfg(test)]
#[path = "wsf_bulletin_sql_tests.rs"]
mod tests;
