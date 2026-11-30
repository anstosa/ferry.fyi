//! Typed PostgreSQL ownership for persisted public fare catalogs and quotes.

use std::{borrow::Cow, fmt::Write, future::Future};

use crate::{
    api::fares::{FareCatalogResult, FareQuoteCandidate, canonical_fare_selections},
    contract::{FareQuote, FareQuoteRequest, FareTripRequest},
    js_number_text,
};

/// Exact installed Sequelize quote lookup statement.
pub const PUBLIC_FARE_QUOTE_FIND_SQL: &str = r#"SELECT "id", "arrivingTerminalId", "canonicalSelections", "departingTerminalId", "fetchedAt", "policyVersion", "quote", "roundTrip", "sourceCacheFlushDate", "tripDate", "validFrom", "validThrough", "createdAt", "updatedAt" FROM "PersistedFareQuotes" AS "PersistedFareQuote" WHERE "PersistedFareQuote"."arrivingTerminalId" = $1 AND "PersistedFareQuote"."canonicalSelections" = $2 AND "PersistedFareQuote"."departingTerminalId" = $3 AND "PersistedFareQuote"."tripDate" = $4 ORDER BY "PersistedFareQuote"."fetchedAt" DESC;"#;

/// Exact installed Sequelize guarded quote upsert statement.
pub const PUBLIC_FARE_QUOTE_UPSERT_SQL: &str = r#"INSERT INTO "PersistedFareQuotes" ("arrivingTerminalId","canonicalSelections","departingTerminalId","fetchedAt","policyVersion","quote","roundTrip","sourceCacheFlushDate","tripDate","validFrom","validThrough","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) ON CONFLICT ("departingTerminalId","arrivingTerminalId","tripDate","roundTrip","canonicalSelections","sourceCacheFlushDate") DO UPDATE SET "arrivingTerminalId"=EXCLUDED."arrivingTerminalId","canonicalSelections"=EXCLUDED."canonicalSelections","departingTerminalId"=EXCLUDED."departingTerminalId","fetchedAt"=EXCLUDED."fetchedAt","policyVersion"=EXCLUDED."policyVersion","quote"=EXCLUDED."quote","roundTrip"=EXCLUDED."roundTrip","sourceCacheFlushDate"=EXCLUDED."sourceCacheFlushDate","tripDate"=EXCLUDED."tripDate","validFrom"=EXCLUDED."validFrom","validThrough"=EXCLUDED."validThrough","updatedAt"=EXCLUDED."updatedAt" RETURNING "id","arrivingTerminalId","canonicalSelections","departingTerminalId","fetchedAt","policyVersion","quote","roundTrip","sourceCacheFlushDate","tripDate","validFrom","validThrough","createdAt","updatedAt";"#;

/// Exact installed Sequelize catalog lookup statement.
pub const PUBLIC_FARE_CATALOG_FIND_SQL: &str = r#"SELECT "id", "arrivingTerminalId", "departingTerminalId", "fetchedAt", "result", "tripDate", "createdAt", "updatedAt" FROM "PersistedFareCatalogs" AS "PersistedFareCatalog" WHERE "PersistedFareCatalog"."arrivingTerminalId" = $1 AND "PersistedFareCatalog"."departingTerminalId" = $2 AND "PersistedFareCatalog"."tripDate" = $3 LIMIT 1;"#;

/// Exact installed Sequelize catalog refresh-candidate statement.
pub const PUBLIC_FARE_CATALOG_REFRESH_SQL: &str = r#"SELECT "id", "arrivingTerminalId", "departingTerminalId", "fetchedAt", "result", "tripDate", "createdAt", "updatedAt" FROM "PersistedFareCatalogs" AS "PersistedFareCatalog" WHERE "PersistedFareCatalog"."fetchedAt" <= $1 AND "PersistedFareCatalog"."tripDate" >= $2 ORDER BY "PersistedFareCatalog"."fetchedAt" ASC LIMIT $3;"#;

