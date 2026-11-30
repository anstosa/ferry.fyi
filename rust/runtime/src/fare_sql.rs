//! Execute the audited public-fare statements through the PostgreSQL pool.

use super::{
    fare_cache_json,
    postgres::{Pool, ReadinessDatabase},
};
use bytes::{BufMut, BytesMut};
use ferry_application::{
    api::{
        fares::{FareQuoteCandidate, FareQuotePolicyDecision},
        public_fare_route_wire::{encode_persisted_fare_catalog, encode_persisted_fare_quote},
    },
    contract::FareQuote,
    http::http_date::{HeaderDate, parse_header_date},
    jobs::wsf_fare_policy::{
        DEFAULT_WSF_FARE_COLLECTION_POLICY, validate_wsf_fare_collection_policy,
    },
    persistence::public_fare_sql::{
        PUBLIC_FARE_CATALOG_REFRESH_SQL, PublicFareCatalogRow, PublicFareQuoteCandidateProjector,
        PublicFareQuoteRow, PublicFareSqlBind, PublicFareSqlStatement, PublicFareSqlTimestamp,
        PublicFareSqlTransport,
    },
    ssr::snapshot_scalars::ecmascript_iso,
};
use serde_json::Value;
use std::{
    error::Error,
    future::Future,
    pin::Pin,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{Instant, timeout_at};
use tokio_postgres::{
    Row,
    types::{FromSql, IsNull, ToSql, Type, to_sql_checked},
};

const QUERY_LIMIT: Duration = Duration::from_secs(4);
const PG_EPOCH_MS: i64 = 946_684_800_000;
const DAY_MS: i64 = 86_400_000;
const MAX_JSONB: usize = 2 * 1024 * 1024;
type DbFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, DatabaseError>> + Send + 'a>>;
type BindError = Box<dyn Error + Sync + Send>;

#[derive(Clone)]
pub(super) struct Database(Arc<Pool>);

#[derive(Clone, Copy, Debug)]
pub(super) enum DatabaseError {
    Projection,
    Unavailable,
}

impl Database {
    /// create one bounded pool shared by all fare work
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self(Arc::new(database.pool(4)))
    }

    /// retire pooled connections after farewell to all admitted tasks
    pub(super) async fn close(&self) {
        self.0.close().await;
    }

    /// execute only the supplied typed statement under one checkout/query deadline
    async fn rows(
        &self,
        statement: &PublicFareSqlStatement<'_>,
    ) -> Result<Vec<Row>, DatabaseError> {
        let owned = statement
            .binds
            .iter()
            .enumerate()
            .map(|(index, value)| {
                // PostgreSQL infers LIMIT parameters as int8 regardless of the model field type
                match (statement.sql, index, value) {
                    (PUBLIC_FARE_CATALOG_REFRESH_SQL, 2, PublicFareSqlBind::Integer(limit)) => {
                        Ok(Parameter::BigInt(i64::from(*limit)))
                    }
                    _ => bind(value),
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let args: Vec<&(dyn ToSql + Sync)> = owned.iter().map(Parameter::as_sql).collect();
        let deadline = Instant::now() + QUERY_LIMIT;
        let lease = timeout_at(deadline, self.0.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(DatabaseError::Unavailable)?;
        let rows = lease
            .bounded(deadline, lease.client().query(statement.sql, &args))
            .await
            .map_err(|_| DatabaseError::Unavailable)?;
        self.0.release(lease);
        Ok(rows)
    }
}

impl PublicFareSqlTransport for Database {
    type Error = DatabaseError;
    type CatalogFindFuture<'a> = DbFuture<'a, Option<PublicFareCatalogRow>>;
    type CatalogRefreshFuture<'a> = DbFuture<'a, Vec<PublicFareCatalogRow>>;
    type QuoteFindFuture<'a> = DbFuture<'a, Vec<PublicFareQuoteRow>>;
    type ExecuteFuture<'a> = DbFuture<'a, ()>;

    /// sample the timestamp only after the typed upsert admits a value
    fn timestamp_now(&mut self) -> PublicFareSqlTimestamp {
        PublicFareSqlTimestamp {
            unix_micros: unix_micros(),
        }
    }

    /// decode a single indexed catalog row
    fn find_catalog<'a>(
        &'a mut self,
        statement: &'a PublicFareSqlStatement<'a>,
    ) -> Self::CatalogFindFuture<'a> {
        Box::pin(async move {
            self.rows(statement)
                .await?
                .first()
                .map(catalog_row)
                .transpose()
        })
    }

    /// decode quote candidates in exact database order
    fn find_quotes<'a>(
        &'a mut self,
        statement: &'a PublicFareSqlStatement<'a>,
    ) -> Self::QuoteFindFuture<'a> {
        Box::pin(async move { self.rows(statement).await?.iter().map(quote_row).collect() })
    }

    /// preserve the database-owned ordering of scheduled catalog warm candidates
    fn find_catalog_refresh_candidates<'a>(
        &'a mut self,
        statement: &'a PublicFareSqlStatement<'a>,
    ) -> Self::CatalogRefreshFuture<'a> {
        Box::pin(async move {
            self.rows(statement)
                .await?
                .iter()
                .map(catalog_row)
                .collect()
        })
    }

    /// require exactly one row from the installed returning upsert
    fn execute_upsert<'a>(
        &'a mut self,
        statement: &'a PublicFareSqlStatement<'a>,
    ) -> Self::ExecuteFuture<'a> {
        Box::pin(async move {
            match self.rows(statement).await?.len() {
                1 => Ok(()),
                _ => Err(DatabaseError::Projection),
            }
        })
    }
}

