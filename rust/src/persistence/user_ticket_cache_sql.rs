//! Authenticated ticket cache persistence using only bound, subject-scoped queries.

use std::future::Future;

use crate::api::tickets::Ticket;

/// Preserve the composite primary-key read without ordering or a redundant limit.
pub const USER_TICKET_READ_SQL: &str = r#"SELECT "sourceUpdatedAt", "subject", "ticketData", "ticketId", "createdAt", "updatedAt" FROM "UserTickets" AS "UserTicket" WHERE "UserTicket"."subject" = $1 AND "UserTicket"."ticketId" = $2;"#;
/// Replace the stored ticket and source timestamp atomically.
pub const USER_TICKET_WRITE_SQL: &str = r#"INSERT INTO "UserTickets" ("sourceUpdatedAt","subject","ticketData","ticketId","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT ("subject","ticketId") DO UPDATE SET "sourceUpdatedAt"=EXCLUDED."sourceUpdatedAt","subject"=EXCLUDED."subject","ticketData"=EXCLUDED."ticketData","ticketId"=EXCLUDED."ticketId","updatedAt"=EXCLUDED."updatedAt" RETURNING "sourceUpdatedAt","subject","ticketData","ticketId","createdAt","updatedAt";"#;
/// Delete only the account's selected cache entry.
pub const USER_TICKET_DELETE_SQL: &str =
    r#"DELETE FROM "UserTickets" WHERE "subject" = $1 AND "ticketId" = $2"#;
/// The source omits its NOT IN predicate for an empty saved list.
pub const USER_TICKET_PRUNE_EMPTY_SQL: &str = r#"DELETE FROM "UserTickets" WHERE "subject" = $1"#;
/// A typed non-null text array is the prepared equivalent of the source NOT IN list.
pub const USER_TICKET_PRUNE_SQL: &str =
    r#"DELETE FROM "UserTickets" WHERE "subject" = $1 AND "ticketId" <> ALL($2::text[])"#;

/// The source model's selected identity, ticket and JS Date timestamp projection.
pub struct UserTicketSqlRow {
    pub subject: String,
    pub ticket_id: String,
    pub ticket_data: Ticket,
    pub source_updated_at_millis: i64,
}

/// Preserve the persisted source time independently of cache freshness.
#[derive(Clone, Debug, PartialEq)]
pub struct PersistedUserTicket {
    pub source_updated_at: f64,
    pub ticket: Ticket,
}

/// One existing cache entry and strict source freshness decision.
#[derive(Clone, Debug, PartialEq)]
pub struct UserTicketCacheEntry {
    pub fresh: bool,
    pub persisted: PersistedUserTicket,
}