/// Exact installed Sequelize catalog upsert statement.
pub const PUBLIC_FARE_CATALOG_UPSERT_SQL: &str = r#"INSERT INTO "PersistedFareCatalogs" ("arrivingTerminalId","departingTerminalId","fetchedAt","result","tripDate","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT ("departingTerminalId","arrivingTerminalId","tripDate") DO UPDATE SET "arrivingTerminalId"=EXCLUDED."arrivingTerminalId","departingTerminalId"=EXCLUDED."departingTerminalId","fetchedAt"=EXCLUDED."fetchedAt","result"=EXCLUDED."result","tripDate"=EXCLUDED."tripDate","updatedAt"=EXCLUDED."updatedAt" RETURNING "id","arrivingTerminalId","departingTerminalId","fetchedAt","result","tripDate","createdAt","updatedAt";"#;

/// One driver-neutral managed PostgreSQL timestamp.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicFareSqlTimestamp {
    pub unix_micros: i64,
}

/// Typed positional values, including typed JSONB rather than serialized payload strings.
pub enum PublicFareSqlBind<'a> {
    Text(Cow<'a, str>),
    Date(Cow<'a, str>),
    Integer(i32),
    Boolean(bool),
    CatalogJson(&'a FareCatalogResult),
    QuoteJson(&'a FareQuote),
    Timestamp(PublicFareSqlTimestamp),
}

/// One complete installed statement plus its reviewed positional values.
pub struct PublicFareSqlStatement<'a> {
    pub sql: &'static str,
    pub binds: Vec<PublicFareSqlBind<'a>>,
}

/// Preserve every selected catalog column while decoding JSONB to its canonical union.
pub struct PublicFareCatalogRow {
    pub id: i32,
    pub arriving_terminal_id: String,
    pub departing_terminal_id: String,
    pub fetched_at: i32,
    pub result: FareCatalogResult,
    pub trip_date: String,
    pub created_at: PublicFareSqlTimestamp,
    pub updated_at: PublicFareSqlTimestamp,
}

/// Preserve every selected quote column while decoding JSONB to `FareQuote`.
pub struct PublicFareQuoteRow {
    pub id: i32,
    pub arriving_terminal_id: String,
    pub canonical_selections: String,
    pub departing_terminal_id: String,
    pub fetched_at: i32,
    pub policy_version: String,
    pub quote: FareQuote,
    pub round_trip: bool,
    pub source_cache_flush_date: String,
    pub trip_date: String,
    pub valid_from: String,
    pub valid_through: String,
    pub created_at: PublicFareSqlTimestamp,
    pub updated_at: PublicFareSqlTimestamp,
}

/// Driver operations retain typed row decoding and typed JSONB binding authority.
pub trait PublicFareSqlTransport: Send {
    type Error: Send;
    type CatalogFindFuture<'a>: Future<Output = Result<Option<PublicFareCatalogRow>, Self::Error>>
        + Send
        + 'a
    where
        Self: 'a;
    type CatalogRefreshFuture<'a>: Future<Output = Result<Vec<PublicFareCatalogRow>, Self::Error>>
        + Send
        + 'a
    where
        Self: 'a;
    type QuoteFindFuture<'a>: Future<Output = Result<Vec<PublicFareQuoteRow>, Self::Error>>
        + Send
        + 'a
    where
        Self: 'a;
    type ExecuteFuture<'a>: Future<Output = Result<(), Self::Error>> + Send + 'a
    where
        Self: 'a;

    /// Sample the one Sequelize-managed timestamp shared by create and update binds.
    fn timestamp_now(&mut self) -> PublicFareSqlTimestamp;

    /// Decode at most one exact-route catalog row.
    fn find_catalog<'a>(
        &'a mut self,
        statement: &'a PublicFareSqlStatement<'a>,
    ) -> Self::CatalogFindFuture<'a>;

    /// Decode quote rows in database `fetchedAt DESC` order.
    fn find_quotes<'a>(
        &'a mut self,
        statement: &'a PublicFareSqlStatement<'a>,
    ) -> Self::QuoteFindFuture<'a>;

    /// Decode refresh rows in database `fetchedAt ASC` order.
    fn find_catalog_refresh_candidates<'a>(
        &'a mut self,
        statement: &'a PublicFareSqlStatement<'a>,
    ) -> Self::CatalogRefreshFuture<'a>;

    /// Execute one installed quote or catalog upsert.
    fn execute_upsert<'a>(
        &'a mut self,
        statement: &'a PublicFareSqlStatement<'a>,
    ) -> Self::ExecuteFuture<'a>;
}