/// join current audited direction policy to each historical quote
pub(super) struct PolicyProjector(pub(super) i64);

impl PublicFareQuoteCandidateProjector for PolicyProjector {
    /// evaluate the installed policy using the stored generation and current clock
    fn project_quote(&mut self, quote: FareQuote) -> FareQuoteCandidate {
        let decision = quote
            .freshness
            .source_cache_flush_date
            .as_deref()
            .and_then(|generation| {
                validate_wsf_fare_collection_policy(
                    DEFAULT_WSF_FARE_COLLECTION_POLICY,
                    &quote.request.departing_terminal_id,
                    &quote.request.arriving_terminal_id,
                    generation,
                    self.0,
                )
                .ok()
            });
        let policy = match decision {
            Some(decision) => FareQuotePolicyDecision::Eligible {
                fare_collected: decision.fare_collected,
                policy_version: decision.policy_version,
                round_trip: decision.round_trip,
            },
            None => FareQuotePolicyDecision::Rejected,
        };
        FareQuoteCandidate {
            quote: Box::new(quote),
            policy,
        }
    }
}

/// project exactly the columns selected in the typed catalog statement
fn catalog_row(row: &Row) -> Result<PublicFareCatalogRow, DatabaseError> {
    let result: StoredJson = get(row, 4)?;
    Ok(PublicFareCatalogRow {
        id: get(row, 0)?,
        arriving_terminal_id: get(row, 1)?,
        departing_terminal_id: get(row, 2)?,
        fetched_at: get(row, 3)?,
        result: fare_cache_json::catalog(&result.0).ok_or(DatabaseError::Projection)?,
        trip_date: get::<PgDate>(row, 5)?.text()?,
        created_at: stamp(get(row, 6)?)?,
        updated_at: stamp(get(row, 7)?)?,
    })
}

/// project exactly the columns selected in the typed quote statement
fn quote_row(row: &Row) -> Result<PublicFareQuoteRow, DatabaseError> {
    let quote: StoredJson = get(row, 6)?;
    Ok(PublicFareQuoteRow {
        id: get(row, 0)?,
        arriving_terminal_id: get(row, 1)?,
        canonical_selections: get(row, 2)?,
        departing_terminal_id: get(row, 3)?,
        fetched_at: get(row, 4)?,
        policy_version: get(row, 5)?,
        quote: fare_cache_json::quote(&quote.0).ok_or(DatabaseError::Projection)?,
        round_trip: get(row, 7)?,
        source_cache_flush_date: get(row, 8)?,
        trip_date: get::<PgDate>(row, 9)?.text()?,
        valid_from: get::<PgDate>(row, 10)?.text()?,
        valid_through: get::<PgDate>(row, 11)?.text()?,
        created_at: stamp(get(row, 12)?)?,
        updated_at: stamp(get(row, 13)?)?,
    })
}

/// discard driver details and scope all bad storage values to projection failure
fn get<'a, T: FromSql<'a>>(row: &'a Row, index: usize) -> Result<T, DatabaseError> {
    row.try_get(index).map_err(|_| DatabaseError::Projection)
}

/// sample wall time without leaking connection details
pub(super) fn unix_micros() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_micros()).ok())
        .unwrap_or(0)
}

/// project PostgreSQL's managed timestamp with its exact microsecond precision
fn stamp(time: SystemTime) -> Result<PublicFareSqlTimestamp, DatabaseError> {
    let unix_micros = time
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_micros()).ok())
        .ok_or(DatabaseError::Projection)?;
    Ok(PublicFareSqlTimestamp { unix_micros })
}

enum Parameter<'a> {
    Text(&'a str),
    Date(PgDate),
    Integer(i32),
    BigInt(i64),
    Boolean(bool),
    Json(EncodedJson),
    Timestamp(SystemTime),
}