/// Borrow the canonical JSONB value rather than reinterpreting it as SQL text.
#[derive(Debug, PartialEq)]
pub enum UserTicketBind<'a> {
    Text(&'a str),
    TextArray(&'a [String]),
    TimestampMillis(i64),
    TicketJson(&'a Ticket),
}

/// Provide typed driver bindings without exposing any unscoped account query.
pub trait UserTicketCacheSqlTransport: Send {
    type Error: Send;

    /// Sample source Date.now before read or one model clock for creation and update.
    fn now_millis(&mut self) -> i64;

    /// Decode sourceUpdatedAt with the installed JS Date millisecond precision.
    fn select<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<Option<UserTicketSqlRow>, Self::Error>> + Send + 'a;

    /// Execute a prepared mutation and discard the unused source return value.
    fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a;
}

/// Keep invalid source timestamps and impossible driver identity private to the lookup owner.
#[derive(Debug, PartialEq)]
pub enum UserTicketCacheSqlError<E> {
    Driver(E),
    InvalidSourceTimestamp,
    IncoherentRow,
}

/// Read an account-local cache entry with a clock sampled before the driver request.
pub async fn read_user_ticket<T: UserTicketCacheSqlTransport>(
    transport: &mut T,
    subject: &str,
    ticket_id: &str,
    maximum_age_seconds: f64,
) -> Result<Option<UserTicketCacheEntry>, UserTicketCacheSqlError<T::Error>> {
    let now = transport.now_millis();
    let binds = [
        UserTicketBind::Text(subject),
        UserTicketBind::Text(ticket_id),
    ];
    let row = transport
        .select(USER_TICKET_READ_SQL, &binds)
        .await
        .map_err(UserTicketCacheSqlError::Driver)?;
    // a missing row stays absent rather than becoming an empty ticket
    let Some(row) = row else {
        return Ok(None);
    };
    // a mismatched driver row must never cross the account boundary
    if row.subject != subject || row.ticket_id != ticket_id {
        return Err(UserTicketCacheSqlError::IncoherentRow);
    }
    let source_updated_at = row.source_updated_at_millis as f64 / 1_000.0;
    Ok(Some(UserTicketCacheEntry {
        fresh: source_updated_at + maximum_age_seconds > now as f64 / 1_000.0,
        persisted: PersistedUserTicket {
            source_updated_at,
            ticket: row.ticket_data,
        },
    }))
}

/// Preserve ECMAScript TimeClip for new Date(source_seconds * 1000).
fn source_date_millis(seconds: f64) -> Option<i64> {
    let millis = seconds * 1_000.0;
    (millis.is_finite() && millis.abs() <= 8_640_000_000_000_000.0).then(|| millis.trunc() as i64)
}

/// Persist exactly the source result with one model-managed timestamp.
pub async fn write_user_ticket<T: UserTicketCacheSqlTransport>(
    transport: &mut T,
    subject: &str,
    ticket_id: &str,
    result: &PersistedUserTicket,
) -> Result<(), UserTicketCacheSqlError<T::Error>> {
    let source = source_date_millis(result.source_updated_at)
        .ok_or(UserTicketCacheSqlError::InvalidSourceTimestamp)?;
    let now = transport.now_millis();
    let binds = [
        UserTicketBind::TimestampMillis(source),
        UserTicketBind::Text(subject),
        UserTicketBind::TicketJson(&result.ticket),
        UserTicketBind::Text(ticket_id),
        UserTicketBind::TimestampMillis(now),
        UserTicketBind::TimestampMillis(now),
    ];
    transport
        .execute(USER_TICKET_WRITE_SQL, &binds)
        .await
        .map_err(UserTicketCacheSqlError::Driver)
}

/// Delete exactly one account/ticket pair.
pub async fn delete_user_ticket<T: UserTicketCacheSqlTransport>(
    transport: &mut T,
    subject: &str,
    ticket_id: &str,
) -> Result<(), UserTicketCacheSqlError<T::Error>> {
    let binds = [
        UserTicketBind::Text(subject),
        UserTicketBind::Text(ticket_id),
    ];
    transport
        .execute(USER_TICKET_DELETE_SQL, &binds)
        .await
        .map_err(UserTicketCacheSqlError::Driver)
}

/// Remove unsaved tickets only within the supplied account.
pub async fn delete_unsaved_user_tickets<T: UserTicketCacheSqlTransport>(
    transport: &mut T,
    subject: &str,
    saved_ticket_ids: &[String],
) -> Result<(), UserTicketCacheSqlError<T::Error>> {
    // the source's empty array omits the membership predicate altogether
    if saved_ticket_ids.is_empty() {
        return transport
            .execute(
                USER_TICKET_PRUNE_EMPTY_SQL,
                &[UserTicketBind::Text(subject)],
            )
            .await
            .map_err(UserTicketCacheSqlError::Driver);
    }
    let binds = [
        UserTicketBind::Text(subject),
        UserTicketBind::TextArray(saved_ticket_ids),
    ];
    transport
        .execute(USER_TICKET_PRUNE_SQL, &binds)
        .await
        .map_err(UserTicketCacheSqlError::Driver)
}

#[cfg(test)]
#[path = "user_ticket_cache_sql_tests.rs"]
mod tests;