/// Current-policy owner that pairs a decoded quote with its reviewed decision.
pub trait PublicFareQuoteCandidateProjector: Send {
    /// Attach current collection-policy evidence without modifying the decoded quote.
    fn project_quote(&mut self, quote: FareQuote) -> FareQuoteCandidate;
}

/// Name the exact integer field rejected before PostgreSQL custody.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicFareIntegerField {
    CatalogFetchedAt,
    QuoteFetchedAt,
    RefreshBefore,
    RefreshLimit,
}

/// Reject fractional, nonfinite, negative-limit, and PostgreSQL `INTEGER` overflow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PublicFareIntegerError {
    pub field: PublicFareIntegerField,
    pub value: f64,
}

/// Separate query, write, integer, and UTC projection failure authority.
#[derive(Debug, PartialEq)]
pub enum PublicFareSqlError<E> {
    CatalogFind(E),
    CatalogRefresh(E),
    CatalogSave(E),
    Integer(PublicFareIntegerError),
    QuoteFind(E),
    QuoteSave(E),
    UtcDate,
    WireNumber,
}

/// Report whether guarded quote persistence issued any database effect.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicFareQuoteSaveOutcome {
    SkippedInvalid,
    Upserted,
}

/// Execute the exact catalog read and recheck decoded request identity.
pub async fn find_public_fare_catalog<T>(
    transport: &mut T,
    request: &FareTripRequest,
) -> Result<Option<FareCatalogResult>, PublicFareSqlError<T::Error>>
where
    T: PublicFareSqlTransport,
{
    let statement = catalog_find_statement(request);
    let row = transport
        .find_catalog(&statement)
        .await
        .map_err(PublicFareSqlError::CatalogFind)?;
    // JSONB content must repeat the route/date key selected from relational columns.
    Ok(row.and_then(|row| catalog_matches_request(&row.result, request).then_some(row.result)))
}

/// Execute the exact quote lookup and attach current policy to rows in source order.
pub async fn find_public_fare_quote_candidates<T, P>(
    transport: &mut T,
    projector: &mut P,
    request: &FareQuoteRequest,
) -> Result<Vec<FareQuoteCandidate>, PublicFareSqlError<T::Error>>
where
    T: PublicFareSqlTransport,
    P: PublicFareQuoteCandidateProjector,
{
    let Some(statement) = quote_find_statement(request)? else {
        return Ok(Vec::new());
    };
    let rows = transport
        .find_quotes(&statement)
        .await
        .map_err(PublicFareSqlError::QuoteFind)?;
    Ok(rows
        .into_iter()
        .map(|row| projector.project_quote(row.quote))
        .collect())
}

/// Query the bounded due queue using the source UTC date and database source order.
pub async fn find_public_fare_refresh_candidates<T>(
    transport: &mut T,
    before: f64,
    limit: f64,
    now_unix_millis: i64,
) -> Result<Vec<FareTripRequest>, PublicFareSqlError<T::Error>>
where
    T: PublicFareSqlTransport,
{
    let before = exact_integer(PublicFareIntegerField::RefreshBefore, before)?;
    let limit = exact_nonnegative_integer(PublicFareIntegerField::RefreshLimit, limit)?;
    let today = utc_date(now_unix_millis).ok_or(PublicFareSqlError::UtcDate)?;
    let statement = catalog_refresh_statement(before, &today, limit);
    let rows = transport
        .find_catalog_refresh_candidates(&statement)
        .await
        .map_err(PublicFareSqlError::CatalogRefresh)?;
    Ok(rows
        .into_iter()
        .map(|row| FareTripRequest {
            arriving_terminal_id: row.arriving_terminal_id,
            departing_terminal_id: row.departing_terminal_id,
            round_trip: false,
            trip_date: row.trip_date,
        })
        .collect())
}