impl Parameter<'_> {
    /// lend only driver-compatible PostgreSQL scalar types
    fn as_sql(&self) -> &(dyn ToSql + Sync) {
        match self {
            Self::Text(value) => value,
            Self::Date(value) => value,
            Self::Integer(value) => value,
            Self::BigInt(value) => value,
            Self::Boolean(value) => value,
            Self::Json(value) => value,
            Self::Timestamp(value) => value,
        }
    }
}

/// bind each typed statement value without altering the audited SQL
fn bind<'a>(bind: &'a PublicFareSqlBind<'_>) -> Result<Parameter<'a>, DatabaseError> {
    Ok(match bind {
        PublicFareSqlBind::Text(value) => Parameter::Text(value),
        PublicFareSqlBind::Date(value) => Parameter::Date(PgDate::parse(value)?),
        PublicFareSqlBind::Integer(value) => Parameter::Integer(*value),
        PublicFareSqlBind::Boolean(value) => Parameter::Boolean(*value),
        PublicFareSqlBind::CatalogJson(value) => Parameter::Json(EncodedJson(
            encode_persisted_fare_catalog(value).map_err(|_| DatabaseError::Projection)?,
        )),
        PublicFareSqlBind::QuoteJson(value) => Parameter::Json(EncodedJson(
            encode_persisted_fare_quote(value).map_err(|_| DatabaseError::Projection)?,
        )),
        PublicFareSqlBind::Timestamp(value) => Parameter::Timestamp(
            UNIX_EPOCH
                .checked_add(Duration::from_micros(
                    u64::try_from(value.unix_micros).map_err(|_| DatabaseError::Projection)?,
                ))
                .ok_or(DatabaseError::Projection)?,
        ),
    })
}

#[derive(Debug)]
pub(super) struct PgDate(i32);

impl PgDate {
    /// convert exact date-only text to PostgreSQL's binary days-since-2000 value
    pub(super) fn parse(date: &str) -> Result<Self, DatabaseError> {
        let HeaderDate::UtcMillis(millis) =
            parse_header_date(Some(&format!("{date}T00:00:00.000Z")))
        else {
            return Err(DatabaseError::Projection);
        };
        let days = i32::try_from((millis - PG_EPOCH_MS).div_euclid(DAY_MS))
            .map_err(|_| DatabaseError::Projection)?;
        let value = Self(days);
        // refuse impossible calendar dates rather than canonicalizing the lookup key
        if value.text()? != date {
            return Err(DatabaseError::Projection);
        }
        Ok(value)
    }

    /// restore the exact date-only result rather than a session-local timestamp
    pub(super) fn text(&self) -> Result<String, DatabaseError> {
        ecmascript_iso(PG_EPOCH_MS + i64::from(self.0) * DAY_MS)
            .and_then(|iso| iso.get(..10).map(str::to_owned))
            .ok_or(DatabaseError::Projection)
    }
}

impl ToSql for PgDate {
    /// write the PostgreSQL binary date scalar
    fn to_sql(&self, _kind: &Type, out: &mut BytesMut) -> Result<IsNull, BindError> {
        out.put_i32(self.0);
        Ok(IsNull::No)
    }

    /// admit only the date type
    fn accepts(kind: &Type) -> bool {
        *kind == Type::DATE
    }
    to_sql_checked!();
}

impl<'a> FromSql<'a> for PgDate {
    /// accept exactly the four-byte binary date scalar
    fn from_sql(_kind: &Type, raw: &'a [u8]) -> Result<Self, BindError> {
        Ok(Self(i32::from_be_bytes(raw.try_into()?)))
    }

    /// admit only the date type
    fn accepts(kind: &Type) -> bool {
        *kind == Type::DATE
    }
}

#[derive(Debug)]
struct EncodedJson(Vec<u8>);

impl ToSql for EncodedJson {
    /// write only the canonical JSONB version byte followed by typed JSON
    fn to_sql(&self, _kind: &Type, out: &mut BytesMut) -> Result<IsNull, BindError> {
        if self.0.len() > MAX_JSONB {
            return Err("fare storage payload exceeds bound".into());
        }
        out.put_u8(1);
        out.extend_from_slice(&self.0);
        Ok(IsNull::No)
    }

    /// admit only the JSONB persistence type
    fn accepts(kind: &Type) -> bool {
        *kind == Type::JSONB
    }
    to_sql_checked!();
}

struct StoredJson(Value);

impl<'a> FromSql<'a> for StoredJson {
    /// decode the bounded exact PostgreSQL JSONB representation
    fn from_sql(_kind: &Type, raw: &'a [u8]) -> Result<Self, BindError> {
        let Some(json) = raw
            .strip_prefix(&[1])
            .filter(|json| json.len() <= MAX_JSONB)
        else {
            return Err("invalid fare storage value".into());
        };
        Ok(Self(serde_json::from_slice(json)?))
    }

    /// admit only the JSONB persistence type
    fn accepts(kind: &Type) -> bool {
        *kind == Type::JSONB
    }
}