/// Upsert one catalog union through the exact route/date conflict target.
pub async fn save_public_fare_catalog<T>(
    transport: &mut T,
    result: &FareCatalogResult,
) -> Result<(), PublicFareSqlError<T::Error>>
where
    T: PublicFareSqlTransport,
{
    let fetched_at = exact_integer(
        PublicFareIntegerField::CatalogFetchedAt,
        catalog_fetched_at(result),
    )?;
    let timestamp = transport.timestamp_now();
    let statement = catalog_upsert_statement(result, fetched_at, timestamp);
    transport
        .execute_upsert(&statement)
        .await
        .map_err(PublicFareSqlError::CatalogSave)
}

/// Guard and upsert one stable-generation quote through the six-field conflict key.
pub async fn save_public_fare_quote<T>(
    transport: &mut T,
    quote: &FareQuote,
) -> Result<PublicFareQuoteSaveOutcome, PublicFareSqlError<T::Error>>
where
    T: PublicFareSqlTransport,
{
    let Some(canonical) = canonical_selections_json(&quote.request.line_items)? else {
        return Ok(PublicFareQuoteSaveOutcome::SkippedInvalid);
    };
    let freshness = &quote.freshness;
    let Some(source_cache_flush_date) = freshness
        .source_cache_flush_date
        .as_deref()
        .filter(|value| !value.is_empty())
    else {
        return Ok(PublicFareQuoteSaveOutcome::SkippedInvalid);
    };
    // every remaining source guard rejects an empty freshness identity component.
    if freshness.valid_from.is_empty()
        || freshness.valid_through.is_empty()
        || freshness.policy_version.is_empty()
    {
        return Ok(PublicFareQuoteSaveOutcome::SkippedInvalid);
    }
    let fetched_at = exact_integer(PublicFareIntegerField::QuoteFetchedAt, freshness.fetched_at)?;
    let timestamp = transport.timestamp_now();
    let statement = quote_upsert_statement(
        quote,
        canonical,
        source_cache_flush_date,
        fetched_at,
        timestamp,
    );
    transport
        .execute_upsert(&statement)
        .await
        .map_err(PublicFareSqlError::QuoteSave)?;
    Ok(PublicFareQuoteSaveOutcome::Upserted)
}

/// Construct the exact bound quote lookup, intentionally omitting `roundTrip`.
fn quote_find_statement<E>(
    request: &FareQuoteRequest,
) -> Result<Option<PublicFareSqlStatement<'_>>, PublicFareSqlError<E>> {
    let Some(canonical) = canonical_selections_json(&request.line_items)? else {
        return Ok(None);
    };
    Ok(Some(PublicFareSqlStatement {
        sql: PUBLIC_FARE_QUOTE_FIND_SQL,
        binds: vec![
            PublicFareSqlBind::Text(Cow::Borrowed(&request.arriving_terminal_id)),
            PublicFareSqlBind::Text(Cow::Owned(canonical)),
            PublicFareSqlBind::Text(Cow::Borrowed(&request.departing_terminal_id)),
            PublicFareSqlBind::Date(Cow::Borrowed(&request.trip_date)),
        ],
    }))
}

/// Construct the exact bound catalog lookup key.
fn catalog_find_statement(request: &FareTripRequest) -> PublicFareSqlStatement<'_> {
    PublicFareSqlStatement {
        sql: PUBLIC_FARE_CATALOG_FIND_SQL,
        binds: vec![
            PublicFareSqlBind::Text(Cow::Borrowed(&request.arriving_terminal_id)),
            PublicFareSqlBind::Text(Cow::Borrowed(&request.departing_terminal_id)),
            PublicFareSqlBind::Date(Cow::Borrowed(&request.trip_date)),
        ],
    }
}

/// Construct the UTC due-queue predicate in exact source bind order.
fn catalog_refresh_statement<'a>(
    before: i32,
    today: &'a str,
    limit: i32,
) -> PublicFareSqlStatement<'a> {
    PublicFareSqlStatement {
        sql: PUBLIC_FARE_CATALOG_REFRESH_SQL,
        binds: vec![
            PublicFareSqlBind::Integer(before),
            PublicFareSqlBind::Date(Cow::Borrowed(today)),
            PublicFareSqlBind::Integer(limit),
        ],
    }
}

/// Construct the catalog upsert with one shared managed timestamp.
fn catalog_upsert_statement<'a>(
    result: &'a FareCatalogResult,
    fetched_at: i32,
    timestamp: PublicFareSqlTimestamp,
) -> PublicFareSqlStatement<'a> {
    let request = catalog_request(result);
    PublicFareSqlStatement {
        sql: PUBLIC_FARE_CATALOG_UPSERT_SQL,
        binds: vec![
            PublicFareSqlBind::Text(Cow::Borrowed(&request.arriving_terminal_id)),
            PublicFareSqlBind::Text(Cow::Borrowed(&request.departing_terminal_id)),
            PublicFareSqlBind::Integer(fetched_at),
            PublicFareSqlBind::CatalogJson(result),
            PublicFareSqlBind::Date(Cow::Borrowed(&request.trip_date)),
            PublicFareSqlBind::Timestamp(timestamp),
            PublicFareSqlBind::Timestamp(timestamp),
        ],
    }
}

/// Construct the guarded quote upsert with exact dirty-field and conflict order.
fn quote_upsert_statement<'a>(
    quote: &'a FareQuote,
    canonical: String,
    source_cache_flush_date: &'a str,
    fetched_at: i32,
    timestamp: PublicFareSqlTimestamp,
) -> PublicFareSqlStatement<'a> {
    PublicFareSqlStatement {
        sql: PUBLIC_FARE_QUOTE_UPSERT_SQL,
        binds: vec![
            PublicFareSqlBind::Text(Cow::Borrowed(&quote.request.arriving_terminal_id)),
            PublicFareSqlBind::Text(Cow::Owned(canonical)),
            PublicFareSqlBind::Text(Cow::Borrowed(&quote.request.departing_terminal_id)),
            PublicFareSqlBind::Integer(fetched_at),
            PublicFareSqlBind::Text(Cow::Borrowed(&quote.freshness.policy_version)),
            PublicFareSqlBind::QuoteJson(quote),
            PublicFareSqlBind::Boolean(quote.request.round_trip),
            PublicFareSqlBind::Text(Cow::Borrowed(source_cache_flush_date)),
            PublicFareSqlBind::Date(Cow::Borrowed(&quote.request.trip_date)),
            PublicFareSqlBind::Date(Cow::Borrowed(&quote.freshness.valid_from)),
            PublicFareSqlBind::Date(Cow::Borrowed(&quote.freshness.valid_through)),
            PublicFareSqlBind::Timestamp(timestamp),
            PublicFareSqlBind::Timestamp(timestamp),
        ],
    }
}

/// Encode accepted canonical selections exactly as JavaScript `JSON.stringify`.
fn canonical_selections_json<E>(
    selections: &[crate::contract::FareLineItemSelection],
) -> Result<Option<String>, PublicFareSqlError<E>> {
    let Some(selections) = canonical_fare_selections(selections) else {
        return Ok(None);
    };
    let mut value = String::from("[");
    // preserve canonical numeric fare-id order without whitespace.
    for (index, selection) in selections.iter().enumerate() {
        // delimit every row after the first canonical selection.
        if index > 0 {
            value.push(',');
        }
        value.push_str("{\"fareLineItemId\":");
        push_json_number(&mut value, selection.fare_line_item_id)?;
        value.push_str(",\"quantity\":");
        push_json_number(&mut value, selection.quantity)?;
        value.push('}');
    }
    value.push(']');
    Ok(Some(value))
}

/// Append one number under JSON's nonfinite-null and ECMAScript spelling rules.
fn push_json_number<E>(target: &mut String, value: f64) -> Result<(), PublicFareSqlError<E>> {
    // JSON.stringify projects every nonfinite number to null.
    if !value.is_finite() {
        target.push_str("null");
        return Ok(());
    }
    let number =
        js_number_text::number_to_string(value).map_err(|_| PublicFareSqlError::WireNumber)?;
    target
        .write_str(number.as_str())
        .map_err(|_| PublicFareSqlError::WireNumber)
}

/// Validate one JavaScript model number for PostgreSQL `INTEGER` custody.
fn exact_integer<E>(
    field: PublicFareIntegerField,
    value: f64,
) -> Result<i32, PublicFareSqlError<E>> {
    // model integers must retain their exact value through the driver bind.
    if !value.is_finite()
        || value.fract() != 0.0
        || value < f64::from(i32::MIN)
        || value > f64::from(i32::MAX)
    {
        return Err(PublicFareSqlError::Integer(PublicFareIntegerError {
            field,
            value,
        }));
    }
    Ok(value as i32)
}

/// Validate a nonnegative limit before binding it as PostgreSQL `INTEGER`.
fn exact_nonnegative_integer<E>(
    field: PublicFareIntegerField,
    value: f64,
) -> Result<i32, PublicFareSqlError<E>> {
    let value = exact_integer(field, value)?;
    // negative limits are not valid source queue bounds.
    if value < 0 {
        return Err(PublicFareSqlError::Integer(PublicFareIntegerError {
            field,
            value: f64::from(value),
        }));
    }
    Ok(value)
}

/// Project a Unix millisecond observation to the source UTC `YYYY-MM-DD` date.
fn utc_date(unix_millis: i64) -> Option<String> {
    let days = unix_millis.div_euclid(86_400_000);
    let (year, month, day) = civil_date_from_unix_days(days);
    // the installed DATEONLY/source ISO slice is four-digit for supported runtime dates.
    if !(0..=9_999).contains(&year) {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

/// Convert days since 1970-01-01 to a proleptic Gregorian civil date.
fn civil_date_from_unix_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    // map the March-based calculation back to the civil January-based month.
    let month_offset = if month_prime < 10 { 3 } else { -9 };
    let month = month_prime + month_offset;
    (year + i64::from(month <= 2), month, day)
}

/// Recheck the decoded JSONB request against the three relational lookup fields.
fn catalog_matches_request(result: &FareCatalogResult, input: &FareTripRequest) -> bool {
    let request = catalog_request(result);
    request.arriving_terminal_id == input.arriving_terminal_id
        && request.departing_terminal_id == input.departing_terminal_id
        && request.trip_date == input.trip_date
}

/// Borrow the canonical request from either persisted catalog union branch.
const fn catalog_request(result: &FareCatalogResult) -> &FareTripRequest {
    match result {
        FareCatalogResult::Catalog(catalog) => &catalog.request,
        FareCatalogResult::NoFare(no_fare) => &no_fare.request,
    }
}

/// Borrow the canonical acquisition time from either persisted catalog union branch.
const fn catalog_fetched_at(result: &FareCatalogResult) -> f64 {
    match result {
        FareCatalogResult::Catalog(catalog) => catalog.freshness.fetched_at,
        FareCatalogResult::NoFare(no_fare) => no_fare.freshness.fetched_at,
    }
}

#[cfg(test)]
#[path = "public_fare_sql_tests.rs"]
mod tests;
